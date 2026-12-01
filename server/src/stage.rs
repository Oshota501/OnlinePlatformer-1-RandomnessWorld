//! Stage generation from CSV templates, placement checks and the
//! reachability test that guarantees a route to the goal for the team.

use std::collections::HashMap;

use serde::Serialize;

use crate::{
    content::{Content, ElementKind, Template},
    physics::{AbilityKind, Rect, Stats},
    rng::{SplitMix64, fnv1a, mix},
};

const SNAP: f64 = 0.25;
/// Safety margins for the reachability estimate.
const HEIGHT_MARGIN: f64 = 0.9;
const DISTANCE_MARGIN: f64 = 0.85;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SolidDef {
    #[serde(flatten)]
    pub rect: Rect,
    pub material: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CoinDef {
    pub id: String,
    #[serde(flatten)]
    pub rect: Rect,
    pub value: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ShopDef {
    pub id: String,
    #[serde(flatten)]
    pub rect: Rect,
    pub item_id: String,
    pub price: u32,
    pub stock: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SwitchDef {
    pub id: String,
    #[serde(flatten)]
    pub rect: Rect,
    pub target: String,
    pub latch: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlatformDef {
    pub id: String,
    #[serde(flatten)]
    pub rect: Rect,
    pub dx: f64,
    pub dy: f64,
    pub speed: f64,
    pub material: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StageLayout {
    pub template_id: String,
    /// True when generation failed and the verified fixed layout is used.
    pub fixed: bool,
    pub attempts: u32,
    pub width: f64,
    pub height: f64,
    pub fall_y: f64,
    pub solids: Vec<SolidDef>,
    pub spawns: Vec<[f64; 2]>,
    pub goal: Rect,
    pub coins: Vec<CoinDef>,
    pub shops: Vec<ShopDef>,
    pub switches: Vec<SwitchDef>,
    pub platforms: Vec<PlatformDef>,
}

impl StageLayout {
    pub fn solid_rects(&self) -> Vec<Rect> {
        self.solids.iter().map(|s| s.rect).collect()
    }
}

fn snapped_offset(rng: &mut SplitMix64, vary: f64) -> f64 {
    let steps = (vary / SNAP).floor() as i64;
    if steps <= 0 {
        return 0.0;
    }
    let k = rng.below((steps * 2 + 1) as usize) as i64 - steps;
    k as f64 * SNAP
}

/// Places a template. With `rng`, applies the template's allowed variation.
pub fn build_layout(
    content: &Content,
    template: &Template,
    mut rng: Option<&mut SplitMix64>,
) -> Result<StageLayout, String> {
    let game = &content.game;
    // One offset per group (or per instance without a group).
    let mut group_vary: HashMap<String, (f64, f64)> = HashMap::new();
    for p in &template.placements {
        let key = p
            .variation
            .group
            .clone()
            .unwrap_or_else(|| p.instance_id.clone());
        let entry = group_vary.entry(key).or_insert((0.0, 0.0));
        entry.0 = entry.0.max(p.variation.vary_x);
        entry.1 = entry.1.max(p.variation.vary_y);
    }
    let mut offsets: HashMap<String, (f64, f64)> = HashMap::new();
    let mut keys: Vec<&String> = group_vary.keys().collect();
    keys.sort();
    for key in keys {
        let (vx, vy) = group_vary[key];
        let offset = match rng.as_deref_mut() {
            Some(rng) => (snapped_offset(rng, vx), snapped_offset(rng, vy)),
            None => (0.0, 0.0),
        };
        offsets.insert(key.clone(), offset);
    }

    let mut layout = StageLayout {
        template_id: template.id.clone(),
        fixed: rng.is_none(),
        attempts: 0,
        width: game.stage_width,
        height: game.stage_height,
        fall_y: game.fall_line_y,
        solids: Vec::new(),
        spawns: Vec::new(),
        goal: Rect::new(0.0, 0.0, 0.0, 0.0),
        coins: Vec::new(),
        shops: Vec::new(),
        switches: Vec::new(),
        platforms: Vec::new(),
    };

    for p in &template.placements {
        if let Some(rng) = rng.as_deref_mut()
            && p.variation.chance < 1.0
            && rng.next_f64() >= p.variation.chance
        {
            continue;
        }
        let key = p
            .variation
            .group
            .clone()
            .unwrap_or_else(|| p.instance_id.clone());
        let (ox, oy) = offsets[&key];
        let rect = Rect::new(p.x + ox, p.y + oy, p.w, p.h);
        if rect.left() < 0.0
            || rect.top() < 0.0
            || rect.right() > game.stage_width + 1e-9
            || rect.bottom() > game.stage_height + 1e-9
        {
            return Err(format!("`{}` was moved outside the stage", p.instance_id));
        }
        let behavior = content
            .map_behaviors
            .get(&p.behavior_id)
            .ok_or_else(|| format!("unknown behavior `{}`", p.behavior_id))?;
        match (behavior.build)(&p.params) {
            ElementKind::Solid => layout.solids.push(SolidDef {
                rect,
                material: p.material_id.clone(),
            }),
            ElementKind::Spawn => layout.spawns.push([rect.x + rect.w / 2.0, rect.bottom()]),
            ElementKind::Goal => layout.goal = rect,
            ElementKind::Coin { value } => layout.coins.push(CoinDef {
                id: p.instance_id.clone(),
                rect,
                value,
            }),
            ElementKind::Shop {
                item_id,
                price,
                stock,
            } => layout.shops.push(ShopDef {
                id: p.instance_id.clone(),
                rect,
                item_id,
                price,
                stock,
            }),
            ElementKind::Switch { latch } => layout.switches.push(SwitchDef {
                id: p.instance_id.clone(),
                rect,
                target: p.target.clone().unwrap_or_default(),
                latch,
            }),
            ElementKind::MovingPlatform { dx, dy, speed } => {
                let end = Rect::new(rect.x + dx, rect.y + dy, rect.w, rect.h);
                if end.left() < 0.0
                    || end.right() > game.stage_width
                    || end.top() < 0.0
                    || end.bottom() > game.stage_height
                {
                    return Err(format!("`{}` moves outside the stage", p.instance_id));
                }
                layout.platforms.push(PlatformDef {
                    id: p.instance_id.clone(),
                    rect,
                    dx,
                    dy,
                    speed,
                    material: p.material_id.clone(),
                })
            }
        }
    }
    validate_layout(&layout)?;
    Ok(layout)
}

fn rests_on(layout: &StageLayout, x1: f64, x2: f64, bottom: f64) -> bool {
    layout
        .solids
        .iter()
        .any(|s| (s.rect.top() - bottom).abs() < 0.01 && x1 < s.rect.right() && x2 > s.rect.left())
}

fn validate_layout(layout: &StageLayout) -> Result<(), String> {
    let solids = layout.solid_rects();
    for (i, [x, y]) in layout.spawns.iter().enumerate() {
        let body = Rect::new(x - 0.6, y - 1.6, 1.2, 1.6);
        if solids.iter().any(|s| s.overlaps(&body)) {
            return Err(format!("spawn {i} overlaps the terrain"));
        }
        if !rests_on(layout, x - 0.1, x + 0.1, *y) {
            return Err(format!("spawn {i} is not on the ground"));
        }
    }
    if !rests_on(
        layout,
        layout.goal.left(),
        layout.goal.right(),
        layout.goal.bottom(),
    ) {
        return Err("goal is not on a platform".into());
    }
    for coin in &layout.coins {
        if solids.iter().any(|s| s.overlaps(&coin.rect)) {
            return Err(format!("coin `{}` is inside the terrain", coin.id));
        }
    }
    for shop in &layout.shops {
        if solids.iter().any(|s| s.overlaps(&shop.rect)) {
            return Err(format!("shop `{}` is inside the terrain", shop.id));
        }
    }
    for switch in &layout.switches {
        if !layout.platforms.iter().any(|p| p.id == switch.target) {
            return Err(format!("switch `{}` has no target platform", switch.id));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Reachability
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum SurfaceKind {
    Static,
    PlatformStart(usize),
    PlatformEnd(usize),
}

#[derive(Debug, Clone, Copy)]
struct Surface {
    x1: f64,
    x2: f64,
    y: f64,
    kind: SurfaceKind,
}

impl Surface {
    fn holds(&self, x1: f64, x2: f64, bottom: f64) -> bool {
        (self.y - bottom).abs() < 0.3 && x1 < self.x2 && x2 > self.x1
    }
}

fn surfaces(layout: &StageLayout) -> Vec<Surface> {
    let mut out = Vec::new();
    for (i, s) in layout.solids.iter().enumerate() {
        let top = s.rect.top();
        let mut segments = vec![(s.rect.left(), s.rect.right())];
        for (j, other) in layout.solids.iter().enumerate() {
            if i == j || !(other.rect.top() < top - 1e-6 && other.rect.bottom() > top - 1e-6) {
                continue;
            }
            let (cl, cr) = (other.rect.left(), other.rect.right());
            segments = segments
                .into_iter()
                .flat_map(|(a, b)| {
                    let mut parts = Vec::new();
                    if cl > a {
                        parts.push((a, cl.min(b)));
                    }
                    if cr < b {
                        parts.push((cr.max(a), b));
                    }
                    parts
                })
                .filter(|(a, b)| b - a > 0.3)
                .collect();
        }
        for (x1, x2) in segments {
            out.push(Surface {
                x1,
                x2,
                y: top,
                kind: SurfaceKind::Static,
            });
        }
    }
    for (i, p) in layout.platforms.iter().enumerate() {
        out.push(Surface {
            x1: p.rect.left(),
            x2: p.rect.right(),
            y: p.rect.top(),
            kind: SurfaceKind::PlatformStart(i),
        });
        out.push(Surface {
            x1: p.rect.left() + p.dx,
            x2: p.rect.right() + p.dx,
            y: p.rect.top() + p.dy,
            kind: SurfaceKind::PlatformEnd(i),
        });
    }
    out
}

fn can_jump(from: &Surface, to: &Surface, stats: &Stats, gravity: f64, launch_bonus: f64) -> bool {
    let v = stats.jump_velocity;
    let max_height = v * v / (2.0 * gravity);
    let rise = (from.y - launch_bonus) - to.y;
    if rise > max_height * HEIGHT_MARGIN {
        return false;
    }
    let time = v / gravity + (2.0 * (max_height - rise).max(0.0) / gravity).sqrt();
    let dash = match stats.ability {
        AbilityKind::AirDash { duration, speed } => duration * speed,
        AbilityKind::Brace { .. } => 0.0,
    };
    let reach = (stats.speed * time + dash) * DISTANCE_MARGIN;
    let gap = (to.x1 - from.x2).max(from.x1 - to.x2).max(0.0);
    gap <= reach
}

/// Whether at least one member of the team can reach the goal without items.
pub fn goal_reachable(layout: &StageLayout, team: &[Stats], gravity: f64) -> bool {
    if layout.spawns.len() < team.len() {
        return false;
    }
    let surfaces = surfaces(layout);
    let n = surfaces.len();
    let mut reached = vec![vec![false; n]; team.len()];
    for (c, [x, y]) in layout.spawns.iter().take(team.len()).enumerate() {
        for (i, s) in surfaces.iter().enumerate() {
            if s.kind == SurfaceKind::Static && s.holds(x - 0.05, x + 0.05, *y) {
                reached[c][i] = true;
            }
        }
    }

    loop {
        let mut changed = false;
        for c in 0..team.len() {
            // Platforms whose switch someone else can hold (or anyone, if latched).
            let enabled: Vec<bool> = layout
                .platforms
                .iter()
                .map(|p| {
                    layout.switches.iter().any(|sw| {
                        sw.target == p.id
                            && (0..team.len()).any(|d| {
                                (sw.latch || d != c)
                                    && surfaces.iter().enumerate().any(|(i, s)| {
                                        reached[d][i]
                                            && s.holds(
                                                sw.rect.left(),
                                                sw.rect.right(),
                                                sw.rect.bottom(),
                                            )
                                    })
                            })
                    })
                })
                .collect();
            // Height a braced teammate adds on each surface.
            let bonus: Vec<f64> = (0..n)
                .map(|i| {
                    (0..team.len())
                        .filter(|&d| d != c && reached[d][i])
                        .filter_map(|d| match team[d].ability {
                            AbilityKind::Brace { .. } => Some(team[d].height),
                            AbilityKind::AirDash { .. } => None,
                        })
                        .filter(|h| {
                            let v = team[c].jump_velocity;
                            *h <= v * v / (2.0 * gravity) * HEIGHT_MARGIN
                        })
                        .fold(0.0, f64::max)
                })
                .collect();
            for from in 0..n {
                if !reached[c][from] {
                    continue;
                }
                let source = surfaces[from];
                let source_ok = match source.kind {
                    SurfaceKind::PlatformEnd(p) => enabled[p],
                    _ => true,
                };
                if !source_ok {
                    continue;
                }
                for to in 0..n {
                    if reached[c][to] {
                        continue;
                    }
                    let target = surfaces[to];
                    let ok = match (source.kind, target.kind) {
                        (SurfaceKind::PlatformStart(a), SurfaceKind::PlatformEnd(b))
                        | (SurfaceKind::PlatformEnd(a), SurfaceKind::PlatformStart(b))
                            if a == b =>
                        {
                            enabled[a]
                        }
                        (_, SurfaceKind::PlatformEnd(b)) if !enabled[b] => false,
                        _ => {
                            can_jump(&source, &target, &team[c], gravity, 0.0)
                                || (bonus[from] > 0.0
                                    && can_jump(&source, &target, &team[c], gravity, bonus[from]))
                        }
                    };
                    if ok {
                        reached[c][to] = true;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    let goal = layout.goal;
    (0..team.len()).any(|c| {
        surfaces
            .iter()
            .enumerate()
            .any(|(i, s)| reached[c][i] && s.holds(goal.left(), goal.right(), goal.bottom()))
    })
}

pub fn team_stats(content: &Content, composition: &[String]) -> Vec<Stats> {
    composition
        .iter()
        .filter_map(|id| {
            let character = content.characters.get(id)?;
            let ability = content.abilities.get(&character.ability_id)?;
            Some(Stats::from_defs(character, ability))
        })
        .collect()
}

fn composition_hash(composition: &[String]) -> u64 {
    let mut sorted = composition.to_vec();
    sorted.sort();
    fnv1a(sorted.join(",").as_bytes())
}

/// Picks the run's templates. Only templates whose fixed layout is solvable
/// by the composition are used.
pub fn choose_templates(
    content: &Content,
    seed: u64,
    composition: &[String],
    count: usize,
) -> Vec<String> {
    let team = team_stats(content, composition);
    let mut pool: Vec<String> = content
        .templates
        .iter()
        .filter(|t| {
            build_layout(content, t, None)
                .map(|l| goal_reachable(&l, &team, content.game.gravity))
                .unwrap_or(false)
        })
        .map(|t| t.id.clone())
        .collect();
    let mut rng = SplitMix64::new(mix(&[
        seed,
        fnv1a(b"templates"),
        fnv1a(content.version.as_bytes()),
        composition_hash(composition),
    ]));
    rng.shuffle(&mut pool);
    if pool.is_empty() {
        return Vec::new();
    }
    (0..count).map(|i| pool[i % pool.len()].clone()).collect()
}

/// Generates one stage. Each stage uses its own random stream, so earlier
/// purchases or inputs never change later stages.
pub fn generate_stage(
    content: &Content,
    seed: u64,
    stage_index: u32,
    template_id: &str,
    composition: &[String],
) -> Option<StageLayout> {
    let team = team_stats(content, composition);
    let template = content.template(template_id)?;
    let attempts = content.game.max_generation_attempts;
    for attempt in 0..attempts {
        let mut rng = SplitMix64::new(mix(&[
            seed,
            u64::from(stage_index),
            fnv1a(content.version.as_bytes()),
            composition_hash(composition),
            u64::from(attempt),
        ]));
        if let Ok(mut layout) = build_layout(content, template, Some(&mut rng))
            && goal_reachable(&layout, &team, content.game.gravity)
        {
            layout.attempts = attempt + 1;
            return Some(layout);
        }
    }
    // Fall back to a verified fixed layout.
    let candidates = std::iter::once(template).chain(content.templates.iter());
    for t in candidates {
        if let Ok(mut layout) = build_layout(content, t, None)
            && goal_reachable(&layout, &team, content.game.gravity)
        {
            layout.fixed = true;
            layout.attempts = attempts;
            return Some(layout);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::tests::{content, load_with};

    fn composition() -> Vec<String> {
        vec!["character.heavy".into(), "character.light".into()]
    }

    #[test]
    fn every_fixed_template_is_solvable_by_the_team() {
        let c = content();
        let team = team_stats(&c, &composition());
        for t in &c.templates {
            let layout = build_layout(&c, t, None).unwrap();
            assert!(goal_reachable(&layout, &team, c.game.gravity), "{}", t.id);
        }
    }

    #[test]
    fn coop_templates_need_both_characters() {
        let c = content();
        let all = team_stats(&c, &composition());
        for id in ["wall", "valley"] {
            let layout = build_layout(&c, c.template(id).unwrap(), None).unwrap();
            assert!(goal_reachable(&layout, &all, c.game.gravity));
            for single in &all {
                let mut solo = layout.clone();
                solo.spawns.truncate(1);
                assert!(
                    !goal_reachable(&solo, std::slice::from_ref(single), c.game.gravity),
                    "{id} should need teamwork"
                );
            }
        }
    }

    #[test]
    fn generation_is_deterministic_and_varies() {
        let c = content();
        let comp = composition();
        let a = generate_stage(&c, 99, 0, "towers", &comp).unwrap();
        let b = generate_stage(&c, 99, 0, "towers", &comp).unwrap();
        assert_eq!(a, b);
        let differs =
            (0..20).any(|seed| generate_stage(&c, seed, 0, "towers", &comp).unwrap() != a);
        assert!(differs);
    }

    #[test]
    fn unsolvable_variations_fall_back_to_fixed_layout() {
        // Make the wall so high that most variations are impossible.
        let c = load_with(|s| {
            s[5] = s[5]
                .replace(
                    "wall,wall_1,map.ground,18,11.25,14,6.75,,\"{\"\"vary_y\"\":0.5,\"\"group\"\":\"\"wall\"\"}\"",
                    "wall,wall_1,map.ground,18,11.25,14,6.75,,\"{\"\"vary_y\"\":4,\"\"group\"\":\"\"wall\"\"}\"",
                )
                .replace(
                    "wall,goal_1,map.goal,28,10.25,2,1,,\"{\"\"vary_y\"\":0.5,\"\"group\"\":\"\"wall\"\"}\"",
                    "wall,goal_1,map.goal,28,10.25,2,1,,\"{\"\"vary_y\"\":4,\"\"group\"\":\"\"wall\"\"}\"",
                )
        })
        .unwrap();
        let comp = composition();
        let team = team_stats(&c, &comp);
        let mut fixed = 0;
        for seed in 0..40 {
            let layout = generate_stage(&c, seed, 1, "wall", &comp).unwrap();
            assert!(goal_reachable(&layout, &team, c.game.gravity));
            if layout.fixed {
                fixed += 1;
            }
        }
        assert!(fixed > 0, "expected some fixed fallbacks");
    }

    #[test]
    fn templates_for_a_run() {
        let c = content();
        let ids = choose_templates(&c, 5, &composition(), 3);
        assert_eq!(ids.len(), 3);
        assert_eq!(ids, choose_templates(&c, 5, &composition(), 3));
    }

    #[test]
    fn impossible_gap_is_detected() {
        let c = content();
        let team = team_stats(&c, &composition());
        let mut layout = build_layout(&c, c.template("towers").unwrap(), None).unwrap();
        // Remove the pillars: the goal is across a 20-tile pit.
        layout
            .solids
            .retain(|s| s.rect.left() == 0.0 || s.rect.left() == 27.0);
        assert!(!goal_reachable(&layout, &team, c.game.gravity));
    }
}
