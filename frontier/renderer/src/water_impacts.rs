//! Free-surface crossings of occupied moving points. All stage heights are
//! native cell boundaries; a fast point can pass through an entire thin sheet.
use super::*;
use crate::destruction::Pose;
use frontier_world::{
    native_lattice::{patch_water_heads, PITCH_CELLS},
    FbmTerrain,
};
use glam::Vec3;
use std::collections::HashMap;

const REACH: f64 = 12.;
const EDGE_TILE: i64 = 16;

#[derive(Clone, Copy)]
pub(crate) struct WaterSweep<'a> {
    pub reaction: Vec3,
    pub contact: Option<DVec3>,
    pub before: Pose,
    pub after: Pose,
    pub seconds: f32,
    // Actual rigid solver step within this presentation frame.
    pub step: usize,
    pub mass: f32,
    pub radius: f32,
    pub probes: &'a [Vec3],
}

pub(crate) fn near_eye(before: DVec3, after: DVec3, radius: f32, eye: DVec3) -> bool {
    let nearest = eye.clamp(before.min(after), before.max(after));
    eye.distance_squared(nearest) <= (REACH + f64::from(radius)).powi(2)
}

#[derive(Clone, Copy)]
struct Entry<T> {
    key: Cell,
    generation: u64,
    value: T,
}

struct Cache<T> {
    slots: Vec<Option<Entry<T>>>,
    capacity: usize,
}
impl<T: Copy> Cache<T> {
    fn new(capacity: usize) -> Self {
        Self {
            slots: Vec::new(),
            capacity,
        }
    }
    fn get(&mut self, p: Cell, generation: u64, read: impl FnOnce() -> T) -> T {
        if self.slots.is_empty() {
            self.slots.resize(self.capacity, None);
        }
        let index = ((p.x as usize).wrapping_mul(67)
            ^ (p.y as usize).wrapping_mul(809)
            ^ (p.z as usize).wrapping_mul(3079))
            & (self.capacity - 1);
        if let Some(e) = self.slots[index] {
            if e.key == p && e.generation == generation {
                return e.value;
            }
        }
        let value = read();
        self.slots[index] = Some(Entry {
            key: p,
            generation,
            value,
        });
        value
    }
}

#[derive(Clone, Copy)]
struct Splash {
    point: DVec3,
    strength: f32,
    radius: f64,
}

pub(super) struct Detector {
    controls: Cache<(i64, i64)>,
    stages: Cache<Option<(i64, i64)>>,
    tiles: Cache<bool>,
    base: Cache<Option<i64>>,
    surfaces: Cache<bool>,
    pending: HashMap<(Cell, usize), Splash>,
    source: Option<World>,
    epoch: u64,
    terrain_epoch: u64,
}
impl Default for Detector {
    fn default() -> Self {
        Self {
            controls: Cache::new(128),
            stages: Cache::new(128),
            tiles: Cache::new(512),
            base: Cache::new(2048),
            surfaces: Cache::new(4096),
            pending: HashMap::new(),
            source: None,
            epoch: 0,
            terrain_epoch: 0,
        }
    }
}

impl Detector {
    fn edited_tile(&mut self, world: &World, tile: Cell) -> bool {
        self.tiles.get(tile, self.epoch, || {
            let min = Cell {
                x: tile.x * EDGE_TILE,
                y: tile.y * EDGE_TILE,
                z: tile.z * EDGE_TILE,
            };
            let max = Cell {
                x: min.x + EDGE_TILE,
                y: min.y + EDGE_TILE,
                z: min.z + EDGE_TILE,
            };
            !world
                .edit_cells_in_bounds(
                    Cell {
                        y: min.y - 1,
                        ..min
                    },
                    max,
                )
                .is_empty()
        })
    }

    // The native source interpolates the four water heads on a lattice patch.
    // Their extrema bound every possible stage, even on an eroded shoreline.
    fn stage_range(&mut self, terrain: &FbmTerrain, x: i64, z: i64) -> Option<(i64, i64)> {
        if terrain.is_highlands() {
            // Only the base plane is generated. Dynamic regions and edits
            // are tested independently by dry_sweep.
            return Some((0, 0));
        }
        let generation = self.terrain_epoch;
        self.stages.get(Cell { x, y: 0, z }, generation, || {
            let controls = [(x, z), (x + 1, z), (x, z + 1), (x + 1, z + 1)].map(|(x, z)| {
                self.controls.get(Cell { x, y: 0, z }, generation, || {
                    let c = terrain.lattice_control([x * PITCH_CELLS, z * PITCH_CELLS]);
                    (c.ground_top, c.visible_top)
                })
            });
            if controls.iter().all(|(bed, top)| top <= bed) {
                return None;
            }
            let heads = patch_water_heads(
                controls.map(|c| c.0),
                controls.map(|(bed, top)| (top > bed).then_some(top)),
            );
            Some((*heads.iter().min().unwrap(), *heads.iter().max().unwrap()))
        })
    }

    fn dry_sweep(&mut self, world: &World, s: WaterSweep<'_>, eye: DVec3, overrides: bool,
        motion: Option<&crate::voxel_waves::Surface>) -> bool {
        let Some(terrain) = world
            .fbm_terrain()
            .filter(|t| t.native_lattice_enabled() && world.topology_base_cells().is_none())
        else {
            return false;
        };
        let radius = f64::from(s.radius);
        let lo = Cell::from_meters(
            (s.before.center.min(s.after.center) - radius)
                .max(eye - REACH)
                .to_array(),
        );
        let hi = Cell::from_meters(
            (s.before.center.max(s.after.center) + radius)
                .min(eye + REACH)
                .to_array(),
        );
        if motion.is_some_and(|m| m.touches(lo,hi)) {return false;}
        let ranges = |side| {
            [
                lo.x.div_euclid(side)..=hi.x.div_euclid(side),
                lo.y.div_euclid(side)..=hi.y.div_euclid(side),
                lo.z.div_euclid(side)..=hi.z.div_euclid(side),
            ]
        };
        let [xs, _, zs] = ranges(PITCH_CELLS);
        for x in xs {
            for z in zs.clone() {
                if self
                    .stage_range(terrain, x, z)
                    .is_some_and(|(low, high)| lo.y <= high && hi.y >= low)
                {
                    return false;
                }
            }
        }
        if !overrides {
            return true;
        }
        let [xs, ys, zs] = ranges(EDGE_TILE);
        // Each edit query is bounded to a metre cube. Large actors that span
        // many edited tiles fall back to their occupied point paths.
        if (xs.end() - xs.start() + 1) * (ys.end() - ys.start() + 1) * (zs.end() - zs.start() + 1)
            > 16
        {
            return false;
        }
        for x in xs {
            for y in ys.clone() {
                for z in zs.clone() {
                    if self.edited_tile(world, Cell { x, y, z }) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn surface(&mut self, world: &World, plane: Cell, overrides: bool, static_water: bool) -> bool {
        let generation = self.epoch;
        let tile = Cell {
            x: plane.x.div_euclid(EDGE_TILE),
            y: plane.y.div_euclid(EDGE_TILE),
            z: plane.z.div_euclid(EDGE_TILE),
        };
        let edited = overrides && self.edited_tile(world, tile);
        // A native heightfield without local overrides exposes water only at
        // visible_top. Formations may cover that plane, so verify actual cells
        // before admitting a contact. Authored topology can cut other planes.
        if !edited && !world.is_highlands() && world.topology_base_cells().is_none() {
            if !static_water {
                return false;
            }
            let base = self.base.get(
                Cell {
                    x: plane.x,
                    y: 0,
                    z: plane.z,
                },
                self.terrain_epoch,
                || {
                    world
                        .column(plane.x, plane.z)
                        .terrain_column()
                        .and_then(|c| (c.visible_top > c.ground_top).then_some(c.visible_top))
                },
            );
            if base != Some(plane.y) {
                return false;
            }
        }
        self.surfaces.get(plane, generation, || {
            if world.material(Cell {
                y: plane.y - 1,
                ..plane
            }) != Material::Water
            {
                return false;
            }
            let above = world.material(plane);
            above != Material::Water && !above.is_blocking()
        })
    }

    fn crossing(
        &mut self,
        world: &World,
        eye: DVec3,
        a: DVec3,
        b: DVec3,
        overrides: bool,
        static_water: bool,
        motion: Option<&crate::voxel_waves::Surface>,
    ) -> Option<DVec3> {
        if a.y <= b.y {
            return None;
        }
        let edge = voxel_size();
        let first = ((b.y.max(eye.y - REACH) / edge).floor() as i64) + 1;
        let last = (a.y.min(eye.y + REACH) / edge).floor() as i64;
        for y in (first..=last).rev() {
            let height = y as f64 * edge;
            let t = (a.y - height) / (a.y - b.y);
            let hit = a.lerp(b, t);
            if eye.distance_squared(hit) > REACH * REACH {
                continue;
            }
            let plane = Cell {
                x: (hit.x / edge).floor() as i64,
                y,
                z: (hit.z / edge).floor() as i64,
            };
            let moved=motion.and_then(|m| {
                let below=Cell{y:plane.y-1,..plane};
                let top=m.occupancy(plane);
                let bottom=m.occupancy(below);
                if top.is_none() && bottom.is_none() { return None; }
                let supported=bottom.unwrap_or_else(||world.contains_water(below));
                let open=top.map_or_else(||world.material(plane)==Material::Air,|wet|!wet);
                Some(supported && open)
            });
            if moved.unwrap_or_else(||self.surface(world,plane,overrides,static_water)) {
                return Some(DVec3::new(hit.x, height, hit.z));
            }
        }
        None
    }

    pub(super) fn impacts<'a>(
        &mut self,
        waves: &mut Waves,
        mut motion: Option<&mut crate::voxel_waves::Surface>,
        world: &World,
        eye: DVec3,
        sweeps: impl Iterator<Item = WaterSweep<'a>>,
    ) {
        self.pending.clear();
        // Real impulse pairs are authoritative even outside the camera's
        // probe radius. Only inference from trajectories is viewer-local.
        let physical = motion.is_some() && crate::physics::enabled();
        let mut sweeps = sweeps
            .filter(|s| s.seconds > 0. && ((physical && s.reaction != Vec3::ZERO)
                || near_eye(s.before.center, s.after.center, s.radius, eye)))
            .peekable();
        if sweeps.peek().is_none() {
            return;
        }
        let overrides = world.edit_cells().next().is_some();
        let static_water = world
            .fbm_terrain()
            .is_some_and(|t| t.params().recipe.has_static_water());
        if !overrides && !static_water && !physical {
            return;
        }
        let new_source = self
            .source
            .as_ref()
            .is_none_or(|s| !s.shares_terrain_source_lineage(world));
        if new_source {
            self.terrain_epoch = self.terrain_epoch.wrapping_add(1);
        }
        if new_source
            || self
                .source
                .as_ref()
                .is_none_or(|s| s.revision() != world.revision())
        {
            self.epoch = self.epoch.wrapping_add(1);
            self.source = Some(world.clone());
        }
        let mut budget = 32;
        for s in sweeps {
            if s.reaction != Vec3::ZERO {
                if let Some(surface) = motion.as_deref_mut() {
                    let p = s.contact.unwrap_or_else(|| s.before.center.lerp(s.after.center, 0.5));
                    let stage = if world.is_highlands() {
                        // The incident depth belongs to the struck layer.
                        // Surface::deposit normalizes sea crests to zero.
                        p.y
                    } else {
                        let c = Cell::from_meters(p.to_array());
                        world.column(c.x, c.z).terrain_column()
                            .filter(|h| h.visible_top > h.ground_top)
                            .map_or(p.y, |h| h.visible_top as f64 * voxel_size())
                    };
                    surface.push(world, p, stage, s.reaction, f64::from(s.radius.clamp(0.13, 0.4)));
                    continue;
                }
            }
            if self.dry_sweep(world, s, eye, overrides, motion.as_deref()) {
                continue;
            }
            // Sweeps can travel horizontally without ever crossing a
            // waterline. Use wet probe velocities including angular motion.
            if let Some(surface) = motion.as_deref_mut().filter(|_| budget > 0) {
                let mut best = None;
                let mut peak = 0.01;
                for &probe in s.probes.iter().step_by(s.probes.len().div_ceil(12).max(1)) {
                    let a = s.before.center + (s.before.orientation * probe).as_dvec3();
                    let b = s.after.center + (s.after.orientation * probe).as_dvec3();
                    let v = ((b - a).as_vec3() / s.seconds).with_y(0.);
                    let speed = v.length_squared();
                    if speed <= peak || !near_eye(a, b, 0., eye) {
                        continue;
                    }
                    let c = Cell::from_meters(b.to_array());
                    let base = if world.is_highlands() {
                        0.
                    } else {
                        let Some(h) = world.column(c.x, c.z)
                            .terrain_column()
                            .filter(|h| h.visible_top > h.ground_top)
                        else {
                            continue;
                        };
                        h.visible_top as f64 * voxel_size()
                    };
                    let Some(top) = surface.stage(b, Some(base)) else {
                        continue;
                    };
                    if b.y <= top && b.y > top - 0.45 && surface.is_water(world, c) {
                        best = Some((b, base, v.clamp_length_max(6.)));
                        peak = speed;
                    }
                }
                if let Some((p, base, v)) = best {
                    let area = (s.radius * s.radius * 2.).min(0.4);
                    let impulse = (500. * area * v.length() * s.seconds).min(s.mass * 0.5);
                    surface.push(
                        world,
                        p,
                        base,
                        v * impulse,
                        f64::from(s.radius.clamp(0.13, 0.35)),
                    );
                    budget -= 1;
                }
            }
            let mass = (s.mass / (s.probes.len().max(1) as f32)).max(0.).sqrt();
            let parts = crate::falling_body::arc_segments(
                s.before.orientation,
                s.after.orientation,
                s.radius,
            );
            let mut previous = s.before;
            for k in 1..=parts {
                let t = k as f32 / parts as f32;
                let next = if k == parts {
                    s.after
                } else {
                    Pose {
                        center: s.before.center.lerp(s.after.center, f64::from(t)),
                        orientation: s.before.orientation.slerp(s.after.orientation, t),
                    }
                };
                for &probe in s.probes {
                    let a = previous.center + (previous.orientation * probe).as_dvec3();
                    let b = next.center + (next.orientation * probe).as_dvec3();
                    if !near_eye(a, b, 0., eye) {
                        continue;
                    }
                    if let Some(point) = self.crossing(world, eye, a, b, overrides, static_water, motion.as_deref()) {
                        let speed = ((a.y - b.y) * parts as f64 / f64::from(s.seconds)) as f32;
                        let strength = (0.12 + 0.10 * mass * speed).clamp(0.1, 2.1);
                        let splash = Splash {
                            point,
                            strength,
                            radius: 0.12 + 0.08 * f64::from(mass.min(3.)),
                        };
                        // Nearby samples on one native surface share a footprint.
                        let key = Cell {
                            x: (point.x / (2. * WAVE_PITCH)).floor() as i64,
                            y: (point.y / voxel_size()).round() as i64,
                            z: (point.z / (2. * WAVE_PITCH)).floor() as i64,
                        };
                        let old = self.pending.entry((key, s.step)).or_insert(splash);
                        if strength > old.strength
                            || (strength == old.strength
                                && (point.x, point.z) < (old.point.x, old.point.z))
                        {
                            *old = splash;
                        }
                    }
                }
                previous = next;
            }
        }
        if let Some(motion)=motion {
            let mut local:Vec<_>=self.pending.drain().map(|(key,splash)|(key,splash)).collect();
            local.sort_by(|(ka,a),(kb,b)| {
                motion.fits(b.point).cmp(&motion.fits(a.point))
                    .then_with(||eye.distance_squared(a.point).total_cmp(&eye.distance_squared(b.point)))
                    .then_with(||ka.cmp(kb))
            });
            let Some((_,anchor))=local.first() else {return;};
            let anchor=*anchor;
            motion.contact(world,anchor.point,anchor.point.y,anchor.strength,anchor.radius);
            // Distinct native basins can begin surveys on the same slice.
            // Avoid repeatedly recentering one survey for adjacent probes.
            let mut centers = [anchor.point; crate::voxel_waves::REGIONS];
            let mut count = 1;
            for (_,splash) in local.into_iter().skip(1).take(12) {
                if !motion.fits(splash.point) {
                    if !crate::physics::enabled() || count == centers.len() { continue }
                    let distinct = centers[..count].iter().all(|p| {
                        let d=(splash.point-*p).abs();
                        d.x.max(d.z)>=crate::voxel_waves::SIDE as f64*voxel_size()
                    });
                    if !distinct {continue}
                    centers[count]=splash.point;
                    count+=1;
                }
                motion.contact(world,splash.point,splash.point.y,splash.strength,splash.radius);
            }
            return;
        }
        // One local field can represent one water layer. Prefer a compatible
        // active patch, then the closest true crossing. Shift the patch once.
        let compatible = |s: &Splash| waves.active() && waves.fits(s.point);
        let Some((&key, &anchor)) = self.pending.iter().min_by(|(ak, a), (bk, b)| {
            compatible(b)
                .cmp(&compatible(a))
                .then_with(|| {
                    eye.distance_squared(a.point)
                        .total_cmp(&eye.distance_squared(b.point))
                })
                .then_with(|| ak.cmp(bk))
        }) else {
            return;
        };
        if waves.active() && !waves.fits(anchor.point) {
            let center = waves
                .meters()
                .map(|v| v + WAVE_SIDE as f64 * WAVE_PITCH * 0.5);
            let current = (center[0] - eye.x).hypot(center[1] - eye.z);
            let next = (anchor.point.x - eye.x).hypot(anchor.point.z - eye.z);
            if current + WAVE_PITCH < next {
                return;
            }
        }
        waves.contact(
            world,
            anchor.point,
            anchor.point.y,
            anchor.strength,
            anchor.radius,
        );
        for (cell, s) in self.pending.drain() {
            if cell != key && waves.fits(s.point) {
                waves.deposit(s.point, s.strength, s.radius);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn point(a: DVec3, b: DVec3, seconds: f32) -> WaterSweep<'static> {
        WaterSweep {
            reaction: glam::Vec3::ZERO,
            contact: None,
            before: Pose {
                center: a,
                orientation: Quat::IDENTITY,
            },
            after: Pose {
                center: b,
                orientation: Quat::IDENTITY,
            },
            seconds,
            step: 0,
            mass: 1.5,
            radius: 0.,
            probes: &[Vec3::ZERO],
        }
    }
    #[test]
    fn actual_contact_reaches_water_six_km_from_viewer() {
        if !crate::physics::enabled() {return}
        use frontier_world::{FbmParams,FbmRecipe};
        let world=World::from_fbm_terrain(FbmTerrain::new(7,FbmParams{
            recipe:FbmRecipe::Eroded,..Default::default()
        }).unwrap().with_native_detail());
        let p=DVec3::new(0.,0.,-5500.);
        let mut sample=point(p+DVec3::Y*0.1,p-DVec3::Y*0.1,1./120.);
        sample.reaction=Vec3::NEG_Y*25.;
        sample.contact=Some(p);
        let run=|eye|{
            let mut water=crate::voxel_waves::Surface::default();
            Detector::default().impacts(&mut Waves::default(), Some(&mut water), &world,eye,[sample].into_iter());
            water.finish_replay_patch(&world);
            for _ in 0..8 {water.advance(1./120.);}
            let mut data=vec![];
            water.write_wakes(&world,&mut data).unwrap();
            assert_eq!(water.contacts,1);
            data
        };
        assert_eq!(run(p),run(p+6000.*DVec3::Z));
    }

    fn sheet(world: &mut World, x: i64, y: i64) {
        world.set_fluid_occupancy(
            (x - 9..=x + 9).flat_map(|x| (-9..=9).map(move |z| (Cell { x, y, z }, true))),
        );
    }
    #[test]
    fn thin_sheet_survives_dry_candidates_and_impulse_uses_speed() {
        let mut world = World::new(7);
        let top = 800;
        sheet(&mut world, 0, top);
        let h = (top + 1) as f64 * voxel_size();
        let eye = DVec3::new(0., h + 1., 0.);
        let mut energies = Vec::new();
        for dt in [1. / 30., 1. / 120.] {
            let mut w = Interactions::default();
            let sample = |x: f64, vertical: f64| {
                let stage = DVec3::new(x, h + vertical, 0.03125);
                point(
                    stage + DVec3::Y * (0.5 * 20. * f64::from(dt)),
                    stage - DVec3::Y * (0.5 * 20. * f64::from(dt)),
                    dt,
                )
            };
            w.impacts(
                &world,
                eye,
                (0..60)
                    .map(|i| sample(2. + f64::from(i) * 0.05, 0.))
                    .chain([sample(0.03125, 0.)]),
            );
            assert_eq!(w.waves.contacts(), 1);
            energies.push(w.waves.velocity.iter().map(|x| x * x).sum::<f32>());
            let before = w.waves.contacts();
            w.impacts(
                &world,
                eye,
                [sample(0.03125, 1.), sample(0.03125, -1.)].into_iter(),
            );
            assert_eq!(w.waves.contacts(), before);
        }
        assert!(
            energies[0] > 0.1 && (energies[0] - energies[1]).abs() < 1e-4,
            "{energies:?}"
        );
    }

    #[test]
    fn native_water_heads_keep_river_crossings_and_an_edited_sheet_above_them() {
        use frontier_world::{FbmParams, FbmRecipe};
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let (x, z) = (119694, 111936);
        let column = terrain.column_cells(x, z);
        assert!(column.visible_top > column.ground_top);
        let mut world = World::from_fbm_terrain(terrain);
        let test = |world: &World, y: i64| {
            let stage = y as f64 * voxel_size();
            let center = DVec3::new(
                (x as f64 + 0.5) * voxel_size(),
                stage,
                (z as f64 + 0.5) * voxel_size(),
            );
            let sweep = point(center + DVec3::Y * 0.15, center - DVec3::Y * 0.15, 1. / 60.);
            let mut water = Interactions::default();
            water.impacts(world, center + DVec3::Y, std::iter::once(sweep));
            water.waves.contacts()+water.motion.contacts
        };
        assert_eq!(test(&world, column.visible_top), 1);
        let elevated = column.visible_top + 160;
        assert_eq!(test(&world, elevated), 0);
        world.set_fluid_occupancy([(
            Cell {
                x,
                y: elevated - 1,
                z,
            },
            true,
        )]);
        assert_eq!(test(&world, elevated), 1);
    }

    #[test]
    fn grouping_native_steps_in_one_render_frame_keeps_the_full_wake() {
        let mut world = World::new(7);
        sheet(&mut world, 0, 800);
        let stage = 801. * voxel_size();
        let eye = DVec3::new(0., stage + 1., 0.);
        let probes = [0.03125, 0.09375, 0.15625, 0.21875].map(|y| Vec3::Y * y);
        let mut slow = Interactions::default();
        let mut fast = Interactions::default();
        let path = |tick: usize, step| {
            let a = DVec3::new(0.03125, stage + 0.25 - tick as f64 * 0.0625, 0.03125);
            let mut sweep = point(a, a - DVec3::Y * 0.0625, 1. / 120.);
            sweep.step = step;
            WaterSweep {
                probes: &probes,
                ..sweep
            }
        };
        for tick in 0..12 {
            fast.impacts(&world, eye, std::iter::once(path(tick, 0)));
            if tick % 4 == 0 {
                slow.impacts(&world, eye, (0..4).map(|i| path(tick + i, i)));
            }
        }
        assert_eq!(fast.waves.contacts(), 4);
        assert_eq!(fast.waves.contacts(), slow.waves.contacts());
        assert!(fast
            .waves
            .velocity
            .iter()
            .zip(&slow.waves.velocity)
            .all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn many_crossings_choose_one_nearby_patch_and_respect_a_solid_lid() {
        let mut world = World::new(7);
        sheet(&mut world, -80, 800);
        sheet(&mut world, 80, 800);
        let stage = 801. * voxel_size();
        let eye = DVec3::new(3., stage + 1., 0.);
        let sample = |x| {
            let p = DVec3::new(x, stage, 0.03125);
            point(p + DVec3::Y * 0.12, p - DVec3::Y * 0.14, 1. / 60.)
        };
        let mut a = Interactions::default();
        let mut b = Interactions::default();
        a.impacts(&world, eye, [sample(-5.), sample(5.)].into_iter());
        b.impacts(&world, eye, [sample(5.), sample(-5.)].into_iter());
        assert_eq!(a.waves.meters(), b.waves.meters());
        assert!(a.waves.meters()[0] > 0. && a.waves.contacts() == 1);
        a.impacts(&world, eye, [sample(-5.)].into_iter());
        assert_eq!(a.waves.meters(), b.waves.meters());
        assert_eq!(a.waves.contacts(), 1);
        world.set(
            Cell {
                x: 80,
                y: 801,
                z: 0,
            },
            Material::Stone,
        );
        a.impacts(&world, eye, [sample(5.)].into_iter());
        assert_eq!(a.waves.contacts(), 1);
        world.set(
            Cell {
                x: 80,
                y: 801,
                z: 0,
            },
            Material::Air,
        );
        a.impacts(&world, eye, [sample(5.)].into_iter());
        assert_eq!(a.waves.contacts(), 2);
    }
    #[test]
    #[ignore = "dry impact overhead for 128 awake native groups and empty sleeping stream"]
    fn dry_native_water_collision_cost() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            6401777571733596131,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(terrain);
        let ground = world.ground_height_m(237., -164.);
        let probes: Vec<_> = (0..26)
            .map(|i| {
                Vec3::new(
                    ((i % 3) - 1) as f32,
                    ((i / 3 % 3) - 1) as f32,
                    ((i / 9) - 1) as f32,
                ) * 0.25
            })
            .collect();
        for (label, eye) in [
            ("sky", DVec3::new(237., 1200., -164.)),
            ("edited ground", DVec3::new(237., ground + 1.65, -164.)),
        ] {
            if label == "edited ground" {
                world.set(
                    Cell::from_meters([eye.x, ground - 0.25, eye.z]),
                    Material::Air,
                );
            }
            let mut w = Interactions::default();
            let mut samples = Vec::new();
            for tick in 0..420 {
                let start = std::time::Instant::now();
                w.impacts(
                    &world,
                    eye,
                    (0..128).map(|i| {
                        let a = eye
                            + DVec3::new(
                                (i % 16) as f64 * 0.42 - 3.2,
                                1. - (tick % 100) as f64 * 0.025,
                                (i / 16) as f64 * 0.42 - 1.6,
                            );
                        let q = Quat::from_rotation_z(tick as f32 * 0.008 + i as f32 * 0.13);
                        WaterSweep {
                            reaction: glam::Vec3::ZERO,
                            contact: None,
                            before: Pose {
                                center: a,
                                orientation: q,
                            },
                            after: Pose {
                                center: a - DVec3::Y * 0.025,
                                orientation: Quat::from_rotation_z(0.008) * q,
                            },
                            mass: 4.,
                            seconds: 1. / 90.,
                            step: 0,
                            radius: 0.5,
                            probes: &probes,
                        }
                    }),
                );
                samples.push(start.elapsed().as_secs_f64() * 1000.);
            }
            assert_eq!(w.waves.contacts(), 0);
            let cold = samples[0];
            samples[1..].sort_by(f64::total_cmp);
            eprintln!("dry Eroded {label} at {eye:?}, 128 awake × 26 occupied probes, cold {cold:.4} ms, p50/p95 {:.4}/{:.4} ms",samples[210],samples[399]);
        }
    }
}
