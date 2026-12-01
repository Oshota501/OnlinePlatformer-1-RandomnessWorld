// Runs the movement cases shared with the Rust server.
import { strict as assert } from "node:assert";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import type { AbilityDef, CharacterDef, GameConfig, Rect } from "../src/content.ts";
import { newBody, statsFrom, step, type Conveyor, type Spring } from "../src/game/physics.ts";

const contentDir = new URL("../../content/", import.meta.url);
const read = <T>(name: string): T => JSON.parse(readFileSync(new URL(name, contentDir), "utf8")) as T;

const game = read<GameConfig>("game.json");
const characters = read<CharacterDef[]>("characters.json");
const abilities = read<AbilityDef[]>("abilities.json");

interface Case {
  name: string;
  character: string;
  start: [number, number];
  solids: Rect[];
  backs?: Rect[];
  springs?: Spring[];
  conveyors?: Conveyor[];
  inputs: {
    ticks: number;
    moveDir?: number;
    jump?: boolean;
    ability?: boolean;
    jumpMultiplier?: number;
    speedMultiplier?: number;
    fallSpeedCap?: number;
  }[];
  expect: { x: number; y: number; vx: number; vy: number; grounded: boolean };
}

for (const c of read<Case[]>("tests/physics-cases.json")) {
  test(c.name, () => {
    const character = characters.find((ch) => ch.id === c.character)!;
    const ability = abilities.find((a) => a.id === character.abilityId)!;
    const stats = statsFrom(character, ability);
    const body = newBody(c.start[0], c.start[1]);
    const world = {
      solids: c.solids,
      platforms: [],
      platformDeltas: [],
      backs: c.backs ?? [],
      springs: c.springs ?? [],
      conveyors: c.conveyors ?? [],
      stageWidth: game.stageWidth,
    };
    const dt = 1 / game.tickRate;
    for (const segment of c.inputs) {
      for (let tick = 0; tick < segment.ticks; tick++) {
        step(
          body,
          stats,
          {
            moveDir: segment.moveDir ?? 0,
            jump: (segment.jump ?? false) && tick === 0,
            ability: (segment.ability ?? false) && tick === 0,
            jumpMultiplier: segment.jumpMultiplier ?? 0,
            speedMultiplier: segment.speedMultiplier ?? 0,
            fallSpeedCap: segment.fallSpeedCap ?? 0,
          },
          world,
          game,
          dt,
        );
      }
    }
    for (const key of ["x", "y", "vx", "vy"] as const) {
      assert.ok(Math.abs(body[key] - c.expect[key]) < 1e-9, `${key}: ${body[key]} != ${c.expect[key]}`);
    }
    assert.equal(body.grounded, c.expect.grounded);
  });
}
