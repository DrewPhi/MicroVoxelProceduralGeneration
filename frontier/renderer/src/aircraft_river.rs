//! Coupled DA62 impact on the unedited seed 19 reach. Uses the normal
//! flight, water, structural-load and detached-wreckage integration paths.
use super::*;
use crate::aircraft::checkpoint::{terrain_key, Field};
use crate::play_water::Interactions;

struct Run {
    world: World,
    plane: Option<Aircraft>,
    view: Camera,
    scene: destruction::Scene,
    water: Interactions,
}

#[derive(Default, Debug, PartialEq)]
struct Tick {
    wet_load: f32,
    terrain_energy: f32,
    terrain_impulse: Vec3,
    debris_reaction: Vec3,
    transfer_spin_error: Option<f32>,
}

impl Run {
    fn scene_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.scene.write_scene(&self.world, &mut out).unwrap();
        out
    }
    fn motion_bytes(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        self.water.write_motion(&self.world, &mut out).unwrap();
        out
    }

    // The terrain belongs to the world save. Use a separate copy at each
    // fork, so missed or duplicated excavation cannot fix itself on replay.
    fn restore(&mut self) -> Self {
        let world = self.world.clone();
        let mut water = Interactions::default();
        let bytes = self.motion_bytes();
        let mut input = bytes.as_slice();
        water.read_motion(&world, &mut input).unwrap();
        assert!(input.is_empty());
        let (plane, view, scene) = if let Some(p) = &self.plane {
            let bytes = p
                .encode_flight(self.view, &self.world, &self.scene)
                .unwrap();
            let (a, v, s) = Aircraft::decode_flight(&bytes, &world).unwrap();
            (Some(a), v, s)
        } else {
            let bytes = self.scene_bytes();
            let mut input = bytes.as_slice();
            let s = destruction::Scene::read_scene(&mut input, &world).unwrap();
            assert!(input.is_empty());
            eprintln!(
                "DA62 river wreckage {} bytes, {} restored bodies",
                bytes.len(),
                s.bodies.len()
            );
            (None, self.view, s)
        };
        let mut next = Self {
            world,
            plane,
            view,
            scene,
            water,
        };
        assert!(
            bytes == next.motion_bytes(),
            "water record changed on restore"
        );
        next
    }

    fn compare(&self, other: &Self, tick: usize) {
        assert_eq!(
            self.plane.is_some(),
            other.plane.is_some(),
            "pilot tick {tick}"
        );
        assert!(self.view == other.view, "camera tick {tick}");
        if let (Some(a), Some(b)) = (&self.plane, &other.plane) {
            let (mut x, mut y) = (Vec::new(), Vec::new());
            a.write_field(&mut x);
            b.write_field(&mut y);
            assert!(x == y, "aircraft state tick {tick}");
        }
        let x = self.scene_bytes();
        let y = other.scene_bytes();
        if x != y {
            panic!(
                "wreckage mismatch tick {tick}, first byte {:?}, lengths {}/{}",
                x.iter().zip(&y).position(|(a, b)| a != b),
                x.len(),
                y.len()
            );
        }
        assert_eq!(
            self.water.motion.contacts, other.water.motion.contacts,
            "wake contacts tick {tick}"
        );
        assert_eq!(
            terrain_key(&self.world),
            terrain_key(&other.world),
            "terrain tick {tick}"
        );
    }

    fn advance(&mut self, target: DVec3) -> Tick {
        let mut result = Tick::default();
        let surface = &mut self.water.motion;
        if let Some(plane) = &mut self.plane {
            let alive = plane.advance_coupled(
                &mut self.view,
                &self.world,
                FlightInput::default(),
                STEP,
                |_| Vec3::ZERO,
                1.,
                Some(surface),
            );
            surface.finish_replay_patch(&self.world);
            result.wet_load = plane.wet_nodes.iter().map(|n| n.force.length()).sum();
            if !alive {
                let loading = plane.dynamics.loading;
                let spin = axes(self.view) * (loading.inertia * plane.dynamics.angular_velocity);
                let momentum = loading.mass * plane.dynamics.velocity;
                let count = plane.damage.as_ref().unwrap().fragments.len();
                plane.wreck(self.view);
                let parts = &plane.damage.as_ref().unwrap().fragments;
                assert_eq!(parts.len(), count + 1);
                let root = &parts[count];
                let q = root.pose.orientation;
                let transferred =
                    q * (root.shape.inverse_inertia.inverse() * (q.conjugate() * root.angular));
                let error = spin.distance(transferred);
                assert!(
                    error <= 0.01 + spin.length() * 1e-5,
                    "spin {spin:?} -> {transferred:?}"
                );
                assert!(
                    momentum.distance(root.velocity * root.shape.mass)
                        <= 0.01 + momentum.length() * 1e-5
                );
                result.transfer_spin_error = Some(error);
            }
            let damage = plane.damage.as_mut().unwrap();
            for h in &damage.impacts {
                result.terrain_energy += h.energy;
                result.terrain_impulse += h.impulse;
            }
            self.scene.receive(&mut self.world, damage);
            if !alive {
                self.plane = None;
            }
        }
        self.scene.advance_with_surface(
            &mut self.world,
            target,
            STEP,
            |_| Vec3::ZERO,
            Some(surface),
        );
        // Compare the summed liquid reaction before the gameplay wake
        // budget and eye-distance cull. The splash is a local approximation.
        result.debris_reaction = self.scene.falling_fragments().map(|s| s.reaction).sum();
        self.water
            .impacts(&self.world, target, self.scene.falling_fragments());
        self.water.motion.observe(&self.world);
        self.water.motion.finish_replay_patch(&self.world);
        self.water.motion.advance(STEP);
        assert!(self
            .scene
            .bodies
            .iter()
            .all(|b| b.pose.center.is_finite() && b.velocity.is_finite() && b.angular.is_finite()));
        result
    }
}

use frontier_world::{Cell, FbmParams, FbmRecipe, FbmTerrain};

#[test]
#[ignore = "generated river DA62 impact and dynamic wreckage"]
fn da62_generated_river_entry() {
    assert!(physics::enabled(), "run the 6.4 candidate");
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
    let world = World::from_fbm_terrain(terrain)
        .with_vegetation()
        .with_module_flora(true);
    let target = DVec3::new(1862.40625, 140.625, 3665.84375);
    let wet = Cell::from_meters((target - DVec3::Y * 0.1).to_array());
    assert!(world.contains_water(wet));
    let mut view = Camera {
        position: target,
        yaw: 0.,
        pitch: -1.35,
        roll: 0.,
        ..Camera::fixture()
    };
    view.position -= (view.direction() * 9.).as_dvec3();
    let mut plane = Aircraft::enter_as(&world, &mut view, ModelKind::Da62);
    plane.enable_damage();
    let initial = plane.dynamics.loading.mass;
    let mut live = Run {
        world,
        plane: Some(plane),
        view,
        scene: destruction::Scene::default(),
        water: Interactions::default(),
    };
    let mut replay: Option<Run> = None;
    let mut first_wet = None;
    let mut first_break = None;
    let mut peak = 0.0_f32;
    let mut energy = 0.;
    let mut impulse = Vec3::ZERO;
    let mut reaction = Vec3::ZERO;
    let mut spin_error = None;
    // Restart before the first wet station, during breakup, then after the
    // original 120-tick crash. Compare every continuation to an unbroken run.
    for tick in 0..132 {
        if matches!(tick, 8 | 24 | 120) {
            if tick == 120 {
                assert!(live.plane.is_none());
            }
            if let Some(copy) = &mut replay {
                assert!(
                    live.motion_bytes() == copy.motion_bytes(),
                    "wake state tick {tick}"
                );
            }
            let restored = live.restore();
            live.compare(&restored, tick);
            replay = Some(restored);
        }
        let step = live.advance(target);
        if let Some(copy) = &mut replay {
            assert_eq!(step, copy.advance(target), "impact loads tick {tick}");
            live.compare(copy, tick);
        }
        if step.wet_load > 0. {
            first_wet.get_or_insert(tick);
            peak = peak.max(step.wet_load);
        }
        if !live.scene.bodies.is_empty() {
            first_break.get_or_insert(tick);
        }
        spin_error = spin_error.or(step.transfer_spin_error);
        energy += step.terrain_energy;
        impulse += step.terrain_impulse;
        reaction += step.debris_reaction;
        let retained = live.plane.as_ref().map_or(0., |a| a.dynamics.loading.mass);
        let detached = live.scene.bodies.iter().map(|b| b.shape.mass).sum::<f32>();
        assert!(
            (initial - retained - detached).abs() < 0.05,
            "mass ledger tick {tick}"
        );
        if tick == 119 {
            eprintln!("DA62 seed 19 first wet {first_wet:?} first separation {first_break:?} airborne {} peak station load sum {peak:.2} N terrain impact {energy:.2} J impulses {} retained {retained:.4} kg detached {detached:.4} kg in {} bodies, initial {initial:.4} kg",live.plane.is_some(),live.water.motion.contacts,live.scene.bodies.len());
        }
    }
    assert!(
        first_wet.is_some_and(|i| i >= 8) && peak.is_finite() && live.water.motion.contacts > 0
    );
    assert!(first_break.is_some_and(|i| i < 24));
    assert!(energy > 0. && impulse.length() > 0. && reaction.length() > 0.);
    assert!(
        live.motion_bytes() == replay.unwrap().motion_bytes(),
        "final wake state"
    );
    eprintln!("DA62 124 identical post-restore ticks, airframe terrain impulse {impulse:?} N s, debris water reaction {reaction:?} N s, final spin residual {:.6} kg m²/s",spin_error.unwrap());
}
