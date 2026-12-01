//! Character movement and collision. The client mirrors this module in
//! `client/src/game/physics.ts` for prediction; both are checked against
//! `content/tests/physics-cases.json`.

use serde::{Deserialize, Serialize};

use crate::content::{AbilityDef, CharacterDef, GameConfig};

const EPS: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn left(&self) -> f64 {
        self.x
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn top(&self) -> f64 {
        self.y
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.left() < other.right() - EPS
            && self.right() > other.left() + EPS
            && self.top() < other.bottom() - EPS
            && self.bottom() > other.top() + EPS
    }
    pub fn expand(&self, by: f64) -> Rect {
        Rect::new(
            self.x - by,
            self.y - by,
            self.w + by * 2.0,
            self.h + by * 2.0,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AbilityKind {
    Brace { duration: f64, cooldown: f64 },
    AirDash { duration: f64, speed: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub width: f64,
    pub height: f64,
    pub speed: f64,
    pub jump_velocity: f64,
    pub ability: AbilityKind,
}

impl Stats {
    pub fn from_defs(character: &CharacterDef, ability: &AbilityDef) -> Self {
        let ability = match ability.behavior_id.as_str() {
            "brace" => AbilityKind::Brace {
                duration: ability.duration,
                cooldown: ability.cooldown,
            },
            _ => AbilityKind::AirDash {
                duration: ability.duration,
                speed: ability.speed,
            },
        };
        Self {
            width: character.width,
            height: character.height,
            speed: character.speed,
            jump_velocity: character.jump_velocity,
            ability,
        }
    }
}

/// The physical state of one character. `x` is the center of the feet and
/// `y` the bottom of the hitbox.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Body {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub facing: f64,
    pub grounded: bool,
    pub ground_platform: Option<usize>,
    pub coyote: f64,
    pub jump_buffer: f64,
    pub brace_time: f64,
    pub ability_cooldown: f64,
    pub dash_time: f64,
    pub dash_available: bool,
}

impl Body {
    pub fn at(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            facing: 1.0,
            grounded: false,
            ground_platform: None,
            coyote: 0.0,
            jump_buffer: 0.0,
            brace_time: 0.0,
            ability_cooldown: 0.0,
            dash_time: 0.0,
            dash_available: true,
        }
    }

    pub fn hitbox(&self, stats: &Stats) -> Rect {
        Rect::new(
            self.x - stats.width / 2.0,
            self.y - stats.height,
            stats.width,
            stats.height,
        )
    }

    pub fn is_bracing(&self) -> bool {
        self.brace_time > 0.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepInput {
    pub move_dir: i8,
    pub jump: bool,
    pub ability: bool,
    pub jump_multiplier: f64,
}

/// Collision geometry for one tick.
#[derive(Debug, Default)]
pub struct World<'a> {
    pub solids: &'a [Rect],
    /// Moving platforms (one-way, top only) at their position after this tick's move.
    pub platforms: &'a [Rect],
    /// How far each platform moved this tick, used to carry riders.
    pub platform_deltas: &'a [(f64, f64)],
    /// Tops of braced characters (one-way), excluding the stepping body.
    pub backs: &'a [Rect],
    pub stage_width: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StepEvents {
    pub jumped: bool,
    pub boosted: bool,
    pub ability_started: bool,
}

pub fn step(
    body: &mut Body,
    stats: &Stats,
    input: StepInput,
    world: &World,
    cfg: &GameConfig,
    dt: f64,
) -> StepEvents {
    let mut events = StepEvents::default();

    // Ride the platform we stood on last tick.
    if body.grounded
        && let Some(index) = body.ground_platform
        && let Some((dx, dy)) = world.platform_deltas.get(index)
    {
        body.x += dx;
        body.y += dy;
    }

    body.ability_cooldown = (body.ability_cooldown - dt).max(0.0);
    body.coyote = if body.grounded {
        cfg.coyote_time
    } else {
        (body.coyote - dt).max(0.0)
    };
    body.jump_buffer = if input.jump {
        cfg.jump_buffer_time
    } else {
        (body.jump_buffer - dt).max(0.0)
    };
    if input.move_dir != 0 {
        body.facing = f64::from(input.move_dir.signum());
    }

    if input.ability {
        match stats.ability {
            AbilityKind::Brace { duration, cooldown } => {
                if body.grounded && body.ability_cooldown <= 0.0 && !body.is_bracing() {
                    body.brace_time = duration;
                    body.ability_cooldown = cooldown;
                    events.ability_started = true;
                }
            }
            AbilityKind::AirDash { duration, .. } => {
                if !body.grounded && body.dash_available && body.dash_time <= 0.0 {
                    body.dash_time = duration;
                    body.dash_available = false;
                    events.ability_started = true;
                }
            }
        }
    }

    if body.is_bracing() {
        body.brace_time = (body.brace_time - dt).max(0.0);
        body.vx = 0.0;
        body.vy = 0.0;
        body.jump_buffer = 0.0;
        return events;
    }

    if body.jump_buffer > 0.0 && body.coyote > 0.0 && body.dash_time <= 0.0 {
        let multiplier = if input.jump_multiplier > 0.0 {
            input.jump_multiplier
        } else {
            1.0
        };
        body.vy = -stats.jump_velocity * multiplier;
        body.jump_buffer = 0.0;
        body.coyote = 0.0;
        body.grounded = false;
        body.ground_platform = None;
        events.jumped = true;
        events.boosted = multiplier > 1.0;
    }

    if body.dash_time > 0.0 {
        let speed = match stats.ability {
            AbilityKind::AirDash { speed, .. } => speed,
            AbilityKind::Brace { .. } => 0.0,
        };
        body.dash_time = (body.dash_time - dt).max(0.0);
        body.vx = body.facing * speed;
        body.vy = 0.0;
    } else {
        body.vx = f64::from(input.move_dir.signum()) * stats.speed;
        body.vy = (body.vy + cfg.gravity * dt).min(cfg.max_fall_speed);
    }

    // Horizontal move.
    body.x += body.vx * dt;
    let half = stats.width / 2.0;
    for solid in world.solids {
        let hitbox = body.hitbox(stats);
        if !hitbox.overlaps(solid) {
            continue;
        }
        if body.vx > 0.0 {
            body.x = solid.left() - half;
        } else if body.vx < 0.0 {
            body.x = solid.right() + half;
        }
        body.vx = 0.0;
    }
    body.x = body.x.clamp(half, world.stage_width - half);

    // Vertical move.
    let previous_bottom = body.y;
    body.y += body.vy * dt;
    body.grounded = false;
    body.ground_platform = None;
    for solid in world.solids {
        let hitbox = body.hitbox(stats);
        if !hitbox.overlaps(solid) {
            continue;
        }
        if body.vy > 0.0 {
            body.y = solid.top();
            body.grounded = true;
        } else if body.vy < 0.0 {
            body.y = solid.bottom() + stats.height;
        }
        body.vy = 0.0;
    }
    if body.vy >= 0.0 && !body.grounded {
        let left = body.x - half;
        let right = body.x + half;
        let one_way = world
            .platforms
            .iter()
            .enumerate()
            .map(|(i, r)| (Some(i), r))
            .chain(world.backs.iter().map(|r| (None, r)));
        for (index, top) in one_way {
            let horizontal = left < top.right() - EPS && right > top.left() + EPS;
            if horizontal && previous_bottom <= top.top() + EPS && body.y >= top.top() {
                body.y = top.top();
                body.vy = 0.0;
                body.grounded = true;
                body.ground_platform = index;
                break;
            }
        }
    }
    if body.grounded {
        body.dash_available = true;
        body.coyote = cfg.coyote_time;
    }
    events
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use serde::Deserialize;
    use serde_json::json;

    use super::*;
    use crate::content::tests::content;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Segment {
        ticks: u32,
        #[serde(default)]
        move_dir: i8,
        #[serde(default)]
        jump: bool,
        #[serde(default)]
        ability: bool,
        #[serde(default)]
        jump_multiplier: f64,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        name: String,
        character: String,
        start: [f64; 2],
        solids: Vec<Rect>,
        #[serde(default)]
        backs: Vec<Rect>,
        inputs: Vec<Segment>,
        expect: serde_json::Value,
    }

    fn cases_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../content/tests/physics-cases.json")
    }

    fn run_case(case: &Case) -> serde_json::Value {
        let c = content();
        let character = c.characters.get(&case.character).unwrap();
        let stats = Stats::from_defs(character, c.abilities.get(&character.ability_id).unwrap());
        let mut body = Body::at(case.start[0], case.start[1]);
        let world = World {
            solids: &case.solids,
            backs: &case.backs,
            stage_width: c.game.stage_width,
            ..World::default()
        };
        let dt = 1.0 / f64::from(c.game.tick_rate);
        for segment in &case.inputs {
            for tick in 0..segment.ticks {
                let input = StepInput {
                    move_dir: segment.move_dir,
                    jump: segment.jump && tick == 0,
                    ability: segment.ability && tick == 0,
                    jump_multiplier: segment.jump_multiplier,
                };
                step(&mut body, &stats, input, &world, &c.game, dt);
            }
        }
        json!({
            "x": body.x, "y": body.y, "vx": body.vx, "vy": body.vy,
            "grounded": body.grounded, "dashAvailable": body.dash_available,
        })
    }

    /// Runs the shared movement cases. Set `UPDATE_PHYSICS_CASES=1` to
    /// rewrite the expected values after an intentional physics change.
    #[test]
    fn shared_physics_cases() {
        let path = cases_path();
        let text = fs::read_to_string(&path).unwrap();
        let mut raw: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
        let update = std::env::var_os("UPDATE_PHYSICS_CASES").is_some();
        for value in &mut raw {
            let case: Case = serde_json::from_value(value.clone()).unwrap();
            let actual = run_case(&case);
            if update {
                value["expect"] = actual;
                continue;
            }
            for key in ["x", "y", "vx", "vy"] {
                let a = actual[key].as_f64().unwrap();
                let e = case.expect[key].as_f64().unwrap();
                assert!((a - e).abs() < 1e-9, "{}: {key} {a} != {e}", case.name);
            }
            assert_eq!(actual["grounded"], case.expect["grounded"], "{}", case.name);
        }
        if update {
            fs::write(&path, serde_json::to_string_pretty(&raw).unwrap() + "\n").unwrap();
        }
    }

    #[test]
    fn lands_on_ground_and_jumps_expected_height() {
        let c = content();
        let light = c.characters.get("character.light").unwrap();
        let stats = Stats::from_defs(light, c.abilities.get(&light.ability_id).unwrap());
        let solids = [Rect::new(0.0, 15.0, 32.0, 3.0)];
        let world = World {
            solids: &solids,
            stage_width: 32.0,
            ..World::default()
        };
        let mut body = Body::at(5.0, 14.0);
        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            step(&mut body, &stats, StepInput::default(), &world, &c.game, dt);
        }
        assert!(body.grounded);
        assert_eq!(body.y, 15.0);
        let mut apex = body.y;
        step(
            &mut body,
            &stats,
            StepInput {
                jump: true,
                ..StepInput::default()
            },
            &world,
            &c.game,
            dt,
        );
        for _ in 0..60 {
            step(&mut body, &stats, StepInput::default(), &world, &c.game, dt);
            apex = apex.min(body.y);
        }
        let height = 15.0 - apex;
        let ideal = stats.jump_velocity.powi(2) / (2.0 * c.game.gravity);
        assert!(
            (height - ideal).abs() < 0.2,
            "height {height} ideal {ideal}"
        );
    }

    #[test]
    fn braced_back_is_a_platform() {
        let c = content();
        let light = c.characters.get("character.light").unwrap();
        let stats = Stats::from_defs(light, c.abilities.get(&light.ability_id).unwrap());
        let solids = [Rect::new(0.0, 15.0, 32.0, 3.0)];
        let backs = [Rect::new(9.4, 13.4, 1.2, 0.0)];
        let world = World {
            solids: &solids,
            backs: &backs,
            stage_width: 32.0,
            ..World::default()
        };
        let mut body = Body::at(10.0, 12.0);
        for _ in 0..30 {
            step(
                &mut body,
                &stats,
                StepInput::default(),
                &world,
                &c.game,
                1.0 / 60.0,
            );
        }
        assert!(body.grounded);
        assert!((body.y - 13.4).abs() < 1e-9);
    }
}
