//! Pure Rust deterministic feeder policy.
//! `Balanced3` is the measured v1.3 production policy. `AposGrow` uses an
//! AposBot-style 64-heading one-number growth field below the delivery reserve
//! and switches to the same Balanced3 delivery logic at the handoff.
use crate::world::{Cell, Rect};
use std::collections::HashMap;

pub const MIN_EJECT_MASS: f64 = 35.0;
pub const MAX_EJECT_GAP: f64 = 120.0;
pub const EJECT_INTERVAL_MS: f64 = 100.0;
pub const EJECT_FLIGHT_SPEED: f64 = 650.0;
pub const THREAT_FACTOR: f64 = 1.15;
pub const SAFE_MARGIN: f64 = 220.0;
pub const AVOID_HORIZON_S: f64 = 1.2;
pub const DELIVERY_MASS_MULTIPLIER: f64 = 1.2;
pub const FOOD_CLUSTER_RADIUS: f64 = 180.0;
pub const FOOD_CLUSTER_BONUS: f64 = 0.35;
pub const GROW_SPEED_REF: f64 = 320.0;
pub const ROLLOUT_HEADINGS: usize = 32;
pub const ROLLOUT_HORIZON: f64 = 0.65;
pub const ROLLOUT_GOAL_WEIGHT: f64 = 1.8;
pub const ROLLOUT_RISK_WEIGHT: f64 = 1.2;
pub const ROLLOUT_BOUNDARY_WEIGHT: f64 = 2.2;
pub const GROW_ESCAPE_THRESHOLD: f64 = 0.18;
pub const MIN_EJECT_ALIGNMENT: f64 = 0.8;
pub const HOLD_AVOIDANCE: f64 = 0.3;
pub const HOLD_RISK: f64 = 0.3;
/// Minimum distance from our centre for an eject aim to count as directed.
pub const MIN_AIM_DISTANCE: f64 = 2.0;
/// A spent feeder that has not ejected for this long returns to growing
/// instead of sacrificing forever.
pub const SPENT_RECOVERY_MS: f64 = 30_000.0;
/// Candidate caps that keep growth scoring near-linear in cell count. Only
/// the nearest foods are scored, and cluster bonuses are counted within
/// that same nearest set, which is where cluster neighbours live anyway.
pub const MAX_GROWTH_CANDIDATES: usize = 256;
pub const MAX_FIELD_FOODS: usize = 512;
pub const MAX_FIELD_THREATS: usize = 256;
pub const MAX_COMMIT_CANDIDATES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
impl Point {
    pub fn dist(self, o: Point) -> f64 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub x: f64,
    pub y: f64,
    pub clamped: bool,
    pub has_view: bool,
}
#[derive(Clone, Debug)]
pub struct Reserved {
    pub x: f64,
    pub y: f64,
}
#[derive(Clone, Debug)]
pub struct GrowthTarget {
    pub id: u32,
    pub kind: &'static str,
    pub x: f64,
    pub y: f64,
    pub score: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct TargetInfo {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
}
#[derive(Clone, Debug)]
pub struct Action {
    pub aim: Aim,
    pub desired: Point,
    pub movement_aim: Aim,
    pub eject_aim: Option<Aim>,
    pub phase: &'static str,
    pub role: &'static str,
    pub team_role: Option<&'static str>,
    pub spent_delivery: bool,
    pub evading: bool,
    pub eject: bool,
    /// Always false from this policy. Split decisions belong to the AposBot
    /// tactics layer (`apos::tactics`) and the runtime executes them. The
    /// field is kept for call-site compatibility.
    pub split: bool,
    pub eject_blocked: Option<&'static str>,
    pub alignment: Option<f64>,
    pub predicted_gap: Option<f64>,
    pub heading_risk: f64,
    pub distance: Option<f64>,
    pub edge_gap: Option<f64>,
    pub growth_target: Option<GrowthTarget>,
    pub target: Option<TargetInfo>,
    pub intercept: Option<Point>,
}
impl Action {
    fn hold(me: &Cell, view: Option<Rect>, phase: &'static str) -> Self {
        let desired = Point { x: me.x, y: me.y };
        let aim = aim_inside_view(me, desired, view);
        Self {
            aim,
            desired,
            movement_aim: aim,
            eject_aim: None,
            phase,
            role: phase,
            team_role: None,
            spent_delivery: false,
            evading: false,
            eject: false,
            split: false,
            eject_blocked: None,
            alignment: None,
            predicted_gap: None,
            heading_risk: 0.0,
            distance: None,
            edge_gap: None,
            growth_target: None,
            target: None,
            intercept: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Balanced3,
    AposGrow,
}
impl Profile {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "balanced3" | "rust" => Ok(Self::Balanced3),
            "apos-grow" | "hybrid" => Ok(Self::AposGrow),
            other => Err(format!(
                "unknown Rust policy profile {other}; choose balanced3, apos-grow"
            )),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Balanced3 => "rust-balanced3",
            Self::AposGrow => "rust-apos-grow",
        }
    }
}

pub struct Inputs<'a> {
    pub now: f64,
    pub me: &'a Cell,
    pub view: Option<Rect>,
    pub main_cells: &'a [Cell],
    pub goal_mass: f64,
    pub last_eject_at: f64,
    /// Reserved for call-site compatibility. This policy never splits, so
    /// the value is ignored; split cooldowns live in `apos::tactics`.
    pub last_split_at: f64,
    pub committed: bool,
    pub cells: &'a HashMap<u32, Cell>,
    pub map: Option<Rect>,
    pub reserved: &'a [Reserved],
    pub eject_allowed: bool,
    pub team_role: Option<&'a str>,
    pub locked_target: Option<u32>,
    pub profile: Profile,
}

fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}
pub fn mass_of(c: &Cell) -> f64 {
    c.size * c.size / 100.0
}
fn finite(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// True only when both cells carry the same known player id. Two missing
/// ids (`None == None`) must never count as the same player, or every
/// unattributed threat would be filtered out.
fn same_player(me: &Cell, c: &Cell) -> bool {
    me.player_id.is_some() && c.player_id == me.player_id
}

pub fn aim_inside_view(me: &Cell, target: Point, view: Option<Rect>) -> Aim {
    let dx = target.x - me.x;
    let dy = target.y - me.y;
    let dist = dx.hypot(dy);
    if !dx.is_finite() || !dy.is_finite() || dist < 0.5 {
        return Aim {
            x: js_round(me.x),
            y: js_round(me.y),
            clamped: false,
            has_view: view.is_some(),
        };
    }
    let Some(v) = view.filter(|v| v.valid()) else {
        return Aim {
            x: js_round(me.x),
            y: js_round(me.y),
            clamped: false,
            has_view: false,
        };
    };
    let eps_x = ((v.maxX - v.minX) * 0.001).clamp(2.0, 8.0);
    let eps_y = ((v.maxY - v.minY) * 0.001).clamp(2.0, 8.0);
    let min_x = v.minX + eps_x;
    let max_x = v.maxX - eps_x;
    let min_y = v.minY + eps_y;
    let max_y = v.maxY - eps_y;
    let mut t = 1.0f64;
    if dx > 0.0 {
        t = t.min((max_x - me.x) / dx);
    } else if dx < 0.0 {
        t = t.min((min_x - me.x) / dx);
    }
    if dy > 0.0 {
        t = t.min((max_y - me.y) / dy);
    } else if dy < 0.0 {
        t = t.min((min_y - me.y) / dy);
    }
    t = t.clamp(0.0, 1.0);
    Aim {
        x: js_round(me.x + dx * t),
        y: js_round(me.y + dy * t),
        clamped: t < 0.999999,
        has_view: true,
    }
}

pub fn main_cells_in_own_frame(
    main: &[Cell],
    main_map: Option<Rect>,
    own_map: Option<Rect>,
) -> Vec<Cell> {
    let (Some(m), Some(o)) = (main_map, own_map) else {
        return Vec::new();
    };
    let (mw, mh) = (m.maxX - m.minX, m.maxY - m.minY);
    let (ww, wh) = (o.maxX - o.minX, o.maxY - o.minY);
    if !(mw > 0.0 && mh > 0.0 && ww > 0.0 && wh > 0.0) {
        return Vec::new();
    }
    let sx = ww / mw;
    let sy = wh / mh;
    let ss = (sx + sy) / 2.0;
    main.iter()
        .map(|c| Cell {
            x: o.minX + (c.x - m.minX) * sx,
            y: o.minY + (c.y - m.minY) * sy,
            size: c.size * ss,
            vx: finite(c.vx) * sx,
            vy: finite(c.vy) * sy,
            ..c.clone()
        })
        .collect()
}

fn nearest_main<'a>(main: &'a [Cell], me: &Cell) -> Option<(&'a Cell, f64)> {
    let mut best: Option<(&Cell, f64)> = None;
    for c in main {
        let d = (c.x - me.x).hypot(c.y - me.y);
        if best.map_or(true, |(_, bd)| d < bd) {
            best = Some((c, d));
        }
    }
    best
}
fn is_goal_cell(c: &Cell, goals: &[Cell]) -> bool {
    goals.iter().any(|g| {
        (c.size - g.size).abs() <= 4.0f64.max(g.size * 0.18)
            && (c.x - g.x).hypot(c.y - g.y) <= 60.0f64.max(g.size * 0.6)
    })
}

/// Analytic relative-motion TTC vector. Boundary is intentionally soft-only.
fn avoidance(
    me: &Cell,
    goals: &[Cell],
    cells: &HashMap<u32, Cell>,
    my_mass: f64,
    goal_is_safe: bool,
) -> Point {
    let mut ax = 0.0;
    let mut ay = 0.0;
    let mvx = finite(me.vx);
    let mvy = finite(me.vy);
    for c in cells.values() {
        if c.id == me.id || same_player(me, c) {
            continue;
        }
        if c.is_food || c.is_ejected {
            continue;
        }
        if goal_is_safe && is_goal_cell(c, goals) {
            continue;
        }
        let m = mass_of(c);
        let virus_hazard = c.is_virus && my_mass >= 100.0;
        if !virus_hazard && (c.is_virus || m <= my_mass * THREAT_FACTOR) {
            continue;
        }
        let rx = c.x - me.x;
        let ry = c.y - me.y;
        let dist = rx.hypot(ry);
        let clearance = c.size + me.size + SAFE_MARGIN;
        if dist <= 0.001 {
            continue;
        }
        let rvx = finite(c.vx) - mvx;
        let rvy = finite(c.vy) - mvy;
        let relative_speed = rvx.hypot(rvy);
        if dist >= clearance && dist > clearance + relative_speed * AVOID_HORIZON_S {
            continue;
        }
        let v2 = rvx * rvx + rvy * rvy;
        let closing = -(rx * rvx + ry * rvy) / dist;
        let tca = if v2 > 1.0 {
            (-(rx * rvx + ry * rvy) / v2).clamp(0.0, AVOID_HORIZON_S)
        } else {
            0.0
        };
        let px = rx + rvx * tca;
        let py = ry + rvy * tca;
        let closest = px.hypot(py);
        if dist >= clearance && closest >= clearance {
            continue;
        }
        let use_prediction = closest < dist && closest < clearance;
        let gap = if use_prediction { closest } else { dist };
        let (nx, ny) = if closest > 0.001 {
            (-px / closest, -py / closest)
        } else {
            (-rx / dist, -ry / dist)
        };
        let urgency = (clearance - gap) / clearance;
        let approach = if closing > 0.0 {
            1.2 + 1.2 * (1.0 - tca / AVOID_HORIZON_S)
        } else {
            1.5 + 0.4 * (-1.0f64).max(closing / 300.0)
        };
        let push = urgency * approach;
        ax += nx * push;
        ay += ny * push;
    }
    Point { x: ax, y: ay }
}

fn reserved_by_ally(c: &Cell, own_map: Option<Rect>, reserved: &[Reserved]) -> bool {
    let Some(m) = own_map else {
        return false;
    };
    let u = (c.x - m.minX) / (m.maxX - m.minX);
    let v = (c.y - m.minY) / (m.maxY - m.minY);
    reserved.iter().any(|r| (u - r.x).hypot(v - r.y) < 0.025)
}

fn growth_choice(
    c: &Cell,
    all: &[&Cell],
    me: &Cell,
    own_map: Option<Rect>,
    reserved: &[Reserved],
) -> Option<GrowthTarget> {
    if c.id == me.id || c.is_virus || c.is_ejected || !c.is_food {
        return None;
    }
    if let Some(m) = own_map {
        if !m.contains(c.x, c.y) {
            return None;
        }
    }
    if reserved_by_ally(c, own_map, reserved) {
        return None;
    }
    let d = (c.x - me.x).hypot(c.y - me.y);
    let nearby = all
        .iter()
        .filter(|o| o.is_food && !o.is_virus && (o.x - c.x).hypot(o.y - c.y) <= FOOD_CLUSTER_RADIUS)
        .count();
    let value = 1.0 + FOOD_CLUSTER_BONUS * nearby.saturating_sub(1) as f64;
    let score = value / (d / GROW_SPEED_REF + 0.5);
    Some(GrowthTarget {
        id: c.id,
        kind: "food",
        x: c.x,
        y: c.y,
        score,
    })
}
fn best_growth_choice(
    me: &Cell,
    cells: &HashMap<u32, Cell>,
    own_map: Option<Rect>,
    reserved: &[Reserved],
    locked: Option<u32>,
) -> Option<GrowthTarget> {
    // Score only the nearest eligible foods. The same capped set is the
    // cluster-counting universe, so this is O(F log F + C^2) with
    // C = MAX_GROWTH_CANDIDATES instead of O(F^2) with a fresh allocation
    // per candidate.
    let mut candidates: Vec<(f64, &Cell)> = cells
        .values()
        .filter(|c| {
            c.id != me.id
                && c.is_food
                && !c.is_virus
                && !c.is_ejected
                && own_map.map_or(true, |m| m.contains(c.x, c.y))
                && !reserved_by_ally(c, own_map, reserved)
        })
        .map(|c| ((c.x - me.x).hypot(c.y - me.y), c))
        .collect();
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    candidates.truncate(MAX_GROWTH_CANDIDATES);
    // A locked target stays held even if it fell outside the nearest set.
    if let Some(id) = locked {
        if !candidates.iter().any(|(_, c)| c.id == id) {
            if let Some(c) = cells.get(&id) {
                candidates.push(((c.x - me.x).hypot(c.y - me.y), c));
            }
        }
    }
    let universe: Vec<&Cell> = candidates.iter().map(|(_, c)| *c).collect();
    if let Some(id) = locked {
        if let Some(c) = cells.get(&id) {
            if let Some(held) = growth_choice(c, &universe, me, own_map, reserved) {
                return Some(held);
            }
        }
    }
    let mut best: Option<GrowthTarget> = None;
    for (_, c) in &candidates {
        if let Some(choice) = growth_choice(c, &universe, me, own_map, reserved) {
            if best.as_ref().map_or(true, |b| choice.score > b.score) {
                best = Some(choice);
            }
        }
    }
    best
}

#[derive(Clone, Copy, Debug)]
struct Heading {
    dx: f64,
    dy: f64,
    risk: f64,
    edge_risk: f64,
    progress: f64,
}
fn rollout_heading(
    me: &Cell,
    goal: Point,
    goals: &[Cell],
    cells: &HashMap<u32, Cell>,
    my_mass: f64,
    goal_is_safe: bool,
    map: Option<Rect>,
) -> Heading {
    let speed = (450.0 - 1.5 * me.size).max(140.0);
    let start_dist = (goal.x - me.x).hypot(goal.y - me.y).max(1e-9);
    let tgx = (goal.x - me.x) / start_dist;
    let tgy = (goal.y - me.y) / start_dist;
    let times = [0.25, 0.5, ROLLOUT_HORIZON];
    let mut threats: Vec<&Cell> = Vec::new();
    for c in cells.values() {
        if c.id == me.id || same_player(me, c) {
            continue;
        }
        if c.is_food || c.is_ejected {
            continue;
        }
        if goal_is_safe && is_goal_cell(c, goals) {
            continue;
        }
        let m = mass_of(c);
        let virus_hazard = c.is_virus && my_mass >= 100.0;
        if !virus_hazard && (c.is_virus || m <= my_mass * THREAT_FACTOR) {
            continue;
        }
        threats.push(c);
    }
    let mut best: Option<Heading> = None;
    for i in 0..ROLLOUT_HEADINGS {
        let angle = i as f64 / ROLLOUT_HEADINGS as f64 * std::f64::consts::TAU;
        let dx = angle.cos();
        let dy = angle.sin();
        let toward = dx * tgx + dy * tgy;
        let mut risk = 0.0;
        let mut edge = 0.0;
        for t in times {
            let raw = speed * t;
            let travel = if toward > 0.0 {
                raw.min(start_dist)
            } else {
                raw
            };
            let px = me.x + dx * travel;
            let py = me.y + dy * travel;
            for c in &threats {
                let tx = c.x + finite(c.vx) * t;
                let ty = c.y + finite(c.vy) * t;
                let clearance = c.size + me.size + 70.0;
                let d = (px - tx).hypot(py - ty);
                if d < clearance {
                    risk += ((clearance - d) / clearance).powi(2) * (1.1 - t * 0.5);
                }
            }
            if let Some(m) = map {
                let margin = 90.0;
                if px < m.minX + margin {
                    edge += (m.minX + margin - px) / margin;
                }
                if px > m.maxX - margin {
                    edge += (px - (m.maxX - margin)) / margin;
                }
                if py < m.minY + margin {
                    edge += (m.minY + margin - py) / margin;
                }
                if py > m.maxY - margin {
                    edge += (py - (m.maxY - margin)) / margin;
                }
            }
        }
        let horizon = speed * ROLLOUT_HORIZON;
        let end_travel = if toward > 0.0 {
            horizon.min(start_dist)
        } else {
            horizon
        };
        let end_dist = (goal.x - (me.x + dx * end_travel)).hypot(goal.y - (me.y + dy * end_travel));
        let progress = (start_dist - end_dist) / horizon;
        let score = progress * ROLLOUT_GOAL_WEIGHT
            - risk * ROLLOUT_RISK_WEIGHT
            - edge * ROLLOUT_BOUNDARY_WEIGHT * 0.1;
        if best.map_or(true, |b| {
            score
                > b.progress * ROLLOUT_GOAL_WEIGHT
                    - b.risk * ROLLOUT_RISK_WEIGHT
                    - b.edge_risk * ROLLOUT_BOUNDARY_WEIGHT * 0.1
        }) {
            best = Some(Heading {
                dx,
                dy,
                risk,
                edge_risk: edge,
                progress,
            });
        }
    }
    best.unwrap()
}

/// Rollout risk along one concrete heading, using the same threat filter,
/// speed model and sample times as `rollout_heading`. The delivery gate
/// uses this so the risk number describes the movement actually chosen,
/// not a hypothetical best heading.
fn heading_risk_along(
    me: &Cell,
    dx: f64,
    dy: f64,
    goal: Point,
    goals: &[Cell],
    cells: &HashMap<u32, Cell>,
    my_mass: f64,
    goal_is_safe: bool,
) -> f64 {
    let len = dx.hypot(dy);
    if !(len > 1e-9) || !len.is_finite() {
        return 0.0;
    }
    let (dx, dy) = (dx / len, dy / len);
    let speed = (450.0 - 1.5 * me.size).max(140.0);
    let start_dist = (goal.x - me.x).hypot(goal.y - me.y).max(1e-9);
    let toward = dx * (goal.x - me.x) / start_dist + dy * (goal.y - me.y) / start_dist;
    let mut risk = 0.0;
    for t in [0.25, 0.5, ROLLOUT_HORIZON] {
        let raw = speed * t;
        let travel = if toward > 0.0 {
            raw.min(start_dist)
        } else {
            raw
        };
        let px = me.x + dx * travel;
        let py = me.y + dy * travel;
        for c in cells.values() {
            if c.id == me.id || same_player(me, c) || c.is_food || c.is_ejected {
                continue;
            }
            if goal_is_safe && is_goal_cell(c, goals) {
                continue;
            }
            let m = mass_of(c);
            let virus_hazard = c.is_virus && my_mass >= 100.0;
            if !virus_hazard && (c.is_virus || m <= my_mass * THREAT_FACTOR) {
                continue;
            }
            let tx = c.x + finite(c.vx) * t;
            let ty = c.y + finite(c.vy) * t;
            let clearance = c.size + me.size + 70.0;
            let d = (px - tx).hypot(py - ty);
            if d < clearance {
                risk += ((clearance - d) / clearance).powi(2) * (1.1 - t * 0.5);
            }
        }
    }
    risk
}

/// AposBot-style growth field. It deliberately uses only the pure steering
/// concepts from the browser script: 64 headings, mass/distance food utility,
/// look-ahead threat pressure, virus pressure and wall room. Aggressive split,
/// virus feeding and multi-cell tactics are disabled at the feeder handoff.
fn apos_grow_action(ins: &Inputs, avoid: Point, held_choice: Option<GrowthTarget>) -> Action {
    const DIRECTIONS: usize = 64;
    const FOOD_GAIN: f64 = 1000.0;
    const FOOD_SOFT: f64 = 400.0;
    const THREAT_WEIGHT: f64 = 500.0;
    const VIRUS_WEIGHT: f64 = 220.0;
    const WALL_WEIGHT: f64 = 260.0;
    let me = ins.me;
    let my_mass = mass_of(me);
    // Pre-collect the relevant cells once, nearest first and capped, so the
    // 64-heading field and the commit pass scan bounded sets instead of
    // every cell per heading and every food per candidate.
    let mut foods: Vec<(f64, &Cell)> = ins
        .cells
        .values()
        .filter(|c| c.is_food && !c.is_virus)
        .filter(|c| ins.map.map_or(true, |m| m.contains(c.x, c.y)))
        .map(|c| ((c.x - me.x).hypot(c.y - me.y), c))
        .filter(|(d, _)| *d >= 1.0 && *d <= 1800.0)
        .collect();
    foods.sort_by(|a, b| a.0.total_cmp(&b.0));
    foods.truncate(MAX_FIELD_FOODS);
    let mut threats: Vec<(f64, &Cell)> = ins
        .cells
        .values()
        .filter(|c| {
            c.id != me.id
                && !c.is_food
                && !c.is_ejected
                && !same_player(me, c)
                && (c.is_virus || mass_of(c) > my_mass * 1.05)
        })
        .map(|c| {
            let tx = c.x + finite(c.vx) * 0.4;
            let ty = c.y + finite(c.vy) * 0.4;
            ((tx - me.x).hypot(ty - me.y), c)
        })
        .filter(|(d, _)| *d >= 1.0)
        .collect();
    threats.sort_by(|a, b| a.0.total_cmp(&b.0));
    threats.truncate(MAX_FIELD_THREATS);
    let step = std::f64::consts::TAU / DIRECTIONS as f64;
    let mut field = [0.0f64; DIRECTIONS];
    for i in 0..DIRECTIONS {
        let a = i as f64 * step;
        let dx = a.cos();
        let dy = a.sin();
        let mut score = 0.0;
        // Food is mass over distance, projected onto each heading.
        for &(d, c) in &foods {
            let rx = c.x - me.x;
            let ry = c.y - me.y;
            let cos = (rx * dx + ry * dy) / d;
            if cos <= 0.0 {
                continue;
            }
            score += FOOD_GAIN * (mass_of(c).max(1.0) / (d + FOOD_SOFT)) * cos.powi(3);
        }
        // AposBot reads threats where they will be, not only where they are.
        for &(d, c) in &threats {
            let tx = c.x + finite(c.vx) * 0.4;
            let ty = c.y + finite(c.vy) * 0.4;
            let rx = tx - me.x;
            let ry = ty - me.y;
            let toward = (rx * dx + ry * dy) / d;
            if c.is_virus {
                if my_mass < 100.0 {
                    continue;
                }
                let reach = c.size + me.size + 60.0;
                let buffer = 450.0;
                if d < reach + buffer {
                    let p = ((reach + buffer - d) / buffer).clamp(0.0, 1.0);
                    score -= VIRUS_WEIGHT * p * p * (0.4 + 0.6 * toward.max(0.0));
                }
            } else if mass_of(c) > my_mass * 1.05 {
                let reach = c.size + me.size + 120.0;
                let buffer = 250.0;
                if d < reach + buffer {
                    let p = ((reach + buffer - d) / buffer).clamp(0.0, 1.0);
                    score -= THREAT_WEIGHT * p * p * (0.35 + 0.65 * toward.max(0.0));
                }
            }
        }
        if let Some(m) = ins.map {
            let px = me.x + dx * (me.size + 500.0);
            let py = me.y + dy * (me.size + 500.0);
            let overflow = (m.minX + 20.0 - px).max(0.0)
                + (px - (m.maxX - 20.0)).max(0.0)
                + (m.minY + 20.0 - py).max(0.0)
                + (py - (m.maxY - 20.0)).max(0.0);
            score -= WALL_WEIGHT * overflow / 500.0;
            // No direction-independent roam term: it added the same value
            // to every heading and could not affect the choice.
        }
        // Small inertia: keep moving instead of dithering between equal fields.
        let speed = me.vx.hypot(me.vy);
        if speed > 20.0 {
            score += 0.3 * (me.vx * dx + me.vy * dy) / speed;
        }
        field[i] = score;
    }
    let mut best_i = 0usize;
    for i in 1..DIRECTIONS {
        if field[i] > field[best_i] {
            best_i = i;
        }
    }
    let a = best_i as f64 * step;
    let dx = a.cos();
    let dy = a.sin();
    // Deeper AposBot port: the field selects a bearing, then the commit pass
    // picks an actual mouthful inside that bearing's cone. AposBot's published
    // commit constants are used (cone .82, keep .30, lean cube, switch 1.35).
    let held_id = held_choice.as_ref().map(|g| g.id);
    // Commit candidates come from the capped nearest-food set, further
    // capped inside the cone. A held target outside the set is re-added so
    // hysteresis still works.
    let mut commit_foods: Vec<(f64, &Cell)> = foods.clone();
    if let Some(id) = held_id {
        if !commit_foods.iter().any(|(_, c)| c.id == id) {
            if let Some(c) = ins.cells.get(&id) {
                if c.is_food && !c.is_virus {
                    commit_foods.push(((c.x - me.x).hypot(c.y - me.y), c));
                }
            }
        }
    }
    let mut in_cone: Vec<(f64, f64, &Cell)> = commit_foods
        .iter()
        .filter_map(|&(distance, c)| {
            if distance < 1.0 {
                return None;
            }
            let along = ((c.x - me.x) * dx + (c.y - me.y) * dy) / distance;
            let keeping = held_id == Some(c.id);
            if along < if keeping { 0.30 } else { 0.82 } {
                return None;
            }
            Some((distance, along, c))
        })
        .collect();
    in_cone.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Keep the held target even when the cap would drop it.
    let held_entry = in_cone
        .iter()
        .find(|(_, _, c)| held_id == Some(c.id))
        .copied();
    in_cone.truncate(MAX_COMMIT_CANDIDATES);
    if let Some(entry) = held_entry {
        if !in_cone.iter().any(|(_, _, c)| c.id == entry.2.id) {
            in_cone.push(entry);
        }
    }
    let mut best_target: Option<(GrowthTarget, f64)> = None;
    let mut held_target: Option<(GrowthTarget, f64)> = None;
    for (distance, along, c) in in_cone {
        let keeping = held_id == Some(c.id);
        let radius = me.size.max(1.0);
        let mouthful = foods
            .iter()
            .filter(|(_, o)| (o.x - c.x).hypot(o.y - c.y) <= radius)
            .count()
            .max(1) as f64;
        let raw = mouthful / (distance + 400.0);
        let value = raw * along.powi(3);
        let gt = GrowthTarget {
            id: c.id,
            kind: "food",
            x: c.x,
            y: c.y,
            score: value,
        };
        if keeping {
            held_target = Some((gt.clone(), value));
        }
        if best_target.as_ref().map_or(true, |(_, bv)| value > *bv) {
            best_target = Some((gt, value));
        }
    }
    let chosen_target = match held_target {
        Some((h, hv))
            if best_target
                .as_ref()
                .map_or(true, |(_, bv)| hv * 1.35 >= *bv) =>
        {
            Some(h)
        }
        _ => best_target.map(|(t, _)| t),
    };
    let avoid_mag = avoid.x.hypot(avoid.y);
    let evading = avoid_mag > GROW_ESCAPE_THRESHOLD;
    // When avoidance says escape, the escape direction wins over the food
    // field. Previously avoid only set the evading flag and the bot could
    // still head toward the threat for food.
    let (desired, chosen_target) = if evading {
        (
            Point {
                x: me.x + avoid.x / avoid_mag * 1000.0,
                y: me.y + avoid.y / avoid_mag * 1000.0,
            },
            None,
        )
    } else {
        (
            match &chosen_target {
                Some(t) => Point { x: t.x, y: t.y },
                None => Point {
                    x: me.x + dx * 1000.0,
                    y: me.y + dy * 1000.0,
                },
            },
            chosen_target,
        )
    };
    let aim = aim_inside_view(me, desired, ins.view);
    Action {
        aim,
        desired,
        movement_aim: aim,
        eject_aim: None,
        phase: "grow",
        role: if evading { "evade" } else { "grow" },
        team_role: Some("grow"),
        spent_delivery: false,
        evading,
        eject: false,
        split: false,
        eject_blocked: None,
        alignment: None,
        predicted_gap: None,
        heading_risk: (field[best_i].min(0.0).abs() / 500.0).min(1.0),
        distance: None,
        edge_gap: None,
        growth_target: chosen_target,
        target: None,
        intercept: None,
    }
}

/// Estimate the first contact with the target using the distance from the
/// feeder's edge to the target's edge. Use the same bounded flight window as
/// the delivery policy to avoid speculative shots at distant targets.
fn eject_intercept(me: &Cell, target: &Cell) -> Option<Point> {
    let dx = target.x - me.x;
    let dy = target.y - me.y;
    let vx = finite(target.vx);
    let vy = finite(target.vy);
    let radii = me.size + target.size;
    let speed = EJECT_FLIGHT_SPEED;
    let a = vx * vx + vy * vy - speed * speed;
    let b = 2.0 * (dx * vx + dy * vy - radii * speed);
    let c = dx * dx + dy * dy - radii * radii;
    let time = if c <= 0.0 {
        return None;
    } else if a.abs() < 1e-6 {
        -c / b
    } else {
        let discriminant = b * b - 4.0 * a * c;
        if discriminant < 0.0 {
            return None;
        }
        let root = discriminant.sqrt();
        // Avoid cancellation near projectile speed. The smaller positive
        // root is the first contact, even if the target soon crosses away.
        let q = -0.5 * (b + root.copysign(b));
        [q / a, c / q]
            .into_iter()
            .filter(|time| *time > 0.0)
            .min_by(f64::total_cmp)?
    };
    (0.0..=0.45).contains(&time).then_some(Point {
        x: target.x + vx * time,
        y: target.y + vy * time,
    })
}

pub fn decide(ins: &Inputs) -> Action {
    decide_with_prediction(ins, false)
}

pub(crate) fn decide_autofeed(ins: &Inputs) -> Action {
    decide_with_prediction(ins, true)
}

fn decide_with_prediction(ins: &Inputs, predict_contact: bool) -> Action {
    let me = ins.me;
    let my_mass = mass_of(me);
    // No main target is not a reason to sit still: the bot grows and avoids
    // threats until a target appears.
    let main = nearest_main(ins.main_cells, me);
    let delivery_goal = ins.goal_mass * DELIVERY_MASS_MULTIPLIER;
    // Spent is recoverable. It clears when there is no target to feed, when
    // mass is too low to eject at all, or when the last eject is old enough
    // that regrowing beats sacrificing. An explicit caller commitment still
    // counts while a target exists and ejecting is possible.
    let spent = main.is_some()
        && my_mass >= MIN_EJECT_MASS
        && (ins.committed
            || (ins.last_eject_at > 0.0
                && ins.now - ins.last_eject_at < SPENT_RECOVERY_MS
                && my_mass < delivery_goal));
    let mut directive: Option<&'static str> = match ins.team_role {
        Some("deliver") => Some("deliver"),
        Some("escort") => Some("escort"),
        Some("sacrifice") => Some("sacrifice"),
        Some("grow") => Some("grow"),
        _ => None,
    };
    if spent {
        directive = Some("sacrifice");
    }
    if directive.is_none() {
        directive = Some(if my_mass >= delivery_goal {
            "deliver"
        } else {
            "grow"
        });
    }
    if !spent && my_mass < delivery_goal && directive != Some("grow") {
        directive = Some("grow");
    }
    if directive == Some("sacrifice") && !spent {
        directive = Some(if my_mass >= delivery_goal {
            "deliver"
        } else {
            "grow"
        });
    }
    if main.is_none() {
        directive = Some("grow");
    }
    let directive = directive.unwrap_or("grow");

    if directive == "grow" {
        let avoid = avoidance(me, ins.main_cells, ins.cells, my_mass, false);
        let avoid_mag = avoid.x.hypot(avoid.y);
        let choice = best_growth_choice(me, ins.cells, ins.map, ins.reserved, ins.locked_target);
        if ins.profile == Profile::AposGrow {
            return apos_grow_action(ins, avoid, choice);
        }
        let emergency = avoid_mag > GROW_ESCAPE_THRESHOLD;
        let escape = Point {
            x: me.x
                + if avoid_mag > 0.0 {
                    avoid.x / avoid_mag
                } else {
                    0.0
                } * 1000.0,
            y: me.y
                + if avoid_mag > 0.0 {
                    avoid.y / avoid_mag
                } else {
                    0.0
                } * 1000.0,
        };
        let (goal, mut growth_target) = if emergency {
            (escape, None)
        } else if let Some(c) = choice {
            (Point { x: c.x, y: c.y }, Some(c))
        } else {
            return Action::hold(me, ins.view, "grow");
        };
        let h = rollout_heading(me, goal, ins.main_cells, ins.cells, my_mass, false, ins.map);
        let evading = emergency || h.risk > 0.1;
        if evading {
            growth_target = None;
        }
        let desired = Point {
            x: me.x + h.dx * 1000.0,
            y: me.y + h.dy * 1000.0,
        };
        let aim = aim_inside_view(me, desired, ins.view);
        Action {
            aim,
            desired,
            movement_aim: aim,
            eject_aim: None,
            phase: "grow",
            role: if evading { "evade" } else { "grow" },
            team_role: Some(directive),
            spent_delivery: spent,
            evading,
            eject: false,
            split: false,
            eject_blocked: None,
            alignment: None,
            predicted_gap: None,
            heading_risk: h.risk,
            distance: None,
            edge_gap: None,
            growth_target,
            target: None,
            intercept: None,
        }
    } else if directive == "escort" {
        // Escort is only reachable with a main target present.
        let (target, found_distance) = main.expect("escort requires a main target");
        let standoff = target.size + me.size + 260.0;
        let goal = if found_distance > standoff + 90.0 {
            Point {
                x: target.x,
                y: target.y,
            }
        } else if found_distance < standoff - 90.0 {
            let dx = me.x - target.x;
            let dy = me.y - target.y;
            let l = dx.hypot(dy).max(1.0);
            Point {
                x: me.x + dx / l * 1000.0,
                y: me.y + dy / l * 1000.0,
            }
        } else {
            let rx = me.x - target.x;
            let ry = me.y - target.y;
            let l = rx.hypot(ry).max(1.0);
            let sign = if me.id & 1 == 0 { 1.0 } else { -1.0 };
            Point {
                x: me.x - ry / l * 1000.0 * sign,
                y: me.y + rx / l * 1000.0 * sign,
            }
        };
        let h = rollout_heading(me, goal, ins.main_cells, ins.cells, my_mass, true, ins.map);
        let avoid = avoidance(me, ins.main_cells, ins.cells, my_mass, true);
        let evading = avoid.x.hypot(avoid.y) > 0.03 || h.risk > 0.1;
        let desired = Point {
            x: me.x + h.dx * 1000.0,
            y: me.y + h.dy * 1000.0,
        };
        let aim = aim_inside_view(me, desired, ins.view);
        Action {
            aim,
            desired,
            movement_aim: aim,
            eject_aim: None,
            phase: "escort",
            role: if evading { "evade" } else { "escort" },
            team_role: Some(directive),
            spent_delivery: spent,
            evading,
            eject: false,
            split: false,
            eject_blocked: None,
            alignment: None,
            predicted_gap: None,
            heading_risk: h.risk,
            distance: Some(found_distance),
            edge_gap: Some(found_distance - target.size - me.size),
            growth_target: None,
            target: None,
            intercept: None,
        }
    } else {
        // Deliver and sacrifice are only reachable with a main target.
        let (target, found_distance) = main.expect("delivery requires a main target");
        let gap = found_distance - target.size - me.size;
        let flight = (found_distance / EJECT_FLIGHT_SPEED).clamp(0.08, 0.45);
        let predicted = if predict_contact {
            eject_intercept(me, target)
        } else {
            Some(Point {
                x: target.x + finite(target.vx) * flight,
                y: target.y + finite(target.vy) * flight,
            })
        };
        let intercept = predicted.unwrap_or(Point {
            x: target.x,
            y: target.y,
        });
        let avoid = avoidance(me, ins.main_cells, ins.cells, my_mass, true);
        let avoid_mag = avoid.x.hypot(avoid.y);
        let dx = intercept.x - me.x;
        let dy = intercept.y - me.y;
        let dl = dx.hypot(dy);
        let (ux, uy) = if dl > 1e-9 {
            (dx / dl, dy / dl)
        } else {
            (0.0, 0.0)
        };
        let mx0 = ux + avoid.x;
        let my0 = uy + avoid.y;
        // True unit vector: clamping the length to at least 1 understated
        // alignment whenever avoidance partly cancelled the approach.
        let move_len = mx0.hypot(my0);
        let (mx, my) = if move_len > 1e-9 {
            (mx0 / move_len, my0 / move_len)
        } else {
            (0.0, 0.0)
        };
        let desired = Point {
            x: me.x + mx * 1200.0,
            y: me.y + my * 1200.0,
        };
        let movement_aim = aim_inside_view(me, desired, ins.view);
        let ax = intercept.x - me.x;
        let ay = intercept.y - me.y;
        let aim_len = ax.hypot(ay);
        let alignment = if aim_len > 1e-9 {
            (mx * ax + my * ay) / aim_len
        } else {
            0.0
        };
        let predicted_gap = aim_len - target.size - me.size;
        let base_ready = my_mass >= MIN_EJECT_MASS
            && gap <= MAX_EJECT_GAP
            && predicted_gap <= MAX_EJECT_GAP + 60.0
            && ins.now - ins.last_eject_at >= EJECT_INTERVAL_MS;
        // Real rollout risk along the chosen movement heading, not a
        // hard-coded zero that made the HOLD_RISK gate dead code.
        let heading_risk = heading_risk_along(
            me,
            mx,
            my,
            intercept,
            ins.main_cells,
            ins.cells,
            my_mass,
            true,
        );
        let blocked = avoid_mag > HOLD_AVOIDANCE
            || alignment < MIN_EJECT_ALIGNMENT
            || heading_risk > HOLD_RISK;
        let eject_aim = aim_inside_view(me, intercept, ins.view);
        // Every path requires a directed aim, not just autofeed. An aim on
        // our own centre has no eject direction.
        let aim_valid =
            eject_aim.has_view && (eject_aim.x - me.x).hypot(eject_aim.y - me.y) > MIN_AIM_DISTANCE;
        let eject = base_ready && ins.eject_allowed && !blocked && aim_valid && predicted.is_some();
        let eject_blocked = if base_ready && !eject {
            Some(if !ins.eject_allowed {
                "team-slot"
            } else if predicted.is_none() {
                "no-intercept"
            } else if !aim_valid {
                "view"
            } else if heading_risk > HOLD_RISK {
                "heading-risk"
            } else {
                "avoidance"
            })
        } else {
            None
        };
        let evading = avoid_mag > GROW_ESCAPE_THRESHOLD || heading_risk > 0.1;
        let chosen = if eject { eject_aim } else { movement_aim };
        Action {
            aim: chosen,
            desired,
            movement_aim,
            eject_aim: Some(eject_aim),
            phase: "deliver",
            role: if evading { "evade" } else { directive },
            team_role: Some(directive),
            spent_delivery: spent,
            evading,
            eject,
            split: false,
            eject_blocked,
            alignment: Some((alignment * 1000.0).round() / 1000.0),
            predicted_gap: Some((predicted_gap * 10.0).round() / 10.0),
            heading_risk,
            distance: Some(found_distance),
            edge_gap: Some(gap),
            growth_target: None,
            target: Some(TargetInfo {
                x: target.x,
                y: target.y,
                vx: finite(target.vx),
                vy: finite(target.vy),
            }),
            intercept: predicted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cell(id: u32, x: f64, y: f64, size: f64) -> Cell {
        Cell {
            id,
            x,
            y,
            size,
            ..Default::default()
        }
    }
    fn player(id: u32, x: f64, y: f64, size: f64) -> Cell {
        Cell {
            player_id: Some(id),
            ..cell(id, x, y, size)
        }
    }
    fn view() -> Rect {
        Rect {
            minX: -2000.0,
            minY: -2000.0,
            maxX: 2000.0,
            maxY: 2000.0,
        }
    }
    fn input<'a>(
        me: &'a Cell,
        main: &'a [Cell],
        cells: &'a HashMap<u32, Cell>,
        view: &'a Option<Rect>,
        map: &'a Option<Rect>,
    ) -> Inputs<'a> {
        Inputs {
            now: 1000.0,
            me,
            view: *view,
            main_cells: main,
            goal_mass: 100.0,
            last_eject_at: 800.0,
            last_split_at: 0.0,
            committed: false,
            cells,
            map: *map,
            reserved: &[],
            eject_allowed: true,
            team_role: None,
            locked_target: None,
            profile: Profile::Balanced3,
        }
    }
    #[test]
    fn aim_clamps_remote_bearing() {
        let me = cell(1, 0.0, 0.0, 100.0);
        let a = aim_inside_view(
            &me,
            Point {
                x: 5000.0,
                y: 3000.0,
            },
            Some(view()),
        );
        assert!(a.clamped && a.has_view && a.x == 1996.0 && a.y == 1198.0);
        let none = aim_inside_view(&me, Point { x: 5000.0, y: 0.0 }, None);
        assert!(!none.has_view && none.x == 0.0);
    }

    #[test]
    fn autofeed_leads_a_crossing_target_from_edge_to_edge() {
        let me = player(1, 0.0, 0.0, 100.0);
        let target = Cell {
            vy: 200.0,
            ..player(2, 270.0, 0.0, 80.0)
        };
        let intercept = eject_intercept(&me, &target).unwrap();
        let time = intercept.y / target.vy;
        let travel = intercept.x.hypot(intercept.y) - me.size - target.size;
        assert!((travel - EJECT_FLIGHT_SPEED * time).abs() < 1e-9);
        assert!((27.0..30.0).contains(&intercept.y));
        let targets = [target];
        let cells = HashMap::new();
        let view = Some(view());
        let mut inputs = input(&me, &targets, &cells, &view, &view);
        inputs.goal_mass = 0.0;
        assert!(decide_autofeed(&inputs).eject);
        assert_eq!(
            decide_autofeed(&inputs).eject_aim.unwrap().y,
            intercept.y.round()
        );
    }

    #[test]
    fn autofeed_holds_fire_without_an_intercept_in_range() {
        let me = player(1, 0.0, 0.0, 100.0);
        let target = Cell {
            vx: 550.0,
            ..player(2, 270.0, 0.0, 80.0)
        };
        let targets = [target];
        let cells = HashMap::new();
        let view = Some(view());
        let mut inputs = input(&me, &targets, &cells, &view, &view);
        inputs.goal_mass = 0.0;
        let action = decide_autofeed(&inputs);
        assert!(!action.eject);
        assert_eq!(action.eject_blocked, Some("no-intercept"));
        assert!(action.movement_aim.x > me.x);
    }

    #[test]
    fn production_reserve_and_clear_eject() {
        let me = player(1, 0.0, 0.0, 12500.0f64.sqrt());
        let goal = player(2, 280.0, 0.0, 120.0);
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, goal.clone());
        let v = Some(view());
        let m = Some(view());
        let ins = input(&me, std::slice::from_ref(&goal), &cells, &v, &m);
        let a = decide(&ins);
        assert_eq!(a.phase, "deliver");
        assert!(a.eject);
        assert_eq!(a.eject_blocked, None);
        assert!(a.eject_aim.unwrap().x > 0.0);
        let reserve = player(1, 0.0, 0.0, 104.88); // mass 110
        let mut cells2 = HashMap::new();
        cells2.insert(1, reserve.clone());
        cells2.insert(2, goal.clone());
        let mut ins2 = input(&reserve, std::slice::from_ref(&goal), &cells2, &v, &m);
        ins2.last_eject_at = 0.0;
        ins2.team_role = Some("deliver");
        let a = decide(&ins2);
        assert_eq!(a.phase, "grow");
        assert!(!a.eject);
    }
    #[test]
    fn wall_food_and_hysteresis() {
        let me = player(1, 1900.0, 0.0, 100.0);
        let far = player(2, 3000.0, 0.0, 120.0);
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, far.clone());
        cells.insert(
            10,
            Cell {
                id: 10,
                x: 1950.0,
                y: 0.0,
                size: 2.0,
                is_food: true,
                ..Default::default()
            },
        );
        let v = Some(view());
        let m = Some(view());
        let mut ins = input(&me, std::slice::from_ref(&far), &cells, &v, &m);
        ins.last_eject_at = 0.0;
        let a = decide(&ins);
        assert_eq!(a.phase, "grow");
        assert!(a.desired.x > me.x);
        assert!(!a.evading);
        assert_eq!(a.growth_target.as_ref().unwrap().x, 1950.0);
    }
    #[test]
    fn apos_grow_hands_off_to_delivery() {
        let me = player(1, 0.0, 0.0, 100.0);
        let far_goal = player(2, 5000.0, 0.0, 120.0);
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, far_goal.clone());
        cells.insert(
            10,
            Cell {
                id: 10,
                x: 80.0,
                y: 0.0,
                size: 2.0,
                is_food: true,
                ..Default::default()
            },
        );
        let v = Some(view());
        let m = Some(view());
        let mut ins = input(&me, std::slice::from_ref(&far_goal), &cells, &v, &m);
        ins.profile = Profile::AposGrow;
        ins.goal_mass = 150.0;
        ins.last_eject_at = 0.0;
        let a = decide(&ins);
        assert_eq!(a.phase, "grow");
        assert!(a.desired.x > 0.0);
        let close_goal = player(2, 280.0, 0.0, 120.0);
        let mut cells2 = HashMap::new();
        cells2.insert(1, me.clone());
        cells2.insert(2, close_goal.clone());
        let mut ins2 = input(&me, std::slice::from_ref(&close_goal), &cells2, &v, &m);
        ins2.profile = Profile::AposGrow;
        ins2.goal_mass = 80.0;
        ins2.last_eject_at = 0.0;
        let a = decide(&ins2);
        assert_eq!(a.phase, "deliver");
        assert!(a.eject);
    }
    fn food(id: u32, x: f64, y: f64) -> Cell {
        Cell {
            id,
            x,
            y,
            size: 2.0,
            is_food: true,
            ..Default::default()
        }
    }

    #[test]
    fn unattributed_threat_is_not_filtered_as_same_player() {
        // Both me and the threat have player_id None. The threat east of us
        // must still register, so the growth field heads west to the food
        // there instead of east past the threat.
        let me = cell(1, 0.0, 0.0, 50.0);
        let threat = cell(2, 300.0, 0.0, 100.0);
        assert!(!same_player(&me, &threat));
        assert!(same_player(
            &player(1, 0.0, 0.0, 50.0),
            &player(1, 9.0, 9.0, 50.0)
        ));
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, threat);
        cells.insert(10, food(10, 400.0, 0.0));
        cells.insert(11, food(11, -400.0, 0.0));
        let v = Some(view());
        let m = Some(view());
        let mut ins = input(&me, &[], &cells, &v, &m);
        ins.profile = Profile::AposGrow;
        ins.goal_mass = 10_000.0;
        ins.last_eject_at = 0.0;
        let a = decide(&ins);
        assert_eq!(a.phase, "grow");
        assert!(
            a.desired.x < 0.0,
            "desired {:?} should head away from threat",
            a.desired
        );
    }

    #[test]
    fn no_main_target_still_grows_and_avoids() {
        let me = player(1, 0.0, 0.0, 50.0);
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(10, food(10, 300.0, 0.0));
        let v = Some(view());
        let m = Some(view());
        let mut ins = input(&me, &[], &cells, &v, &m);
        ins.team_role = Some("deliver");
        ins.last_eject_at = 0.0;
        let a = decide(&ins);
        assert_eq!(a.phase, "grow");
        assert!(a.desired.x > 0.0);
        assert_eq!(a.growth_target.as_ref().unwrap().id, 10);
    }

    #[test]
    fn spent_recovers_when_eject_is_old_or_mass_too_low() {
        let v = Some(view());
        let m = Some(view());
        let goal = player(2, 2000.0, 0.0, 120.0);
        // Mass 50, delivery goal 120, last eject long ago: grow again.
        let me = player(1, 0.0, 0.0, 5000.0f64.sqrt());
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(10, food(10, 300.0, 0.0));
        let mut ins = input(&me, std::slice::from_ref(&goal), &cells, &v, &m);
        ins.team_role = Some("sacrifice");
        ins.now = 100_000.0;
        ins.last_eject_at = 1_000.0;
        let a = decide(&ins);
        assert_eq!(a.phase, "grow");
        assert!(!a.spent_delivery);

        // Recent eject but mass below the eject minimum: also grow.
        let small = player(1, 0.0, 0.0, 2000.0f64.sqrt());
        let mut cells2 = HashMap::new();
        cells2.insert(1, small.clone());
        cells2.insert(10, food(10, 300.0, 0.0));
        let mut ins2 = input(&small, std::slice::from_ref(&goal), &cells2, &v, &m);
        ins2.team_role = Some("sacrifice");
        ins2.now = 100_000.0;
        ins2.last_eject_at = 99_000.0;
        let a = decide(&ins2);
        assert_eq!(a.phase, "grow");
        assert!(!a.spent_delivery);
    }

    #[test]
    fn deliver_heading_risk_is_computed_not_zero() {
        let me = player(1, 0.0, 0.0, 12500.0f64.sqrt());
        let goal = player(2, 280.0, 0.0, 120.0);
        let threat = player(3, 350.0, 80.0, 180.0);
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, goal.clone());
        cells.insert(3, threat);
        let v = Some(view());
        let m = Some(view());
        let ins = input(&me, std::slice::from_ref(&goal), &cells, &v, &m);
        let a = decide(&ins);
        assert_eq!(a.phase, "deliver");
        assert!(a.heading_risk > 0.0, "risk {}", a.heading_risk);
    }

    #[test]
    fn deliver_aim_on_centre_is_not_valid() {
        // Target predicted onto our centre: the eject aim has no direction.
        let me = player(1, 0.0, 0.0, 100.0);
        let mut goal = player(2, 200.0, 0.0, 80.0);
        goal.vx = -650.0;
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, goal.clone());
        let v = Some(view());
        let m = Some(view());
        let mut ins = input(&me, std::slice::from_ref(&goal), &cells, &v, &m);
        ins.goal_mass = 0.0;
        let a = decide(&ins);
        assert!(!a.eject);
    }

    #[test]
    fn node_balanced3_reference_parity() {
        // Reference values were produced by src/policy.mjs + resolveTuning('balanced3').
        let v = Some(view());
        let m = Some(view());
        let me = player(1, 0.0, 0.0, 12500.0f64.sqrt());
        let goal = player(2, 280.0, 0.0, 120.0);
        let mut cells = HashMap::new();
        cells.insert(1, me.clone());
        cells.insert(2, goal.clone());
        let ins = input(&me, std::slice::from_ref(&goal), &cells, &v, &m);
        let a = decide(&ins);
        assert_eq!(a.phase, "deliver");
        assert!(a.eject);
        assert_eq!(a.role, "deliver");
        assert_eq!(
            a.aim,
            Aim {
                x: 280.0,
                y: 0.0,
                clamped: false,
                has_view: true
            }
        );
        assert_eq!(
            a.movement_aim,
            Aim {
                x: 1200.0,
                y: 0.0,
                clamped: false,
                has_view: true
            }
        );
        assert_eq!(
            a.eject_aim.unwrap(),
            Aim {
                x: 280.0,
                y: 0.0,
                clamped: false,
                has_view: true
            }
        );
        assert_eq!(a.alignment, Some(1.0));
        assert_eq!(a.predicted_gap, Some(48.2));
        assert_eq!(a.intercept, Some(Point { x: 280.0, y: 0.0 }));
        assert_eq!(a.heading_risk, 0.0);

        let reserve = player(1, 0.0, 0.0, 104.88);
        let mut cells2 = HashMap::new();
        cells2.insert(1, reserve.clone());
        cells2.insert(2, goal.clone());
        let mut ins2 = input(&reserve, std::slice::from_ref(&goal), &cells2, &v, &m);
        ins2.team_role = Some("deliver");
        ins2.last_eject_at = 0.0;
        let a = decide(&ins2);
        assert_eq!(a.phase, "grow");
        assert!(a.evading);
        assert_eq!(a.aim.x, -1000.0);
        assert!(!a.eject);

        let wall_me = player(1, 1900.0, 0.0, 100.0);
        let far = player(2, 3000.0, 0.0, 120.0);
        let mut cells3 = HashMap::new();
        cells3.insert(1, wall_me.clone());
        cells3.insert(2, far.clone());
        cells3.insert(
            10,
            Cell {
                id: 10,
                x: 1950.0,
                y: 0.0,
                size: 2.0,
                is_food: true,
                ..Default::default()
            },
        );
        let mut ins3 = input(&wall_me, std::slice::from_ref(&far), &cells3, &v, &m);
        ins3.last_eject_at = 0.0;
        let a = decide(&ins3);
        assert_eq!(a.phase, "grow");
        assert_eq!(a.desired.x, 2900.0);
        assert_eq!(a.aim.x, 1996.0);
        assert!(a.aim.clamped);
        let gt = a.growth_target.unwrap();
        assert_eq!(gt.id, 10);
        assert_eq!(gt.x, 1950.0);
        assert!((gt.score - 1.524).abs() < 0.001);
    }
}
