//! Standalone interactive mining may have thousands of airborne fragments.
//! Advance one bounded batch off-thread, publish all contacts together,
//! and keep the last complete state available for rendering and checkpoints.
//! Replays and coupled vehicle worlds retain their synchronous clock.
use super::Mining;
use crate::{
    aircraft::Air,
    falling_body::{contacts::SettledBodies, FallingBody},
    physics,
    voxel_waves::Surface,
};
use frontier_world::World;
use glam::DVec3;
use std::thread::JoinHandle;

struct Step {
    revision: u64,
    motion: u64,
    job: JoinHandle<(Vec<FallingBody>, SettledBodies)>,
}

#[derive(Default)]
pub(super) struct Pending {
    step: Option<Step>,
    invalidated: bool,
    elapsed: f32,
    late: bool,
}

impl Pending {
    pub(super) fn invalidate(&mut self) {
        self.invalidated = true;
    }
}

impl Mining {
    pub(super) fn step_contacts(
        &mut self,
        world: &World,
        eye: DVec3,
        dt: f32,
        surface: Option<&Surface>,
        air: Option<Air<'_>>,
        coupled: bool,
    ) {
        let independent = self.interactive_contacts
            && !coupled
            && surface.is_none_or(|s| s.shore.is_none() && s.dry_hull.is_none());
        let tick = physics::seconds(physics::BODY);
        self.worker.elapsed = (self.worker.elapsed + dt).min(3. * tick);
        if let Some(step) = &self.worker.step {
            // Never send the same water reaction twice while waiting.
            self.contacts.clear_sweeps();
            self.worker.invalidated |= !independent;
            if !step.job.is_finished() {
                if independent {
                    self.worker.late = true;
                    return;
                }
            } else {
                let step = self.worker.step.take().unwrap();
                let (next, contacts) = step.job.join().expect("detached contact worker");
                if !self.worker.invalidated
                    && step.revision == world.revision()
                    && step.motion == self.contacts.motion_revision
                    && next.len() == self.detached.len()
                    && next.iter().zip(&self.detached).all(|(a, b)| a.id == b.id)
                {
                    self.detached = next;
                    self.contacts = contacts;
                    return;
                }
            }
        }

        // Amortize submission and publication over up to two 60 Hz frames.
        // Once a batch misses a frame, admit a single rigid deadline until
        // the worker can keep up. Never grow an unbounded catch-up queue.
        let elapsed = std::mem::take(&mut self.worker.elapsed);
        let late = std::mem::take(&mut self.worker.late);
        if independent
            && self.worker.step.is_none()
            && dt > 0.
            && self.detached.len() >= 128
            && self
                .detached
                .iter()
                .filter(|b| !b.sleeping())
                .nth(127)
                .is_some()
        {
            let revision = world.revision();
            let motion = self.contacts.motion_revision;
            let mut contacts = self.contacts.fork_step();
            let mut next = self.detached.clone();
            let terrain = world.clone();
            let water = surface.map(Surface::collision_snapshot);
            let weather = air.map(|a| (a.frame.cloned(), a.fraction, a.fallback));
            let seconds = if late { elapsed.min(tick) } else { elapsed };
            let job = std::thread::Builder::new()
                .name("detached-contacts".into())
                .spawn(move || {
                    let air = weather.as_ref().map(|(frame, fraction, fallback)| Air {
                        frame: frame.as_ref(),
                        fraction: *fraction,
                        fallback: *fallback,
                    });
                    contacts.advance_in_air(
                        &mut next,
                        &terrain,
                        seconds,
                        Some(eye),
                        water.as_ref(),
                        air,
                    );
                    (next, contacts)
                });
            if let Ok(job) = job {
                self.worker.step = Some(Step {
                    revision,
                    motion,
                    job,
                });
                self.worker.invalidated = false;
                return;
            }
        }
        self.contacts
            .advance_in_air(&mut self.detached, world, dt, Some(eye), surface, air);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material};

    #[test]
    fn background_step_publishes_once_and_rejects_an_edited_world() {
        let mut world = World::new(7);
        let mut m = Mining::new(false);
        m.interactive_contacts = true;
        for i in 0..128 {
            let pivot = Cell {
                x: i * 4,
                y: 4096,
                z: 0,
            };
            m.detached.push(FallingBody::new(
                DetachedVoxelBody {
                    pivot,
                    module: None,
                    voxels: vec![PlantVoxel {
                        cell: pivot,
                        material: Material::Wood,
                        color: Material::Wood.color(),
                    }],
                },
                glam::Vec3::ZERO,
                7,
            ));
        }
        let dt = physics::seconds(physics::BODY);
        let wait = |m: &Mining| {
            let job = &m.worker.step.as_ref().unwrap().job;
            while !job.is_finished() {
                std::thread::yield_now();
            }
        };
        let y = m.detached[0].world_pose().0.y;
        m.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        wait(&m);
        assert_eq!(m.detached[0].world_pose().0.y, y);
        world.set(
            Cell {
                x: 0,
                y: 4095,
                z: 0,
            },
            Material::Stone,
        );
        m.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        assert_eq!(m.detached[0].world_pose().0.y, y);
        wait(&m);
        m.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        assert!(m.worker.step.is_none());
        assert!(m.detached[1].world_pose().0.y < y);
        assert!(m.detached[0].world_pose().0.y > m.detached[1].world_pose().0.y);
    }
}
