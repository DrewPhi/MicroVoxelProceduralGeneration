//! Seeded aerial entry and supplied native stream for volumetric worlds.
use frontier_world::{highlands, highlands_water, Cell, Material, World};
use glam::DVec3;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct CaveSurvey {
    last: Option<Cell>,
    job: Option<std::thread::JoinHandle<(frontier_world::EditCursor, Vec<Cell>)>>,
}

impl CaveSurvey {
    pub fn observe(&mut self, world: &mut World, eye: DVec3) {
        if let Some(job) = &self.job {
            if !job.is_finished() {
                return;
            }
            if let Ok((cursor, dry)) = self.job.take().unwrap().join() {
                let at = self.last.unwrap();
                if !dry.is_empty() {
                    // Include the survey boundary, plus one voxel for the seal.
                    let nearby = |c: Cell| {
                        c.x.abs_diff(at.x) <= 129
                            && c.y.abs_diff(at.y) <= 129
                            && c.z.abs_diff(at.z) <= 129
                    };
                    if world
                        .edit_candidates(&cursor)
                        .is_some_and(|v| !v.into_iter().any(nearby))
                    {
                        world.set_fluid_occupancy(dry.into_iter().map(|c| (c, false)));
                    } else {
                        self.last = None;
                    }
                }
            }
        }
        if eye.y > 1. {
            self.last = None;
            return;
        }
        let mut at = Cell::from_meters(eye.to_array());
        at.y = at.y.min(-1);
        if self.last.is_some_and(|p| {
            p.x.abs_diff(at.x) < 64 && p.y.abs_diff(at.y) < 64 && p.z.abs_diff(at.z) < 64
        }) {
            return;
        }
        self.last = Some(at);
        let snapshot = world.clone();
        self.job = std::thread::Builder::new()
            .name("cave survey".into())
            .spawn(move || {
                (
                    snapshot.edit_cursor(),
                    frontier_world::highlands_caves::sealed_near(&snapshot, at),
                )
            })
            .ok();
    }
}

type Pose = (Option<[f64; 3]>, Option<[f64; 3]>);

fn overlook(world: &World, focus: DVec3, close: bool) -> DVec3 {
    // Look towards the lip from the downstream side. Clear the whole
    // eye column, even on a cliff with a projecting roof.
    let mut best = (f64::INFINITY, DVec3::ZERO);
    let spring = close && frontier_world::volume_fbm::earth::enabled();
    // Dense banks can hide a waterfall from the side. Include a set
    // of closer downstream views, then score visibility at three heights.
    let original = [(0., 1.), (-0.7, 0.7), (0.7, 0.7), (-1., 0.2), (1., 0.2)];
    let near = [
        (0.18, 0.58),
        (-0.18, 0.58),
        (0., 0.60),
        (0.38, 0.61),
        (-0.38, 0.61),
    ];
    for (dx, dz) in original
        .into_iter()
        .chain(near.into_iter().filter(|_| spring))
    {
        let distance = if close { 4. } else { 170. };
        let mut eye =
            focus + DVec3::new(dx * distance, if close { 1.8 } else { 105. }, dz * distance);
        if spring {
            eye.y = eye.y.max(focus.y + 3.3);
        }
        let c = Cell::from_meters(eye.to_array());
        let roof = highlands::column(world.seed(), c.x, c.z).visible_top as f64 / 16.;
        eye.y = eye.y.max(roof + if close { 1. } else { 16. });
        for _ in 0..240 {
            if world.material(Cell::from_meters(eye.to_array())) == Material::Air {
                break;
            }
            eye.y += 0.0625;
        }
        let delta = focus - eye;
        let hit = frontier_world::raycast_solid(
            world,
            eye.to_array(),
            delta.normalize().to_array(),
            delta.length(),
        );
        let penalty = hit.map_or(0., |h| (delta.length() - h.distance).max(0.) * 10.);
        // Prefer a three-quarter view so the curvature of the falling
        // stream and the receiving basin are both visible.
        let angle_cost = if close {
            1.5 * (dx.abs() - 0.7).abs()
        } else {
            0.
        };
        let mut score = eye.y + penalty + angle_cost;
        if spring {
            score += 2. * ((focus - eye).with_y(0.).length() - 2.4).abs();
            for dy in [-0.6, 0.6] {
                let line = focus + DVec3::Y * dy - eye;
                if let Some(h) = frontier_world::raycast_solid(
                    world,
                    eye.to_array(),
                    line.normalize().to_array(),
                    line.length(),
                ) {
                    score += 10. * (line.length() - h.distance).max(0.);
                }
            }
        }
        if score < best.0 {
            best = (score, eye);
        }
    }
    best.1
}

pub(crate) fn prepare(
    world: &mut World,
    eye: Option<[f64; 3]>,
    target: Option<[f64; 3]>,
) -> crate::Result<Pose> {
    let mode = std::env::var("FRONTIER_HIGHLANDS_EXPLORE").unwrap_or_default();
    let mut pose = (eye, target);
    if matches!(mode.as_str(), "random" | "waterfall") {
        let close = mode == "waterfall";
        let seed = world.seed();
        // Several basins can cover the origin. Search increasingly distant
        // terrain before accepting an open ocean start.
        let mut land = [0, 0];
        let mut height = i64::MIN;
        for i in 0..72 {
            let angle = i as f64 * 2.399963229728653;
            let radius = i as f64 * 1638.;
            let p = [(angle.cos() * radius) as i64, (angle.sin() * radius) as i64];
            let h = highlands::column(seed, p[0], p[1]).ground_top;
            if h > height {
                height = h;
                land = p;
            }
            if height > 2200 {
                break;
            }
        }
        if close && seed == 44 {
            land = [53204, -94475];
        }
        // Original Highland checkpoints already contain their stream edits.
        // Regenerate their original geometry before replaying the checkpoint.
        let old = std::env::var_os("FRONTIER_WORLD_SAVE").is_some_and(|path| {
            let mut prefix = [0; 44];
            crate::save_file::play_prefix(std::path::Path::new(&path), &mut prefix).is_ok()
                && prefix.starts_with(b"FVPLAY01")
                && prefix[27..].starts_with(b"HighlandsSpring01")
        });
        // Only the unsaved Earth waterfall tour relocates its spring.
        // Saved worlds must replay the original watershed verbatim.
        let mut basin = if old {
            None
        } else if close
            && frontier_world::volume_fbm::earth::enabled()
            && std::env::var_os("FRONTIER_WORLD_SAVE").is_none()
        {
            highlands_water::wet_watershed(world)
                .or_else(|| highlands_water::generate_watershed(world, land))
        } else {
            highlands_water::generate_watershed(world, land)
        };
        let legacy = old
            .then(|| highlands_water::generate(world, land))
            .flatten();
        let focus = if let Some(spring) = legacy.or_else(|| {
            basin.as_mut().map(|b| {
                eprintln!(
                    "Highlands drainage: {} tributaries, {} lakes, {} spillways",
                    b.tributaries.len(),
                    b.lakes.len(),
                    b.spillways.len()
                );
                let edits = std::mem::take(&mut b.spring.edits);
                highlands_water::Spring {
                    edits,
                    ..b.spring.clone()
                }
            })
        }) {
            world.highlands_watershed = basin.map(Arc::new);
            world.highlands_spring = Some([spring.source, spring.lip, spring.pool]);
            let lip = DVec3::from_array(spring.lip.center_m());
            eprintln!(
                "Highlands spring lip at {lip:?}, {} native edits",
                spring.edits.len()
            );
            world.replay_terrain_edits(spring.edits);
            if close {
                (lip + DVec3::from_array(spring.pool.center_m())) * 0.5
            } else {
                lip
            }
        } else if close {
            return Err("No supported spring found near this seed's start".into());
        } else {
            DVec3::new(
                land[0] as f64 / 16.,
                height.max(0) as f64 / 16.,
                land[1] as f64 / 16.,
            )
        };
        if eye.is_none() {
            let desktop = std::env::var_os("FRONTIER_DESKTOP").is_some();
            let (start, aim) = if desktop && !close {
                // Choose a downhill view instead of pointing into the spring
                // or an uphill snow bank. Only sample 24 columns at launch.
                let c = Cell::from_meters(focus.to_array());
                let top = highlands::column(seed, c.x, c.z).visible_top as f64 / 16.;
                let start = DVec3::new(focus.x, top.max(focus.y) + 40., focus.z);
                let mut best = f64::INFINITY;
                let mut view = DVec3::Z;
                for i in 0..8 {
                    let angle = i as f64 * std::f64::consts::FRAC_PI_4;
                    let dir = DVec3::new(angle.cos(), -0.24, angle.sin());
                    let mut slope = f64::NEG_INFINITY;
                    for distance in [80., 320., 1000.] {
                        let c = Cell::from_meters((start + dir * distance).to_array());
                        let top = highlands::column(seed, c.x, c.z).visible_top.max(0);
                        slope = slope.max((top as f64 / 16. - start.y) / distance);
                    }
                    if slope < best {
                        best = slope;
                        view = dir;
                    }
                }
                (start, start + view * 100.)
            } else {
                (overlook(world, focus, close || crate::mining::bombs_enabled()), focus)
            };
            pose = (Some(start.to_array()), target.or(Some(aim.to_array())));
        }
    }
    if let Some(p) = pose.0 {
        let dry = frontier_world::highlands_caves::dry_near_spawn(world, Cell::from_meters(p));
        if dry > 0 {
            eprintln!("Highlands sealed air cells: {dry}");
        }
    }
    Ok(pose)
}

// The head is a pressure boundary. Sample a steady jet by its time of
// flight so the full waterfall exists even on the first frame. Both
// collision workers and the airborne-water renderer use these cells.
#[derive(Clone, Default)]
pub(crate) struct Stream {
    spring: Option<[Cell; 3]>,
    pub cells: Arc<Vec<Cell>>,
    // Same order as cells. Zero is reserved for unrelated airborne water.
    pub optics: Arc<Vec<u8>>,
    bounds: Option<(Cell, Cell)>,
    clock: f64,
    frame: Option<u64>,
    revision: u64,
    supplied: u16,
    speed: [f64; 15],
    wet_depth: [u8; 15],
    obstacles: JetObstacles,
    impact: Rebound,
}
// The ballistic sweep revisits most air cells every 1/30 s. Cache
// exactly the visited material predicates until a terrain or water edit.
// Each trajectory lies in one of 15 X lanes. Two bits per lane encode
// unknown / clear / blocked, leaving an unqueried cell distinct from air.
#[derive(Default)]
struct JetObstacles(Vec<u32>);

impl Clone for JetObstacles {
    fn clone(&self) -> Self {
        // Workers use published water cells, never the owner's scratch.
        Self::default()
    }
}

impl JetObstacles {
    fn blocked(&mut self, world: &World, lip: Cell, p: Cell) -> bool {
        let (lane, drop, run) = (p.x - lip.x + 7, lip.y - p.y, p.z - lip.z);
        if !(0..15).contains(&lane) || !(0..96).contains(&drop) || !(0..72).contains(&run) {
            return world.material(p) != Material::Air;
        }
        if self.0.is_empty() {
            self.0.resize(96 * 72, 0);
        }
        let mask = &mut self.0[(drop * 72 + run) as usize];
        let bit = 1u32 << (2 * lane);
        if *mask & bit == 0 {
            *mask |= bit;
            if world.material(p) != Material::Air {
                *mask |= bit << 1;
            }
        }
        *mask & (bit << 1) != 0
    }
}

// Recheck the actual wet path after an edit. A dam across the channel
// must shut off the jet, even when the old lip is still wet.
fn supplied_lanes(world: &World, head: Cell, lip: Cell) -> u16 {
    let mut seen = std::collections::HashSet::new();
    let mut stack = Vec::new();
    for dx in -5..=5 {
        stack.push(Cell {
            x: head.x + dx,
            ..head
        });
    }
    let mut lanes = 0u16;
    while let Some(c) = stack.pop() {
        if (c.x - lip.x).abs() > 16
            || c.z < head.z - 11
            || c.z > lip.z
            || c.y < lip.y - 6
            || c.y > head.y
            || !seen.insert(c)
            || !world.contains_water(c)
        {
            continue;
        }
        if c.z == lip.z && c.y == lip.y && (c.x - lip.x).abs() <= 7 {
            lanes |= 1 << (c.x - lip.x + 7);
            if lanes == 0x7fff {
                break;
            }
        }
        stack.extend([
            Cell { x: c.x + 1, ..c },
            Cell { x: c.x - 1, ..c },
            Cell { y: c.y + 1, ..c },
            Cell { y: c.y - 1, ..c },
            Cell { z: c.z - 1, ..c },
            Cell { z: c.z + 1, ..c },
        ]);
    }
    lanes
}
// The plunge pool is an open boundary. Resolve part of the incident
// discharge as whole water cells ejected by the incoming jet. Position
// and velocity evolve until a cell rejoins the pool or hits a bank.
#[derive(Clone)]
struct Drop {
    pos: DVec3,
    velocity: DVec3,
}
#[derive(Default)]
struct Rebound {
    drops: Vec<Drop>,
    visible: Arc<Vec<(Cell, glam::Vec3)>>,
    residual: [f64; 15],
}
impl Clone for Rebound {
    fn clone(&self) -> Self {
        // Collision workers only consume the published water state.
        Self {
            visible: self.visible.clone(),
            ..Self::default()
        }
    }
}
impl Rebound {
    fn step(&mut self, world: &World, elapsed: f64, lip: Cell, obstacles: &mut JetObstacles) {
        let gravity = DVec3::new(0., -9.81, 0.);
        self.drops.retain_mut(|d| {
            let mut remaining = elapsed;
            let mut cell = Cell::from_meters(d.pos.to_array());
            if obstacles.blocked(world, lip, cell) {
                return false;
            }
            while remaining > 0. {
                let dt =
                    remaining.min(0.25 * frontier_world::voxel_size() / (d.velocity.length() + 1.));
                remaining -= dt;
                d.pos += dt * (d.velocity + 0.5 * dt * gravity);
                d.velocity += dt * gravity;
                let next = Cell::from_meters(d.pos.to_array());
                if next == cell {
                    continue;
                }
                // Check intervening cells when the substep crosses an edge.
                if (next.x != cell.x && obstacles.blocked(world, lip, Cell { x: next.x, ..cell }))
                    || (next.z != cell.z
                        && obstacles.blocked(world, lip, Cell { y: cell.y, ..next }))
                    || next.y < lip.y - 96
                    || obstacles.blocked(world, lip, next)
                {
                    return false;
                }
                cell = next;
            }
            true
        });
    }
    fn eject(
        &mut self,
        k: usize,
        depth: u8,
        elapsed: f64,
        at: Cell,
        horizontal: f64,
        fall: f64,
        clock: f64,
    ) {
        let energy = horizontal * horizontal + fall * fall;
        if energy < 1. {
            return;
        }
        // Per-lane volume flux in native cells per second. The normal
        // component supplies the energy that can break the surface.
        let flux = horizontal * f64::from(depth) / frontier_world::voxel_size();
        self.residual[k] += elapsed * flux * 0.085 * fall * fall / energy;
        let volume = self.residual[k].floor();
        self.residual[k] -= volume;
        for j in 0..volume as i32 {
            let angle = clock * 31.7 + 2.39996 * (k + 3 * j as usize) as f64;
            let side = 0.22 * fall;
            let velocity = DVec3::new(
                side * angle.cos(),
                fall * (0.246 + 0.086 * (angle * 1.71).sin()),
                0.48 * horizontal + side * angle.sin(),
            );
            self.drops.push(Drop {
                pos: DVec3::from_array(at.center_m()),
                velocity,
            });
        }
    }
    fn publish(&mut self, cells: &mut Vec<Cell>, lo: &mut Cell, hi: &mut Cell) {
        let out = Arc::make_mut(&mut self.visible);
        out.clear();
        for d in &self.drops {
            let c = Cell::from_meters(d.pos.to_array());
            if cells.binary_search(&c).is_err() {
                out.push((c, d.velocity.as_vec3()));
            }
        }
        if out.is_empty() {
            return;
        }
        out.sort_unstable_by_key(|p| p.0);
        out.dedup_by_key(|p| p.0);
        for &(c, _) in out.iter() {
            lo.x = lo.x.min(c.x);
            lo.y = lo.y.min(c.y);
            lo.z = lo.z.min(c.z);
            hi.x = hi.x.max(c.x);
            hi.y = hi.y.max(c.y);
            hi.z = hi.z.max(c.z);
            cells.push(c);
        }
        cells.sort_unstable();
    }
    fn velocity(&self, c: Cell) -> Option<glam::Vec3> {
        self.visible
            .binary_search_by_key(&c, |p| p.0)
            .ok()
            .map(|i| self.visible[i].1)
    }
}

impl Stream {
    pub fn velocity(&self, lip: Cell, c: Cell) -> glam::Vec3 {
        if let Some(v) = self.impact.velocity(c) {
            return v;
        }
        let drop = (lip.y - c.y).max(0) as f32 * frontier_world::voxel_size() as f32;
        glam::Vec3::new(
            0.,
            -(2. * 9.81 * drop).sqrt(),
            self.speed[(c.x - lip.x + 7).clamp(0, 14) as usize] as f32,
        )
    }
    // Correlated inlet variations travel with the jet. Sample at the
    // time of release, so lower sections reflect earlier flow conditions.
    fn surge(time: f64, lane: i64) -> f64 {
        let x = lane as f64;
        1. + 0.080 * (8. * time + 0.41 * x).sin()
            + 0.038 * (15.3 * time - 0.73 * x).sin()
            + 0.024 * (27.1 * time + 1.68 * x).sin()
    }

    // An optical proxy for entrained air. The sheet thins as the
    // vertical velocity increases. Thin, stretched edges scatter more
    // light than the deep, coherent water at the lip. The code is
    // evaluated only for existing fluid cells, once per simulation tick.
    fn scattering(lip: Cell, cell: Cell, clock: f64, speed: f64, depth: u8) -> u8 {
        let drop = (lip.y - cell.y).max(0) as f64 * frontier_world::voxel_size();
        let age = (2. * drop / 9.81).sqrt();
        let surge = Self::surge(clock - age, cell.x - lip.x);
        let inlet = (speed * surge).max(0.01);
        let ratio = inlet / inlet.hypot(9.81 * age);
        let thickness = ratio * f64::from(depth);
        let breaking = (1. - ratio) * (0.81 + 2.3 * (surge - 1.));
        let shear = 0.22 / (0.5 + thickness);
        1 + (62. * (0.04 + breaking + shear).clamp(0., 1.)).round() as u8
    }
    pub fn intersects(&self, lo: Cell, hi: Cell) -> bool {
        self.bounds.is_some_and(|(a, b)| {
            lo.x <= b.x && hi.x >= a.x && lo.y <= b.y && hi.y >= a.y && lo.z <= b.z && hi.z >= a.z
        })
    }
    pub fn advance(&mut self, world: &mut World, dt: f32) {
        // The obstacle cache uses coordinates relative to the lip.
        // A relocated or removed source invalidates even a matching
        // revision and simulation frame, including the published spray.
        if self.spring != world.highlands_spring {
            *self = Self {
                spring: world.highlands_spring,
                ..Self::default()
            };
        }
        let Some([head, lip, pool]) = self.spring else {
            return;
        };
        self.clock += dt.max(0.) as f64;
        let frame = (self.clock * 30.) as u64;
        if self.frame == Some(frame) && self.revision == world.revision() {
            return;
        }
        let initial = self.frame.is_none();
        let elapsed = (frame - self.frame.unwrap_or(frame)).min(30) as f64 / 30.;
        self.frame = Some(frame);
        let mut sources = Vec::new();
        for dx in -5..=5 {
            let c = Cell {
                x: head.x + dx,
                ..head
            };
            if world.material(c) == Material::Air {
                sources.push((c, true));
            }
        }
        if let Some(basin) = &world.highlands_watershed {
            for &c in basin.tributaries.iter().filter_map(|route| route.first()) {
                if world.material(c) == Material::Air {
                    sources.push((c, true));
                }
            }
        }
        if !sources.is_empty() {
            world.set_fluid_occupancy(sources);
        }
        if initial || self.revision != world.revision() {
            self.obstacles.0.fill(0);
            self.supplied = supplied_lanes(world, head, lip);
            // Critical shallow flow at a free overfall. Resolve each lane's
            // wet depth against the edited sill so a stone splits the sheet.
            for (i, speed) in self.speed.iter_mut().enumerate() {
                let x = lip.x + i as i64 - 7;
                let depth = (0..12)
                    .take_while(|dy| {
                        world.contains_water(Cell {
                            x,
                            y: lip.y - dy,
                            ..lip
                        })
                    })
                    .count();
                self.wet_depth[i] = depth as u8;
                *speed = (9.81 * depth as f64 * frontier_world::voxel_size()).sqrt();
            }
        }
        self.revision = world.revision();
        if self.supplied == 0 {
            self.impact = Rebound::default();
        } else {
            self.impact.step(world, elapsed, lip, &mut self.obstacles);
        }
        let cells = Arc::make_mut(&mut self.cells);
        cells.clear();
        let mut lo = lip;
        let mut hi = lip;
        for lane in -7..=7 {
            let start = Cell {
                x: lip.x + lane,
                ..lip
            };
            if self.supplied & (1 << (lane + 7)) == 0 {
                continue;
            }
            // Subcell integration avoids tunnelling through a one-cell dam.
            let mut last = start;
            for step in 1..=320 {
                let age = step as f64 / 240.;
                let speed = self.speed[(lane + 7) as usize] * Self::surge(self.clock - age, lane);
                let c = Cell {
                    x: start.x,
                    y: start.y - (0.5 * 9.81 * age * age * 16.).round() as i64,
                    z: start.z + 1 + (speed * age * 16.) as i64,
                };
                if c == last {
                    continue;
                }
                if c.y < pool.y - 24 || self.obstacles.blocked(world, lip, c) {
                    if c.y < last.y && world.contains_water(c) && last != start {
                        let k = (lane + 7) as usize;
                        self.impact.eject(
                            k,
                            self.wet_depth[k],
                            elapsed,
                            last,
                            speed,
                            9.81 * age,
                            self.clock,
                        );
                    }
                    break;
                }
                if c.y != last.y && c.z != last.z {
                    let between = Cell { y: last.y, ..c };
                    if self.obstacles.blocked(world, lip, between) {
                        break;
                    }
                    cells.push(between);
                }
                cells.push(c);
                // Steady incompressible sheet. Per unit lane width,
                // inlet depth * speed = normal thickness * total speed.
                // Fill back toward the rock along the inward normal. A
                // faster falling jet thins to a single native cell.
                let fall = 9.81 * age;
                let total = speed.hypot(fall);
                let thickness = self.wet_depth[(lane + 7) as usize] as f64 * speed / total;
                let mut prev = c;
                for k in 1..thickness.round() as i64 {
                    let offset = k as f64 / total;
                    let inner = Cell {
                        y: c.y - (speed * offset).round() as i64,
                        z: c.z - (fall * offset).round() as i64,
                        ..c
                    };
                    if inner.z <= lip.z
                        || inner.y < pool.y - 24
                        || self.obstacles.blocked(world, lip, inner)
                    {
                        break;
                    }
                    if prev.y != inner.y && prev.z != inner.z {
                        let corner = Cell { y: prev.y, ..inner };
                        if self.obstacles.blocked(world, lip, corner) {
                            break;
                        }
                        cells.push(corner);
                    }
                    lo.y = lo.y.min(inner.y);
                    cells.push(inner);
                    prev = inner;
                }
                last = c;
                lo.x = lo.x.min(c.x);
                lo.y = lo.y.min(c.y);
                hi.x = hi.x.max(c.x);
                hi.z = hi.z.max(c.z);
            }
        }
        cells.sort_unstable();
        cells.dedup();
        self.impact.publish(cells, &mut lo, &mut hi);
        let optics = Arc::make_mut(&mut self.optics);
        optics.clear();
        optics.extend(cells.iter().map(|&c| {
            if self.impact.velocity(c).is_some() {
                return 63;
            }
            let k = (c.x - lip.x + 7) as usize;
            Self::scattering(lip, c, self.clock, self.speed[k], self.wet_depth[k])
        }));
        self.bounds = (!cells.is_empty()).then_some((lo, hi));
    }
}

#[test]
fn highlands_spring_obeys_a_dam_and_resumes_after_removal() {
    let mut world = World::highlands(44);
    let spring = highlands_water::generate(&world, [53204, -94475]).unwrap();
    let lip = spring.lip;
    world.highlands_spring = Some([spring.source, lip, spring.pool]);
    world.replay_terrain_edits(spring.edits);
    let mut jet = Stream::default();
    jet.advance(&mut world, 0.);
    assert!(jet.cells.len() > 100);
    assert_eq!(jet.optics.len(), jet.cells.len());
    assert!(jet.optics.iter().all(|q| (1..=63).contains(q)));
    assert!(jet.optics.iter().min() < jet.optics.iter().max());
    assert!(jet
        .cells
        .iter()
        .all(|&c| world.material(c) == Material::Air));
    assert!(jet.speed[7] > jet.speed[0]);
    assert!(jet.cells.iter().all(|&c| jet.intersects(c, c)));
    let at_lip = jet
        .cells
        .iter()
        .filter(|c| c.x == lip.x && c.z == lip.z + 1)
        .count();
    assert!(at_lip >= 2, "deep central lane must have a thick jet");
    assert!(jet.cells.windows(2).all(|pair| pair[0] < pair[1]));
    let initial = jet.cells.clone();
    jet.advance(&mut world, 0.25);
    assert_ne!(jet.cells, initial);
    for _ in 0..6 {
        jet.advance(&mut world, 1. / 30.);
    }
    assert!(jet
        .impact
        .visible
        .iter()
        .any(|&(p, v)| jet.intersects(p, p) && v.y > 0. && jet.velocity(lip, p) == v));
    assert!(jet
        .cells
        .iter()
        .all(|&p| world.material(p) == Material::Air));
    // A suspended obstruction changes only the airborne path.
    let stone = jet
        .cells
        .iter()
        .copied()
        .find(|p| p.y < lip.y - 8 && p.x == lip.x)
        .unwrap();
    world.set_batch([(stone, Material::Stone)]);
    jet.advance(&mut world, 0.);
    assert!(!jet.cells.contains(&stone));
    world.set_batch([(stone, Material::Air)]);
    jet.advance(&mut world, 0.);
    assert!(jet.cells.contains(&stone));
    let mut dam = Vec::new();
    for x in lip.x - 16..=lip.x + 16 {
        for y in lip.y - 6..=spring.source.y {
            let c = Cell { x, y, z: lip.z - 4 };
            if world.contains_water(c) {
                dam.push(c);
            }
        }
    }
    world.set_batch(dam.iter().map(|&c| (c, Material::Stone)));
    jet.advance(&mut world, 0.1);
    assert!(jet.cells.is_empty());
    world.set_batch(dam.iter().map(|&c| (c, Material::Water)));
    jet.advance(&mut world, 0.1);
    assert!(!jet.cells.is_empty());
    world.highlands_spring = None;
    jet.advance(&mut world, 0.);
    assert!(jet.cells.is_empty() && jet.optics.is_empty() && jet.bounds.is_none());
    assert!(jet.impact.visible.is_empty());
}
