//! Extrapolate only coherent, unobserved group motion. Never extrapolate
//! contact events. Translate all members by the same accepted vector so
//! their relative separations and joint constraints are unchanged.
use super::*;
use frontier_creatures::Pose;

struct Hull {
    low: DVec3,
    high: DVec3,
    centre: DVec3,
    soles: Vec<DVec3>,
}
impl Hull {
    fn posed(rig: &Rig, poses: &[Pose]) -> Self {
        let mut low = DVec3::splat(f64::INFINITY);
        let mut high = -low;
        for (part, pose) in rig.parts().zip(poses) {
            for c in &part.cells {
                let p = pose.point(c.center);
                low = low.min(p);
                high = high.max(p);
            }
        }
        // Rounded contact cells are spheres, same convention as admission.
        let e = DVec3::splat(rig.pitch * 0.5);
        Self {
            low: low - e,
            high: high + e,
            centre: poses[0].at,
            soles: Vec::new(),
        }
    }
}

fn checked_cells(lo: DVec3, hi: DVec3) -> Option<(Cell, Cell)> {
    Some((
        voxel_grid().checked_cell(lo.to_array())?,
        voxel_grid().checked_cell(hi.to_array())?,
    ))
}

// Bound both accelerated and scalar work per queued group. A previous
// scalar-only limit left a loophole: each successful box could build 128
// native pages, repeated for every member at every metre along the path.
struct Budget {
    tiles: Vec<Cell>,
    pages: usize,
    probes: usize,
}
impl Budget {
    fn new() -> Self {
        Self {
            tiles: vec![],
            pages: 48,
            probes: 192,
        }
    }

    fn open_tiles(&mut self, w: &World, a: Cell, b: Cell) -> bool {
        for x in a.x >> 5..=b.x >> 5 {
            for y in a.y >> 5..=b.y >> 5 {
                for z in a.z >> 5..=b.z >> 5 {
                    let origin = Cell {
                        x: x << 5,
                        y: y << 5,
                        z: z << 5,
                    };
                    if !self.tiles.contains(&origin) {
                        if self.tiles.len() >= 48
                            || !frontier_world::highlands::generated_tile_clear(w, origin)
                        {
                            return false;
                        }
                        self.tiles.push(origin);
                    }
                }
            }
        }
        true
    }
}

// This is an optional acceleration. Stop conservatively on large ranges,
// any ambiguity about support, an obstruction, or a change of medium.
fn clear(
    world: &World,
    ground: &impl Terrain,
    mode: Habitat,
    lo: DVec3,
    hi: DVec3,
    budget: &mut Budget,
) -> bool {
    let wet = mode == Habitat::School;
    let dry = !wet && water::dry_box(world, None, lo, hi);
    let Some((a, b)) = checked_cells(lo, hi) else {
        return false;
    };
    let [Some(x), Some(y), Some(z)] = [b.x, b.y, b.z].map(|i| i.checked_add(1)) else {
        return false;
    };
    let max = Cell { x, y, z };
    if dry && world.is_highlands() {
        if world.may_have_blocking_overrides(a, max) {
            return false;
        }
        if mode == Habitat::Flock && budget.open_tiles(world, a, b) {
            return true;
        }
        // Count every page a query could reach, including page boundaries.
        let pages = [(a.x, b.x), (a.y, b.y), (a.z, b.z)]
            .into_iter()
            .fold(1usize, |v, (l, h)| {
                v.saturating_mul(
                    (((h.saturating_add(1)) >> 3) - ((l.saturating_sub(1)) >> 3) + 1) as usize,
                )
            });
        if let Some(rest) = budget.pages.checked_sub(pages) {
            budget.pages = rest;
            if !ground.may_block(lo, hi) {
                return true;
            }
        }
    }
    if wet
        && b.y < 0
        && frontier_world::highlands::open_sea_launch(
            world,
            frontier_world::volume_summary::CellBounds {
                min: a,
                max: Cell { y: 1, ..max },
            },
        )
    {
        return true;
    }
    // In a dry empty-source scene, every potential blocker belongs to
    // the edit index. A large swept wing box needs only one range query.
    if dry
        && world.is_empty_source()
        && !world.vegetation_enabled()
        && !world.module_flora_enabled()
        && !world.has_highlands_flora()
    {
        return !world.may_have_blocking_overrides(a, max);
    }
    let count = (b.x - a.x + 1)
        .saturating_mul(b.y - a.y + 1)
        .saturating_mul(b.z - a.z + 1);
    let Some(rest) = budget.probes.checked_sub(count as usize) else {
        return false;
    };
    budget.probes = rest;
    for x in a.x..=b.x {
        for z in a.z..=b.z {
            for y in a.y..=b.y {
                let c = Cell { x, y, z };
                if dry {
                    if world.blocking_material(c).is_blocking() {
                        return false;
                    }
                } else {
                    let m = world.material(c);
                    if m.is_blocking() || (m == Material::Water) != wet {
                        return false;
                    }
                }
            }
        }
    }
    true
}

// Require continuous support beneath each planted paw. Testing every
// column of the swept rectangle also covers diagonal corner crossings.
fn supported(world: &World, soles: &[DVec3], from: DVec3, to: DVec3, budget: &mut Budget) -> bool {
    !soles.is_empty()
        && soles.iter().all(|p| {
            let at = *p - DVec3::Y * (voxel_size() * 0.5);
            let Some((a, b)) = checked_cells(at + from.min(to), at + from.max(to)) else {
                return false;
            };
            for x in a.x..=b.x {
                for z in a.z..=b.z {
                    if budget.probes == 0 {
                        return false;
                    }
                    budget.probes -= 1;
                    if !world.blocking_material(Cell { x, y: a.y, z }).is_blocking() {
                        return false;
                    }
                }
            }
            true
        })
}

impl Scene {
    pub(super) fn travel(&mut self, w: &World, ticks: u64) {
        if self.orders.active()
            || self.life.building()
            || self.orders.selected()
            || self.actors.is_empty()
            || self
                .actors
                .iter()
                .any(|a| a.caught || a.damage.active() || a.damage.counts() != (0, 0))
        {
            return;
        }
        let mut velocity = DVec3::ZERO;
        let mut home = DVec3::ZERO;
        let mut hulls = Vec::with_capacity(self.actors.len());
        let mode = if self.wild.flock.is_some() {
            Habitat::Flock
        } else if self.wild.school.is_some() {
            Habitat::School
        } else {
            Habitat::Herd
        };
        let mut poses = Vec::new();
        for a in &self.actors {
            let (rig, v) = match a.owner {
                Owner::Flock(i) => {
                    let b = self.wild.bird(i);
                    if b.grounded() || b.obstructed() {
                        return;
                    }
                    b.poses_into(&mut poses);
                    (b.rig(), b.velocity())
                }
                Owner::School(i) => {
                    let f = self.wild.fish(i);
                    f.poses_into(&mut poses);
                    (f.rig(), f.velocity())
                }
                Owner::Walker(id) => {
                    let m = self.animal(id);
                    if self.pack.swimming(id)
                        || m.velocity().y.abs() > 0.5
                        || !m.feet().iter().any(|f| f.grounded)
                    {
                        return;
                    }
                    m.poses_into(&mut poses);
                    (m.rig(), m.velocity())
                }
                _ => return,
            };
            let mut hull = Hull::posed(rig, &poses);
            if let Owner::Walker(id) = a.owner {
                let feet = self.animal(id).feet();
                let radius = DVec3::Y * (rig.pitch * 0.5);
                for (i, f) in feet.iter().enumerate().filter(|(_, f)| f.grounded) {
                    if feet.len() == 2 {
                        // The biped solver uses the whole sole at its posed yaw.
                        let pose = poses[3 * i + 3];
                        let paw = &rig.limbs[i].pieces[2];
                        let low = paw
                            .cells
                            .iter()
                            .map(|c| pose.point(c.center).y)
                            .fold(f64::INFINITY, f64::min);
                        hull.soles.extend(
                            paw.cells
                                .iter()
                                .map(|c| pose.point(c.center))
                                .filter(|p| p.y <= low + 1e-8)
                                .map(|p| p - radius),
                        );
                    } else {
                        hull.soles.push(f.at - radius);
                    }
                }
            }
            velocity += v.with_y(0.);
            home += (a.home - hull.centre).with_y(0.);
            hulls.push(hull);
        }
        let n = self.actors.len() as f64;
        home /= n;
        velocity /= n;
        if velocity.length_squared() < 0.0016 {
            return;
        }
        let (radius, speed, step) = match mode {
            Habitat::Flock => (16., 5., 1.),
            Habitat::Herd => (7., 1.8, 0.4),
            Habitat::School => (3., 1., 0.2),
        };
        // Keep travel local, including on a return after a long absence.
        // A velocity extrapolation is useful for seconds, not hours.
        let raw = velocity.clamp_length_max(speed) * (ticks as f64 * TICK).min(4.);
        let delta = if home.length_squared() > radius * radius {
            home.normalize() * raw.length().min(home.length())
        } else {
            home + (raw - home).clamp_length_max(radius)
        };
        let steps = (delta.length() / step).ceil().min(20.) as usize;
        if steps == 0 {
            return;
        }
        let mut d = DVec3::ZERO;
        let mut budget = Budget::new();
        {
            let ground = self.bounds.begin(w, w);
            for i in 1..=steps {
                let target = delta * (i as f64 / steps as f64);
                if hulls.iter().any(|h| {
                    let mut lo = h.low + d.min(target);
                    let hi = h.high + d.max(target);
                    if mode == Habitat::Herd {
                        // Allow exact foot contact at a native ground plane.
                        if !supported(w, &h.soles, d, target, &mut budget) {
                            return true;
                        }
                        lo.y += 1e-8;
                    }
                    !clear(w, &ground, mode, lo, hi, &mut budget)
                }) {
                    break;
                }
                d = target;
            }
        }
        if d == DVec3::ZERO {
            return;
        }
        #[cfg(test)]
        cost::TRAVEL.set((cost::TRAVEL.get().0 + 1, cost::TRAVEL.get().1 + d.length()));
        if let Some(g) = &mut self.wild.flock {
            for b in &mut g.birds {
                b.translate_all(d);
            }
        }
        if let Some(g) = &mut self.wild.school {
            for f in &mut g.fish {
                f.translate_all(d);
            }
        }
        for a in &self.actors {
            if let Owner::Walker(id) = a.owner {
                self.pack.animal_mut(id).unwrap().translate_all(d);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn digging_under_a_single_hoof_stops_queued_travel() {
        let mut w = World::empty(441);
        let s = voxel_size();
        let feet = [DVec3::new(0.5, 0., -2.5) * s, DVec3::new(0.5, 0., 3.5) * s];
        let d = DVec3::X * (6. * s);
        w.set_batch(
            (0..7).flat_map(|x| [-3, 0, 3].map(|z| (Cell { x, y: -1, z }, Material::Grass))),
        );
        assert!(supported(&w, &feet, DVec3::ZERO, d, &mut Budget::new()));
        w.set(Cell { x: 3, y: -1, z: 3 }, Material::Air);
        assert!(!supported(&w, &feet, DVec3::ZERO, d, &mut Budget::new()));
        assert!(supported(
            &w,
            &feet[..1],
            DVec3::ZERO,
            d,
            &mut Budget::new()
        ));
        assert!(!supported(&w, &feet, d, DVec3::ZERO, &mut Budget::new()));
    }

    #[test]
    fn skipped_time_expires_impact_alarms_without_advancing_native_ticks() {
        let w = World::empty(918);
        let mut s = Scene::seeded(918);
        s.disturbance = Some((DVec3::X, 120));
        s.elapse_unobserved(&w, 83);
        assert_eq!(s.disturbance, Some((DVec3::X, 37)));
        s.elapse_unobserved(&w, 37);
        assert_eq!(s.disturbance, None);
        assert_eq!(s.ticks(), 0);
    }

    #[test]
    fn queued_flight_checks_the_whole_sweep_and_stops_at_player_construction() {
        let mut w = World::empty(123);
        let a = Key {
            x: 0,
            z: 0,
            habitat: Habitat::Flock,
        }
        .anchor(w.seed());
        let mut s = habitat::populate(&w, a).unwrap();
        let initial: Vec<_> = (0..a.count).map(|i| s.wild.bird(i).body().at).collect();
        let v = s.wild.bird(0).velocity().with_y(0.);
        s.elapse_unobserved(&w, 240);
        let d = s.wild.bird(0).body().at - initial[0];
        assert!(
            d.length() > 3. && (d - v).length() < 1e-8,
            "displacement {d:?} expected {v:?}"
        );
        for (i, &p) in initial.iter().enumerate() {
            assert!(s.wild.bird(i).body().at.distance(p + d) < 1e-8);
        }
        let mut s = habitat::populate(&w, a).unwrap();
        let c = voxel_grid()
            .checked_cell((initial[0] + d * 0.65).to_array())
            .unwrap();
        w.set(c, Material::Wood);
        s.elapse_unobserved(&w, 240);
        assert!(s.wild.bird(0).body().at.distance(initial[0]) < d.length() * 0.65);
        assert_eq!(s.ticks(), 0);
    }
}
