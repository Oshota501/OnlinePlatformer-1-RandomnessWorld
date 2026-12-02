//! The run simulation: one challenge of several stages played by the team.
//! Independent from networking so tests can drive it directly.

use std::collections::HashMap;

use serde::Serialize;

use crate::{
    content::{Content, ItemUse},
    physics::{self, Body, Conveyor, Rect, Spring, Stats, StepInput, World},
    stage::{self, PlatformKind, StageLayout},
};

/// Hazard hitboxes are shrunk by this much so grazing a spike tip is forgiven.
const HAZARD_GRACE: f64 = 0.1;

/// A timed item effect started with Q.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveEffect {
    pub item_id: String,
    pub remaining: f64,
}

/// Ticks without a movement update before the move input returns to neutral (250 ms).
const MOVE_TIMEOUT_TICKS: u64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Jump,
    Ability,
    ArmItem,
}

#[derive(Debug, Clone)]
pub struct PlayerSim {
    pub id: u32,
    pub character_id: String,
    pub stats: Stats,
    pub body: Body,
    pub alive: bool,
    pub respawn_timer: f64,
    pub item: Option<String>,
    pub item_armed: bool,
    pub effects: Vec<ActiveEffect>,
    /// Feet position of the last static ground stood on (for the rescue balloon).
    pub last_safe: Option<(f64, f64)>,
    /// Ticks since the rescue balloon last brought this player back (for display).
    pub rescued_at: Option<u64>,
    pub ack_seq: u64,
    move_dir: i8,
    last_move_tick: u64,
    pending_jump: bool,
    pending_ability: bool,
    pending_arm: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    pub id: u32,
    pub character_id: String,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub facing: f64,
    pub grounded: bool,
    pub alive: bool,
    pub respawn_in: f64,
    pub bracing: f64,
    pub ability_cooldown: f64,
    pub dash_available: bool,
    pub dashing: bool,
    pub gliding: bool,
    /// Top surface of this player's scaffold while it stands.
    pub scaffold: Option<Rect>,
    pub item: Option<String>,
    pub item_armed: bool,
    pub effects: Vec<ActiveEffect>,
    /// True for one second after the rescue balloon brought the player back.
    pub rescued: bool,
    /// Full body for client reconciliation.
    pub body: Body,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSnapshot {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub active: bool,
    /// 0 at the start position, 1 at the end.
    pub progress: f64,
    /// Loop platforms: heading to the end.
    pub forward: bool,
    /// Crumble platforms: false while broken.
    pub present: bool,
    /// Crumble platforms: about to give way.
    pub shaking: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopSnapshot {
    pub id: String,
    pub stock: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSnapshot {
    pub stage_id: String,
    pub tick: u64,
    pub ack_seq: u64,
    pub coins: u32,
    pub cleared_stages: u32,
    pub players: Vec<PlayerSnapshot>,
    pub platforms: Vec<PlatformSnapshot>,
    pub pressed_switches: Vec<String>,
    pub collected_coins: Vec<String>,
    pub shops: Vec<ShopSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageBegin {
    pub stage_id: String,
    pub stage_number: u32,
    pub total_stages: u32,
    pub cleared_stages: u32,
    pub layout: StageLayout,
    pub snapshot: GameSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickOutcome {
    Continue,
    Cleared,
    TeamFell,
}

#[derive(Debug, Clone)]
struct PlatformState {
    rect: Rect,
    origin: Rect,
    progress: f64,
    delta: (f64, f64),
    active: bool,
    forward: bool,
    present: bool,
    /// Crumble: seconds until it gives way (counting once stepped on).
    crumble_in: Option<f64>,
    /// Crumble: seconds until it returns.
    return_in: f64,
}

impl PlatformState {
    /// The rectangle used for collision: broken platforms are moved far away.
    fn collision_rect(&self) -> Rect {
        if self.present {
            self.rect
        } else {
            Rect::new(self.rect.x, 1e6, self.rect.w, self.rect.h)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PurchaseKey {
    player: u32,
    stage_id: String,
    request_id: String,
}

impl std::hash::Hash for PurchaseKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.player.hash(state);
        self.stage_id.hash(state);
        self.request_id.hash(state);
    }
}

#[derive(Debug, Clone)]
struct PurchaseRecord {
    shop_id: String,
    item_id: String,
    result: &'static str,
}

#[derive(Debug)]
pub struct Run {
    pub seed: u64,
    pub templates: Vec<String>,
    pub composition: Vec<String>,
    pub stage_index: u32,
    pub cleared: u32,
    pub coins: u32,
    pub tick: u64,
    pub stage_id: String,
    pub layout: StageLayout,
    pub players: Vec<PlayerSim>,
    solids: Vec<Rect>,
    springs: Vec<Spring>,
    conveyors: Vec<Conveyor>,
    platforms: Vec<PlatformState>,
    switch_pressed: Vec<bool>,
    switch_latched: Vec<bool>,
    coin_collected: Vec<bool>,
    shop_stock: Vec<u32>,
    purchases: HashMap<PurchaseKey, PurchaseRecord>,
    dt: f64,
}

impl Run {
    /// Starts a run. `members` is `(player_id, character_id)` in slot order.
    pub fn new(content: &Content, seed: u64, members: &[(u32, String)]) -> Option<Self> {
        let composition: Vec<String> = members.iter().map(|(_, c)| c.clone()).collect();
        let templates = stage::choose_templates(
            content,
            seed,
            &composition,
            content.game.stages_per_run as usize,
        );
        if templates.is_empty() {
            return None;
        }
        let players = members
            .iter()
            .map(|(id, character_id)| {
                let character = content.characters.get(character_id)?;
                let ability = content.abilities.get(&character.ability_id)?;
                Some(PlayerSim {
                    id: *id,
                    character_id: character_id.clone(),
                    stats: Stats::from_defs(character, ability),
                    body: Body::at(0.0, 0.0),
                    alive: true,
                    respawn_timer: 0.0,
                    item: None,
                    item_armed: false,
                    effects: Vec::new(),
                    last_safe: None,
                    rescued_at: None,
                    ack_seq: 0,
                    move_dir: 0,
                    last_move_tick: 0,
                    pending_jump: false,
                    pending_ability: false,
                    pending_arm: false,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let layout = stage::generate_stage(content, seed, 0, &templates[0], &composition)?;
        let mut run = Self {
            seed,
            templates,
            composition,
            stage_index: 0,
            cleared: 0,
            coins: 0,
            tick: 0,
            stage_id: String::new(),
            layout: layout.clone(),
            players,
            solids: Vec::new(),
            springs: Vec::new(),
            conveyors: Vec::new(),
            platforms: Vec::new(),
            switch_pressed: Vec::new(),
            switch_latched: Vec::new(),
            coin_collected: Vec::new(),
            shop_stock: Vec::new(),
            purchases: HashMap::new(),
            dt: 1.0 / f64::from(content.game.tick_rate),
        };
        run.load_stage(layout);
        Some(run)
    }

    pub fn total_stages(&self) -> u32 {
        self.templates.len() as u32
    }

    fn load_stage(&mut self, layout: StageLayout) {
        self.stage_id = format!("{:x}-{}", self.seed & 0xffff_ffff, self.stage_index + 1);
        self.solids = layout.solid_rects();
        self.springs = layout.spring_list();
        self.conveyors = layout.conveyor_list();
        self.platforms = layout
            .platforms
            .iter()
            .map(|p| PlatformState {
                rect: p.rect,
                origin: p.rect,
                progress: 0.0,
                delta: (0.0, 0.0),
                active: p.kind == PlatformKind::Loop,
                forward: true,
                present: true,
                crumble_in: None,
                return_in: 0.0,
            })
            .collect();
        self.switch_pressed = vec![false; layout.switches.len()];
        self.switch_latched = vec![false; layout.switches.len()];
        self.coin_collected = vec![false; layout.coins.len()];
        self.shop_stock = layout.shops.iter().map(|s| s.stock).collect();
        for (i, player) in self.players.iter_mut().enumerate() {
            let [x, y] = layout.spawns[i % layout.spawns.len()];
            player.body = Body::at(x, y);
            player.alive = true;
            player.respawn_timer = 0.0;
            player.item_armed = false;
            player.effects.clear();
            player.last_safe = None;
            player.rescued_at = None;
            player.move_dir = 0;
            player.pending_jump = false;
            player.pending_ability = false;
            player.pending_arm = false;
        }
        self.layout = layout;
    }

    /// Moves to the next stage. Returns false when the run is complete.
    pub fn advance(&mut self, content: &Content) -> bool {
        if self.stage_index + 1 >= self.total_stages() {
            return false;
        }
        self.stage_index += 1;
        let template = self.templates[self.stage_index as usize].clone();
        let layout = stage::generate_stage(
            content,
            self.seed,
            self.stage_index,
            &template,
            &self.composition,
        )
        .expect("templates were checked when the run started");
        self.load_stage(layout);
        true
    }

    fn player_mut(&mut self, player_id: u32) -> Option<&mut PlayerSim> {
        self.players.iter_mut().find(|p| p.id == player_id)
    }

    /// Applies a movement input. Returns false if it was discarded.
    pub fn input_move(&mut self, player_id: u32, stage_id: &str, seq: u64, move_dir: i8) -> bool {
        let tick = self.tick;
        if stage_id != self.stage_id {
            return false;
        }
        let Some(player) = self.player_mut(player_id) else {
            return false;
        };
        if seq <= player.ack_seq {
            return false;
        }
        player.ack_seq = seq;
        player.move_dir = move_dir.clamp(-1, 1);
        player.last_move_tick = tick;
        true
    }

    pub fn input_action(
        &mut self,
        player_id: u32,
        stage_id: &str,
        seq: u64,
        action: Action,
    ) -> bool {
        if stage_id != self.stage_id {
            return false;
        }
        let Some(player) = self.player_mut(player_id) else {
            return false;
        };
        if seq <= player.ack_seq {
            return false;
        }
        player.ack_seq = seq;
        match action {
            Action::Jump => player.pending_jump = true,
            Action::Ability => player.pending_ability = true,
            Action::ArmItem => player.pending_arm = true,
        }
        true
    }

    /// Releases all held inputs (for example when someone disconnects).
    pub fn release_inputs(&mut self) {
        for player in &mut self.players {
            player.move_dir = 0;
            player.pending_jump = false;
            player.pending_ability = false;
            player.pending_arm = false;
        }
    }

    pub fn reset_sequences(&mut self, player_id: u32) {
        if let Some(player) = self.player_mut(player_id) {
            player.ack_seq = 0;
        }
    }

    pub fn tick(&mut self, content: &Content) -> TickOutcome {
        let dt = self.dt;
        let cfg = &content.game;
        self.tick += 1;

        // Platforms move first, driven by last tick's switch signals.
        for (i, platform) in self.platforms.iter_mut().enumerate() {
            let def = &self.layout.platforms[i];
            let length = (def.dx * def.dx + def.dy * def.dy).sqrt().max(1e-6);
            let step = def.speed / length * dt;
            match def.kind {
                PlatformKind::Signal => {
                    let active = self.layout.switches.iter().enumerate().any(|(s, sw)| {
                        sw.target == def.id && (self.switch_pressed[s] || self.switch_latched[s])
                    });
                    platform.active = active;
                    platform.progress = if active {
                        (platform.progress + step).min(1.0)
                    } else {
                        (platform.progress - step).max(0.0)
                    };
                }
                PlatformKind::Loop => {
                    platform.progress =
                        loop_progress(platform.progress, &mut platform.forward, step);
                }
                PlatformKind::Crumble => {
                    let stood_on = self
                        .players
                        .iter()
                        .any(|p| p.alive && p.body.grounded && p.body.ground_platform == Some(i));
                    if platform.present {
                        if stood_on && platform.crumble_in.is_none() {
                            platform.crumble_in = Some(def.delay);
                        }
                        if let Some(left) = platform.crumble_in.as_mut() {
                            *left -= dt;
                            if *left <= 0.0 {
                                platform.present = false;
                                platform.crumble_in = None;
                                platform.return_in = def.respawn;
                            }
                        }
                    } else {
                        platform.return_in -= dt;
                        if platform.return_in <= 0.0 {
                            platform.present = true;
                        }
                    }
                    platform.active = platform.crumble_in.is_some();
                }
            }
            let x = platform.origin.x + def.dx * platform.progress;
            let y = platform.origin.y + def.dy * platform.progress;
            platform.delta = (x - platform.rect.x, y - platform.rect.y);
            platform.rect.x = x;
            platform.rect.y = y;
        }
        let platform_rects: Vec<Rect> = self
            .platforms
            .iter()
            .map(PlatformState::collision_rect)
            .collect();
        let platform_deltas: Vec<(f64, f64)> = self.platforms.iter().map(|p| p.delta).collect();

        // One-way tops made by characters: braced backs and scaffolds.
        let backs: Vec<(u32, Rect)> = self
            .players
            .iter()
            .filter(|p| p.alive)
            .flat_map(|p| {
                let back = p.body.is_bracing().then(|| {
                    Rect::new(
                        p.body.x - p.stats.width / 2.0,
                        p.body.y - p.stats.height,
                        p.stats.width,
                        0.0,
                    )
                });
                back.into_iter()
                    .chain(p.body.scaffold(&p.stats))
                    .map(move |r| (p.id, r))
            })
            .collect();

        for player in &mut self.players {
            if !player.alive {
                player.pending_jump = false;
                player.pending_ability = false;
                player.pending_arm = false;
                continue;
            }
            if self.tick.saturating_sub(player.last_move_tick) > MOVE_TIMEOUT_TICKS {
                player.move_dir = 0;
            }
            for effect in &mut player.effects {
                effect.remaining -= dt;
            }
            player.effects.retain(|e| e.remaining > 0.0);
            if std::mem::take(&mut player.pending_arm)
                && let Some(item) = player.item.as_ref().and_then(|id| content.items.get(id))
            {
                match item.usage() {
                    ItemUse::Arm => player.item_armed = !player.item_armed,
                    ItemUse::Activate => {
                        player.effects.retain(|e| e.item_id != item.id);
                        player.effects.push(ActiveEffect {
                            item_id: item.id.clone(),
                            remaining: item.duration,
                        });
                        player.item = None;
                        player.item_armed = false;
                    }
                    ItemUse::Passive => {}
                }
            }
            let multiplier = match (&player.item, player.item_armed) {
                (Some(item), true) => content.items.get(item).map_or(1.0, |i| i.jump_multiplier),
                _ => 1.0,
            };
            let (speed_multiplier, fall_speed_cap) = effect_modifiers(content, &player.effects);
            let own_backs: Vec<Rect> = backs
                .iter()
                .filter(|(id, _)| *id != player.id)
                .map(|(_, r)| *r)
                .collect();
            let world = World {
                solids: &self.solids,
                platforms: &platform_rects,
                platform_deltas: &platform_deltas,
                backs: &own_backs,
                springs: &self.springs,
                conveyors: &self.conveyors,
                stage_width: cfg.stage_width,
            };
            let events = physics::step(
                &mut player.body,
                &player.stats,
                StepInput {
                    move_dir: player.move_dir,
                    jump: std::mem::take(&mut player.pending_jump),
                    ability: std::mem::take(&mut player.pending_ability),
                    jump_multiplier: multiplier,
                    speed_multiplier,
                    fall_speed_cap,
                },
                &world,
                cfg,
                dt,
            );
            if events.jumped && events.boosted {
                player.item = None;
                player.item_armed = false;
            }
            // Remember solid footing for the rescue balloon.
            let half = player.stats.width / 2.0;
            let body = &player.body;
            if body.grounded
                && body.ground_platform.is_none()
                && self.solids.iter().any(|s| {
                    (s.top() - body.y).abs() < 1e-6
                        && body.x - half >= s.left() - 1e-6
                        && body.x + half <= s.right() + 1e-6
                })
                && !self
                    .layout
                    .hazards
                    .iter()
                    .any(|h| h.rect.expand(0.6).overlaps(&body.hitbox(&player.stats)))
                && !self
                    .springs
                    .iter()
                    .any(|sp| sp.rect.expand(0.3).overlaps(&body.hitbox(&player.stats)))
            {
                player.last_safe = Some((body.x, body.y));
            }
        }

        // Switches.
        for (i, sw) in self.layout.switches.iter().enumerate() {
            let pressed = self
                .players
                .iter()
                .any(|p| p.alive && p.body.hitbox(&p.stats).overlaps(&sw.rect));
            self.switch_pressed[i] = pressed;
            if pressed && sw.latch {
                self.switch_latched[i] = true;
            }
        }

        // Coins: each is collected once even if several players touch it.
        let pickup: Vec<Rect> = self
            .players
            .iter()
            .filter(|p| p.alive)
            .map(|p| {
                let range = p
                    .effects
                    .iter()
                    .filter_map(|e| content.items.get(&e.item_id))
                    .map(|i| i.magnet_range)
                    .fold(0.0, f64::max);
                p.body.hitbox(&p.stats).expand(range)
            })
            .collect();
        for (i, coin) in self.layout.coins.iter().enumerate() {
            if self.coin_collected[i] {
                continue;
            }
            if pickup.iter().any(|r| r.overlaps(&coin.rect)) {
                self.coin_collected[i] = true;
                self.coins += coin.value;
            }
        }

        // Goal wins over falling in the same tick.
        let goal = self.layout.goal;
        if self
            .players
            .iter()
            .any(|p| p.alive && p.body.grounded && p.body.hitbox(&p.stats).overlaps(&goal))
        {
            self.cleared += 1;
            for player in &mut self.players {
                player.item_armed = false;
                player.move_dir = 0;
            }
            return TickOutcome::Cleared;
        }

        let spawns = self.layout.spawns.clone();
        let tick = self.tick;
        for (i, player) in self.players.iter_mut().enumerate() {
            if player.alive {
                let hitbox = player.body.hitbox(&player.stats);
                let hit = self.layout.hazards.iter().any(|h| {
                    let r = h.rect;
                    let inner = Rect::new(
                        r.x + HAZARD_GRACE,
                        r.y + HAZARD_GRACE,
                        (r.w - 2.0 * HAZARD_GRACE).max(0.0),
                        (r.h - HAZARD_GRACE).max(0.0),
                    );
                    hitbox.overlaps(&inner)
                });
                let fell = player.body.y - player.stats.height > cfg.fall_line_y;
                if (hit || fell) && try_rescue(content, player, spawns[i % spawns.len()], tick) {
                    continue;
                }
                if hit {
                    // Knocked out like a fall: wait, then return to the spawn.
                    player.alive = false;
                    player.respawn_timer = cfg.respawn_delay;
                    player.item_armed = false;
                    player.body.vx = 0.0;
                    player.body.vy = 0.0;
                    continue;
                }
            }
            if !player.alive {
                player.respawn_timer -= dt;
                if player.respawn_timer <= 0.0 {
                    let [x, y] = spawns[i % spawns.len()];
                    let item = player.item.take();
                    let ack = player.ack_seq;
                    player.body = Body::at(x, y);
                    player.alive = true;
                    player.respawn_timer = 0.0;
                    player.item = item;
                    player.ack_seq = ack;
                }
                continue;
            }
            if player.body.y - player.stats.height > cfg.fall_line_y {
                player.alive = false;
                player.respawn_timer = cfg.respawn_delay;
                player.item_armed = false;
                player.body.vx = 0.0;
                player.body.vy = 0.0;
            }
        }
        if self.players.iter().all(|p| !p.alive) {
            return TickOutcome::TeamFell;
        }
        TickOutcome::Continue
    }

    /// Whether a crumble platform is currently broken (tests and tooling).
    #[allow(dead_code)]
    pub fn platform_present(&self, index: usize) -> bool {
        self.platforms[index].present
    }

    /// Handles a purchase. The same request ID returns the original result.
    pub fn buy(
        &mut self,
        content: &Content,
        player_id: u32,
        stage_id: &str,
        request_id: &str,
        shop_id: &str,
        item_id: &str,
    ) -> &'static str {
        let key = PurchaseKey {
            player: player_id,
            stage_id: stage_id.to_string(),
            request_id: request_id.to_string(),
        };
        if let Some(record) = self.purchases.get(&key) {
            if record.shop_id == shop_id && record.item_id == item_id {
                return record.result;
            }
            return "REQUEST_CONFLICT";
        }
        let result = self.try_buy(content, player_id, stage_id, shop_id, item_id);
        if stage_id == self.stage_id && !request_id.is_empty() && request_id.len() <= 64 {
            self.purchases.insert(
                key,
                PurchaseRecord {
                    shop_id: shop_id.to_string(),
                    item_id: item_id.to_string(),
                    result,
                },
            );
        }
        result
    }

    fn try_buy(
        &mut self,
        content: &Content,
        player_id: u32,
        stage_id: &str,
        shop_id: &str,
        item_id: &str,
    ) -> &'static str {
        if stage_id != self.stage_id {
            return "STAGE_MISMATCH";
        }
        let Some(index) = self.layout.shops.iter().position(|s| s.id == shop_id) else {
            return "UNKNOWN_SHOP";
        };
        let shop = &self.layout.shops[index];
        if shop.item_id != item_id || !content.items.contains(item_id) {
            return "WRONG_ITEM";
        }
        let range = shop.rect.expand(content.game.shop_range);
        let price = shop.price;
        let Some(player) = self.players.iter_mut().find(|p| p.id == player_id) else {
            return "NOT_IN_RUN";
        };
        if !player.alive {
            return "FALLEN";
        }
        if !player.body.hitbox(&player.stats).overlaps(&range) {
            return "OUT_OF_RANGE";
        }
        if self.shop_stock[index] == 0 {
            return "SOLD_OUT";
        }
        if player.item.is_some() {
            return "SLOT_FULL";
        }
        if self.coins < price {
            return "INSUFFICIENT_COINS";
        }
        self.coins -= price;
        self.shop_stock[index] -= 1;
        player.item = Some(item_id.to_string());
        player.item_armed = false;
        "OK"
    }

    pub fn snapshot(&self, for_player: Option<u32>) -> GameSnapshot {
        let ack_seq = for_player
            .and_then(|id| self.players.iter().find(|p| p.id == id))
            .map_or(0, |p| p.ack_seq);
        GameSnapshot {
            stage_id: self.stage_id.clone(),
            tick: self.tick,
            ack_seq,
            coins: self.coins,
            cleared_stages: self.cleared,
            players: self
                .players
                .iter()
                .map(|p| PlayerSnapshot {
                    id: p.id,
                    character_id: p.character_id.clone(),
                    x: p.body.x,
                    y: p.body.y,
                    vx: p.body.vx,
                    vy: p.body.vy,
                    facing: p.body.facing,
                    grounded: p.body.grounded,
                    alive: p.alive,
                    respawn_in: p.respawn_timer.max(0.0),
                    bracing: p.body.brace_time,
                    ability_cooldown: p.body.ability_cooldown,
                    dash_available: p.body.dash_available,
                    dashing: p.body.dash_time > 0.0,
                    gliding: p.body.glide_time > 0.0,
                    scaffold: p.body.scaffold(&p.stats),
                    item: p.item.clone(),
                    item_armed: p.item_armed,
                    effects: p.effects.clone(),
                    rescued: p
                        .rescued_at
                        .is_some_and(|t| self.tick.saturating_sub(t) < 60),
                    body: p.body,
                })
                .collect(),
            platforms: self
                .platforms
                .iter()
                .zip(&self.layout.platforms)
                .map(|(state, def)| PlatformSnapshot {
                    id: def.id.clone(),
                    x: state.rect.x,
                    y: state.rect.y,
                    active: state.active,
                    progress: state.progress,
                    forward: state.forward,
                    present: state.present,
                    shaking: state.crumble_in.is_some(),
                })
                .collect(),
            pressed_switches: self
                .layout
                .switches
                .iter()
                .enumerate()
                .filter(|(i, _)| self.switch_pressed[*i] || self.switch_latched[*i])
                .map(|(_, s)| s.id.clone())
                .collect(),
            collected_coins: self
                .layout
                .coins
                .iter()
                .enumerate()
                .filter(|(i, _)| self.coin_collected[*i])
                .map(|(_, c)| c.id.clone())
                .collect(),
            shops: self
                .layout
                .shops
                .iter()
                .zip(&self.shop_stock)
                .map(|(s, stock)| ShopSnapshot {
                    id: s.id.clone(),
                    stock: *stock,
                })
                .collect(),
        }
    }

    pub fn stage_begin(&self, for_player: Option<u32>) -> StageBegin {
        StageBegin {
            stage_id: self.stage_id.clone(),
            stage_number: self.stage_index + 1,
            total_stages: self.total_stages(),
            cleared_stages: self.cleared,
            layout: self.layout.clone(),
            snapshot: self.snapshot(for_player),
        }
    }

    #[cfg(test)]
    pub fn place(&mut self, player_id: u32, x: f64, y: f64) {
        let p = self.player_mut(player_id).unwrap();
        p.body = Body::at(x, y);
        p.body.grounded = true;
    }
}

/// Advances a ping-pong platform; flips direction at either end.
fn loop_progress(progress: f64, forward: &mut bool, step: f64) -> f64 {
    let next = if *forward {
        progress + step
    } else {
        progress - step
    };
    if next >= 1.0 {
        *forward = false;
        1.0
    } else if next <= 0.0 {
        *forward = true;
        0.0
    } else {
        next
    }
}

/// Speed multiplier and falling speed cap from active item effects.
fn effect_modifiers(content: &Content, effects: &[ActiveEffect]) -> (f64, f64) {
    let mut speed = 1.0;
    let mut cap = 0.0_f64;
    for item in effects.iter().filter_map(|e| content.items.get(&e.item_id)) {
        match item.behavior_id.as_str() {
            "speed_boost" => speed *= item.speed_multiplier,
            "slow_fall" => {
                cap = if cap > 0.0 {
                    cap.min(item.fall_speed_cap)
                } else {
                    item.fall_speed_cap
                }
            }
            _ => {}
        }
    }
    (speed, cap)
}

/// Uses a carried rescue balloon: the player returns to solid footing at once.
fn try_rescue(content: &Content, player: &mut PlayerSim, spawn: [f64; 2], tick: u64) -> bool {
    let carries = player
        .item
        .as_ref()
        .and_then(|id| content.items.get(id))
        .is_some_and(|i| i.behavior_id == "rescue");
    if !carries {
        return false;
    }
    let (x, y) = player.last_safe.unwrap_or((spawn[0], spawn[1]));
    let mut body = Body::at(x, y);
    body.facing = player.body.facing;
    body.ability_cooldown = player.body.ability_cooldown;
    player.body = body;
    player.item = None;
    player.item_armed = false;
    player.rescued_at = Some(tick);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::content;

    fn members() -> Vec<(u32, String)> {
        vec![(1, "character.heavy".into()), (2, "character.light".into())]
    }

    fn run() -> (Content, Run) {
        let c = content();
        let r = Run::new(&c, 12345, &members()).unwrap();
        (c, r)
    }

    fn settle(c: &Content, r: &mut Run) {
        for _ in 0..30 {
            assert_eq!(r.tick(c), TickOutcome::Continue);
        }
    }

    #[test]
    fn simultaneous_goal_counts_once() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        let g = r.layout.goal;
        r.place(1, g.x + 0.7, g.bottom());
        r.place(2, g.x + 1.2, g.bottom());
        assert_eq!(r.tick(&c), TickOutcome::Cleared);
        assert_eq!(r.cleared, 1);
    }

    #[test]
    fn two_cleared_then_team_fell_scores_two() {
        let (c, mut r) = run();
        for _ in 0..2 {
            settle(&c, &mut r);
            let g = r.layout.goal;
            r.place(2, g.x + 1.0, g.bottom());
            assert_eq!(r.tick(&c), TickOutcome::Cleared);
            assert!(r.advance(&c));
        }
        assert_eq!(r.stage_index, 2);
        r.place(1, 5.0, 30.0);
        r.place(2, 6.0, 30.0);
        assert_eq!(r.tick(&c), TickOutcome::TeamFell);
        assert_eq!(r.cleared, 2);
    }

    #[test]
    fn one_fall_respawns_without_ending() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        r.place(2, 5.0, 30.0);
        assert_eq!(r.tick(&c), TickOutcome::Continue);
        assert!(!r.players[1].alive);
        for _ in 0..(2 * 60 + 2) {
            r.tick(&c);
        }
        assert!(r.players[1].alive);
        assert_eq!(r.players[1].body.x, r.layout.spawns[1][0]);
    }

    #[test]
    fn coin_touched_by_both_counts_once() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        let coin = r.layout.coins[0].rect;
        r.place(1, coin.x + 0.25, coin.bottom() + 0.5);
        r.place(2, coin.x + 0.25, coin.bottom() + 0.3);
        r.tick(&c);
        assert_eq!(r.coins, r.layout.coins[0].value);
        for _ in 0..5 {
            r.tick(&c);
        }
        assert_eq!(r.coins, r.layout.coins[0].value);
    }

    #[test]
    fn purchases_are_idempotent_and_never_overdraw() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        let shop = r.layout.shops[0].clone();
        let stage = r.stage_id.clone();
        r.place(1, shop.rect.x + 0.5, shop.rect.bottom());
        r.place(2, shop.rect.x + 0.5, shop.rect.bottom());
        assert_eq!(
            r.buy(&c, 1, &stage, "a", &shop.id, &shop.item_id),
            "INSUFFICIENT_COINS"
        );
        r.coins = shop.price + 1;
        assert_eq!(r.buy(&c, 1, &stage, "b", &shop.id, &shop.item_id), "OK");
        // Re-sent request: same result, no second charge.
        assert_eq!(r.buy(&c, 1, &stage, "b", &shop.id, &shop.item_id), "OK");
        assert_eq!(r.coins, 1);
        // Same request ID with different content.
        assert_eq!(
            r.buy(&c, 1, &stage, "b", "other", &shop.item_id),
            "REQUEST_CONFLICT"
        );
        // Competing order: stock is gone, balance stays non-negative.
        let second = r.buy(&c, 2, &stage, "c", &shop.id, &shop.item_id);
        assert!(second == "SOLD_OUT" || second == "INSUFFICIENT_COINS");
        assert_eq!(r.coins, 1);
        assert_eq!(r.players[0].item.as_deref(), Some(shop.item_id.as_str()));
        assert_eq!(
            r.buy(&c, 2, "old", "d", &shop.id, &shop.item_id),
            "STAGE_MISMATCH"
        );
    }

    #[test]
    fn boost_is_consumed_on_jump_and_kept_on_fall() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        r.players[0].item = Some("item.jump_boost".into());
        let stage = r.stage_id.clone();
        r.input_action(1, &stage, 1, Action::ArmItem);
        r.tick(&c);
        assert!(r.players[0].item_armed);
        // Falling clears the armed state but keeps the item.
        r.place(1, 5.0, 30.0);
        r.tick(&c);
        assert!(!r.players[0].item_armed);
        assert!(r.players[0].item.is_some());
        for _ in 0..130 {
            r.tick(&c);
        }
        r.input_action(1, &stage, 2, Action::ArmItem);
        r.tick(&c);
        r.input_action(1, &stage, 3, Action::Jump);
        r.tick(&c);
        assert!(r.players[0].item.is_none());
        let expected = -c.characters.get("character.heavy").unwrap().jump_velocity * 1.2;
        assert!(r.players[0].body.vy < expected * 0.9);
    }

    #[test]
    fn stale_inputs_are_ignored_and_move_times_out() {
        let (c, mut r) = run();
        let stage = r.stage_id.clone();
        assert!(r.input_move(2, &stage, 5, 1));
        assert!(!r.input_move(2, &stage, 5, -1));
        assert!(!r.input_move(2, "old-stage", 6, -1));
        let x0 = r.players[1].body.x;
        for _ in 0..40 {
            r.tick(&c);
        }
        let moved = r.players[1].body.x - x0;
        // Moves for ~15 ticks (250 ms) then stops.
        assert!(moved > 0.5 && moved < 7.0 * 0.5, "moved {moved}");
    }

    #[test]
    fn switch_moves_platform() {
        let c = content();
        // Find a seed whose first stage is the valley template.
        let mut r = (0..200)
            .filter_map(|seed| Run::new(&c, seed, &members()))
            .find(|r| r.layout.template_id == "valley")
            .expect("valley stage");
        settle(&c, &mut r);
        let sw = r.layout.switches[0].rect;
        r.place(1, sw.x + sw.w / 2.0, sw.bottom());
        let start = r.platforms[0].rect.x;
        for _ in 0..60 {
            r.tick(&c);
        }
        assert!(r.platforms[0].rect.x > start + 2.0);
        assert!(r.snapshot(None).pressed_switches.len() == 1);
    }

    fn first_stage(c: &Content, template: &str) -> Vec<Run> {
        (0..400)
            .filter_map(|seed| Run::new(c, seed, &members()))
            .filter(|r| r.layout.template_id == template)
            .take(5)
            .collect()
    }

    fn hold(c: &Content, r: &mut Run, player: u32, move_dir: i8, ticks: u32) -> TickOutcome {
        let stage = r.stage_id.clone();
        for _ in 0..ticks {
            let seq = r.players.iter().find(|p| p.id == player).unwrap().ack_seq + 1;
            r.input_move(player, &stage, seq, move_dir);
            let outcome = r.tick(c);
            if outcome != TickOutcome::Continue {
                return outcome;
            }
        }
        TickOutcome::Continue
    }

    fn act(r: &mut Run, player: u32, action: Action) {
        let stage = r.stage_id.clone();
        let seq = r.players.iter().find(|p| p.id == player).unwrap().ack_seq + 1;
        r.input_action(player, &stage, seq, action);
    }

    /// Plays the wall stage with real physics: the heavy braces at the wall,
    /// the light climbs on its back and jumps onto the wall.
    #[test]
    fn wall_is_cleared_with_brace_boost() {
        let c = content();
        let runs = first_stage(&c, "wall");
        assert!(!runs.is_empty());
        for mut r in runs {
            settle(&c, &mut r);
            let wall_x = r.layout.solids.iter().map(|s| s.rect.x).fold(0.0, f64::max);
            hold(&c, &mut r, 1, 1, 400);
            assert!((r.players[0].body.x - (wall_x - 0.6)).abs() < 0.01);
            // Light walks up to the heavy, then the heavy braces.
            let heavy_x = r.players[0].body.x;
            while r.players[1].body.x < heavy_x - 1.2 {
                hold(&c, &mut r, 2, 1, 1);
            }
            act(&mut r, 1, Action::Ability);
            r.tick(&c);
            assert!(r.players[0].body.is_bracing());
            act(&mut r, 2, Action::Jump);
            hold(&c, &mut r, 2, 1, 9);
            hold(&c, &mut r, 2, 0, 40);
            assert!(r.players[1].body.grounded);
            assert!(
                (r.players[1].body.y - (15.0 - 1.6)).abs() < 1e-6,
                "on back: {}",
                r.players[1].body.y
            );
            act(&mut r, 2, Action::Jump);
            let outcome = hold(&c, &mut r, 2, 1, 400);
            assert_eq!(
                outcome,
                TickOutcome::Cleared,
                "light reached the goal on {}",
                r.layout.template_id
            );
        }
    }

    /// The heavy holds the switch while the light rides the platform across.
    #[test]
    fn valley_is_cleared_with_switch_platform() {
        let c = content();
        let runs = first_stage(&c, "valley");
        assert!(!runs.is_empty());
        for mut r in runs {
            settle(&c, &mut r);
            // Light hops onto the platform first.
            let platform = r.layout.platforms[0].rect;
            while r.players[1].body.x < platform.x - 0.6 {
                hold(&c, &mut r, 2, 1, 1);
            }
            act(&mut r, 2, Action::Jump);
            hold(&c, &mut r, 2, 1, 12);
            hold(&c, &mut r, 2, 0, 30);
            assert!(r.players[1].body.grounded && r.players[1].body.ground_platform == Some(0));
            // Heavy stands on the switch.
            let sw = r.layout.switches[0].rect;
            let target = sw.x + sw.w / 2.0;
            let dir = if target > r.players[0].body.x { 1 } else { -1 };
            while (r.players[0].body.x - target).abs() > 0.1 {
                hold(&c, &mut r, 1, dir, 1);
            }
            hold(&c, &mut r, 1, 0, 1);
            // Wait for the ride, then walk to the goal.
            hold(&c, &mut r, 2, 0, 240);
            assert!(
                r.players[1].body.x > 18.0,
                "rode the platform: {}",
                r.players[1].body.x
            );
            let outcome = hold(&c, &mut r, 2, 1, 600);
            assert_eq!(outcome, TickOutcome::Cleared);
        }
    }

    /// Load check for the simulation target (100 two-player rooms, 60 Hz).
    /// Run with `cargo test --release tick_budget -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tick_budget() {
        let c = content();
        let mut runs: Vec<Run> = (0..100)
            .map(|seed| Run::new(&c, seed, &members()).unwrap())
            .collect();
        let mut rng = crate::rng::SplitMix64::new(1);
        let mut samples = Vec::new();
        for tick in 0..1800u64 {
            for r in &mut runs {
                let stage = r.stage_id.clone();
                for id in [1, 2] {
                    let seq = tick * 2 + 1;
                    r.input_move(id, &stage, seq, rng.below(3) as i8 - 1);
                    if rng.below(20) == 0 {
                        r.input_action(id, &stage, seq + 1, Action::Jump);
                    }
                }
                let started = std::time::Instant::now();
                if r.tick(&c) == TickOutcome::Cleared {
                    r.advance(&c);
                }
                samples.push(started.elapsed().as_nanos() as u64);
            }
        }
        samples.sort_unstable();
        let p95 = samples[samples.len() * 95 / 100];
        let max = *samples.last().unwrap();
        println!(
            "room ticks: {} p95 {} ns, max {} ns",
            samples.len(),
            p95,
            max
        );
        assert!(p95 < 1_000_000, "p95 tick time must stay under 1 ms");
    }

    fn run_on(template: &str, members: &[(u32, String)]) -> (Content, Run) {
        let c = content();
        let comp: Vec<String> = members.iter().map(|(_, id)| id.clone()).collect();
        let mut r = Run::new(&c, 7, members).unwrap();
        let layout = stage::generate_stage(&c, 7, 0, template, &comp).unwrap();
        r.load_stage(layout);
        (c, r)
    }

    #[test]
    fn spikes_knock_out_and_rescue_balloon_saves() {
        let (c, mut r) = run_on("spikes", &members());
        settle(&c, &mut r);
        let spike = r.layout.hazards[0].rect;
        r.place(1, spike.x + spike.w / 2.0, spike.bottom());
        assert_eq!(r.tick(&c), TickOutcome::Continue);
        assert!(!r.players[0].alive, "spikes knock the player out");

        // With a balloon, player 2 returns to the last safe footing at once.
        r.players[1].item = Some("item.rescue_balloon".into());
        let safe = (r.players[1].body.x, r.players[1].body.y);
        r.players[1].last_safe = Some(safe);
        r.place(2, 5.0, 30.0);
        r.players[1].body.grounded = false;
        assert_eq!(r.tick(&c), TickOutcome::Continue);
        let p = &r.players[1];
        assert!(p.alive);
        assert_eq!(p.item, None);
        assert!((p.body.x - safe.0).abs() < 1e-9);
        assert!(r.snapshot(None).players[1].rescued);
    }

    #[test]
    fn activated_items_start_timed_effects() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        let stage = r.stage_id.clone();
        r.players[0].item = Some("item.speed_shoes".into());
        assert!(r.input_action(1, &stage, 100, Action::ArmItem));
        r.tick(&c);
        assert_eq!(r.players[0].item, None);
        assert_eq!(r.players[0].effects.len(), 1);
        let duration = c.items.get("item.speed_shoes").unwrap().duration;
        for _ in 0..(duration * 60.0) as usize + 2 {
            r.tick(&c);
        }
        assert!(r.players[0].effects.is_empty(), "effect expires");

        // Passive items stay in the slot when Q is pressed.
        r.players[0].item = Some("item.rescue_balloon".into());
        assert!(r.input_action(1, &stage, 101, Action::ArmItem));
        r.tick(&c);
        assert_eq!(r.players[0].item.as_deref(), Some("item.rescue_balloon"));
        assert!(!r.players[0].item_armed);
    }

    #[test]
    fn coin_magnet_widens_pickup() {
        let (c, mut r) = run();
        settle(&c, &mut r);
        let coin = r.layout.coins[0].clone();
        r.place(1, coin.rect.x - 2.0, coin.rect.bottom() + 0.5);
        r.place(2, 1.0, r.layout.spawns[1][1]);
        r.tick(&c);
        assert_eq!(r.coins, 0);
        r.players[0].effects.push(ActiveEffect {
            item_id: "item.coin_magnet".into(),
            remaining: 5.0,
        });
        r.place(1, coin.rect.x - 2.0, coin.rect.bottom() + 0.5);
        r.tick(&c);
        assert_eq!(r.coins, coin.value);
    }

    #[test]
    fn crumble_platform_breaks_then_returns() {
        let (c, mut r) = run_on("crumble", &members());
        settle(&c, &mut r);
        let p = r.layout.platforms[0].clone();
        r.place(2, p.rect.x + p.rect.w / 2.0, p.rect.top() - 0.5);
        r.players[1].body.grounded = false;
        let mut broke_at = None;
        for t in 0..120 {
            r.tick(&c);
            if !r.platform_present(0) {
                broke_at = Some(t);
                break;
            }
        }
        let broke_at = broke_at.expect("platform gives way");
        assert!(broke_at >= 30, "waits before breaking ({broke_at})");
        for _ in 0..(p.respawn * 60.0) as usize + 2 {
            r.tick(&c);
        }
        assert!(r.platform_present(0), "platform comes back");
    }

    #[test]
    fn loop_lift_moves_without_switch() {
        let (c, mut r) = run_on("ferry", &members());
        let start = r.snapshot(None).platforms[0].x;
        for _ in 0..60 {
            r.tick(&c);
        }
        let snap = r.snapshot(None);
        assert!(snap.platforms[0].x > start + 1.0);
        assert!(snap.platforms[0].forward);
    }

    #[test]
    fn any_two_characters_can_start_a_run() {
        let c = content();
        let ids: Vec<String> = c.characters.iter().map(|(id, _)| id.clone()).collect();
        for a in &ids {
            for b in ids.iter().filter(|b| *b != a) {
                let members = vec![(1, a.clone()), (2, b.clone())];
                let mut r = Run::new(&c, 3, &members).expect("run starts");
                for _ in 0..30 {
                    r.tick(&c);
                }
            }
        }
    }

    #[test]
    fn scaffold_holds_a_teammate() {
        let members = vec![
            (1, "character.builder".into()),
            (2, "character.light".into()),
        ];
        let (c, mut r) = run_on("steps", &members);
        settle(&c, &mut r);
        let stage = r.stage_id.clone();
        r.place(1, 3.0, 10.0);
        r.players[0].body.grounded = false;
        assert!(r.input_action(1, &stage, 50, Action::Ability));
        r.tick(&c);
        let top = r.players[0].body.scaffold(&r.players[0].stats).unwrap();
        r.place(2, top.x + top.w / 2.0, top.y - 0.4);
        r.players[1].body.grounded = false;
        for _ in 0..20 {
            r.tick(&c);
        }
        assert!(r.players[1].body.grounded);
        assert!((r.players[1].body.y - top.y).abs() < 1e-9);
    }
}
