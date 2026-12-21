//! Deterministic CPU checkpoints. Drive the real modules without launching a
//! window. Compare the first differing tick and component, including bitwise
//! float differences. Presentation dates are supplied in 1/720 second units.
use super::*;
use crate::{
    aircraft::{Aircraft, FlightInput},
    aircraft_model::ModelKind,
    falling_body::{checkpoint, skip_trial::Trial},
    pickaxe::{Lab, Setup},
};
use frontier_world::{FbmParams, FbmRecipe, FbmTerrain, World};
use glam::Vec3;

pub(crate) fn batches(rate: u64) -> Vec<u64> {
    let mut left = HZ * 2;
    let mut result = vec![];
    while left > 0 {
        let batch = if rate == 0 {
            [17, 5, 10, 16][result.len() % 4]
        } else {
            HZ / rate
        };
        let n = batch.min(left);
        result.push(n);
        left -= n;
    }
    result
}

pub(crate) fn compare<T: std::fmt::Debug + PartialEq>(
    scenario: &str,
    rate: u64,
    reference: &[T],
    actual: &[T],
) {
    for (i, (a, b)) in reference.iter().zip(actual).enumerate() {
        assert_eq!(
            a, b,
            "{scenario}, cadence {rate}, first different sample {i}"
        );
    }
    assert_eq!(
        reference.len(),
        actual.len(),
        "{scenario}, cadence {rate}, incomplete trace"
    );
}

#[test]
fn cadence_clock_never_drops_a_deadline() {
    for rate in [30, 60, 90, 120, 0] {
        for period in [BODY, VEHICLE, TOOL] {
            let mut clock = Clock::default();
            for n in batches(rate) {
                clock.advance(seconds(n), period);
            }
            assert_eq!(clock.tick, 2 * HZ, "rate {rate} period {period}");
        }
    }
}

#[test]
fn pick_trace_across_cadences() {
    let trace = |rate| {
        let mut lab = Lab::new(Setup::default());
        let mut clock = Clock::default();
        let mut frames = vec![];
        for n in batches(rate) {
            for _ in 0..clock.advance(seconds(n), TOOL) {
                match frames.len() {
                    0 => lab.hold(),
                    168 => lab.release(),
                    _ => {}
                }
                lab.tick();
                frames.push((
                    lab.pose.position,
                    lab.pose.rotation,
                    lab.voxel_count(),
                    lab.tool_mass(),
                    lab.loose.len(),
                ));
            }
        }
        frames
    };
    let reference = trace(120);
    assert_eq!(reference.len(), 480);
    for hz in [30, 60, 90, 0] {
        compare("pick", hz, &reference, &trace(hz));
    }
}

#[test]
fn skip_checkpoint_seek_across_cadences() {
    let terrain = FbmTerrain::new(
        7,
        FbmParams {
            recipe: FbmRecipe::Eroded,
            ..Default::default()
        },
    )
    .unwrap()
    .with_native_detail();
    let world = World::from_fbm_terrain(terrain);
    let trace = |rate, seek: Option<usize>| {
        let mut stone = Trial::new("flat").models.detached.remove(0);
        let mut clock = Clock::default();
        let mut frames = vec![];
        for n in batches(rate) {
            for _ in 0..clock.advance(seconds(n), BODY) {
                stone.advance(&world, seconds(BODY));
                let mut bytes = vec![];
                checkpoint::write(&mut bytes, std::slice::from_ref(&stone), std::iter::empty());
                if seek == Some(frames.len()) {
                    let (mut state, tail) = checkpoint::read(&bytes).unwrap();
                    assert!(tail.is_empty());
                    stone = state.bodies.remove(0);
                    stone.restored(&world);
                }
                let hash = bytes.iter().fold(0xcbf29ce484222325_u64, |h, &b| {
                    (h ^ u64::from(b)).wrapping_mul(1099511628211)
                });
                frames.push((stone.world_pose(), stone.native_cells(), hash));
            }
        }
        frames
    };
    let reference = trace(120, None);
    assert_eq!(reference.len(), 180);
    for (hz, tick) in [(30, 3), (60, 13), (90, 26), (0, 90)] {
        compare("skip", hz, &reference, &trace(hz, Some(tick)));
    }
}

#[test]
fn empty_world_free_fall_across_cadences() {
    if !enabled() {
        return;
    }
    let world = World::new(7);
    let trace = |rate| {
        let mut stone = Trial::new("flat").models.detached.remove(0);
        let mut elapsed = 0;
        let mut samples = vec![];
        for n in batches(rate) {
            let mut ticks = n;
            while ticks > 0 {
                let next = ticks.min(72 - elapsed % 72);
                stone.advance(&world, seconds(next));
                elapsed += next;
                ticks -= next;
                if elapsed % 72 == 0 {
                    samples.push(stone.world_pose());
                }
            }
        }
        samples
    };
    let reference = trace(120);
    for hz in [30, 60, 90, 0] {
        compare("empty", hz, &reference, &trace(hz));
    }
}

#[test]
fn runway_trace_across_cadences() {
    if !enabled() {
        return;
    }
    let (world, start) = crate::aircraft::tests::runway();
    let trace = |rate| {
        let mut camera = start;
        let mut plane = Aircraft::enter_as(&world, &mut camera, ModelKind::Da62);
        let mut frames = vec![];
        let mut elapsed = 0;
        for n in batches(rate) {
            let mut ticks = n;
            while ticks > 0 {
                let next = ticks.min(72 - elapsed % 72);
                let controls = FlightInput {
                    throttle_rate: 1.,
                    keyboard: true,
                    ..Default::default()
                };
                assert!(plane.advance(&mut camera, &world, controls, seconds(next)));
                elapsed += next;
                ticks -= next;
                if elapsed % 72 == 0 {
                    frames.push((camera.position, camera.yaw, camera.roll, camera.pitch));
                }
            }
        }
        frames
    };
    let reference = trace(120);
    assert_eq!(reference.len(), 20);
    for hz in [30, 60, 90, 0] {
        compare("DA62 roll", hz, &reference, &trace(hz));
    }
}

#[test]
fn still_water_rowing_trace_across_cadences() {
    if !enabled() {
        return;
    }
    let field = crate::ocean::Field::default();
    let trace = |rate| {
        let mut boat = crate::rowboat::Boat::new(false).0;
        let mut frames = vec![];
        let mut elapsed = 0;
        for n in batches(rate) {
            let mut ticks = n;
            while ticks > 0 {
                let next = ticks.min(72 - elapsed % 72);
                boat.advance(&field, Vec3::ZERO, seconds(next), [1., 1.]);
                elapsed += next;
                ticks -= next;
                if elapsed % 72 == 0 {
                    frames.push(boat.poses());
                }
            }
        }
        frames
    };
    let reference = trace(120);
    assert_eq!(reference.len(), 20);
    for hz in [30, 60, 90, 0] {
        compare("rowing", hz, &reference, &trace(hz));
    }
}
