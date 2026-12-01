// In-game client: input, own-movement prediction, interpolation of teammates
// and moving parts, HUD and shop UI.

import { describe } from "../api.ts";
import {
  itemUse,
  type ActiveEffect,
  type Body,
  type CharacterDef,
  type ClientContent,
  type GameSnapshot,
  type PlatformKind,
  type PlayerSnapshot,
  type Rect,
  type StageBegin,
  type StageLayout,
} from "../content.ts";
import type { Connection } from "../net.ts";
import { hitbox, overlaps, scaffoldTop, statsFrom, step, type Stats, type StepInput, type World } from "./physics.ts";
import type { DrawPlayer, StageRenderer } from "./renderer.ts";

const INTERP_DELAY_TICKS = 6; // 100 ms behind the newest server state
const MOVE_RESEND_MS = 100;
const MAX_HISTORY = 180;

interface HistoryEntry {
  seq: number;
  input: StepInput;
}

interface TimedSnapshot {
  tick: number;
  snapshot: GameSnapshot;
}

interface PlatformSim {
  kind: PlatformKind;
  forward: boolean;
  present: boolean;
  shaking: boolean;
  x: number;
  y: number;
  ox: number;
  oy: number;
  dx: number;
  dy: number;
  speed: number;
  progress: number;
  active: boolean;
  delta: [number, number];
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export class GameSession {
  private stage: StageBegin | null = null;
  private layout: StageLayout | null = null;
  private solids: Rect[] = [];
  private buffer: TimedSnapshot[] = [];
  private latest: GameSnapshot | null = null;
  private clockOffset: number | null = null;
  private readonly tickMs: number;
  private readonly characters = new Map<string, CharacterDef>();
  private readonly stats = new Map<string, Stats>();

  // Prediction
  private predicted: Body | null = null;
  private platforms: PlatformSim[] = [];
  private history: HistoryEntry[] = [];
  private seq = 0;
  private accumulator = 0;
  private lastFrame = 0;
  private sentMove = 0;
  private sentMoveAt = 0;
  private queuedJump = false;
  private queuedAbility = false;
  private smoothX = 0;
  private smoothY = 0;

  // UI state
  private keys = new Set<string>();
  private locked = true;
  private paused = false;
  private shopOpen: string | null = null;
  private menuOpen = false;
  private toastTimer: number | undefined;
  private previousItem: string | null = null;
  private previousArmed = false;
  private previousEffects: ActiveEffect[] = [];
  private previousRescued = false;
  private running = false;
  private names = new Map<number, string>();
  private tagElements = new Map<number, HTMLSpanElement>();

  constructor(
    private readonly content: ClientContent,
    private readonly renderer: StageRenderer,
    private readonly connection: Connection,
    private readonly selfId: number,
    private readonly onLeaveRequest: () => void,
  ) {
    this.tickMs = 1000 / content.game.tickRate;
    for (const c of content.characters) {
      this.characters.set(c.id, c);
      const ability = content.abilities.find((a) => a.id === c.abilityId);
      if (ability) this.stats.set(c.id, statsFrom(c, ability));
    }
    this.bindDom();
  }

  // ---------------------------------------------------------------- lifecycle

  start(): void {
    if (this.running) return;
    this.running = true;
    window.addEventListener("keydown", this.onKeyDown);
    window.addEventListener("keyup", this.onKeyUp);
    window.addEventListener("blur", this.releaseKeys);
    this.lastFrame = performance.now();
    requestAnimationFrame(this.frame);
  }

  stop(): void {
    this.running = false;
    window.removeEventListener("keydown", this.onKeyDown);
    window.removeEventListener("keyup", this.onKeyUp);
    window.removeEventListener("blur", this.releaseKeys);
    this.closeShop();
    this.setMenu(false);
    $("name-tags").replaceChildren();
    this.tagElements.clear();
  }

  setNames(names: Map<number, string>): void {
    this.names = names;
  }

  setPaused(paused: boolean, remainingMs: number | null): void {
    this.paused = paused;
    const overlay = $("overlay-reconnect");
    overlay.hidden = !paused;
    if (paused) {
      const seconds = remainingMs === null ? "" : `（残り${Math.ceil(remainingMs / 1000)}秒）`;
      $("reconnect-text").textContent = `仲間の再接続を待っています${seconds}`;
      this.releaseKeys();
    }
  }

  showLoading(): void {
    this.locked = true;
    $("overlay-loading").hidden = false;
  }

  beginStage(begin: StageBegin): void {
    this.stage = begin;
    this.layout = begin.layout;
    this.solids = begin.layout.solids.map(({ x, y, w, h }) => ({ x, y, w, h }));
    this.buffer = [];
    this.clockOffset = null;
    this.history = [];
    this.seq = 0;
    this.sentMove = 0;
    this.queuedJump = false;
    this.queuedAbility = false;
    this.predicted = null;
    this.smoothX = this.smoothY = 0;
    this.platforms = begin.layout.platforms.map((p) => ({
      kind: p.kind,
      forward: true,
      present: true,
      shaking: false,
      x: p.x,
      y: p.y,
      ox: p.x,
      oy: p.y,
      dx: p.dx,
      dy: p.dy,
      speed: p.speed,
      progress: 0,
      active: p.kind === "loop",
      delta: [0, 0],
    }));
    this.closeShop();
    this.renderer.loadStage(begin.layout);
    this.applySnapshot(begin.snapshot);
    this.locked = false;
    $("overlay-loading").hidden = true;
    $("overlay-clear").hidden = true;
    $("hud-stage").textContent = `${begin.stageNumber} / ${begin.totalStages}`;
  }

  stageCleared(cleared: number, stageNumber: number): void {
    this.locked = true;
    this.releaseKeys();
    this.closeShop();
    $("clear-text").textContent = `ステージ${stageNumber} クリア！（クリア済み ${cleared}）`;
    $("overlay-clear").hidden = false;
  }

  // ---------------------------------------------------------------- network

  applySnapshot(snapshot: GameSnapshot): void {
    if (!this.stage || snapshot.stageId !== this.stage.stageId) return;
    const now = performance.now();
    const estimate = now - snapshot.tick * this.tickMs;
    if (this.clockOffset === null || estimate < this.clockOffset) this.clockOffset = estimate;
    else this.clockOffset += (estimate - this.clockOffset) * 0.02;
    this.buffer.push({ tick: snapshot.tick, snapshot });
    if (this.buffer.length > 30) this.buffer.shift();
    this.latest = snapshot;
    this.reconcile(snapshot);
    this.updateHud(snapshot);
  }

  buyResult(result: string): void {
    this.toast(describe(result));
  }

  private reconcile(snapshot: GameSnapshot): void {
    const me = snapshot.players.find((p) => p.id === this.selfId);
    const stats = me && this.stats.get(me.characterId);
    if (!me || !stats || !me.alive) {
      this.predicted = null;
      this.history = [];
      return;
    }
    const before = this.predicted ? { x: this.predicted.x, y: this.predicted.y } : null;
    const body: Body = { ...me.body };
    for (const [i, p] of snapshot.platforms.entries()) {
      const sim = this.platforms[i];
      if (!sim) continue;
      sim.x = p.x;
      sim.y = p.y;
      sim.active = p.active;
      sim.progress = p.progress;
      sim.forward = p.forward;
      sim.present = p.present;
      sim.shaking = p.shaking;
    }
    this.history = this.history.filter((h) => h.seq > snapshot.ackSeq);
    for (const entry of this.history) {
      this.stepPlatforms();
      step(body, stats, entry.input, this.world(), this.content.game, this.tickMs / 1000);
    }
    this.predicted = body;
    if (before) {
      const dx = before.x - body.x;
      const dy = before.y - body.y;
      if (Math.hypot(dx, dy) < 2) {
        this.smoothX += dx;
        this.smoothY += dy;
      } else {
        this.smoothX = this.smoothY = 0;
      }
    }
  }

  // ---------------------------------------------------------------- simulation

  private world(): World {
    const backs: Rect[] = [];
    for (const p of this.renderPlayers(false)) {
      if (p.id !== this.selfId && p.alive && p.bracing) {
        backs.push({ x: p.x - p.character.width / 2, y: p.y - p.character.height, w: p.character.width, h: 0 });
      }
    }
    for (const p of this.latest?.players ?? []) {
      if (p.id !== this.selfId && p.alive && p.scaffold) backs.push(p.scaffold);
    }
    const layout = this.layout!;
    return {
      solids: this.solids,
      platforms: this.platforms.map((p, i) => ({
        x: p.x,
        // Broken crumble platforms are moved out of reach, as on the server.
        y: p.present ? p.y : 1e6,
        w: layout.platforms[i].w,
        h: layout.platforms[i].h,
      })),
      platformDeltas: this.platforms.map((p) => p.delta),
      backs,
      springs: layout.springs,
      conveyors: layout.conveyors,
      stageWidth: this.content.game.stageWidth,
    };
  }

  private stepPlatforms(): void {
    const dt = this.tickMs / 1000;
    for (const p of this.platforms) {
      const len = Math.hypot(p.dx, p.dy) || 1e-6;
      const delta = (p.speed / len) * dt;
      if (p.kind === "loop") {
        const next = p.forward ? p.progress + delta : p.progress - delta;
        if (next >= 1) {
          p.forward = false;
          p.progress = 1;
        } else if (next <= 0) {
          p.forward = true;
          p.progress = 0;
        } else {
          p.progress = next;
        }
      } else if (p.kind === "signal") {
        p.progress = p.active ? Math.min(p.progress + delta, 1) : Math.max(p.progress - delta, 0);
      }
      const x = p.ox + p.dx * p.progress;
      const y = p.oy + p.dy * p.progress;
      p.delta = [x - p.x, y - p.y];
      p.x = x;
      p.y = y;
    }
  }

  private inputBlocked(): boolean {
    return this.locked || this.paused || this.shopOpen !== null || this.menuOpen;
  }

  private moveDir(): number {
    if (this.inputBlocked()) return 0;
    const left = this.keys.has("ArrowLeft") || this.keys.has("KeyA");
    const right = this.keys.has("ArrowRight") || this.keys.has("KeyD");
    return left === right ? 0 : left ? -1 : 1;
  }

  private fixedStep(now: number): void {
    if (!this.stage || this.locked || this.paused) return;
    const stageId = this.stage.stageId;
    const move = this.moveDir();
    if (move !== this.sentMove || (move !== 0 && now - this.sentMoveAt >= MOVE_RESEND_MS)) {
      this.seq += 1;
      this.connection.send("player.input", { stageId, seq: this.seq, move });
      this.sentMove = move;
      this.sentMoveAt = now;
    }
    const me = this.latest?.players.find((p) => p.id === this.selfId);
    const stats = me && this.stats.get(me.characterId);
    if (!this.predicted || !me || !stats) {
      this.queuedJump = this.queuedAbility = false;
      return;
    }
    const multiplier =
      me.item && me.itemArmed
        ? (this.content.items.find((i) => i.id === me.item)?.jumpMultiplier ?? 1)
        : 1;
    let speedMultiplier = 1;
    let fallSpeedCap = 0;
    for (const effect of me.effects) {
      const item = this.content.items.find((i) => i.id === effect.itemId);
      if (item?.behaviorId === "speed_boost") speedMultiplier *= item.speedMultiplier;
      if (item?.behaviorId === "slow_fall") {
        fallSpeedCap = fallSpeedCap > 0 ? Math.min(fallSpeedCap, item.fallSpeedCap) : item.fallSpeedCap;
      }
    }
    const input: StepInput = {
      moveDir: move,
      jump: this.queuedJump,
      ability: this.queuedAbility,
      jumpMultiplier: multiplier,
      speedMultiplier,
      fallSpeedCap,
    };
    this.queuedJump = this.queuedAbility = false;
    this.stepPlatforms();
    step(this.predicted, stats, input, this.world(), this.content.game, this.tickMs / 1000);
    this.history.push({ seq: this.seq, input });
    if (this.history.length > MAX_HISTORY) this.history.shift();
  }

  private action(action: "jump" | "ability" | "armItem"): void {
    if (!this.stage || this.inputBlocked()) return;
    this.seq += 1;
    this.connection.send("player.action", { stageId: this.stage.stageId, seq: this.seq, action });
    if (action === "jump") this.queuedJump = true;
    if (action === "ability") this.queuedAbility = true;
  }

  private frame = (now: number): void => {
    if (!this.running) return;
    const elapsed = Math.min(now - this.lastFrame, 250);
    this.lastFrame = now;
    this.accumulator += elapsed;
    while (this.accumulator >= this.tickMs) {
      this.fixedStep(now);
      this.accumulator -= this.tickMs;
    }
    this.smoothX *= 0.85;
    this.smoothY *= 0.85;
    this.draw(now);
    requestAnimationFrame(this.frame);
  };

  // ---------------------------------------------------------------- drawing

  /** Remote state at the interpolation time; the local player uses prediction. */
  private renderPlayers(usePrediction = true): DrawPlayer[] {
    const latest = this.latest;
    if (!latest) return [];
    const renderTick =
      this.clockOffset === null
        ? latest.tick
        : (performance.now() - this.clockOffset) / this.tickMs - INTERP_DELAY_TICKS;
    let a: TimedSnapshot | undefined;
    let b: TimedSnapshot | undefined;
    for (const entry of this.buffer) {
      if (entry.tick <= renderTick) a = entry;
      else {
        b = entry;
        break;
      }
    }
    const t = a && b ? (renderTick - a.tick) / (b.tick - a.tick) : 0;
    const from = a?.snapshot ?? b?.snapshot ?? latest;
    const to = b?.snapshot ?? from;
    const result: DrawPlayer[] = [];
    for (const p of latest.players) {
      const character = this.characters.get(p.characterId);
      const stats = this.stats.get(p.characterId);
      if (!character || !stats) continue;
      let x: number;
      let y: number;
      let src: PlayerSnapshot = p;
      if (p.id === this.selfId && usePrediction && this.predicted) {
        x = this.predicted.x + this.smoothX;
        y = this.predicted.y + this.smoothY;
        const body = this.predicted;
        result.push({
          id: p.id,
          character,
          x,
          y,
          facing: body.facing,
          alive: p.alive,
          bracing: body.braceTime > 0,
          dashing: body.dashTime > 0,
          gliding: body.glideTime > 0,
          rescued: p.rescued,
          effects: p.effects.map((e) => e.itemId),
          grounded: body.grounded,
          vx: body.vx,
          vy: body.vy,
          isSelf: true,
          hitbox: hitbox({ ...body, x, y }, stats),
        });
        continue;
      }
      const pa = from.players.find((q) => q.id === p.id) ?? p;
      const pb = to.players.find((q) => q.id === p.id) ?? pa;
      const teleport = Math.hypot(pb.x - pa.x, pb.y - pa.y) > 3 || pa.alive !== pb.alive;
      x = teleport ? pb.x : pa.x + (pb.x - pa.x) * t;
      y = teleport ? pb.y : pa.y + (pb.y - pa.y) * t;
      src = t < 0.5 ? pa : pb;
      result.push({
        id: p.id,
        character,
        x,
        y,
        facing: src.facing,
        alive: src.alive,
        bracing: src.bracing > 0,
        dashing: src.dashing,
        gliding: src.gliding,
        rescued: p.rescued,
        effects: p.effects.map((e) => e.itemId),
        grounded: src.grounded,
        vx: src.vx,
        vy: src.vy,
        isSelf: p.id === this.selfId,
        hitbox: { x: x - stats.width / 2, y: y - stats.height, w: stats.width, h: stats.height },
      });
    }
    return result;
  }

  private draw(now: number): void {
    const latest = this.latest;
    if (!latest || !this.layout) {
      this.renderer.render();
      return;
    }
    const players = this.renderPlayers();
    const platforms = new Map<string, { x: number; y: number; present: boolean; shaking: boolean }>();
    this.layout.platforms.forEach((p, i) => {
      const sim = this.platforms[i];
      platforms.set(
        p.id,
        sim
          ? { x: sim.x, y: sim.y, present: sim.present, shaking: sim.shaking }
          : { x: p.x, y: p.y, present: true, shaking: false },
      );
    });
    const scaffolds: Rect[] = [];
    for (const p of latest.players) {
      const stats = this.stats.get(p.characterId);
      const own = p.id === this.selfId && this.predicted && stats ? scaffoldTop(this.predicted, stats) : p.scaffold;
      if (p.alive && own) scaffolds.push(own);
    }
    this.renderer.draw({
      platforms,
      scaffolds,
      pressedSwitches: new Set(latest.pressedSwitches),
      collectedCoins: new Set(latest.collectedCoins),
      shopStock: new Map(latest.shops.map((s) => [s.id, s.stock])),
      players,
      time: now / 1000,
    });
    this.renderer.render();
    this.updateNameTags(players, latest);
    this.updateShopAvailability(latest);
  }

  private updateNameTags(players: DrawPlayer[], latest: GameSnapshot): void {
    const container = $("name-tags");
    const { stageWidth, stageHeight } = this.content.game;
    for (const p of players) {
      let tag = this.tagElements.get(p.id);
      if (!tag) {
        tag = document.createElement("span");
        container.append(tag);
        this.tagElements.set(p.id, tag);
      }
      const snap = latest.players.find((q) => q.id === p.id);
      const name = this.names.get(p.id) ?? `P${p.id}`;
      const label = p.isSelf ? `▼ ${name}（自分）` : `${name}（仲間）`;
      let x = p.x;
      let y = p.y - p.character.drawHeight - 0.15;
      let text = label;
      if (snap && !snap.alive) {
        const spawn = this.layout?.spawns[latest.players.indexOf(snap)] ?? [p.x, 15];
        x = spawn[0];
        y = spawn[1] - 1;
        text = `${label} 復帰まで ${snap.respawnIn.toFixed(1)}秒`;
      }
      tag.textContent = text;
      tag.className = p.isSelf ? "me" : "";
      tag.style.left = `${(x / stageWidth) * 100}%`;
      tag.style.top = `${(y / stageHeight) * 100}%`;
    }
  }

  // ---------------------------------------------------------------- HUD & shop

  private updateHud(snapshot: GameSnapshot): void {
    $("hud-cleared").textContent = String(snapshot.clearedStages);
    $("hud-coins").textContent = String(snapshot.coins);
    const me = snapshot.players.find((p) => p.id === this.selfId);
    if (!me) return;
    const character = this.characters.get(me.characterId);
    const ability = this.content.abilities.find((a) => a.id === character?.abilityId);
    $("hud-character").textContent = `${character?.name ?? ""}`;
    $("hud-ability").textContent = ability ? abilityStatus(ability.behaviorId, ability.name, me) : "";
    this.setIcon("hud-ability-icon", ability?.id ?? null, false);
    this.setIcon("hud-item-icon", me.item, !me.itemArmed);
    const itemName = (id: string) => this.content.items.find((i) => i.id === id)?.name ?? id;
    const item = me.item ? this.content.items.find((i) => i.id === me.item) : null;
    let itemText = "所持品：なし";
    if (item) {
      const use = itemUse(item);
      const hint =
        use === "arm"
          ? me.itemArmed
            ? "（待機中・次の地上ジャンプで使用）"
            : "（Qで待機）"
          : use === "activate"
            ? "（Qで使う）"
            : "（持っているだけで効果）";
      itemText = `所持品：${item.name}${hint}`;
    }
    const effects = me.effects.map((e) => `${itemName(e.itemId)} 残り${e.remaining.toFixed(1)}秒`);
    if (effects.length) itemText += `／効果中：${effects.join("・")}`;
    $("hud-item").textContent = itemText;
    const started = me.effects.find((e) => !this.previousEffects.some((p) => p.itemId === e.itemId));
    if (me.rescued && !this.previousRescued) {
      this.toast("救助バルーンで足場に戻りました！");
    } else if (started) {
      this.toast(`${itemName(started.itemId)}を使いました！`);
    } else if (this.previousItem && !me.item && this.previousArmed && me.alive) {
      this.toast(`${itemName(this.previousItem)}を使いました！`);
    } else if (me.itemArmed && !this.previousArmed && me.item) {
      this.toast(`${itemName(me.item)}を待機させました。`);
    } else if (!me.itemArmed && this.previousArmed && me.item && !me.alive) {
      this.toast("落下したため待機を解除しました。");
    }
    this.previousItem = me.item;
    this.previousArmed = me.itemArmed;
    this.previousEffects = me.effects;
    this.previousRescued = me.rescued;
    const rtt = this.connection.rtt;
    $("hud-ping").textContent = rtt === null ? "" : `通信 ${Math.round(rtt)} ms`;
    if (this.shopOpen) this.renderShop();
  }

  private setIcon(id: string, key: string | null, dim: boolean): void {
    const el = $(id);
    const frame = key ? this.renderer.iconFrame(key) : null;
    el.hidden = frame === null;
    if (!frame) return;
    // Frames are in 1x units, matching the 512 px background size of the 2x atlas.
    el.style.backgroundPosition = `-${frame.x}px -${frame.y}px`;
    el.style.opacity = dim ? "0.6" : "1";
  }

  private shopInRange(): string | null {
    const latest = this.latest;
    const layout = this.layout;
    if (!latest || !layout || this.locked) return null;
    const me = latest.players.find((p) => p.id === this.selfId);
    const stats = me && this.stats.get(me.characterId);
    if (!me || !me.alive || !stats) return null;
    const body = this.predicted ?? me.body;
    const box = hitbox(body, stats);
    const range = this.content.game.shopRange;
    for (const shop of layout.shops) {
      const area = { x: shop.x - range, y: shop.y - range, w: shop.w + range * 2, h: shop.h + range * 2 };
      if (overlaps(box, area)) return shop.id;
    }
    return null;
  }

  private updateShopAvailability(_latest: GameSnapshot): void {
    const shop = this.shopInRange();
    $("btn-shop").hidden = shop === null || this.shopOpen !== null;
    if (this.shopOpen && shop !== this.shopOpen) this.closeShop();
  }

  private openShop(): void {
    const shop = this.shopInRange();
    if (!shop) return;
    this.shopOpen = shop;
    this.releaseKeys();
    $("shop-panel").hidden = false;
    this.renderShop();
    $<HTMLButtonElement>("btn-buy").focus();
  }

  private closeShop(): void {
    if (this.shopOpen === null) return;
    this.shopOpen = null;
    $("shop-panel").hidden = true;
    (document.activeElement as HTMLElement | null)?.blur();
  }

  private shopBlocker(): string | null {
    const latest = this.latest;
    const shop = this.layout?.shops.find((s) => s.id === this.shopOpen);
    if (!latest || !shop) return "OUT_OF_RANGE";
    const stock = latest.shops.find((s) => s.id === shop.id)?.stock ?? 0;
    const me = latest.players.find((p) => p.id === this.selfId);
    if (stock <= 0) return "SOLD_OUT";
    if (me?.item) return "SLOT_FULL";
    if (latest.coins < shop.price) return "INSUFFICIENT_COINS";
    return null;
  }

  private renderShop(): void {
    const latest = this.latest;
    const shop = this.layout?.shops.find((s) => s.id === this.shopOpen);
    if (!latest || !shop) return;
    const item = this.content.items.find((i) => i.id === shop.itemId);
    $("shop-item-name").textContent = item?.name ?? shop.itemId;
    $("shop-item-desc").textContent = item?.description ?? "";
    $("shop-price").textContent = String(shop.price);
    $("shop-balance").textContent = String(latest.coins);
    const stock = latest.shops.find((s) => s.id === shop.id)?.stock ?? 0;
    $("shop-stock").textContent = stock > 0 ? String(stock) : "在庫切れ";
    const blocker = this.shopBlocker();
    $("shop-reason").textContent = blocker ? describe(blocker) : "";
    $<HTMLButtonElement>("btn-buy").disabled = blocker !== null;
  }

  private buy(): void {
    const shop = this.layout?.shops.find((s) => s.id === this.shopOpen);
    if (!shop || !this.stage) return;
    this.connection.send("shop.buy", {
      stageId: this.stage.stageId,
      requestId: crypto.randomUUID(),
      shopInstanceId: shop.id,
      itemId: shop.itemId,
    });
  }

  private toast(text: string): void {
    const el = $("hud-toast");
    el.textContent = text;
    window.clearTimeout(this.toastTimer);
    this.toastTimer = window.setTimeout(() => (el.textContent = ""), 2500);
  }

  private setMenu(open: boolean): void {
    this.menuOpen = open;
    $("overlay-menu").hidden = !open;
    $("leave-confirm").hidden = true;
    if (open) {
      this.releaseKeys();
      $<HTMLButtonElement>("btn-menu-close").focus();
    }
  }

  // ---------------------------------------------------------------- input

  private releaseKeys = (): void => {
    this.keys.clear();
  };

  private onKeyDown = (event: KeyboardEvent): void => {
    if (event.code === "Escape") {
      event.preventDefault();
      if (this.shopOpen) this.closeShop();
      else this.setMenu(!this.menuOpen);
      return;
    }
    if (event.code === "F3") {
      event.preventDefault();
      this.renderer.showHitboxes = !this.renderer.showHitboxes;
      return;
    }
    // Let focused dialog buttons handle Space/Enter/Tab themselves.
    if (this.shopOpen || this.menuOpen) return;
    const gameKeys = ["Space", "ShiftLeft", "ShiftRight", "KeyQ", "KeyE", "ArrowLeft", "ArrowRight", "KeyA", "KeyD", "ArrowUp", "ArrowDown"];
    if (gameKeys.includes(event.code)) event.preventDefault();
    if (event.repeat) return;
    this.keys.add(event.code);
    switch (event.code) {
      case "Space":
        this.action("jump");
        break;
      case "ShiftLeft":
      case "ShiftRight":
        this.action("ability");
        break;
      case "KeyQ":
        this.action("armItem");
        break;
      case "KeyE":
        this.openShop();
        break;
    }
  };

  private onKeyUp = (event: KeyboardEvent): void => {
    this.keys.delete(event.code);
  };

  private bindDom(): void {
    $("btn-shop").onclick = () => this.openShop();
    $("btn-shop-close").onclick = () => this.closeShop();
    $("btn-buy").onclick = () => this.buy();
    $("btn-menu-close").onclick = () => this.setMenu(false);
    $("btn-menu-leave").onclick = () => {
      $("leave-confirm").hidden = false;
      $<HTMLButtonElement>("btn-leave-no").focus();
    };
    $("btn-leave-no").onclick = () => {
      $("leave-confirm").hidden = true;
    };
    $("btn-leave-yes").onclick = () => {
      this.setMenu(false);
      this.onLeaveRequest();
    };
  }
}

/** HUD line for the own ability, by behavior. */
export function abilityStatus(behavior: string, name: string, me: PlayerSnapshot): string {
  switch (behavior) {
    case "brace":
      return me.bracing > 0
        ? `● ${name}：発動中 ${me.bracing.toFixed(1)}秒`
        : me.abilityCooldown > 0
          ? `○ ${name}：再使用まで ${me.abilityCooldown.toFixed(1)}秒`
          : `● ${name}：使用可（Shift）`;
    case "scaffold":
      return me.scaffold
        ? `● ${name}：設置中 ${me.body.scaffoldTime.toFixed(1)}秒`
        : me.abilityCooldown > 0
          ? `○ ${name}：再使用まで ${me.abilityCooldown.toFixed(1)}秒`
          : `● ${name}：使用可（空中で Shift）`;
    case "double_jump":
      return me.dashAvailable ? `● ${name}：使用可（空中で Space か Shift）` : `○ ${name}：着地で回復`;
    case "glide":
      return me.gliding
        ? `● ${name}：発動中`
        : me.dashAvailable
          ? `● ${name}：使用可（空中で Shift）`
          : `○ ${name}：着地で回復`;
    default:
      return me.dashing
        ? `● ${name}：発動中`
        : me.dashAvailable
          ? `● ${name}：使用可（空中で Shift）`
          : `○ ${name}：着地で回復`;
  }
}
