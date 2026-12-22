//! A faithful Rust port of AposBot 6.0.0 module 7's `World` and `Cell`.
//!
//! The JavaScript stores the same cell object in `cells` and `memoryCells`.
//! Here the two maps own separate values and both are stepped on every
//! `step_cells`, exactly like the two loops in the reference implementation.

use crate::protocol::{Decoded, WireCell};
use crate::world::Rect;
use std::collections::HashMap;

pub const VIEW_WIDTH: f64 = 1920.0;
pub const VIEW_HEIGHT: f64 = 1080.0;
pub const MEMORY_MS: f64 = 3000.0;
pub const FRAME_MS: f64 = 1000.0 / 60.0;
pub const CAMERA_KEPT: f64 = 0.5;
pub const RATIO_KEPT: f64 = 0.9;
pub const INTERP_MS: f64 = 120.0;

const DEFAULT_COLOR: u32 = 0x00ff_ffff;

fn clamp01(value: f64) -> f64 {
    if value < 0.0 {
        0.0
    } else if value > 1.0 {
        1.0
    } else {
        value
    }
}

/// JavaScript `Math.round`: nearest integer, with halves rounded toward +inf.
fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a == 0.0 {
            0.0
        } else {
            a
        }
    } else if a > b {
        a
    } else {
        b
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a == 0.0 && (a.is_sign_negative() || b.is_sign_negative()) {
            -0.0
        } else {
            a
        }
    } else if a < b {
        a
    } else {
        b
    }
}

/// JavaScript's `value || 1` for the numeric zoom fallback.
fn zoom_or_one(value: f64) -> f64 {
    if value == 0.0 || value.is_nan() {
        1.0
    } else {
        value
    }
}

fn rect_area(rect: Rect) -> f64 {
    (rect.maxX - rect.minX) * (rect.maxY - rect.minY)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AposCell {
    pub id: u32,
    pub to_x: f64,
    pub to_y: f64,
    pub to_size: f64,
    pub from_x: f64,
    pub from_y: f64,
    pub from_size: f64,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub color: u32,
    pub name: String,
    pub skin: String,
    pub virus: bool,
    pub agitated: bool,
    pub ejected: bool,
    pub food: bool,
    pub prev_x: f64,
    pub prev_y: f64,
    pub update_time: f64,
    pub birth: f64,
    pub birth_mass: f64,
}

impl AposCell {
    /// `new Cell(record, now)`. The wire colour is already white by default;
    /// zero is a real black colour, not a missing field.
    pub fn new(record: WireCell, now: f64) -> Self {
        let WireCell {
            id,
            x,
            y,
            size,
            color,
            name,
            skin,
            is_virus,
            is_agitated,
            is_ejected,
            is_food,
            ..
        } = record;
        Self {
            id,
            to_x: x,
            to_y: y,
            to_size: size,
            from_x: x,
            from_y: y,
            from_size: size,
            x,
            y,
            size,
            color,
            name,
            skin,
            virus: is_virus,
            agitated: is_agitated,
            ejected: is_ejected,
            food: is_food,
            prev_x: x,
            prev_y: y,
            update_time: now,
            birth: now,
            birth_mass: (size * size) / 100.0,
        }
    }

    /// `Cell.update(record, now)`: finish the in-flight glide to `now`, then
    /// start the next glide from the drawn position, not from the old target.
    pub fn update(&mut self, record: WireCell, now: f64) {
        self.step(now);
        self.prev_x = self.to_x;
        self.prev_y = self.to_y;
        self.from_x = self.x;
        self.from_y = self.y;
        self.from_size = self.size;
        self.to_x = record.x;
        self.to_y = record.y;
        self.to_size = record.size;
        // The reference uses JS truthiness on optional record fields.
        // Non-white is also accepted for hand-built records that did not set
        // the presence bit; decoded official v23 records always set it.
        if record.has_color || record.color != DEFAULT_COLOR {
            self.color = record.color;
        }
        // Presence decides, not emptiness: a present-but-empty name or skin
        // clears the old value, an absent field preserves it. Hand-built
        // records that carry a value without the presence bit still apply.
        if record.has_name || !record.name.is_empty() {
            self.name = record.name;
        }
        if record.has_skin || !record.skin.is_empty() {
            self.skin = record.skin;
        }
        self.virus = record.is_virus;
        self.agitated = record.is_agitated;
        self.ejected = record.is_ejected;
        self.food = record.is_food;
        self.update_time = now;
    }

    /// Recompute the drawn position and size from the glide endpoints.
    pub fn step(&mut self, now: f64) {
        let t = clamp01((now - self.update_time) / INTERP_MS);
        self.x = self.from_x + (self.to_x - self.from_x) * t;
        self.y = self.from_y + (self.to_y - self.from_y) * t;
        self.size = self.from_size + (self.to_size - self.from_size) * t;
    }

    pub fn is_virus(&self) -> bool {
        self.virus
    }

    /// Whether the two most recent wire positions were identical.
    pub fn is_not_moving(&self) -> bool {
        self.to_x == self.prev_x && self.to_y == self.prev_y
    }

    /// Packed 0xRRGGBB rendered as lowercase `#rrggbb`.
    pub fn color_hex(&self) -> String {
        format!("#{:06x}", self.color & 0x00ff_ffff)
    }
}

#[derive(Clone, Debug)]
pub struct AposWorld {
    pub view_width: f64,
    pub view_height: f64,
    pub cells: HashMap<u32, AposCell>,
    pub memory_cells: HashMap<u32, AposCell>,
    pub owned_ids: Vec<u32>,
    pub border: Option<Rect>,
    pub border_seen: bool,
    pub server_view: Option<Rect>,
    pub game_mode: String,
    pub server_name: String,
    pub view_x: f64,
    pub view_y: f64,
    pub ratio: f64,
    pub zoomless_ratio: f64,
    pub camera_time: f64,
    pub player_zoom: f64,
    pub following: bool,
    pub point_x: f64,
    pub point_y: f64,
    pub last_update: f64,
    pub score: f64,
    /// Runtime telemetry counters; they do not affect world semantics.
    pub updates: u64,
    pub errors: u64,
}

impl Default for AposWorld {
    fn default() -> Self {
        Self {
            view_width: VIEW_WIDTH,
            view_height: VIEW_HEIGHT,
            cells: HashMap::new(),
            memory_cells: HashMap::new(),
            owned_ids: Vec::new(),
            border: None,
            border_seen: false,
            server_view: None,
            game_mode: ":ffa".to_string(),
            server_name: String::new(),
            view_x: 0.0,
            view_y: 0.0,
            ratio: 1.0,
            zoomless_ratio: 1.0,
            camera_time: 0.0,
            player_zoom: 1.0,
            following: false,
            point_x: 0.0,
            point_y: 0.0,
            last_update: 0.0,
            score: 0.0,
            updates: 0,
            errors: 0,
        }
    }
}

impl AposWorld {
    pub fn new() -> Self {
        Self::default()
    }

    /// `World.beginConnection`: cells and map knowledge belong to the socket.
    /// Camera state, zoom, aim point, score and metadata deliberately remain,
    /// as they do in the reference.
    pub fn reset_connection(&mut self) {
        self.border = None;
        self.border_seen = false;
        self.server_view = None;
        self.cells.clear();
        self.memory_cells.clear();
        self.owned_ids.clear();
    }

    pub fn apply(&mut self, message: &Decoded, now: f64) {
        match message {
            Decoded::Update {
                eaten,
                cells,
                removed,
            } => {
                self.apply_update(eaten, cells, removed, now);
            }
            Decoded::Position { x, y, scale } => {
                // Sent while spectating, when there are no owned cells.
                // Non-finite coordinates or scale must not poison the camera.
                if !self.is_alive()
                    && x.is_finite()
                    && y.is_finite()
                    && scale.is_finite()
                    && *scale > 0.0
                {
                    self.view_x = *x;
                    self.view_y = *y;
                    self.ratio = *scale;
                    self.zoomless_ratio = *scale;
                }
            }
            Decoded::ClearAll => {
                self.cells.clear();
                self.memory_cells.clear();
                self.owned_ids.clear();
            }
            Decoded::ClearOwned => {
                self.owned_ids.clear();
            }
            Decoded::AddOwnedCell(id) => {
                if !self.owned_ids.contains(id) {
                    self.owned_ids.push(*id);
                }
            }
            Decoded::Border {
                min_x,
                min_y,
                max_x,
                max_y,
                game_mode: _,
                server_name,
            } => {
                let rect = Rect {
                    minX: *min_x,
                    minY: *min_y,
                    maxX: *max_x,
                    maxY: *max_y,
                };
                // An inverted or non-finite rectangle has a positive area
                // and would win the largest-box comparison forever, then
                // expire every memory cell as off-map. Ignore it entirely.
                if !rect.valid() {
                    return;
                }
                // Every border message is the latest server view box. Only
                // the largest box seen on this connection is the map.
                self.server_view = Some(rect);
                let replace = !self.border_seen
                    || self
                        .border
                        .map_or(true, |old| rect_area(rect) > rect_area(old));
                if replace {
                    self.border = Some(rect);
                    self.border_seen = true;
                }
                // World.apply ignores gameMode; the default ':ffa' remains.
                if !server_name.is_empty() {
                    self.server_name = server_name.clone();
                }
            }
            // Ping, captcha, outdated and unknown frames do not mutate world.
            _ => {}
        }
    }

    pub fn apply_update(
        &mut self,
        eaten: &[(u32, u32)],
        cells: &[WireCell],
        removed: &[u32],
        now: f64,
    ) {
        self.last_update = now;
        self.updates += 1;

        // Only the prey disappears. A hunter id is never removed here.
        for &(_hunter, prey) in eaten {
            self.consume(prey);
        }

        for record in cells {
            let id = record.id;
            if let Some(existing) = self.cells.get_mut(&id) {
                existing.update(record.clone(), now);
            } else {
                self.cells.insert(id, AposCell::new(record.clone(), now));
            }
            // Both maps hold values with identical glide state. Visible
            // records are always the freshest memory.
            let current = self.cells[&id].clone();
            self.memory_cells.insert(id, current);
        }

        for &id in removed {
            self.forget(id);
        }

        self.step_cells(now);
        self.expire_memory(now);
        let mass = self.mass();
        self.score = js_max(self.score, mass);
        self.step_camera(now);
    }

    /// Drop a cell from the live view. If it was ours, it is also dead to
    /// memory; a cell that merely left the view remains as a memory cell.
    pub fn forget(&mut self, id: u32) {
        self.cells.remove(&id);
        let Some(position) = self.owned_ids.iter().position(|owned| *owned == id) else {
            return;
        };
        self.owned_ids.remove(position);
        self.memory_cells.remove(&id);
    }

    /// Drop a cell the server named as prey: never remember eaten food.
    pub fn consume(&mut self, id: u32) {
        self.forget(id);
        self.memory_cells.remove(&id);
    }

    pub fn step_cells(&mut self, now: f64) {
        for cell in self.cells.values_mut() {
            cell.step(now);
        }
        for cell in self.memory_cells.values_mut() {
            cell.step(now);
        }
    }

    /// Forget cells outside the live view after three seconds without an
    /// update, or as soon as their drawn position is outside the map.
    pub fn expire_memory(&mut self, now: f64) {
        let ids: Vec<u32> = self.memory_cells.keys().copied().collect();
        for id in ids {
            if self.cells.contains_key(&id) {
                continue;
            }
            let Some(remembered) = self.memory_cells.get(&id) else {
                continue;
            };
            let stale = now - remembered.update_time > MEMORY_MS;
            let off_map = match self.border.filter(|border| border.valid()) {
                Some(border) => {
                    remembered.x < border.minX
                        || remembered.x > border.maxX
                        || remembered.y < border.minY
                        || remembered.y > border.maxY
                }
                None => false,
            };
            if stale || off_map {
                self.memory_cells.remove(&id);
            }
        }
    }

    /// Owned cells in descending size order. Rust's `sort_by` is stable, so
    /// equal-sized cells keep their `owned_ids` order like JS Array.sort.
    pub fn player_cells(&self) -> Vec<AposCell> {
        let mut mine: Vec<AposCell> = self
            .owned_ids
            .iter()
            .filter_map(|id| self.cells.get(id).cloned())
            .collect();
        mine.sort_by(|a, b| {
            b.size
                .partial_cmp(&a.size)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        mine
    }

    pub fn is_alive(&self) -> bool {
        self.owned_ids.iter().any(|id| self.cells.contains_key(id))
    }

    /// Total mass of owned cells, rounded with JavaScript `Math.round`.
    pub fn mass(&self) -> f64 {
        let mut total = 0.0;
        for cell in self.player_cells() {
            total += (cell.size * cell.size) / 100.0;
        }
        js_round(total)
    }

    /// The map rectangle, once a valid border has been learned.
    pub fn map_bounds(&self) -> Option<Rect> {
        if self.border_seen {
            self.border.filter(|border| border.valid())
        } else {
            None
        }
    }

    /// Diagonal of the zoomless viewport in game units.
    pub fn vertical_distance(&self) -> f64 {
        let scale = zoom_or_one(self.zoomless_ratio);
        let width = self.view_width / scale;
        let height = self.view_height / scale;
        width.hypot(height)
    }

    /// Where the bot last aimed. Reject a non-finite coordinate pair.
    pub fn set_point(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.point_x = x;
            self.point_y = y;
        }
    }

    /// Advance the camera on the display clock. `step_cells` is repeated here
    /// because the reference's stepCamera does so itself.
    pub fn step_camera(&mut self, now: f64) {
        self.step_cells(now);
        // The contracted model keeps player_zoom at its default of 1 and
        // therefore has no wheel-zoom API or clamp step here.
        let mine = self.player_cells();
        if mine.is_empty() {
            self.following = false;
            self.camera_time = now;
            return;
        }

        let mut x = 0.0;
        let mut y = 0.0;
        let mut sum_size = 0.0;
        for cell in &mine {
            x += cell.x;
            y += cell.y;
            sum_size += cell.size;
        }
        x /= mine.len() as f64;
        y /= mine.len() as f64;

        let frames = js_max(0.0, now - self.camera_time) / FRAME_MS;
        self.camera_time = now;

        let base = js_max(self.view_height / 1080.0, self.view_width / 1920.0);
        let zoom = js_min(64.0 / sum_size, 1.0).powf(0.4) * base * self.player_zoom;

        if !self.following {
            // First frame of a life: snap straight onto the cells.
            self.following = true;
            self.view_x = x;
            self.view_y = y;
            self.ratio = zoom;
        } else {
            let centre_step = 1.0 - CAMERA_KEPT.powf(frames);
            let zoom_step = 1.0 - RATIO_KEPT.powf(frames);
            self.view_x += (x - self.view_x) * centre_step;
            self.view_y += (y - self.view_y) * centre_step;
            self.ratio += (zoom - self.ratio) * zoom_step;
        }
        self.zoomless_ratio = self.ratio / zoom_or_one(self.player_zoom);
    }

    /// One browser display tick. The reference calls only stepCamera here;
    /// memory expiry belongs to incoming updates, not the display clock.
    pub fn tick(&mut self, now: f64) {
        self.step_camera(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Decoded;

    fn wire(id: u32, x: f64, y: f64, size: f64) -> WireCell {
        WireCell {
            id,
            x,
            y,
            size,
            ..Default::default()
        }
    }

    fn approx(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    fn bounds(rect: Option<Rect>) -> Option<(f64, f64, f64, f64)> {
        rect.map(|r| (r.minX, r.minY, r.maxX, r.maxY))
    }

    #[test]
    fn defaults_and_new_cell_fields_match_reference() {
        let world = AposWorld::default();
        assert_eq!(
            (world.view_width, world.view_height),
            (VIEW_WIDTH, VIEW_HEIGHT)
        );
        assert_eq!(
            (world.ratio, world.zoomless_ratio, world.player_zoom),
            (1.0, 1.0, 1.0)
        );
        assert_eq!(
            (world.camera_time, world.view_x, world.view_y),
            (0.0, 0.0, 0.0)
        );
        assert!(!world.following && !world.border_seen && world.border.is_none());
        assert!(
            world.server_view.is_none()
                && world.game_mode == ":ffa"
                && world.server_name.is_empty()
        );
        assert_eq!(
            (world.point_x, world.point_y, world.last_update, world.score),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!((world.updates, world.errors), (0, 0));

        let record = WireCell {
            id: 42,
            x: -30.5,
            y: 80.25,
            size: 75.0,
            color: 0x12abef,
            name: "Apos".into(),
            skin: "ghost".into(),
            is_virus: true,
            is_agitated: true,
            is_ejected: true,
            is_food: true,
            has_color: true,
            has_name: true,
            has_skin: true,
            ..Default::default()
        };
        let cell = AposCell::new(record, 1000.0);
        assert_eq!((cell.to_x, cell.to_y, cell.to_size), (-30.5, 80.25, 75.0));
        assert_eq!(
            (cell.from_x, cell.from_y, cell.from_size),
            (-30.5, 80.25, 75.0)
        );
        assert_eq!((cell.x, cell.y, cell.size), (-30.5, 80.25, 75.0));
        assert_eq!((cell.prev_x, cell.prev_y), (-30.5, 80.25));
        assert_eq!(
            (cell.birth, cell.update_time, cell.birth_mass),
            (1000.0, 1000.0, 56.25)
        );
        assert_eq!(
            (cell.color, cell.name.as_str(), cell.skin.as_str()),
            (0x12abef, "Apos", "ghost")
        );
        assert_eq!(cell.color_hex(), "#12abef");
        assert!(cell.is_virus() && cell.virus && cell.agitated && cell.ejected && cell.food);
        assert!(cell.is_not_moving());

        let plain = AposCell::new(wire(7, 1.0, 2.0, 10.0), 0.0);
        assert_eq!(plain.color, 0xffffff);
        assert_eq!(plain.color_hex(), "#ffffff");
        assert!(plain.name.is_empty() && plain.skin.is_empty());
        assert!(!plain.is_virus() && !plain.agitated && !plain.ejected && !plain.food);
        let black = AposCell {
            color: 0x000000,
            ..plain.clone()
        };
        assert_eq!(black.color_hex(), "#000000");
        let upper = AposCell {
            color: 0xabcdef,
            ..plain
        };
        assert_eq!(upper.color_hex(), "#abcdef");
    }

    #[test]
    fn update_glides_from_drawn_position_and_keeps_birth() {
        let mut cell = AposCell::new(wire(1, 100.0, 200.0, 50.0), 1000.0);
        assert_eq!(cell.birth_mass, 25.0);

        cell.update(wire(1, 200.0, 200.0, 70.0), 1040.0);
        assert_eq!(
            (cell.prev_x, cell.prev_y, cell.to_x, cell.to_y, cell.to_size),
            (100.0, 200.0, 200.0, 200.0, 70.0)
        );
        assert_eq!(
            (
                cell.from_x,
                cell.from_y,
                cell.from_size,
                cell.x,
                cell.y,
                cell.size
            ),
            (100.0, 200.0, 50.0, 100.0, 200.0, 50.0)
        );
        assert_eq!(
            (cell.birth, cell.birth_mass, cell.update_time),
            (1000.0, 25.0, 1040.0)
        );
        assert!(!cell.is_not_moving());

        cell.step(1100.0);
        approx(cell.x, 150.0);
        approx(cell.y, 200.0);
        approx(cell.size, 60.0);
        // Recomputed from the same endpoints, so a repeated step is idempotent.
        cell.step(1100.0);
        approx(cell.x, 150.0);
        approx(cell.size, 60.0);
        cell.step(2000.0);
        assert_eq!((cell.x, cell.y, cell.size), (200.0, 200.0, 70.0));
        cell.step(999.0);
        assert_eq!((cell.x, cell.y, cell.size), (100.0, 200.0, 50.0));

        // A new wire update arrives before the old glide finished. It must
        // carry on from the drawn midpoint (150,200,60), not snap to 200.
        cell.update(wire(1, 260.0, 300.0, 80.0), 1100.0);
        assert_eq!(
            (cell.from_x, cell.from_y, cell.from_size),
            (150.0, 200.0, 60.0)
        );
        assert_eq!((cell.prev_x, cell.prev_y), (200.0, 200.0));
        assert_eq!((cell.x, cell.y, cell.size), (150.0, 200.0, 60.0));
        cell.step(1160.0);
        approx(cell.x, 205.0);
        approx(cell.y, 250.0);
        approx(cell.size, 70.0);

        // Receiving the same wire position twice makes it stationary.
        cell.update(wire(1, 260.0, 300.0, 80.0), 1160.0);
        assert!(cell.is_not_moving());
        assert_eq!((cell.prev_x, cell.prev_y), (260.0, 300.0));
        approx(cell.from_x, 205.0);
        approx(cell.from_y, 250.0);
        approx(cell.from_size, 70.0);
        approx(cell.x, 205.0);
        cell.step(1220.0);
        approx(cell.x, 232.5);
        approx(cell.y, 275.0);
        approx(cell.size, 75.0);
        assert_eq!((cell.birth, cell.birth_mass), (1000.0, 25.0));
    }

    #[test]
    fn update_preserves_absent_optional_fields_and_applies_present_ones() {
        let mut cell = AposCell::new(
            WireCell {
                color: 0x112233,
                name: "first".into(),
                skin: "one".into(),
                has_color: true,
                has_name: true,
                has_skin: true,
                ..wire(1, 0.0, 0.0, 20.0)
            },
            0.0,
        );

        let mut absent = wire(1, 1.0, 2.0, 22.0);
        absent.is_virus = true;
        absent.is_agitated = true;
        absent.is_ejected = true;
        absent.is_food = true;
        cell.update(absent, 10.0);
        assert_eq!(
            (cell.color, cell.name.as_str(), cell.skin.as_str()),
            (0x112233, "first", "one")
        );
        assert!(cell.virus && cell.agitated && cell.ejected && cell.food);

        let mut present = WireCell {
            color: 0x445566,
            name: "second".into(),
            skin: "two".into(),
            has_color: true,
            has_name: true,
            has_skin: true,
            ..wire(1, 2.0, 3.0, 24.0)
        };
        present.is_virus = false;
        present.is_agitated = false;
        present.is_ejected = false;
        present.is_food = false;
        cell.update(present, 20.0);
        assert_eq!(
            (cell.color, cell.name.as_str(), cell.skin.as_str()),
            (0x445566, "second", "two")
        );
        assert!(!cell.virus && !cell.agitated && !cell.ejected && !cell.food);

        // Presence, not numeric truthiness, lets explicit black and white win.
        let mut black = wire(1, 2.0, 3.0, 24.0);
        black.color = 0;
        black.has_color = true;
        cell.update(black, 30.0);
        assert_eq!((cell.color, cell.color_hex().as_str()), (0, "#000000"));
        let mut white = wire(1, 2.0, 3.0, 24.0);
        white.color = 0xffffff;
        white.has_color = true;
        cell.update(white, 40.0);
        assert_eq!(
            (cell.color, cell.color_hex().as_str()),
            (0xffffff, "#ffffff")
        );

        // Presence decides: a present-but-empty name or skin clears the old
        // value, unlike the JS truthiness behaviour this port started from.
        let mut blank = wire(1, 2.0, 3.0, 24.0);
        blank.has_name = true;
        blank.has_skin = true;
        cell.update(blank, 50.0);
        assert_eq!((cell.name.as_str(), cell.skin.as_str()), ("", ""));
    }

    #[test]
    fn apply_update_memory_sync_removal_eaten_and_expiry() {
        let mut world = AposWorld::new();
        let mut a = wire(1, 0.0, 0.0, 20.0);
        a.color = 0xff0000;
        a.has_color = true;
        world.apply_update(&[], &[a, wire(2, 30.0, 40.0, 10.0)], &[], 1000.0);
        assert_eq!(
            (world.cells.len(), world.memory_cells.len(), world.updates),
            (2, 2, 1)
        );
        assert_eq!(world.last_update, 1000.0);
        assert_eq!(world.memory_cells[&1].color, 0xff0000);
        assert_eq!(world.memory_cells[&2].color, 0xffffff);

        // Updating a visible cell updates its memory copy and starts a glide.
        world.apply_update(&[], &[wire(1, 60.0, 0.0, 20.0)], &[], 1040.0);
        assert_eq!((world.cells[&1].from_x, world.cells[&1].to_x), (0.0, 60.0));
        assert_eq!(
            (world.memory_cells[&1].from_x, world.memory_cells[&1].to_x),
            (0.0, 60.0)
        );
        world.apply_update(&[], &[], &[], 1100.0);
        approx(world.cells[&1].x, 30.0);
        approx(world.memory_cells[&1].x, 30.0);

        // A non-owned removal leaves memory. A visible cell never expires,
        // even if its last wire update is much older than MEMORY_MS.
        world.apply_update(&[], &[], &[2], 1200.0);
        assert!(!world.cells.contains_key(&2));
        assert!(world.memory_cells.contains_key(&2));
        world.expire_memory(99_999.0);
        assert!(world.memory_cells.contains_key(&1), "visible cell stays");
        assert!(
            !world.memory_cells.contains_key(&2),
            "forgotten non-owned cell ages out"
        );

        // At exactly three seconds a view-only memory survives; one epsilon
        // later it expires. Eaten prey is removed immediately instead.
        world.apply_update(
            &[],
            &[wire(3, 10.0, 10.0, 10.0), wire(4, 20.0, 20.0, 10.0)],
            &[],
            5000.0,
        );
        world.forget(3);
        world.forget(4);
        assert!(world.memory_cells.contains_key(&3) && world.memory_cells.contains_key(&4));
        world.expire_memory(8000.0);
        assert!(world.memory_cells.contains_key(&3) && world.memory_cells.contains_key(&4));
        world.expire_memory(8000.001);
        assert!(!world.memory_cells.contains_key(&3) && !world.memory_cells.contains_key(&4));

        world.apply_update(
            &[],
            &[wire(5, 1.0, 1.0, 10.0), wire(6, 2.0, 2.0, 10.0)],
            &[],
            9000.0,
        );
        world.consume(5);
        assert!(!world.cells.contains_key(&5) && !world.memory_cells.contains_key(&5));
        assert!(world.cells.contains_key(&6) && world.memory_cells.contains_key(&6));

        // Eaten pairs name the hunter first. Only the prey is consumed, and
        // the cell list later in the same frame may legitimately recreate it.
        world.apply_update(
            &[(6, 5), (999, 999)],
            &[wire(5, 3.0, 3.0, 12.0)],
            &[],
            9100.0,
        );
        assert!(world.cells.contains_key(&5) && world.memory_cells.contains_key(&5));
        assert!(world.cells.contains_key(&6) && world.memory_cells.contains_key(&6));
        world.apply_update(&[(6, 5)], &[], &[], 9200.0);
        assert!(!world.cells.contains_key(&5) && !world.memory_cells.contains_key(&5));
        assert!(world.cells.contains_key(&6));
    }

    #[test]
    fn owned_cells_forget_consume_clear_and_sorting() {
        let mut world = AposWorld::new();
        let batch = [
            wire(10, 0.0, 0.0, 50.0),
            wire(20, 1.0, 0.0, 50.0),
            wire(30, 2.0, 0.0, 80.0),
            wire(40, 3.0, 0.0, 20.0),
            wire(50, 4.0, 0.0, 200.0),
        ];
        world.apply_update(&[], &batch, &[], 10.0);
        assert!(!world.is_alive() && world.player_cells().is_empty() && world.mass() == 0.0);

        for id in [10, 20, 30, 40, 10, 99] {
            world.apply(&Decoded::AddOwnedCell(id), 20.0);
        }
        assert_eq!(world.owned_ids, vec![10, 20, 30, 40, 99]);
        let mine = world.player_cells();
        assert_eq!(
            mine.iter().map(|cell| cell.id).collect::<Vec<_>>(),
            vec![30, 10, 20, 40]
        );
        assert!(world.is_alive());
        // (80^2 + 50^2 + 50^2 + 20^2) / 100 = 118
        assert_eq!(world.mass(), 118.0);

        world.apply(&Decoded::ClearOwned, 30.0);
        assert!(world.owned_ids.is_empty() && !world.is_alive());
        assert_eq!((world.cells.len(), world.memory_cells.len()), (5, 5));
        assert!(world.cells.contains_key(&30) && world.memory_cells.contains_key(&30));

        for id in [10, 20, 30, 40] {
            world.apply(&Decoded::AddOwnedCell(id), 40.0);
        }
        // Non-owned id 50 contributes to neither player cells nor mass.
        world.apply_update(&[], &[], &[10], 50.0);
        assert!(!world.cells.contains_key(&10) && !world.memory_cells.contains_key(&10));
        assert!(!world.owned_ids.contains(&10));
        assert_eq!(world.owned_ids, vec![20, 30, 40]);

        // Removal of a non-owned cell leaves it in memory; owned removal does not.
        world.apply_update(&[], &[], &[50], 60.0);
        assert!(!world.cells.contains_key(&50) && world.memory_cells.contains_key(&50));
        world.apply_update(&[], &[], &[20], 70.0);
        assert!(!world.cells.contains_key(&20) && !world.memory_cells.contains_key(&20));
        assert!(!world.owned_ids.contains(&20));

        // A non-owned consume still erases its memory.
        world.consume(50);
        assert!(!world.memory_cells.contains_key(&50));
        // A missing owned id still drops its ownership record.
        world.owned_ids.push(99);
        world.forget(99);
        assert!(!world.owned_ids.contains(&99));

        world.apply(&Decoded::ClearAll, 80.0);
        assert!(
            world.cells.is_empty() && world.memory_cells.is_empty() && world.owned_ids.is_empty()
        );

        // Rounding is JavaScript's: positive halves go up.
        let mut rounded = AposWorld::new();
        for id in [1, 2, 3] {
            rounded.apply(&Decoded::AddOwnedCell(id), 2.0);
        }
        rounded.apply_update(
            &[],
            &[
                wire(1, 0.0, 0.0, 10.0),
                wire(2, 1.0, 0.0, 5.0),
                wire(3, 2.0, 0.0, 5.0),
            ],
            &[],
            1.0,
        );
        assert_eq!(rounded.mass(), 2.0);
        assert_eq!(rounded.score, 2.0);
    }

    #[test]
    fn camera_snaps_eases_and_uses_zoomless_distance() {
        let mut world = AposWorld::new();
        world.apply(&Decoded::AddOwnedCell(1), 0.0);
        world.apply(&Decoded::AddOwnedCell(2), 0.0);
        let records = [
            wire(1, 100.0, 200.0, 40.0),
            wire(2, 300.0, 400.0, 60.0),
            wire(3, 9999.0, 9999.0, 200.0),
        ];
        world.apply_update(&[], &records, &[], 1000.0);

        let snapped_zoom = 0.64f64.powf(0.4);
        assert!(world.following);
        approx(world.view_x, 200.0);
        approx(world.view_y, 300.0);
        approx(world.ratio, snapped_zoom);
        approx(world.zoomless_ratio, snapped_zoom);
        assert_eq!(world.camera_time, 1000.0);
        assert_eq!(world.score, 52.0);
        assert_eq!(world.mass(), 52.0);

        let expected_distance = (1920.0 / snapped_zoom).hypot(1080.0 / snapped_zoom);
        assert!((world.vertical_distance() - expected_distance).abs() <= 1e-9);

        // Move both owned cells on a new wire update. The camera chases the
        // drawn positions with per-frame retention applied by elapsed time.
        world.apply_update(
            &[],
            &[wire(1, 500.0, 100.0, 40.0), wire(2, 700.0, 300.0, 60.0)],
            &[],
            2000.0,
        );
        approx(world.view_x, 200.0);
        approx(world.view_y, 300.0);
        assert_eq!(world.camera_time, 2000.0);
        // Glide is complete at 2120ms. At 2200ms the camera has 12 frames to
        // chase: 1 - 0.5^12 of the centre and 1 - 0.9^12 of the zoom.
        let before = world.ratio;
        let now = 2200.0;
        world.tick(now);
        let frames = (now - 2000.0) / FRAME_MS;
        let centre_step = 1.0 - CAMERA_KEPT.powf(frames);
        let zoom_step = 1.0 - RATIO_KEPT.powf(frames);
        let target_zoom = 0.64f64.powf(0.4);
        approx(world.view_x, 200.0 + (600.0 - 200.0) * centre_step);
        approx(world.view_y, 300.0 + (200.0 - 300.0) * centre_step);
        approx(world.ratio, before + (target_zoom - before) * zoom_step);
        approx(world.zoomless_ratio, world.ratio);
        assert_eq!(world.camera_time, now);

        // Zoomless geometry ignores the player's wheel factor; ratio does not.
        let ratio_before = world.ratio;
        world.player_zoom = 2.0;
        world.tick(now + 2.0 * FRAME_MS);
        let zoom2 = target_zoom * 2.0;
        let zoom_step2 = 1.0 - RATIO_KEPT.powf(2.0);
        approx(
            world.ratio,
            ratio_before + (zoom2 - ratio_before) * zoom_step2,
        );
        approx(world.zoomless_ratio, world.ratio / 2.0);
        let distance = (1920.0 / world.zoomless_ratio).hypot(1080.0 / world.zoomless_ratio);
        assert!((world.vertical_distance() - distance).abs() <= 1e-9);

        // Custom viewport dimensions scale by max(height/1080, width/1920).
        let mut small = AposWorld {
            view_width: 960.0,
            view_height: 540.0,
            ..Default::default()
        };
        small.apply(&Decoded::AddOwnedCell(1), 0.0);
        small.apply_update(&[], &[wire(1, 10.0, 20.0, 64.0)], &[], 100.0);
        assert!(small.following);
        approx(small.view_x, 10.0);
        approx(small.view_y, 20.0);
        approx(small.ratio, 0.5); // 64/64 = 1; ^0.4 = 1; base = max(0.5, 0.5)
    }

    #[test]
    fn camera_without_owned_cells_leaves_view_for_position_messages() {
        let mut world = AposWorld::new();
        // Visible strangers alone are not a life to follow.
        world.apply_update(&[], &[wire(9, 30.0, 40.0, 50.0)], &[], 1000.0);
        assert!(!world.following && !world.is_alive());
        assert_eq!(
            (world.camera_time, world.view_x, world.view_y, world.ratio),
            (1000.0, 0.0, 0.0, 1.0)
        );

        world.apply(
            &Decoded::Position {
                x: 321.0,
                y: -456.0,
                scale: 0.75,
            },
            1100.0,
        );
        assert_eq!(
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio
            ),
            (321.0, -456.0, 0.75, 0.75)
        );

        // Once alive, the camera snaps to owned cells and ignores Position.
        world.apply(&Decoded::AddOwnedCell(1), 1200.0);
        world.apply_update(&[], &[wire(1, 10.0, 20.0, 80.0)], &[], 1200.0);
        let zoom = 0.8f64.powf(0.4);
        assert!(world.following);
        assert_eq!((world.view_x, world.view_y), (10.0, 20.0));
        approx(world.ratio, zoom);
        approx(world.zoomless_ratio, zoom);
        world.apply(
            &Decoded::Position {
                x: -1.0,
                y: -2.0,
                scale: 9.0,
            },
            1250.0,
        );
        assert_eq!(
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio
            ),
            (10.0, 20.0, zoom, zoom)
        );

        // Losing every owned cell ends following; Position can drive again.
        world.apply_update(&[(1, 1)], &[], &[], 1300.0);
        assert!(!world.is_alive());
        world.tick(1300.0);
        assert!(!world.following);
        assert_eq!(world.camera_time, 1300.0);
        assert_eq!(
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio
            ),
            (10.0, 20.0, zoom, zoom)
        );
        world.apply(
            &Decoded::Position {
                x: 7.0,
                y: 8.0,
                scale: 0.5,
            },
            1400.0,
        );
        assert_eq!(
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio
            ),
            (7.0, 8.0, 0.5, 0.5)
        );
    }

    #[test]
    fn reset_connection_keeps_camera_point_and_metadata_until_next_tick() {
        let mut world = AposWorld::new();
        world.apply(
            &Decoded::Border {
                min_x: -100.0,
                min_y: -100.0,
                max_x: 100.0,
                max_y: 100.0,
                game_mode: Some(1),
                server_name: "server-a".into(),
            },
            900.0,
        );
        world.apply(&Decoded::AddOwnedCell(1), 950.0);
        world.apply_update(&[], &[wire(1, 100.0, 200.0, 80.0)], &[], 1000.0);
        world.set_point(123.5, -456.25);
        assert!(world.following && world.is_alive() && world.border_seen);
        let before = (
            world.view_x,
            world.view_y,
            world.ratio,
            world.zoomless_ratio,
            world.camera_time,
        );
        assert_eq!((world.point_x, world.point_y), (123.5, -456.25));

        world.reset_connection();
        assert!(
            world.cells.is_empty() && world.memory_cells.is_empty() && world.owned_ids.is_empty()
        );
        assert!(
            world.border.is_none()
                && world.server_view.is_none()
                && !world.border_seen
                && world.map_bounds().is_none()
        );
        // beginConnection does not reset camera, point, zoom, score or names.
        assert!(world.following);
        assert_eq!(
            before,
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio,
                world.camera_time
            )
        );
        assert_eq!((world.point_x, world.point_y), (123.5, -456.25));
        assert_eq!((world.player_zoom, world.score), (1.0, 64.0));
        assert_eq!(
            (world.game_mode.as_str(), world.server_name.as_str()),
            (":ffa", "server-a")
        );

        // The first display tick notices there are no owned cells.
        world.tick(1100.0);
        assert!(!world.following && world.camera_time == 1100.0);
        assert_eq!(
            before,
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio,
                1000.0
            )
        );

        world.set_point(f64::NAN, 5.0);
        world.set_point(5.0, f64::INFINITY);
        assert_eq!((world.point_x, world.point_y), (123.5, -456.25));
    }

    #[test]
    fn border_tracks_latest_server_view_and_largest_valid_map() {
        let mut world = AposWorld::new();
        assert!(world.map_bounds().is_none());
        let first = Decoded::Border {
            min_x: -100.0,
            min_y: -100.0,
            max_x: 100.0,
            max_y: 100.0,
            game_mode: Some(1),
            server_name: "server-a".into(),
        };
        world.apply(&first, 1.0);
        let map = world.map_bounds().unwrap();
        assert_eq!(
            (map.minX, map.minY, map.maxX, map.maxY),
            (-100.0, -100.0, 100.0, 100.0)
        );
        assert_eq!(
            (world.server_name.as_str(), world.game_mode.as_str()),
            ("server-a", ":ffa")
        );
        assert_eq!(
            world.server_view.map(|r| (r.minX, r.maxX)),
            Some((-100.0, 100.0))
        );
        assert!(world.border_seen);

        // The constant smaller view box does not shrink the map and an empty
        // server name does not erase the known one.
        let small = Decoded::Border {
            min_x: -20.0,
            min_y: -10.0,
            max_x: 20.0,
            max_y: 10.0,
            game_mode: Some(2),
            server_name: String::new(),
        };
        world.apply(&small, 2.0);
        assert_eq!(
            world.server_view.map(|r| (r.maxX, r.maxY)),
            Some((20.0, 10.0))
        );
        assert_eq!(bounds(world.map_bounds()), bounds(Some(map)));
        assert_eq!(
            (world.server_name.as_str(), world.game_mode.as_str()),
            ("server-a", ":ffa")
        );

        // Equal area, even with a different shape, does not replace the map.
        let equal_area = Decoded::Border {
            min_x: -200.0,
            min_y: -50.0,
            max_x: 200.0,
            max_y: 50.0,
            game_mode: None,
            server_name: "server-b".into(),
        };
        world.apply(&equal_area, 3.0);
        assert_eq!(bounds(world.map_bounds()), bounds(Some(map)));
        assert_eq!(world.server_view.map(|r| r.maxX), Some(200.0));
        assert_eq!(world.server_name, "server-b");

        let larger = Decoded::Border {
            min_x: -200.0,
            min_y: -100.0,
            max_x: 200.0,
            max_y: 100.0,
            game_mode: Some(9),
            server_name: "server-c".into(),
        };
        world.apply(&larger, 4.0);
        let map = world.map_bounds().unwrap();
        assert_eq!(
            (map.minX, map.minY, map.maxX, map.maxY),
            (-200.0, -100.0, 200.0, 100.0)
        );
        assert_eq!(world.server_name, "server-c");

        // A malformed border is ignored entirely: it must not become the
        // largest box and block every later valid map.
        let mut fresh = AposWorld::new();
        fresh.apply(
            &Decoded::Border {
                min_x: 10.0,
                min_y: 10.0,
                max_x: -10.0,
                max_y: -10.0,
                game_mode: None,
                server_name: String::new(),
            },
            5.0,
        );
        assert!(fresh.border.is_none() && !fresh.border_seen && fresh.map_bounds().is_none());
        assert!(fresh.server_view.is_none());
        fresh.apply(
            &Decoded::Border {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 50.0,
                max_y: 50.0,
                game_mode: None,
                server_name: String::new(),
            },
            6.0,
        );
        assert_eq!(bounds(fresh.map_bounds()), Some((0.0, 0.0, 50.0, 50.0)));

        // A later inverted or non-finite border cannot replace a valid map.
        for bad in [
            Decoded::Border {
                min_x: 500.0,
                min_y: 500.0,
                max_x: -500.0,
                max_y: -500.0,
                game_mode: None,
                server_name: "bad".into(),
            },
            Decoded::Border {
                min_x: f64::NAN,
                min_y: 0.0,
                max_x: 500.0,
                max_y: 500.0,
                game_mode: None,
                server_name: "bad".into(),
            },
        ] {
            fresh.apply(&bad, 7.0);
            assert_eq!(bounds(fresh.map_bounds()), Some((0.0, 0.0, 50.0, 50.0)));
            assert_eq!(fresh.server_view.map(|r| r.maxX), Some(50.0));
        }
    }

    #[test]
    fn invalid_position_does_not_poison_camera() {
        let mut world = AposWorld::new();
        world.apply(
            &Decoded::Position {
                x: 10.0,
                y: 20.0,
                scale: 0.5,
            },
            0.0,
        );
        assert_eq!((world.view_x, world.view_y, world.ratio), (10.0, 20.0, 0.5));
        for bad in [
            Decoded::Position {
                x: f64::NAN,
                y: 0.0,
                scale: 1.0,
            },
            Decoded::Position {
                x: 0.0,
                y: f64::INFINITY,
                scale: 1.0,
            },
            Decoded::Position {
                x: 0.0,
                y: 0.0,
                scale: f64::NAN,
            },
            Decoded::Position {
                x: 0.0,
                y: 0.0,
                scale: 0.0,
            },
        ] {
            world.apply(&bad, 1.0);
            assert_eq!((world.view_x, world.view_y, world.ratio), (10.0, 20.0, 0.5));
            assert_eq!(world.zoomless_ratio, 0.5);
        }
    }

    #[test]
    fn memory_expiry_uses_drawn_position_against_live_border() {
        let mut world = AposWorld::new();
        world.apply(
            &Decoded::Border {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
                game_mode: None,
                server_name: String::new(),
            },
            0.0,
        );
        world.apply_update(
            &[],
            &[wire(1, 150.0, 50.0, 20.0), wire(2, 50.0, 50.0, 20.0)],
            &[],
            100.0,
        );
        assert!(world.memory_cells.contains_key(&1));

        // Neither was owned, so removal leaves both remembered. Cell 1 is
        // outside the map and expires even though it is only 1ms old.
        world.apply_update(&[], &[], &[1, 2], 101.0);
        assert!(!world.cells.contains_key(&1) && !world.memory_cells.contains_key(&1));
        assert!(!world.cells.contains_key(&2) && world.memory_cells.contains_key(&2));

        // A glide crossing the boundary is judged at its drawn position.
        let mut glide = AposWorld::new();
        glide.apply(
            &Decoded::Border {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
                game_mode: None,
                server_name: String::new(),
            },
            0.0,
        );
        glide.apply_update(&[], &[wire(3, 90.0, 50.0, 20.0)], &[], 1000.0);
        glide.apply_update(&[], &[wire(3, 130.0, 50.0, 20.0)], &[], 1000.0);
        glide.apply_update(&[], &[], &[3], 1000.0);
        approx(glide.memory_cells[&3].x, 90.0);
        assert!(glide.memory_cells.contains_key(&3));
        glide.step_cells(1060.0);
        approx(glide.memory_cells[&3].x, 110.0);
        glide.expire_memory(1060.0);
        assert!(!glide.memory_cells.contains_key(&3));
    }

    #[test]
    fn ping_captcha_outdated_and_unknown_do_not_mutate_state() {
        let mut world = AposWorld::new();
        world.apply(&Decoded::AddOwnedCell(1), 999.0);
        world.apply_update(&[], &[wire(1, 4.0, 5.0, 10.0)], &[], 1000.0);
        world.set_point(11.0, 12.0);
        let snapshot = world.clone();
        for message in [
            Decoded::Ping(vec![1, 2, 3]),
            Decoded::CaptchaRequest,
            Decoded::Outdated,
            Decoded::Unknown(0xee),
        ] {
            world.apply(&message, 5000.0);
        }
        assert_eq!(world.last_update, snapshot.last_update);
        assert_eq!(world.updates, snapshot.updates);
        assert_eq!(world.camera_time, snapshot.camera_time);
        assert_eq!(
            (
                world.view_x,
                world.view_y,
                world.ratio,
                world.zoomless_ratio
            ),
            (
                snapshot.view_x,
                snapshot.view_y,
                snapshot.ratio,
                snapshot.zoomless_ratio
            )
        );
        assert_eq!((world.point_x, world.point_y), (11.0, 12.0));
        assert_eq!(world.cells[&1], snapshot.cells[&1]);
        assert_eq!(world.memory_cells[&1], snapshot.memory_cells[&1]);
        assert_eq!(world.owned_ids, snapshot.owned_ids);
        assert_eq!(world.score, snapshot.score);
    }
}
