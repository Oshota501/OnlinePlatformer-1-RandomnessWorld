// End-to-end check with two browsers: create/join, lobby, start, movement,
// disconnect/reconnect, leave. Requires a running server (default :3000).
//   node client/e2e/two-players.mjs [baseUrl] [screenshotDir]
import { createRequire } from "node:module";

// Resolved through NODE_PATH so a globally installed Playwright works too.
const { chromium } = createRequire(import.meta.url)("playwright");

const base = process.argv[2] ?? "http://localhost:3000";
const shots = process.argv[3] ?? ".";
const log = (...a) => console.log("[e2e]", ...a);
const errors = [];

const browser = await chromium.launch();
const newPlayer = async (name) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 760 } });
  const page = await context.newPage();
  // The 401 from GET /api/v1/session at start-up (no session yet) is expected.
  page.on("console", (m) => m.type() === "error" && !m.text().includes("401") && errors.push(`${name}: ${m.text()}`));
  page.on("pageerror", (e) => errors.push(`${name}: ${e.message}`));
  return { context, page };
};

const a = await newPlayer("A");
await a.page.goto(base);
await a.page.click("#btn-to-create");
await a.page.fill("#create-name", "ホスト");
await a.page.click("#form-create button[type=submit]");
await a.page.waitForSelector("#screen-lobby:not([hidden])");
const code = (await a.page.textContent("#lobby-code")).trim();
log("room", code);

const b = await newPlayer("B");
await b.page.goto(`${base}/?room=${code}`);
await b.page.click("#btn-to-join");
if ((await b.page.inputValue("#join-code")) !== code) throw new Error("invite code was not prefilled");
await b.page.fill("#join-name", "ゲスト");
await b.page.click("#form-join button[type=submit]");
await b.page.waitForSelector("#screen-lobby:not([hidden])");

await a.page.waitForFunction(() => document.querySelectorAll("#lobby-players li .badge").length >= 4);
await a.page.click("#lobby-characters .character:nth-child(1)");
await b.page.waitForSelector("#lobby-characters .character:nth-child(1):disabled");
await b.page.click("#lobby-characters .character:nth-child(2)");
await a.page.waitForSelector("#btn-ready:not(:disabled)");
await a.page.click("#btn-ready");
await b.page.waitForSelector("#btn-ready:not(:disabled)");
await b.page.click("#btn-ready");
await a.page.waitForSelector("#btn-start:not(:disabled)");
await a.page.screenshot({ path: `${shots}/1-lobby.png` });
await a.page.click("#btn-start");

for (const p of [a, b]) {
  await p.page.waitForSelector("#screen-game:not([hidden])");
  await p.page.waitForSelector("#overlay-loading", { state: "hidden" });
}
log("stage", await a.page.textContent("#hud-stage"));
await a.page.waitForTimeout(500);
await a.page.screenshot({ path: `${shots}/2-game-start.png` });

// B runs right and jumps; A should see B move.
const tagX = async (page, cls) =>
  page.evaluate((cls) => {
    const tag = [...document.querySelectorAll("#name-tags span")].find((s) => (cls === "me" ? s.classList.contains("me") : !s.classList.contains("me")));
    return tag ? parseFloat(tag.style.left) : NaN;
  }, cls);
const before = await tagX(a.page, "other");
await b.page.keyboard.down("KeyD");
await b.page.waitForTimeout(500);
await b.page.keyboard.press("Space");
await b.page.waitForTimeout(400);
await b.page.keyboard.up("KeyD");
await b.page.waitForTimeout(600);
const after = await tagX(a.page, "other");
log("teammate moved on host screen", before.toFixed(1), "->", after.toFixed(1));
if (!(after > before + 3)) throw new Error("teammate movement was not synchronized");
await a.page.screenshot({ path: `${shots}/3-moved.png` });

// Heavy braces: ability HUD shows it.
await a.page.keyboard.press("ShiftLeft");
await a.page.waitForTimeout(200);
log("ability HUD", await a.page.textContent("#hud-ability"));

// Disconnect B and come back with the same session.
const storage = await b.context.storageState();
await b.context.close();
await a.page.waitForSelector("#overlay-reconnect:not([hidden])", { timeout: 15000 });
log("host sees", await a.page.textContent("#reconnect-text"));
await a.page.screenshot({ path: `${shots}/4-reconnect-wait.png` });
const b2ctx = await browser.newContext({ viewport: { width: 1280, height: 760 }, storageState: storage });
const b2 = await b2ctx.newPage();
b2.on("pageerror", (e) => errors.push(`B2: ${e.message}`));
await b2.goto(base);
await b2.waitForSelector("#btn-resume:not([hidden])");
await b2.click("#btn-resume");
await b2.waitForSelector("#screen-game:not([hidden])");
await b2.waitForSelector("#overlay-loading", { state: "hidden" });
await a.page.waitForSelector("#overlay-reconnect", { state: "hidden" });
log("reconnected; stage", await b2.textContent("#hud-stage"));

// B leaves from the menu: the run is aborted and A sees the result.
await b2.keyboard.press("Escape");
await b2.click("#btn-menu-leave");
await b2.click("#btn-leave-yes");
await b2.waitForSelector("#screen-start:not([hidden])");
await a.page.waitForSelector("#screen-result:not([hidden])");
log("result", (await a.page.textContent("#result-score")).trim(), await a.page.textContent("#result-reason"));
await a.page.screenshot({ path: `${shots}/5-result.png` });

// Host can replay: back to lobby with ready cleared.
await a.page.click("#btn-replay");
await a.page.waitForSelector("#screen-lobby:not([hidden])");
log("back in lobby, ready button:", await a.page.textContent("#btn-ready"));

await browser.close();
if (errors.length) {
  console.error("[e2e] browser errors:\n" + errors.join("\n"));
  process.exit(1);
}
log("OK");
