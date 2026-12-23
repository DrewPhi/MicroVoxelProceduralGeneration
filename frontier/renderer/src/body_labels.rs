//! Inspection numbers are local to a play save. Contacts and worker replies
//! always use fresh process IDs, so restoring a label cannot revive a stale hit.
use crate::{
    falling_body::FallingBody,
    spillway::checkpoint::{check, word},
    Result,
};
use std::collections::{HashMap, HashSet};

const TAG: &[u8; 8] = b"FVNAME01";
#[derive(Default)]
pub(super) struct Labels {
    high: u64,
    assigned: HashMap<u64, u64>,
}
impl Labels {
    // Allocate in solver order. Skip the hash-set build on stable ticks.
    pub fn assign_all(&mut self, bodies: &[FallingBody]) -> Result<()> {
        if self.assigned.len() == bodies.len()
            && bodies.iter().all(|b| self.assigned.contains_key(&b.id))
        {
            return Ok(());
        }
        let live: HashSet<_> = bodies.iter().map(|b| b.id).collect();
        self.assigned.retain(|key, _| live.contains(key));
        for b in bodies {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.assigned.entry(b.id) {
                self.high = self
                    .high
                    .checked_add(1)
                    .filter(|v| *v < u64::MAX)
                    .ok_or("body label overflow")?;
                entry.insert(self.high);
            }
        }
        Ok(())
    }

    pub fn lookup(&self, id: u64) -> Option<u64> {
        self.assigned.get(&id).copied()
    }

    pub fn inspect(&mut self, id: u64, bodies: &[FallingBody]) -> Option<u64> {
        if let Some(&number) = self.assigned.get(&id) {
            return Some(number);
        }
        let live: HashSet<_> = bodies.iter().map(|b| b.id).collect();
        self.assigned.retain(|key, _| live.contains(key));
        if !live.contains(&id) {
            return None;
        }
        self.high = self.high.checked_add(1)?;
        self.assigned.insert(id, self.high);
        Some(self.high)
    }
    pub fn write(&self, out: &mut Vec<u8>, bodies: &[FallingBody]) {
        if self.high == 0 {
            return;
        }
        out.extend(TAG);
        out.extend(self.high.to_le_bytes());
        for b in bodies {
            out.extend(
                self.assigned
                    .get(&b.id)
                    .copied()
                    .unwrap_or_default()
                    .to_le_bytes(),
            );
        }
    }
    pub fn read(input: &mut &[u8], bodies: &[FallingBody]) -> Result<Self> {
        let Some(mut src) = input.strip_prefix(TAG) else {
            return Ok(Self::default());
        };
        let high = word(&mut src)?;
        check(high > 0 && high < u64::MAX)?;
        let mut assigned = HashMap::new();
        let mut used = HashSet::new();
        for b in bodies {
            let n = word(&mut src)?;
            if n != 0 {
                check(n <= high && used.insert(n))?;
                assigned.insert(b.id, n);
            }
        }
        *input = src;
        Ok(Self { high, assigned })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_follow_reordered_bodies_across_process_ids() {
        use frontier_world::{
            tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material,
        };
        let body = |x| {
            let pivot = Cell { x, y: 10, z: 100 };
            FallingBody::new(
                DetachedVoxelBody {
                    pivot,
                    module: None,
                    voxels: vec![PlantVoxel {
                        cell: pivot,
                        material: Material::Stone,
                        color: Material::Stone.color(),
                    }],
                },
                glam::Vec3::ZERO,
                7,
            )
        };
        let mut before = [body(0), body(1)];
        let mut labels = Labels::default();
        assert_eq!(labels.inspect(before[0].id, &before), Some(1));
        before.swap(0, 1);
        let mut bytes = vec![];
        labels.write(&mut bytes, &before);
        let after = [body(1), body(0)];
        let mut labels = Labels::read(&mut bytes.as_slice(), &after).unwrap();
        assert_eq!(labels.inspect(before[0].id, &after), None);
        assert_eq!(labels.inspect(after[1].id, &after), Some(1));
        assert_eq!(labels.inspect(after[0].id, &after), Some(2));
        bytes[16] = 1;
        assert!(Labels::read(&mut bytes.as_slice(), &after).is_err());
    }
    #[test]
    fn inspection_retains_order_and_never_reuses_a_retired_number() {
        let mut labels = Labels {
            high: 3,
            ..Default::default()
        };
        labels.assigned.insert(7, 3);
        let mut out = vec![];
        labels.write(&mut out, &[]);
        let mut input = out.as_slice();
        let restored = Labels::read(&mut input, &[]).unwrap();
        assert!(input.is_empty());
        assert_eq!(restored.high, 3);
        assert!(restored.assigned.is_empty());
        assert!(Labels::read(&mut &out[..12], &[]).is_err());
    }
}
