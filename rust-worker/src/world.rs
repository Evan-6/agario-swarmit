use crate::protocol::{Decoded, WireCell};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
#[allow(non_snake_case)]
pub struct Rect {
    pub minX: f64,
    pub minY: f64,
    pub maxX: f64,
    pub maxY: f64,
}
impl Rect {
    pub fn area(self) -> f64 {
        (self.maxX - self.minX) * (self.maxY - self.minY)
    }
    pub fn valid(self) -> bool {
        self.maxX > self.minX
            && self.maxY > self.minY
            && [self.minX, self.minY, self.maxX, self.maxY]
                .iter()
                .all(|v| v.is_finite())
    }
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.minX && x <= self.maxX && y >= self.minY && y <= self.maxY
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub vx: f64,
    pub vy: f64,
    pub seen_at: u64,
    pub is_virus: bool,
    pub is_ejected: bool,
    pub is_food: bool,
    pub name: String,
    pub player_id: Option<u32>,
}
impl Cell {
    pub fn mass(&self) -> f64 {
        self.size * self.size / 100.0
    }
}

/// Cells not seen for this long are dropped on the next update. The value is
/// deliberately conservative: a live cell in view is refreshed far more
/// often, so expiry only removes ghosts left by a missed removal event.
pub const STALE_CELL_MS: u64 = 30_000;

#[derive(Default)]
pub struct World {
    pub cells: HashMap<u32, Cell>,
    pub owned: HashSet<u32>,
    /// True once any owned-cell id has been received on this connection.
    /// The nickname fallback in `own_cells` is only allowed before that.
    pub ever_owned: bool,
    pub border: Option<Rect>,
    pub map_border: Option<Rect>,
    pub frames: u64,
    pub updates: u64,
    pub errors: u64,
    last_expire_ms: u64,
}
impl World {
    pub fn apply(&mut self, decoded: Decoded) {
        match decoded {
            Decoded::Update {
                eaten,
                cells,
                removed,
            } => {
                self.updates += 1;
                // Eaten prey disappears even if the server sends no separate
                // removed entry for it.
                for &(_hunter, prey) in &eaten {
                    self.cells.remove(&prey);
                    self.owned.remove(&prey);
                }
                for id in &removed {
                    self.cells.remove(id);
                    self.owned.remove(id);
                }
                let now = now_ms();
                for w in cells {
                    let WireCell {
                        id,
                        x,
                        y,
                        size,
                        is_virus,
                        is_ejected,
                        is_food,
                        name,
                        player_id,
                        ..
                    } = w;
                    if let Some(prev) = self.cells.get_mut(&id) {
                        let mut vx = prev.vx;
                        let mut vy = prev.vy;
                        let dt = now.saturating_sub(prev.seen_at) as f64 / 1000.0;
                        if (0.015..=0.6).contains(&dt) {
                            let ix = (x - prev.x) / dt;
                            let iy = (y - prev.y) / dt;
                            if ix.abs() < 4000.0 && iy.abs() < 4000.0 {
                                // An unmoved cell decays toward zero through
                                // the same smoothing (ix = iy = 0).
                                vx = vx * 0.55 + ix * 0.45;
                                vy = vy * 0.55 + iy * 0.45;
                            } else {
                                // Teleport or interpolation jump: the old
                                // velocity says nothing about the new spot.
                                vx = 0.0;
                                vy = 0.0;
                            }
                        } else if dt > 0.6 {
                            vx = 0.0;
                            vy = 0.0;
                        } else {
                            // dt too small to measure: decay instead of
                            // freezing the previous velocity forever.
                            vx *= 0.75;
                            vy *= 0.75;
                        }
                        // Optional fields are absent on most updates. An
                        // empty name or missing player_id must not erase
                        // identity learned from an earlier record.
                        let name = if name.is_empty() {
                            std::mem::take(&mut prev.name)
                        } else {
                            name
                        };
                        let player_id = player_id.or(prev.player_id);
                        *prev = Cell {
                            id,
                            x,
                            y,
                            size,
                            vx,
                            vy,
                            seen_at: now,
                            is_virus,
                            is_ejected,
                            is_food,
                            name,
                            player_id,
                        };
                    } else {
                        self.cells.insert(
                            id,
                            Cell {
                                id,
                                x,
                                y,
                                size,
                                vx: 0.0,
                                vy: 0.0,
                                seen_at: now,
                                is_virus,
                                is_ejected,
                                is_food,
                                name,
                                player_id,
                            },
                        );
                    }
                }
                // The stale scan is O(cells); once a second is plenty for a
                // 30 second expiry and keeps it off the per-update hot path.
                if now.saturating_sub(self.last_expire_ms) >= 1_000 {
                    self.last_expire_ms = now;
                    self.expire_stale(now);
                }
            }
            Decoded::ClearAll => {
                self.cells.clear();
                self.owned.clear();
                self.ever_owned = false;
            }
            Decoded::ClearOwned => {
                for id in self.owned.drain() {
                    self.cells.remove(&id);
                }
            }
            Decoded::AddOwnedCell(id) => {
                self.ever_owned = true;
                self.owned.insert(id);
            }
            Decoded::Border {
                min_x,
                min_y,
                max_x,
                max_y,
                ..
            } => {
                let r = Rect {
                    minX: min_x,
                    minY: min_y,
                    maxX: max_x,
                    maxY: max_y,
                };
                // An inverted or non-finite rectangle has a positive area
                // and would poison the map state permanently. Ignore it.
                if !r.valid() {
                    return;
                }
                if r.area() > self.map_border.map_or(0.0, |m| m.area()) {
                    self.map_border = Some(r);
                }
                self.border = Some(r);
            }
            _ => {}
        }
    }
    /// Drop cells not seen within `STALE_CELL_MS`. Owned ids of expired
    /// cells are dropped with them.
    pub fn expire_stale(&mut self, now: u64) {
        let stale: Vec<u32> = self
            .cells
            .values()
            .filter(|c| now.saturating_sub(c.seen_at) > STALE_CELL_MS)
            .map(|c| c.id)
            .collect();
        for id in stale {
            self.cells.remove(&id);
            self.owned.remove(&id);
        }
    }
    pub fn own_cells(&self, name: &str) -> Vec<Cell> {
        let mut v: Vec<Cell> = self
            .owned
            .iter()
            .filter_map(|id| self.cells.get(id).cloned())
            .collect();
        if v.is_empty() && !self.ever_owned {
            // Nickname fallback is only for the brief window before the
            // first owned id arrives. Once ownership is known, identity
            // comes from owned ids alone, so a same-named player or ally
            // bot is never mistaken for us. Cells with a known player_id
            // are excluded because we cannot tell whether it is ours.
            v = self
                .cells
                .values()
                .filter(|c| {
                    !c.name.is_empty()
                        && c.name == name
                        && c.player_id.is_none()
                        && !c.is_food
                        && !c.is_ejected
                        && !c.is_virus
                })
                .cloned()
                .collect();
        }
        v.sort_by_key(|c| c.id);
        v
    }
    pub fn largest_own(&self, name: &str) -> Option<Cell> {
        self.own_cells(name)
            .into_iter()
            .reduce(|a, b| if b.size > a.size { b } else { a })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(id: u32, name: &str, player_id: Option<u32>) -> WireCell {
        WireCell {
            id,
            x: id as f64 * 10.0,
            y: 0.0,
            size: 50.0,
            name: name.to_string(),
            player_id,
            ..Default::default()
        }
    }
    fn update(eaten: Vec<(u32, u32)>, cells: Vec<WireCell>, removed: Vec<u32>) -> Decoded {
        Decoded::Update {
            eaten,
            cells,
            removed,
        }
    }

    #[test]
    fn eaten_prey_is_removed_from_cells_and_owned() {
        let mut world = World::default();
        world.apply(Decoded::AddOwnedCell(2));
        world.apply(update(
            vec![],
            vec![wire(1, "hunter", None), wire(2, "prey", None)],
            vec![],
        ));
        assert!(world.cells.contains_key(&2) && world.owned.contains(&2));
        world.apply(update(vec![(1, 2)], vec![], vec![]));
        assert!(!world.cells.contains_key(&2));
        assert!(!world.owned.contains(&2));
        assert!(world.cells.contains_key(&1), "hunter stays");
    }

    #[test]
    fn stale_cells_expire_on_update() {
        let mut world = World::default();
        world.apply(update(vec![], vec![wire(1, "ghost", None)], vec![]));
        world.cells.get_mut(&1).unwrap().seen_at = now_ms() - STALE_CELL_MS - 60_000;
        world.last_expire_ms = 0;
        world.apply(update(vec![], vec![wire(2, "fresh", None)], vec![]));
        assert!(!world.cells.contains_key(&1));
        assert!(world.cells.contains_key(&2));
    }

    #[test]
    fn empty_name_and_missing_player_id_preserve_identity() {
        let mut world = World::default();
        world.apply(update(vec![], vec![wire(1, "hunter", Some(42))], vec![]));
        world.apply(update(vec![], vec![wire(1, "", None)], vec![]));
        let cell = &world.cells[&1];
        assert_eq!(cell.name, "hunter");
        assert_eq!(cell.player_id, Some(42));
        // A present name and player_id still overwrite.
        world.apply(update(vec![], vec![wire(1, "renamed", Some(43))], vec![]));
        let cell = &world.cells[&1];
        assert_eq!(cell.name, "renamed");
        assert_eq!(cell.player_id, Some(43));
    }

    #[test]
    fn nickname_fallback_only_before_first_owned_id() {
        let mut world = World::default();
        world.apply(update(
            vec![],
            vec![
                wire(1, "bot-swarm", None),
                wire(2, "bot-swarm", Some(99)),
                wire(3, "other", None),
            ],
            vec![],
        ));
        // Before any owned id, only the unattributed same-name cell matches.
        let own: Vec<u32> = world.own_cells("bot-swarm").iter().map(|c| c.id).collect();
        assert_eq!(own, vec![1]);

        // Once ownership is known, a missing owned cell must not fall back
        // to same-named cells.
        world.apply(Decoded::AddOwnedCell(50));
        assert!(world.own_cells("bot-swarm").is_empty());
        world.apply(update(vec![], vec![wire(50, "bot-swarm", None)], vec![]));
        let own: Vec<u32> = world.own_cells("bot-swarm").iter().map(|c| c.id).collect();
        assert_eq!(own, vec![50]);

        // ClearAll resets the connection state, fallback is allowed again.
        world.apply(Decoded::ClearAll);
        assert!(!world.ever_owned);
        world.apply(update(vec![], vec![wire(7, "bot-swarm", None)], vec![]));
        let own: Vec<u32> = world.own_cells("bot-swarm").iter().map(|c| c.id).collect();
        assert_eq!(own, vec![7]);
    }

    #[test]
    fn invalid_border_does_not_poison_map_state() {
        let mut world = World::default();
        let border = |min_x: f64, min_y: f64, max_x: f64, max_y: f64| Decoded::Border {
            min_x,
            min_y,
            max_x,
            max_y,
            game_mode: None,
            server_name: String::new(),
        };
        // Inverted rectangle first: ignored entirely.
        world.apply(border(100.0, 100.0, -100.0, -100.0));
        assert!(world.border.is_none() && world.map_border.is_none());
        world.apply(border(-100.0, -100.0, 100.0, 100.0));
        assert_eq!(world.map_border.unwrap().maxX, 100.0);
        // NaN and inverted updates cannot replace the valid map.
        world.apply(border(f64::NAN, 0.0, 500.0, 500.0));
        world.apply(border(500.0, 500.0, -500.0, -500.0));
        assert_eq!(world.border.unwrap().maxX, 100.0);
        assert_eq!(world.map_border.unwrap().maxX, 100.0);
    }

    #[test]
    fn velocity_decays_instead_of_freezing() {
        let mut world = World::default();
        world.apply(update(vec![], vec![wire(1, "a", None)], vec![]));
        {
            let cell = world.cells.get_mut(&1).unwrap();
            cell.vx = 100.0;
            cell.vy = -100.0;
            cell.seen_at = now_ms(); // dt ~ 0 on the next update
        }
        world.apply(update(vec![], vec![wire(1, "a", None)], vec![]));
        let cell = &world.cells[&1];
        assert!(cell.vx.abs() < 100.0 && cell.vy.abs() < 100.0);
    }
}
