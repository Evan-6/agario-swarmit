use super::*;
use crate::world::Rect;
use std::collections::HashSet;

/// Anything with a centre and a radius, for the steering tests that accept
/// either one of our cells or an enemy entry.
pub trait AposCircleShape {
    fn circle_shape(&self) -> (f64, f64, f64);
}

impl AposCircleShape for AposCell {
    fn circle_shape(&self) -> (f64, f64, f64) {
        (self.x, self.y, self.size)
    }
}

impl AposCircleShape for Enemy {
    fn circle_shape(&self) -> (f64, f64, f64) {
        (self.x, self.y, self.size)
    }
}

fn nonzero_or_one(value: f64) -> f64 {
    if value == 0.0 || value.is_nan() {
        1.0
    } else {
        value
    }
}

fn known_map(world: &AposWorld) -> Option<Rect> {
    world.map_bounds().filter(|rect| {
        rect.minX.is_finite()
            && rect.minY.is_finite()
            && rect.maxX.is_finite()
            && rect.maxY.is_finite()
    })
}

impl AposBot {
    // ------------------------------------------------------------- main loop

    pub fn main_loop(&mut self, world: &AposWorld, now: f64) -> BotTick {
        self.ensure_clock(now);
        self.pending_split = false;
        self.pending_eject = false;

        let mine = world.player_cells();
        if mine.is_empty() {
            self.state = "roam";
            self.cell_count = 0;
            self.feeding = None;
            self.staging = None;
            self.luring = None;
            self.pouring = None;
            self.target_id = None;
            self.target = None;
            self.detour = None;
            self.hunted_at = now - HIDE_HOLD;
            self.pursuit.clear();
            return BotTick {
                destination: None,
                split: false,
                eject: false,
            };
        }

        self.target = None;
        if mine.len() > self.cell_count {
            self.broke_at = now;
        }
        self.cell_count = mine.len();

        let mut view = self.survey(world, mine);
        self.track_motion(&mut view, now);
        self.threat_count = view.threats.len();
        self.prey_count = view.prey.len();
        self.cluster_count = view.food.len();
        self.merge_left = self.merge_in(&view, now);

        self.bait_id = self.bait_target(&view, now);
        self.being_chased = self.chased(&view, now);
        let pressure = self.score(&mut view, world);
        self.rank(&view);

        if let Some(at) = self.plan_pop(&view, now, world) {
            return BotTick {
                destination: Some(at),
                split: self.pending_split,
                eject: self.pending_eject,
            };
        }
        if let Some(at) = self.plan_escape(&view, now, world) {
            return BotTick {
                destination: Some(at),
                split: self.pending_split,
                eject: self.pending_eject,
            };
        }
        if let Some(at) = self.plan_lure(&view, now) {
            return BotTick {
                destination: Some(at),
                split: self.pending_split,
                eject: self.pending_eject,
            };
        }
        if let Some(at) = self.plan_hide(&view) {
            return BotTick {
                destination: Some(at),
                split: self.pending_split,
                eject: self.pending_eject,
            };
        }
        if let Some(at) = self.plan_pour(&view, now, pressure, world) {
            return BotTick {
                destination: Some(at),
                split: self.pending_split,
                eject: self.pending_eject,
            };
        }
        if let Some(at) = self.plan_split(&view, now, pressure, world) {
            return BotTick {
                destination: Some(at),
                split: self.pending_split,
                eject: self.pending_eject,
            };
        }

        let at = self.steer(&view, pressure, world, now);
        BotTick {
            destination: Some(at),
            split: self.pending_split,
            eject: self.pending_eject,
        }
    }

    /// Splitting out of a corner when running has no line left.
    pub fn plan_escape(&mut self, view: &View, now: f64, world: &AposWorld) -> Option<(f64, f64)> {
        self.ensure_clock(now);
        if self.raw_contact.max(self.contact) < ESCAPE_CONTACT {
            return None;
        }
        if now - self.split_at < SPLIT_COOLDOWN {
            return None;
        }
        // Protocol assumption: one split command splits every eligible
        // cell, so the projected cell count must stay within the cap.
        let splitting = view
            .mine
            .iter()
            .filter(|cell| mass_of(cell) >= SPLIT_MIN_MASS)
            .count();
        if view.mine.len() + splitting > MAX_CELLS as usize {
            return None;
        }
        if view.big_mass < SPLIT_MIN_MASS * 2.0 {
            return None;
        }

        let cell = &view.big;
        let mass = mass_of(cell);
        let bounds = known_map(world);

        let mut pressing: Option<&Enemy> = None;
        let mut closest = f64::INFINITY;
        for threat in &view.threats {
            if self.grown_for(threat, cell) < mass * THREAT_RATIO {
                continue;
            }
            let gap = span(threat.x, threat.y, cell.x, cell.y) - threat.size;
            if gap < closest {
                closest = gap;
                pressing = Some(threat);
            }
        }
        let pressing = match pressing {
            Some(threat) => threat,
            None => return None,
        };

        let away_x = cell.x - pressing.x;
        let away_y = cell.y - pressing.y;
        let away = nonzero_or_one(away_x.hypot(away_y));
        let ux = away_x / away;
        let uy = away_y / away;

        let ours = self.our_speed(view).max(walk_speed(cell.size));
        let flying = self.closing_on(pressing, cell) > ours * ESCAPE_LOSING;
        let grown = self.grown_for(pressing, cell);
        let splits = grown > mass * SPLIT_THREAT_RATIO && grown >= SPLIT_MIN_MASS;

        if !splits && !flying {
            if self.run_open(view, cell, world) {
                return None;
            }
        } else {
            let swallowed = flying && closest < cell.size * ESCAPE_SWALLOW;
            let mut boxed = true;
            for i in 0..DIRECTIONS as usize {
                if DIR_X[i] * ux + DIR_Y[i] * uy <= ESCAPE_AWAY {
                    continue;
                }
                if self.room_along(cell, DIR_X[i], DIR_Y[i], world) > SPLIT_REACH {
                    boxed = false;
                    break;
                }
            }
            if !boxed && !swallowed {
                return None;
            }
        }

        let mut best: Option<usize> = None;
        let mut best_room = 0.0;
        for i in 0..DIRECTIONS as usize {
            let hx = DIR_X[i];
            let hy = DIR_Y[i];
            if hx * -ux + hy * -uy > ESCAPE_INTO {
                continue;
            }
            // Every eligible cell splits in the same direction, so every
            // landing spot and flight corridor must be safe, not only the
            // big cell's.
            let mut worst = f64::INFINITY;
            let mut safe = true;
            for own in &view.mine {
                if mass_of(own) < SPLIT_MIN_MASS {
                    continue;
                }
                let half = size_of(mass_of(own) / 2.0);
                let x = own.x + hx * SPLIT_REACH;
                let y = own.y + hy * SPLIT_REACH;
                if let Some(rect) = bounds {
                    if x < rect.minX + half
                        || x > rect.maxX - half
                        || y < rect.minY + half
                        || y > rect.maxY - half
                    {
                        safe = false;
                        break;
                    }
                }
                for threat in &view.threats {
                    if self.grown_for(threat, own) < (mass_of(own) / 2.0) * THREAT_RATIO {
                        continue;
                    }
                    let gap = span(threat.x, threat.y, x, y) - threat.size - half - ESCAPE_CLEAR;
                    if gap < worst {
                        worst = gap;
                    }
                    let corridor = distance_to_segment(threat.x, threat.y, own.x, own.y, x, y)
                        - threat.size
                        - half;
                    if corridor < worst {
                        worst = corridor;
                    }
                }
                if mass_of(own) / 2.0 > VIRUS_MASS * EAT_RATIO {
                    for virus in &view.viruses {
                        let gap =
                            distance_to_segment(virus.x, virus.y, own.x, own.y, x, y) - virus.size;
                        if gap < worst {
                            worst = gap;
                        }
                    }
                }
            }
            if !safe || worst <= 0.0 {
                continue;
            }
            if worst > best_room {
                best_room = worst;
                best = Some(i);
            }
        }

        let best = best?;
        let hx = DIR_X[best];
        let hy = DIR_Y[best];
        let at = self.point(view, hx, hy, SPLIT_REACH, world);
        let dx = at.0 - view.centre_x;
        let dy = at.1 - view.centre_y;
        let length = nonzero_or_one((dx * dx + dy * dy).sqrt());
        let aim_x = world.point_x - view.centre_x;
        let aim_y = world.point_y - view.centre_y;
        let aim_length = nonzero_or_one((aim_x * aim_x + aim_y * aim_y).sqrt());
        let aligned = (dx * aim_x + dy * aim_y) / (length * aim_length) > SPLIT_ALIGN;
        if aligned {
            self.pending_split = true;
            self.split_at = now;
            self.state = "escape";
        } else {
            self.state = "flee";
        }
        Some(self.aim(view, hx, hy, SPLIT_REACH, world))
    }

    // ------------------------------------------------------------ measurement

    pub fn our_speed(&self, view: &View) -> f64 {
        let mut fastest = 0.0;
        for cell in &view.mine {
            let speed = self.speed_of(cell.id);
            if speed > fastest {
                fastest = speed;
            }
        }
        fastest
    }

    pub fn closing_on(&self, threat: &Enemy, cell: &AposCell) -> f64 {
        // Merged threats have no id; their group velocity is on the entry.
        let (vx, vy) = match threat.id.and_then(|id| self.motion.get(&id)) {
            Some(last) => (last.vx, last.vy),
            None => (threat.vx, threat.vy),
        };
        let dx = cell.x - threat.x;
        let dy = cell.y - threat.y;
        let away = nonzero_or_one((dx * dx + dy * dy).sqrt());
        (vx * dx + vy * dy) / away
    }

    /// How far a cell can travel along a heading before its edge meets the
    /// map. The map is unknown when `world.map_bounds()` is None.
    pub fn room_along<C: AposCircleShape>(
        &self,
        cell: &C,
        dx: f64,
        dy: f64,
        world: &AposWorld,
    ) -> f64 {
        let rect = match known_map(world) {
            Some(rect) => rect,
            None => return f64::INFINITY,
        };
        let (x, y, size) = cell.circle_shape();
        let mut exit = f64::INFINITY;
        if dx > 0.0 {
            exit = (rect.maxX - size - x) / dx;
        } else if dx < 0.0 {
            exit = (rect.minX + size - x) / dx;
        }
        if dy > 0.0 {
            exit = exit.min((rect.maxY - size - y) / dy);
        } else if dy < 0.0 {
            exit = exit.min((rect.minY + size - y) / dy);
        }
        if exit < 0.0 {
            0.0
        } else {
            exit
        }
    }

    pub fn run_open(&self, view: &View, cell: &AposCell, world: &AposWorld) -> bool {
        let mass = mass_of(cell);
        for i in 0..DIRECTIONS as usize {
            let hx = DIR_X[i];
            let hy = DIR_Y[i];
            let room = self.room_along(cell, hx, hy, world);
            if room <= SPLIT_REACH {
                continue;
            }
            let mut cut = false;
            for threat in &view.threats {
                if self.grown_for(threat, cell) < mass * THREAT_RATIO {
                    continue;
                }
                if self.cuts_off(threat, cell, hx, hy, room) {
                    cut = true;
                    break;
                }
            }
            if !cut {
                return true;
            }
        }
        false
    }

    pub fn cuts_off(&self, threat: &Enemy, cell: &AposCell, hx: f64, hy: f64, room: f64) -> bool {
        let mouth = (threat.size - cell.size / 3.0).max(0.0);
        let pace = walk_speed(threat.size) / walk_speed(cell.size);
        let run = room.min(ESCAPE_REACH);
        let mut x = cell.x;
        let mut y = cell.y;
        let mut tx = threat.x;
        let mut ty = threat.y;
        let mut s = 0.0;
        while s <= run {
            let dx = x - tx;
            let dy = y - ty;
            let gap = (dx * dx + dy * dy).sqrt();
            if gap <= mouth {
                return true;
            }
            if pace < 1.0 && (dx * hx + dy * hy) / gap > pace {
                return false;
            }
            x += hx * CHASE_STRIDE;
            y += hy * CHASE_STRIDE;
            tx += (dx / gap) * pace * CHASE_STRIDE;
            ty += (dy / gap) * pace * CHASE_STRIDE;
            s += CHASE_STRIDE;
        }
        false
    }

    pub fn merge_in(&self, view: &View, now: f64) -> f64 {
        if view.mine.len() < 2 {
            return 0.0;
        }
        (self.broke_at + merge_delay(view.big_mass) - now).max(0.0)
    }

    pub fn bait_target(&self, view: &View, now: f64) -> Option<u32> {
        if view.mine.len() < 2 || !self.aggressive {
            return None;
        }
        if self.merge_in(view, now) > BAIT_WINDOW {
            return None;
        }

        let mut best: Option<u32> = None;
        let mut best_distance = f64::INFINITY;
        for threat in &view.threats {
            let id = match threat.id {
                Some(id) => id,
                None => continue,
            };
            if threat.grown * BAIT_MARGIN > view.total {
                continue;
            }
            if threat.grown < view.small_mass * THREAT_RATIO {
                continue;
            }
            let distance = span(threat.x, threat.y, view.centre_x, view.centre_y);
            if distance > BAIT_RANGE || distance >= best_distance {
                continue;
            }
            best = Some(id);
            best_distance = distance;
        }
        best
    }

    pub fn rank(&mut self, _view: &View) -> usize {
        let n = DIRECTIONS as usize;
        let mut best = 0usize;
        let mut best_value = f64::NEG_INFINITY;
        let mut low = f64::INFINITY;
        for i in 0..n {
            let raw = self.gain[i] + PREY_GAIN * self.prey_gain[i] - self.risk[i];
            let value = if raw.is_nan() { f64::NEG_INFINITY } else { raw };
            self.value[i] = value;
            if value > best_value {
                best_value = value;
                best = i;
            }
            if value < low {
                low = value;
            }
        }

        if let Some(heading) = self.heading {
            let mut steps = if best >= heading {
                best - heading
            } else {
                heading - best
            };
            if steps > n / 2 {
                steps = n - steps;
            }
            let turning = (1.0 - (steps as f64 * DIR_STEP).cos()) / 2.0;
            let margin =
                TURN_MARGIN + (TURN_MARGIN_SHARE + TURN_REVERSAL * turning) * (best_value - low);
            if self.value[heading] >= best_value - margin {
                best = heading;
            }
        }
        self.heading = Some(best);
        best
    }

    pub fn steer(&mut self, view: &View, pressure: f64, world: &AposWorld, now: f64) -> (f64, f64) {
        let best = self.heading.unwrap_or(0);
        let chasing = PREY_GAIN * self.prey_gain[best] > self.gain[best];
        if self.bait_id.is_some() {
            self.state = "bait";
        } else if pressure > FLEE_PRESSURE {
            self.state = "flee";
        } else if chasing {
            self.state = "hunt";
        } else if self.repositioning {
            self.state = "roam";
        } else if self.gain[best] > 0.0 {
            self.state = "feed";
        } else {
            self.state = "roam";
        }

        let stride = self.stride(view, pressure, world);
        let target = self.commit(view, DIR_X[best], DIR_Y[best], now);
        let (distance, target_ux, target_uy) = match target {
            Some(target) => {
                let distance = target.distance;
                let target_ux = target.ux;
                let target_uy = target.uy;
                self.target = Some(target);
                (distance, target_ux, target_uy)
            }
            None => {
                self.target = Some(Target {
                    id: None,
                    x: 0.0,
                    y: 0.0,
                    size: 0.0,
                    kind: "bearing",
                    distance: 0.0,
                    ux: 0.0,
                    uy: 0.0,
                });
                let clear = self.clear_heading(view, best, stride, world);
                return self.aim(view, DIR_X[clear.0], DIR_Y[clear.0], clear.1, world);
            }
        };

        let mut reach = distance.min(stride);
        if !self.merging(view) {
            reach = reach.max(self.floor(view, target_ux, target_uy));
        }
        self.aim(view, target_ux, target_uy, reach, world)
    }

    pub fn commit(&mut self, view: &View, ux: f64, uy: f64, now: f64) -> Option<Target> {
        let mut best: Option<Target> = None;
        let mut best_value = 0.0;
        let mut held: Option<Target> = None;
        let mut held_value = 0.0;
        let mouthful = self.mouthfuls(view);

        {
            let mut consider =
                |id: Option<u32>, x: f64, y: f64, size: f64, worth: f64, kind: &'static str| {
                    let dx = x - view.centre_x;
                    let dy = y - view.centre_y;
                    let distance = (dx * dx + dy * dy).sqrt();
                    if distance < 1.0 {
                        return;
                    }
                    let along = (dx * ux + dy * uy) / distance;
                    let keeping = id == self.target_id;
                    if along < if keeping { COMMIT_KEEP } else { COMMIT_CONE } {
                        return;
                    }
                    let raw = worth / (distance + FOOD_SOFT);
                    if !keeping && raw <= best_value {
                        return;
                    }
                    let shun = self.shunned(view, x, y);
                    if shun <= 0.0 {
                        return;
                    }
                    // Never commit to a target inside (or beyond, through)
                    // a split jump zone. The one explicit exception is the
                    // threat we are deliberately baiting.
                    if self.in_split_jump(view, x, y) {
                        return;
                    }
                    let value = raw * shun * along.powf(COMMIT_LEAN);
                    if !keeping && value <= best_value {
                        return;
                    }
                    if self.crosses(view, x, y) {
                        return;
                    }
                    let ux_out = dx / distance;
                    let uy_out = dy / distance;
                    if keeping {
                        held = Some(Target {
                            id,
                            x,
                            y,
                            size,
                            kind,
                            distance,
                            ux: ux_out,
                            uy: uy_out,
                        });
                        held_value = value;
                    }
                    if value > best_value {
                        best_value = value;
                        best = Some(Target {
                            id,
                            x,
                            y,
                            size,
                            kind,
                            distance,
                            ux: ux_out,
                            uy: uy_out,
                        });
                    }
                };

            for cell in &view.food {
                let kind = if cell.ejected {
                    "ejected mass"
                } else {
                    "pellet"
                };
                consider(
                    Some(cell.id),
                    cell.x,
                    cell.y,
                    cell.size,
                    mouthful(cell),
                    kind,
                );
            }
            let strike = view.big.size + SPLIT_REACH + STRIKE_MARGIN;
            for entry in &view.prey {
                let caught = entry.catch.unwrap_or(1.0);
                if caught < 0.5 {
                    continue;
                }
                if span(entry.x, entry.y, view.big.x, view.big.y) > strike {
                    continue;
                }
                consider(
                    entry.id,
                    entry.x,
                    entry.y,
                    entry.size,
                    entry.mass * PREY_GAIN * caught,
                    "prey",
                );
            }
        }

        let pick = match held {
            Some(held) if held_value * COMMIT_SWITCH >= best_value => Some(held),
            _ => best,
        };
        let id = pick.as_ref().and_then(|target| target.id);
        if id != self.target_id {
            self.target_since = now;
        }
        self.target_id = id;
        pick
    }

    /// Returns, for each cell in `view.food`, the mass a cell whose radius is
    /// the big cell's radius would swallow if it arrived on that pellet.
    pub fn mouthfuls<'a>(&self, view: &'a View) -> impl Fn(&AposCell) -> f64 + 'a {
        let radius = view.big.size.max(1.0);
        let reach = radius * radius;
        let food: &'a [AposCell] = &view.food;
        move |cell: &AposCell| {
            let mut mass = 0.0;
            for other in food {
                let dx = other.x - cell.x;
                let dy = other.y - cell.y;
                if dx * dx + dy * dy <= reach {
                    mass += mass_of(other);
                }
            }
            mass
        }
    }

    /// Whether a target point lies in, or the straight path to it crosses,
    /// a threat's split jump zone. The baited threat is the explicit
    /// exception: entering its zone is the point of baiting.
    pub fn in_split_jump(&self, view: &View, x: f64, y: f64) -> bool {
        for zone in &view.zones {
            if zone.jump2 <= 0.0 {
                continue;
            }
            if zone.threat_id.is_some() && zone.threat_id == self.bait_id {
                continue;
            }
            let jump = zone.jump2.sqrt();
            let dx = x - zone.x;
            let dy = y - zone.y;
            if dx * dx + dy * dy < zone.jump2 {
                return true;
            }
            if distance_to_segment(zone.x, zone.y, view.centre_x, view.centre_y, x, y) < jump {
                // Only a crossing if we start outside the zone; if we are
                // already inside, leaving toward the target is allowed.
                let cx = view.centre_x - zone.x;
                let cy = view.centre_y - zone.y;
                if cx * cx + cy * cy >= zone.jump2 {
                    return true;
                }
            }
        }
        false
    }

    pub fn shunned(&self, view: &View, x: f64, y: f64) -> f64 {
        let mut shun: f64 = 1.0;
        for zone in &view.zones {
            let dx = x - zone.x;
            let dy = y - zone.y;
            let reach = dx * dx + dy * dy;
            if reach < zone.r2 {
                return 0.0;
            }
            if zone.jump2 != 0.0 && reach < zone.jump2 {
                shun = shun.min(1.0 - (1.0 - SPLIT_SHUN) * zone.appetite);
            }
        }
        shun
    }

    pub fn crosses(&self, view: &View, x: f64, y: f64) -> bool {
        let room = view.mine.len() < MAX_CELLS as usize;
        for cell in &view.mine {
            let mass = mass_of(cell);
            for threat in &view.threats {
                if self.grown_for(threat, cell) < mass * THREAT_RATIO {
                    continue;
                }
                // A threat that can split-kill this cell threatens the
                // whole jump corridor, not only its mouth. The baited
                // threat is again the explicit exception.
                let baited = (threat.id.is_some() && threat.id == self.bait_id)
                    || self.bait_id.is_some_and(|id| threat.absorbed.contains(&id));
                let splits = !baited
                    && self.grown_for(threat, cell) > mass * SPLIT_THREAT_RATIO
                    && self.grown_for(threat, cell) >= SPLIT_MIN_MASS;
                let reach = threat.size
                    + cell.size
                    + THREAT_MARGIN
                    + if splits { SPLIT_REACH } else { 0.0 };
                if self.through(cell, threat, reach, x, y) {
                    return true;
                }
            }
            if !room || mass <= VIRUS_MASS * EAT_RATIO {
                continue;
            }
            for virus in &view.viruses {
                let reach = virus.size + cell.size;
                if self.through(cell, virus, reach, x, y) {
                    return true;
                }
            }
        }
        false
    }

    pub fn through<C: AposCircleShape>(
        &self,
        cell: &AposCell,
        thing: &C,
        reach: f64,
        x: f64,
        y: f64,
    ) -> bool {
        let (tx, ty, _) = thing.circle_shape();
        let gap = distance_to_segment(tx, ty, cell.x, cell.y, x, y);
        if gap >= reach {
            return false;
        }
        let now = span(tx, ty, cell.x, cell.y);
        if now >= reach {
            return true;
        }
        gap < now - 1.0
    }

    pub fn stride(&self, view: &View, pressure: f64, world: &AposWorld) -> f64 {
        let floor = view.big.size + CLEAR_MARGIN;
        if self.merging(view) {
            return view.spread * MERGE_PULL;
        }
        let gather = pressure > GATHER_PRESSURE || self.state == "bait";
        if view.mine.len() > 1 && gather {
            return (view.spread + view.big.size).max(floor);
        }
        (world.vertical_distance() * 0.5).max(floor)
    }

    pub fn merging(&self, view: &View) -> bool {
        view.mine.len() > 1 && self.merge_left <= 0.0
    }

    pub fn floor(&self, view: &View, ux: f64, uy: f64) -> f64 {
        let mut floor = 0.0;
        for cell in &view.mine {
            let along = (cell.x - view.centre_x) * ux + (cell.y - view.centre_y) * uy;
            let edge = along + cell.size + CLEAR_MARGIN;
            if edge > floor {
                floor = edge;
            }
        }
        floor
    }

    pub fn clear_heading(
        &mut self,
        view: &View,
        best: usize,
        stride: f64,
        world: &AposWorld,
    ) -> (usize, f64) {
        let reach = self.clear_reach(view, best, stride, world);
        if reach > 0.0 {
            self.detour = None;
            return (best, reach);
        }

        if let Some(detour) = self.detour {
            let held = self.clear_reach(view, detour, stride, world);
            if held > 0.0 {
                return (detour, held);
            }
        }

        let value = self.value;
        let side = self.side_of(best);
        let n = DIRECTIONS as usize;
        for step in 1..=n / 2 {
            let up = (best + step) % n;
            let down = (best + n - step) % n;
            let mut first = if value[down] > value[up] { down } else { up };
            if side < 0 {
                first = down;
            } else if side > 0 {
                first = up;
            }
            let second = if first == up { down } else { up };
            for i in [first, second] {
                let got = self.clear_reach(view, i, stride, world);
                if got <= 0.0 {
                    continue;
                }
                self.detour = Some(i);
                return (i, got);
            }
        }
        // No heading is clear. Do not charge full stride along the
        // original heading into a known threat: report the lowest-risk
        // heading with zero reach and let the caller hold position (or
        // let escape tactics take over next tick).
        let mut safest = best;
        let mut safest_risk = f64::INFINITY;
        for i in 0..n {
            let risk = if self.risk[i].is_nan() {
                f64::INFINITY
            } else {
                self.risk[i]
            };
            if risk < safest_risk {
                safest_risk = risk;
                safest = i;
            }
        }
        self.detour = Some(safest);
        (safest, 0.0)
    }

    pub fn side_of(&self, best: usize) -> i32 {
        let detour = match self.detour {
            Some(detour) => detour,
            None => return 0,
        };
        let n = DIRECTIONS as isize;
        let mut step = detour as isize - best as isize;
        if step > n / 2 {
            step -= n;
        } else if step < -(n / 2) {
            step += n;
        }
        if step > 0 {
            1
        } else if step < 0 {
            -1
        } else {
            0
        }
    }

    pub fn clear_reach(
        &mut self,
        view: &View,
        index: usize,
        stride: f64,
        world: &AposWorld,
    ) -> f64 {
        let ux = DIR_X[index];
        let uy = DIR_Y[index];
        let far = self.point(view, ux, uy, stride, world);
        if !self.crosses(view, far.0, far.1) {
            return stride;
        }
        let floor = self.floor(view, ux, uy);
        if floor >= stride {
            return 0.0;
        }
        let near = self.point(view, ux, uy, floor, world);
        if !self.crosses(view, near.0, near.1) {
            return floor;
        }
        0.0
    }

    pub fn aim(
        &mut self,
        view: &View,
        ux: f64,
        uy: f64,
        distance: f64,
        world: &AposWorld,
    ) -> (f64, f64) {
        self.point(view, ux, uy, distance, world)
    }

    pub fn point(
        &mut self,
        view: &View,
        ux: f64,
        uy: f64,
        distance: f64,
        world: &AposWorld,
    ) -> (f64, f64) {
        let mut x = view.centre_x + ux * distance;
        let mut y = view.centre_y + uy * distance;

        if let Some(rect) = known_map(world) {
            let low = MAP_MARGIN;
            let cell = &view.big;
            let touch = cell.size + WALL_TOUCH;
            let block_x = (x < rect.minX + low && cell.x - rect.minX < touch)
                || (x > rect.maxX - low && rect.maxX - cell.x < touch);
            let block_y = (y < rect.minY + low && cell.y - rect.minY < touch)
                || (y > rect.maxY - low && rect.maxY - cell.y < touch);
            if block_x && !block_y {
                if uy.abs() >= SLIDE_LEAN {
                    self.slide_y = if uy < 0.0 { -1.0 } else { 1.0 };
                }
                x = view.centre_x;
                y = view.centre_y + self.slide_y * distance;
            } else if block_y && !block_x {
                if ux.abs() >= SLIDE_LEAN {
                    self.slide_x = if ux < 0.0 { -1.0 } else { 1.0 };
                }
                x = view.centre_x + self.slide_x * distance;
                y = view.centre_y;
            }
            x = x.max(rect.minX + low).min(rect.maxX - low);
            y = y.max(rect.minY + low).min(rect.maxY - low);
        }

        (x, y)
    }

    // ------------------------------------------------------------- chase state

    pub fn chased(&mut self, view: &View, now: f64) -> bool {
        self.ensure_clock(now);
        let measured = self.our_speed(view);
        let mut seen: HashSet<u32> = HashSet::new();
        let mut chased = false;

        for threat in &view.threats {
            // Merged threats have no id; key pursuit on a component id.
            let id = match threat.id.or_else(|| threat.absorbed.first().copied()) {
                Some(id) => id,
                None => continue,
            };
            let mut closing = false;
            for cell in &view.mine {
                let mass = mass_of(cell);
                if self.grown_for(threat, cell) < mass * THREAT_RATIO {
                    continue;
                }
                if self.covered(view, cell, threat) {
                    continue;
                }
                let gap = span(threat.x, threat.y, cell.x, cell.y) - threat.size - cell.size;
                if gap > HUNT_RANGE {
                    continue;
                }
                // Compare against theoretical walking speed, not only the
                // measured speed: a stationary bot is still being chased.
                let ours = measured.max(walk_speed(cell.size));
                if self.closing_on(threat, cell) > ours * HUNT_CLOSING {
                    closing = true;
                    break;
                }
            }
            if !closing {
                continue;
            }
            seen.insert(id);
            let since = *self.pursuit.entry(id).or_insert(now);
            if now - since >= HUNT_SUSTAIN {
                chased = true;
            }
        }
        self.pursuit.retain(|id, _| seen.contains(id));

        if chased {
            self.hunted_at = now;
        }
        chased || (now - self.hunted_at < HIDE_HOLD && self.near_threat(view, HUNT_RANGE))
    }

    pub fn near_threat(&self, view: &View, range: f64) -> bool {
        for threat in &view.threats {
            for cell in &view.mine {
                let mass = mass_of(cell);
                if self.grown_for(threat, cell) < mass * THREAT_RATIO {
                    continue;
                }
                let gap = span(threat.x, threat.y, cell.x, cell.y) - threat.size - cell.size;
                if gap <= range {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Rect;

    fn cell(id: u32, x: f64, y: f64, size: f64) -> AposCell {
        let mut cell = AposCell::default();
        cell.id = id;
        cell.x = x;
        cell.y = y;
        cell.size = size;
        cell
    }

    #[test]
    fn mouthfuls_include_the_radius_boundary_and_exclude_outside() {
        let bot = AposBot::new();
        let mut view = View::default();
        view.big = cell(99, 0.0, 0.0, 10.0);
        view.food = vec![
            cell(1, 0.0, 0.0, 10.0),
            cell(2, 10.0, 0.0, 10.0),
            cell(3, 10.0001, 0.0, 10.0),
            cell(4, 6.0, 8.0, 10.0),
        ];
        let mouthful = bot.mouthfuls(&view);
        assert_eq!(mouthful(&view.food[0]), 3.0);
    }

    #[test]
    fn room_along_and_point_follow_the_known_map_edge() {
        let bot = AposBot::new();
        let mut world = AposWorld::default();
        assert_eq!(
            bot.room_along(&cell(1, 0.0, 0.0, 10.0), 1.0, 0.0, &world),
            f64::INFINITY
        );

        world.border_seen = true;
        world.border = Some(Rect {
            minX: -100.0,
            minY: -100.0,
            maxX: 100.0,
            maxY: 100.0,
        });
        let at_edge = cell(1, 90.0, 0.0, 10.0);
        assert_eq!(bot.room_along(&at_edge, 1.0, 0.0, &world), 0.0);
        assert_eq!(bot.room_along(&at_edge, -1.0, 0.0, &world), 180.0);
        assert_eq!(bot.room_along(&at_edge, 0.0, 1.0, &world), 90.0);

        let mut view = View::default();
        view.centre_x = 90.0;
        view.centre_y = 0.0;
        view.big = at_edge;
        let mut bot = AposBot::new();
        assert_eq!(bot.point(&view, 1.0, 0.0, 100.0, &world), (80.0, 80.0));
        assert_eq!(bot.slide_y, 1.0);
    }

    #[test]
    fn rank_keeps_a_near_tie_but_takes_a_clear_winner() {
        let mut bot = AposBot::new();
        let view = View::default();
        bot.heading = Some(10);
        bot.gain[5] = 1.0;
        assert_eq!(bot.rank(&view), 10);
        bot.heading = None;
        assert_eq!(bot.rank(&view), 5);
    }

    #[test]
    fn commit_keeps_the_held_target_through_a_small_advantage() {
        let mut bot = AposBot::new();
        let mut view = View::default();
        view.big = cell(99, 0.0, 0.0, 10.0);
        view.food = vec![cell(1, 500.0, 0.0, 10.0), cell(2, 300.0, 0.0, 10.0)];
        bot.target_id = Some(1);
        bot.target_since = 42.0;
        let held = bot.commit(&view, 1.0, 0.0, 100.0).unwrap();
        assert_eq!(held.id, Some(1));
        assert_eq!(bot.target_since, 42.0);

        view.food[1].x = 250.0;
        let switched = bot.commit(&view, 1.0, 0.0, 100.0).unwrap();
        assert_eq!(switched.id, Some(2));
        assert_eq!(bot.target_since, 100.0);
    }

    #[test]
    fn main_loop_without_cells_resets_transient_state() {
        let world = AposWorld::default();
        let mut bot = AposBot::new();
        bot.state = "hunt";
        bot.cell_count = 3;
        bot.detour = Some(4);
        bot.pursuit.insert(7, 123.0);
        bot.target_id = Some(9);
        bot.hunted_at = 77.0;
        bot.pending_split = true;
        bot.pending_eject = true;
        let tick = bot.main_loop(&world, 100.0);
        assert!(tick.destination.is_none());
        assert!(!tick.split && !tick.eject);
        assert_eq!(bot.state, "roam");
        assert_eq!(bot.cell_count, 0);
        assert!(bot.target.is_none() && bot.target_id.is_none());
        assert!(bot.detour.is_none());
        assert_eq!(bot.hunted_at, 100.0 - HIDE_HOLD);
        assert!(bot.pursuit.is_empty());
    }

    #[test]
    fn commit_excludes_split_jump_zone_except_for_the_baited_threat() {
        let mut view = View::default();
        view.big = cell(99, 0.0, 0.0, 50.0);
        view.centre_x = 0.0;
        view.centre_y = 0.0;
        view.food = vec![cell(1, 650.0, 0.0, 10.0)];
        view.zones = vec![Zone {
            x: 500.0,
            y: 0.0,
            r2: 100.0 * 100.0,
            jump2: 400.0 * 400.0,
            appetite: 1.0,
            threat_id: Some(7),
        }];
        // Food is outside the mouth zone but inside the jump zone. Note
        // shunned() alone would only discount it.
        let mut bot = AposBot::new();
        assert!(bot.commit(&view, 1.0, 0.0, 100.0).is_none());
        // Deliberately baiting that threat is the explicit exception.
        bot.bait_id = Some(7);
        assert!(bot.commit(&view, 1.0, 0.0, 100.0).is_some());
    }

    #[test]
    fn clear_heading_with_no_clear_direction_holds_position() {
        let mut bot = AposBot::new();
        let ours = cell(1, 0.0, 0.0, 50.0);
        let threat_at = |id: u32, x: f64, y: f64| Enemy {
            id: Some(id),
            has_cell: true,
            x,
            y,
            size: 200.0,
            mass: 400.0,
            grown: 400.0,
            ..Enemy::default()
        };
        let view = View {
            mine: vec![ours.clone()],
            big: ours,
            big_mass: 25.0,
            centre_x: 0.0,
            centre_y: 0.0,
            threats: vec![
                threat_at(2, 300.0, 0.0),
                threat_at(3, -300.0, 0.0),
                threat_at(4, 0.0, 300.0),
                threat_at(5, 0.0, -300.0),
            ],
            ..View::default()
        };
        bot.risk = [10.0; 64];
        bot.risk[32] = 1.0;
        let world = AposWorld::default();
        let (heading, reach) = bot.clear_heading(&view, 0, 500.0, &world);
        assert_eq!(reach, 0.0);
        assert_eq!(heading, 32);
    }

    #[test]
    fn chased_detects_pursuit_while_stationary() {
        let mut bot = AposBot::new();
        let ours = cell(1, 0.0, 0.0, 50.0);
        let threat = Enemy {
            id: Some(2),
            has_cell: true,
            x: -300.0,
            y: 0.0,
            size: 100.0,
            mass: 100.0,
            grown: 100.0,
            vx: 0.5,
            vy: 0.0,
            ..Enemy::default()
        };
        let view = View {
            mine: vec![ours.clone()],
            big: ours,
            big_mass: 25.0,
            threats: vec![threat],
            ..View::default()
        };
        // No measured speed for our cell at all.
        assert!(!bot.chased(&view, 10_000.0));
        assert!(bot.chased(&view, 10_000.0 + HUNT_SUSTAIN));
    }
}
