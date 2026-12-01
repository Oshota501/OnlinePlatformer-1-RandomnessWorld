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
    Brace {
        duration: f64,
        cooldown: f64,
    },
    AirDash {
        duration: f64,
        speed: f64,
    },
    /// A second jump in the air with this initial speed.
    DoubleJump {
        velocity: f64,
    },
    /// Slow descent with a fixed horizontal speed.
    Glide {
        duration: f64,
        speed: f64,
        fall_speed: f64,
    },
    /// A temporary one-way platform at the feet, usable by everyone.
    Scaffold {
        duration: f64,
        cooldown: f64,
        width: f64,
    },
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
            "double_jump" => AbilityKind::DoubleJump {
                velocity: ability.speed,
            },
            "glide" => AbilityKind::Glide {
                duration: ability.duration,
                speed: ability.speed,
                fall_speed: ability.fall_speed,
            },
            "scaffold" => AbilityKind::Scaffold {
                duration: ability.duration,
                cooldown: ability.cooldown,
                width: ability.platform_width,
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
    /// The once-per-airtime ability (dash, double jump, glide) is ready.
    pub dash_available: bool,
    pub glide_time: f64,
    /// Remaining life of this character's scaffold and its top-center point.
    pub scaffold_time: f64,
    pub scaffold_x: f64,
    pub scaffold_y: f64,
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
            glide_time: 0.0,
            scaffold_time: 0.0,
            scaffold_x: 0.0,
            scaffold_y: 0.0,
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

    /// The top surface of this character's scaffold, if one stands.
    pub fn scaffold(&self, stats: &Stats) -> Option<Rect> {
        match stats.ability {
            AbilityKind::Scaffold { width, .. } if self.scaffold_time > 0.0 => Some(Rect::new(
                self.scaffold_x - width / 2.0,
                self.scaffold_y,
                width,
                0.0,
            )),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StepInput {
    pub move_dir: i8,
    pub jump: bool,
    pub ability: bool,
    pub jump_multiplier: f64,
    /// Running speed multiplier from items (0 means 1).
    pub speed_multiplier: f64,
    /// Lower falling speed limit from items (0 means none).
    pub fall_speed_cap: f64,
}

/// A spring pad: standing on it launches the character at `power`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spring {
    #[serde(flatten)]
    pub rect: Rect,
    pub power: f64,
}

/// A conveyor top: characters standing on it move at `speed` (tiles/s, +right).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Conveyor {
    #[serde(flatten)]
    pub rect: Rect,
    pub speed: f64,
}

/// Collision geometry for one tick.
#[derive(Debug, Default)]
pub struct World<'a> {
    pub solids: &'a [Rect],
    /// Moving platforms (one-way, top only) at their position after this tick's move.
    pub platforms: &'a [Rect],
    /// How far each platform moved this tick, used to carry riders.
    pub platform_deltas: &'a [(f64, f64)],
    /// Tops of braced characters and other characters' scaffolds (one-way),
    /// excluding the stepping body.
    pub backs: &'a [Rect],
    pub springs: &'a [Spring],
    pub conveyors: &'a [Conveyor],
    pub stage_width: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StepEvents {
    pub jumped: bool,
    pub boosted: bool,
    pub ability_started: bool,
    pub sprung: bool,
}

fn on_top(body: &Body, half: f64, top: &Rect) -> bool {
    (body.y - top.top()).abs() < 1e-6
        && body.x - half < top.right() - EPS
        && body.x + half > top.left() + EPS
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
    let half = stats.width / 2.0;

    // Ride the platform we stood on last tick.
    if body.grounded
        && let Some(index) = body.ground_platform
        && let Some((dx, dy)) = world.platform_deltas.get(index)
    {
        body.x += dx;
        body.y += dy;
    }
    // Belt speed of the conveyor we stand on.
    let belt = if body.grounded && body.ground_platform.is_none() {
        world
            .conveyors
            .iter()
            .find(|c| on_top(body, half, &c.rect))
            .map_or(0.0, |c| c.speed)
    } else {
        0.0
    };

    body.ability_cooldown = (body.ability_cooldown - dt).max(0.0);
    body.scaffold_time = (body.scaffold_time - dt).max(0.0);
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

    let airborne = !body.grounded;
    let air_ready =
        airborne && body.dash_available && body.dash_time <= 0.0 && body.glide_time <= 0.0;
    // A double jump also answers the jump key once the ground jump is gone.
    let double_jump_key = input.jump && body.coyote <= 0.0;
    match stats.ability {
        AbilityKind::Brace { duration, cooldown } => {
            if input.ability && body.grounded && body.ability_cooldown <= 0.0 && !body.is_bracing()
            {
                body.brace_time = duration;
                body.ability_cooldown = cooldown;
                events.ability_started = true;
            }
        }
        AbilityKind::AirDash { duration, .. } => {
            if input.ability && air_ready {
                body.dash_time = duration;
                body.dash_available = false;
                events.ability_started = true;
            }
        }
        AbilityKind::DoubleJump { velocity } => {
            if (input.ability || double_jump_key) && air_ready {
                body.vy = -velocity;
                body.dash_available = false;
                body.jump_buffer = 0.0;
                events.ability_started = true;
            }
        }
        AbilityKind::Glide { duration, .. } => {
            if input.ability && air_ready {
                body.glide_time = duration;
                body.dash_available = false;
                events.ability_started = true;
            }
        }
        AbilityKind::Scaffold {
            duration, cooldown, ..
        } => {
            if input.ability && airborne && body.ability_cooldown <= 0.0 {
                body.scaffold_time = duration;
                body.scaffold_x = body.x;
                body.scaffold_y = body.y;
                body.ability_cooldown = cooldown;
                events.ability_started = true;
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

    let speed_multiplier = if input.speed_multiplier > 0.0 {
        input.speed_multiplier
    } else {
        1.0
    };
    let mut max_fall = cfg.max_fall_speed;
    if input.fall_speed_cap > 0.0 {
        max_fall = max_fall.min(input.fall_speed_cap);
    }
    let move_dir = f64::from(input.move_dir.signum());
    if body.dash_time > 0.0 {
        let speed = match stats.ability {
            AbilityKind::AirDash { speed, .. } => speed,
            _ => 0.0,
        };
        body.dash_time = (body.dash_time - dt).max(0.0);
        body.vx = body.facing * speed;
        body.vy = 0.0;
    } else if body.glide_time > 0.0 {
        let (speed, fall_speed) = match stats.ability {
            AbilityKind::Glide {
                speed, fall_speed, ..
            } => (speed, fall_speed),
            _ => (0.0, max_fall),
        };
        body.glide_time = (body.glide_time - dt).max(0.0);
        body.vx = body.facing * speed;
        body.vy = (body.vy + cfg.gravity * dt).min(fall_speed.min(max_fall));
    } else {
        body.vx = move_dir * stats.speed * speed_multiplier + belt;
        body.vy = (body.vy + cfg.gravity * dt).min(max_fall);
    }

    // Horizontal move.
    body.x += body.vx * dt;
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
        let own = body.scaffold(stats);
        let one_way = world
            .platforms
            .iter()
            .enumerate()
            .map(|(i, r)| (Some(i), r))
            .chain(world.backs.iter().map(|r| (None, r)))
            .chain(own.iter().map(|r| (None, r)));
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
        body.glide_time = 0.0;
        body.coyote = cfg.coyote_time;
    }

    // Springs launch whoever stands on or falls onto them.
    if body.vy >= 0.0 {
        let hitbox = body.hitbox(stats);
        if let Some(spring) = world.springs.iter().find(|s| hitbox.overlaps(&s.rect)) {
            body.vy = -spring.power;
            body.grounded = false;
            body.ground_platform = None;
            body.coyote = 0.0;
            body.jump_buffer = 0.0;
            body.dash_available = true;
            body.glide_time = 0.0;
            events.sprung = true;
        }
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
        #[serde(default)]
        speed_multiplier: f64,
        #[serde(default)]
        fall_speed_cap: f64,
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
        #[serde(default)]
        springs: Vec<Spring>,
        #[serde(default)]
        conveyors: Vec<Conveyor>,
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
            springs: &case.springs,
            conveyors: &case.conveyors,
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
                    speed_multiplier: segment.speed_multiplier,
                    fall_speed_cap: segment.fall_speed_cap,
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

    fn stats_of(c: &crate::content::Content, id: &str) -> Stats {
        let ch = c.characters.get(id).unwrap();
        Stats::from_defs(ch, c.abilities.get(&ch.ability_id).unwrap())
    }

    /// Jumps from the floor at y=15 and returns (apex height, landing x).
    fn jump_with(id: &str, ability_at: Option<u32>, move_dir: i8) -> (f64, f64) {
        let c = content();
        let stats = stats_of(&c, id);
        let solids = [Rect::new(0.0, 15.0, 32.0, 3.0)];
        let world = World {
            solids: &solids,
            stage_width: 32.0,
            ..World::default()
        };
        let mut body = Body::at(4.0, 15.0);
        body.grounded = true;
        let mut apex: f64 = 15.0;
        for tick in 0..240 {
            let input = StepInput {
                move_dir,
                jump: tick == 0,
                ability: ability_at == Some(tick),
                ..StepInput::default()
            };
            step(&mut body, &stats, input, &world, &c.game, 1.0 / 60.0);
            apex = apex.min(body.y);
            if tick > 2 && body.grounded {
                break;
            }
        }
        (15.0 - apex, body.x)
    }

    #[test]
    fn double_jump_goes_higher() {
        let (single, _) = jump_with("character.bouncer", None, 0);
        let (double, _) = jump_with("character.bouncer", Some(12), 0);
        assert!(double > single + 1.0, "single {single} double {double}");
    }

    #[test]
    fn glide_goes_farther() {
        let (_, plain) = jump_with("character.glider", None, 1);
        let (_, glided) = jump_with("character.glider", Some(10), 1);
        assert!(glided > plain + 4.0, "plain {plain} glided {glided}");
    }

    #[test]
    fn scaffold_is_a_mid_air_step() {
        let c = content();
        let stats = stats_of(&c, "character.builder");
        let solids = [Rect::new(0.0, 15.0, 32.0, 3.0)];
        let world = World {
            solids: &solids,
            stage_width: 32.0,
            ..World::default()
        };
        let mut body = Body::at(4.0, 15.0);
        body.grounded = true;
        for tick in 0..90 {
            let input = StepInput {
                jump: tick == 0,
                ability: tick == 14,
                ..StepInput::default()
            };
            step(&mut body, &stats, input, &world, &c.game, 1.0 / 60.0);
        }
        assert!(body.grounded);
        assert!(body.y < 14.0, "stands on the scaffold at {}", body.y);
        let top = body.scaffold(&stats).unwrap();
        assert!((top.top() - body.y).abs() < 1e-9);
        // It disappears after its duration and the builder drops to the floor.
        for _ in 0..200 {
            step(
                &mut body,
                &stats,
                StepInput::default(),
                &world,
                &c.game,
                1.0 / 60.0,
            );
        }
        assert_eq!(body.y, 15.0);
        assert!(body.scaffold(&stats).is_none());
    }

    #[test]
    fn spring_launches_and_conveyor_carries() {
        let c = content();
        let stats = stats_of(&c, "character.heavy");
        let solids = [Rect::new(0.0, 15.0, 32.0, 3.0)];
        let springs = [Spring {
            rect: Rect::new(3.0, 14.6, 1.5, 0.4),
            power: 24.0,
        }];
        let world = World {
            solids: &solids,
            springs: &springs,
            stage_width: 32.0,
            ..World::default()
        };
        let mut body = Body::at(3.75, 15.0);
        let mut apex: f64 = 15.0;
        for _ in 0..30 {
            let events = step(
                &mut body,
                &stats,
                StepInput::default(),
                &world,
                &c.game,
                1.0 / 60.0,
            );
            apex = apex.min(body.y);
            let _ = events;
        }
        assert!(15.0 - apex > 4.0, "spring apex {}", 15.0 - apex);

        let conveyors = [Conveyor {
            rect: Rect::new(0.0, 15.0, 32.0, 3.0),
            speed: 3.0,
        }];
        let world = World {
            solids: &solids,
            conveyors: &conveyors,
            stage_width: 32.0,
            ..World::default()
        };
        let mut body = Body::at(5.0, 15.0);
        body.grounded = true;
        for _ in 0..60 {
            step(
                &mut body,
                &stats,
                StepInput::default(),
                &world,
                &c.game,
                1.0 / 60.0,
            );
        }
        assert!((body.x - 8.0).abs() < 0.1, "carried to {}", body.x);
    }

    #[test]
    fn item_effects_change_speed_and_fall() {
        let c = content();
        let stats = stats_of(&c, "character.heavy");
        let world = World {
            stage_width: 32.0,
            ..World::default()
        };
        let mut fast = Body::at(5.0, 0.0);
        let mut slow = Body::at(5.0, 0.0);
        for _ in 0..60 {
            let boosted = StepInput {
                move_dir: 1,
                speed_multiplier: 1.4,
                fall_speed_cap: 5.0,
                ..StepInput::default()
            };
            step(&mut fast, &stats, boosted, &world, &c.game, 1.0 / 60.0);
            let plain = StepInput {
                move_dir: 1,
                ..StepInput::default()
            };
            step(&mut slow, &stats, plain, &world, &c.game, 1.0 / 60.0);
        }
        assert!((fast.x - 5.0 - 4.5 * 1.4).abs() < 1e-6);
        assert_eq!(fast.vy, 5.0);
        assert_eq!(slow.vy, c.game.max_fall_speed);
    }
}
