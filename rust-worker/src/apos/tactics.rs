//! A faithful pure-Rust port of AposBot 6.0.0's split and virus-shot tactics.
//!
//! References are to `vendor/aposbot.user.js`: `planSplit` starts at line
//! 5455 and `popLine` ends the block at line 6198. Side effects mirror the
//! JavaScript: a split or a pellet is requested by setting the bot's pending
//! flags, which the steering loop turns into protocol packets.

use super::*;

/// Where a prey cell will be when a split reaches it (`lead`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lead {
    pub x: f64,
    pub y: f64,
    pub mass: f64,
}

/// The straight cell-virus-enemy line (`popLine`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub ux: f64,
    pub uy: f64,
    pub align: f64,
}

/// JavaScript's `Math.sqrt(value) || 1`: zero and NaN fall back to one.
#[inline]
fn sqrt_or_one(square: f64) -> f64 {
    let root = square.sqrt();
    if root == 0.0 || root.is_nan() {
        1.0
    } else {
        root
    }
}

impl AposBot {
    // --------------------------------------------------------- the splits

    /// `planSplit(view, now, pressure)`: the best split onto prey, if any.
    pub fn plan_split(
        &mut self,
        view: &View,
        now: f64,
        pressure: f64,
        world: &AposWorld,
    ) -> Option<(f64, f64)> {
        self.ensure_clock(now);
        if !self.aggressive {
            return None;
        }
        if pressure > AGGRO_PRESSURE {
            return None;
        }
        if now - self.split_at < SPLIT_COOLDOWN {
            return None;
        }
        if view.mine.len() as f64 > SPLIT_MAX_CELLS {
            return None;
        }
        // Protocol assumption: one split command splits every eligible
        // cell. Keep the projected count within the cap and check every
        // landing spot in split_is_safe, not only the big cell's.
        let splitting = view
            .mine
            .iter()
            .filter(|cell| mass_of(cell) >= SPLIT_MIN_MASS)
            .count();
        if view.mine.len() + splitting > MAX_CELLS as usize {
            return None;
        }

        let cell = &view.big;
        let mass = view.big_mass;
        if mass < SPLIT_MIN_MASS * 2.0 {
            return None;
        }

        // A half's throw carries its centre 710 from ours and its mouth
        // reaches its own radius past that.
        let half = size_of(mass / 2.0);
        let range = half + SPLIT_REACH * SPLIT_TRUST;
        let ours = self.our_speed(view);
        let mut best: Option<Lead> = None;
        let mut best_score = 0.0;
        for entry in &view.prey {
            if entry.protected {
                continue;
            }
            if mass / 2.0 < entry.grown * SPLIT_KILL_RATIO {
                continue;
            }
            let target = self.lead(entry, cell);
            let distance = span(target.x, target.y, cell.x, cell.y);
            if distance > range {
                continue;
            }
            // Something standing still a step away can be walked onto.
            let entry_speed = entry.id.map_or(0.0, |id| self.speed_of(id));
            if ours > 0.0
                && entry_speed < ours * SPLIT_CHASE
                && distance - cell.size < ours * SPLIT_WALK
            {
                continue;
            }
            // Aiming at it moves every cell we own at it.
            if self.crosses(view, target.x, target.y) {
                continue;
            }
            if !self.split_is_safe(view, cell, &target) {
                continue;
            }
            let haul = self.haul(view, entry, &target, half, mass);
            if haul < mass * SPLIT_WORTH {
                continue;
            }
            let score = haul / (distance + 200.0);
            if score > best_score {
                best_score = score;
                best = Some(target);
            }
        }
        let best = best?;

        let dx = best.x - cell.x;
        let dy = best.y - cell.y;
        let length = sqrt_or_one(dx * dx + dy * dy);
        let aim_x = world.point_x - cell.x;
        let aim_y = world.point_y - cell.y;
        let aim_length = sqrt_or_one(aim_x * aim_x + aim_y * aim_y);
        let aligned = (dx * aim_x + dy * aim_y) / (length * aim_length) > SPLIT_ALIGN;

        if aligned {
            self.pending_split = true;
            self.split_at = now;
            self.state = "split";
        } else {
            self.state = "hunt";
        }
        // Past the target, so the pieces carry through it rather than
        // pulling up on top of it.
        Some((
            cell.x + (dx / length) * range,
            cell.y + (dy / length) * range,
        ))
    }

    /// What a half landing on `entry` would eat: it, and every other prey
    /// cell a half beats whose centre lies inside the landing half.
    pub fn haul(&self, view: &View, entry: &Enemy, target: &Lead, half: f64, mass: f64) -> f64 {
        // The half flies SPLIT_REACH past our centre toward the target, so
        // the haul is what lies in that flight corridor and around the
        // actual landing spot, not only around the prey centre.
        let cell = &view.big;
        let dx = target.x - cell.x;
        let dy = target.y - cell.y;
        let length = sqrt_or_one(dx * dx + dy * dy);
        let landing_x = cell.x + (dx / length) * SPLIT_REACH;
        let landing_y = cell.y + (dy / length) * SPLIT_REACH;
        let mut total = entry.mass;
        for other in &view.prey {
            // JavaScript skips the same object (`other === entry`). Prefer id
            // equality for distinct clones, but never collapse two id-less
            // synthetic entries onto each other.
            if other.id == entry.id && (other.id.is_some() || std::ptr::eq(other, entry)) {
                continue;
            }
            if other.protected {
                continue;
            }
            if mass / 2.0 < other.grown * SPLIT_KILL_RATIO {
                continue;
            }
            let in_corridor =
                distance_to_segment(other.x, other.y, cell.x, cell.y, landing_x, landing_y) < half;
            let at_landing = span(other.x, other.y, landing_x, landing_y) < half;
            if in_corridor || at_landing {
                total += other.mass;
            }
        }
        total
    }

    /// Where a target will be by the time a split gets there.
    pub fn lead(&self, entry: &Enemy, cell: &AposCell) -> Lead {
        if entry.vx == 0.0 && entry.vy == 0.0 {
            return Lead {
                x: entry.x,
                y: entry.y,
                mass: entry.mass,
            };
        }
        let distance = span(entry.x, entry.y, cell.x, cell.y);
        // A split covers its 710 in about a second.
        let ahead = ((distance / SPLIT_REACH) * 1000.0).min(1000.0);
        Lead {
            x: entry.x + entry.vx * ahead,
            y: entry.y + entry.vy * ahead,
            mass: entry.mass,
        }
    }

    /// Whether both halves survive it: nothing that eats a half within reach
    /// of where one lands or where the other stays, and no virus in the
    /// flight path.
    pub fn split_is_safe(&self, view: &View, cell: &AposCell, target: &Lead) -> bool {
        // Direction is set by the big cell aiming at the target. Every
        // eligible cell then flies SPLIT_REACH in that direction, often
        // past the prey, so safety is judged at each actual landing spot
        // and along each flight corridor.
        let dx = target.x - cell.x;
        let dy = target.y - cell.y;
        let length = sqrt_or_one(dx * dx + dy * dy);
        let (ux, uy) = (dx / length, dy / length);
        let fallback;
        let own_cells: &[AposCell] = if view.mine.is_empty() {
            fallback = [cell.clone()];
            &fallback
        } else {
            &view.mine
        };
        for own in own_cells {
            if mass_of(own) < SPLIT_MIN_MASS {
                continue;
            }
            let half = mass_of(own) / 2.0;
            let half_size = size_of(half);
            let landing_x = own.x + ux * SPLIT_REACH;
            let landing_y = own.y + uy * SPLIT_REACH;
            for enemy in &view.enemies {
                if enemy.grown < half * THREAT_RATIO {
                    continue;
                }
                let splits = enemy.grown > half * SPLIT_THREAT_RATIO;
                let reach = enemy.size
                    + own.size
                    + THREAT_MARGIN
                    + SPLIT_CAUTION
                    + if splits { SPLIT_REACH } else { 0.0 };
                let landing = span(enemy.x, enemy.y, landing_x, landing_y);
                let behind = span(enemy.x, enemy.y, own.x, own.y);
                if landing < reach || behind < reach {
                    return false;
                }
                // Flight corridor: an enemy whose mouth the flying half
                // passes through, even if the landing spot itself is clear.
                let corridor =
                    distance_to_segment(enemy.x, enemy.y, own.x, own.y, landing_x, landing_y);
                if corridor < enemy.size + half_size + THREAT_MARGIN {
                    return false;
                }
            }
            if half > VIRUS_MASS * EAT_RATIO {
                for virus in &view.viruses {
                    let gap =
                        distance_to_segment(virus.x, virus.y, own.x, own.y, landing_x, landing_y);
                    if gap < virus.size + half_size * 0.5 {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Drop expired tactic memory and cap its size, so long runs with
    /// ever-changing ids do not grow these maps without bound.
    pub fn prune_tactic_memory(&mut self, now: f64) {
        const CAP: usize = 256;
        self.fed_viruses
            .retain(|_, record| now - record.at <= FEED_MEMORY);
        if self.fed_viruses.len() > CAP {
            let mut by_age: Vec<(u32, f64)> =
                self.fed_viruses.iter().map(|(id, r)| (*id, r.at)).collect();
            by_age.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (id, _) in by_age.iter().take(self.fed_viruses.len() - CAP) {
                self.fed_viruses.remove(id);
            }
        }
        self.stage_rest.retain(|_, rest| *rest > now);
        if self.stage_rest.len() > CAP {
            let mut by_expiry: Vec<(u32, f64)> = self
                .stage_rest
                .iter()
                .map(|(id, rest)| (*id, *rest))
                .collect();
            by_expiry.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (id, _) in by_expiry.iter().take(self.stage_rest.len() - CAP) {
                self.stage_rest.remove(id);
            }
        }
    }

    // ----------------------------------------------------- the virus shot

    /// Feeding a virus. One cell only, since every eject is from every cell
    /// we own. Exact gate order and side effects of JavaScript `planPop`.
    pub fn plan_pop(&mut self, view: &View, now: f64, world: &AposWorld) -> Option<(f64, f64)> {
        self.ensure_clock(now);
        self.prune_tactic_memory(now);
        if !self.aggressive || view.mine.len() > 1 {
            self.feeding = None;
            self.staging = None;
            return None;
        }
        if let Some(feeding) = self.feeding.clone() {
            let held = self.hold_pop(view, now, world);
            if held.is_some() {
                return held;
            }
            // A dropped feed rests its target and does not rescan in the
            // same tick, so a flickering line cannot recreate the same
            // feeding with a fresh timeout over and over.
            self.stage_rest.insert(feeding.enemy, now + POP_STAGE_REST);
            self.feeding = None;
            return None;
        }
        // A walk already under way holds through the same contact a feed
        // does, and whoever it was for is rested when it drops.
        let limit = if self.staging.is_some() {
            POP_CONTACT_HOLD
        } else {
            POP_CONTACT
        };
        if self.raw_contact.max(self.contact) > limit
            || view.total < POP_MIN_MASS + VIRUS_FEED as f64 * EJECT_COST
            || view.big_mass < SPLIT_MIN_MASS * 2.0
        {
            self.rest_stage(now);
            return None;
        }

        // Already on the way round one.
        if self.staging.is_some() {
            let walk = self.hold_station(view, now, world);
            if walk.is_some() {
                return walk;
            }
            self.rest_stage(now);
        }

        // Every virus against every player, scanned at most once per
        // POP_SCAN milliseconds.
        if now - self.pop_scan < POP_SCAN {
            return None;
        }
        self.pop_scan = now;

        if let Some((virus, enemy)) = self.find_pop(view, now) {
            let enemy_id = enemy.id?;
            let fed = self.fed_into(virus.id, now);
            self.feeding = Some(Feeding {
                virus: virus.id,
                enemy: enemy_id,
                fed,
                last: now - EJECT_INTERVAL,
                since: now,
            });
            return self.hold_pop(view, now, world);
        }

        if let Some((virus, enemy)) = self.find_station(view, now) {
            let enemy_id = enemy.id?;
            self.staging = Some(Staging {
                virus: virus.id,
                enemy: enemy_id,
                since: now,
            });
            let walk = self.hold_station(view, now, world);
            if walk.is_some() {
                return walk;
            }
            self.rest_stage(now);
            return None;
        }
        None
    }

    /// Gives up the walk round a virus, and leaves whoever it was for alone
    /// for a while. A walk that made its line is already a feed.
    pub fn rest_stage(&mut self, now: f64) {
        if let Some(staging) = self.staging.as_ref() {
            self.stage_rest.insert(staging.enemy, now + POP_STAGE_REST);
        }
        self.staging = None;
        self.feeding = None;
    }

    /// Somebody worth a virus: big enough for one to break, and not
    /// something a split of ours would simply eat.
    pub fn pop_worthy(&mut self, view: &View, enemy: &Enemy, now: f64) -> bool {
        if enemy.protected {
            return false;
        }
        let id = match enemy.id {
            Some(id) => id,
            None => return false,
        };
        if enemy.mass < POP_MIN_ENEMY {
            return false;
        }
        if view.big_mass / 2.0 >= enemy.grown * SPLIT_KILL_RATIO {
            return false;
        }
        let rest = match self.stage_rest.get(&id) {
            Some(rest) => *rest,
            None => return true,
        };
        if now < rest {
            return false;
        }
        self.stage_rest.remove(&id);
        true
    }

    /// Walking round a virus until it stands between us and somebody too
    /// big to fight.
    ///
    /// `world` is threaded here because making the line immediately starts
    /// an ordinary feed, which needs the live pointer for its eject aim.
    pub fn hold_station(&mut self, view: &View, now: f64, world: &AposWorld) -> Option<(f64, f64)> {
        let staging = self.staging.clone()?;
        if now - staging.since > POP_STAGE_TIMEOUT {
            return None;
        }

        let virus = view
            .viruses
            .iter()
            .find(|cell| cell.id == staging.virus)?
            .clone();
        let enemy = view
            .enemies
            .iter()
            .find(|entry| entry.id == Some(staging.enemy))?
            .clone();

        let cell = &view.big;
        if self.pop_line(cell, &virus, &enemy).is_some() {
            // Made. From here it is an ordinary feed.
            let fed = self.fed_into(virus.id, now);
            self.feeding = Some(Feeding {
                virus: virus.id,
                enemy: staging.enemy,
                fed,
                last: now - EJECT_INTERVAL,
                since: now,
            });
            self.staging = None;
            return self.hold_pop(view, now, world);
        }

        if span(virus.x, virus.y, enemy.x, enemy.y) > POP_RANGE {
            return None;
        }
        let stand = cell.size + virus.size + POP_STANDOFF;
        if stand > EJECT_REACH {
            return None;
        }

        let here = (cell.y - virus.y).atan2(cell.x - virus.x);
        let want = (virus.y - enemy.y).atan2(virus.x - enemy.x);
        let mut turn = want - here;
        while turn > std::f64::consts::PI {
            turn -= std::f64::consts::PI * 2.0;
        }
        while turn < -std::f64::consts::PI {
            turn += std::f64::consts::PI * 2.0;
        }
        if turn > POP_ARC {
            turn = POP_ARC;
        } else if turn < -POP_ARC {
            turn = -POP_ARC;
        }

        // A shorter step when the long one would take a piece of ours
        // through something, since giving up the whole setup over one
        // crowded frame is how a plan that takes seconds never finishes.
        for share in [1.0_f64, 0.5, 0.25] {
            let angle = here + turn * share;
            let x = virus.x + angle.cos() * stand;
            let y = virus.y + angle.sin() * stand;
            if self.shunned(view, x, y) <= 0.0 {
                continue;
            }
            if self.crosses(view, x, y) {
                continue;
            }
            self.state = "stage";
            return Some((x, y));
        }
        None
    }

    /// A virus with somebody worth firing it at behind it, near enough to
    /// be worth walking round.
    pub fn find_station(&mut self, view: &View, now: f64) -> Option<(AposCell, Enemy)> {
        let cell = &view.big;
        let mut best: Option<(AposCell, Enemy)> = None;
        let mut best_score = 0.0;
        for virus in &view.viruses {
            let walk = span(virus.x, virus.y, cell.x, cell.y);
            if walk > POP_WALK {
                continue;
            }
            if cell.size + virus.size + POP_STANDOFF > EJECT_REACH {
                continue;
            }
            if self.dud(virus, now) {
                continue;
            }
            for enemy in &view.enemies {
                if !self.pop_worthy(view, enemy, now) {
                    continue;
                }
                let to_enemy = span(virus.x, virus.y, enemy.x, enemy.y);
                if to_enemy > POP_RANGE || to_enemy < enemy.size {
                    continue;
                }
                let score = enemy.mass / (walk + to_enemy + 400.0);
                if score > best_score {
                    best_score = score;
                    best = Some((virus.clone(), enemy.clone()));
                }
            }
        }
        best
    }

    /// Sitting on a virus that fits underneath us (and is therefore cover
    /// against anything big enough to want the meal) until a chaser commits,
    /// then stepping round to the far side.
    pub fn plan_lure(&mut self, view: &View, now: f64) -> Option<(f64, f64)> {
        self.ensure_clock(now);
        // An active lure that loses its virus or its mark rests instead of
        // silently restarting with a fresh timeout when conditions flicker
        // back. Merely searching (no active lure) never rests.
        let was_luring = self.luring.is_some();
        if !self.aggressive || view.mine.len() != 1 || now < self.lure_rest {
            if was_luring && now >= self.lure_rest {
                self.lure_rest = now + LURE_REST;
            }
            self.luring = None;
            return None;
        }

        let cell = &view.big;
        let fits = |virus: &AposCell| -> bool {
            cell.size >= virus.size && view.big_mass <= mass_of(virus) * EAT_RATIO
        };

        let mut virus: Option<AposCell> = None;
        if let Some(luring) = self.luring.clone() {
            if now - luring.since > LURE_TIMEOUT {
                // Nobody took it. Rest rather than simply dropping it.
                self.lure_rest = now + LURE_REST;
                self.luring = None;
            } else {
                virus = view.viruses.iter().find(|v| v.id == luring.virus).cloned();
                if virus.is_none() {
                    self.lure_rest = now + LURE_REST;
                    self.luring = None;
                    return None;
                }
            }
        }
        if virus.is_none() {
            virus = self.nearest_virus(view, LURE_WALK, Some(&fits));
        }
        let virus = match virus {
            Some(virus) if fits(&virus) => virus,
            _ => {
                if was_luring {
                    self.lure_rest = now + LURE_REST;
                }
                self.luring = None;
                return None;
            }
        };

        // Somebody worth standing still for: big enough to want us, and big
        // enough to come apart on what we are standing on.
        let bite = mass_of(&virus) * EAT_RATIO;
        let mut mark: Option<&Enemy> = None;
        let mut closest = LURE_RANGE;
        for threat in &view.threats {
            if threat.mass <= bite {
                continue;
            }
            if self.closing_on(threat, cell) < LURE_CLOSING {
                continue;
            }
            let gap = span(threat.x, threat.y, cell.x, cell.y) - threat.size - cell.size;
            if gap >= closest {
                continue;
            }
            mark = Some(threat);
            closest = gap;
        }
        let mark = match mark {
            Some(mark) => mark,
            None => {
                if was_luring {
                    self.lure_rest = now + LURE_REST;
                }
                self.luring = None;
                return None;
            }
        };

        if self.luring.is_none() {
            self.luring = Some(Luring {
                virus: virus.id,
                since: now,
            });
        }
        self.state = "lure";

        if closest < LURE_BAIL {
            let dx = virus.x - mark.x;
            let dy = virus.y - mark.y;
            let away = sqrt_or_one(dx * dx + dy * dy);
            let step = virus.size + cell.size + LURE_CLEAR;
            Some((virus.x + (dx / away) * step, virus.y + (dy / away) * step))
        } else {
            Some((virus.x, virus.y))
        }
    }

    /// Sitting in a virus that covers us, when something that could eat us
    /// is chasing.
    pub fn plan_hide(&mut self, view: &View) -> Option<(f64, f64)> {
        if view.big_mass > VIRUS_MASS * EAT_RATIO {
            return None;
        }
        if !self.being_chased {
            return None;
        }
        // Every one of them, not merely one of them. A virus stops what is
        // too big for it and nothing else.
        for threat in &view.threats {
            for cell in &view.mine {
                if self.grown_for(threat, cell) < mass_of(cell) * THREAT_RATIO {
                    continue;
                }
                if threat.mass <= VIRUS_MASS * EAT_RATIO {
                    return None;
                }
            }
        }

        let best = self.nearest_virus(view, HIDE_RANGE, None)?;
        self.state = "hide";
        Some((best.x, best.y))
    }

    /// Pouring the pieces into the biggest one: a big cell that is one pour
    /// short of a split on somebody, or of outweighing somebody it could not
    /// eat.
    /// Net mass the big cell gains from pouring, modelling that one eject
    /// command makes *every* owned cell eject: the big cell's own pellet
    /// is counted as a loss with no recovery, far cells lose mass without
    /// contributing, and pouring stops as soon as any cell would fall to
    /// or below the keep mass. Returns 0 when the net is not positive.
    pub fn pour_net_gain(&self, view: &View) -> f64 {
        let big = &view.big;
        if view.mine.iter().any(|cell| mass_of(cell) <= POUR_KEEP) {
            return 0.0;
        }
        let contributing: Vec<bool> = view
            .mine
            .iter()
            .map(|cell| {
                cell.id != big.id
                    && span(cell.x, cell.y, big.x, big.y) - cell.size - big.size <= POUR_REACH
            })
            .collect();
        let mut masses: Vec<f64> = view.mine.iter().map(mass_of).collect();
        let mut gain = 0.0;
        loop {
            if masses.iter().any(|mass| *mass <= POUR_KEEP) {
                break;
            }
            let mut round_gain = -EJECT_COST;
            for (i, cell) in view.mine.iter().enumerate() {
                masses[i] -= EJECT_COST;
                if contributing[i] && cell.id != big.id {
                    round_gain += EJECT_COST * FEED_SHARE;
                }
            }
            if round_gain <= 0.0 {
                break;
            }
            gain += round_gain;
            // The big cell also shrank by its own eject; account for the
            // pellets it absorbed so later rounds see its true mass.
            if let Some(index) = view.mine.iter().position(|cell| cell.id == big.id) {
                masses[index] += round_gain + EJECT_COST;
            }
        }
        gain.max(0.0)
    }

    pub fn plan_pour(
        &mut self,
        view: &View,
        now: f64,
        pressure: f64,
        world: &AposWorld,
    ) -> Option<(f64, f64)> {
        self.ensure_clock(now);
        let was_pouring = self.pouring.is_some();
        if !self.aggressive
            || view.mine.len() < 3
            || self.merge_left < POUR_MERGE_FAR
            || now < self.pour_rest
            || pressure > POUR_PRESSURE
            || self.raw_contact.max(self.contact) > 0.0
        {
            // An interrupted pour rests instead of restarting with a
            // fresh timeout when the gate flickers back.
            if was_pouring && now >= self.pour_rest {
                self.pour_rest = now + POUR_REST;
            }
            self.pouring = None;
            return None;
        }
        let big = &view.big;
        let pour = self.pour_net_gain(view);
        if pour < view.big_mass * POUR_WORTH {
            if was_pouring {
                self.pour_rest = now + POUR_REST;
            }
            self.pouring = None;
            return None;
        }

        if self.pour_for(view, view.big_mass + pour).is_none() {
            if was_pouring {
                self.pour_rest = now + POUR_REST;
            }
            self.pouring = None;
            return None;
        }

        if self.pouring.is_none() {
            self.pouring = Some(Pouring {
                since: now,
                last: now - EJECT_INTERVAL,
            });
        }
        let since = self.pouring.as_ref().map_or(now, |pouring| pouring.since);
        if now - since > POUR_TIMEOUT {
            self.pouring = None;
            self.pour_rest = now + POUR_REST;
            return None;
        }
        // The pellets go wherever the pointer is, so nothing is thrown until
        // it is already on the big cell.
        let on_big = span(world.point_x, world.point_y, big.x, big.y) < big.size;
        let last = self.pouring.as_ref().map_or(0.0, |pouring| pouring.last);
        if on_big && now - last >= EJECT_INTERVAL {
            self.pending_eject = true;
            if let Some(pouring) = self.pouring.as_mut() {
                pouring.last = now;
            }
        }
        self.state = "pour";
        Some((big.x, big.y))
    }

    /// Somebody the big cell could take once it had the pour, and could not
    /// take now: prey a half would then beat, or a player it would then
    /// outweigh.
    pub fn pour_for(&self, view: &View, poured: f64) -> Option<Enemy> {
        let mut best: Option<&Enemy> = None;
        let mut closest = PREY_REACH;
        for entry in &view.enemies {
            if entry.protected {
                continue;
            }
            let distance = span(entry.x, entry.y, view.big.x, view.big.y);
            if distance >= closest {
                continue;
            }
            let split_now = view.big_mass / 2.0 >= entry.grown * SPLIT_KILL_RATIO;
            let split_then = poured / 2.0 >= entry.grown * SPLIT_KILL_RATIO;
            let eat_now = view.big_mass >= entry.grown * PREY_RATIO;
            let eat_then = poured >= entry.grown * PREY_RATIO;
            if (split_then && !split_now) || (eat_then && !eat_now) {
                best = Some(entry);
                closest = distance;
            }
        }
        best.cloned()
    }

    /// The nearest virus no cell of ours has to swim through anything for.
    pub fn nearest_virus(
        &self,
        view: &View,
        range: f64,
        ok: Option<&dyn Fn(&AposCell) -> bool>,
    ) -> Option<AposCell> {
        let cell = &view.big;
        let mut best: Option<AposCell> = None;
        let mut best_distance = range;
        for virus in &view.viruses {
            let distance = span(virus.x, virus.y, cell.x, cell.y);
            if distance >= best_distance {
                continue;
            }
            if let Some(ok) = ok {
                if !ok(virus) {
                    continue;
                }
            }
            if self.crosses(view, virus.x, virus.y) {
                continue;
            }
            best = Some(virus.clone());
            best_distance = distance;
        }
        best
    }

    /// Keeps feeding while the line holds, and gives up when it does not.
    pub fn hold_pop(&mut self, view: &View, now: f64, world: &AposWorld) -> Option<(f64, f64)> {
        let feeding = self.feeding.clone()?;
        if now - feeding.since > POP_TIMEOUT {
            return None;
        }
        if feeding.fed >= VIRUS_FEED {
            return None;
        }
        if self.raw_contact.max(self.contact) > POP_CONTACT_HOLD {
            return None;
        }
        if view.total < POP_MIN_MASS {
            return None;
        }

        let virus = view
            .viruses
            .iter()
            .find(|cell| cell.id == feeding.virus)?
            .clone();
        let enemy = view
            .enemies
            .iter()
            .find(|entry| entry.id == Some(feeding.enemy))?
            .clone();
        if enemy.protected {
            return None;
        }

        let cell = &view.big;
        let line = self.pop_line(cell, &virus, &enemy)?;

        // A pellet goes wherever the pointer is: no press until the aim is
        // on the line.
        let aim_x = world.point_x - cell.x;
        let aim_y = world.point_y - cell.y;
        let aim_length = sqrt_or_one(aim_x * aim_x + aim_y * aim_y);
        let aimed = (aim_x * line.ux + aim_y * line.uy) / aim_length >= POP_ALIGN;
        if aimed && now - feeding.last >= EJECT_INTERVAL {
            self.pending_eject = true;
            let fed = feeding.fed + 1;
            if let Some(active) = self.feeding.as_mut() {
                active.fed = fed;
                active.last = now;
            }
            self.fed_viruses
                .insert(virus.id, FedRecord { fed, at: now });
        }
        self.state = "pop";

        // Just outside our own cell, so the pellets go the right way while
        // the cell itself stays where it is.
        let hold = cell.size * 0.9;
        Some((cell.x + line.ux * hold, cell.y + line.uy * hold))
    }

    /// What a virus has had from us lately, which is where a feed on it
    /// carries on from. Nothing once the memory has lapsed.
    pub fn fed_into(&mut self, virus_id: u32, now: f64) -> u32 {
        self.prune_tactic_memory(now);
        let (fed, at) = match self.fed_viruses.get(&virus_id) {
            Some(entry) => (entry.fed, entry.at),
            None => return 0,
        };
        if now - at > FEED_MEMORY {
            self.fed_viruses.remove(&virus_id);
            return 0;
        }
        fed
    }

    /// A virus that has had the full feed and is still there will not fire.
    pub fn dud(&mut self, virus: &AposCell, now: f64) -> bool {
        self.fed_into(virus.id, now) >= VIRUS_FEED
    }

    /// The straightest us-virus-enemy line on the screen, if there is one.
    pub fn find_pop(&mut self, view: &View, now: f64) -> Option<(AposCell, Enemy)> {
        let cell = &view.big;
        let mut best: Option<(AposCell, Enemy)> = None;
        let mut best_align = POP_ALIGN;
        for virus in &view.viruses {
            if self.dud(virus, now) {
                continue;
            }
            for enemy in &view.enemies {
                if !self.pop_worthy(view, enemy, now) {
                    continue;
                }
                let line = match self.pop_line(cell, virus, enemy) {
                    Some(line) => line,
                    None => continue,
                };
                if line.align <= best_align {
                    continue;
                }
                best_align = line.align;
                best = Some((virus.clone(), enemy.clone()));
            }
        }
        best
    }

    /// Whether we can put a pellet in that virus and it in that player.
    pub fn pop_line(&self, cell: &AposCell, virus: &AposCell, enemy: &Enemy) -> Option<Line> {
        let dvx = virus.x - cell.x;
        let dvy = virus.y - cell.y;
        let to_virus = sqrt_or_one(dvx * dvx + dvy * dvy);
        if to_virus > EJECT_REACH {
            return None;
        }
        if to_virus < cell.size + virus.size + 40.0 {
            return None;
        }

        let dex = enemy.x - virus.x;
        let dey = enemy.y - virus.y;
        let to_enemy = sqrt_or_one(dex * dex + dey * dey);
        if to_enemy > POP_RANGE {
            return None;
        }

        // Far enough off that they cannot simply walk into us while we
        // stand there feeding.
        let gap = span(enemy.x, enemy.y, cell.x, cell.y);
        if gap < enemy.size + cell.size + 300.0 {
            return None;
        }

        let ux = dvx / to_virus;
        let uy = dvy / to_virus;
        let align = ux * (dex / to_enemy) + uy * (dey / to_enemy);
        if align < POP_ALIGN {
            return None;
        }
        Some(Line { ux, uy, align })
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

    fn enemy(id: u32, x: f64, y: f64, size: f64, mass: f64, grown: f64) -> Enemy {
        Enemy {
            id: Some(id),
            has_cell: true,
            x,
            y,
            size,
            mass,
            grown,
            ..Enemy::default()
        }
    }

    #[test]
    fn pop_line_checks_each_geometric_gate() {
        let bot = AposBot::new();
        let ours = cell(1, 0.0, 0.0, 100.0);
        let virus = cell(2, 500.0, 0.0, 100.0);
        let far = enemy(3, 1000.0, 0.0, 100.0, 100.0, 100.0);
        let line = bot.pop_line(&ours, &virus, &far).expect("clear line");
        assert!((line.ux - 1.0).abs() < 1e-12);
        assert!(line.uy.abs() < 1e-12);
        assert!((line.align - 1.0).abs() < 1e-12);

        // Under the 40-unit minimum gap from our edge to the virus.
        let too_close = cell(2, 200.0, 0.0, 100.0);
        assert!(bot.pop_line(&ours, &too_close, &far).is_none());
        // Too close to us to feed in safety: nearer than both radii + 300.
        let crawling = enemy(3, 540.0, 0.0, 200.0, 100.0, 100.0);
        assert!(bot.pop_line(&ours, &virus, &crawling).is_none());
        // Lateral target is not on the pellet line.
        let aside = enemy(3, 500.0, 500.0, 100.0, 100.0, 100.0);
        assert!(bot.pop_line(&ours, &virus, &aside).is_none());
        // Behind us is more than the eject reach.
        let behind_virus = cell(2, -661.0, 0.0, 100.0);
        assert!(bot
            .pop_line(
                &ours,
                &behind_virus,
                &enemy(3, 0.0, 500.0, 100.0, 100.0, 100.0)
            )
            .is_none());
    }

    #[test]
    fn plan_split_flags_only_when_aligned_and_aims_past_prey() {
        let mut bot = AposBot::new();
        let big = cell(1, 0.0, 0.0, 150.0);
        let prey = enemy(2, 300.0, 0.0, 70.0, 50.0, 50.0);
        let mut view = View {
            mine: vec![big.clone()],
            big: big.clone(),
            big_mass: mass_of(&big),
            small: big.clone(),
            small_mass: mass_of(&big),
            total: mass_of(&big),
            prey: vec![prey],
            ..View::default()
        };
        let mut world = AposWorld::default();
        world.point_x = 1000.0;
        world.point_y = 0.0;
        let now = 100_000.0;
        let range = size_of(view.big_mass / 2.0) + SPLIT_REACH * SPLIT_TRUST;

        let at = bot
            .plan_split(&view, now, 0.0, &world)
            .expect("aligned split");
        assert!(bot.pending_split);
        assert_eq!(bot.split_at, now);
        assert_eq!(bot.state, "split");
        assert!((at.0 - range).abs() < 1e-9 && at.1.abs() < 1e-9, "{at:?}");

        // Cooldown: same instant is refused.
        assert!(bot.plan_split(&view, now, 0.0, &world).is_none());

        // Misaligned pointer still commits to hunt but does not split.
        let mut bot = AposBot::new();
        world.point_x = 0.0;
        world.point_y = 1000.0;
        let at = bot
            .plan_split(&view, now, 0.0, &world)
            .expect("hunt destination");
        assert!(!bot.pending_split);
        // Clock initialised relative to the first tick, no split recorded.
        assert_eq!(bot.split_at, now - SPLIT_COOLDOWN);
        assert_eq!(bot.state, "hunt");
        assert!((at.0 - range).abs() < 1e-9 && at.1.abs() < 1e-9, "{at:?}");

        // Pressure above the aggression ceiling refuses outright.
        view.prey = vec![enemy(2, 300.0, 0.0, 70.0, 50.0, 50.0)];
        let mut bot = AposBot::new();
        world.point_y = 0.0;
        world.point_x = 1000.0;
        assert!(bot
            .plan_split(&view, now, AGGRO_PRESSURE + 0.001, &world)
            .is_none());
        assert_eq!(bot.state, "roam");
    }

    #[test]
    fn hold_pop_ejects_on_line_interval_and_remembers_feed() {
        let mut bot = AposBot::new();
        let ours = cell(1, 0.0, 0.0, 100.0);
        let virus = cell(2, 400.0, 0.0, 100.0);
        let mark = enemy(3, 1000.0, 0.0, 100.0, 200.0, 200.0);
        let view = View {
            mine: vec![ours.clone()],
            big: ours.clone(),
            big_mass: mass_of(&ours),
            total: 1000.0,
            viruses: vec![virus.clone()],
            enemies: vec![mark.clone()],
            ..View::default()
        };
        let mut world = AposWorld::default();
        world.point_x = 500.0;
        world.point_y = 0.0;
        bot.feeding = Some(Feeding {
            virus: 2,
            enemy: 3,
            fed: 0,
            last: 0.0,
            since: 1000.0,
        });

        let at = bot.hold_pop(&view, 1100.0, &world).expect("feeding holds");
        assert!(bot.pending_eject);
        assert_eq!(bot.state, "pop");
        assert!((at.0 - 90.0).abs() < 1e-9 && at.1.abs() < 1e-9, "{at:?}");
        let active = bot.feeding.as_ref().unwrap();
        assert_eq!(active.fed, 1);
        assert_eq!(active.last, 1100.0);
        assert_eq!(bot.fed_viruses.get(&2).unwrap().fed, 1);
        assert_eq!(bot.fed_viruses.get(&2).unwrap().at, 1100.0);

        // Inside EJECT_INTERVAL: still feeding, but no new shot.
        bot.pending_eject = false;
        assert!(bot.hold_pop(&view, 1150.0, &world).is_some());
        assert!(!bot.pending_eject);
        assert_eq!(bot.feeding.as_ref().unwrap().fed, 1);

        // Uneatable alignment: pointer off the line, holds position, no shot.
        bot.pending_eject = false;
        world.point_y = 500.0;
        assert!(bot.hold_pop(&view, 1300.0, &world).is_some());
        assert!(!bot.pending_eject);
        assert_eq!(bot.feeding.as_ref().unwrap().fed, 1);

        // Full feed memory makes the virus a dud, and stale memory lapses.
        bot.fed_viruses.insert(
            2,
            FedRecord {
                fed: VIRUS_FEED,
                at: 2000.0,
            },
        );
        assert!(bot.dud(&virus, 2000.0 + FEED_MEMORY));
        assert_eq!(bot.fed_into(2, 2000.0 + FEED_MEMORY), VIRUS_FEED);
        assert_eq!(bot.fed_into(2, 2000.0 + FEED_MEMORY + 1.0), 0);
        assert!(!bot.fed_viruses.contains_key(&2));
        assert!(!bot.dud(&virus, 2000.0 + FEED_MEMORY + 1.0));
    }

    #[test]
    fn plan_pop_refusals_and_scan_throttle_match_reference_order() {
        let ours = cell(1, 0.0, 0.0, 150.0);
        let mut view = View {
            mine: vec![ours.clone(), cell(9, 500.0, 0.0, 80.0)],
            big: ours.clone(),
            big_mass: mass_of(&ours),
            total: 1000.0,
            ..View::default()
        };
        let world = AposWorld::default();
        let mut bot = AposBot::new();
        bot.feeding = Some(Feeding {
            virus: 2,
            enemy: 3,
            fed: 1,
            last: 0.0,
            since: 0.0,
        });
        bot.staging = Some(Staging {
            virus: 2,
            enemy: 3,
            since: 0.0,
        });
        assert!(bot.plan_pop(&view, 5000.0, &world).is_none());
        assert!(bot.feeding.is_none() && bot.staging.is_none());

        // One cell: contact gate rests the stage target.
        view.mine.truncate(1);
        bot.staging = Some(Staging {
            virus: 2,
            enemy: 3,
            since: 0.0,
        });
        bot.contact = POP_CONTACT_HOLD + 0.001;
        assert!(bot.plan_pop(&view, 5000.0, &world).is_none());
        assert!(bot.staging.is_none() && bot.feeding.is_none());
        assert_eq!(bot.stage_rest.get(&3), Some(&(5000.0 + POP_STAGE_REST)));

        // Contact clear: scan is throttled by POP_SCAN between successful scans.
        bot.contact = 0.0;
        bot.stage_rest.clear();
        view.mine = vec![ours.clone()];
        assert!(bot.plan_pop(&view, 1000.0, &world).is_none());
        assert_eq!(bot.pop_scan, 1000.0);
        assert!(bot.plan_pop(&view, 1399.0, &world).is_none());
        assert_eq!(bot.pop_scan, 1000.0);
        assert!(bot.plan_pop(&view, 1400.0, &world).is_none());
        assert_eq!(bot.pop_scan, 1400.0);
    }

    #[test]
    fn pour_net_gain_charges_every_cell_that_ejects() {
        let bot = AposBot::new();
        // Big mass 400, two contributors mass 100 in reach, one far cell
        // mass 60 that ejects without contributing and limits the pour to
        // a single round before it falls below the keep mass.
        let big = cell(1, 0.0, 0.0, 200.0);
        let view = View {
            mine: vec![
                big.clone(),
                cell(2, 250.0, 0.0, 100.0),
                cell(3, -250.0, 0.0, 100.0),
                cell(4, 3000.0, 0.0, 77.46),
            ],
            big,
            big_mass: 400.0,
            ..View::default()
        };
        // One round: -18 (big) + 2 * 18 * 0.7 (contributors) = 7.2.
        let gain = bot.pour_net_gain(&view);
        assert!((gain - 7.2).abs() < 1e-9, "gain {gain}");

        // A single contributor cannot offset the big cell's own eject.
        let mut view = view;
        view.mine.truncate(2);
        view.mine.push(cell(4, 3000.0, 0.0, 100.0));
        assert_eq!(bot.pour_net_gain(&view), 0.0);

        // Any cell at or below the keep mass stops the pour entirely.
        view.mine[1] = cell(2, 250.0, 0.0, 70.0);
        assert_eq!(bot.pour_net_gain(&view), 0.0);
    }

    #[test]
    fn split_is_safe_checks_the_landing_spot_past_the_prey() {
        let bot = AposBot::new();
        let ours = cell(1, 0.0, 0.0, 150.0);
        let target = Lead {
            x: 300.0,
            y: 0.0,
            mass: 50.0,
        };
        // Enemy behind the prey, near where the half actually lands
        // (x = 710) but far from the prey centre itself.
        let behind = enemy(2, 1100.0, 0.0, 120.0, 144.0, 144.0);
        let view = View {
            mine: vec![ours.clone()],
            big: ours.clone(),
            big_mass: mass_of(&ours),
            enemies: vec![behind],
            ..View::default()
        };
        assert!(!bot.split_is_safe(&view, &ours, &target));

        // The same enemy far away from both prey and landing is safe.
        let mut view = view;
        view.enemies[0].x = 3000.0;
        assert!(bot.split_is_safe(&view, &ours, &target));
    }

    #[test]
    fn protected_players_are_not_pop_or_pour_targets() {
        let mut bot = AposBot::new();
        let ours = cell(1, 0.0, 0.0, 200.0);
        let mut mark = enemy(2, 500.0, 0.0, 187.0, 350.0, 350.0);
        mark.protected = true;
        let view = View {
            mine: vec![ours.clone()],
            big: ours,
            big_mass: 400.0,
            total: 400.0,
            enemies: vec![mark.clone()],
            ..View::default()
        };
        assert!(!bot.pop_worthy(&view, &mark, 1000.0));
        // Poured mass would newly outweigh the mark, but it is protected.
        assert!(bot.pour_for(&view, 600.0).is_none());
        let mut view = view;
        view.enemies[0].protected = false;
        assert!(bot.pour_for(&view, 600.0).is_some());
    }
}
