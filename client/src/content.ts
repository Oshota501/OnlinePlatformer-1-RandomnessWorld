// Content and protocol types shared with the Rust server (`v1`).

export const PROTOCOL_VERSION = 2;

export interface GameConfig {
  stageWidth: number;
  stageHeight: number;
  fallLineY: number;
  gravity: number;
  maxFallSpeed: number;
  coyoteTime: number;
  jumpBufferTime: number;
  respawnDelay: number;
  tickRate: number;
  snapshotRate: number;
  stagesPerRun: number;
  transitionTime: number;
  shopRange: number;
  maxGenerationAttempts: number;
  teamSize: number;
  themes: string[];
}

export interface CharacterDef {
  id: string;
  name: string;
  description: string;
  width: number;
  height: number;
  drawWidth: number;
  drawHeight: number;
  speed: number;
  jumpVelocity: number;
  abilityId: string;
  materialId: string;
  color: string;
}

export interface AbilityDef {
  id: string;
  behaviorId: string;
  name: string;
  description: string;
  duration: number;
  cooldown: number;
  speed: number;
  fallSpeed: number;
  platformWidth: number;
}

export interface ItemDef {
  id: string;
  behaviorId: string;
  name: string;
  description: string;
  price: number;
  jumpMultiplier: number;
  duration: number;
  speedMultiplier: number;
  fallSpeedCap: number;
  magnetRange: number;
}

export type ItemUse = "arm" | "activate" | "passive";

/** How the Q key treats an item (mirrors `ItemDef::usage`). */
export function itemUse(item: ItemDef): ItemUse {
  if (item.behaviorId === "jump_boost") return "arm";
  if (item.behaviorId === "rescue") return "passive";
  return "activate";
}

export interface ClientContent {
  protocolVersion: number;
  contentVersion: string;
  game: GameConfig;
  characters: CharacterDef[];
  abilities: AbilityDef[];
  items: ItemDef[];
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type PlatformKind = "signal" | "loop" | "crumble";

export interface PlatformDef extends Rect {
  id: string;
  kind: PlatformKind;
  dx: number;
  dy: number;
  speed: number;
  delay: number;
  respawn: number;
  material: string;
}

export interface StageLayout {
  templateId: string;
  theme: string;
  fixed: boolean;
  attempts: number;
  width: number;
  height: number;
  fallY: number;
  solids: (Rect & { material: string })[];
  spawns: [number, number][];
  goal: Rect;
  coins: (Rect & { id: string; value: number })[];
  shops: (Rect & { id: string; itemId: string; price: number; stock: number })[];
  switches: (Rect & { id: string; target: string; latch: boolean })[];
  platforms: PlatformDef[];
  hazards: (Rect & { id: string })[];
  springs: (Rect & { id: string; power: number })[];
  conveyors: (Rect & { id: string; speed: number })[];
}

export interface Body {
  x: number;
  y: number;
  vx: number;
  vy: number;
  facing: number;
  grounded: boolean;
  groundPlatform: number | null;
  coyote: number;
  jumpBuffer: number;
  braceTime: number;
  abilityCooldown: number;
  dashTime: number;
  dashAvailable: boolean;
  glideTime: number;
  scaffoldTime: number;
  scaffoldX: number;
  scaffoldY: number;
}

export interface ActiveEffect {
  itemId: string;
  remaining: number;
}

export interface PlayerSnapshot {
  id: number;
  characterId: string;
  x: number;
  y: number;
  vx: number;
  vy: number;
  facing: number;
  grounded: boolean;
  alive: boolean;
  respawnIn: number;
  bracing: number;
  abilityCooldown: number;
  dashAvailable: boolean;
  dashing: boolean;
  gliding: boolean;
  scaffold: Rect | null;
  item: string | null;
  itemArmed: boolean;
  effects: ActiveEffect[];
  rescued: boolean;
  body: Body;
}

export interface GameSnapshot {
  stageId: string;
  tick: number;
  ackSeq: number;
  coins: number;
  clearedStages: number;
  players: PlayerSnapshot[];
  platforms: {
    id: string;
    x: number;
    y: number;
    active: boolean;
    progress: number;
    forward: boolean;
    present: boolean;
    shaking: boolean;
  }[];
  pressedSwitches: string[];
  collectedCoins: string[];
  shops: { id: string; stock: number }[];
}

export interface StageBegin {
  stageId: string;
  stageNumber: number;
  totalStages: number;
  clearedStages: number;
  layout: StageLayout;
  snapshot: GameSnapshot;
}

export interface PlayerInfo {
  id: number;
  name: string;
  characterId: string | null;
  ready: boolean;
  connected: boolean;
  isHost: boolean;
}

export type Phase = "lobby" | "playing" | "transition" | "result";

export interface RoomState {
  roomCode: string;
  phase: Phase;
  hostId: number;
  players: PlayerInfo[];
  maxPlayers: number;
  paused: boolean;
  reconnectRemainingMs: number | null;
  canStart: boolean;
  startBlockers: string[];
  clearedStages: number;
}

export interface RunEnded {
  clearedStages: number;
  totalStages: number;
  reason: "cleared" | "team_fell" | "aborted";
}

export type ServerMessage =
  | { type: "session.hello"; payload: { playerId: number; roomCode: string } }
  | { type: "session.pong"; payload: { t: number } }
  | { type: "room.state"; payload: RoomState }
  | { type: "stage.begin"; payload: StageBegin }
  | { type: "stage.cleared"; payload: { clearedStages: number; stageNumber: number } }
  | { type: "game.snapshot"; payload: GameSnapshot }
  | { type: "shop.buyResult"; payload: { requestId: string; result: string } }
  | { type: "command.error"; payload: { code: string; detail: string } }
  | { type: "run.ended"; payload: RunEnded };
