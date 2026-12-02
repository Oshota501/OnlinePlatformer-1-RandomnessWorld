// Character movement for client-side prediction. Mirrors
// `server/src/physics.rs`; both are checked with content/tests/physics-cases.json.

import type { AbilityDef, Body, CharacterDef, GameConfig, Rect } from "../content.ts";

const EPS = 1e-6;

export type AbilityKind =
  | { kind: "brace"; duration: number; cooldown: number }
  | { kind: "airDash"; duration: number; speed: number }
  | { kind: "doubleJump"; velocity: number }
  | { kind: "glide"; duration: number; speed: number; fallSpeed: number }
  | { kind: "scaffold"; duration: number; cooldown: number; width: number };

export interface Stats {
  width: number;
  height: number;
  speed: number;
  jumpVelocity: number;
  ability: AbilityKind;
}

export interface StepInput {
  moveDir: number;
  jump: boolean;
  ability: boolean;
  jumpMultiplier: number;
  /** Running speed multiplier from items (0 means 1). */
  speedMultiplier?: number;
  /** Lower falling speed limit from items (0 means none). */
  fallSpeedCap?: number;
}

export interface Spring extends Rect {
  power: number;
}

export interface Conveyor extends Rect {
  speed: number;
}

export interface World {
  solids: Rect[];
  platforms: Rect[];
  platformDeltas: [number, number][];
  /** Braced backs and other characters' scaffolds (one-way tops). */
  backs: Rect[];
  springs?: Spring[];
  conveyors?: Conveyor[];
  stageWidth: number;
}

export function abilityKind(ability: AbilityDef): AbilityKind {
  switch (ability.behaviorId) {
    case "brace":
      return { kind: "brace", duration: ability.duration, cooldown: ability.cooldown };
    case "double_jump":
      return { kind: "doubleJump", velocity: ability.speed };
    case "glide":
      return { kind: "glide", duration: ability.duration, speed: ability.speed, fallSpeed: ability.fallSpeed };
    case "scaffold":
      return { kind: "scaffold", duration: ability.duration, cooldown: ability.cooldown, width: ability.platformWidth };
    default:
      return { kind: "airDash", duration: ability.duration, speed: ability.speed };
  }
}

export function statsFrom(character: CharacterDef, ability: AbilityDef): Stats {
  return {
    width: character.width,
    height: character.height,
    speed: character.speed,
    jumpVelocity: character.jumpVelocity,
    ability: abilityKind(ability),
  };
}

export function newBody(x: number, y: number): Body {
  return {
    x,
    y,
    vx: 0,
    vy: 0,
    facing: 1,
    grounded: false,
    groundPlatform: null,
    coyote: 0,
    jumpBuffer: 0,
    braceTime: 0,
    abilityCooldown: 0,
    dashTime: 0,
    dashAvailable: true,
    glideTime: 0,
    scaffoldTime: 0,
    scaffoldX: 0,
    scaffoldY: 0,
  };
}

export function hitbox(body: Body, stats: Stats): Rect {
  return { x: body.x - stats.width / 2, y: body.y - stats.height, w: stats.width, h: stats.height };
}

/** Top surface of a body's scaffold while it stands. */
export function scaffoldTop(body: Body, stats: Stats): Rect | null {
  if (stats.ability.kind !== "scaffold" || body.scaffoldTime <= 0) return null;
  const w = stats.ability.width;
  return { x: body.scaffoldX - w / 2, y: body.scaffoldY, w, h: 0 };
}

export function overlaps(a: Rect, b: Rect): boolean {
  return (
    a.x < b.x + b.w - EPS &&
    a.x + a.w > b.x + EPS &&
    a.y < b.y + b.h - EPS &&
    a.y + a.h > b.y + EPS
  );
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(Math.max(v, lo), hi);
}

export interface StepEvents {
  jumped: boolean;
  boosted: boolean;
  abilityStarted: boolean;
  sprung: boolean;
}

export function step(
  body: Body,
  stats: Stats,
  input: StepInput,
  world: World,
  cfg: GameConfig,
  dt: number,
): StepEvents {
  const events: StepEvents = { jumped: false, boosted: false, abilityStarted: false, sprung: false };
  const half = stats.width / 2;

  if (body.grounded && body.groundPlatform !== null) {
    const delta = world.platformDeltas[body.groundPlatform];
    if (delta) {
      body.x += delta[0];
      body.y += delta[1];
    }
  }
  let belt = 0;
  if (body.grounded && body.groundPlatform === null) {
    const conveyor = (world.conveyors ?? []).find(
      (c) => Math.abs(body.y - c.y) < 1e-6 && body.x - half < c.x + c.w - EPS && body.x + half > c.x + EPS,
    );
    if (conveyor) belt = conveyor.speed;
  }

  body.abilityCooldown = Math.max(body.abilityCooldown - dt, 0);
  body.scaffoldTime = Math.max(body.scaffoldTime - dt, 0);
  body.coyote = body.grounded ? cfg.coyoteTime : Math.max(body.coyote - dt, 0);
  body.jumpBuffer = input.jump ? cfg.jumpBufferTime : Math.max(body.jumpBuffer - dt, 0);
  const moveDir = Math.sign(input.moveDir);
  if (moveDir !== 0) body.facing = moveDir;

  const airborne = !body.grounded;
  const airReady = airborne && body.dashAvailable && body.dashTime <= 0 && body.glideTime <= 0;
  const doubleJumpKey = input.jump && body.coyote <= 0;
  const a = stats.ability;
  switch (a.kind) {
    case "brace":
      if (input.ability && body.grounded && body.abilityCooldown <= 0 && body.braceTime <= 0) {
        body.braceTime = a.duration;
        body.abilityCooldown = a.cooldown;
        events.abilityStarted = true;
      }
      break;
    case "airDash":
      if (input.ability && airReady) {
        body.dashTime = a.duration;
        body.dashAvailable = false;
        events.abilityStarted = true;
      }
      break;
    case "doubleJump":
      if ((input.ability || doubleJumpKey) && airReady) {
        body.vy = -a.velocity;
        body.dashAvailable = false;
        body.jumpBuffer = 0;
        events.abilityStarted = true;
      }
      break;
    case "glide":
      if (input.ability && airReady) {
        body.glideTime = a.duration;
        body.dashAvailable = false;
        events.abilityStarted = true;
      }
      break;
    case "scaffold":
      if (input.ability && airborne && body.abilityCooldown <= 0) {
        body.scaffoldTime = a.duration;
        body.scaffoldX = body.x;
        body.scaffoldY = body.y;
        body.abilityCooldown = a.cooldown;
        events.abilityStarted = true;
      }
      break;
  }

  if (body.braceTime > 0) {
    body.braceTime = Math.max(body.braceTime - dt, 0);
    body.vx = 0;
    body.vy = 0;
    body.jumpBuffer = 0;
    return events;
  }

  if (body.jumpBuffer > 0 && body.coyote > 0 && body.dashTime <= 0) {
    const multiplier = input.jumpMultiplier > 0 ? input.jumpMultiplier : 1;
    body.vy = -stats.jumpVelocity * multiplier;
    body.jumpBuffer = 0;
    body.coyote = 0;
    body.grounded = false;
    body.groundPlatform = null;
    events.jumped = true;
    events.boosted = multiplier > 1;
  }

  const speedMultiplier = input.speedMultiplier && input.speedMultiplier > 0 ? input.speedMultiplier : 1;
  let maxFall = cfg.maxFallSpeed;
  if (input.fallSpeedCap && input.fallSpeedCap > 0) maxFall = Math.min(maxFall, input.fallSpeedCap);
  if (body.dashTime > 0) {
    const speed = a.kind === "airDash" ? a.speed : 0;
    body.dashTime = Math.max(body.dashTime - dt, 0);
    body.vx = body.facing * speed;
    body.vy = 0;
  } else if (body.glideTime > 0) {
    const [speed, fallSpeed] = a.kind === "glide" ? [a.speed, a.fallSpeed] : [0, maxFall];
    body.glideTime = Math.max(body.glideTime - dt, 0);
    body.vx = body.facing * speed;
    body.vy = Math.min(body.vy + cfg.gravity * dt, Math.min(fallSpeed, maxFall));
  } else {
    body.vx = moveDir * stats.speed * speedMultiplier + belt;
    body.vy = Math.min(body.vy + cfg.gravity * dt, maxFall);
  }

  body.x += body.vx * dt;
  for (const solid of world.solids) {
    if (!overlaps(hitbox(body, stats), solid)) continue;
    if (body.vx > 0) body.x = solid.x - half;
    else if (body.vx < 0) body.x = solid.x + solid.w + half;
    body.vx = 0;
  }
  body.x = clamp(body.x, half, world.stageWidth - half);

  const previousBottom = body.y;
  body.y += body.vy * dt;
  body.grounded = false;
  body.groundPlatform = null;
  for (const solid of world.solids) {
    if (!overlaps(hitbox(body, stats), solid)) continue;
    if (body.vy > 0) {
      body.y = solid.y;
      body.grounded = true;
    } else if (body.vy < 0) {
      body.y = solid.y + solid.h + stats.height;
    }
    body.vy = 0;
  }
  if (body.vy >= 0 && !body.grounded) {
    const left = body.x - half;
    const right = body.x + half;
    const own = scaffoldTop(body, stats);
    const oneWay: [number | null, Rect][] = [
      ...world.platforms.map((r, i): [number | null, Rect] => [i, r]),
      ...world.backs.map((r): [number | null, Rect] => [null, r]),
      ...(own ? [[null, own] as [number | null, Rect]] : []),
    ];
    for (const [index, top] of oneWay) {
      const horizontal = left < top.x + top.w - EPS && right > top.x + EPS;
      if (horizontal && previousBottom <= top.y + EPS && body.y >= top.y) {
        body.y = top.y;
        body.vy = 0;
        body.grounded = true;
        body.groundPlatform = index;
        break;
      }
    }
  }
  if (body.grounded) {
    body.dashAvailable = true;
    body.glideTime = 0;
    body.coyote = cfg.coyoteTime;
  }

  if (body.vy >= 0) {
    const box = hitbox(body, stats);
    const spring = (world.springs ?? []).find((s) => overlaps(box, s));
    if (spring) {
      body.vy = -spring.power;
      body.grounded = false;
      body.groundPlatform = null;
      body.coyote = 0;
      body.jumpBuffer = 0;
      body.dashAvailable = true;
      body.glideTime = 0;
      events.sprung = true;
    }
  }
  return events;
}
