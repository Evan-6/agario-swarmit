//! Pure-Rust port of AposBot 6.0.0 module 9's shared model and scoring core.
//!
//! This file owns the constants, state, world survey, threat forecast and
//! direction scoring (vendor/aposbot.user.js lines 2626-3210 and 3446-4575).
//! Steering lives in `steering.rs`, split/virus/pour tactics in `tactics.rs`.
//! There is no DOM drawing here.

pub mod steering;
pub mod tactics;

use crate::apos_world::{AposCell, AposWorld};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

// ----------------------------------------------------------------- the rules

pub const EAT_RATIO: f64 = 1.25;
pub const PREY_RATIO: f64 = 1.4;
pub const THREAT_RATIO: f64 = 1.05;
pub const SPLIT_THREAT_RATIO: f64 = 2.6;
pub const SPLIT_KILL_RATIO: f64 = 1.6;

pub const SPLIT_REACH: f64 = 710.0;
pub const SPLIT_MIN_MASS: f64 = 35.0;
pub const MAX_CELLS: usize = 16;

pub const VIRUS_MASS: f64 = 100.0;
pub const EJECT_COST: f64 = 18.0;
pub const EJECT_REACH: f64 = 660.0;
pub const VIRUS_FEED: u32 = 8;

pub const PELLET_MASS: f64 = 25.0;
pub const CASCADE_RANGE: f64 = 900.0;
pub const FORESEE_RANGE: f64 = 200.0;
pub const FEED_RANGE: f64 = 300.0;
pub const FEED_MIN: f64 = 26.0;
pub const FEED_SHARE: f64 = 0.7;
pub const FEEDER_RANGE: f64 = 700.0;

// ------------------------------------------------------------- the weighting

pub const FOOD_GAIN: f64 = 1000.0;
pub const FOOD_SOFT: f64 = 400.0;
pub const PREY_GAIN: f64 = 2.2;
pub const VIRUS_FOOD_GAIN: f64 = 0.5;
pub const SHELTER_GAIN: f64 = 0.8;
pub const THREAT_WEIGHT: f64 = 500.0;
pub const VIRUS_WEIGHT: f64 = 220.0;
pub const WALL_WEIGHT: f64 = 260.0;

pub const THREAT_MARGIN: f64 = 120.0;
pub const THREAT_BUFFER: f64 = 250.0;
pub const THREAT_LOOKAHEAD: f64 = 400.0;
pub const CLOSING_LEAD: f64 = 2000.0;
pub const SPLIT_FEAR: f64 = 0.45;
pub const SPLIT_BITE_FULL: f64 = 0.12;
pub const SPLIT_BITE_NONE: f64 = 0.03;
pub const SPLIT_FEAR_FLOOR: f64 = 0.2;
pub const SPLIT_SHUN: f64 = 0.4;
pub const ESCAPE_LEAN: f64 = 0.15;
pub const FLIGHT_SPEED: f64 = 0.5;
pub const FLIGHT_CROSS: f64 = 0.5;
pub const COVER_MARGIN: f64 = 60.0;
pub const COVER_DISCOUNT: f64 = 0.5;
pub const VIRUS_MARGIN: f64 = 60.0;
pub const VIRUS_BUFFER: f64 = 450.0;
pub const SHOT_WEIGHT: f64 = 2.0;
pub const SHOT_REACH: f64 = 900.0;
pub const WALL_LOOKAHEAD: f64 = 500.0;
pub const MAP_MARGIN: f64 = 20.0;
pub const WALL_TOUCH: f64 = 40.0;
pub const SLIDE_LEAN: f64 = 0.15;
pub const WALL_NEAR: f64 = 250.0;
pub const WALL_SHOVE: f64 = 90.0;
pub const WALL_PRESSURE: f64 = 2.0;

pub const ROAM_GAIN: f64 = 60.0;
pub const ROAM_RANGE: f64 = 4000.0;

pub const MENACE_RANGE: f64 = 1600.0;
pub const ESCAPE_GAIN: f64 = 90.0;
pub const ESCAPE_REACH: f64 = 3000.0;
pub const ESCAPE_BOX: f64 = 6000.0;

pub const FLEE_PRESSURE: f64 = 0.35;
pub const GATHER_PRESSURE: f64 = 0.1;

pub const MERGE_PULL: f64 = 0.35;
pub const CLEAR_MARGIN: f64 = 50.0;

pub const TURN_MARGIN: f64 = 6.0;
pub const TURN_MARGIN_SHARE: f64 = 0.08;
pub const TURN_REVERSAL: f64 = 0.15;
pub const COMMIT_CONE: f64 = 0.82;
pub const COMMIT_KEEP: f64 = 0.3;
pub const COMMIT_SWITCH: f64 = 1.35;
pub const COMMIT_LEAN: f64 = 3.0;

// ------------------------------------------------------------------ tactics

pub const SPLIT_MAX_CELLS: f64 = 2.0;
pub const SPLIT_COOLDOWN: f64 = 900.0;
pub const SPLIT_ALIGN: f64 = 0.97;
pub const SPLIT_TRUST: f64 = 0.9;
pub const SPLIT_CHASE: f64 = 0.5;
pub const SPLIT_WALK: f64 = 1500.0;
pub const PREY_FLEEING: f64 = 0.03;
pub const GRAZE_LEAD: f64 = 1000.0;
pub const GRAZE_DISCOUNT: f64 = 0.3;
pub const PREY_REACH: f64 = 1200.0;
pub const STRIKE_MARGIN: f64 = 200.0;
pub const TRAP_RANGE: f64 = 350.0;
pub const TRAP_SPAN: i32 = 4;
pub const TRAP_STEP: f64 = std::f64::consts::PI / 12.0;
pub const TRAP_BLOCKED: i32 = 6;
pub const SPLIT_WORTH: f64 = 0.06;
pub const SPLIT_CAUTION: f64 = 300.0;
pub const AGGRO_PRESSURE: f64 = 0.35;

pub const ESCAPE_CONTACT: f64 = 0.75;
pub const ESCAPE_CLEAR: f64 = 60.0;
pub const ESCAPE_SWALLOW: f64 = 0.5;
pub const ESCAPE_LOSING: f64 = 1.2;
pub const ESCAPE_AWAY: f64 = 0.3;
pub const ESCAPE_INTO: f64 = 0.5;
pub const CHASE_STRIDE: f64 = 25.0;

pub const POP_MIN_MASS: f64 = 280.0;
pub const POP_MIN_ENEMY: f64 = 150.0;
pub const POP_RANGE: f64 = 900.0;
pub const POP_WALK: f64 = 1600.0;
pub const POP_STANDOFF: f64 = 90.0;
pub const POP_ARC: f64 = 0.6;
pub const POP_STAGE_TIMEOUT: f64 = 8000.0;
pub const POP_STAGE_REST: f64 = 8000.0;
pub const HIDE_RANGE: f64 = 1600.0;
pub const LURE_WALK: f64 = 900.0;
pub const LURE_RANGE: f64 = 1400.0;
pub const LURE_BAIL: f64 = 90.0;
pub const LURE_CLEAR: f64 = 40.0;
pub const LURE_TIMEOUT: f64 = 5000.0;
pub const LURE_REST: f64 = 15000.0;
pub const LURE_CLOSING: f64 = 0.05;

pub const HUNT_RANGE: f64 = 700.0;
pub const HUNT_CLOSING: f64 = 0.45;
pub const HUNT_SUSTAIN: f64 = 600.0;
pub const HIDE_HOLD: f64 = 1500.0;
pub const POP_ALIGN: f64 = 0.978;
pub const POP_CONTACT: f64 = 0.2;
pub const POP_CONTACT_HOLD: f64 = 0.4;
pub const FEED_MEMORY: f64 = 30000.0;
pub const EJECT_INTERVAL: f64 = 120.0;
pub const POP_TIMEOUT: f64 = 6000.0;
pub const POP_SCAN: f64 = 400.0;

pub const BAIT_WINDOW: f64 = 4000.0;
pub const BAIT_RANGE: f64 = 1400.0;
pub const BAIT_MARGIN: f64 = 1.35;
pub const BAIT_DISCOUNT: f64 = 0.15;

pub const POUR_MERGE_FAR: f64 = 10000.0;
pub const POUR_REACH: f64 = 600.0;
pub const POUR_KEEP: f64 = SPLIT_MIN_MASS + EJECT_COST;
pub const POUR_PRESSURE: f64 = 0.2;
pub const POUR_TIMEOUT: f64 = 4000.0;
pub const POUR_REST: f64 = 6000.0;
pub const POUR_WORTH: f64 = 0.1;

// ---------------------------------------------------------------- directions

pub const DIRECTIONS: usize = 64;
pub const DIR_STEP: f64 = (std::f64::consts::PI * 2.0) / 64.0;

/// cos(i * DIR_STEP), generated with the same IEEE-754 doubles as the script.
pub static DIR_X: [f64; DIRECTIONS] = [
    1.0,
    0.9951847266721969,
    0.9807852804032304,
    0.9569403357322088,
    0.9238795325112867,
    0.881921264348355,
    0.8314696123025452,
    0.773010453362737,
    std::f64::consts::FRAC_1_SQRT_2,
    0.6343932841636455,
    0.5555702330196023,
    0.4713967368259978,
    0.38268343236508984,
    0.29028467725446233,
    0.19509032201612833,
    0.09801714032956077,
    6.123233995736766e-17,
    -0.09801714032956065,
    -0.1950903220161282,
    -0.29028467725446216,
    -0.3826834323650897,
    -0.4713967368259977,
    -0.555570233019602,
    -0.6343932841636454,
    -0.7071067811865475,
    -0.773010453362737,
    -0.8314696123025453,
    -0.8819212643483549,
    -0.9238795325112867,
    -0.9569403357322088,
    -0.9807852804032304,
    -0.9951847266721968,
    -1.0,
    -0.9951847266721969,
    -0.9807852804032304,
    -0.9569403357322089,
    -0.9238795325112868,
    -0.881921264348355,
    -0.8314696123025455,
    -0.7730104533627371,
    -0.7071067811865477,
    -0.6343932841636459,
    -0.5555702330196022,
    -0.4713967368259979,
    -0.38268343236509034,
    -0.29028467725446244,
    -0.19509032201612866,
    -0.09801714032956045,
    -1.8369701987210297e-16,
    0.09801714032956009,
    0.1950903220161283,
    0.29028467725446205,
    0.38268343236509,
    0.4713967368259976,
    0.5555702330196018,
    0.6343932841636456,
    0.7071067811865474,
    0.7730104533627365,
    0.8314696123025452,
    0.8819212643483548,
    0.9238795325112865,
    0.9569403357322088,
    0.9807852804032303,
    0.9951847266721969,
];

/// sin(i * DIR_STEP).
pub static DIR_Y: [f64; DIRECTIONS] = [
    0.0,
    0.0980171403295606,
    0.19509032201612825,
    0.29028467725446233,
    0.3826834323650898,
    0.47139673682599764,
    0.5555702330196022,
    0.6343932841636455,
    0.7071067811865475,
    0.7730104533627369,
    0.8314696123025452,
    0.8819212643483549,
    0.9238795325112867,
    0.9569403357322089,
    0.9807852804032304,
    0.9951847266721968,
    1.0,
    0.9951847266721969,
    0.9807852804032304,
    0.9569403357322089,
    0.9238795325112867,
    0.881921264348355,
    0.8314696123025453,
    0.7730104533627371,
    std::f64::consts::FRAC_1_SQRT_2,
    0.6343932841636455,
    0.5555702330196022,
    0.47139673682599786,
    0.3826834323650899,
    0.2902846772544624,
    0.1950903220161286,
    0.09801714032956083,
    1.2246467991473532e-16,
    -0.09801714032956059,
    -0.19509032201612836,
    -0.2902846772544621,
    -0.38268343236508967,
    -0.47139673682599764,
    -0.555570233019602,
    -0.6343932841636453,
    -0.7071067811865475,
    -0.7730104533627367,
    -0.8314696123025452,
    -0.8819212643483549,
    -0.9238795325112865,
    -0.9569403357322088,
    -0.9807852804032303,
    -0.9951847266721969,
    -1.0,
    -0.9951847266721969,
    -0.9807852804032304,
    -0.9569403357322089,
    -0.9238795325112866,
    -0.881921264348355,
    -0.8314696123025455,
    -0.7730104533627369,
    -0.7071067811865477,
    -0.6343932841636459,
    -0.5555702330196022,
    -0.4713967368259979,
    -0.3826834323650904,
    -0.2902846772544625,
    -0.19509032201612872,
    -0.0980171403295605,
];

pub const FOOD_CONE: i32 = 11;
/// cos(j * DIR_STEP)^3 for j = 0..=FOOD_CONE.
pub static FOOD_KERNEL: [f64; 12] = [
    1.0,
    0.9856236289372,
    0.9434563633780592,
    0.8763035728400679,
    0.7885805074747375,
    0.6859452333436565,
    0.5748296287228769,
    0.4619086558155534,
    0.35355339059327384,
    0.2553146470356453,
    0.1714813546638941,
    0.10475137095144912,
];

// ------------------------------------------------------------------- helpers

pub fn mass_of(cell: &AposCell) -> f64 {
    (cell.size * cell.size) / 100.0
}

pub fn size_of(mass: f64) -> f64 {
    (mass * 100.0).sqrt()
}

/// Flat-out walking speed of a radius, in world units per millisecond.
pub fn walk_speed(size: f64) -> f64 {
    2.2 * size.powf(-0.45)
}

pub fn clamp01(value: f64) -> f64 {
    if value < 0.0 {
        0.0
    } else if value > 1.0 {
        1.0
    } else {
        value
    }
}

pub fn split_appetite(meal: f64, mass: f64) -> f64 {
    let bite = clamp01((meal / mass - SPLIT_BITE_NONE) / (SPLIT_BITE_FULL - SPLIT_BITE_NONE));
    SPLIT_FEAR_FLOOR + (1.0 - SPLIT_FEAR_FLOOR) * bite
}

pub fn span(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = ax - bx;
    let dy = ay - by;
    (dx * dx + dy * dy).sqrt()
}

pub fn merge_delay(mass: f64) -> f64 {
    let agario = 30000.0 + 23.3 * mass;
    let ogar = (size_of(mass) * 200.0).max(30000.0);
    agario.max(ogar)
}

/// Team of a packed 0xRRGGBB colour, using the script's red/green checks.
pub fn team_of(color: u32) -> i32 {
    if color == 0 {
        return -1;
    }
    if ((color >> 16) & 0xff) == 0xff {
        return 0;
    }
    if ((color >> 8) & 0xff) == 0xff {
        return 1;
    }
    2
}

pub fn distance_to_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let length = dx * dx + dy * dy;
    let mut t = if length > 0.0 {
        ((px - ax) * dx + (py - ay) * dy) / length
    } else {
        0.0
    };
    if t < 0.0 {
        t = 0.0;
    } else if t > 1.0 {
        t = 1.0;
    }
    span(px, py, ax + dx * t, ay + dy * t)
}

/// `Math.round`: halves round toward +infinity (unlike Rust's `f64::round`).
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let floor = x.floor();
    if x - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

// --------------------------------------------------------------------- types

#[derive(Clone, Debug, Default)]
pub struct View {
    pub mine: Vec<AposCell>,
    pub centre_x: f64,
    pub centre_y: f64,
    pub spread: f64,
    pub big: AposCell,
    pub small: AposCell,
    pub big_mass: f64,
    pub small_mass: f64,
    pub total: f64,
    pub food: Vec<AposCell>,
    pub prey: Vec<Enemy>,
    pub threats: Vec<Enemy>,
    pub viruses: Vec<AposCell>,
    pub enemies: Vec<Enemy>,
    pub zones: Vec<Zone>,
}

#[derive(Clone, Debug, Default)]
pub struct Enemy {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub mass: f64,
    pub id: Option<u32>,
    pub has_cell: bool,
    pub color: u32,
    pub remembered: bool,
    pub potential: f64,
    pub grown: f64,
    pub eats: f64,
    pub absorbed: Vec<u32>,
    pub vx: f64,
    pub vy: f64,
    pub trapped: bool,
    pub catch: Option<f64>,
    /// Named by `avoid_prey_name`: never prey and never an attack target
    /// (pop/pour/split haul), though it may still be a threat to avoid.
    pub protected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Zone {
    pub x: f64,
    pub y: f64,
    pub r2: f64,
    pub jump2: f64,
    pub appetite: f64,
    /// Threat this zone came from, so a deliberate bait exception can be
    /// told apart from every other split threat. `None` for merged threats.
    pub threat_id: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Target {
    pub id: Option<u32>,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub kind: &'static str,
    pub distance: f64,
    pub ux: f64,
    pub uy: f64,
}

#[derive(Clone, Debug)]
pub struct Feeding {
    pub virus: u32,
    pub enemy: u32,
    pub fed: u32,
    pub last: f64,
    pub since: f64,
}

#[derive(Clone, Debug)]
pub struct Staging {
    pub virus: u32,
    pub enemy: u32,
    pub since: f64,
}

#[derive(Clone, Debug)]
pub struct FedRecord {
    pub fed: u32,
    pub at: f64,
}

#[derive(Clone, Debug)]
pub struct Pouring {
    pub since: f64,
    pub last: f64,
}

#[derive(Clone, Debug)]
pub struct Luring {
    pub virus: u32,
    pub since: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Motion {
    pub x: f64,
    pub y: f64,
    pub at: f64,
    pub vx: f64,
    pub vy: f64,
    pub moved: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BotTick {
    pub destination: Option<(f64, f64)>,
    pub split: bool,
    pub eject: bool,
}

/// Result of `nearest_cell`: the closest eligible cell and which way it lies.
#[derive(Clone, Debug, Default)]
pub struct Nearest {
    pub cell: Option<AposCell>,
    pub distance: f64,
    pub ux: f64,
    pub uy: f64,
}

/// A smaller player on the move, with the pellets ahead of it.
#[derive(Clone, Debug, Default)]
pub struct Grazer {
    pub x: f64,
    pub y: f64,
    pub ux: f64,
    pub uy: f64,
    pub reach: f64,
}

/// A point with a velocity, used by `ahead` and the risk sweeps.
#[derive(Clone, Copy, Debug, Default)]
pub struct Thing {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub vx: f64,
    pub vy: f64,
}

/// One of our pieces, smallest first, for the threat cascade.
#[derive(Clone, Copy, Debug, Default)]
pub struct Piece {
    pub id: u32,
    pub mass: f64,
    pub x: f64,
    pub y: f64,
    pub size: f64,
}

pub struct AposBot {
    pub state: &'static str,
    pub threat_count: usize,
    pub cluster_count: usize,
    pub gap_count: usize,
    pub prey_count: usize,
    pub aggressive: bool,
    pub heading: Option<usize>,
    pub detour: Option<usize>,
    pub slide_x: f64,
    pub slide_y: f64,
    pub hunted_at: f64,
    pub being_chased: bool,
    pub pursuit: HashMap<u32, f64>,
    pub target_id: Option<u32>,
    pub target: Option<Target>,
    pub target_since: f64,
    pub split_at: f64,
    pub feeding: Option<Feeding>,
    pub staging: Option<Staging>,
    pub stage_rest: HashMap<u32, f64>,
    pub fed_viruses: HashMap<u32, FedRecord>,
    pub pouring: Option<Pouring>,
    pub pour_rest: f64,
    pub luring: Option<Luring>,
    pub lure_rest: f64,
    pub pop_scan: f64,
    pub cell_count: usize,
    pub broke_at: f64,
    pub bait_id: Option<u32>,
    pub merge_left: f64,
    /// Raw (undiscounted) threat contact. Safety gates key off this, never
    /// off the bait/covered-discounted pressure used for direction scoring.
    pub contact: f64,
    pub raw_contact: f64,
    pub discounted_pressure: f64,
    /// First tick time seen, used to initialise time fields relative to
    /// whatever clock the caller uses instead of assuming epoch millis.
    pub clock_started_at: Option<f64>,
    pub motion: HashMap<u32, Motion>,
    pub risk: [f64; 64],
    pub gain: [f64; 64],
    pub prey_gain: [f64; 64],
    pub value: [f64; 64],
    pub repositioning: bool,
    pub menace: f64,
    pub pending_split: bool,
    pub pending_eject: bool,
    /// Optional cooperative-swarm filter. Empty by default so AposBot parity
    /// is unchanged in standalone mode. Cells named/id'd here are neither
    /// threats nor prey nor growth targets for the agent.
    pub friendly_ids: HashSet<u32>,
    pub friendly_names: HashSet<String>,
    pub avoid_prey_name: Option<String>,
}

impl Default for AposBot {
    fn default() -> Self {
        Self::new()
    }
}

impl AposBot {
    pub fn new() -> Self {
        AposBot {
            state: "roam",
            threat_count: 0,
            cluster_count: 0,
            gap_count: 0,
            prey_count: 0,
            aggressive: true,
            heading: None,
            detour: None,
            slide_x: 1.0,
            slide_y: 1.0,
            hunted_at: 0.0,
            being_chased: false,
            pursuit: HashMap::new(),
            target_id: None,
            target: None,
            target_since: 0.0,
            split_at: 0.0,
            feeding: None,
            staging: None,
            stage_rest: HashMap::new(),
            fed_viruses: HashMap::new(),
            pouring: None,
            pour_rest: 0.0,
            luring: None,
            lure_rest: 0.0,
            pop_scan: 0.0,
            cell_count: 0,
            broke_at: 0.0,
            bait_id: None,
            merge_left: 0.0,
            contact: 0.0,
            raw_contact: 0.0,
            discounted_pressure: 0.0,
            clock_started_at: None,
            motion: HashMap::new(),
            risk: [0.0; 64],
            gain: [0.0; 64],
            prey_gain: [0.0; 64],
            value: [0.0; 64],
            repositioning: false,
            menace: 0.0,
            pending_split: false,
            pending_eject: false,
            friendly_ids: HashSet::new(),
            friendly_names: HashSet::new(),
            avoid_prey_name: None,
        }
    }

    /// Initialise time fields on the first tick, relative to the caller's
    /// clock. Without this, a clock that starts near zero (process uptime)
    /// makes every cooldown look freshly started. A clock that jumps
    /// backwards is treated as a new epoch and re-initialised. Fields the
    /// caller preset to a non-zero value before the first tick are kept.
    pub fn ensure_clock(&mut self, now: f64) {
        if !now.is_finite() {
            return;
        }
        match self.clock_started_at {
            Some(started) if now >= started => return,
            Some(_) => {
                self.split_at = now - SPLIT_COOLDOWN;
                self.pop_scan = now - POP_SCAN;
                self.pour_rest = now;
                self.lure_rest = now;
                self.hunted_at = now - HIDE_HOLD;
                self.broke_at = now;
            }
            None => {
                if self.split_at == 0.0 {
                    self.split_at = now - SPLIT_COOLDOWN;
                }
                if self.pop_scan == 0.0 {
                    self.pop_scan = now - POP_SCAN;
                }
                if self.pour_rest == 0.0 {
                    self.pour_rest = now;
                }
                if self.lure_rest == 0.0 {
                    self.lure_rest = now;
                }
                if self.hunted_at == 0.0 {
                    self.hunted_at = now - HIDE_HOLD;
                }
                if self.broke_at == 0.0 {
                    self.broke_at = now;
                }
            }
        }
        self.clock_started_at = Some(now);
    }

    // ---------------------------------------------------------- the world

    /// Sort what can be seen into food, prey, threats and bystanders.
    ///
    /// Food, prey and enemies come from `world.memory_cells` (which includes
    /// the visible cells), with `remembered` false only for ids present in
    /// `world.cells`. Only non-remembered cells may enter food or prey; only
    /// threats may be remembered.
    pub fn survey<M: AsRef<[AposCell]>>(&mut self, world: &AposWorld, mine: M) -> View {
        let mine: Vec<AposCell> = mine.as_ref().to_vec();
        if mine.is_empty() {
            return View::default();
        }

        let mut total = 0.0;
        let mut cx = 0.0;
        let mut cy = 0.0;
        let mut big_idx = 0usize;
        let mut small_idx = 0usize;
        for (i, cell) in mine.iter().enumerate() {
            total += mass_of(cell);
            cx += cell.x;
            cy += cell.y;
            if cell.size > mine[big_idx].size {
                big_idx = i;
            }
            if cell.size < mine[small_idx].size {
                small_idx = i;
            }
        }
        let count = mine.len() as f64;
        cx /= count;
        cy /= count;
        let mut spread = 0.0f64;
        for cell in &mine {
            spread = spread.max(span(cell.x, cell.y, cx, cy) + cell.size);
        }

        let big = mine[big_idx].clone();
        let small = mine[small_idx].clone();
        let big_mass = mass_of(&big);
        let small_mass = mass_of(&small);
        // getMode() is ':ffa' for the ported runtime; teams stay disabled.
        let teams = false;
        let my_team = if teams { team_of(big.color) } else { -1 };
        let owned: HashSet<u32> = mine.iter().map(|c| c.id).collect();

        let mut food: Vec<AposCell> = Vec::new();
        let mut viruses: Vec<AposCell> = Vec::new();
        let mut enemies: Vec<Enemy> = Vec::new();

        // JS `for ... in` over the id-keyed memory object visits integer keys
        // in ascending order; HashMap iteration order must not leak in.
        let mut known: Vec<&AposCell> = world.memory_cells.values().collect();
        known.sort_by(|a, b| a.id.cmp(&b.id));

        for cell in known {
            if owned.contains(&cell.id) {
                continue;
            }
            if self.friendly_ids.contains(&cell.id)
                || (!cell.name.is_empty() && self.friendly_names.contains(&cell.name))
            {
                continue;
            }
            if cell.is_virus() {
                viruses.push(cell.clone());
                continue;
            }
            if teams && team_of(cell.color) == my_team {
                continue;
            }

            let remembered = !world.cells.contains_key(&cell.id);
            let mass = mass_of(cell);
            let eatable = mass * PREY_RATIO < big_mass;
            if cell.ejected {
                if eatable && !remembered {
                    food.push(cell.clone());
                }
                continue;
            }
            if eatable && self.is_pellet(cell, mass) {
                if !remembered {
                    food.push(cell.clone());
                }
                continue;
            }
            enemies.push(Enemy {
                x: cell.x,
                y: cell.y,
                size: cell.size,
                mass,
                id: Some(cell.id),
                has_cell: true,
                color: cell.color,
                remembered,
                potential: 0.0,
                grown: 0.0,
                eats: 0.0,
                absorbed: Vec::new(),
                vx: 0.0,
                vy: 0.0,
                trapped: false,
                catch: None,
                protected: self
                    .avoid_prey_name
                    .as_ref()
                    .is_some_and(|name| !cell.name.is_empty() && cell.name == *name),
            });
        }

        self.foresee(&mut enemies, &food);

        // Our pieces, smallest first, with ties left in player_cells() order.
        let mut ladder: Vec<Piece> = mine
            .iter()
            .map(|cell| Piece {
                id: cell.id,
                mass: mass_of(cell),
                x: cell.x,
                y: cell.y,
                size: cell.size,
            })
            .collect();
        ladder.sort_by(|a, b| a.mass.partial_cmp(&b.mass).unwrap_or(Ordering::Equal));
        for entry in enemies.iter_mut() {
            self.cascade(entry, &ladder);
        }

        let mut prey: Vec<Enemy> = Vec::new();
        let mut threats: Vec<Enemy> = Vec::new();
        for entry in &enemies {
            // Neither list excludes the other. Protected players are never
            // prey, but they can still be threats we must avoid.
            if !entry.remembered && !entry.protected && entry.grown * PREY_RATIO < big_mass {
                prey.push(entry.clone());
            }
            if entry.grown > small_mass * THREAT_RATIO {
                threats.push(entry.clone());
            }
        }

        self.merge_threats(&mut threats, &enemies, small_mass, &ladder);

        let mut zones: Vec<Zone> = Vec::new();
        for threat in &threats {
            let grown = self.grown_for(threat, &small);
            let splits = grown > small_mass * SPLIT_THREAT_RATIO;
            let mouth = threat.size + big.size + THREAT_MARGIN;
            let jump = mouth + SPLIT_REACH;
            zones.push(Zone {
                x: threat.x,
                y: threat.y,
                r2: mouth * mouth,
                jump2: if splits { jump * jump } else { 0.0 },
                appetite: if splits {
                    split_appetite(small_mass.max(threat.eats), threat.mass)
                } else {
                    0.0
                },
                threat_id: threat.id,
            });
        }

        View {
            mine,
            centre_x: cx,
            centre_y: cy,
            spread,
            big,
            small,
            big_mass,
            small_mass,
            total,
            food,
            prey,
            threats,
            viruses,
            enemies,
            zones,
        }
    }

    /// Whether a cell is a pellet: small, nameless and standing still.
    pub fn is_pellet(&self, cell: &AposCell, mass: f64) -> bool {
        mass <= PELLET_MASS && cell.name.is_empty() && cell.is_not_moving()
    }

    /// What an enemy would weigh after eating its way up our ladder.
    pub fn cascade(&self, entry: &mut Enemy, ladder: &[Piece]) {
        let mut grown = entry.mass + entry.potential;
        let mut absorbed: Vec<u32> = Vec::new();
        let mut eats = 0.0;
        for piece in ladder {
            if grown < piece.mass * EAT_RATIO {
                break;
            }
            let gap = span(entry.x, entry.y, piece.x, piece.y) - entry.size - piece.size;
            if gap > CASCADE_RANGE {
                continue;
            }
            grown += piece.mass;
            eats += piece.mass;
            absorbed.push(piece.id);
        }
        entry.grown = grown;
        entry.absorbed = absorbed;
        entry.eats = eats;
    }

    /// What each enemy is about to weigh: other players at its mouth, or
    /// inside a split that pays, plus ejected mass and its feeder.
    pub fn foresee(&self, enemies: &mut [Enemy], food: &[AposCell]) {
        let ejected: Vec<&AposCell> = food.iter().filter(|cell| cell.ejected).collect();
        let mut extra = vec![0.0f64; enemies.len()];

        // Each prey cell is counted once, for the closest enemy that could
        // actually eat it, instead of for every enemy in reach.
        for j in 0..enemies.len() {
            let mut owner: Option<usize> = None;
            let mut owner_gap = f64::INFINITY;
            for i in 0..enemies.len() {
                if i == j || enemies[i].color == enemies[j].color {
                    continue;
                }
                if enemies[i].mass < enemies[j].mass * EAT_RATIO {
                    continue;
                }
                let gap = span(enemies[i].x, enemies[i].y, enemies[j].x, enemies[j].y)
                    - enemies[i].size
                    - enemies[j].size;
                let reach = if enemies[i].mass >= enemies[j].mass * SPLIT_THREAT_RATIO {
                    FORESEE_RANGE + SPLIT_REACH
                } else {
                    FORESEE_RANGE
                };
                if gap <= reach && gap < owner_gap {
                    owner_gap = gap;
                    owner = Some(i);
                }
            }
            if let Some(i) = owner {
                extra[i] += enemies[j].mass;
            }
        }

        // Each ejected pellet is likewise assigned to its closest eligible
        // recipient only.
        let mut fed = vec![0.0f64; enemies.len()];
        let mut fed_cells: Vec<Vec<&AposCell>> = vec![Vec::new(); enemies.len()];
        for cell in &ejected {
            let mut owner: Option<usize> = None;
            let mut owner_gap = f64::INFINITY;
            for i in 0..enemies.len() {
                if cell.color == enemies[i].color {
                    continue;
                }
                let gap = span(enemies[i].x, enemies[i].y, cell.x, cell.y) - enemies[i].size;
                if gap <= FEED_RANGE && gap < owner_gap {
                    owner_gap = gap;
                    owner = Some(i);
                }
            }
            if let Some(i) = owner {
                fed[i] += mass_of(cell);
                fed_cells[i].push(cell);
            }
        }

        for i in 0..enemies.len() {
            if fed[i] >= FEED_MIN {
                extra[i] += fed[i];
                // A feeder is only inferred when the association is
                // verifiable: all assigned pellets share one colour, exactly
                // one enemy has that colour, it is within eject reach of the
                // pellets, and it sits behind them relative to the recipient
                // (pellets travel feeder -> pellet -> recipient). Anything
                // ambiguous counts the pellets only, never a guessed feeder.
                let colours: HashSet<u32> = fed_cells[i].iter().map(|c| c.color).collect();
                if colours.len() == 1 {
                    let colour = *colours.iter().next().unwrap();
                    let candidates: Vec<usize> = (0..enemies.len())
                        .filter(|&j| j != i && enemies[j].color == colour)
                        .collect();
                    if candidates.len() == 1 {
                        let feeder = &enemies[candidates[0]];
                        let linked = fed_cells[i].iter().all(|cell| {
                            span(feeder.x, feeder.y, cell.x, cell.y) <= EJECT_REACH
                                && (enemies[i].x - cell.x) * (cell.x - feeder.x)
                                    + (enemies[i].y - cell.y) * (cell.y - feeder.y)
                                    > 0.0
                        });
                        if linked
                            && span(enemies[i].x, enemies[i].y, feeder.x, feeder.y)
                                - enemies[i].size
                                - feeder.size
                                < FEEDER_RANGE
                        {
                            extra[i] += feeder.mass * FEED_SHARE;
                        }
                    }
                }
            }
            enemies[i].potential = extra[i];
        }
    }

    /// A threat's cascade weight without counting the piece being asked about.
    pub fn grown_for(&self, entry: &Enemy, cell: &AposCell) -> f64 {
        if entry.absorbed.contains(&cell.id) {
            entry.grown - mass_of(cell)
        } else {
            entry.grown
        }
    }

    /// Same-colour overlapping enemy cells are one threat once merged.
    pub fn merge_threats(
        &self,
        threats: &mut Vec<Enemy>,
        enemies: &[Enemy],
        small_mass: f64,
        ladder: &[Piece],
    ) {
        // Insertion-ordered groups, as a JS Map keyed by colour (0 folds to '').
        let mut groups: Vec<(u32, Vec<usize>)> = Vec::new();
        for (i, entry) in enemies.iter().enumerate() {
            if !entry.has_cell {
                continue;
            }
            let key = entry.color;
            if let Some(group) = groups.iter_mut().find(|(c, _)| *c == key) {
                group.1.push(i);
            } else {
                groups.push((key, vec![i]));
            }
        }

        for (colour, group) in groups {
            if group.len() < 2 {
                continue;
            }
            // Connected components of overlapping cells: one synthetic
            // threat per component, not one per overlapping pair. A player
            // has at most MAX_CELLS cells, so the edge scan stays bounded
            // while the number of synthetic threats is linear.
            let n = group.len();
            let mut parent: Vec<usize> = (0..n).collect();
            fn find(parent: &mut [usize], mut i: usize) -> usize {
                while parent[i] != i {
                    parent[i] = parent[parent[i]];
                    i = parent[i];
                }
                i
            }
            for gi in 0..n {
                for gj in (gi + 1)..n {
                    let a = &enemies[group[gi]];
                    let b = &enemies[group[gj]];
                    let reach = a.size + b.size;
                    if (a.x - b.x).abs() > reach || (a.y - b.y).abs() > reach {
                        continue;
                    }
                    if span(a.x, a.y, b.x, b.y) > reach * 0.9 {
                        continue;
                    }
                    let (ra, rb) = (find(&mut parent, gi), find(&mut parent, gj));
                    if ra != rb {
                        parent[ra] = rb;
                    }
                }
            }
            let mut components: Vec<Vec<usize>> = Vec::new();
            for gi in 0..n {
                let root = find(&mut parent, gi);
                if let Some(component) = components
                    .iter_mut()
                    .find(|c: &&mut Vec<usize>| find(&mut parent, c[0]) == root)
                {
                    component.push(group[gi]);
                } else {
                    components.push(vec![group[gi]]);
                }
            }
            for component in components {
                if component.len() < 2 {
                    continue;
                }
                let mass: f64 = component.iter().map(|&i| enemies[i].mass).sum();
                if mass <= 0.0 || !mass.is_finite() {
                    continue;
                }
                let weighted = |f: &dyn Fn(&Enemy) -> f64| {
                    component
                        .iter()
                        .map(|&i| f(&enemies[i]) * enemies[i].mass)
                        .sum::<f64>()
                        / mass
                };
                let mut entry = Enemy {
                    x: weighted(&|e| e.x),
                    y: weighted(&|e| e.y),
                    size: size_of(mass),
                    mass,
                    id: None,
                    has_cell: false,
                    color: colour,
                    remembered: component.iter().all(|&i| enemies[i].remembered),
                    // Component ids ride in `absorbed` until cascade runs;
                    // track_motion uses them to give the merged threat the
                    // group's mass-weighted velocity.
                    absorbed: component.iter().filter_map(|&i| enemies[i].id).collect(),
                    vx: weighted(&|e| e.vx),
                    vy: weighted(&|e| e.vy),
                    protected: component.iter().any(|&i| enemies[i].protected),
                    ..Enemy::default()
                };
                let component_ids = entry.absorbed.clone();
                self.cascade(&mut entry, ladder);
                // Cascade overwrites `absorbed` with our eaten pieces, so
                // keep component ids in a form track_motion can still use:
                // they are restored here and cascade results are recomputed
                // from `grown`/`eats`, which stay intact.
                entry.absorbed = component_ids;
                if entry.grown <= small_mass * THREAT_RATIO {
                    continue;
                }
                threats.push(entry);
            }
        }
    }

    // ---------------------------------------------------------- motion

    fn remember_motion(
        &mut self,
        id: u32,
        x: f64,
        y: f64,
        now: f64,
        seen: &mut HashSet<u32>,
    ) -> (f64, f64) {
        seen.insert(id);
        // Samples closer than this only amplify interpolation jitter, so
        // they are held until enough time has accumulated. Speeds are in
        // world units per millisecond: walking is under ~1, a split flight
        // is faster, and anything beyond the cap is a teleport or an id
        // reuse, not motion.
        const MIN_DT_MS: f64 = 8.0;
        const MAX_SPEED: f64 = 3.0;
        if !x.is_finite() || !y.is_finite() || !now.is_finite() {
            return self
                .motion
                .get(&id)
                .map_or((0.0, 0.0), |last| (last.vx, last.vy));
        }
        if let Some(last) = self.motion.get_mut(&id) {
            let elapsed = now - last.at;
            if elapsed >= MIN_DT_MS {
                let vx = (x - last.x) / elapsed;
                let vy = (y - last.y) / elapsed;
                if vx.hypot(vy) > MAX_SPEED {
                    // Jump: reject the sample as motion and restart tracking
                    // from the new position with no velocity.
                    last.vx = 0.0;
                    last.vy = 0.0;
                    last.moved = false;
                } else {
                    let alpha = elapsed / (elapsed + 50.0);
                    last.vx = if last.moved {
                        last.vx + (vx - last.vx) * alpha
                    } else {
                        vx
                    };
                    last.vy = if last.moved {
                        last.vy + (vy - last.vy) * alpha
                    } else {
                        vy
                    };
                    let speed = last.vx.hypot(last.vy);
                    if speed > MAX_SPEED {
                        last.vx *= MAX_SPEED / speed;
                        last.vy *= MAX_SPEED / speed;
                    }
                    last.moved = true;
                }
                last.x = x;
                last.y = y;
                last.at = now;
            }
            (last.vx, last.vy)
        } else {
            self.motion.insert(
                id,
                Motion {
                    x,
                    y,
                    at: now,
                    vx: 0.0,
                    vy: 0.0,
                    moved: false,
                },
            );
            (0.0, 0.0)
        }
    }

    /// Measure velocities between updates for prey, threats and our cells.
    pub fn track_motion(&mut self, view: &mut View, now: f64) {
        let mut seen: HashSet<u32> = HashSet::new();

        // Track every enemy, not only prey/threats, so a mid-size enemy
        // that later becomes either already has a velocity history.
        for entry in view.enemies.iter_mut() {
            if !entry.has_cell {
                continue;
            }
            let Some(id) = entry.id else { continue };
            let (vx, vy) = self.remember_motion(id, entry.x, entry.y, now, &mut seen);
            entry.vx = vx;
            entry.vy = vy;
        }
        for entry in view.prey.iter_mut() {
            if !entry.has_cell {
                continue;
            }
            let Some(id) = entry.id else { continue };
            let (vx, vy) = self.remember_motion(id, entry.x, entry.y, now, &mut seen);
            entry.vx = vx;
            entry.vy = vy;
        }
        for entry in view.threats.iter_mut() {
            if entry.has_cell {
                let Some(id) = entry.id else { continue };
                let (vx, vy) = self.remember_motion(id, entry.x, entry.y, now, &mut seen);
                entry.vx = vx;
                entry.vy = vy;
            }
        }
        // Merged threats carry their component ids in `absorbed`; give them
        // the group's mass-weighted velocity so prediction does not lag.
        let group_velocity: Vec<Option<(f64, f64)>> = view
            .threats
            .iter()
            .map(|entry| {
                if entry.has_cell || entry.absorbed.is_empty() {
                    return None;
                }
                let (mut vx, mut vy, mut mass) = (0.0, 0.0, 0.0);
                for enemy in &view.enemies {
                    if enemy.id.is_some_and(|id| entry.absorbed.contains(&id)) {
                        vx += enemy.vx * enemy.mass;
                        vy += enemy.vy * enemy.mass;
                        mass += enemy.mass;
                    }
                }
                (mass > 0.0).then(|| (vx / mass, vy / mass))
            })
            .collect();
        for (entry, velocity) in view.threats.iter_mut().zip(group_velocity) {
            if let Some((vx, vy)) = velocity {
                entry.vx = vx;
                entry.vy = vy;
            }
        }
        for cell in &view.mine {
            self.remember_motion(cell.id, cell.x, cell.y, now, &mut seen);
        }
        self.motion.retain(|id, _| seen.contains(id));
    }

    /// How fast something is going, or zero if it has not been seen move.
    pub fn speed_of(&self, id: u32) -> f64 {
        match self.motion.get(&id) {
            Some(last) => (last.vx * last.vx + last.vy * last.vy).sqrt(),
            None => 0.0,
        }
    }

    // -------------------------------------------------------- the scoring

    /// Fill risk, gain and prey_gain; return the threat pressure.
    pub fn score(&mut self, view: &mut View, world: &AposWorld) -> f64 {
        let mut risk = self.risk;
        let mut gain = self.gain;
        let mut prey_gain = self.prey_gain;
        risk.fill(0.0);
        gain.fill(0.0);
        prey_gain.fill(0.0);

        let pressure = self.score_threats(view, &mut risk, world);
        self.score_food(view, &mut gain);
        self.score_prey(view, &mut prey_gain, world);
        self.score_viruses(view, &mut risk, &mut gain, pressure, world);
        self.score_walls(view, &mut risk, pressure, world);
        self.score_open(view, &mut gain, world);
        self.score_escape(view, &mut gain, world);

        self.risk = risk;
        self.gain = gain;
        self.prey_gain = prey_gain;
        pressure
    }

    /// Threat pushes, and the contact/menace readings the tactics key off.
    pub fn score_threats(&mut self, view: &View, risk: &mut [f64; 64], world: &AposWorld) -> f64 {
        let mut pressure = 0.0f64;
        self.contact = 0.0;
        self.raw_contact = 0.0;
        let horizon = self.horizon(world);
        for threat in &view.threats {
            let baited = matches!(threat.id, Some(id) if Some(id) == self.bait_id);
            let discount = if baited { BAIT_DISCOUNT } else { 1.0 };
            let mut touches = false;
            let ahead = self.ahead(threat);

            for cell in &view.mine {
                let mass = mass_of(cell);
                let grown = self.grown_for(threat, cell);
                if grown < mass * THREAT_RATIO {
                    continue;
                }
                let weight = if self.covered(view, cell, threat) {
                    discount * COVER_DISCOUNT
                } else {
                    discount
                };
                let reach = threat.size + cell.size + THREAT_MARGIN;
                let splits = grown > mass * SPLIT_THREAT_RATIO && grown >= SPLIT_MIN_MASS;
                let fear = if splits {
                    SPLIT_FEAR * split_appetite(mass.max(threat.eats), threat.mass)
                } else {
                    0.0
                };

                let gap = span(threat.x, threat.y, cell.x, cell.y)
                    .min(span(ahead.x, ahead.y, cell.x, cell.y))
                    - reach;
                let near = clamp01(1.0 - gap / THREAT_BUFFER);
                let jump = if splits {
                    clamp01(1.0 - (gap - SPLIT_REACH) / THREAT_BUFFER)
                } else {
                    0.0
                };
                if near > 0.0 || jump > 0.0 {
                    touches = true;
                    // Direction scoring may discount a baited/covered
                    // threat, but contact is a safety reading: escape, pop
                    // and pour gates must see the undiscounted value.
                    pressure = pressure.max(weight * near.max(jump * fear));
                    self.raw_contact = self.raw_contact.max(near);
                    self.contact = self.raw_contact;
                }

                let stake = mass / view.big_mass;
                let nearer = self.closing_on(threat, cell).max(0.0) * CLOSING_LEAD;
                self.sweep(
                    risk,
                    cell,
                    &ahead,
                    reach,
                    THREAT_BUFFER,
                    weight * stake * THREAT_WEIGHT,
                    horizon,
                    nearer,
                );
                if splits {
                    self.sweep(
                        risk,
                        cell,
                        &ahead,
                        reach + SPLIT_REACH,
                        THREAT_BUFFER,
                        weight * stake * THREAT_WEIGHT * fear,
                        horizon,
                        nearer,
                    );
                }
            }

            // Drawing the threat ring while `touches && !baited` is omitted:
            // the port never draws.
            let _ = touches;
        }
        self.discounted_pressure = pressure;
        pressure
    }

    /// Where a threat will be a moment from now.
    pub fn ahead(&self, threat: &Enemy) -> Thing {
        if threat.vx == 0.0 && threat.vy == 0.0 {
            return Thing {
                x: threat.x,
                y: threat.y,
                size: threat.size,
                vx: threat.vx,
                vy: threat.vy,
            };
        }
        Thing {
            x: threat.x + threat.vx * THREAT_LOOKAHEAD,
            y: threat.y + threat.vy * THREAT_LOOKAHEAD,
            size: threat.size,
            vx: threat.vx,
            vy: threat.vy,
        }
    }

    /// Risk one cell going one heading would take from `thing`.
    #[allow(clippy::too_many_arguments)]
    pub fn sweep(
        &self,
        risk: &mut [f64; 64],
        cell: &AposCell,
        thing: &Thing,
        radius: f64,
        buffer: f64,
        weight: f64,
        horizon: f64,
        nearer: f64,
    ) {
        let rx = thing.x - cell.x;
        let ry = thing.y - cell.y;
        let distance = (rx * rx + ry * ry).sqrt();
        if !distance.is_finite() || !weight.is_finite() {
            return;
        }
        if distance < 1e-9 {
            // Centres coincide: every heading is equally exposed. Adding a
            // finite uniform risk avoids the NaN that -along/distance
            // would produce and the arbitrary eastward fallback after it.
            for value in risk.iter_mut() {
                *value += weight.abs();
            }
            return;
        }
        if distance > horizon + radius + buffer {
            return;
        }

        if self.in_flight(thing, rx, ry) {
            self.sweep_flight(risk, thing, rx, ry, radius, buffer, weight);
            return;
        }

        let band = radius + buffer;
        for i in 0..DIRECTIONS {
            let along = rx * DIR_X[i] + ry * DIR_Y[i];
            if along <= 0.0 {
                let clear = distance - radius;
                if clear >= buffer {
                    continue;
                }
                let close = if clear > 0.0 {
                    1.0 - clear / buffer
                } else {
                    1.0
                };
                let leaving = -along / distance;
                risk[i] -= weight * close * close * leaving * ESCAPE_LEAN;
                continue;
            }
            let due = if along > nearer { along - nearer } else { 0.0 };
            if due >= horizon {
                continue;
            }
            let cross = rx * DIR_Y[i] - ry * DIR_X[i];
            let clearance = if cross < 0.0 { -cross } else { cross };
            let gap = clearance - radius;
            if gap >= buffer {
                continue;
            }
            let near = if gap > 0.0 { 1.0 - gap / buffer } else { 1.0 };
            let closing = clamp01((distance - clearance) / band);
            let soon = 1.0 - due / horizon;
            risk[i] += weight * near * near * closing * soon;
        }
    }

    /// Whether a thing is a piece in flight coming at a cell.
    pub fn in_flight(&self, thing: &Thing, rx: f64, ry: f64) -> bool {
        let vx = thing.vx;
        let vy = thing.vy;
        if vx * vx + vy * vy < FLIGHT_SPEED * FLIGHT_SPEED {
            return false;
        }
        rx * vx + ry * vy < 0.0
    }

    /// Cost on every heading while a piece is in flight at a cell.
    pub fn sweep_flight(
        &self,
        risk: &mut [f64; 64],
        thing: &Thing,
        rx: f64,
        ry: f64,
        radius: f64,
        buffer: f64,
        weight: f64,
    ) {
        let speed = (thing.vx * thing.vx + thing.vy * thing.vy).sqrt();
        let vx = thing.vx / speed;
        let vy = thing.vy / speed;
        let clear = (rx * vy - ry * vx).abs() - radius;
        if clear >= buffer {
            return;
        }
        let close = if clear > 0.0 {
            1.0 - clear / buffer
        } else {
            1.0
        };
        let toward = if ry * vx - rx * vy > 0.0 { 1.0 } else { -1.0 };
        for i in 0..DIRECTIONS {
            let along = DIR_X[i] * vx + DIR_Y[i] * vy;
            let across = (DIR_Y[i] * vx - DIR_X[i] * vy) * toward;
            let mut cost = along * along;
            if across > 0.0 {
                cost += FLIGHT_CROSS * across * across;
            }
            risk[i] += weight * close * cost;
        }
    }

    /// Whether a bigger piece of ours would eat this threat where it has to
    /// stand to eat `cell`.
    pub fn covered(&self, view: &View, cell: &AposCell, threat: &Enemy) -> bool {
        if view.mine.len() < 2 {
            return false;
        }
        if view.big_mass < threat.grown * PREY_RATIO {
            return false;
        }
        let dx = threat.x - cell.x;
        let dy = threat.y - cell.y;
        let raw_away = (dx * dx + dy * dy).sqrt();
        let away = if raw_away == 0.0 { 1.0 } else { raw_away };
        let bite = threat.size + cell.size;
        let mx = cell.x + (dx / away) * bite;
        let my = cell.y + (dy / away) * bite;
        for own in &view.mine {
            if own.id == cell.id {
                continue;
            }
            if mass_of(own) < threat.grown * PREY_RATIO {
                continue;
            }
            if span(own.x, own.y, mx, my) <= own.size + COVER_MARGIN {
                return true;
            }
        }
        false
    }

    /// How far ahead the sweep looks: about half a screen, at least 600.
    pub fn horizon(&self, world: &AposWorld) -> f64 {
        (world.vertical_distance() * 0.5).max(600.0)
    }

    pub fn score_food(&self, view: &View, gain: &mut [f64; 64]) {
        let grazers = self.grazers(view);
        for cell in &view.food {
            let near = self.nearest_cell(&view.mine, cell.x, cell.y, None);
            if near.distance < 1.0 {
                continue;
            }
            let mut value = (FOOD_GAIN * mass_of(cell)) / (near.distance + FOOD_SOFT);
            if !grazers.is_empty() && self.grazed(&grazers, cell) {
                value *= GRAZE_DISCOUNT;
            }
            self.spread(gain, near.ux, near.uy, value);
        }
    }

    /// Smaller players on the move and the pellets ahead of them.
    pub fn grazers(&self, view: &View) -> Vec<Grazer> {
        let mut out: Vec<Grazer> = Vec::new();
        for entry in &view.prey {
            let speed = entry.vx.hypot(entry.vy);
            if speed <= 0.0 {
                continue;
            }
            out.push(Grazer {
                x: entry.x,
                y: entry.y,
                ux: entry.vx / speed,
                uy: entry.vy / speed,
                reach: entry.size + speed * GRAZE_LEAD,
            });
        }
        out
    }

    /// Whether a pellet is in front of something that will get there first.
    pub fn grazed(&self, grazers: &[Grazer], cell: &AposCell) -> bool {
        for grazer in grazers {
            let dx = cell.x - grazer.x;
            let dy = cell.y - grazer.y;
            if dx * grazer.ux + dy * grazer.uy <= 0.0 {
                continue;
            }
            if dx * dx + dy * dy < grazer.reach * grazer.reach {
                return true;
            }
        }
        false
    }

    /// Prey value per heading; sets `trapped` and `catch` on each prey entry.
    pub fn score_prey(&self, view: &mut View, prey_gain: &mut [f64; 64], world: &AposWorld) {
        let ours = self.our_speed(view);
        for i in 0..view.prey.len() {
            let mut entry = view.prey[i].clone();
            let near = self.nearest_cell(&view.mine, entry.x, entry.y, Some(entry.mass));
            if near.cell.is_none() || near.distance < 1.0 {
                continue;
            }
            entry.trapped = self.cornered(&entry, world)
                || (near.distance < PREY_REACH && self.trapped(view, &entry, &near, world));
            let caught = self.catchable(view, &entry, &near, ours);
            entry.catch = Some(caught);

            let mut value = (FOOD_GAIN * entry.mass * caught) / (near.distance + FOOD_SOFT);
            if let Some(near_cell) = near.cell.as_ref() {
                if near.distance < near_cell.size + SPLIT_REACH
                    && mass_of(near_cell) / 2.0 >= entry.grown * SPLIT_KILL_RATIO
                {
                    value *= 2.0;
                }
            }
            if entry.trapped {
                value *= 1.5;
            }
            if near.distance > PREY_REACH {
                value *= PREY_REACH / near.distance;
            }
            self.spread(prey_gain, near.ux, near.uy, value);
            view.prey[i] = entry;
        }
    }

    /// Whether a prey's ways out are shut by the map or by poppable viruses.
    pub fn trapped(&self, view: &View, entry: &Enemy, near: &Nearest, world: &AposWorld) -> bool {
        let pops = entry.mass > VIRUS_MASS * EAT_RATIO;
        let heading = near.uy.atan2(near.ux);
        let mut blocked: i32 = 0;
        for k in -TRAP_SPAN..=TRAP_SPAN {
            let angle = heading + k as f64 * TRAP_STEP;
            let dx = angle.cos();
            let dy = angle.sin();
            // The later steering definition of room_along overrides the
            // earlier one in JS; both are called through this single helper.
            if self.room_along(entry, dx, dy, world) < TRAP_RANGE {
                blocked += 1;
                continue;
            }
            if !pops {
                continue;
            }
            let end_x = entry.x + dx * TRAP_RANGE;
            let end_y = entry.y + dy * TRAP_RANGE;
            for virus in &view.viruses {
                let gap = distance_to_segment(virus.x, virus.y, entry.x, entry.y, end_x, end_y);
                if gap < virus.size {
                    blocked += 1;
                    break;
                }
            }
        }
        blocked >= TRAP_BLOCKED
    }

    /// How much of a prey's mass is catchable, given that it is quicker.
    pub fn catchable(&self, view: &View, entry: &Enemy, near: &Nearest, ours: f64) -> f64 {
        let away = entry.vx * near.ux + entry.vy * near.uy;
        if away <= 0.0 {
            return 1.0;
        }
        if entry.trapped {
            return 1.0;
        }
        if view.big_mass / 2.0 >= entry.grown * SPLIT_KILL_RATIO {
            let half = size_of(view.big_mass / 2.0);
            let reach = half + SPLIT_REACH * SPLIT_TRUST;
            if span(entry.x, entry.y, view.big.x, view.big.y) < reach {
                return 1.0;
            }
        }
        let Some(cell) = near.cell.as_ref() else {
            return PREY_FLEEING;
        };
        // No measured speed does not mean a certain catch: fall back to
        // the theoretical walking speed of the chasing cell.
        let measured = self.speed_of(cell.id);
        let chaser = if measured > 0.0 {
            measured
        } else {
            ours.max(walk_speed(cell.size))
        };
        if !(chaser > 0.0) || !chaser.is_finite() {
            return PREY_FLEEING;
        }
        (1.0 - away / chaser).clamp(PREY_FLEEING, 1.0)
    }

    /// Viruses as a risk to cells big enough to pop, or as cover/food.
    pub fn score_viruses(
        &self,
        view: &View,
        risk: &mut [f64; 64],
        gain: &mut [f64; 64],
        pressure: f64,
        world: &AposWorld,
    ) {
        let room = (MAX_CELLS as f64 - view.mine.len() as f64).max(0.0);
        let shelter = self.being_chased && self.shelters(view);
        let horizon = self.horizon(world);
        let breaks = view.big_mass > VIRUS_MASS * EAT_RATIO;
        for virus in &view.viruses {
            let near = self.nearest_cell(&view.mine, virus.x, virus.y, None);
            if near.distance < 1.0 {
                continue;
            }

            if breaks {
                if room == 0.0 {
                    let value =
                        (VIRUS_FOOD_GAIN * FOOD_GAIN * VIRUS_MASS) / (near.distance + FOOD_SOFT);
                    self.spread(gain, near.ux, near.uy, value);
                    continue;
                }
                let weight = VIRUS_WEIGHT * (room / MAX_CELLS as f64);
                let shot = self.loaded(view, virus);
                let calm = Thing {
                    x: virus.x,
                    y: virus.y,
                    size: virus.size,
                    vx: 0.0,
                    vy: 0.0,
                };
                for cell in &view.mine {
                    let mass = mass_of(cell);
                    if mass <= VIRUS_MASS * EAT_RATIO {
                        continue;
                    }
                    let radius = virus.size + cell.size + VIRUS_MARGIN;
                    let share = (weight * mass) / view.big_mass;
                    self.sweep(risk, cell, &calm, radius, VIRUS_BUFFER, share, horizon, 0.0);
                    let Some((shot_x, shot_y)) = shot else {
                        continue;
                    };
                    let rx = virus.x - cell.x;
                    let ry = virus.y - cell.y;
                    if rx * shot_x + ry * shot_y >= 0.0 {
                        continue;
                    }
                    if rx * rx + ry * ry > SHOT_REACH * SHOT_REACH {
                        continue;
                    }
                    let flying = Thing {
                        x: virus.x,
                        y: virus.y,
                        size: virus.size,
                        vx: shot_x,
                        vy: shot_y,
                    };
                    self.sweep_flight(
                        risk,
                        &flying,
                        rx,
                        ry,
                        radius,
                        VIRUS_BUFFER,
                        share * SHOT_WEIGHT,
                    );
                }
            } else if shelter {
                let value = (SHELTER_GAIN * pressure * FOOD_GAIN * VIRUS_MASS)
                    / (near.distance + FOOD_SOFT);
                self.spread(gain, near.ux, near.uy, value);
            }
        }
    }

    /// Direction a virus being fed by somebody else will fly, if any.
    pub fn loaded(&self, view: &View, virus: &AposCell) -> Option<(f64, f64)> {
        let mut fx = 0.0;
        let mut fy = 0.0;
        let mut feeder: Option<(f64, f64)> = None;
        for cell in &view.food {
            if !cell.ejected || cell.color == view.big.color {
                continue;
            }
            let gap = span(cell.x, cell.y, virus.x, virus.y) - virus.size;
            if gap > FEED_RANGE {
                continue;
            }
            fx += virus.x - cell.x;
            fy += virus.y - cell.y;
            for entry in &view.enemies {
                if entry.color != cell.color {
                    continue;
                }
                if span(entry.x, entry.y, virus.x, virus.y) > EJECT_REACH {
                    continue;
                }
                feeder = Some((entry.x, entry.y));
            }
        }
        if fx == 0.0 && fy == 0.0 {
            return None;
        }
        if let Some((ex, ey)) = feeder {
            fx = virus.x - ex;
            fy = virus.y - ey;
        }
        let raw_length = (fx * fx + fy * fy).sqrt();
        let length = if raw_length == 0.0 { 1.0 } else { raw_length };
        Some((fx / length, fy / length))
    }

    /// Whether anything in the threat list is big enough to pop on a virus.
    pub fn shelters(&self, view: &View) -> bool {
        for threat in &view.threats {
            if threat.mass > VIRUS_MASS * EAT_RATIO {
                return true;
            }
        }
        false
    }

    /// How much room each heading leaves before the map runs out.
    pub fn score_walls(&self, view: &View, risk: &mut [f64; 64], pressure: f64, world: &AposWorld) {
        let Some(rect) = world.map_bounds() else {
            return;
        };
        let (min_x, min_y, max_x, max_y) = (rect.minX, rect.minY, rect.maxX, rect.maxY);
        if ![min_x, min_y, max_x, max_y].iter().all(|v| v.is_finite()) {
            return;
        }
        let widen = 1.0 + pressure * WALL_PRESSURE;
        let lookahead = WALL_LOOKAHEAD * widen;

        for cell in &view.mine {
            let inset = cell.size;
            let left = min_x + inset - cell.x;
            let right = max_x - inset - cell.x;
            let top = min_y + inset - cell.y;
            let bottom = max_y - inset - cell.y;
            for i in 0..DIRECTIONS {
                let dx = DIR_X[i];
                let dy = DIR_Y[i];
                let mut exit = f64::INFINITY;
                if dx > 0.0 {
                    exit = right / dx;
                } else if dx < 0.0 {
                    exit = left / dx;
                }
                if dy > 0.0 {
                    exit = exit.min(bottom / dy);
                } else if dy < 0.0 {
                    exit = exit.min(top / dy);
                }
                if exit >= lookahead {
                    continue;
                }
                if exit < 0.0 {
                    exit = 0.0;
                }
                let crowding = 1.0 - exit / lookahead;
                risk[i] += WALL_WEIGHT * crowding * crowding;
            }

            let near = (WALL_NEAR + cell.size / 2.0) * widen;
            self.push_wall(risk, cell.x - min_x, -1.0, 0.0, near);
            self.push_wall(risk, max_x - cell.x, 1.0, 0.0, near);
            self.push_wall(risk, cell.y - min_y, 0.0, -1.0, near);
            self.push_wall(risk, max_y - cell.y, 0.0, 1.0, near);
        }
    }

    /// How boxed in each heading would leave us while a threat is near.
    pub fn score_escape(&mut self, view: &View, gain: &mut [f64; 64], world: &AposWorld) {
        self.menace = 0.0;
        let Some(rect) = world.map_bounds() else {
            return;
        };
        let (min_x, min_y, max_x, max_y) = (rect.minX, rect.minY, rect.maxX, rect.maxY);
        if ![min_x, min_y, max_x, max_y].iter().all(|v| v.is_finite()) {
            return;
        }

        let mut menace = 0.0f64;
        for threat in &view.threats {
            for cell in &view.mine {
                let mass = mass_of(cell);
                if self.grown_for(threat, cell) < mass * THREAT_RATIO {
                    continue;
                }
                if self.covered(view, cell, threat) {
                    continue;
                }
                let gap = span(threat.x, threat.y, cell.x, cell.y) - threat.size - cell.size;
                let near = clamp01(1.0 - gap / MENACE_RANGE);
                if near > menace {
                    menace = near;
                }
            }
        }
        self.menace = menace;
        if menace <= 0.0 {
            return;
        }

        let at_x = view.centre_x;
        let at_y = view.centre_y;
        let mut here = at_x - min_x;
        if max_x - at_x < here {
            here = max_x - at_x;
        }
        if at_y - min_y < here {
            here = at_y - min_y;
        }
        if max_y - at_y < here {
            here = max_y - at_y;
        }
        let boxed = clamp01(1.0 - here / ESCAPE_BOX);
        if boxed <= 0.0 {
            return;
        }
        let weight = ESCAPE_GAIN * menace * boxed;
        for i in 0..DIRECTIONS {
            let x = at_x + DIR_X[i] * ESCAPE_REACH;
            let y = at_y + DIR_Y[i] * ESCAPE_REACH;
            let mut room = x - min_x;
            if max_x - x < room {
                room = max_x - x;
            }
            if y - min_y < room {
                room = y - min_y;
            }
            if max_y - y < room {
                room = max_y - y;
            }
            if room < 0.0 {
                room = 0.0;
            } else if room > ESCAPE_REACH {
                room = ESCAPE_REACH;
            }
            gain[i] += (weight * room) / ESCAPE_REACH;
        }
    }

    /// Room to go to when there is nothing on screen worth eating.
    pub fn score_open(&mut self, view: &View, gain: &mut [f64; 64], world: &AposWorld) {
        self.repositioning = false;
        if !view.food.is_empty() || !view.prey.is_empty() {
            return;
        }
        let Some(rect) = world.map_bounds() else {
            return;
        };
        let (min_x, min_y, max_x, max_y) = (rect.minX, rect.minY, rect.maxX, rect.maxY);
        if ![min_x, min_y, max_x, max_y].iter().all(|v| v.is_finite()) {
            return;
        }
        self.repositioning = true;
        let cell = &view.big;
        for i in 0..DIRECTIONS {
            let x = cell.x + DIR_X[i] * ROAM_RANGE;
            let y = cell.y + DIR_Y[i] * ROAM_RANGE;
            let mut room = x - min_x;
            if max_x - x < room {
                room = max_x - x;
            }
            if y - min_y < room {
                room = y - min_y;
            }
            if max_y - y < room {
                room = max_y - y;
            }
            if room < 0.0 {
                room = 0.0;
            } else if room > ROAM_RANGE {
                room = ROAM_RANGE;
            }
            gain[i] += (ROAM_GAIN * room) / ROAM_RANGE;
        }
    }

    /// One wall shoving on the headings that point into it.
    pub fn push_wall(&self, risk: &mut [f64; 64], gap: f64, ux: f64, uy: f64, near: f64) {
        if gap >= near {
            return;
        }
        let crowding = if gap > 0.0 { 1.0 - gap / near } else { 1.0 };
        let weight = WALL_SHOVE * crowding * crowding;
        for i in 0..DIRECTIONS {
            let dot = DIR_X[i] * ux + DIR_Y[i] * uy;
            if dot > 0.0 {
                risk[i] += weight * dot * dot;
            }
        }
    }

    /// Whether a cell has run out of room to keep running.
    pub fn cornered(&self, entry: &Enemy, world: &AposWorld) -> bool {
        let Some(rect) = world.map_bounds() else {
            return false;
        };
        let (min_x, max_x, min_y, max_y) = (rect.minX, rect.maxX, rect.minY, rect.maxY);
        if !min_x.is_finite() || !max_x.is_finite() {
            return false;
        }
        let margin = entry.size + 300.0;
        entry.x - min_x < margin
            || max_x - entry.x < margin
            || entry.y - min_y < margin
            || max_y - entry.y < margin
    }

    /// The closest eligible cell of ours to a point, and which way it lies.
    pub fn nearest_cell(
        &self,
        mine: &[AposCell],
        x: f64,
        y: f64,
        prey_mass: Option<f64>,
    ) -> Nearest {
        let mut chosen: Option<&AposCell> = None;
        let mut best = f64::INFINITY;
        for own in mine {
            if let Some(prey_mass) = prey_mass {
                if mass_of(own) < prey_mass * PREY_RATIO {
                    continue;
                }
            }
            let dx = x - own.x;
            let dy = y - own.y;
            let distance = dx * dx + dy * dy;
            if distance < best {
                best = distance;
                chosen = Some(own);
            }
        }
        let Some(cell) = chosen else {
            return Nearest {
                cell: None,
                distance: f64::INFINITY,
                ux: 0.0,
                uy: 0.0,
            };
        };
        // Report the true distance, including zero, so callers that skip
        // centre targets (distance < 1) actually skip them instead of
        // inventing an eastward direction from a zero vector.
        let distance = best.sqrt();
        let (ux, uy) = if distance > 0.0 {
            ((x - cell.x) / distance, (y - cell.y) / distance)
        } else {
            (0.0, 0.0)
        };
        Nearest {
            cell: Some(cell.clone()),
            distance,
            ux,
            uy,
        }
    }

    /// Add a value to the headings around one, falling off with the angle.
    pub fn spread(&self, field: &mut [f64; 64], ux: f64, uy: f64, value: f64) {
        if (ux == 0.0 && uy == 0.0) || !value.is_finite() {
            return;
        }
        let bin = js_round(uy.atan2(ux) / DIR_STEP) as i64;
        for j in -FOOD_CONE..=FOOD_CONE {
            let index = (bin + j as i64 + DIRECTIONS as i64).rem_euclid(DIRECTIONS as i64) as usize;
            let k = if j < 0 { -j } else { j } as usize;
            field[index] += value * FOOD_KERNEL[k];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(id: u32, x: f64, y: f64, size: f64) -> AposCell {
        AposCell {
            id,
            x,
            y,
            size,
            ..AposCell::default()
        }
    }

    fn enemy(id: u32, x: f64, y: f64, size: f64, color: u32) -> Enemy {
        Enemy {
            id: Some(id),
            has_cell: true,
            x,
            y,
            size,
            mass: size * size / 100.0,
            grown: size * size / 100.0,
            color,
            ..Enemy::default()
        }
    }

    #[test]
    fn merge_threats_makes_one_component_threat_with_weighted_centre() {
        let bot = AposBot::new();
        // Three mutually overlapping same-colour cells: previously three
        // pairwise synthetic threats, now exactly one.
        let enemies = vec![
            enemy(1, 0.0, 0.0, 100.0, 7),
            enemy(2, 100.0, 0.0, 100.0, 7),
            enemy(3, 50.0, 80.0, 50.0, 7),
            enemy(4, 5000.0, 0.0, 100.0, 7),
        ];
        let mut threats = Vec::new();
        bot.merge_threats(&mut threats, &enemies, 10.0, &[]);
        assert_eq!(threats.len(), 1);
        let merged = &threats[0];
        assert!((merged.mass - 225.0).abs() < 1e-9);
        // Mass-weighted centre: (0*100 + 100*100 + 50*25) / 225.
        assert!((merged.x - 11250.0 / 225.0).abs() < 1e-9);
        assert!((merged.y - 2000.0 / 225.0).abs() < 1e-9);
        assert_eq!(merged.absorbed, vec![1, 2, 3]);
        assert_eq!(merged.color, 7);
    }

    #[test]
    fn sweep_at_coincident_centre_is_finite_and_uniform() {
        let bot = AposBot::new();
        let mut risk = [0.0; 64];
        let thing = Thing {
            x: 10.0,
            y: 10.0,
            size: 50.0,
            vx: 0.0,
            vy: 0.0,
        };
        bot.sweep(
            &mut risk,
            &cell(1, 10.0, 10.0, 50.0),
            &thing,
            100.0,
            250.0,
            5.0,
            1000.0,
            0.0,
        );
        assert!(risk.iter().all(|v| v.is_finite() && *v == 5.0));
    }

    #[test]
    fn nearest_cell_reports_true_zero_distance() {
        let bot = AposBot::new();
        let mine = vec![cell(1, 5.0, 5.0, 50.0)];
        let near = bot.nearest_cell(&mine, 5.0, 5.0, None);
        assert_eq!(near.distance, 0.0);
        assert_eq!((near.ux, near.uy), (0.0, 0.0));
        let mut gain = [0.0; 64];
        bot.spread(&mut gain, near.ux, near.uy, 100.0);
        assert!(gain.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn bait_discount_does_not_lower_raw_contact() {
        let mut bot = AposBot::new();
        bot.bait_id = Some(2);
        let ours = cell(1, 0.0, 0.0, 100.0);
        let mut threat = enemy(2, 150.0, 0.0, 150.0, 3);
        threat.grown = 225.0;
        let view = View {
            mine: vec![ours.clone()],
            big: ours.clone(),
            big_mass: mass_of(&ours),
            small: ours,
            small_mass: 100.0,
            threats: vec![threat],
            ..View::default()
        };
        let world = AposWorld::default();
        let mut risk = [0.0; 64];
        let pressure = bot.score_threats(&view, &mut risk, &world);
        // Contact is undiscounted and high; pressure carries the bait
        // discount and is far lower.
        assert!(bot.raw_contact > 0.5, "raw contact {}", bot.raw_contact);
        assert_eq!(bot.contact, bot.raw_contact);
        assert!(pressure < bot.raw_contact * 0.5, "pressure {pressure}");
        assert_eq!(bot.discounted_pressure, pressure);
    }

    #[test]
    fn foresee_counts_prey_and_pellets_once_and_needs_a_linked_feeder() {
        let bot = AposBot::new();
        // Two big enemies can both eat the small one; only the closest
        // counts it. Pellets near the first enemy have a colour no enemy
        // owns, so no feeder mass is invented.
        let mut enemies = vec![
            enemy(1, 0.0, 0.0, 200.0, 1),
            enemy(2, 300.0, 0.0, 200.0, 2),
            enemy(3, 150.0, 0.0, 50.0, 3),
        ];
        let mut pellet = cell(9, 100.0, 0.0, 60.0);
        pellet.ejected = true;
        pellet.color = 99;
        bot.foresee(&mut enemies, &[pellet]);
        let counted: f64 = enemies.iter().map(|e| e.potential).sum();
        // Prey mass 25 counted once plus pellet mass 36 counted once.
        assert!((counted - 61.0).abs() < 1e-9, "counted {counted}");
    }

    #[test]
    fn motion_rejects_teleports_and_caps_speed() {
        let mut bot = AposBot::new();
        let mut view = View {
            enemies: vec![enemy(1, 0.0, 0.0, 50.0, 1)],
            ..View::default()
        };
        bot.track_motion(&mut view, 1000.0);
        view.enemies[0].x = 100_000.0;
        bot.track_motion(&mut view, 1016.0);
        assert_eq!((view.enemies[0].vx, view.enemies[0].vy), (0.0, 0.0));
        // A plausible move after the jump is tracked from the new spot.
        view.enemies[0].x = 100_008.0;
        bot.track_motion(&mut view, 1032.0);
        assert!(view.enemies[0].vx > 0.0 && view.enemies[0].vx <= 3.0);
    }
}
