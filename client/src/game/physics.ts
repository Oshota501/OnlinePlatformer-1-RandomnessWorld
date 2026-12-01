// Character movement for client-side prediction. Mirrors
// `server/src/physics.rs`; both are checked with content/tests/physics-cases.json.

import type { AbilityDef, Body, CharacterDef, GameConfig, Rect } from "../content.ts";

const EPS = 1e-6;

export type AbilityKind =
  | { kind: "brace"; duration: number; cooldown: number }
  | { kind: "airDash"; duration: number; speed: number };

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
}

export interface World {
  solids: Rect[];
  platforms: Rect[];
  platformDeltas: [number, number][];
  backs: Rect[];
  stageWidth: number;
}

export function statsFrom(character: CharacterDef, ability: AbilityDef): Stats {
  return {
    width: character.width,
    height: character.height,
    speed: character.speed,
    jumpVelocity: character.jumpVelocity,
    ability:
      ability.behaviorId === "brace"
        ? { kind: "brace", duration: ability.duration, cooldown: ability.cooldown }
        : { kind: "airDash", duration: ability.duration, speed: ability.speed },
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
  };
}

export function hitbox(body: Body, stats: Stats): Rect {
  return { x: body.x - stats.width / 2, y: body.y - stats.height, w: stats.width, h: stats.height };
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
}

export function step(
  body: Body,
  stats: Stats,
  input: StepInput,
  world: World,
  cfg: GameConfig,
  dt: number,
): StepEvents {
  const events: StepEvents = { jumped: false, boosted: false, abilityStarted: false };

  if (body.grounded && body.groundPlatform !== null) {
    const delta = world.platformDeltas[body.groundPlatform];
    if (delta) {
      body.x += delta[0];
      body.y += delta[1];
    }
  }

  body.abilityCooldown = Math.max(body.abilityCooldown - dt, 0);
  body.coyote = body.grounded ? cfg.coyoteTime : Math.max(body.coyote - dt, 0);
  body.jumpBuffer = input.jump ? cfg.jumpBufferTime : Math.max(body.jumpBuffer - dt, 0);
  const moveDir = Math.sign(input.moveDir);
  if (moveDir !== 0) body.facing = moveDir;

  if (input.ability) {
    const a = stats.ability;
    if (a.kind === "brace") {
      if (body.grounded && body.abilityCooldown <= 0 && body.braceTime <= 0) {
        body.braceTime = a.duration;
        body.abilityCooldown = a.cooldown;
        events.abilityStarted = true;
      }
    } else if (!body.grounded && body.dashAvailable && body.dashTime <= 0) {
      body.dashTime = a.duration;
      body.dashAvailable = false;
      events.abilityStarted = true;
    }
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

  if (body.dashTime > 0) {
    const speed = stats.ability.kind === "airDash" ? stats.ability.speed : 0;
    body.dashTime = Math.max(body.dashTime - dt, 0);
    body.vx = body.facing * speed;
    body.vy = 0;
  } else {
    body.vx = moveDir * stats.speed;
    body.vy = Math.min(body.vy + cfg.gravity * dt, cfg.maxFallSpeed);
  }

  body.x += body.vx * dt;
  const half = stats.width / 2;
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
    const oneWay: [number | null, Rect][] = [
      ...world.platforms.map((r, i): [number | null, Rect] => [i, r]),
      ...world.backs.map((r): [number | null, Rect] => [null, r]),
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
    body.coyote = cfg.coyoteTime;
  }
  return events;
}
