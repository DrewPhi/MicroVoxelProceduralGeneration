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
    for (dx, dz) in [(0., 1.), (-0.7, 0.7), (0.7, 0.7), (-1., 0.2), (1., 0.2)] {
        let distance = if close { 4. } else { 170. };
        let mut eye =
            focus + DVec3::new(dx * distance, if close { 1.8 } else { 105. }, dz * distance);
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
        let score = eye.y + penalty + angle_cost;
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
        let mut basin = (!old)
            .then(|| highlands_water::generate_watershed(world, land))
            .flatten();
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
            pose = (
                Some(overlook(world, focus, close).to_array()),
                target.or(Some(focus.to_array())),
            );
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
    pub cells: Arc<Vec<Cell>>,
    bounds: Option<(Cell, Cell)>,
    clock: f64,
    frame: Option<u64>,
    revision: u64,
    supplied: u16,
    speed: [f64; 15],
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
impl Stream {
    pub fn velocity(&self, lip: Cell, c: Cell) -> glam::Vec3 {
        let drop = (lip.y - c.y).max(0) as f32 * frontier_world::voxel_size() as f32;
        glam::Vec3::new(
            0.,
            -(2. * 9.81 * drop).sqrt(),
            self.speed[(c.x - lip.x + 7).clamp(0, 14) as usize] as f32,
        )
    }
    pub fn intersects(&self, lo: Cell, hi: Cell) -> bool {
        self.bounds.is_some_and(|(a, b)| {
            lo.x <= b.x && hi.x >= a.x && lo.y <= b.y && hi.y >= a.y && lo.z <= b.z && hi.z >= a.z
        })
    }
    pub fn advance(&mut self, world: &mut World, dt: f32) {
        let Some([head, lip, pool]) = world.highlands_spring else {
            return;
        };
        self.clock += dt.max(0.) as f64;
        let frame = (self.clock * 30.) as u64;
        if self.frame == Some(frame) && self.revision == world.revision() {
            return;
        }
        let initial = self.frame.is_none();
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
                *speed = (9.81 * depth as f64 * frontier_world::voxel_size()).sqrt();
            }
        }
        self.revision = world.revision();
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
                let phase = (self.clock - age) * 8. + lane as f64 * 0.41;
                let speed = self.speed[(lane + 7) as usize] * (1. + 0.10 * phase.sin());
                let c = Cell {
                    x: start.x,
                    y: start.y - (0.5 * 9.81 * age * age * 16.).round() as i64,
                    z: start.z + 1 + (speed * age * 16.) as i64,
                };
                if c == last {
                    continue;
                }
                if c.y < pool.y - 24 || world.material(c) != Material::Air {
                    break;
                }
                if c.y != last.y && c.z != last.z {
                    let between = Cell { y: last.y, ..c };
                    if world.material(between) != Material::Air {
                        break;
                    }
                    cells.push(between);
                }
                cells.push(c);
                last = c;
                lo.x = lo.x.min(c.x);
                lo.y = lo.y.min(c.y);
                hi.x = hi.x.max(c.x);
                hi.z = hi.z.max(c.z);
            }
        }
        cells.sort_unstable();
        cells.dedup();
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
    assert!(jet
        .cells
        .iter()
        .all(|&c| world.material(c) == Material::Air));
    assert!(jet.speed[7] > jet.speed[0]);
    let initial = jet.cells.clone();
    jet.advance(&mut world, 0.25);
    assert_ne!(jet.cells, initial);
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
}
