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
    slots: Option<Vec<usize>>,
    job: JoinHandle<(Vec<FallingBody>, SettledBodies)>,
}

#[derive(Default)]
pub(super) struct Pending {
    step: Option<Step>,
    invalidated: bool,
    elapsed: f32,
    late: bool,
    chips: SettledBodies,
    published: u64,
    discarded: u64,
    stale_revision: bool,
    recovered: u64,
    waits: u64,
    peak_elapsed: f32,
    skipped: f64,
}

impl Pending {
    pub(super) fn report(&self) -> String {
        format!(
            concat!(
                "{{\"in_flight\":{},\"published\":{},\"discarded\":{},",
                "\"waiting_frames\":{},\"buffered_ms\":{},",
                "\"peak_buffered_ms\":{},\"clipped_ms\":{},\"recovered\":{}}}"
            ),
            self.step.is_some(),
            self.published,
            self.discarded,
            self.waits,
            self.elapsed * 1000.,
            self.peak_elapsed * 1000.,
            self.skipped * 1000.,
            self.recovered
        )
    }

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
            && self.contacts.walker.is_none()
            && surface.is_none_or(|s| s.shore.is_none() && s.dry_hull.is_none());
        // Dense crowns from older saves can contain thousands of loose
        // wood chips. Keep trunk/limb contacts on the live clock. Chips
        // still integrate wind, buoyancy and terrain on their own clock,
        // without rewinding the entire tree on each interlocked twig.
        let split = independent
            && self.detached.len() >= 256
            && self
                .detached
                .iter()
                .filter(|b| b.splinter)
                .nth(255)
                .is_some()
            && self
                .detached
                .iter()
                .filter(|b| !b.splinter && !b.sleeping())
                .nth(127)
                .is_none();
        if split && !self.contacts.split_timber {
            // Preserve the first foreground sweep too.
            self.worker.chips = SettledBodies::default();
            self.worker.chips.chip_targets(&self.detached);
        }
        self.contacts.split_timber = split;
        if split {
            self.contacts
                .advance_in_air(&mut self.detached, world, dt, Some(eye), surface, air);
        }
        let tick = physics::seconds(physics::BODY);
        let requested = self.worker.elapsed + dt;
        self.worker.elapsed = requested.min(3. * tick);
        if self.worker.step.is_some() {
            self.worker.peak_elapsed = self.worker.peak_elapsed.max(self.worker.elapsed);
            self.worker.skipped += f64::from(requested - self.worker.elapsed);
        }
        let mut recover_revision = false;
        if let Some(step) = &self.worker.step {
            // Never send the same water reaction twice while waiting.
            if !split {
                self.contacts.clear_sweeps();
            }
            self.worker.invalidated |= !independent || split != step.slots.is_some();
            if !step.job.is_finished() {
                if independent && split == step.slots.is_some() {
                    self.worker.waits += 1;
                    self.worker.late = true;
                    return;
                }
            } else {
                let step = self.worker.step.take().unwrap();
                let (next, mut contacts) = step.job.join().expect("detached contact worker");
                // Repeated live edits (a pump, finite water, continuous fire)
                // can invalidate every worker output. Keep the first retry
                // asynchronous. On the second consecutive revision miss,
                // integrate one fresh deadline without replaying stale work.
                let stale = !self.worker.invalidated && step.revision != world.revision();
                recover_revision = stale && self.worker.stale_revision;
                self.worker.stale_revision = stale && !recover_revision;
                if let Some(slots) = step.slots {
                    if !self.worker.invalidated
                        && step.revision == world.revision()
                        && contacts.chip_geometry_matches(&self.detached)
                        && slots
                            .iter()
                            .zip(&next)
                            .all(|(&i, b)| self.detached.get(i).is_some_and(|a| a.id == b.id))
                    {
                        self.contacts.publish_chips(
                            &mut self.detached,
                            &slots,
                            next,
                            &mut contacts,
                        );
                        self.worker.published += 1;
                        self.worker.chips = contacts;
                        return;
                    }
                } else if !self.worker.invalidated
                    && step.revision == world.revision()
                    && step.motion == self.contacts.motion_revision
                    && next.len() == self.detached.len()
                    && next.iter().zip(&self.detached).all(|(a, b)| a.id == b.id)
                {
                    self.worker.published += 1;
                    self.detached = next;
                    self.contacts = contacts;
                    return;
                }
                self.worker.discarded += 1;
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
            && (split
                || self
                    .detached
                    .iter()
                    .filter(|b| !b.sleeping())
                    .nth(127)
                    .is_some())
        {
            let revision = world.revision();
            if recover_revision && !split {
                self.contacts.advance_in_air(
                    &mut self.detached,
                    world,
                    elapsed.min(tick),
                    Some(eye),
                    surface,
                    air,
                );
                self.worker.recovered += 1;
                self.worker.skipped += f64::from((elapsed - tick).max(0.));
                return;
            }
            let motion = self.contacts.motion_revision;
            let (mut contacts, mut next, slots) = if split {
                let mut contacts = std::mem::take(&mut self.worker.chips);
                let rebuild = contacts.chip_targets(&self.detached);
                let slots: Vec<_> = self
                    .detached
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| {
                        ((b.splinter && (rebuild || contacts.touches_moving_support(b)))
                            || b.needs_chip_step(revision, surface))
                        .then_some(i)
                    })
                    .collect();
                if slots.is_empty() {
                    self.worker.chips = contacts;
                    return;
                }
                let mut next: Vec<_> = slots.iter().map(|&i| self.detached[i].clone()).collect();
                if recover_revision {
                    // Trunks have already advanced above. Only step the
                    // fresh chip subset and append its contact reactions.
                    contacts.advance_in_air(
                        &mut next,
                        world,
                        elapsed.min(tick),
                        Some(eye),
                        surface,
                        air,
                    );
                    self.contacts
                        .publish_chips(&mut self.detached, &slots, next, &mut contacts);
                    self.worker.chips = contacts;
                    self.worker.recovered += 1;
                    self.worker.skipped += f64::from((elapsed - tick).max(0.));
                    return;
                }
                (contacts, next, Some(slots))
            } else {
                (self.contacts.fork_step(), self.detached.clone(), None)
            };
            let terrain = world.clone();
            let water = surface.map(Surface::collision_snapshot);
            let weather = air.map(|a| (a.frame.cloned(), a.fraction, a.fallback));
            let seconds = if late && !split {
                elapsed.min(tick)
            } else {
                elapsed
            };
            self.worker.skipped += f64::from(elapsed - seconds);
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
                    slots,
                    job,
                });
                self.worker.invalidated = false;
                return;
            }
        }
        if split {
            return;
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
        // The first chip lands during the publication check. Keep 128
        // airborne for the subsequent repeated-stale worker scenario.
        background_step(129);
    }

    #[test]
    fn heavy_body_moves_every_tick_while_timber_chips_run_independently() {
        background_step(256);
    }

    #[test]
    fn walker_invalidates_pending_motion_and_steps_foreground_once() {
        let world = World::empty(7);
        let dt = physics::seconds(physics::BODY);
        let mut mining = Mining::new(false);
        mining.interactive_contacts = true;
        for i in 0..128 {
            let pivot = Cell { x: i * 8, y: 128, z: 0 };
            mining.detached.push(FallingBody::new(DetachedVoxelBody {
                pivot, module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot, material: Material::Wood, color: Material::Wood.color(),
                }],
            }, glam::Vec3::ZERO, 7));
        }
        mining.detached[0].launch(
            DVec3::new(-0.75, 0.875, 0.), glam::Quat::IDENTITY,
            glam::Vec3::X * (1.5 / dt), glam::Vec3::ZERO,
        );
        let mut expected = mining.detached[1].clone();
        expected.advance(&world, dt);
        mining.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        let job = &mining.worker.step.as_ref().unwrap().job;
        while !job.is_finished() { std::thread::yield_now(); }
        let mut camera = crate::walking::WalkingCamera::default();
        camera.leave_seat([0., crate::walking::EYE_HEIGHT, 0.], [0.; 3]);
        mining.contacts.walker = camera.rubble_target(0.);
        mining.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        mining.contacts.walker.take().unwrap().publish(&mut camera);
        assert!(mining.worker.step.is_none());
        assert_eq!((mining.worker.published, mining.worker.discarded), (0, 1));
        assert!(camera.velocity()[0] > 0.);
        assert!(mining.detached[0].world_pose().0.x < 0.);
        assert_eq!(mining.detached[1].world_pose(), expected.world_pose());
    }

    fn background_step(chips: i64) {
        let mut world = World::new(7);
        let mut m = Mining::new(false);
        m.interactive_contacts = true;
        for i in 0..chips {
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
        let split = chips == 256;
        if split {
            let pivot = Cell {
                x: -100,
                y: 4096,
                z: 0,
            };
            m.detached.push(FallingBody::new(
                DetachedVoxelBody {
                    pivot,
                    module: None,
                    voxels: (0..64)
                        .map(|dy| PlantVoxel {
                            cell: Cell {
                                y: pivot.y + dy,
                                ..pivot
                            },
                            material: Material::Wood,
                            color: Material::Wood.color(),
                        })
                        .collect(),
                },
                glam::Vec3::ZERO,
                7,
            ));
        }
        let top = |m: &Mining| m.detached.last().unwrap().world_pose().0.y;
        let y0 = top(&m);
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
        let y1 = top(&m);
        if split {
            assert!(y1 < y0);
        }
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
        assert_eq!(m.worker.published, 1);
        assert_eq!(m.worker.discarded, 1);
        assert!(m.worker.report().contains("\"in_flight\":false"));
        if split {
            assert!(top(&m) < y1);
        }
        assert!(m.detached[1].world_pose().0.y < y);
        assert!(m.detached[0].world_pose().0.y > m.detached[1].world_pose().0.y);

        // An unrelated authored installation changes revision on every
        // frame. Reject both stale results but advance the falling body
        // exactly one deadline. A split trunk still gets one per call.
        let mut expected = m.detached[1].clone();
        expected.advance(&world, dt);
        let mut trunk = m.detached.last().unwrap().clone();
        let remote = Cell {
            x: -4096,
            y: 4095,
            z: 0,
        };
        m.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        for material in [Material::Stone, Material::Air] {
            wait(&m);
            world.set(remote, material);
            m.step_contacts(&world, DVec3::ZERO, dt, None, None, false);
        }
        assert_eq!(m.worker.discarded, 3);
        assert_eq!(m.worker.recovered, 1);
        assert!(m.worker.step.is_none());
        assert_eq!(m.detached[1].world_pose(), expected.world_pose());
        if split {
            for _ in 0..3 {
                trunk.advance(&world, dt);
            }
            assert_eq!(m.detached.last().unwrap().world_pose(), trunk.world_pose());
        }
    }
}
