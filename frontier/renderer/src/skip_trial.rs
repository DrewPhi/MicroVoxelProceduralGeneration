//! A repeatable launch fixture using the ordinary detached-body solver.
use super::*;
use crate::{mining::Mining, play_water::Interactions};
use std::time::Instant;

const START: DVec3 = DVec3::new(0., 0.4, -5500.);
pub(crate) struct Trial {
    pub models: Mining,
    bodies: contacts::SettledBodies,
    clock: f32,
    mode: String,
    pub elapsed: f32,
    skips: usize,
    pending: bool,
    entry_y: f64,
    pub times: Vec<f64>,
    pub events: Vec<(f32, f32)>,
}
impl Trial {
    pub fn new(mode: &str) -> Self {
        let mut voxels = Vec::new();
        for z in -2..=2 {
            for x in -2..=2 {
                for y in -1..=1 {
                    let include = if mode == "round" {
                        x * x + y * y + z * z <= 2
                    } else {
                        y == 0 && x * x + z * z <= 5
                    };
                    if include {
                        voxels.push(PlantVoxel {
                            cell: Cell { x, y, z },
                            material: Material::Stone,
                            color: if z == 0 {
                                [0.8, 0.56, 0.32]
                            } else {
                                [0.36, 0.32, 0.28]
                            },
                        });
                    }
                }
            }
        }
        let mut b = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        b.center = START;
        b.rotation = Quat::from_rotation_z(21f32.to_radians());
        b.angular = b.rotation * Vec3::Y * if mode == "nospin" { 0. } else { 210. };
        b.velocity = match mode {
            "steep" => Vec3::new(18., -18., 0.),
            "slow" => Vec3::new(4., -1.55, 0.),
            _ => Vec3::new(26., -1.55, 0.),
        };
        let mut models = Mining::default();
        models.detached.push(b);
        Self {
            models,
            bodies: Default::default(),
            clock: 0.,
            mode: mode.to_owned(),
            elapsed: 0.,
            skips: 0,
            pending: false,
            entry_y: 0.,
            times: vec![],
            events: vec![],
        }
    }
    pub fn position(&self) -> DVec3 {
        self.models.detached[0].center
    }
    pub fn advance(&mut self, world: &World, water: &mut Interactions, dt: f32) {
        self.clock += dt;
        while self.clock >= STEP && self.elapsed < 3. && self.position().y > -1. {
            self.clock -= STEP;
            self.elapsed += STEP;
            let p = self.position();
            let start = Instant::now();
            self.bodies.advance_with_surface(
                &mut self.models.detached,
                world,
                STEP,
                Some(p),
                Some(&water.motion),
            );
            self.times.push(start.elapsed().as_secs_f64() * 1000.);
            let b = &self.models.detached[0];
            let hit = b.immersion.hydro.reaction.y < -1e-4;
            if hit && !self.pending {
                self.events.push((self.elapsed, b.center.x as f32));
                self.entry_y = b.center.y;
                self.pending = true;
            }
            if self.pending && !hit && b.velocity.y > 0. {
                let bottom = b
                    .pose_bounds(Pose {
                        center: b.center,
                        orientation: b.rotation,
                    })
                    .0
                    .y;
                let stage = water.motion.stage(b.center, Some(0.)).unwrap_or(0.);
                if bottom > stage + voxel_size() && b.center.y > self.entry_y + voxel_size() {
                    self.skips += 1;
                    self.pending = false;
                }
            }
            water.impacts(world, p, self.bodies.water_impacts(&self.models.detached));
            water.motion.finish_replay_patch(world);
        }
    }
    pub fn report(&self) {
        let mut t = self.times.clone();
        t.sort_by(f64::total_cmp);
        if t.is_empty() {
            return;
        }
        let ms = |q: usize| t[(t.len() - 1) * q / 100];
        eprintln!("Skip trial {}: {} skips, {:.2}m, {:.3}s, {} ticks, rigid ms median {:.3} p95 {:.3} max {:.3}, entries {:?}",self.mode,self.skips,self.position().x,self.elapsed,t.len(),ms(50),ms(95),t.last().unwrap(),self.events);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // Hold the incident field fixed. Compare every byte of canonical body
    // state on the first wet tick and through the remaining rebound.
    #[test]
    fn restore_during_skip_matches_every_tick() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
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
        let save = |b: &FallingBody| {
            let mut data = Vec::new();
            checkpoint::write(&mut data, std::slice::from_ref(b), std::iter::empty());
            data
        };
        let mut original = Trial::new("flat").models.detached.remove(0);
        original.advance(&world, STEP * 0.375);
        for _ in 0..12 {
            original.advance(&world, STEP);
        }
        let bytes = save(&original);
        let (mut saved, rest) = checkpoint::read(&bytes).unwrap();
        assert!(rest.is_empty());
        let mut copy = saved.bodies.remove(0);
        copy.restored(&world);
        let mut impact = false;
        for tick in 12..180 {
            original.advance(&world, STEP);
            copy.advance(&world, STEP);
            impact |= original.immersion.hydro.reaction.length_squared() > 0.;
            let (a, b) = (save(&original), save(&copy));
            if a != b {
                panic!(
                    "tick {tick}, first divergent checkpoint byte {:?}",
                    a.iter().zip(&b).position(|(a, b)| a != b)
                );
            }
        }
        assert!(impact);
    }

    #[test]
    fn level_water_controls() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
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
        for mode in ["flat", "round", "steep", "slow", "nospin"] {
            let mut t = Trial::new(mode);
            let mut water = Interactions::default();
            // Freeze the input waterline. Splash workers must not change
            // the next test step according to wall-clock scheduling.
            t.advance(&world, &mut water, STEP * 270.);
            t.report();
            assert!(t.position().is_finite());
            assert!(t
                .events
                .first()
                .is_some_and(|&(time, _)| time > 0. && time < 0.3));
            if mode == "flat" {
                assert!(t.skips > 0 && t.position().x > 10.);
            }
            if matches!(mode, "steep" | "slow") {
                assert_eq!(t.skips, 0);
                assert!(t.position().y < -0.9);
            }
        }
    }
}
