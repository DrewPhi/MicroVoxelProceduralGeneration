//! Spend one additional group's worth of native ticks on the whole
//! offscreen population. A turn lasts 1/4 s of that group's simulation
//! time. Elapsed time for appetite, alarms and family cycles includes
//! time spent queued. Contacts and voxel mutations require native checks.
use super::*;
use std::collections::{BTreeSet, VecDeque};

const TURN: u64 = 60;
type Bin = (i64, i64);
fn bin(p: DVec3) -> Bin {
    ((p.x / 128.).floor() as i64, (p.z / 128.).floor() as i64)
}

// A family tests its own members directly. Snapshot the other territories
// only when a delivery is due. Newborns in other territories
// reserve their space before the next family runs.
#[derive(Default)]
struct Occupants {
    player: Option<(DVec3, DVec3)>,
    bodies: Vec<(Key, DVec3, DVec3, f64)>,
}
impl Occupants {
    fn add(&mut self, key: Key, scene: &Scene, a: &Actor) {
        let (lo, hi) = a.damage.span().unwrap_or_else(|| {
            let p = scene.marker_at(a);
            (p, p)
        });
        self.bodies.push((key, lo, hi, a.bounds.reach));
    }
    fn collect(&mut self, live: &BTreeMap<Key, Box<Scene>>) {
        for (&key, s) in live {
            for a in &s.actors {
                self.add(key, s, a);
            }
        }
    }
    fn blocked(&self, key: Key, at: DVec3, radius: f64) -> bool {
        self.player
            .is_some_and(|(lo, hi)| at.distance_squared(at.clamp(lo, hi)) <= radius * radius)
            || self.bodies.iter().any(|&(other, lo, hi, r)| {
                other != key && at.distance_squared(at.clamp(lo, hi)) <= (radius + r).powi(2)
            })
    }
}

#[test]
fn births_avoid_the_walker_and_other_groups_even_after_fracture() {
    let own = Key {
        x: 0,
        z: 0,
        habitat: Habitat::Herd,
    };
    let other = Key { x: 1, ..own };
    let occupied = Occupants {
        player: Some((DVec3::ZERO, DVec3::ONE)),
        bodies: vec![(other, 4. * DVec3::X, 7. * DVec3::X, 0.5)],
    };
    assert!(occupied.blocked(own, -0.2 * DVec3::X, 0.3));
    assert!(!occupied.blocked(own, 2. * DVec3::X, 0.3));
    assert!(occupied.blocked(own, DVec3::new(6., 0.6, 0.), 0.3));
    assert!(!occupied.blocked(other, 6. * DVec3::X, 0.3));
}

#[derive(Default)]
pub(super) struct Rotation {
    order: VecDeque<Key>,
    turn: u64,
    clock: frontier_physics::Clock,
    grazed: u64,
    // These are derived caches. The checkpoint is always authoritative,
    // including during a turn, so wake and reload use the very same path.
    bins: BTreeMap<Bin, BTreeSet<Key>>,
    warm: Option<Box<Scene>>,
    scratch: Vec<u8>,
}
impl Rotation {
    pub(super) fn now(&self) -> u64 {
        self.clock.tick / PERIOD
    }
    fn index(&mut self, key: Key, p: &Parked) {
        for &pos in &p.positions {
            self.bins.entry(bin(pos)).or_default().insert(key);
        }
    }
    fn unindex(&mut self, key: Key, p: &Parked) {
        for &pos in &p.positions {
            let b = bin(pos);
            if let Some(keys) = self.bins.get_mut(&b) {
                keys.remove(&key);
                if keys.is_empty() {
                    self.bins.remove(&b);
                }
            }
        }
    }
    pub(super) fn nearby(&self, eye: DVec3) -> BTreeSet<Key> {
        let (x0, z0) = bin(eye - DVec3::splat(LOAD));
        let (x1, z1) = bin(eye + DVec3::splat(LOAD));
        let mut keys = BTreeSet::new();
        for x in x0..=x1 {
            for (_, residents) in self.bins.range((x, z0)..=(x, z1)) {
                keys.extend(residents);
            }
        }
        keys
    }
    pub(super) fn insert(&mut self, key: Key, p: &Parked) {
        self.index(key, p);
        self.order.push_back(key);
    }
    pub(super) fn remove(&mut self, key: Key, p: &Parked) {
        self.unindex(key, p);
        let i = self
            .order
            .iter()
            .position(|&k| k == key)
            .expect("indexed territory");
        if i == 0 {
            self.warm = None;
            self.turn = 0;
        }
        self.order.remove(i);
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = &Key> {
        self.order.iter()
    }
    pub(super) fn write(&self, out: &mut Vec<u8>) {
        self.turn.write_motion(out);
        self.clock.tick.write_motion(out);
        self.clock.debt.write_motion(out);
        self.clock.fraction.write_motion(out);
        self.grazed.write_motion(out);
    }
    pub(super) fn read(&mut self, src: &mut &[u8]) -> crate::Result<()> {
        self.turn = take(src)?;
        self.clock.tick = take(src)?;
        self.clock.debt = take(src)?;
        self.clock.fraction = take(src)?;
        self.grazed = take(src)?;
        if self.turn >= TURN
            || (self.order.is_empty() && self.turn != 0)
            || self.clock.tick % PERIOD != 0
            || self.clock.tick > u64::MAX / 2
            || self.clock.debt > frontier_physics::HZ * 3600
            || !(0.0..1.0).contains(&self.clock.fraction)
        {
            return Err("invalid background wildlife schedule".into());
        }
        Ok(())
    }
    fn rotate(&mut self) {
        self.turn = 0;
        if self.order.len() > 1 {
            self.order.rotate_left(1);
            self.warm = None;
        }
    }
}

impl Expedition {
    pub(in crate::mining::creature_trial) fn background_counts(&self) -> (u64, u64) {
        (self.background.clock.tick / PERIOD, self.background.grazed)
    }

    pub(in crate::mining::creature_trial) fn advance(
        &mut self,
        world: &mut World,
        camera: Camera,
        dt: f32,
        air: Air<'_>,
        mut walker: Option<&mut crate::walking::WalkingCamera>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) -> Vec<Cell> {
        let mut changes = Vec::new();
        let mut prior = [0; ACTIVE];
        for (t, s) in prior.iter_mut().zip(self.live.values()) {
            *t = s.ticks();
        }
        if neighbors::near(&self.live) {
            // Reserve each clock's work once. Admit one tick at a time so
            // contact impulses feed the next solve even on slow frames.
            let mut plans = [(0, Observer::default()); ACTIVE];
            let mut end = 0;
            for (s, (count, obs)) in self.live.values_mut().zip(&mut plans) {
                *count = s.clock.advance(dt, PERIOD);
                s.clock.tick -= *count * PERIOD;
                end = end.max(*count);
                if *count > 0 {
                    *obs = s.begin_frame(world, walker.as_deref_mut());
                }
            }
            for offset in 0..end {
                let mut advanced = 0;
                for (i, (s, &(count, obs))) in self.live.values_mut().zip(&plans).enumerate() {
                    if offset < count {
                        advanced |= 1 << i;
                        let t = s.ticks();
                        s.clock.tick += PERIOD;
                        s.solve_range(world, camera, air, surface, t..t + 1, obs);
                    }
                }
                neighbors::interact_stepped(&mut self.live, world, advanced);
            }
            // A stationary body can receive an impulse or be caught by
            // a neighbor whose clock has just advanced.
            if end > 0 {
                for s in self.live.values_mut() {
                    s.publish();
                }
            }
        } else {
            for s in self.live.values_mut() {
                s.advance_wet(world, camera, dt, air, walker.as_deref_mut(), surface);
            }
        }
        let mut occupied = Occupants {
            player: walker.as_deref().and_then(|p| p.occupied_bounds()),
            ..Default::default()
        };
        if self
            .live
            .values()
            .zip(prior)
            .any(|(s, before)| s.life.delivery_due(s.ticks() - before))
        {
            occupied.collect(&self.live);
        }
        for ((&key, s), before) in self.live.iter_mut().zip(prior) {
            changes.extend(s.consume(world));
            let elapsed = s.ticks() - before;
            if elapsed > 0 {
                let count = s.actors.len();
                changes.extend(
                    life::advance_avoiding(s, key, world, elapsed, &[], &|at, r| {
                        occupied.blocked(key, at, r)
                    })
                    .commit(world),
                );
                for a in &s.actors[count..] {
                    occupied.add(key, s, a);
                }
            }
        }
        let r = &mut self.background;
        if r.order.is_empty() {
            return changes;
        }
        let mut left = r.clock.advance(dt, PERIOD);
        while left > 0 {
            let key = r.order[0];
            let p = self.sleeping.get_mut(&key).expect("scheduled territory");
            let n = left.min(TURN - r.turn);
            left -= n;
            let mut scene = if let Some(s) = r.warm.take() {
                s
            } else {
                // Records have already been validated at insertion. On
                // failure leave the last good state intact.
                let Ok(s) = Self::restore(world, key, &p.data, Presentation::PhysicsOnly) else {
                    r.rotate();
                    continue;
                };
                s
            };
            let now = r.now() - left;
            let elapsed = now.saturating_sub(p.last_epoch);
            scene.elapse_unobserved(world, elapsed.saturating_sub(n));
            let t = scene.ticks();
            scene.clock.tick += n * PERIOD;
            let obs = scene.begin_frame(world, None);
            scene.solve_range(world, camera, air, surface, t..t + n, obs);
            let bites = scene.collect_bites(world);
            if scene.life.delivery_due(elapsed) && occupied.bodies.is_empty() {
                occupied.collect(&self.live);
            }
            let work = life::advance_avoiding(&mut scene, key, world, elapsed, &bites, &|at, r| {
                occupied.blocked(key, at, r)
            });
            // Stage both sides of the transaction. A full history cannot
            // consume a cell while retaining the pre-bite animal record.
            r.scratch.clear();
            if scene.write_record(&mut r.scratch, Some(world)).is_err()
                || self.bytes - p.data.len() + r.scratch.len() > MAX_HISTORY_BYTES
            {
                r.rotate();
                continue;
            }
            self.bytes = self.bytes - p.data.len() + r.scratch.len();
            std::mem::swap(&mut p.data, &mut r.scratch);
            p.last_epoch = now;
            let moved = scene.actors.len() != p.positions.len()
                || scene
                    .actors
                    .iter()
                    .zip(&p.positions)
                    .any(|(a, &at)| bin(scene.marker_at(a)) != bin(at));
            if moved {
                r.unindex(key, p);
            }
            // An animal can approach a stationary observer. Queue it on
            // entry and use the usual one-at-a-time, off-camera admission.
            let nearby = |p: &Parked| {
                p.positions
                    .iter()
                    .any(|&at| (at - camera.position).with_y(0.).length_squared() <= LOAD * LOAD)
            };
            let was_near = nearby(p);
            p.positions.resize(scene.actors.len(), DVec3::ZERO);
            for (at, a) in p.positions.iter_mut().zip(&scene.actors) {
                *at = scene.marker_at(a);
            }
            if moved {
                r.index(key, p);
            }
            if !was_near && self.previous.is_some() && nearby(p) && !self.pending.contains(&key) {
                self.pending.push(key);
            }
            wildlife::apply_bites(world, &bites);
            r.grazed = r.grazed.saturating_add(bites.len() as u64);
            changes.extend(bites);
            changes.extend(work.commit(world));
            r.warm = Some(scene);
            r.turn += n;
            if r.turn == TURN {
                r.rotate();
            }
        }
        changes
    }
}

impl Scene {
    pub(super) fn elapse_unobserved(&mut self, world: &World, ticks: u64) {
        if ticks == 0 {
            return;
        }
        self.travel(world, ticks);
        if let Some((at, deadline)) = self.disturbance {
            let remaining = deadline.saturating_sub(ticks);
            self.disturbance = (remaining > self.ticks()).then_some((at, remaining));
        }
        self.pack.elapse_unobserved(ticks);
        if let Some(g) = &mut self.wild.flock {
            g.elapse_unobserved(ticks);
        }
        if let Some(g) = &mut self.wild.school {
            g.elapse_unobserved(ticks);
        }
    }
}
