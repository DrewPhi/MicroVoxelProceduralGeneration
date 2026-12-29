//! A large direct cut is prepared against an immutable world snapshot. At
//! most one batch can be in flight. Replays use the same batch boundaries
//! synchronously. Only the live scene may publish edits or transfer mass.
use super::*;
use std::thread::{Builder, JoinHandle};

pub(super) struct Cut {
    pub(super) hits: Vec<Cell>,
    pub(super) mask: Option<frontier_world::CutMask>,
    pub(super) sample: ejecta::Selection,
}

impl Cut {
    pub(super) fn apply(
        world: &mut World,
        root: Cell,
        offsets: impl Iterator<Item = IVec3>,
        mut sample: ejecta::Selection,
    ) -> Self {
        let (hits, mask) = world
            .excavate_indexed(offsets.map(|d| offset(root, d)), |c, m, tint| {
                sample.observe(c, m, tint)
            });
        Self { hits, mask, sample }
    }
}

pub(super) struct Pending {
    source: World,
    // Retain exact offsets until publication. A stale job must not skip
    // even one cell or be allowed to mint chips from a previous owner.
    offsets: Arc<[IVec3]>,
    worker: JoinHandle<(World, Cut)>,
}

impl Frontier {
    pub(super) fn step(
        &mut self,
        world: &mut World,
        remaining: &mut Remaining,
        root: Cell,
        prior: &ejecta::Report,
        existing: usize,
        interactive: bool,
    ) -> Option<Cut> {
        if let Some(job) = self.pending.as_ref() {
            if interactive && !job.worker.is_finished() {
                return None;
            }
            let job = self.pending.take().unwrap();
            if let Ok((next, cut)) = job.worker.join() {
                if world.shares_terrain_edits(&job.source)
                    && world.publish_support_result(&job.source, next)
                {
                    return Some(cut);
                }
            }
            // Bounded recovery for thread failure and concurrent edits. Never
            // wait for a quiet world if the player keeps building during a cut.
            return Some(Cut::apply(
                world,
                root,
                job.offsets.iter().copied(),
                ejecta::Selection::new(root, prior, existing),
            ));
        }
        let sample = ejecta::Selection::new(root, prior, existing);
        if !interactive {
            return Some(Cut::apply(
                world,
                root,
                remaining.by_ref().take(BATCH),
                sample,
            ));
        }
        let offsets: Arc<[IVec3]> = remaining.by_ref().take(BATCH).collect();
        let work = Arc::clone(&offsets);
        let mut next = world.clone();
        match Builder::new()
            .name("frontier-excavate".into())
            .spawn(move || {
                let cut = Cut::apply(&mut next, root, work.iter().copied(), sample);
                (next, cut)
            }) {
            Ok(worker) => {
                self.pending = Some(Pending {
                    source: world.clone(),
                    offsets,
                    worker,
                });
                None
            }
            Err(_) => Some(Cut::apply(
                world,
                root,
                offsets.iter().copied(),
                ejecta::Selection::new(root, prior, existing),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_batch_keeps_the_new_owner_and_replays_exact_addresses() {
        let root = Cell {
            x: -21,
            y: 31,
            z: 7,
        };
        let mut world = World::empty(7);
        let late = offset(root, offsets(8).nth(BATCH).unwrap());
        let distant = offset(root, IVec3::Z * 90);
        world.set_batch([(root, Material::Stone), (late, Material::Wood)]);
        let mut mining = Mining::new(false);
        mining.interactive_contacts = true;
        mining.blast_at_strength(&mut world, center(root), 8);
        assert_eq!(world.material(root), Material::Stone);
        assert!(mining.check_bomb_save().is_err());
        world.set_batch([(root, Material::Wood), (distant, Material::Stone)]);
        mining.interactive_contacts = false;
        mining.advance_blast(&mut world);
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(world.material(late), Material::Wood);
        assert_eq!(world.material(distant), Material::Stone);
        assert_eq!(mining.last_blast.json()["materials"]["Wood"]["removed"], 1);
        assert!(mining.last_blast.json()["materials"]["Stone"].is_null());
        mining.interactive_contacts = true;
        mining.advance_blast(&mut world);
        mining.interactive_contacts = false;
        mining.advance_blast(&mut world);
        assert_eq!(world.material(late), Material::Air);
        assert_eq!(mining.mined, 2);
        // A different level must never accept the old owner's payload.
        mining.interactive_contacts = true;
        mining.advance_blast(&mut world);
        let mut empty = World::empty(7);
        mining.advance_blast(&mut empty);
        assert!(mining.bomb.ready());
        assert_eq!(empty.terrain_edits().len(), 0);
        assert!(!mining.support.cutting);
    }
}
