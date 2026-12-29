//! A direct cut owns a finite number of real, collectable chips. Large cuts
//! export the rest as pulverised material. Source cells are never duplicated,
//! invented at the rim or converted into one rigid body per removed voxel.
use super::*;

const GROUPS: usize = 32;
const LIVE_LIMIT: usize = 4096;
const MATERIALS: usize = Material::ALL.len();
type Counts = [u64; MATERIALS];

fn mass(count: &Counts) -> f64 {
    let volume = voxel_size().powi(3);
    Material::ALL
        .iter()
        .map(|&m| count[m as usize] as f64 * frontier_world::mechanics::density(m) * volume)
        .sum()
}

/// Diagnostics cover the latest event, not lifetime ownership after pickup.
/// Only the real cells and velocities are checkpoint state.
#[derive(Default)]
pub(in crate::mining) struct Report {
    pulse: PulseReport,
    pub(super) rubble: crate::falling_body::fracture::VolumeReceipt,
    release: crate::impact_support::blast::Receipt,
    reserve_j: f64,
    removed: Counts,
    retained: Counts,
    pieces: usize,
    batches: usize,
    kinetic_j: f64,
    momentum: DVec3,
}

impl Report {
    pub(super) fn new(pulse: PulseReport) -> Self {
        Self {
            pulse,
            ..Default::default()
        }
    }

    pub(super) fn arm_release(&mut self) {
        // Leave one quarter of the residual mechanical budget for newly
        // exposed load-bearing faces. Unused work remains unassigned.
        self.reserve_j = self.available() * 0.25;
    }

    pub(super) fn load(&self, center: Cell, squared: i64) -> crate::impact_support::blast::Load {
        crate::impact_support::blast::Load {
            center,
            squared,
            reserve_j: self.reserve_j,
            receipt: self.release.clone(),
        }
    }

    fn available(&self) -> f64 {
        (self.pulse.budget_j - self.pulse.work_j - self.pulse.damage_j - self.kinetic_j).max(0.)
    }

    pub(in crate::mining) fn json(&self) -> serde_json::Value {
        if self.pulse.budget_j == 0. && self.batches == 0 {
            return serde_json::Value::Null;
        }
        let transfer = self.release.read();
        let detached = self.rubble.counts();
        let detached_materials: serde_json::Map<_,_> = Material::ALL.iter().copied()
            .filter(|&m| detached[m as usize] != 0)
            .map(|m| (format!("{m:?}"), serde_json::json!(detached[m as usize])))
            .collect();
        let exported: Counts = std::array::from_fn(|i| self.removed[i] - self.retained[i]);
        let materials: serde_json::Map<_,_> = Material::ALL.iter().copied()
            .filter(|&m| self.removed[m as usize] != 0)
            .map(|m| {
                let i = m as usize;
                (format!("{m:?}"), serde_json::json!({
                    "removed": self.removed[i], "retained": self.retained[i], "exported": exported[i],
                }))
            }).collect();
        serde_json::json!({
            "batches_with_hits": self.batches,
            "removed": self.removed.iter().sum::<u64>(),
            "retained": self.retained.iter().sum::<u64>(),
            "exported": exported.iter().sum::<u64>(),
            "materials": materials,
            "removed_kg": mass(&self.removed),
            "retained_kg": mass(&self.retained),
            "exported_kg": mass(&exported),
            "detached_exported": detached.iter().sum::<u64>(),
            "detached_exported_kg": mass(&detached),
            "detached_materials": detached_materials,
            "chips": self.pieces,
            "impacted_bodies": self.pulse.impacted,
            "impacted_chips": self.pulse.impacted_chips,
            "impacted_aircraft": self.pulse.impacted_aircraft,
            "impacted_wreckage": self.pulse.impacted_wreckage,
            "impacted_boats": self.pulse.impacted_boats,
            "budget_j": self.pulse.budget_j,
            "pressure_work_j": self.pulse.work_j,
            "pressure_damage_j": self.pulse.damage_j,
            "pressure_impulse_ns": self.pulse.impulse_ns,
            "chip_motion_j": self.kinetic_j,
            "pushed_releases": transfer.bodies,
            "release_motion_j": transfer.work_j,
            "reaction_ns": (self.pulse.reaction_ns - self.momentum - transfer.momentum).to_array(),
            "remaining_j": (self.available() - transfer.work_j).max(0.),
        })
    }
}

#[derive(Clone, Copy)]
struct Sample {
    material: Material,
    color: Option<[f32; 3]>,
}

// Retain all the occupied cells of a selected 2³ block together. Hash a
// block relative to the epicentre. The winner in a slot is independent of
// traversal order. Ties compare full coordinates, including negative pages.
struct Block {
    rank: u64,
    origin: Cell,
    cells: [Option<Sample>; 8],
}

fn rank(x: i64, y: i64, z: i64) -> u64 {
    let key = (x as u64)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add((y as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9))
        .wrapping_add((z as u64).wrapping_mul(0x94d0_49bb_1331_11eb));
    let mix = (key ^ (key >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mix ^ (mix >> 27)
}

pub(super) struct Selection {
    root: Cell,
    blocks: [Option<Block>; GROUPS],
    room: usize,
    removed: Counts,
}

impl Selection {
    pub(super) fn new(root: Cell, report: &Report, existing: usize) -> Self {
        let room = if crate::physics::enabled() {
            (GROUPS - report.pieces).min(LIVE_LIMIT.saturating_sub(existing))
        } else {
            0
        };
        Self {
            root,
            room,
            blocks: std::array::from_fn(|_| None),
            removed: [0; MATERIALS],
        }
    }

    pub(super) fn observe(&mut self, c: Cell, material: Material, color: Option<[f32; 3]>) {
        self.removed[material as usize] += 1;
        if self.room == 0 || !material.is_blocking() {
            return;
        }
        let x = c.x - self.root.x;
        let y = c.y - self.root.y;
        let z = c.z - self.root.z;
        let priority = rank(x >> 1, y >> 1, z >> 1);
        let block = &mut self.blocks[priority as usize & (GROUPS - 1)];
        if block.as_ref().is_some_and(|b| b.rank < priority) {
            return;
        }
        let origin = Cell {
            x: c.x - (x & 1),
            y: c.y - (y & 1),
            z: c.z - (z & 1),
        };
        if block
            .as_ref()
            .is_some_and(|b| b.rank == priority && b.origin < origin)
        {
            return;
        }
        if block.as_ref().is_none_or(|b| b.origin != origin) {
            *block = Some(Block {
                rank: priority,
                origin,
                cells: [None; 8],
            });
        }
        let i = (x & 1) + 2 * (y & 1) + 4 * (z & 1);
        block.as_mut().unwrap().cells[i as usize] = Some(Sample { material, color });
    }

    pub(super) fn publish(
        self,
        report: &mut Report,
        pieces: &mut Vec<Loose>,
        point: DVec3,
        cracks: &HashMap<[Cell; 2], [Material; 2]>,
    ) {
        report.batches += 1;
        for (total, n) in report.removed.iter_mut().zip(self.removed) {
            *total += n;
        }
        let cap = pieces.len() + self.room.min(LIVE_LIMIT.saturating_sub(pieces.len()));
        let start = pieces.len();
        for mut block in self.blocks.into_iter().flatten() {
            let split = block.split_axes(cracks);
            for i in 0..8 {
                if pieces.len() == cap {
                    break;
                }
                let Some(s) = block.cells[i] else { continue };
                let piece = block.take(i, s.material, split);
                report.retained[s.material as usize] += piece.voxels.len() as u64;
                pieces.push(piece);
            }
        }
        report.pieces += pieces.len() - start;
        if pieces.len() == start {
            return;
        }
        let mass = pieces[start..]
            .iter()
            .map(|piece| f64::from(piece.body.shape.mass))
            .sum::<f64>();
        // Existing detached bodies get the first claim. Charge the actual
        // rounded translational energy to the remainder. Cap launch speed so
        // larger craters never accelerate a single tiny splinter arbitrarily.
        let speed = (2. * (report.available() - report.reserve_j).max(0.) / mass)
            .sqrt()
            .min(SEPARATION_SPEED)
            * (1. - 1e-6);
        for chip in &mut pieces[start..] {
            let radial = (chip.body.pose.center - point)
                .try_normalize()
                .unwrap_or(DVec3::Y);
            let direction = (radial + DVec3::Y * 0.75).normalize();
            chip.body.velocity = (direction * speed).as_vec3();
            let velocity = chip.body.velocity.as_dvec3();
            let kg = f64::from(chip.body.shape.mass);
            report.kinetic_j += 0.5 * kg * velocity.length_squared();
            report.momentum += kg * velocity;
        }
    }
}

fn local(i: usize) -> IVec3 {
    IVec3::new((i & 1) as i32, ((i >> 1) & 1) as i32, (i >> 2) as i32)
}

impl Block {
    // A salvage chip has no internal damage graph. Do not weld the two
    // sides of a stored crack together by walking round an unbroken corner.
    fn split_axes(&self, cracks: &HashMap<[Cell; 2], [Material; 2]>) -> usize {
        if cracks.is_empty() {
            return 0;
        }
        let mut split = 0;
        for (i, first) in self.cells.iter().enumerate() {
            let Some(a) = first else { continue };
            for bit in [1, 2, 4] {
                if i & bit != 0 {
                    continue;
                }
                let Some(b) = self.cells[i | bit] else {
                    continue;
                };
                let ends = [i, i | bit].map(|idx| offset(self.origin, local(idx)));
                if cracks.get(&ends) == Some(&[a.material, b.material]) {
                    split |= bit;
                }
            }
        }
        split
    }

    // Flood only unbroken face neighbors of matching material so a chip
    // can go straight through the existing bag and construction workflow.
    fn take(&mut self, first: usize, material: Material, split: usize) -> Loose {
        let mut pending = 1_u8 << first;
        let mut voxels = Vec::with_capacity(8);
        while pending != 0 {
            let i = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            let Some(s) = self.cells[i].take() else {
                continue;
            };
            voxels.push(Voxel {
                cell: local(i),
                pinned: false,
                color: linear_rgb(s.color.unwrap_or_else(|| s.material.color())),
            });
            for bit in [1, 2, 4] {
                let next = i ^ bit;
                if bit & split == 0 && self.cells[next].is_some_and(|p| p.material == material) {
                    pending |= 1 << next;
                }
            }
        }
        let media = vec![material; voxels.len()].into_boxed_slice();
        Loose::from_cells(
            voxels,
            Some(media),
            center(self.origin),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play_water::Interactions;

    fn at(chip: &Loose, v: &Voxel) -> Cell {
        let local = v.cell.as_vec3() * chip.edge - chip.local_center;
        Cell::from_meters(
            (chip.body.pose.center + (chip.body.pose.orientation * local).as_dvec3()).to_array(),
        )
    }

    #[test]
    fn cut_conserves_native_ownership_and_does_not_repair_old_cracks() {
        assert!(crate::physics::enabled());
        let root = Cell {
            x: -1023,
            y: 902,
            z: -453,
        };
        let at_i = |i| offset(root, local(i));
        let mut world = World::empty(17);
        world.replay_terrain_edits((0..8).map(|i| {
            (
                at_i(i),
                match i {
                    5 => Material::Leaf,
                    6 => Material::Water,
                    7 => Material::Stone,
                    _ => Material::Wood,
                },
            )
        }));
        let before = world.clone();
        let mut m = Mining::new(false);
        m.broken_faces
            .insert([at_i(0), at_i(1)], [Material::Wood; 2]);
        m.blast_at_strength(&mut world, center(root), 1);
        m.finish_pending(&mut world).unwrap();
        let report = &m.last_blast;
        assert_eq!(report.removed.iter().sum::<u64>(), 7);
        assert_eq!(report.retained.iter().sum::<u64>(), 6);
        assert_eq!(report.retained[Material::Wood as usize], 5);
        assert!(report.kinetic_j > 0. && report.kinetic_j <= report.pulse.budget_j);
        assert!(m.broken_faces.is_empty());
        assert_eq!(world.material(at_i(6)), Material::Water);
        let mut owners = HashMap::new();
        let mut measured_mass = 0.;
        for (id, chip) in m.fractures.iter().enumerate() {
            measured_mass += f64::from(chip.body.shape.mass);
            for (v, &material) in chip
                .voxels
                .iter()
                .zip(chip.materials.as_ref().unwrap().iter())
            {
                let c = at(chip, v);
                assert!(owners.insert(c, id).is_none());
                assert_eq!(world.material(c), Material::Air);
                assert_eq!(before.material(c), material);
            }
        }
        assert_eq!(owners.len(), 6);
        assert_ne!(owners[&at_i(0)], owners[&at_i(1)]);
        assert!((mass(&report.retained) - measured_mass).abs() < 1e-6);
        let json: serde_json::Value = serde_json::from_str(&m.report()).unwrap();
        assert_eq!(json["last_blast"]["materials"]["Leaf"]["exported"], 1);
        assert_eq!(json["last_blast"]["chips"], m.fractures.len());
        assert!(m.check_bomb_save().is_ok());
        let save = session::encode(&world, &m, &mut Interactions::default()).unwrap();
        let (restored, other, _) =
            session::load(World::empty(17), false, vec![], Some(&save)).unwrap();
        assert!(world.terrain_edits().eq(restored.terrain_edits()));
        assert_eq!(other.fractures.len(), m.fractures.len());
        for (old, new) in m.fractures.iter().zip(other.fractures.iter()) {
            assert_eq!(old.materials, new.materials);
            assert_eq!(old.body.pose.center, new.body.pose.center);
            assert_eq!(old.body.velocity, new.body.velocity);
            assert_eq!(old.voxels.len(), new.voxels.len());
            for (v, w) in old.voxels.iter().zip(&new.voxels) {
                assert_eq!(v.cell, w.cell);
                assert_eq!(v.color.0, w.color.0);
            }
        }
    }

    #[test]
    fn direct_chips_are_bounded_order_independent_and_charge_only_unspent_energy() {
        let root = Cell {
            x: 100,
            y: -77,
            z: 13,
        };
        let offsets: Vec<_> = offsets(1).collect();
        let run = |reverse: bool| {
            let mut report = Report::new(PulseReport {
                budget_j: 1600.,
                work_j: 827.,
                damage_j: 772.,
                ..Default::default()
            });
            let mut pieces = vec![];
            let mut selection = Selection::new(root, &report, 0);
            for i in 0..offsets.len() {
                let delta = offsets[if reverse { offsets.len() - 1 - i } else { i }];
                selection.observe(offset(root, delta), Material::Stone, Some([1., 0., 0.]));
            }
            selection.publish(&mut report, &mut pieces, center(root), &HashMap::new());
            assert!(report.kinetic_j > 0.99 && report.kinetic_j <= 1.);
            assert!(pieces.len() > 6 && pieces.len() <= GROUPS);
            assert_eq!(
                report.removed[Material::Stone as usize],
                offsets.len() as u64
            );
            let mut ids = vec![];
            for chip in &pieces {
                for v in &chip.voxels {
                    assert_eq!(v.color.0, [255, 0, 0]);
                    ids.push(at(chip, v));
                }
            }
            assert!(ids.len() <= GROUPS * 8);
            assert_eq!(report.retained[Material::Stone as usize], ids.len() as u64);
            let mut filled = Selection::new(root, &report, LIVE_LIMIT);
            filled.observe(root, Material::Wood, None);
            let n = pieces.len();
            filled.publish(&mut report, &mut pieces, center(root), &HashMap::new());
            assert_eq!(pieces.len(), n);
            assert_eq!(report.json()["materials"]["Wood"]["exported"], 1);
            ids
        };
        assert_eq!(run(false), run(true));
    }
}
