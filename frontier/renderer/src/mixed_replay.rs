// Persistent seed 19, 30 Hz presentation. This is a scripted physics
// exercise. Boarding, the cargo hoist and the final crane are actuators.
// The short run retains all events but shortens quiet intervals.
use super::*;
use crate::{
    aircraft_model::{self, ModelKind, Part},
    rowboat::{Boat, Layout},
    walking::{WalkingCamera, EYE_HEIGHT},
};
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};
use std::collections::BTreeMap;
const LIP: DVec3 = DVec3::new(1850.48, 151.05, 3660.75);
const DT: f32 = 1. / 30.;

struct State {
    world: World,
    mining: Mining,
    water: Interactions,
    boat: Boat,
    models: Mining,
    wreck: Option<Wreck>,
}
struct Wreck {
    scene: crate::destruction::Scene,
    mass: f32,
    water_impulse: f64,
}

impl Wreck {
    fn bytes(&self, world: &World) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.scene.write_scene(world, &mut bytes).unwrap();
        bytes
    }

    fn restore(&self, world: &World) -> Self {
        let bytes = self.bytes(world);
        let mut input = bytes.as_slice();
        let scene = crate::destruction::Scene::read_scene(&mut input, world).unwrap();
        assert!(input.is_empty());
        let restored = Self {
            scene,
            mass: self.mass,
            water_impulse: self.water_impulse,
        };
        assert!(restored.bytes(world) == bytes);
        assert!(restored.scene.bodies[0].source.is_some());
        assert!(!restored.scene.bodies[0].shape.collision_points.is_empty());
        restored
    }
}

// The crane releases one intact outboard station through the same structural
// separation path as an in-flight failure. Only the released part enters play.
fn release_wing(state: &mut State, origin: DVec3) -> Wreck {
    use crate::{
        aircraft::{self, Aircraft},
        aircraft_damage as damage,
    };
    let target = (0_i32..=10)
        .flat_map(|r| {
            (-r..=r).flat_map(move |x| {
                (-r..=r)
                    .filter(move |z| x.abs().max(z.abs()) == r)
                    .map(move |z| origin + DVec3::new(x as f64, 0., z as f64))
            })
        })
        .find(|&p| {
            p.distance(state.boat.position()) > 3.
                && [-0.6, 0., 0.6].into_iter().all(|x| {
                    [-0.6, 0., 0.6].into_iter().all(|z| {
                        let site = p + DVec3::new(x, 0., z);
                        state
                            .world
                            .contains_water(Cell::from_meters((site - DVec3::Y * 0.25).to_array()))
                            && (0..=5).all(|h| {
                                !state
                                    .world
                                    .material_without_fluid(Cell::from_meters(
                                        (site + DVec3::Y * h as f64).to_array(),
                                    ))
                                    .is_blocking()
                            })
                    })
                })
        })
        .expect("open water for wing release");
    let mut pose = Camera {
        position: target + DVec3::Y * 5.,
        ..Camera::fixture()
    };
    let mut plane = Aircraft::enter_as(&state.world, &mut pose, ModelKind::Da62);
    plane.enable_damage();
    pose.yaw = 0.;
    pose.pitch = 0.;
    pose.roll = 0.;
    let station = &damage::asset_for(ModelKind::Da62).structure[8];
    let axes = aircraft::axes(pose);
    pose.position = target + DVec3::Y * 5. - (axes * station.center).as_dvec3();
    let view = plane.presentation(pose);
    let node = plane.node(pose);
    let cg = axes.transpose() * (node.center - pose.position).as_vec3();
    let damage = plane.damage.as_mut().unwrap();
    damage::separate(
        1 << 8,
        damage,
        view,
        cg,
        node.inverse_mass.recip() as f32,
        Vec3::NEG_Y * 5.,
        Vec3::ZERO,
    );
    let mut scene = crate::destruction::Scene::interactive();
    scene.receive(&mut state.world, damage);
    assert_eq!(scene.bodies.len(), 1);
    assert_eq!(scene.bodies[0].shape.mass, station.mass);
    eprintln!("DA62 wing release over {target:?}, {} kg", station.mass);
    Wreck {
        scene,
        mass: station.mass,
        water_impulse: 0.,
    }
}

impl State {
    fn save(&mut self) -> (Vec<u8>, Vec<u8>) {
        self.mining.finish_pending(&mut self.world).unwrap();
        (
            encode(&self.world, &self.mining, &mut self.water).unwrap(),
            self.boat.encode(&self.water.motion.ocean).unwrap(),
        )
    }
    fn ledger(&self) {
        let [input, upper, film, pool, export, _, initial, back] =
            self.water.voxels.spillway_counts();
        assert_eq!(
            input + initial + back,
            upper + film + pool + export + self.water.voxels.counts()[1]
        );
    }
    fn tick(&mut self, eye: DVec3, drive: [f32; 2], wind: Vec3) -> [f64; 4] {
        let start = Instant::now();
        self.water
            .motion
            .ocean
            .advance(self.boat.position(), 19, DT, |_| {
                glam::Vec2::new(wind.x, wind.z)
            });
        if let Some(wreck) = &mut self.wreck {
            let air = crate::aircraft::Air {
                frame: None,
                fraction: 0.,
                fallback: wind,
            };
            let scene = &mut wreck.scene;
            scene.advance_in_air(&mut self.world, eye, DT, air, Some(&self.water.motion));
            scene.release_ejecta(&mut self.mining);
            if let Some(cuts) = scene.support_cuts.as_mut().filter(|c| !c.is_empty()) {
                self.mining
                    .support
                    .request(&self.world, std::mem::take(cuts), Vec3::ZERO);
            }
            self.mining.track_wreckage(true);
            self.mining.advance_in_scene(
                &mut self.world,
                Camera::fixture(),
                false,
                DT,
                Some(&self.water.motion),
                None,
                Some(air),
                None,
            );
            if self.mining.pending() {
                self.mining.finish_pending(&mut self.world).unwrap();
            }
            wreck.water_impulse += scene
                .falling_fragments()
                .map(|s| f64::from(s.reaction.length()))
                .sum::<f64>();
            self.water
                .impacts(&self.world, eye, scene.falling_fragments());
            let before = self.boat.contact_pose();
            let grid = self.models.detached.first_mut().unwrap();
            let (pivot, q) = self.boat.poses()[0];
            grid.set_model_pose(pivot, q);
            self.boat
                .advance_on(&self.world, &self.water.motion, wind, DT, drive);
            scene.resolve_actors_in(
                &mut self.mining.detached,
                &mut self.mining.contacts,
                Some((&mut self.boat, before, grid)),
                &self.world,
                DT,
            );
            assert!(scene.bodies.iter().all(|part| part.pose.center.is_finite()
                && part.pose.orientation.is_finite()
                && part.velocity.is_finite()
                && part.angular.is_finite()));
        } else {
            self.boat.advance_in(
                &self.water.motion.ocean.field,
                wind,
                DT,
                drive,
                Some(&self.world),
            );
        }
        assert!(self.boat.position().is_finite());
        let hull = Instant::now();
        let stage = self.boat.stage();
        self.water
            .motion
            .track(&self.world, self.boat.position(), stage);
        for (point, j) in self.boat.wake {
            self.water.motion.push(&self.world, point, stage, j, 0.18);
        }
        self.water.motion.finish_replay_patch(&self.world);
        self.water.motion.advance(DT);
        let waves = Instant::now();
        if self.wreck.is_none() {
            self.mining
                .advance(&mut self.world, Camera::fixture(), false, DT);
            if self.mining.pending() {
                self.mining.finish_pending(&mut self.world).unwrap();
            }
        }
        let solid = Instant::now();
        flow(&self.world, &self.mining, &mut self.water, eye, DT);
        self.ledger();
        [hull - start, waves - hull, solid - waves, solid.elapsed()]
            .map(|d| d.as_secs_f64() * 1000.)
    }
}

// Suspend native stone on two cells. Removing the last support exercises
// the real component search. The hoist never writes a falling pose.
fn prepare(state: &mut State) -> [Cell; 2] {
    let (lip, head, [dx, dz]) = *state
        .water
        .voxels
        .upstream_faces()
        .iter()
        .min_by_key(|(p, h, _)| h - p.y)
        .unwrap();
    let r = 8;
    let c = Cell {
        x: lip.x + r * dx,
        y: head,
        z: lip.z + r * dz,
    };
    let mut changes = vec![];
    for x in c.x - r - 1..=c.x + r + 1 {
        for z in c.z - r - 1..=c.z + r + 1 {
            let bed = state.world.column(x, z).ground_height_cells();
            let inside = x.abs_diff(c.x) <= r as u64 && z.abs_diff(c.z) <= r as u64;
            for y in bed.min(head - 2)..=head + 13 {
                let stone = inside
                    && (y < head - 1
                        || (head + 1..=head + 8).contains(&y)
                        || (x == c.x && z == c.z && y <= head));
                if inside || y >= head {
                    changes.push((
                        Cell { x, y, z },
                        if stone {
                            Material::Stone
                        } else {
                            Material::Air
                        },
                    ));
                }
            }
        }
    }
    state.world.set_batch(changes);
    state.water.read_local(&state.world, &mut &[][..]).unwrap();
    [Cell { y: head - 1, ..c }, c]
}

// A real DA62 control surface, placed above the measured river. Like the
// generic airframe stress fixture, use the rigid stone material surrogate.
fn drop_aileron(state: &mut State, point: DVec3) {
    let parts = aircraft_model::solid_parts_for(ModelKind::Da62);
    let part = &parts[Part::LeftAileron as usize];
    assert!(!part.is_empty());
    let pivot = Cell::from_meters((point + DVec3::Y * 5.).to_array());
    let origin = part.keys().fold(IVec3::ZERO, |sum, v| sum + *v) / part.len() as i32;
    let mut voxels: Vec<_> = part
        .iter()
        .map(|(p, &color)| PlantVoxel {
            cell: offset(pivot, *p - origin),
            material: Material::Stone,
            color,
        })
        .collect();
    voxels.sort_by_key(|v| v.cell);
    eprintln!("DA62 aileron lattice {} cells", voxels.len());
    state.mining.ingest_detached(
        vec![DetachedVoxelBody {
            pivot,
            voxels,
            module: None,
        }],
        Vec3::NEG_Y * 60.,
        19,
    );
}

fn run(period: usize, real_wing: bool) {
    assert!(crate::physics::enabled());
    let terrain = FbmTerrain::new(
        19,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail()
    .with_physical_waterfalls();
    let base = World::from_fbm_terrain(terrain)
        .with_vegetation()
        .with_module_flora(true);
    let (world, mining, water) = load(base.clone(), true, vec![LIP], None).unwrap();
    let (boat, models) = Boat::river_trial(&world);
    let origin = boat.position();
    let mut main = State {
        world,
        mining,
        water,
        boat,
        models,
        wreck: None,
    };
    main.boat.toggle_mooring();
    let prop = prepare(&mut main);
    eprintln!(
        "Start river {origin:?}, ledge {prop:?}, {} open faces",
        main.water.voxels.upstream_faces().len()
    );
    let mut walker = WalkingCamera::default();
    let mut eye = (origin + DVec3::Y * EYE_HEIGHT).to_array();
    let mut wet = 0f64;
    let mut saved = None;
    let mut gate = BTreeMap::new();
    let mut durations = Vec::new();
    let mut costs = [0.; 4];
    let mut opened = 0;
    let mut closed = 0;
    let mut cells = 0;
    let mut restarted: Option<State> = None;
    let begin = Instant::now();
    for tick in 0..6 * period {
        let then = Instant::now();
        let (phase, t) = (tick / period, tick % period);
        if phase == 0 && t < 90 {
            walker.water_input(Some(origin.y), false, [0.; 2]);
            eye = walker.advance(&main.world, eye, [0., 0.25], false, f64::from(DT));
            wet = wet.max(walker.wet_fraction());
        }
        if (phase, t) == (0, 100) {
            let pivot = Cell::from_meters((origin + DVec3::Y * 1.4 + DVec3::X * 1.5).to_array());
            let voxels = (0..9)
                .map(|i| PlantVoxel {
                    cell: offset(pivot, IVec3::new(i % 3, 0, i / 3)),
                    material: Material::Stone,
                    color: Material::Stone.color(),
                })
                .collect();
            main.mining.ingest_detached(
                vec![DetachedVoxelBody {
                    pivot,
                    voxels,
                    module: None,
                }],
                Vec3::Z * 15.,
                19,
            );
        }
        if (phase, t) == (2, 0) {
            main.world.set_batch(prop.map(|p| (p, Material::Air)));
            main.mining
                .support
                .request(&main.world, prop.to_vec(), Vec3::ZERO);
            main.mining.finish_pending(&mut main.world).unwrap();
            cells = main.mining.detached.iter().map(|b| b.native_cells()).sum();
            assert!(cells >= 17 * 17 * 8);
        }
        if (phase, t) == (2, 90) {
            let faces = main.water.voxels.upstream_faces();
            opened = faces.len();
            for &(c, head, _) in faces.iter().take(opened / 4) {
                for y in main.world.column(c.x, c.z).ground_height_cells()..=head {
                    let p = Cell { y, ..c };
                    gate.insert(p, main.world.material_without_fluid(p));
                }
            }
            main.world
                .set_batch(gate.keys().map(|&p| (p, Material::Stone)));
        }
        if (phase, t) == (2, 100) {
            closed = main.water.voxels.upstream_faces().len();
            assert!(closed < opened && closed > 0, "gate {opened} -> {closed}");
        }
        if (phase, t) == (3, 45) {
            let start = Instant::now();
            eprintln!("Taking on {} litres", 1000. * main.boat.carried_water());
            assert!(main.boat.carried_water() > 0.);
            let checkpoint = main.save();
            let write = start.elapsed();
            let (world, mining, water) =
                load(base.clone(), true, vec![LIP], Some(&checkpoint.0)).unwrap();
            let (boat, models, _) = Boat::decode(&checkpoint.1).unwrap();
            // The world owns the wave history. The hull cannot repair a
            // missing ocean or wake when comparing continuation bytes.
            let mut copy = State {
                world,
                mining,
                water,
                boat,
                models,
                wreck: None,
            };
            eprintln!(
                "Mid-breach checkpoint {}+{} bytes, encode {write:?}, restore {:?}",
                checkpoint.0.len(),
                checkpoint.1.len(),
                start.elapsed() - write
            );
            assert!(copy.save() == checkpoint);
            saved = Some(checkpoint);
            restarted = Some(copy);
        }
        if real_wing && (phase, t) == (5, 0) {
            let wing = release_wing(&mut main, origin);
            let copy = restarted.as_mut().unwrap();
            copy.wreck = Some(wing.restore(&copy.world));
            main.wreck = Some(wing);
        }
        if real_wing && (phase, t) == (5, 5) {
            // Restore a moving body before impact, independently of the
            // earlier world/hull checkpoint and the continuous reference.
            let copy = restarted.as_mut().unwrap();
            copy.wreck = Some(copy.wreck.as_ref().unwrap().restore(&copy.world));
        }
        for (i, s) in std::iter::once(&mut main)
            .chain(restarted.iter_mut())
            .enumerate()
        {
            let layout = match (phase, t) {
                (0, 120) => Some(Layout {
                    cargo: 1,
                    breach: false,
                }),
                (1, 60) => Some(Layout {
                    cargo: -1,
                    breach: false,
                }),
                (3, 0) => Some(Layout {
                    cargo: -1,
                    breach: true,
                }),
                (3, 60) => Some(Layout {
                    cargo: -1,
                    breach: false,
                }),
                (5, 120) => Some(Layout::default()),
                _ => None,
            };
            if let Some(layout) = layout {
                s.boat.refit(layout, &mut s.models);
            }
            s.boat.bail = phase == 3 && t >= 60;
            if !real_wing && (phase, t) == (5, 0) {
                drop_aileron(s, origin);
            }
            if (phase, t) == (5, 90) {
                s.world.set_batch(gate.iter().map(|(&p, &m)| (p, m)));
            }
            let view = if i == 0 && phase == 4 {
                LIP + DVec3::X * 6000.
            } else {
                LIP
            };
            let drive = if phase == 1 && t < 120 {
                [1., 1.]
            } else {
                [0., 0.]
            };
            let wind = if phase == 1 {
                Vec3::new(-4., 0., 6.)
            } else {
                Vec3::ZERO
            };
            let times = s.tick(view, drive, wind);
            if i == 0 {
                for (sum, t) in costs.iter_mut().zip(times) {
                    *sum += t;
                }
            }
        }
        durations.push(then.elapsed().as_secs_f64() * 1e3);
        if t == period - 1 {
            if let Some(copy) = &mut restarted {
                if real_wing && phase == 5 {
                    let x = main.wreck.as_ref().unwrap();
                    let y = copy.wreck.as_ref().unwrap();
                    assert!(
                        x.bytes(&main.world) == y.bytes(&copy.world),
                        "wing replay diverged"
                    );
                    assert_eq!(x.water_impulse, y.water_impulse);
                    assert!(x.water_impulse.is_finite() && x.water_impulse > 0.);
                    let mass = x
                        .scene
                        .bodies
                        .iter()
                        .map(|part| part.shape.mass)
                        .sum::<f32>();
                    assert!((mass - x.mass).abs() < 1e-4 * x.mass);
                    eprintln!(
                        "Wing mass {mass} kg, accumulated water impulse magnitude {} N s",
                        x.water_impulse
                    );
                }
                let a = main.save();
                let b = copy.save();
                assert!(
                    a.0 == b.0,
                    "world diverged at tick {tick}, first differing byte {:?}",
                    a.0.iter().zip(&b.0).position(|(a, b)| a != b)
                );
                assert!(a.1 == b.1, "hull diverged at tick {tick}");
            }
            durations.sort_by(f64::total_cmp);
            eprintln!("phase {phase} tick {} elapsed {:?} p50/p95/max {:?} ms, {} bodies, ledger {:?}, {}",tick+1,begin.elapsed(),
                [durations[period/2],durations[period*95/100],durations[period-1]],main.mining.detached.len(),
                main.water.voxels.spillway_counts(),main.boat.summary());
            let [hull, wake, rigid, waterfall] = costs.map(|n| n / period as f64);
            if main.wreck.is_some() {
                eprintln!(
                    "single history mean ms coupled actors, wake, waterfall {:?}",
                    [hull + rigid, wake, waterfall]
                );
            } else {
                eprintln!(
                    "single history mean ms hull, wake, rigid, waterfall {:?}",
                    [hull, wake, rigid, waterfall]
                );
            }
            eprintln!(
                "film, parcels, publication ms {:?}",
                main.water.voxels.cost.map(|n| n * 1000. / period as f64)
            );
            main.water.voxels.cost = [0.; 3];
            costs = [0.; 4];
            durations.clear();
        }
    }
    assert_eq!(main.boat.elapsed, (6 * period) as f32 / 30.);
    assert!(saved.is_some() && wet > 0.);
    let end = main.water.voxels.upstream_faces().len();
    eprintln!(
        "Final gate {opened} -> {closed} -> {end}, released set {cells} cells, wet fraction {wet}"
    );
    assert!(end > closed);
}

#[test]
#[ignore = "scripted seed 19 mixed physics smoke"]
fn mixed_river_smoke() {
    run(180, false);
}
#[test]
#[ignore = "30 simulated minutes plus parallel restored history from the breach"]
fn mixed_river_half_hour() {
    run(9000, false);
}

#[test]
#[ignore = "mixed river with a detached DA62 wing and airborne restore"]
fn mixed_river_real_wing_smoke() {
    run(180, true);
}

#[test]
#[ignore = "30 simulated minutes with a detached DA62 wing and airborne restore"]
fn mixed_river_real_wing_half_hour() {
    run(9000, true);
}
