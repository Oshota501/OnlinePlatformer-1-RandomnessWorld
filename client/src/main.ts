import "./style.css";

import { ApiError, api, describe } from "./api.ts";
import type { ClientContent, RoomState, RunEnded, ServerMessage } from "./content.ts";
import { GameSession } from "./game/session.ts";
import { StageRenderer } from "./game/renderer.ts";
import { Connection, type ConnectionStatus } from "./net.ts";

type ScreenId = "start" | "create" | "join" | "lobby" | "game" | "result";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const NAME_KEY = "rw.displayName";

let content: ClientContent | null = null;
let renderer: StageRenderer | null = null;
let connection: Connection | null = null;
let game: GameSession | null = null;
let room: RoomState | null = null;
let selfId = 0;
let lastEnded: RunEnded | null = null;
let failedReconnects = 0;

function show(screen: ScreenId): void {
  for (const el of document.querySelectorAll<HTMLElement>(".screen")) {
    el.hidden = el.id !== `screen-${screen}`;
  }
  const focusTarget = document.querySelector<HTMLElement>(`#screen-${screen} input, #screen-${screen} button:not([hidden])`);
  if (screen !== "game") focusTarget?.focus();
}

function currentScreen(): ScreenId | null {
  const visible = document.querySelector<HTMLElement>(".screen:not([hidden])");
  return (visible?.id.replace("screen-", "") as ScreenId) ?? null;
}

function banner(text: string | null): void {
  const el = $("connection-banner");
  el.hidden = text === null;
  el.textContent = text ?? "";
}

function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

function rememberName(name: string): void {
  try {
    storage()?.setItem(NAME_KEY, name);
  } catch {
    /* storage unavailable */
  }
}

// ------------------------------------------------------------------ start

async function boot(): Promise<void> {
  const params = new URLSearchParams(location.search);
  const invited = params.get("room")?.toUpperCase() ?? "";
  const savedName = storage()?.getItem(NAME_KEY) ?? "";
  $<HTMLInputElement>("create-name").value = savedName;
  $<HTMLInputElement>("join-name").value = savedName;
  $<HTMLInputElement>("join-code").value = invited;

  show("start");
  if (invited) notice(`招待された部屋（${invited}）に入るには「部屋に入る」を選んでください。`);

  try {
    content = await api.content();
  } catch {
    notice("サーバーに接続できませんでした。時間をおいて再読み込みしてください。");
    return;
  }

  renderer = new StageRenderer();
  try {
    await renderer.init($<HTMLCanvasElement>("stage-canvas"));
  } catch (error) {
    console.error(error);
    renderer = null;
    $("webgl-warning").hidden = false;
  }

  try {
    const session = await api.session();
    const resume = $<HTMLButtonElement>("btn-resume");
    resume.hidden = false;
    resume.onclick = () => enterRoom(session.roomCode, session.playerId);
    resume.focus();
  } catch (error) {
    if (error instanceof ApiError && error.code === "ROOM_GONE") notice(describe("ROOM_GONE"));
  }
}

function notice(text: string): void {
  const el = $("start-notice");
  el.textContent = text;
  el.hidden = false;
}

function bindForms(): void {
  $("btn-to-create").onclick = () => show("create");
  $("btn-to-join").onclick = () => show("join");
  for (const back of document.querySelectorAll<HTMLButtonElement>("[data-back]")) {
    back.onclick = () => show("start");
  }
  for (const leave of document.querySelectorAll<HTMLButtonElement>("[data-leave]")) {
    leave.onclick = () => void leaveRoom();
  }
  const code = $<HTMLInputElement>("join-code");
  code.addEventListener("input", () => {
    code.value = code.value.toUpperCase().replace(/[^A-Z0-9]/g, "");
  });

  submitHandler("form-create", async (form) => {
    const name = (form.elements.namedItem("displayName") as HTMLInputElement).value;
    const joined = await api.createRoom(name);
    rememberName(name.trim());
    return joined;
  });
  submitHandler("form-join", async (form) => {
    const name = (form.elements.namedItem("displayName") as HTMLInputElement).value;
    const roomCode = (form.elements.namedItem("roomCode") as HTMLInputElement).value.trim().toUpperCase();
    const joined = await api.joinRoom(roomCode, name);
    rememberName(name.trim());
    return joined;
  });
}

function submitHandler(id: string, run: (form: HTMLFormElement) => Promise<{ roomCode: string; playerId: number }>): void {
  const form = $<HTMLFormElement>(id);
  const error = form.querySelector<HTMLElement>("[data-error]")!;
  const submit = form.querySelector<HTMLButtonElement>("button[type=submit]")!;
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (submit.disabled) return;
    submit.disabled = true;
    error.textContent = "";
    try {
      const joined = await run(form);
      enterRoom(joined.roomCode, joined.playerId);
    } catch (e) {
      error.textContent = describe(e instanceof ApiError ? e.code : "NETWORK_ERROR");
    } finally {
      submit.disabled = false;
    }
  });
}

// ------------------------------------------------------------------ room

function enterRoom(roomCode: string, playerId: number): void {
  if (!content) return;
  connection?.close();
  selfId = playerId;
  room = null;
  lastEnded = null;
  failedReconnects = 0;
  history.replaceState(null, "", `/?room=${roomCode}`);
  connection = new Connection(roomCode, content.contentVersion, onMessage, onStatus);
  connection.open();
  $("lobby-code").textContent = roomCode;
  $("lobby-url").textContent = `${location.origin}/?room=${roomCode}`;
  show("lobby");
}

async function leaveRoom(): Promise<void> {
  connection?.close();
  connection = null;
  stopGame();
  try {
    await api.leave();
  } catch {
    /* the session may already be gone */
  }
  room = null;
  history.replaceState(null, "", "/");
  $("btn-resume").hidden = true;
  banner(null);
  show("start");
}

function returnToStart(message: string): void {
  connection?.close();
  connection = null;
  stopGame();
  room = null;
  $("btn-resume").hidden = true;
  banner(null);
  notice(message);
  show("start");
}

function onStatus(status: ConnectionStatus): void {
  if (status === "open") {
    failedReconnects = 0;
    banner(null);
  } else if (status === "reconnecting") {
    failedReconnects += 1;
    banner("通信が切れました。再接続しています…");
    if (failedReconnects >= 3) {
      api.session().catch((error: unknown) => {
        if (error instanceof ApiError && error.status === 401) returnToStart(describe(error.code));
      });
    }
  }
}

function onMessage(message: ServerMessage): void {
  switch (message.type) {
    case "room.state":
      applyRoomState(message.payload);
      break;
    case "stage.begin":
      ensureGame().beginStage(message.payload);
      break;
    case "stage.cleared":
      game?.stageCleared(message.payload.clearedStages, message.payload.stageNumber);
      break;
    case "game.snapshot":
      game?.applySnapshot(message.payload);
      break;
    case "shop.buyResult":
      game?.buyResult(message.payload.result);
      break;
    case "run.ended":
      lastEnded = message.payload;
      showResult();
      break;
    case "command.error":
      handleError(message.payload.code, message.payload.detail);
      break;
    default:
      break;
  }
}

function handleError(code: string, detail: string): void {
  if (code === "VERSION_MISMATCH") {
    banner(describe(code));
    connection?.close();
    return;
  }
  if (code === "CONNECTION_CLOSED") {
    if (detail === "replaced by a new connection") {
      connection?.close();
      returnToStart("別のタブまたはウィンドウでこの部屋に接続しました。");
    } else if (detail === "left" || detail === "not a member" || detail === "room closed") {
      returnToStart(describe("ROOM_GONE"));
    }
    return;
  }
  if (currentScreen() === "lobby") $("lobby-error").textContent = describe(code);
  else console.warn("command error", code, detail);
}

function applyRoomState(state: RoomState): void {
  room = state;
  const names = new Map(state.players.map((p) => [p.id, p.name]));
  game?.setNames(names);
  switch (state.phase) {
    case "lobby":
      stopGame();
      lastEnded = null;
      renderLobby(state);
      if (currentScreen() !== "lobby") show("lobby");
      break;
    case "playing":
    case "transition": {
      const session = ensureGame();
      session.setPaused(state.paused, state.reconnectRemainingMs);
      break;
    }
    case "result":
      stopGame();
      showResult();
      break;
  }
}

function ensureGame(): GameSession {
  if (!game) {
    if (!content || !renderer || !connection) {
      banner("このブラウザーではゲーム画面を表示できません（WebGL 2）。");
      throw new Error("renderer unavailable");
    }
    game = new GameSession(content, renderer, connection, selfId, () => void leaveRoom());
    if (room) game.setNames(new Map(room.players.map((p) => [p.id, p.name])));
    show("game");
    game.showLoading();
    game.start();
  } else if (currentScreen() !== "game") {
    show("game");
  }
  return game;
}

function stopGame(): void {
  game?.stop();
  game = null;
}

// ------------------------------------------------------------------ lobby

function renderLobby(state: RoomState): void {
  if (!content) return;
  const me = state.players.find((p) => p.id === selfId);
  const list = $("lobby-players");
  list.replaceChildren(
    ...state.players.map((p) => {
      const li = document.createElement("li");
      const name = document.createElement("strong");
      name.textContent = p.name;
      li.append(name);
      if (p.id === selfId) li.append(badge("あなた"));
      if (p.isHost) li.append(badge("ホスト"));
      const character = content!.characters.find((c) => c.id === p.characterId);
      const chosen = document.createElement("span");
      chosen.textContent = character ? character.name : "キャラクター未選択";
      li.append(chosen);
      li.append(badge(p.ready ? "✔ 準備完了" : "… 準備中", p.ready ? "ok" : ""));
      if (!p.connected) li.append(badge("✖ 未接続", "off"));
      return li;
    }),
  );
  for (let i = state.players.length; i < state.maxPlayers; i++) {
    const li = document.createElement("li");
    li.textContent = "参加者を待っています…";
    list.append(li);
  }

  const cards = $("lobby-characters");
  cards.replaceChildren(
    ...content.characters.map((c) => {
      const owner = state.players.find((p) => p.characterId === c.id);
      const ability = content!.abilities.find((a) => a.id === c.abilityId);
      const button = document.createElement("button");
      button.type = "button";
      button.className = "character";
      button.setAttribute("aria-pressed", String(owner?.id === selfId));
      button.disabled = owner !== undefined && owner.id !== selfId;
      const swatch = document.createElement("span");
      swatch.className = "swatch";
      swatch.style.background = c.color;
      swatch.style.width = `${c.drawWidth * 1.4}rem`;
      swatch.style.height = `${c.drawHeight * 1.4}rem`;
      const title = document.createElement("strong");
      title.textContent = c.name;
      const desc = document.createElement("span");
      desc.textContent = c.description;
      const abilityText = document.createElement("small");
      abilityText.textContent = ability ? `アビリティ「${ability.name}」：${ability.description}` : "";
      const ownerText = document.createElement("small");
      ownerText.textContent = owner ? `選択中：${owner.name}` : "未選択";
      const statsText = document.createElement("small");
      const jump = (c.jumpVelocity * c.jumpVelocity) / (2 * content!.game.gravity);
      statsText.textContent = `速さ ${c.speed} マス/秒・ジャンプ ${jump.toFixed(1)} マス`;
      button.append(swatch, title, desc, abilityText, statsText, ownerText);
      button.onclick = () => {
        $("lobby-error").textContent = "";
        connection?.send("lobby.selectCharacter", { characterId: c.id });
      };
      return button;
    }),
  );

  const ready = $<HTMLButtonElement>("btn-ready");
  ready.textContent = me?.ready ? "準備を取り消す" : "準備完了にする";
  ready.disabled = !me?.characterId;
  ready.onclick = () => connection?.send("lobby.setReady", { ready: !me?.ready });

  const start = $<HTMLButtonElement>("btn-start");
  start.hidden = state.hostId !== selfId;
  start.disabled = !state.canStart;
  start.onclick = () => connection?.send("run.start", {});

  $("lobby-blockers").textContent = state.canStart
    ? state.hostId === selfId
      ? "開始できます。"
      : "ホストの開始を待っています。"
    : state.startBlockers.map(describe).join(" ");
}

function badge(text: string, kind = ""): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = `badge ${kind}`;
  span.textContent = text;
  return span;
}

function bindLobby(): void {
  const status = $("copy-status");
  const copy = async (text: string, label: string) => {
    try {
      await navigator.clipboard.writeText(text);
      status.textContent = `${label}をコピーしました。`;
    } catch {
      status.textContent = `コピーできませんでした。${label}を選択してコピーしてください。`;
    }
  };
  $("btn-copy-code").onclick = () => void copy($("lobby-code").textContent ?? "", "部屋コード");
  $("btn-copy-url").onclick = () => void copy($("lobby-url").textContent ?? "", "招待URL");
}

// ------------------------------------------------------------------ result

function showResult(): void {
  const cleared = lastEnded?.clearedStages ?? room?.clearedStages ?? 0;
  $("result-score").textContent = String(cleared);
  const reasons: Record<RunEnded["reason"], string> = {
    cleared: "ワールドクリア！全ステージを突破しました。",
    team_fell: "全員が落下して挑戦が終わりました。",
    aborted: "参加者が戻らなかったため、挑戦を中断しました。",
  };
  $("result-reason").textContent = lastEnded ? reasons[lastEnded.reason] : "";
  const isHost = room?.hostId === selfId;
  const replay = $<HTMLButtonElement>("btn-replay");
  replay.hidden = !isHost;
  replay.onclick = () => connection?.send("run.replay", {});
  $("result-wait").textContent = isHost ? "" : "ホストが再挑戦を選ぶと、ロビーに戻ります。";
  if (currentScreen() !== "result") show("result");
}

bindForms();
bindLobby();
void boot();
