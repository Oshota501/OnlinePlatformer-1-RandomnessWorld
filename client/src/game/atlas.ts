// Loads the texture atlases in client/public/textures/ and picks animation
// frames. Atlas images are drawn at 2x (meta.scale "2"); PixiJS reports
// texture sizes in 1x units, so 40 texture units make one tile.

import { Assets, type Spritesheet, type Texture } from "pixi.js";

export const ATLAS_PX_PER_TILE = 40;

interface Timing {
  durationsMs: number[];
  loop: boolean;
}

export interface Atlas {
  characters: Spritesheet;
  props: Spritesheet;
  terrain: Spritesheet;
  timing: Record<string, Timing>;
}

export async function loadAtlas(): Promise<Atlas> {
  const [characters, props, terrain] = await Promise.all(
    ["characters", "props", "terrain"].map((name) => Assets.load<Spritesheet>(`/textures/${name}.json`)),
  );
  const timing: Record<string, Timing> = {};
  for (const sheet of [characters, props, terrain]) {
    const meta = sheet.data.meta as { animationTiming?: Record<string, Timing> };
    Object.assign(timing, meta.animationTiming ?? {});
  }
  return { characters, props, terrain, timing };
}

/** Frame index of an animation at `elapsedMs`. */
export function frameIndex(timing: Timing | undefined, frames: number, elapsedMs: number): number {
  if (!timing || timing.durationsMs.length === 0) return 0;
  const durations = timing.durationsMs;
  const total = durations.reduce((a, b) => a + b, 0);
  let t = timing.loop ? elapsedMs % total : Math.min(elapsedMs, total - 1);
  for (let i = 0; i < durations.length && i < frames; i++) {
    if (t < durations[i]) return i;
    t -= durations[i];
  }
  return Math.min(durations.length, frames) - 1;
}

export function animationFrame(sheet: Spritesheet, atlas: Atlas, key: string, elapsedMs: number): Texture {
  const frames = sheet.animations[key];
  return frames[frameIndex(atlas.timing[key], frames.length, elapsedMs)];
}
