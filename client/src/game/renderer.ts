// PixiJS renderer. Static terrain becomes merged quad meshes uploaded once per
// stage; moving parts and characters are redrawn from synchronized state.
//
// The texture atlases in client/public/textures/ are used when they load;
// otherwise everything falls back to flat colors keyed by material ID.

import { Application, Container, Graphics, Mesh, MeshGeometry, Sprite, Texture } from "pixi.js";

import { ATLAS_PX_PER_TILE, type Atlas, animationFrame, frameIndex, loadAtlas } from "./atlas.ts";

import type { CharacterDef, Rect, StageLayout } from "../content.ts";

export const TILE = 40;
export const VIEW_WIDTH = 1280;
export const VIEW_HEIGHT = 720;

const COLORS = {
  background: 0xfafaf7,
  ground: 0xdde7ef,
  groundEdge: 0x9fb3c4,
  platform: 0xb9cfe0,
  platformEdge: 0x5f7d96,
  coin: 0xf2d88d,
  coinEdge: 0xb48a1c,
  danger: 0xe9a7a9,
  ink: 0x26313a,
  goal: 0x7fbf8f,
  spawn: 0x9fb3c4,
  shop: 0xf6e7c1,
  heavy: 0x8e9fb8,
  light: 0xf0b37e,
};

const MATERIAL_COLORS: Record<string, number> = {
  ground: COLORS.ground,
  platform: COLORS.platform,
  conveyor: 0xc9ced6,
  crumble: 0xe6cfa8,
  lift: 0xc8e5dc,
};

/** Per-stage look: page background and a tint multiplied into the terrain. */
export interface Theme {
  name: string;
  background: number;
  terrain: number;
  accent: number;
}

export const THEMES: Record<string, Theme> = {
  meadow: { name: "草原", background: 0xf3f8ec, terrain: 0xd9f0c4, accent: 0x7fbf8f },
  cave: { name: "洞窟", background: 0xd9d6e3, terrain: 0xb9b1cc, accent: 0x8a7fb0 },
  snow: { name: "雪原", background: 0xf4f8fc, terrain: 0xffffff, accent: 0x9fc4e0 },
  sunset: { name: "夕焼け", background: 0xfbe8d8, terrain: 0xf7cfb0, accent: 0xe08a5c },
  factory: { name: "工場", background: 0xe8eaec, terrain: 0xc7ccd2, accent: 0x7d8896 },
};

export function themeOf(id: string | undefined): Theme {
  return THEMES[id ?? ""] ?? THEMES.meadow;
}

function hexColor(color: string, fallback: number): number {
  const n = Number.parseInt(color.replace("#", ""), 16);
  return Number.isFinite(n) ? n : fallback;
}

export interface DrawPlayer {
  id: number;
  character: CharacterDef;
  x: number;
  y: number;
  facing: number;
  alive: boolean;
  bracing: boolean;
  dashing: boolean;
  gliding: boolean;
  rescued: boolean;
  /** Item IDs with an active effect. */
  effects: string[];
  grounded: boolean;
  vx: number;
  vy: number;
  isSelf: boolean;
  hitbox: Rect;
}

export interface DrawState {
  platforms: Map<string, { x: number; y: number; present: boolean; shaking: boolean }>;
  /** Scaffold tops built by characters. */
  scaffolds: Rect[];
  pressedSwitches: Set<string>;
  collectedCoins: Set<string>;
  shopStock: Map<string, number>;
  players: DrawPlayer[];
  time: number;
}

function overlapsRect(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
}

/** Merges rectangles of the same material that share a full edge. */
export function mergeRects<T extends Rect & { material: string }>(input: T[]): (Rect & { material: string })[] {
  const rects = input.map((r) => ({ x: r.x, y: r.y, w: r.w, h: r.h, material: r.material }));
  const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;
  let merged = true;
  while (merged) {
    merged = false;
    outer: for (let i = 0; i < rects.length; i++) {
      for (let j = i + 1; j < rects.length; j++) {
        const a = rects[i];
        const b = rects[j];
        if (a.material !== b.material) continue;
        if (near(a.y, b.y) && near(a.h, b.h) && (near(a.x + a.w, b.x) || near(b.x + b.w, a.x))) {
          a.x = Math.min(a.x, b.x);
          a.w += b.w;
        } else if (near(a.x, b.x) && near(a.w, b.w) && (near(a.y + a.h, b.y) || near(b.y + b.h, a.y))) {
          a.y = Math.min(a.y, b.y);
          a.h += b.h;
        } else {
          continue;
        }
        rects.splice(j, 1);
        merged = true;
        break outer;
      }
    }
  }
  return rects;
}

/** Builds one quad mesh (4 vertices, 2 triangles per rectangle) in tile units. */
export function buildQuadGeometry(rects: Rect[]): { positions: Float32Array; uvs: Float32Array; indices: Uint32Array } {
  const positions = new Float32Array(rects.length * 8);
  const uvs = new Float32Array(rects.length * 8);
  const indices = new Uint32Array(rects.length * 6);
  rects.forEach((r, i) => {
    const p = i * 8;
    positions.set([r.x, r.y, r.x + r.w, r.y, r.x + r.w, r.y + r.h, r.x, r.y + r.h], p);
    // Per-rectangle UVs so a repeating decoration never bleeds into other atlas regions.
    uvs.set([0, 0, 1, 0, 1, 1, 0, 1], p);
    const v = i * 4;
    indices.set([v, v + 1, v + 2, v, v + 2, v + 3], i * 6);
  });
  return { positions, uvs, indices };
}

export class StageRenderer {
  readonly app = new Application();
  private world = new Container();
  private terrainLayer = new Container();
  private propLayer = new Graphics();
  private playerLayer = new Graphics();
  private debugLayer = new Graphics();
  private spriteProps = new Container();
  private spritePlayers = new Container();
  private stageResources: { destroy(): void }[] = [];
  private layout: StageLayout | null = null;
  private atlas: Atlas | null = null;
  private coinSprites = new Map<string, Sprite>();
  private shopSprites = new Map<string, Sprite>();
  private switchSprites = new Map<string, Sprite>();
  private platformSprites = new Map<string, Container>();
  private springSprites = new Map<string, Sprite>();
  private conveyorSprites = new Map<string, { sprites: Sprite[]; speed: number }>();
  private playerSprites = new Map<number, { sprite: Sprite; anim: string; since: number }>();
  showHitboxes = false;

  /** Theme of the current stage. */
  theme: Theme = THEMES.meadow;

  /** Atlas rectangle (1x units) of a props icon such as `item.jump_boost`. */
  iconFrame(key: string): { x: number; y: number } | null {
    const texture = this.atlas?.props.textures[key];
    return texture ? { x: texture.frame.x, y: texture.frame.y } : null;
  }

  get textured(): boolean {
    return this.atlas !== null;
  }

  async init(canvas: HTMLCanvasElement): Promise<void> {
    const context = canvas.getContext("webgl2", { stencil: true, antialias: true });
    if (!context) throw new Error("WebGL 2 is not available");
    await this.app.init({
      canvas,
      context,
      preference: "webgl",
      preferWebGLVersion: 2,
      width: VIEW_WIDTH,
      height: VIEW_HEIGHT,
      resolution: Math.min(window.devicePixelRatio || 1, 2),
      autoDensity: false,
      background: COLORS.background,
      antialias: true,
      autoStart: false,
      sharedTicker: false,
    });
    this.world.scale.set(TILE);
    this.world.addChild(
      this.terrainLayer,
      this.propLayer,
      this.spriteProps,
      this.playerLayer,
      this.spritePlayers,
      this.debugLayer,
    );
    this.app.stage.addChild(this.world);
    try {
      this.atlas = await loadAtlas();
    } catch (error) {
      console.warn("Texture atlases could not be loaded; using flat colors.", error);
    }
  }

  private sprite(texture: Texture, anchorX = 0, anchorY = 0): Sprite {
    const sprite = new Sprite(texture);
    sprite.anchor.set(anchorX, anchorY);
    sprite.scale.set(1 / ATLAS_PX_PER_TILE);
    return sprite;
  }

  /** Repeats a 1-tile-wide terrain frame along `width` tiles at (x, y). */
  private strip(target: Container, texture: Texture, x: number, y: number, width: number, height?: number): void {
    for (let cx = x; cx < x + width - 1e-6; cx += 1) {
      const sprite = this.sprite(texture);
      sprite.position.set(cx, y);
      sprite.width = Math.min(1, x + width - cx);
      if (height !== undefined) sprite.height = height;
      target.addChild(sprite);
    }
  }

  /** Terrain mesh split into 1-tile cells, each mapped to the fill frame's own UVs. */
  private texturedTerrain(layout: StageLayout, atlas: Atlas): void {
    const fill = atlas.terrain.textures["ground.fill"];
    const source = fill.source;
    const f = fill.frame;
    const cells: Rect[] = [];
    for (const r of mergeRects(layout.solids)) {
      for (let cy = r.y; cy < r.y + r.h - 1e-6; cy += 1) {
        for (let cx = r.x; cx < r.x + r.w - 1e-6; cx += 1) {
          cells.push({ x: cx, y: cy, w: Math.min(1, r.x + r.w - cx), h: Math.min(1, r.y + r.h - cy) });
        }
      }
    }
    const geometryData = buildQuadGeometry(cells);
    cells.forEach((c, i) => {
      const u0 = f.x / source.width;
      const v0 = f.y / source.height;
      const u1 = (f.x + f.width * c.w) / source.width;
      const v1 = (f.y + f.height * c.h) / source.height;
      geometryData.uvs.set([u0, v0, u1, v0, u1, v1, u0, v1], i * 8);
    });
    const geometry = new MeshGeometry(geometryData);
    const texture = new Texture({ source });
    const mesh = new Mesh({ geometry, texture });
    mesh.tint = this.theme.terrain;
    this.terrainLayer.addChild(mesh);
    this.stageResources.push(mesh, geometry);

    const decor = new Container();
    for (const s of layout.solids) {
      const edge = new Container();
      this.strip(edge, atlas.terrain.textures["ground.edge"], s.x, s.y, s.w);
      for (const child of edge.children) (child as Sprite).tint = this.theme.terrain;
      decor.addChild(edge);
      for (const side of [s.x, s.x + s.w]) {
        const isLeft = side === s.x;
        const covered = layout.solids.some(
          (o) =>
            o !== s &&
            o.y <= s.y + 0.01 &&
            o.y + o.h > s.y &&
            (isLeft ? Math.abs(o.x + o.w - side) < 0.01 : Math.abs(o.x - side) < 0.01),
        );
        const atWall = side <= 0.01 || side >= layout.width - 0.01;
        if (!covered && !atWall) {
          const warning = this.sprite(atlas.terrain.textures["ledge.warning"]);
          warning.width = 0.6;
          warning.position.set(isLeft ? side : side - 0.6, s.y);
          decor.addChild(warning);
        }
      }
    }
    for (const h of layout.hazards) {
      this.strip(decor, atlas.props.textures["spikes"], h.x, h.y, h.w, h.h);
    }
    for (const [x, y] of layout.spawns) {
      const spawn = this.sprite(atlas.props.textures["spawn"], 0.5, 1);
      spawn.position.set(x, y);
      decor.addChild(spawn);
    }
    const fall = new Graphics().rect(0, layout.fallY - 0.08, layout.width, 0.08).fill({ color: COLORS.danger, alpha: 0.6 });
    decor.addChild(fall);
    this.terrainLayer.addChild(decor);
    this.stageResources.push(decor);
  }

  private buildPropSprites(layout: StageLayout, atlas: Atlas): void {
    this.spriteProps.removeChildren().forEach((c) => c.destroy({ children: true }));
    this.coinSprites.clear();
    this.shopSprites.clear();
    this.switchSprites.clear();
    this.platformSprites.clear();
    this.springSprites.clear();
    this.conveyorSprites.clear();
    const props = atlas.props.textures;
    const goal = this.sprite(props["goal"], 0.5, 1);
    goal.position.set(layout.goal.x + layout.goal.w / 2, layout.goal.y + layout.goal.h);
    this.spriteProps.addChild(goal);
    for (const p of layout.platforms) {
      const container = new Container();
      const key = p.kind === "crumble" ? "crumble" : p.kind === "loop" ? "lift" : "platform";
      this.strip(container, atlas.terrain.textures[key], 0, 0, p.w, p.h);
      this.platformSprites.set(p.id, container);
      this.spriteProps.addChild(container);
    }
    for (const c of layout.conveyors) {
      const sprites: Sprite[] = [];
      const frame = atlas.terrain.animations["conveyor"][0];
      for (let cx = c.x; cx < c.x + c.w - 1e-6; cx += 1) {
        const sprite = this.sprite(frame);
        sprite.position.set(cx, c.y);
        sprite.width = Math.min(1, c.x + c.w - cx);
        sprite.height = 0.5;
        if (c.speed < 0) {
          // Mirror the belt so its arrows point the way it carries.
          sprite.anchor.set(1, 0);
          sprite.scale.x *= -1;
        }
        sprites.push(sprite);
        this.spriteProps.addChild(sprite);
      }
      this.conveyorSprites.set(c.id, { sprites, speed: c.speed });
    }
    for (const sp of layout.springs) {
      const sprite = this.sprite(props["spring.up"], 0.5, 1);
      sprite.position.set(sp.x + sp.w / 2, sp.y + sp.h);
      sprite.width = sp.w;
      this.springSprites.set(sp.id, sprite);
      this.spriteProps.addChild(sprite);
    }
    for (const sw of layout.switches) {
      const sprite = this.sprite(props["switch.up"], 0.5, 1);
      sprite.position.set(sw.x + sw.w / 2, sw.y + sw.h);
      sprite.width = sw.w;
      this.switchSprites.set(sw.id, sprite);
      this.spriteProps.addChild(sprite);
    }
    for (const shop of layout.shops) {
      const sprite = this.sprite(props["shop.open"], 0.5, 1);
      sprite.position.set(shop.x + shop.w / 2, shop.y + shop.h);
      this.shopSprites.set(shop.id, sprite);
      this.spriteProps.addChild(sprite);
    }
    for (const coin of layout.coins) {
      const sprite = this.sprite(props["coin.0"], 0.5, 0.5);
      sprite.position.set(coin.x + coin.w / 2, coin.y + coin.h / 2);
      this.coinSprites.set(coin.id, sprite);
      this.spriteProps.addChild(sprite);
    }
  }

  private drawTextured(state: DrawState, layout: StageLayout, atlas: Atlas): void {
    const props = atlas.props.textures;
    const ms = state.time * 1000;
    const g = this.propLayer;
    g.clear();
    for (const p of layout.platforms) {
      const pos = state.platforms.get(p.id) ?? { x: p.x, y: p.y, present: true, shaking: false };
      const container = this.platformSprites.get(p.id);
      if (p.kind === "crumble") {
        if (!pos.present) {
          g.rect(p.x, p.y, p.w, p.h).stroke({ width: 0.04, color: COLORS.platformEdge, alpha: 0.35 });
        }
        if (container) {
          container.visible = pos.present;
          const shake = pos.shaking ? Math.sin(ms / 25) * 0.06 : 0;
          container.position.set(pos.x + shake, pos.y);
          const key = pos.shaking ? "crumble.cracked" : "crumble";
          for (const child of container.children) (child as Sprite).texture = atlas.terrain.textures[key];
        }
        continue;
      }
      g.moveTo(p.x + p.w / 2, p.y + p.h / 2)
        .lineTo(p.x + p.dx + p.w / 2, p.y + p.dy + p.h / 2)
        .stroke({ width: 0.04, color: COLORS.platformEdge, alpha: 0.4 });
      container?.position.set(pos.x, pos.y);
    }
    const belt = atlas.terrain.animations["conveyor"];
    for (const { sprites, speed } of this.conveyorSprites.values()) {
      // Mirrored belts (speed < 0) play the same frames flipped.
      const index = frameIndex(atlas.timing["conveyor"], belt.length, ms * Math.abs(speed) / 2.5);
      for (const sprite of sprites) sprite.texture = belt[index];
    }
    for (const sp of layout.springs) {
      const sprite = this.springSprites.get(sp.id);
      const pressed = state.players.some((p) => p.alive && overlapsRect(p.hitbox, { x: sp.x, y: sp.y - 0.6, w: sp.w, h: sp.h + 0.6 }));
      if (sprite) sprite.texture = props[pressed ? "spring.down" : "spring.up"];
    }
    for (const r of state.scaffolds) this.drawScaffold(g, r, ms);
    for (const sw of layout.switches) {
      const sprite = this.switchSprites.get(sw.id);
      if (sprite) sprite.texture = props[state.pressedSwitches.has(sw.id) ? "switch.down" : "switch.up"];
    }
    for (const shop of layout.shops) {
      const sprite = this.shopSprites.get(shop.id);
      const soldOut = (state.shopStock.get(shop.id) ?? shop.stock) <= 0;
      if (sprite) sprite.texture = props[soldOut ? "shop.sold_out" : "shop.open"];
    }
    const coinFrame = animationFrame(atlas.props, atlas, "coin", ms);
    for (const coin of layout.coins) {
      const sprite = this.coinSprites.get(coin.id);
      if (!sprite) continue;
      sprite.visible = !state.collectedCoins.has(coin.id);
      sprite.texture = coinFrame;
    }

    const pg = this.playerLayer;
    pg.clear();
    const seen = new Set<number>();
    for (const p of state.players) {
      seen.add(p.id);
      let entry = this.playerSprites.get(p.id);
      if (!entry) {
        const sprite = this.sprite(Texture.EMPTY, 0.5, 1);
        this.spritePlayers.addChild(sprite);
        entry = { sprite, anim: "", since: ms };
        this.playerSprites.set(p.id, entry);
      }
      const base = p.character.id;
      let anim = `${base}.idle`;
      if (p.bracing) anim = `${base}.brace`;
      else if (p.dashing) anim = `${base}.dash`;
      else if (p.gliding) anim = `${base}.glide`;
      else if (!p.grounded) anim = `${base}.jump`;
      else if (Math.abs(p.vx) > 0.1) anim = `${base}.run`;
      if (!atlas.characters.animations[anim]) anim = `${base}.idle`;
      if (anim !== entry.anim) {
        entry.anim = anim;
        entry.since = ms;
      }
      let texture: Texture;
      if (anim.endsWith(".jump")) {
        // Rising or falling frame from the vertical speed.
        texture = atlas.characters.animations[anim][p.vy < 0 ? 0 : 1];
      } else {
        texture = animationFrame(atlas.characters, atlas, anim, ms - entry.since);
      }
      const sprite = entry.sprite;
      sprite.texture = texture;
      sprite.visible = p.alive;
      sprite.position.set(p.x, p.y);
      sprite.scale.set((p.facing < 0 ? -1 : 1) / ATLAS_PX_PER_TILE, 1 / ATLAS_PX_PER_TILE);
      if (p.alive && p.dashing) {
        for (let k = 1; k <= 3; k++) {
          pg.roundRect(p.x - p.facing * k * 0.3 - p.character.drawWidth / 2, p.y - p.character.drawHeight + 0.2, p.character.drawWidth, p.character.drawHeight - 0.2, 0.2).fill({
            color: COLORS.light,
            alpha: 0.25 / k,
          });
        }
      }
      if (p.alive) this.drawEffects(pg, p, ms);
    }
    for (const [id, entry] of this.playerSprites) {
      if (!seen.has(id)) {
        entry.sprite.destroy();
        this.playerSprites.delete(id);
      }
    }
  }

  /** A builder's scaffold: a plank with two rails. */
  private drawScaffold(g: Graphics, r: Rect, ms: number): void {
    g.rect(r.x, r.y, r.w, 0.22).fill(0xf2d88d).stroke({ width: 0.04, color: COLORS.ink });
    for (let k = 0.25; k < r.w; k += 0.5) g.rect(r.x + k - 0.03, r.y + 0.22, 0.06, 0.25).fill({ color: COLORS.ink, alpha: 0.6 });
    const glow = 0.15 + 0.1 * Math.sin(ms / 150);
    g.rect(r.x, r.y - 0.06, r.w, 0.06).fill({ color: 0xffffff, alpha: glow });
  }

  /** Small cues for item effects and the carried rescue balloon. */
  private drawEffects(g: Graphics, p: DrawPlayer, ms: number): void {
    const top = p.y - p.character.drawHeight;
    if (p.effects.includes("item.speed_shoes") && Math.abs(p.vx) > 0.1) {
      for (let k = 0; k < 3; k++) {
        const y = p.y - 0.2 - k * 0.25;
        g.moveTo(p.x - p.facing * (0.5 + k * 0.1), y)
          .lineTo(p.x - p.facing * (1.1 + k * 0.1), y)
          .stroke({ width: 0.05, color: 0xe08a5c, alpha: 0.6 });
      }
    }
    if (p.effects.includes("item.feather")) {
      for (let k = 0; k < 2; k++) {
        const t = ms / 400 + k * Math.PI;
        g.ellipse(p.x + Math.cos(t) * 0.6, top + 0.3 + Math.sin(t * 1.3) * 0.2, 0.14, 0.06).fill({ color: 0xffffff, alpha: 0.9 }).stroke({ width: 0.02, color: COLORS.ink });
      }
    }
    if (p.effects.includes("item.coin_magnet")) {
      const pulse = (ms / 600) % 1;
      g.circle(p.x, p.y - p.character.height / 2, 0.6 + pulse * 2.4).stroke({ width: 0.04, color: COLORS.coinEdge, alpha: 0.5 * (1 - pulse) });
    }
    if (p.rescued) {
      g.circle(p.x, p.y - p.character.height / 2, 1.1).stroke({ width: 0.08, color: 0xe9a7a9, alpha: 0.5 + 0.3 * Math.sin(ms / 60) });
    }
  }

  /** Uploads the static terrain of a new stage and releases the previous one. */
  loadStage(layout: StageLayout): void {
    for (const resource of this.stageResources) resource.destroy();
    this.stageResources = [];
    this.terrainLayer.removeChildren();
    this.layout = layout;
    this.theme = themeOf(layout.theme);
    this.app.renderer.background.color = this.theme.background;
    if (this.atlas) {
      this.texturedTerrain(layout, this.atlas);
      this.buildPropSprites(layout, this.atlas);
      return;
    }

    const byMaterial = new Map<string, Rect[]>();
    for (const rect of mergeRects(layout.solids)) {
      const list = byMaterial.get(rect.material) ?? [];
      list.push(rect);
      byMaterial.set(rect.material, list);
    }
    for (const [material, rects] of byMaterial) {
      const geometry = new MeshGeometry(buildQuadGeometry(rects));
      const mesh = new Mesh({ geometry, texture: Texture.WHITE });
      mesh.tint = material === "ground" ? this.theme.terrain : (MATERIAL_COLORS[material] ?? COLORS.ground);
      this.terrainLayer.addChild(mesh);
      this.stageResources.push(mesh, geometry);
    }

    // Edges and drop-off warnings, static per stage.
    const edges = new Graphics();
    for (const s of layout.solids) {
      edges.rect(s.x, s.y, s.w, 0.12).fill(COLORS.groundEdge);
      for (const side of [s.x, s.x + s.w]) {
        const isLeft = side === s.x;
        const covered = layout.solids.some(
          (o) =>
            o !== s &&
            o.y <= s.y + 0.01 &&
            o.y + o.h > s.y &&
            (isLeft ? Math.abs(o.x + o.w - side) < 0.01 : Math.abs(o.x - side) < 0.01),
        );
        const atWall = side <= 0.01 || side >= layout.width - 0.01;
        if (!covered && !atWall) {
          // Striped warning at the ledge (pattern + color).
          const x0 = isLeft ? side : side - 0.5;
          edges.rect(x0, s.y, 0.5, 0.25).fill(COLORS.danger);
          for (let k = 0; k < 3; k++) {
            edges
              .moveTo(x0 + k * 0.18, s.y + 0.25)
              .lineTo(x0 + k * 0.18 + 0.12, s.y)
              .stroke({ width: 0.04, color: COLORS.ink });
          }
        }
      }
    }
    // Fall line marker at the bottom of the screen.
    edges.rect(0, layout.fallY - 0.08, layout.width, 0.08).fill({ color: COLORS.danger, alpha: 0.6 });
    for (const [x, y] of layout.spawns) {
      edges.rect(x - 0.5, y - 0.12, 1, 0.12).fill(COLORS.spawn);
    }
    for (const h of layout.hazards) {
      for (let k = h.x; k < h.x + h.w - 1e-6; k += 0.5) {
        const w = Math.min(0.5, h.x + h.w - k);
        edges.poly([k, h.y + h.h, k + w / 2, h.y, k + w, h.y + h.h]).fill(COLORS.danger).stroke({ width: 0.03, color: COLORS.ink });
      }
    }
    this.terrainLayer.addChild(edges);
    this.stageResources.push(edges);
  }

  draw(state: DrawState): void {
    const layout = this.layout;
    if (!layout) return;
    if (this.atlas) {
      this.drawTextured(state, layout, this.atlas);
      this.drawDebug(state, layout);
      return;
    }
    const g = this.propLayer;
    g.clear();

    // Goal flag.
    const goal = layout.goal;
    g.rect(goal.x, goal.y + goal.h - 0.1, goal.w, 0.1).fill(COLORS.goal);
    const pole = goal.x + goal.w / 2;
    g.rect(pole - 0.05, goal.y + goal.h - 2.6, 0.1, 2.6).fill(COLORS.ink);
    g.poly([pole + 0.05, goal.y + goal.h - 2.6, pole + 1.1, goal.y + goal.h - 2.25, pole + 0.05, goal.y + goal.h - 1.9]).fill(
      COLORS.goal,
    );

    // Switches.
    for (const sw of layout.switches) {
      const pressed = state.pressedSwitches.has(sw.id);
      const h = pressed ? sw.h * 0.4 : sw.h;
      g.rect(sw.x, sw.y + sw.h - h, sw.w, h).fill(pressed ? COLORS.goal : COLORS.danger).stroke({ width: 0.04, color: COLORS.ink });
    }

    // Springs and conveyor belts.
    for (const sp of layout.springs) {
      g.rect(sp.x, sp.y + sp.h - 0.12, sp.w, 0.12).fill(COLORS.ink);
      for (let k = 0; k < 3; k++) {
        g.moveTo(sp.x + 0.2, sp.y + sp.h - 0.15 - k * 0.1).lineTo(sp.x + sp.w - 0.2, sp.y + sp.h - 0.2 - k * 0.1).stroke({ width: 0.04, color: COLORS.ink });
      }
      g.rect(sp.x, sp.y, sp.w, 0.1).fill(COLORS.danger);
    }
    for (const c of layout.conveyors) {
      const dir = Math.sign(c.speed) || 1;
      const shift = ((state.time * Math.abs(c.speed)) % 1) * dir;
      g.rect(c.x, c.y, c.w, 0.3).fill(0x7d8896);
      for (let k = c.x + 0.5 + shift; k < c.x + c.w - 0.2; k += 1) {
        if (k < c.x + 0.1) continue;
        g.poly([k - dir * 0.15, c.y + 0.05, k + dir * 0.15, c.y + 0.15, k - dir * 0.15, c.y + 0.25]).fill(0xfafaf7);
      }
    }
    for (const r of state.scaffolds) this.drawScaffold(g, r, state.time * 1000);

    // Moving platforms: path guide + body.
    for (const p of layout.platforms) {
      const pos = state.platforms.get(p.id) ?? { x: p.x, y: p.y, present: true, shaking: false };
      if (!pos.present) {
        g.rect(p.x, p.y, p.w, p.h).stroke({ width: 0.04, color: COLORS.platformEdge, alpha: 0.35 });
        continue;
      }
      if (p.kind !== "crumble") {
        g.moveTo(p.x + p.w / 2, p.y + p.h / 2)
          .lineTo(p.x + p.dx + p.w / 2, p.y + p.dy + p.h / 2)
          .stroke({ width: 0.04, color: COLORS.platformEdge, alpha: 0.4 });
      }
      g.rect(pos.x, pos.y, p.w, p.h).fill(MATERIAL_COLORS[p.material] ?? COLORS.platform).stroke({ width: 0.06, color: COLORS.platformEdge });
      for (let k = 0.5; k < p.w; k += 0.75) {
        g.circle(pos.x + k, pos.y + p.h / 2, 0.06).fill(COLORS.platformEdge);
      }
    }

    // Shops.
    for (const shop of layout.shops) {
      const soldOut = (state.shopStock.get(shop.id) ?? shop.stock) <= 0;
      g.rect(shop.x, shop.y + 0.3, shop.w, shop.h - 0.3).fill(COLORS.shop).stroke({ width: 0.05, color: COLORS.ink });
      g.poly([shop.x - 0.15, shop.y + 0.35, shop.x + shop.w / 2, shop.y - 0.1, shop.x + shop.w + 0.15, shop.y + 0.35]).fill(
        soldOut ? COLORS.groundEdge : COLORS.danger,
      );
      if (soldOut) {
        for (let k = 0.45; k < shop.h; k += 0.15) {
          g.moveTo(shop.x + 0.1, shop.y + k).lineTo(shop.x + shop.w - 0.1, shop.y + k).stroke({ width: 0.03, color: COLORS.ink });
        }
      } else {
        g.circle(shop.x + shop.w / 2, shop.y + 0.65, 0.18).fill(COLORS.coin).stroke({ width: 0.03, color: COLORS.coinEdge });
      }
    }

    // Coins with a simple spin.
    for (const coin of layout.coins) {
      if (state.collectedCoins.has(coin.id)) continue;
      const spin = Math.abs(Math.cos(state.time * 3 + coin.x));
      const cx = coin.x + coin.w / 2;
      const cy = coin.y + coin.h / 2;
      g.ellipse(cx, cy, Math.max(coin.w / 2 * spin, 0.05), coin.h / 2).fill(COLORS.coin).stroke({ width: 0.04, color: COLORS.coinEdge });
    }

    // Players.
    const pg = this.playerLayer;
    pg.clear();
    for (const p of state.players) {
      if (!p.alive) continue;
      const c = p.character;
      const heavy = c.id === "character.heavy";
      const color = hexColor(c.color, heavy ? COLORS.heavy : COLORS.light);
      const w = c.drawWidth;
      const h = p.bracing ? c.drawHeight * 0.85 : c.drawHeight;
      const left = p.x - w / 2;
      const top = p.y - h;
      if (p.dashing) {
        for (let k = 1; k <= 3; k++) {
          pg.roundRect(left - p.facing * k * 0.3, top + 0.2, w, h - 0.2, 0.2).fill({ color, alpha: 0.25 / k });
        }
      }
      pg.roundRect(left, top, w, h, heavy ? 0.25 : 0.3).fill(color).stroke({ width: p.isSelf ? 0.08 : 0.05, color: COLORS.ink });
      if (p.bracing) {
        // Flat back shown as a platform-like band.
        pg.rect(p.x - c.width / 2, p.y - c.height - 0.08, c.width, 0.12).fill(COLORS.platformEdge);
      }
      const eyeY = top + h * 0.3;
      pg.circle(p.x + p.facing * w * 0.22, eyeY, 0.09).fill(COLORS.ink);
      if (p.gliding) {
        pg.poly([p.x, top + 0.2, p.x - p.facing * 1.0, top + 0.6, p.x - p.facing * 0.2, top + 0.7]).fill({ color: COLORS.ink, alpha: 0.35 });
      }
      this.drawEffects(pg, p, state.time * 1000);
      if (!p.grounded && p.vy > 0 && !p.dashing) {
        pg.moveTo(left + 0.1, top + h + 0.1).lineTo(left + w - 0.1, top + h + 0.1).stroke({ width: 0.04, color: COLORS.ink, alpha: 0.3 });
      }
    }

    this.drawDebug(state, layout);
  }

  private drawDebug(state: DrawState, layout: StageLayout): void {
    const goal = layout.goal;
    const d = this.debugLayer;
    d.clear();
    if (this.showHitboxes) {
      for (const s of layout.solids) d.rect(s.x, s.y, s.w, s.h).stroke({ width: 0.03, color: 0xff0000 });
      for (const p of state.players) {
        if (p.alive) d.rect(p.hitbox.x, p.hitbox.y, p.hitbox.w, p.hitbox.h).stroke({ width: 0.03, color: 0x0000ff });
      }
      d.rect(goal.x, goal.y, goal.w, goal.h).stroke({ width: 0.03, color: 0x00aa00 });
      for (const c of layout.coins) d.rect(c.x, c.y, c.w, c.h).stroke({ width: 0.02, color: 0xaa8800 });
    }
  }

  render(): void {
    this.app.render();
  }
}
