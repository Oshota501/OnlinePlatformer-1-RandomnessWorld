// Two-browser check of the added characters and stage elements: both
// players pick given characters, start, use their abilities and the HUD,
// and a screenshot of the stage is saved. Requires a running server.
//   node client/e2e/variety.mjs [baseUrl] [screenshotDir] [hostCard] [guestCard] [label]
// Cards are 1-based positions in the lobby list. Start the server with
// STAGE_TEMPLATES=<template> to see a specific stage.
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");

const base = process.argv[2] ?? "http://localhost:3000";
const shots = process.argv[3] ?? ".";
const hostCard = Number(process.argv[4] ?? 3);
const guestCard = Number(process.argv[5] ?? 5);
const label = process.argv[6] ?? "variety";
const log = (...a) => console.log(`[${label}]`, ...a);
const errors = [];

const browser = await chromium.launch();
const newPlayer = async (name) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 760 }, deviceScaleFactor: 2 });
  const page = await context.newPage();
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

const b = await newPlayer("B");
await b.page.goto(`${base}/?room=${code}`);
await b.page.click("#btn-to-join");
await b.page.fill("#join-name", "ゲスト");
await b.page.click("#form-join button[type=submit]");
await b.page.waitForSelector("#screen-lobby:not([hidden])");

const cards = await a.page.$$eval("#lobby-characters .character strong", (els) => els.map((e) => e.textContent));
log("characters in lobby:", cards.join(" / "));
await a.page.click(`#lobby-characters .character:nth-child(${hostCard})`);
await b.page.waitForSelector(`#lobby-characters .character:nth-child(${hostCard}):disabled`);
await b.page.click(`#lobby-characters .character:nth-child(${guestCard})`);
await a.page.waitForSelector("#btn-ready:not(:disabled)");
await a.page.click("#btn-ready");
await b.page.waitForSelector("#btn-ready:not(:disabled)");
await b.page.click("#btn-ready");
await a.page.waitForSelector("#btn-start:not(:disabled)");
await a.page.screenshot({ path: `${shots}/${label}-lobby.png` });
await a.page.click("#btn-start");
for (const p of [a, b]) {
  await p.page.waitForSelector("#screen-game:not([hidden])");
  await p.page.waitForSelector("#overlay-loading", { state: "hidden" });
}
await a.page.waitForTimeout(600);
log("host", await a.page.textContent("#hud-character"), "|", await a.page.textContent("#hud-ability"));
log("guest", await b.page.textContent("#hud-character"), "|", await b.page.textContent("#hud-ability"));

// Both jump and use their ability in the air; the guest walks right first.
await b.page.keyboard.down("KeyD");
await b.page.waitForTimeout(700);
await b.page.keyboard.up("KeyD");
// Each player jumps and uses the ability shortly after leaving the ground.
await Promise.all(
  [a, b].map(async (p) => {
    await p.page.keyboard.press("Space");
    await p.page.waitForTimeout(90);
    await p.page.keyboard.press("ShiftLeft");
  }),
);
await a.page.waitForTimeout(250);
log("host after ability", await a.page.textContent("#hud-ability"));
log("guest after ability", await b.page.textContent("#hud-ability"));
await a.page.screenshot({ path: `${shots}/${label}-stage.png` });
await a.page.waitForTimeout(1500);
await a.page.screenshot({ path: `${shots}/${label}-stage-later.png` });

await browser.close();
if (errors.length) {
  console.error(`[${label}] browser errors:\n` + errors.join("\n"));
  process.exit(1);
}
log("OK");
