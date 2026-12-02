//! Content definitions: typed registries, CSV/JSON loading and validation.
//!
//! Items, map elements, characters and abilities share the same structure:
//! a definition (data), a registered behavior (code), and runtime instances.
//! Every definition names its behavior with `behavior_id`, and only
//! behaviors registered here can be instantiated.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt, fs,
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::rng::fnv1a;

pub const PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct ContentError {
    pub file: String,
    pub line: Option<u64>,
    pub message: String,
}

impl ContentError {
    fn new(file: &str, line: Option<u64>, message: impl Into<String>) -> Self {
        Self {
            file: file.to_string(),
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for ContentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{}:{}: {}", self.file, line, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

impl std::error::Error for ContentError {}

/// A typed registry keyed by stable definition IDs. Iteration follows the
/// order of the source file, so the lobby lists characters as written.
#[derive(Debug, Clone)]
pub struct Registry<T> {
    kind: &'static str,
    entries: BTreeMap<String, T>,
    order: Vec<String>,
}

impl<T> Registry<T> {
    pub fn new(kind: &'static str) -> Self {
        Self {
            kind,
            entries: BTreeMap::new(),
            order: Vec::new(),
        }
    }

    pub fn insert(&mut self, id: &str, value: T) -> Result<(), String> {
        if id.trim().is_empty() {
            return Err(format!("{} ID is empty", self.kind));
        }
        if self.entries.contains_key(id) {
            return Err(format!("duplicate {} ID `{id}`", self.kind));
        }
        self.entries.insert(id.to_string(), value);
        self.order.push(id.to_string());
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&T> {
        self.entries.get(id)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    #[allow(dead_code)]
    pub fn iter(&self) -> impl Iterator<Item = (&String, &T)> {
        self.order.iter().map(|id| (id, &self.entries[id]))
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.iter().map(|(_, v)| v)
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

// ---------------------------------------------------------------------------
// Definitions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GameConfig {
    pub stage_width: f64,
    pub stage_height: f64,
    pub fall_line_y: f64,
    pub gravity: f64,
    pub max_fall_speed: f64,
    pub coyote_time: f64,
    pub jump_buffer_time: f64,
    pub respawn_delay: f64,
    pub tick_rate: u32,
    pub snapshot_rate: u32,
    pub stages_per_run: u32,
    pub transition_time: f64,
    pub shop_range: f64,
    pub max_generation_attempts: u32,
    /// Players per room. Each player picks a different character.
    pub team_size: usize,
    /// Visual themes a stage can be drawn with (picked per stage from the seed).
    pub themes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub width: f64,
    pub height: f64,
    pub draw_width: f64,
    pub draw_height: f64,
    pub speed: f64,
    pub jump_velocity: f64,
    pub ability_id: String,
    pub material_id: String,
    /// Lobby swatch and flat-color fallback (`#rrggbb`).
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AbilityDef {
    pub id: String,
    pub behavior_id: String,
    pub name: String,
    pub description: String,
    pub duration: f64,
    pub cooldown: f64,
    pub speed: f64,
    /// `glide`: maximum falling speed while gliding.
    #[serde(default)]
    pub fall_speed: f64,
    /// `scaffold`: width of the platform in tiles.
    #[serde(default)]
    pub platform_width: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemDef {
    pub id: String,
    pub behavior_id: String,
    pub name: String,
    pub description: String,
    pub price: u32,
    /// `jump_boost`: initial jump speed multiplier.
    #[serde(default)]
    pub jump_multiplier: f64,
    /// Effect length in seconds for items used with Q.
    #[serde(default)]
    pub duration: f64,
    /// `speed_boost`: running speed multiplier.
    #[serde(default)]
    pub speed_multiplier: f64,
    /// `slow_fall`: maximum falling speed.
    #[serde(default)]
    pub fall_speed_cap: f64,
    /// `coin_magnet`: extra coin pickup range in tiles.
    #[serde(default)]
    pub magnet_range: f64,
}

/// How the Q key treats an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemUse {
    /// Q toggles "armed"; the item is consumed by its trigger (jump boost).
    Arm,
    /// Q consumes the item at once and starts a timed effect.
    Activate,
    /// No key: the item works while carried and is consumed when it triggers.
    Passive,
}

impl ItemDef {
    pub fn usage(&self) -> ItemUse {
        match self.behavior_id.as_str() {
            "jump_boost" => ItemUse::Arm,
            "rescue" => ItemUse::Passive,
            _ => ItemUse::Activate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollisionKind {
    None,
    Solid,
    OneWay,
    Trigger,
}

impl CollisionKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "solid" => Some(Self::Solid),
            "one_way" => Some(Self::OneWay),
            "trigger" => Some(Self::Trigger),
            _ => None,
        }
    }
}

/// Kept whole so later tooling can list definitions.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MapElementDef {
    pub id: String,
    pub behavior_id: String,
    pub collision_kind: CollisionKind,
    pub material_id: String,
    pub defaults: Map<String, Value>,
}

/// Placement parameters understood by the stage generator for every element.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Variation {
    pub vary_x: f64,
    pub vary_y: f64,
    pub group: Option<String>,
    pub chance: f64,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Placement {
    pub template_id: String,
    pub instance_id: String,
    pub element_id: String,
    pub behavior_id: String,
    pub material_id: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub target: Option<String>,
    /// Behavior parameters: element defaults overridden by the placement.
    pub params: Map<String, Value>,
    pub variation: Variation,
    pub line: u64,
}

#[derive(Debug, Clone)]
pub struct Template {
    pub id: String,
    pub placements: Vec<Placement>,
}

// ---------------------------------------------------------------------------
// Behaviors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub enum ParamKind {
    Number { min: f64, max: f64 },
    Integer { min: i64, max: i64 },
    Bool,
    ItemRef,
}

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamKind,
}

/// The runtime element a map behavior produces for a placed instance.
#[derive(Debug, Clone, PartialEq)]
pub enum ElementKind {
    Solid,
    Spawn,
    Goal,
    Coin {
        value: u32,
    },
    Shop {
        item_id: String,
        price: u32,
        stock: u32,
    },
    Switch {
        latch: bool,
    },
    MovingPlatform {
        dx: f64,
        dy: f64,
        speed: f64,
    },
    /// Touching it knocks the character out like a fall.
    Hazard,
    /// Launches a character standing on it upward.
    Spring {
        power: f64,
    },
    /// One-way platform that gives way after being stood on, then returns.
    Crumble {
        delay: f64,
        respawn: f64,
    },
    /// Solid ground that carries characters standing on it sideways.
    Conveyor {
        speed: f64,
    },
    /// One-way platform that shuttles back and forth without a switch.
    LoopPlatform {
        dx: f64,
        dy: f64,
        speed: f64,
    },
}

/// A registered map element behavior ("class"). The CSV `behavior_id`
/// selects one of these; parameters are checked against `params`.
pub struct MapBehavior {
    pub id: &'static str,
    pub collision_kind: CollisionKind,
    pub params: &'static [ParamSpec],
    pub emits: &'static [&'static str],
    pub accepts: &'static [&'static str],
    pub build: fn(&Map<String, Value>) -> ElementKind,
}

impl fmt::Debug for MapBehavior {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapBehavior").field("id", &self.id).finish()
    }
}

fn num(params: &Map<String, Value>, key: &str) -> f64 {
    params.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

pub static MAP_BEHAVIORS: &[MapBehavior] = &[
    MapBehavior {
        id: "static_solid",
        collision_kind: CollisionKind::Solid,
        params: &[],
        emits: &[],
        accepts: &[],
        build: |_| ElementKind::Solid,
    },
    MapBehavior {
        id: "spawn_point",
        collision_kind: CollisionKind::None,
        params: &[],
        emits: &[],
        accepts: &[],
        build: |_| ElementKind::Spawn,
    },
    MapBehavior {
        id: "goal_zone",
        collision_kind: CollisionKind::Trigger,
        params: &[],
        emits: &[],
        accepts: &[],
        build: |_| ElementKind::Goal,
    },
    MapBehavior {
        id: "collect_coin",
        collision_kind: CollisionKind::Trigger,
        params: &[ParamSpec {
            name: "value",
            kind: ParamKind::Integer { min: 1, max: 100 },
        }],
        emits: &[],
        accepts: &[],
        build: |p| ElementKind::Coin {
            value: num(p, "value") as u32,
        },
    },
    MapBehavior {
        id: "shop",
        collision_kind: CollisionKind::Trigger,
        params: &[
            ParamSpec {
                name: "item_id",
                kind: ParamKind::ItemRef,
            },
            ParamSpec {
                name: "price",
                kind: ParamKind::Integer { min: 0, max: 999 },
            },
            ParamSpec {
                name: "stock",
                kind: ParamKind::Integer { min: 0, max: 99 },
            },
        ],
        emits: &[],
        accepts: &[],
        build: |p| ElementKind::Shop {
            item_id: p
                .get("item_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            price: num(p, "price") as u32,
            stock: num(p, "stock") as u32,
        },
    },
    MapBehavior {
        id: "pressure_switch",
        collision_kind: CollisionKind::Trigger,
        params: &[ParamSpec {
            name: "latch",
            kind: ParamKind::Bool,
        }],
        emits: &["pressed"],
        accepts: &[],
        build: |p| ElementKind::Switch {
            latch: p.get("latch").and_then(Value::as_bool).unwrap_or(false),
        },
    },
    MapBehavior {
        id: "move_on_signal",
        collision_kind: CollisionKind::OneWay,
        params: MOVE_PARAMS,
        emits: &[],
        accepts: &["pressed"],
        build: |p| ElementKind::MovingPlatform {
            dx: num(p, "dx"),
            dy: num(p, "dy"),
            speed: num(p, "speed"),
        },
    },
    MapBehavior {
        id: "hazard",
        collision_kind: CollisionKind::Trigger,
        params: &[],
        emits: &[],
        accepts: &[],
        build: |_| ElementKind::Hazard,
    },
    MapBehavior {
        id: "bounce_pad",
        collision_kind: CollisionKind::Trigger,
        params: &[ParamSpec {
            name: "power",
            kind: ParamKind::Number {
                min: 5.0,
                max: 40.0,
            },
        }],
        emits: &[],
        accepts: &[],
        build: |p| ElementKind::Spring {
            power: num(p, "power"),
        },
    },
    MapBehavior {
        id: "crumble_platform",
        collision_kind: CollisionKind::OneWay,
        params: &[
            ParamSpec {
                name: "delay",
                kind: ParamKind::Number { min: 0.1, max: 5.0 },
            },
            ParamSpec {
                name: "respawn",
                kind: ParamKind::Number {
                    min: 0.5,
                    max: 30.0,
                },
            },
        ],
        emits: &[],
        accepts: &[],
        build: |p| ElementKind::Crumble {
            delay: num(p, "delay"),
            respawn: num(p, "respawn"),
        },
    },
    MapBehavior {
        id: "conveyor",
        collision_kind: CollisionKind::Solid,
        params: &[ParamSpec {
            name: "speed",
            kind: ParamKind::Number {
                min: -10.0,
                max: 10.0,
            },
        }],
        emits: &[],
        accepts: &[],
        build: |p| ElementKind::Conveyor {
            speed: num(p, "speed"),
        },
    },
    MapBehavior {
        id: "move_loop",
        collision_kind: CollisionKind::OneWay,
        params: MOVE_PARAMS,
        emits: &[],
        accepts: &[],
        build: |p| ElementKind::LoopPlatform {
            dx: num(p, "dx"),
            dy: num(p, "dy"),
            speed: num(p, "speed"),
        },
    },
];

const MOVE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: "dx",
        kind: ParamKind::Number {
            min: -32.0,
            max: 32.0,
        },
    },
    ParamSpec {
        name: "dy",
        kind: ParamKind::Number {
            min: -18.0,
            max: 18.0,
        },
    },
    ParamSpec {
        name: "speed",
        kind: ParamKind::Number {
            min: 0.5,
            max: 20.0,
        },
    },
];

pub const ABILITY_BEHAVIORS: &[&str] = &["brace", "air_dash", "double_jump", "glide", "scaffold"];
pub const ITEM_BEHAVIORS: &[&str] = &[
    "jump_boost",
    "slow_fall",
    "speed_boost",
    "coin_magnet",
    "rescue",
];
/// Shop `item_id` that picks a random item per stage.
pub const RANDOM_ITEM: &str = "*";

const LAYOUT_PARAMS: &[&str] = &["vary_x", "vary_y", "group", "chance"];

// ---------------------------------------------------------------------------
// Loaded content
// ---------------------------------------------------------------------------

#[allow(dead_code)]
#[derive(Debug)]
pub struct Content {
    pub version: String,
    pub game: GameConfig,
    pub characters: Registry<CharacterDef>,
    pub abilities: Registry<AbilityDef>,
    pub items: Registry<ItemDef>,
    pub map_elements: Registry<MapElementDef>,
    pub map_behaviors: Registry<&'static MapBehavior>,
    pub templates: Vec<Template>,
}

/// The part of the content the client needs for prediction and display.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientContent<'a> {
    pub protocol_version: u32,
    pub content_version: &'a str,
    pub game: &'a GameConfig,
    pub characters: Vec<&'a CharacterDef>,
    pub abilities: Vec<&'a AbilityDef>,
    pub items: Vec<&'a ItemDef>,
}

pub struct SourceFiles<'a> {
    pub game: &'a str,
    pub characters: &'a str,
    pub abilities: &'a str,
    pub items: &'a str,
    pub map_elements: &'a str,
    pub stage_layouts: &'a str,
}

impl Content {
    pub fn load_dir(dir: &Path) -> Result<Self, ContentError> {
        let read = |name: &str| {
            fs::read_to_string(dir.join(name))
                .map_err(|error| ContentError::new(name, None, error.to_string()))
        };
        let game = read("game.json")?;
        let characters = read("characters.json")?;
        let abilities = read("abilities.json")?;
        let items = read("items.json")?;
        let map_elements = read("map-elements.csv")?;
        let stage_layouts = read("stage-layouts.csv")?;
        Self::from_sources(&SourceFiles {
            game: &game,
            characters: &characters,
            abilities: &abilities,
            items: &items,
            map_elements: &map_elements,
            stage_layouts: &stage_layouts,
        })
    }

    pub fn from_sources(src: &SourceFiles) -> Result<Self, ContentError> {
        let mut digest = String::new();
        for part in [
            src.game,
            src.characters,
            src.abilities,
            src.items,
            src.map_elements,
            src.stage_layouts,
        ] {
            digest.push_str(part);
            digest.push('\u{1f}');
        }
        let version = format!("{:016x}", fnv1a(digest.as_bytes()));

        let game: GameConfig = parse_json("game.json", src.game)?;

        let mut map_behaviors = Registry::new("map behavior");
        for behavior in MAP_BEHAVIORS {
            map_behaviors
                .insert(behavior.id, behavior)
                .map_err(|m| ContentError::new("map behaviors", None, m))?;
        }

        let mut abilities = Registry::new("ability");
        for def in parse_json::<Vec<AbilityDef>>("abilities.json", src.abilities)? {
            if !ABILITY_BEHAVIORS.contains(&def.behavior_id.as_str()) {
                return Err(ContentError::new(
                    "abilities.json",
                    None,
                    format!(
                        "ability `{}` uses unknown behavior `{}`",
                        def.id, def.behavior_id
                    ),
                ));
            }
            if def.duration < 0.0 || def.cooldown < 0.0 {
                return Err(ContentError::new(
                    "abilities.json",
                    None,
                    format!("ability `{}` has a negative duration or cooldown", def.id),
                ));
            }
            if let Some(problem) = ability_problem(&def) {
                return Err(ContentError::new(
                    "abilities.json",
                    None,
                    format!("ability `{}` {problem}", def.id),
                ));
            }
            let id = def.id.clone();
            abilities
                .insert(&id, def)
                .map_err(|m| ContentError::new("abilities.json", None, m))?;
        }

        let mut items = Registry::new("item");
        for def in parse_json::<Vec<ItemDef>>("items.json", src.items)? {
            if !ITEM_BEHAVIORS.contains(&def.behavior_id.as_str()) {
                return Err(ContentError::new(
                    "items.json",
                    None,
                    format!(
                        "item `{}` uses unknown behavior `{}`",
                        def.id, def.behavior_id
                    ),
                ));
            }
            if let Some(problem) = item_problem(&def) {
                return Err(ContentError::new(
                    "items.json",
                    None,
                    format!("item `{}` {problem}", def.id),
                ));
            }
            let id = def.id.clone();
            items
                .insert(&id, def)
                .map_err(|m| ContentError::new("items.json", None, m))?;
        }

        let mut characters = Registry::new("character");
        for def in parse_json::<Vec<CharacterDef>>("characters.json", src.characters)? {
            if !abilities.contains(&def.ability_id) {
                return Err(ContentError::new(
                    "characters.json",
                    None,
                    format!(
                        "character `{}` references unknown ability `{}`",
                        def.id, def.ability_id
                    ),
                ));
            }
            if def.width <= 0.0 || def.height <= 0.0 || def.width > 1.2 || def.height > 1.6 {
                return Err(ContentError::new(
                    "characters.json",
                    None,
                    format!(
                        "character `{}` hitbox must be within 1.2 x 1.6 tiles",
                        def.id
                    ),
                ));
            }
            let id = def.id.clone();
            characters
                .insert(&id, def)
                .map_err(|m| ContentError::new("characters.json", None, m))?;
        }
        if game.team_size == 0 || game.team_size > characters.len() {
            return Err(ContentError::new(
                "game.json",
                None,
                format!(
                    "teamSize must be within 1..{} (one character per player)",
                    characters.len()
                ),
            ));
        }
        if game.themes.is_empty() {
            return Err(ContentError::new(
                "game.json",
                None,
                "themes must not be empty",
            ));
        }

        let map_elements = parse_map_elements(src.map_elements, &map_behaviors, &items)?;
        let templates = parse_layouts(
            src.stage_layouts,
            &map_elements,
            &map_behaviors,
            &items,
            &game,
        )?;

        Ok(Self {
            version,
            game,
            characters,
            abilities,
            items,
            map_elements,
            map_behaviors,
            templates,
        })
    }

    pub fn client_content(&self) -> ClientContent<'_> {
        ClientContent {
            protocol_version: PROTOCOL_VERSION,
            content_version: &self.version,
            game: &self.game,
            characters: self.characters.values().collect(),
            abilities: self.abilities.values().collect(),
            items: self.items.values().collect(),
        }
    }

    pub fn template(&self, id: &str) -> Option<&Template> {
        self.templates.iter().find(|t| t.id == id)
    }
}

fn item_problem(def: &ItemDef) -> Option<&'static str> {
    let positive = |v: f64| v.is_finite() && v > 0.0;
    match def.behavior_id.as_str() {
        "jump_boost" if !(1.0..=3.0).contains(&def.jump_multiplier) => {
            Some("jumpMultiplier must be within 1..3")
        }
        "slow_fall" | "speed_boost" | "coin_magnet"
            if !(positive(def.duration) && def.duration <= 60.0) =>
        {
            Some("duration must be within 0..60 seconds")
        }
        "slow_fall" if !(positive(def.fall_speed_cap) && def.fall_speed_cap <= 24.0) => {
            Some("fallSpeedCap must be within 0..24")
        }
        "speed_boost" if !(1.0..=3.0).contains(&def.speed_multiplier) => {
            Some("speedMultiplier must be within 1..3")
        }
        "coin_magnet" if !(positive(def.magnet_range) && def.magnet_range <= 8.0) => {
            Some("magnetRange must be within 0..8")
        }
        _ => None,
    }
}

fn ability_problem(def: &AbilityDef) -> Option<&'static str> {
    match def.behavior_id.as_str() {
        "air_dash" | "double_jump" if def.speed <= 0.0 => Some("needs a positive speed"),
        "glide" if def.speed <= 0.0 || def.fall_speed <= 0.0 || def.duration <= 0.0 => {
            Some("needs a positive speed, fallSpeed and duration")
        }
        "scaffold" if !(0.5..=4.0).contains(&def.platform_width) || def.duration <= 0.0 => {
            Some("needs platformWidth within 0.5..4 and a positive duration")
        }
        _ => None,
    }
}

fn parse_json<T: for<'de> Deserialize<'de>>(file: &str, text: &str) -> Result<T, ContentError> {
    serde_json::from_str(text)
        .map_err(|error| ContentError::new(file, Some(error.line() as u64), error.to_string()))
}

fn csv_rows(
    file: &str,
    text: &str,
    expected: &[&str],
) -> Result<Vec<(u64, csv::StringRecord)>, ContentError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(text.as_bytes());
    let headers = reader
        .headers()
        .map_err(|e| ContentError::new(file, Some(1), e.to_string()))?
        .clone();
    let found: Vec<&str> = headers.iter().collect();
    if found != expected {
        return Err(ContentError::new(
            file,
            Some(1),
            format!("expected header `{}`", expected.join(",")),
        ));
    }
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| {
            let line = e.position().map(|p| p.line());
            ContentError::new(file, line, e.to_string())
        })?;
        let line = record.position().map(|p| p.line()).unwrap_or(0);
        rows.push((line, record));
    }
    Ok(rows)
}

fn parse_object(file: &str, line: u64, text: &str) -> Result<Map<String, Value>, ContentError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(ContentError::new(
            file,
            Some(line),
            "parameters must be a JSON object",
        )),
        Err(e) => Err(ContentError::new(
            file,
            Some(line),
            format!("invalid JSON parameters: {e}"),
        )),
    }
}

fn check_params(
    file: &str,
    line: u64,
    behavior: &MapBehavior,
    params: &Map<String, Value>,
    items: &Registry<ItemDef>,
    allow_layout: bool,
) -> Result<(), ContentError> {
    for (key, value) in params {
        if allow_layout && LAYOUT_PARAMS.contains(&key.as_str()) {
            continue;
        }
        let Some(spec) = behavior.params.iter().find(|s| s.name == key) else {
            return Err(ContentError::new(
                file,
                Some(line),
                format!(
                    "parameter `{key}` is not defined by behavior `{}`",
                    behavior.id
                ),
            ));
        };
        let ok = match spec.kind {
            ParamKind::Number { min, max } => {
                value.as_f64().is_some_and(|v| (min..=max).contains(&v))
            }
            ParamKind::Integer { min, max } => {
                value.as_i64().is_some_and(|v| (min..=max).contains(&v))
            }
            ParamKind::Bool => value.is_boolean(),
            ParamKind::ItemRef => value
                .as_str()
                .is_some_and(|id| id == RANDOM_ITEM || items.contains(id)),
        };
        if !ok {
            return Err(ContentError::new(
                file,
                Some(line),
                format!(
                    "parameter `{key}` has an invalid value {value} ({:?})",
                    spec.kind
                ),
            ));
        }
    }
    Ok(())
}

fn parse_map_elements(
    text: &str,
    behaviors: &Registry<&'static MapBehavior>,
    items: &Registry<ItemDef>,
) -> Result<Registry<MapElementDef>, ContentError> {
    const FILE: &str = "map-elements.csv";
    let mut registry = Registry::new("map element");
    for (line, row) in csv_rows(
        FILE,
        text,
        &[
            "element_id",
            "behavior_id",
            "collision_kind",
            "material_id",
            "defaults_json",
        ],
    )? {
        let id = row[0].trim();
        let behavior_id = row[1].trim();
        let Some(behavior) = behaviors.get(behavior_id) else {
            return Err(ContentError::new(
                FILE,
                Some(line),
                format!("unknown behavior `{behavior_id}`"),
            ));
        };
        let Some(collision_kind) = CollisionKind::parse(row[2].trim()) else {
            return Err(ContentError::new(
                FILE,
                Some(line),
                format!("unknown collision kind `{}`", &row[2]),
            ));
        };
        if collision_kind != behavior.collision_kind {
            return Err(ContentError::new(
                FILE,
                Some(line),
                format!(
                    "behavior `{behavior_id}` requires collision kind {:?}",
                    behavior.collision_kind
                ),
            ));
        }
        let defaults = parse_object(FILE, line, &row[4])?;
        check_params(FILE, line, behavior, &defaults, items, false)?;
        for spec in behavior.params {
            if !defaults.contains_key(spec.name) {
                return Err(ContentError::new(
                    FILE,
                    Some(line),
                    format!("missing default for parameter `{}`", spec.name),
                ));
            }
        }
        registry
            .insert(
                id,
                MapElementDef {
                    id: id.to_string(),
                    behavior_id: behavior_id.to_string(),
                    collision_kind,
                    material_id: row[3].trim().to_string(),
                    defaults,
                },
            )
            .map_err(|m| ContentError::new(FILE, Some(line), m))?;
    }
    Ok(registry)
}

fn parse_number(file: &str, line: u64, name: &str, text: &str) -> Result<f64, ContentError> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| ContentError::new(file, Some(line), format!("`{name}` must be a number")))
}

fn parse_layouts(
    text: &str,
    elements: &Registry<MapElementDef>,
    behaviors: &Registry<&'static MapBehavior>,
    items: &Registry<ItemDef>,
    game: &GameConfig,
) -> Result<Vec<Template>, ContentError> {
    const FILE: &str = "stage-layouts.csv";
    let mut templates: Vec<Template> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (line, row) in csv_rows(
        FILE,
        text,
        &[
            "template_id",
            "instance_id",
            "element_id",
            "x",
            "y",
            "w",
            "h",
            "target_instance_id",
            "params_json",
        ],
    )? {
        let template_id = row[0].trim().to_string();
        let instance_id = row[1].trim().to_string();
        let element_id = row[2].trim();
        if template_id.is_empty() || instance_id.is_empty() {
            return Err(ContentError::new(
                FILE,
                Some(line),
                "template and instance IDs are required",
            ));
        }
        if !seen.insert((template_id.clone(), instance_id.clone())) {
            return Err(ContentError::new(
                FILE,
                Some(line),
                format!("duplicate instance ID `{instance_id}` in template `{template_id}`"),
            ));
        }
        let Some(def) = elements.get(element_id) else {
            return Err(ContentError::new(
                FILE,
                Some(line),
                format!("unknown element `{element_id}`"),
            ));
        };
        let behavior = behaviors.get(&def.behavior_id).expect("validated behavior");
        let x = parse_number(FILE, line, "x", &row[3])?;
        let y = parse_number(FILE, line, "y", &row[4])?;
        let w = parse_number(FILE, line, "w", &row[5])?;
        let h = parse_number(FILE, line, "h", &row[6])?;
        if w < 0.0 || h < 0.0 {
            return Err(ContentError::new(
                FILE,
                Some(line),
                "size must not be negative",
            ));
        }
        if x < 0.0 || y < 0.0 || x + w > game.stage_width || y + h > game.stage_height {
            return Err(ContentError::new(
                FILE,
                Some(line),
                format!(
                    "placement is outside the {}x{} stage",
                    game.stage_width, game.stage_height
                ),
            ));
        }
        let overrides = parse_object(FILE, line, &row[8])?;
        check_params(FILE, line, behavior, &overrides, items, true)?;
        let variation = Variation {
            vary_x: overrides
                .get("vary_x")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            vary_y: overrides
                .get("vary_y")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            group: overrides
                .get("group")
                .and_then(Value::as_str)
                .map(str::to_string),
            chance: overrides
                .get("chance")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
        };
        if !(0.0..=8.0).contains(&variation.vary_x)
            || !(0.0..=8.0).contains(&variation.vary_y)
            || !(0.0..=1.0).contains(&variation.chance)
        {
            return Err(ContentError::new(
                FILE,
                Some(line),
                "vary_x/vary_y must be within 0..8 and chance within 0..1",
            ));
        }
        let mut params = def.defaults.clone();
        for (key, value) in overrides {
            if !LAYOUT_PARAMS.contains(&key.as_str()) {
                params.insert(key, value);
            }
        }
        let target = Some(row[7].trim().to_string()).filter(|t| !t.is_empty());
        let placement = Placement {
            template_id: template_id.clone(),
            instance_id,
            element_id: element_id.to_string(),
            behavior_id: def.behavior_id.clone(),
            material_id: def.material_id.clone(),
            x,
            y,
            w,
            h,
            target,
            params,
            variation,
            line,
        };
        match templates.iter_mut().find(|t| t.id == template_id) {
            Some(t) => t.placements.push(placement),
            None => templates.push(Template {
                id: template_id,
                placements: vec![placement],
            }),
        }
    }

    for template in &templates {
        let by_id: HashMap<&str, &Placement> = template
            .placements
            .iter()
            .map(|p| (p.instance_id.as_str(), p))
            .collect();
        let mut spawns = 0;
        let mut goals = 0;
        for p in &template.placements {
            let behavior = behaviors.get(&p.behavior_id).expect("validated behavior");
            match (behavior.build)(&p.params) {
                ElementKind::Spawn => spawns += 1,
                ElementKind::Goal => goals += 1,
                _ => {}
            }
            match (&p.target, behavior.emits.is_empty()) {
                (Some(target), false) => {
                    let Some(target_p) = by_id.get(target.as_str()) else {
                        return Err(ContentError::new(
                            FILE,
                            Some(p.line),
                            format!("unknown target instance `{target}`"),
                        ));
                    };
                    let target_b = behaviors.get(&target_p.behavior_id).expect("validated");
                    if !behavior.emits.iter().any(|e| target_b.accepts.contains(e)) {
                        return Err(ContentError::new(
                            FILE,
                            Some(p.line),
                            format!(
                                "target `{target}` does not accept events {:?}",
                                behavior.emits
                            ),
                        ));
                    }
                }
                (Some(_), true) => {
                    return Err(ContentError::new(
                        FILE,
                        Some(p.line),
                        format!("behavior `{}` does not send events", behavior.id),
                    ));
                }
                (None, false) => {
                    return Err(ContentError::new(
                        FILE,
                        Some(p.line),
                        format!("behavior `{}` needs target_instance_id", behavior.id),
                    ));
                }
                (None, true) => {}
            }
        }
        let first = template.placements[0].line;
        if spawns < game.team_size {
            return Err(ContentError::new(
                FILE,
                Some(first),
                format!(
                    "template `{}` needs {} spawn points",
                    template.id, game.team_size
                ),
            ));
        }
        if goals != 1 {
            return Err(ContentError::new(
                FILE,
                Some(first),
                format!("template `{}` needs exactly one goal", template.id),
            ));
        }
    }
    if templates.is_empty() {
        return Err(ContentError::new(FILE, None, "no stage templates"));
    }
    Ok(templates)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn sources() -> [String; 6] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../content");
        [
            "game.json",
            "characters.json",
            "abilities.json",
            "items.json",
            "map-elements.csv",
            "stage-layouts.csv",
        ]
        .map(|name| fs::read_to_string(dir.join(name)).unwrap())
    }

    pub fn load_with(edit: impl FnOnce(&mut [String; 6])) -> Result<Content, ContentError> {
        let mut s = sources();
        edit(&mut s);
        Content::from_sources(&SourceFiles {
            game: &s[0],
            characters: &s[1],
            abilities: &s[2],
            items: &s[3],
            map_elements: &s[4],
            stage_layouts: &s[5],
        })
    }

    pub fn content() -> Content {
        load_with(|_| {}).expect("repository content is valid")
    }

    #[test]
    fn repository_content_loads() {
        let c = content();
        assert_eq!(c.characters.len(), 5);
        assert_eq!(c.abilities.len(), 5);
        assert_eq!(c.items.len(), 5);
        assert!(c.templates.len() >= 9);
        assert_eq!(c.version.len(), 16);
        for behavior in [
            "hazard",
            "bounce_pad",
            "crumble_platform",
            "conveyor",
            "move_loop",
        ] {
            assert!(c.map_behaviors.contains(behavior), "{behavior}");
        }
    }

    #[test]
    fn item_and_ability_parameters_are_checked() {
        let err = load_with(|s| {
            s[3] = s[3].replace("\"speedMultiplier\": 1.4", "\"speedMultiplier\": 9")
        })
        .unwrap_err();
        assert_eq!(err.file, "items.json");
        assert!(err.message.contains("speedMultiplier"), "{err}");
        let err =
            load_with(|s| s[2] = s[2].replace("\"platformWidth\": 2", "\"platformWidth\": 0"))
                .unwrap_err();
        assert_eq!(err.file, "abilities.json");
        let err =
            load_with(|s| s[0] = s[0].replace("\"teamSize\": 2", "\"teamSize\": 9")).unwrap_err();
        assert_eq!(err.file, "game.json");
        let err = load_with(|s| {
            s[4].push_str("map.bad_spring,bounce_pad,trigger,spring,\"{\"\"power\"\":99}\"\n")
        })
        .unwrap_err();
        assert!(err.message.contains("invalid value"), "{err}");
        let err =
            load_with(|s| s[4].push_str("map.bad_spikes,hazard,solid,spikes,{}\n")).unwrap_err();
        assert!(err.message.contains("collision kind"), "{err}");
    }

    #[test]
    fn duplicate_instance_reports_line() {
        let err = load_with(|s| {
            s[5].push_str("steps,coin_1,map.coin,1,1,0.5,0.5,,{}\n");
        })
        .unwrap_err();
        assert_eq!(err.file, "stage-layouts.csv");
        assert!(err.line.unwrap() > 1);
        assert!(err.message.contains("duplicate"), "{err}");
    }

    #[test]
    fn unknown_reference_and_params_are_rejected() {
        let err = load_with(|s| s[5].push_str("steps,x1,map.nothing,1,1,1,1,,{}\n")).unwrap_err();
        assert!(err.message.contains("unknown element"), "{err}");

        let err =
            load_with(|s| s[5].push_str("steps,x1,map.coin,1,1,1,1,,\"{\"\"bogus\"\":1}\"\n"))
                .unwrap_err();
        assert!(err.message.contains("not defined"), "{err}");

        let err =
            load_with(|s| s[5].push_str("steps,x1,map.coin,1,1,1,1,,\"{\"\"value\"\":0}\"\n"))
                .unwrap_err();
        assert!(err.message.contains("invalid value"), "{err}");
    }

    #[test]
    fn out_of_range_placement_is_rejected() {
        let err =
            load_with(|s| s[5].push_str("steps,x1,map.coin,31.8,1,0.5,0.5,,{}\n")).unwrap_err();
        assert!(err.message.contains("outside"), "{err}");
    }

    #[test]
    fn event_wiring_is_checked() {
        let err = load_with(|s| s[5].push_str("valley,sw2,map.switch,1,1,1,0.25,coin_1,{}\n"))
            .unwrap_err();
        assert!(err.message.contains("does not accept"), "{err}");
        let err =
            load_with(|s| s[5].push_str("valley,sw2,map.switch,1,1,1,0.25,,{}\n")).unwrap_err();
        assert!(err.message.contains("needs target"), "{err}");
    }

    #[test]
    fn unknown_ability_and_behavior_are_rejected() {
        let err = load_with(|s| s[1] = s[1].replace("ability.brace", "ability.none")).unwrap_err();
        assert_eq!(err.file, "characters.json");
        let err = load_with(|s| s[4] = s[4].replace("collect_coin", "collect_gems")).unwrap_err();
        assert_eq!(err.file, "map-elements.csv");
        assert_eq!(err.line, Some(5));
    }
}
