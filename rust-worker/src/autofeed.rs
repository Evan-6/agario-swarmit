//! Feeding decisions for a named player in this Bot's current view.
//!
//! Identity limitation: the target is matched by nickname only, because
//! the protocol view carries no verifiable player identity. Any player
//! using the same nickname can match. Mitigations here are nearest-match
//! selection, a maximum target distance, and a stability confirmation
//! when several same-name cells are visible at once. They reduce, but do
//! not eliminate, same-name impersonation.

use crate::apos::{EAT_RATIO, EJECT_COST};
use crate::apos_world::{AposCell, AposWorld};
use crate::policy::{self, Inputs, Point, Profile};
use crate::world::{Cell, Rect};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub const ENCOUNTER_RESERVE_MASS: f64 = 60.0;
const MIN_EJECT_GAP: f64 = 20.0;
const EJECT_INTERVAL_MS: u64 = policy::EJECT_INTERVAL_MS as u64;
const MAX_BURST_SHOTS: u8 = 4;
const MAX_VELOCITY_AGE_MS: u64 = 250;
const MAX_WORLD_AGE_MS: u64 = 500;
const MAX_FUTURE_SKEW_MS: u64 = 100;
const ESTIMATED_MASS_TTL_MS: u64 = 1000;
const MAX_TARGET_DISTANCE: f64 = 2500.0;
const AMBIGUOUS_CONFIRM_MS: u64 = 300;

pub type SharedFeedSettings = Arc<Mutex<FeedSettings>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeedMode {
    EncounterEject,
    EncounterRam,
}

impl FeedMode {
    pub fn role(self) -> &'static str {
        match self {
            Self::EncounterEject => "encounter",
            Self::EncounterRam => "encounter_ram",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FeedSettings {
    pub mode: FeedMode,
    pub enabled: bool,
    pub target: String,
    pub revision: u64,
}

impl FeedSettings {
    pub fn dashboard_default() -> Self {
        Self {
            mode: FeedMode::EncounterEject,
            enabled: true,
            target: "agar-bot-swarm".into(),
            revision: 0,
        }
    }
}

fn lock_settings(shared: &SharedFeedSettings) -> MutexGuard<'_, FeedSettings> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn settings(shared: &SharedFeedSettings) -> FeedSettings {
    lock_settings(shared).clone()
}

pub fn set_feed_mode(
    shared: &SharedFeedSettings,
    mode: FeedMode,
    enabled: Option<bool>,
    target: Option<String>,
) -> Result<FeedSettings, &'static str> {
    let mut settings = lock_settings(shared);
    let enabled = enabled.unwrap_or(settings.enabled);
    let target = target.unwrap_or_else(|| settings.target.clone());
    if enabled && target.trim().is_empty() {
        return Err("Enter a target nickname");
    }
    if settings.mode != mode || settings.enabled != enabled || settings.target != target {
        *settings = FeedSettings {
            mode,
            enabled,
            target,
            revision: settings.revision + 1,
        };
    }
    Ok(settings.clone())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct VelocitySample {
    pub x: f64,
    pub y: f64,
    pub at: u64,
    pub vx: f64,
    pub vy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FeedCommand {
    Move(f64, f64),
    Eject { aim: Option<(f64, f64)> },
    Hold,
}

pub struct FeedTick {
    pub command: FeedCommand,
    pub phase: &'static str,
}

#[derive(Debug)]
struct Burst {
    target_id: u32,
    aim: (f64, f64),
    shots_left: u8,
    /// Mass before the pending shot, used to seed the estimate only once
    /// the shot is confirmed sent.
    base_mass: f64,
    confirmed_shots: u8,
}

#[derive(Default, Debug)]
pub struct EncounterFeeding {
    burst: Option<Burst>,
    last_shot_at: Option<u64>,
    estimated_mass: Option<f64>,
    estimated_at: Option<u64>,
    /// Same-name candidate awaiting stability confirmation: (id, since).
    ambiguous_candidate: Option<(u32, u64)>,
}

impl EncounterFeeding {
    pub fn reset_approach(&mut self) {
        // Cancelling a burst whose first shot was never confirmed must not
        // leave a stale mass estimate behind.
        if let Some(burst) = &self.burst {
            if burst.confirmed_shots == 0 {
                self.estimated_mass = None;
                self.estimated_at = None;
            }
        }
        self.burst = None;
    }

    pub fn shot_sent(&mut self, now: u64) {
        if let Some(burst) = &mut self.burst {
            burst.shots_left = burst.shots_left.saturating_sub(1);
            burst.confirmed_shots = burst.confirmed_shots.saturating_add(1);
            self.last_shot_at = Some(now);
            // The estimate exists only after a confirmed shot, seeded from
            // the pre-shot mass and then decremented per confirmed shot.
            let current = self.estimated_mass.unwrap_or(burst.base_mass);
            self.estimated_mass = Some((current - EJECT_COST).max(0.0));
            self.estimated_at = Some(now);
        }
    }

    pub fn tick(
        &mut self,
        settings: &FeedSettings,
        world: &AposWorld,
        velocities: &HashMap<u32, VelocitySample>,
        now: u64,
    ) -> Option<FeedTick> {
        let view = world.server_view.or_else(|| world.map_bounds());
        // A future timestamp is not fresh data: reject it instead of
        // letting saturating_sub report an age of zero.
        if !world.last_update.is_finite()
            || world.last_update > now as f64 + MAX_FUTURE_SKEW_MS as f64
        {
            self.reset_approach();
            return None;
        }
        let world_at = world.last_update as u64;
        let me = world
            .owned_ids
            .iter()
            .filter_map(|id| world.cells.get(id))
            .max_by(|a, b| {
                a.to_size
                    .total_cmp(&b.to_size)
                    .then_with(|| b.id.cmp(&a.id))
            });
        let Some(me) = me.filter(|me| {
            settings.enabled
                && now.saturating_sub(world_at) <= MAX_WORLD_AGE_MS
                && me.update_time <= now as f64 + MAX_FUTURE_SKEW_MS as f64
        }) else {
            self.reset_approach();
            return None;
        };
        // The mass estimate expires on its own clock, whether or not a
        // later shot or world update ever arrives.
        if self
            .estimated_at
            .is_some_and(|at| now.saturating_sub(at) > ESTIMATED_MASS_TTL_MS)
        {
            self.estimated_mass = None;
            self.estimated_at = None;
        }
        let ram = settings.mode == FeedMode::EncounterRam;
        let reported_mass = me.size.min(me.to_size).powi(2) / 100.0;
        let cooling_down = self
            .last_shot_at
            .is_some_and(|shot| now.saturating_sub(shot) < EJECT_INTERVAL_MS);
        if self.last_shot_at.is_some_and(|shot| {
            me.update_time as u64 > shot
                && (now.saturating_sub(shot) >= MAX_VELOCITY_AGE_MS
                    || self
                        .estimated_mass
                        .is_some_and(|mass| reported_mass <= mass + 1.0))
        }) {
            self.estimated_mass = None;
            self.estimated_at = None;
        }
        let mass = self
            .estimated_mass
            .map_or(reported_mass, |mass| mass.min(reported_mass));
        if !ram && world.owned_ids.len() != 1 {
            self.reset_approach();
            return None;
        }
        let can_be_eaten = |target: &AposCell| target.to_size >= me.to_size * EAT_RATIO.sqrt();
        let matches_target = |cell: &AposCell| {
            !world.owned_ids.contains(&cell.id)
                && !cell.virus
                && !cell.ejected
                && !cell.food
                && cell.name == settings.target
        };
        let distance_to = |cell: &AposCell| (cell.to_x - me.to_x).hypot(cell.to_y - me.to_y);
        let matches: Vec<&AposCell> = world
            .cells
            .values()
            .filter(|cell| matches_target(cell) && distance_to(cell) <= MAX_TARGET_DISTANCE)
            .collect();
        // Nearest same-name cell wins in both modes. In particular ram no
        // longer crosses the map to a far edible namesake while a nearer
        // one is present.
        let closest = matches.iter().copied().min_by(|a, b| {
            distance_to(a)
                .total_cmp(&distance_to(b))
                .then_with(|| a.id.cmp(&b.id))
        });
        let in_burst = self.burst.is_some();
        let target = if let Some(burst) = &self.burst {
            world
                .cells
                .get(&burst.target_id)
                .filter(|cell| matches_target(cell) && distance_to(cell) <= MAX_TARGET_DISTANCE)
        } else {
            closest
        };
        let Some(target) = target else {
            self.ambiguous_candidate = None;
            self.reset_approach();
            return None;
        };
        // With several same-name cells visible, require the nearest one to
        // stay the nearest for a short confirmation window before feeding
        // or ramming it. A single match needs no confirmation.
        if !in_burst && matches.len() > 1 {
            match self.ambiguous_candidate {
                Some((id, since)) if id == target.id => {
                    if now.saturating_sub(since) < AMBIGUOUS_CONFIRM_MS {
                        return Some(FeedTick {
                            command: FeedCommand::Hold,
                            phase: "confirm_target",
                        });
                    }
                }
                _ => {
                    self.ambiguous_candidate = Some((target.id, now));
                    return Some(FeedTick {
                        command: FeedCommand::Hold,
                        phase: "confirm_target",
                    });
                }
            }
        } else if matches.len() <= 1 {
            self.ambiguous_candidate = None;
        }
        let me_cell = positioned_cell(me, velocities, now);
        if ram {
            self.reset_approach();
            return Some(ram_tick(&me_cell, target, view, can_be_eaten(target)));
        }

        let gap =
            (target.to_x - me.to_x).hypot(target.to_y - me.to_y) - me.to_size - target.to_size;
        if self.burst.is_some() {
            if (MIN_EJECT_GAP / 2.0..=policy::MAX_EJECT_GAP + 60.0).contains(&gap) {
                if cooling_down {
                    return Some(FeedTick {
                        command: FeedCommand::Hold,
                        phase: "burst",
                    });
                }
                let shots_left = self.burst.as_ref().map_or(0, |burst| burst.shots_left);
                if shots_left > 0 && mass >= ENCOUNTER_RESERVE_MASS + EJECT_COST {
                    // Revalidate every shot, not only the first: gap,
                    // predicted gap, intercept, direction and evading state
                    // are all rechecked, and each eject carries a fresh
                    // explicit aim instead of relying on the pointer
                    // staying where the first shot left it.
                    let action =
                        self.evaluate_policy(world, velocities, &me_cell, target, view, now);
                    let action_gap = action.edge_gap.unwrap_or(f64::INFINITY);
                    let predicted = action.predicted_gap.unwrap_or(f64::INFINITY);
                    if action.evading
                        || action_gap < MIN_EJECT_GAP
                        || predicted < MIN_EJECT_GAP
                        || action_gap > policy::MAX_EJECT_GAP
                        || predicted > policy::MAX_EJECT_GAP + 60.0
                        || action.intercept.is_none()
                    {
                        self.reset_approach();
                        return Some(FeedTick {
                            command: movement(action.movement_aim),
                            phase: if action.evading { "evade" } else { "approach" },
                        });
                    }
                    let aim = action
                        .eject_aim
                        .map(|aim| (aim.x, aim.y))
                        .unwrap_or((target.to_x, target.to_y));
                    if let Some(burst) = &mut self.burst {
                        burst.aim = aim;
                    }
                    return Some(FeedTick {
                        command: FeedCommand::Eject { aim: Some(aim) },
                        phase: "burst",
                    });
                }
            }
            self.reset_approach();
        }
        if mass < ENCOUNTER_RESERVE_MASS + EJECT_COST {
            return None;
        }
        self.prepare_burst(world, velocities, me, &me_cell, target, view, now, mass)
    }

    fn evaluate_policy(
        &self,
        world: &AposWorld,
        velocities: &HashMap<u32, VelocitySample>,
        me_cell: &Cell,
        target: &AposCell,
        view: Option<Rect>,
        now: u64,
    ) -> policy::Action {
        let target_cell = positioned_cell(target, velocities, now);
        let cells = world
            .cells
            .values()
            .filter(|cell| {
                !cell.food
                    && !cell.ejected
                    && (cell.to_x - me_cell.x).hypot(cell.to_y - me_cell.y) <= 4_000.0
            })
            .map(|cell| (cell.id, positioned_cell(cell, velocities, now)))
            .collect();
        policy::decide_autofeed(&Inputs {
            now: now as f64,
            me: me_cell,
            view,
            main_cells: &[target_cell],
            goal_mass: 0.0,
            last_eject_at: self
                .last_shot_at
                .map_or(now as f64 - 1_000.0, |at| at as f64),
            last_split_at: now as f64 - 1_000.0,
            committed: false,
            cells: &cells,
            map: world.map_bounds(),
            reserved: &[],
            eject_allowed: true,
            team_role: Some("deliver"),
            locked_target: None,
            profile: Profile::Balanced3,
        })
    }

    fn prepare_burst(
        &mut self,
        world: &AposWorld,
        velocities: &HashMap<u32, VelocitySample>,
        me: &AposCell,
        me_cell: &Cell,
        target: &AposCell,
        view: Option<Rect>,
        now: u64,
        mass: f64,
    ) -> Option<FeedTick> {
        let action = self.evaluate_policy(world, velocities, me_cell, target, view, now);
        let gap = action.edge_gap.unwrap_or(f64::INFINITY);
        let predicted = action.predicted_gap.unwrap_or(f64::INFINITY);
        if gap < MIN_EJECT_GAP || predicted < MIN_EJECT_GAP {
            return Some(FeedTick {
                command: back_away(me_cell, target, view, MIN_EJECT_GAP.max(gap + 20.0)),
                phase: "backoff",
            });
        }
        if action.evading
            || gap > policy::MAX_EJECT_GAP
            || predicted > policy::MAX_EJECT_GAP + 60.0
            || action.intercept.is_none()
        {
            return Some(FeedTick {
                command: movement(action.movement_aim),
                phase: if action.evading { "evade" } else { "approach" },
            });
        }
        let pos_at = me.update_time as u64;
        let refreshed_mass = self.last_shot_at.is_none_or(|shot| pos_at > shot);
        if refreshed_mass && action.eject {
            let aim = action.eject_aim?;
            let aim = (aim.x, aim.y);
            let shots_left =
                (((mass - ENCOUNTER_RESERVE_MASS) / EJECT_COST) as u8).min(MAX_BURST_SHOTS);
            // No mass estimate yet: it is created by shot_sent, so a shot
            // that never goes out cannot cap later mass readings.
            self.burst = Some(Burst {
                target_id: target.id,
                aim,
                shots_left,
                base_mass: mass,
                confirmed_shots: 0,
            });
            return Some(FeedTick {
                command: FeedCommand::Eject { aim: Some(aim) },
                phase: "burst",
            });
        }
        Some(FeedTick {
            command: FeedCommand::Hold,
            phase: "aiming",
        })
    }
}

fn positioned_cell(cell: &AposCell, velocities: &HashMap<u32, VelocitySample>, now: u64) -> Cell {
    let sample = velocities
        .get(&cell.id)
        .copied()
        .filter(|sample| {
            sample.at <= now.saturating_add(MAX_FUTURE_SKEW_MS)
                && now.saturating_sub(sample.at) <= MAX_VELOCITY_AGE_MS
        })
        .unwrap_or_default();
    Cell {
        id: cell.id,
        x: cell.to_x,
        y: cell.to_y,
        size: cell.to_size,
        vx: sample.vx,
        vy: sample.vy,
        seen_at: now,
        is_virus: cell.virus,
        is_ejected: cell.ejected,
        is_food: cell.food,
        ..Cell::default()
    }
}

fn movement(aim: policy::Aim) -> FeedCommand {
    if aim.has_view {
        FeedCommand::Move(aim.x, aim.y)
    } else {
        FeedCommand::Hold
    }
}

fn back_away(me: &Cell, target: &AposCell, view: Option<Rect>, gap: f64) -> FeedCommand {
    let (dx, dy) = (me.x - target.to_x, me.y - target.to_y);
    let distance = dx.hypot(dy);
    let range = me.size + target.to_size + gap;
    let (x, y) = if distance > 0.0 {
        (
            target.to_x + dx / distance * range,
            target.to_y + dy / distance * range,
        )
    } else {
        (target.to_x + range, target.to_y)
    };
    movement(policy::aim_inside_view(me, Point { x, y }, view))
}

fn ram_tick(me: &Cell, target: &AposCell, view: Option<Rect>, edible: bool) -> FeedTick {
    if edible {
        FeedTick {
            command: movement(policy::aim_inside_view(
                me,
                Point {
                    x: target.to_x,
                    y: target.to_y,
                },
                view,
            )),
            phase: "ram",
        }
    } else {
        FeedTick {
            command: back_away(me, target, view, 20.0),
            phase: "ram_wait_size",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Decoded, WireCell};

    fn scene(own_size: f64, receiver_size: f64) -> AposWorld {
        let mut world = AposWorld::new();
        world.apply(
            &Decoded::Border {
                min_x: -1000.0,
                min_y: -1000.0,
                max_x: 1000.0,
                max_y: 1000.0,
                game_mode: None,
                server_name: String::new(),
            },
            1000.0,
        );
        world.apply(&Decoded::AddOwnedCell(1), 1000.0);
        world.apply_update(
            &[],
            &[
                WireCell {
                    id: 1,
                    size: own_size,
                    ..WireCell::default()
                },
                WireCell {
                    id: 2,
                    x: 300.0,
                    size: receiver_size,
                    name: "agar-bot-swarm".into(),
                    ..WireCell::default()
                },
            ],
            &[],
            1000.0,
        );
        world
    }

    #[test]
    fn burst_starts_while_moving_aims_once_and_respects_the_mass_budget() {
        let mut world = scene(120.0, 100.0);
        let velocities = HashMap::from([(
            1,
            VelocitySample {
                at: 1000,
                vx: 40.0,
                ..Default::default()
            },
        )]);
        let settings = FeedSettings::dashboard_default();
        let mut feed = EncounterFeeding::default();
        let first = feed.tick(&settings, &world, &velocities, 1000).unwrap();
        assert_eq!(
            first.command,
            FeedCommand::Eject {
                aim: Some((300.0, 0.0))
            }
        );
        feed.shot_sent(1000);

        for time in [1100, 1200, 1300] {
            let waiting = feed
                .tick(&settings, &world, &velocities, time - 50)
                .unwrap();
            assert_eq!(waiting.command, FeedCommand::Hold);
            // Each burst shot is revalidated and carries a fresh aim.
            world.cells.get_mut(&2).unwrap().to_y += 5.0;
            world.last_update = time as f64;
            let shot = feed.tick(&settings, &world, &velocities, time).unwrap();
            assert!(
                matches!(shot.command, FeedCommand::Eject { aim: Some(_) }),
                "{:?}",
                shot.command
            );
            feed.shot_sent(time);
        }
        assert_eq!(feed.estimated_mass, Some(72.0));
        assert_eq!(
            feed.tick(&settings, &world, &velocities, 1350)
                .unwrap()
                .command,
            FeedCommand::Hold
        );
        assert!(feed.tick(&settings, &world, &velocities, 1400).is_none());
    }

    #[test]
    fn burst_waits_for_range_and_cancels_when_the_target_disappears() {
        let mut world = scene(100.0, 110.0);
        let mut feed = EncounterFeeding::default();
        let settings = FeedSettings::dashboard_default();
        let velocities = HashMap::from([(
            1,
            VelocitySample {
                at: 1000,
                vx: 40.0,
                ..Default::default()
            },
        )]);
        world.cells.get_mut(&2).unwrap().to_x = 700.0;
        let approaching = feed.tick(&settings, &world, &velocities, 1000).unwrap();
        assert_eq!(approaching.phase, "approach");
        world.cells.get_mut(&2).unwrap().to_x = 250.0;
        world.last_update = 1010.0;
        assert!(matches!(
            feed.tick(&settings, &world, &velocities, 1010)
                .unwrap()
                .command,
            FeedCommand::Eject { .. }
        ));
        feed.shot_sent(1010);
        world.cells.remove(&2);
        assert!(world.memory_cells.contains_key(&2));
        assert!(feed.tick(&settings, &world, &velocities, 1110).is_none());
        assert!(feed.burst.is_none());
    }

    #[test]
    fn ram_only_follows_a_visible_match_and_uses_no_growth_threshold() {
        let mut world = scene(32.0, 70.0);
        let settings = FeedSettings {
            mode: FeedMode::EncounterRam,
            ..FeedSettings::dashboard_default()
        };
        let mut feed = EncounterFeeding::default();
        let velocities = HashMap::new();
        assert_eq!(
            feed.tick(&settings, &world, &velocities, 1000)
                .unwrap()
                .command,
            FeedCommand::Move(300.0, 0.0)
        );
        assert!(feed.tick(&settings, &world, &velocities, 1501).is_none());
        world.cells.get_mut(&2).unwrap().to_size = 20.0;
        assert_eq!(
            feed.tick(&settings, &world, &velocities, 1000)
                .unwrap()
                .phase,
            "ram_wait_size"
        );
        world.cells.get_mut(&2).unwrap().name = "agar-bot-swarm2".into();
        assert!(feed.tick(&settings, &world, &velocities, 1000).is_none());
    }

    #[test]
    fn failed_first_shot_does_not_cap_mass_forever() {
        let mut world = scene(120.0, 100.0);
        let velocities = HashMap::from([(
            1,
            VelocitySample {
                at: 1000,
                vx: 40.0,
                ..Default::default()
            },
        )]);
        let settings = FeedSettings::dashboard_default();
        let mut feed = EncounterFeeding::default();
        let first = feed.tick(&settings, &world, &velocities, 1000).unwrap();
        assert!(matches!(first.command, FeedCommand::Eject { .. }));
        // No estimate exists until the shot is confirmed sent.
        assert_eq!(feed.estimated_mass, None);
        // The shot fails and the target disappears: burst cancels cleanly.
        world.cells.remove(&2);
        world.last_update = 1100.0;
        assert!(feed.tick(&settings, &world, &velocities, 1100).is_none());
        assert_eq!(feed.estimated_mass, None);
        assert!(feed.burst.is_none());
    }

    #[test]
    fn estimated_mass_expires_without_a_later_shot() {
        let world = scene(120.0, 100.0);
        let velocities = HashMap::from([(
            1,
            VelocitySample {
                at: 1000,
                vx: 40.0,
                ..Default::default()
            },
        )]);
        let settings = FeedSettings::dashboard_default();
        let mut feed = EncounterFeeding::default();
        feed.tick(&settings, &world, &velocities, 1000).unwrap();
        feed.shot_sent(1000);
        assert_eq!(feed.estimated_mass, Some(126.0));
        let mut world = world;
        world.last_update = 2100.0;
        // Keep the owned cell timestamp in step so only the estimate TTL
        // is being exercised.
        if let Some(me) = world.cells.get_mut(&1) {
            me.update_time = 2100.0;
        }
        let _ = feed.tick(&settings, &world, &velocities, 2100);
        assert_eq!(feed.estimated_mass, None);
    }

    #[test]
    fn same_name_targets_pick_nearest_and_require_confirmation() {
        // Ram: a near namesake that cannot eat us wins over a far edible
        // namesake, after the ambiguity confirmation window.
        let mut world = scene(32.0, 20.0);
        world.apply_update(
            &[],
            &[WireCell {
                id: 3,
                x: 900.0,
                size: 100.0,
                name: "agar-bot-swarm".into(),
                ..WireCell::default()
            }],
            &[],
            1000.0,
        );
        let settings = FeedSettings {
            mode: FeedMode::EncounterRam,
            ..FeedSettings::dashboard_default()
        };
        let mut feed = EncounterFeeding::default();
        let velocities = HashMap::new();
        assert_eq!(
            feed.tick(&settings, &world, &velocities, 1000)
                .unwrap()
                .phase,
            "confirm_target"
        );
        world.last_update = 1300.0;
        if let Some(me) = world.cells.get_mut(&1) {
            me.update_time = 1300.0;
        }
        assert_eq!(
            feed.tick(&settings, &world, &velocities, 1300)
                .unwrap()
                .phase,
            "ram_wait_size"
        );
    }

    #[test]
    fn future_world_timestamp_is_not_fresh_data() {
        let mut world = scene(120.0, 100.0);
        world.last_update = 5000.0;
        let settings = FeedSettings::dashboard_default();
        let mut feed = EncounterFeeding::default();
        assert!(feed
            .tick(&settings, &world, &HashMap::new(), 1000)
            .is_none());
    }
}
