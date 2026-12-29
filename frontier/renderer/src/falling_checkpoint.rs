//! Optional versioned checkpoint prefix. Packed material/pigment and rigid
//! coordinates are independent of vegetation templates and driver GPU buffers.
use super::{FallingBody, Support};
use crate::{pickaxe::Pose, pickaxe_demo::Grids};
use frontier_world::{voxel_size, Cell, Material};
use glam::{DVec3, IVec3, Quat, Vec3};
use std::collections::HashMap;

const MAGIC: &[u8; 8] = b"FVFALL01";
const PIGMENT_FRAMES: &[u8; 8] = b"FVFALL08";
const MATERIAL_RUNS: &[u8; 8] = b"FVFALL07";
const TIMED: &[u8; 8] = b"FVFALL06";
const ORDERED: &[u8; 8] = b"FVFALL05";
const RUNS: &[u8; 8] = b"FVFALL04";
const RIGID: &[u8; 8] = b"FVFALL03";
const WITH_CRACKS: &[u8; 8] = b"FVFALL02";

#[derive(Default)]
pub(crate) struct Saved {
    pub(crate) bodies: Vec<FallingBody>,
    pub(crate) water_cuts: Vec<Cell>,
}

fn cell(out: &mut Vec<u8>, c: Cell) {
    for n in [c.x, c.y, c.z] {
        out.extend(n.to_le_bytes());
    }
}
fn dvec(out: &mut Vec<u8>, v: DVec3) {
    for n in v.to_array() {
        out.extend(n.to_le_bytes());
    }
}
fn vec3(out: &mut Vec<u8>, v: Vec3) {
    for n in v.to_array() {
        out.extend(n.to_le_bytes());
    }
}

pub(crate) fn write(
    out: &mut Vec<u8>,
    bodies: &[FallingBody],
    cuts: impl ExactSizeIterator<Item = Cell>,
) {
    if bodies.is_empty() && cuts.len() == 0 {
        return;
    }
    // Replacing a parent in place and appending its siblings leaves the
    // array out of birth order. Relative IDs break simultaneous sweep ties.
    // Record the permutation only. Absolute counters belong to the process.
    let timed = bodies.iter().any(|b| b.timeline.tick != 0 || b.timeline.pending_seconds() > 0.);
    let pigment = bodies.iter().any(|b| b.pigment_frame.is_some());
    let materials = pigment || bodies.iter().any(|b| b.stone.as_ref().is_some_and(|spans| {
        spans.iter().any(|s| s.material != Material::Stone)
    }));
    let reordered = materials || timed || bodies.windows(2).any(|w| w[0].id > w[1].id);
    let with_runs = reordered || bodies.iter().any(|b| b.stone.is_some());
    out.extend(if pigment {
        PIGMENT_FRAMES
    } else if materials {
        MATERIAL_RUNS
    } else if timed {
        TIMED
    } else if reordered {
        ORDERED
    } else if with_runs {
        RUNS
    } else {
        RIGID
    });
    if materials {
        out.push(timed as u8);
    }
    out.extend((cuts.len() as u64).to_le_bytes());
    for c in cuts {
        cell(out, c);
    }
    out.extend((bodies.len() as u64).to_le_bytes());
    if reordered {
        let mut order: Vec<_> = (0..bodies.len()).collect();
        order.sort_unstable_by_key(|&i| bodies[i].id);
        for index in order {
            out.extend((index as u64).to_le_bytes());
        }
    }
    for b in bodies {
        if pigment {
            out.push(b.pigment_frame.is_some() as u8);
            if let Some((point, seed)) = b.pigment_frame {
                for v in point { out.extend(v.to_le_bytes()); }
                out.extend(seed.to_le_bytes());
            }
        }
        dvec(out, b.center);
        for v in [b.center_local, b.direction, b.velocity] {
            vec3(out, v);
        }
        out.extend(b.radius.to_le_bytes());
        out.extend(b.clock.to_le_bytes());
        if timed {
            out.extend(b.timeline.tick.to_le_bytes());
            out.extend(b.timeline.debt.to_le_bytes());
            out.extend(b.timeline.fraction.to_le_bytes());
        }
        for n in b.rotation.to_array() {
            out.extend(n.to_le_bytes());
        }
        vec3(out, b.angular);
        out.push(b.resting as u8);
        out.push(b.anchors.len() as u8);
        for p in &b.anchors {
            dvec(out, p.world);
            vec3(out, p.local);
            cell(out, p.cell);
        }
        out.extend((b.probes.len() as u64).to_le_bytes());
        for (&p, &inside) in b.probes.iter().zip(&b.overlapping) {
            vec3(out, p);
            out.push(inside as u8);
        }
        if with_runs {
            out.push(b.stone.is_some() as u8);
        }
        if let Some(spans) = &b.stone {
            out.extend((spans.len() as u64).to_le_bytes());
            for s in spans.iter() {
                for v in [s.x, s.z, s.low, s.high] {
                    out.extend(v.to_le_bytes());
                }
                if materials {
                    out.push(s.material as u8);
                }
            }
        } else {
            out.extend((b.grids.grid.len() as u64).to_le_bytes());
            for g in &b.grids.grid {
                let (lo, [sx, sy, sz, offset]) = g.block();
                for n in lo.to_array() {
                    out.extend(n.to_le_bytes());
                }
                out.extend([sx as u8, sy as u8, sz as u8]);
                let cells = &b.grids.cells[offset as usize..(offset + sx * sy * sz) as usize];
                for &word in cells {
                    out.extend(word.to_le_bytes());
                }
            }
        }
        {
            let mut faces: Vec<_> = b
                .cracks
                .iter()
                .map(|&[a, b]| {
                    let delta = b - a;
                    let axis = if delta.x == 1 {
                        0u8
                    } else if delta.y == 1 {
                        1
                    } else {
                        2
                    };
                    (a.to_array(), axis)
                })
                .collect();
            faces.sort_unstable();
            out.extend((faces.len() as u64).to_le_bytes());
            for (p, axis) in faces {
                for c in p {
                    out.extend(c.to_le_bytes());
                }
                out.push(axis);
            }
        }
    }
}

struct Reader<'a>(&'a [u8]);
type Result<T> = std::result::Result<T, &'static str>;
impl<'a> Reader<'a> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (v, tail) = self
            .0
            .split_first_chunk::<N>()
            .ok_or("truncated falling-body checkpoint")?;
        self.0 = tail;
        Ok(*v)
    }
    fn float(&mut self) -> Result<f32> {
        let f = f32::from_le_bytes(self.bytes()?);
        f.is_finite()
            .then_some(f)
            .ok_or("nonfinite falling-body state")
    }
    fn boolean(&mut self) -> Result<bool> {
        match self.bytes::<1>()?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid falling-body flag"),
        }
    }
    fn vec(&mut self) -> Result<Vec3> {
        Ok(Vec3::new(self.float()?, self.float()?, self.float()?))
    }
    fn double(&mut self) -> Result<DVec3> {
        let mut v = [0.; 3];
        for n in &mut v {
            *n = f64::from_le_bytes(self.bytes()?);
        }
        let v = DVec3::from_array(v);
        v.is_finite()
            .then_some(v)
            .ok_or("nonfinite falling-body position")
    }
    fn cell(&mut self) -> Result<Cell> {
        Ok(Cell {
            x: i64::from_le_bytes(self.bytes()?),
            y: i64::from_le_bytes(self.bytes()?),
            z: i64::from_le_bytes(self.bytes()?),
        })
    }
    fn count(&mut self, minimum: usize) -> Result<usize> {
        let n = u64::from_le_bytes(self.bytes()?);
        (n <= (self.0.len() / minimum) as u64)
            .then_some(n as usize)
            .ok_or("invalid falling-body count")
    }

    fn body(&mut self, version: u8, timed: bool) -> Result<FallingBody> {
        let center = self.double()?;
        let center_local = self.vec()?;
        let direction = self.vec()?;
        let velocity = self.vec()?;
        let radius = self.float()?;
        let mut timeline = crate::physics::Clock::default();
        let (rotation, angular, clock, resting, mut anchors, old_second) = if version >= 3 {
            let clock = self.float()?;
            if timed {
                if !crate::physics::enabled() {
                    return Err("timed body requires FRONTIER_PHYSICS_64=1");
                }
                timeline.tick = u64::from_le_bytes(self.bytes()?);
                timeline.debt = u64::from_le_bytes(self.bytes()?);
                timeline.fraction = f64::from_le_bytes(self.bytes()?);
                if timeline.tick % crate::physics::BODY != 0 || !(0.0..1.0).contains(&timeline.fraction)
                    || clock != 0. {
                    return Err("invalid body timeline");
                }
            }
            let rotation =
                Quat::from_xyzw(self.float()?, self.float()?, self.float()?, self.float()?);
            let angular = self.vec()?;
            let resting = self.boolean()?;
            let count = self.bytes::<1>()?[0];
            if count > 3 || (rotation.length_squared() - 1.).abs() > 1e-4 || (resting && count < 2)
            {
                return Err("invalid rigid body frame");
            }
            let mut anchors = Vec::new();
            for _ in 0..count {
                anchors.push(Support {
                    world: self.double()?,
                    local: self.vec()?,
                    cell: self.cell()?,
                });
            }
            (rotation, angular, clock, resting, anchors, None)
        } else {
            let angle = self.float()?;
            let spin = self.float()?;
            let moment = self.float()?;
            let clock = self.float()?;
            let resting = self.boolean()?;
            let mut anchors = Vec::new();
            if self.boolean()? {
                anchors.push(Support {
                    world: self.double()?,
                    local: self.vec()?,
                    cell: self.cell()?,
                });
            }
            let second = if self.boolean()? {
                Some(self.cell()?)
            } else {
                None
            };
            if moment <= 0. || (resting && (anchors.is_empty() || second.is_none())) {
                return Err("invalid legacy supports");
            }
            let axis = Vec3::Y.cross(direction);
            (
                Quat::from_axis_angle(axis, angle),
                axis * spin,
                clock,
                resting,
                anchors,
                second,
            )
        };
        if radius <= 0.
            || !(0. ..super::STEP).contains(&clock)
            || direction.y.abs() > 1e-5
            || (direction.length_squared() - 1.).abs() > 1e-4
        {
            return Err("invalid falling-body motion");
        }
        let mut probes = Vec::new();
        let mut overlapping = Vec::new();
        for _ in 0..self.count(13)? {
            probes.push(self.vec()?);
            overlapping.push(self.boolean()?);
        }
        let mut grids = Grids::default();
        let mut mass = 0.;
        let mut native_count = 0;
        let mut bricks = HashMap::new();
        let mut stone = None;
        if version >= 4 && self.boolean()? {
            use super::rock_runs as runs;
            let n = self.count(if version >= 7 { 17 } else { 16 })?;
            if n == 0 || n > runs::MAX_SPANS {
                return Err("invalid stone run count");
            }
            let mut spans = Vec::<runs::Span>::new();
            for _ in 0..n {
                let mut values = [0; 4];
                for v in &mut values {
                    *v = i32::from_le_bytes(self.bytes()?);
                }
                let [x, z, low, high] = values;
                let material = if version >= 7 {
                    *Material::ALL.get(self.bytes::<1>()?[0] as usize)
                        .filter(|m| m.is_blocking())
                        .ok_or("invalid terrain run material")?
                } else {
                    Material::Stone
                };
                let s = runs::Span { x, z, low, high, material };
                if low > high
                    || [x, z, low, high]
                        .iter()
                        .any(|c| c.unsigned_abs() > runs::MAX_COORD)
                    || spans.last().is_some_and(|prev| {
                        prev.key() >= s.key() || (prev.x == x && prev.z == z && prev.high >= low)
                    })
                {
                    return Err("invalid stone span");
                }
                native_count += s.len();
                mass += super::density(material) * s.len() as f64;
                if native_count > runs::MAX_CELLS {
                    return Err("stone body too large");
                }
                spans.push(s);
            }
            if native_count < runs::MIN_CELLS || n > native_count / 4 {
                return Err("invalid compact stone body");
            }
            let rebuilt = runs::rebuild(&spans, direction);
            stone = rebuilt.stone;
            grids = std::sync::Arc::into_inner(rebuilt.grids).unwrap();
            bricks = std::sync::Arc::into_inner(rebuilt.bricks).unwrap();
        } else {
            for _ in 0..self.count(19)? {
                let lo = IVec3::new(
                    i32::from_le_bytes(self.bytes()?),
                    i32::from_le_bytes(self.bytes()?),
                    i32::from_le_bytes(self.bytes()?),
                );
                let [sx, sy, sz] = self.bytes::<3>()?.map(i32::from);
                let dims = IVec3::new(sx, sy, sz);
                if dims.min_element() < 1
                    || dims.max_element() > 16
                    || ((lo & IVec3::splat(15)) + dims).max_element() > 16
                    || bricks.insert(lo >> 4, grids.grid.len()).is_some()
                {
                    return Err("invalid falling-body voxel block");
                }
                let mut voxels = Vec::new();
                for z in 0..sz {
                    for y in 0..sy {
                        for x in 0..sx {
                            let word = u32::from_le_bytes(self.bytes()?);
                            if word == 0 {
                                continue;
                            }
                            let id = (word >> 24) as usize;
                            if id == 0 || id >= Material::ALL.len() {
                                return Err("invalid falling-body material");
                            }
                            native_count += 1;
                            mass += super::density(Material::ALL[id]);
                            voxels.push((lo + IVec3::new(x, y, z), word));
                        }
                    }
                }
                if voxels.is_empty() {
                    return Err("empty falling-body brick");
                }
                grids.push_packed(
                    Pose {
                        position: Vec3::ZERO,
                        rotation: Quat::IDENTITY,
                    },
                    voxel_size() as f32,
                    voxels.iter().copied(),
                );
            }
        }
        if probes.is_empty() || grids.grid.is_empty() {
            return Err("empty falling body");
        }
        let mut cracks = std::collections::HashSet::new();
        if version >= 2 {
            for _ in 0..self.count(13)? {
                let a = IVec3::new(
                    i32::from_le_bytes(self.bytes()?),
                    i32::from_le_bytes(self.bytes()?),
                    i32::from_le_bytes(self.bytes()?),
                );
                let axis = usize::from(self.bytes::<1>()?[0]);
                if axis > 2 {
                    return Err("invalid cracked body axis");
                }
                let mut b = a;
                b[axis] = b[axis]
                    .checked_add(1)
                    .ok_or("invalid cracked body coordinates")?;
                let occupied = |p: IVec3| {
                    bricks
                        .get(&(p >> 4))
                        .is_some_and(|&i| grids.grid[i].sample(p, &grids.cells) != 0)
                };
                if !occupied(a) || !occupied(b) || !cracks.insert([a, b]) {
                    return Err("invalid cracked body face");
                }
            }
        }
        let pair_probes = super::small_body_corners(&grids, center_local, native_count);
        let (inertia, immersion) = if let Some(spans) = &stone {
            super::Inertia::from_stone(spans, center_local, native_count)
        } else {
            super::Inertia::from_grids(&grids, center_local, native_count)
        };
        if let Some(cell) = old_second {
            // Early checkpoints retained only the second supporting voxel. Recover
            // its occupied boundary sample from the saved native probe positions.
            let point = probes
                .iter()
                .copied()
                .map(|local| (center + (rotation * local).as_dvec3(), local))
                .find(|(p, _)| Cell::from_meters((*p - DVec3::Y * 0.003).to_array()) == cell);
            let (world, local) = point.unwrap_or_else(|| {
                let world = DVec3::from_array(cell.center_m()) + DVec3::Y * (voxel_size() * 0.5);
                (world, rotation.conjugate() * (world - center).as_vec3())
            });
            anchors.push(Support { world, local, cell });
        }
        let local_box = super::local_box(&grids, center_local);
        let clock = if crate::physics::enabled() && !timed {
            // A legacy residual is strictly below the next deadline.
            let ticks = clock as f64 * crate::physics::HZ as f64;
            timeline.debt = ticks as u64;
            timeline.fraction = ticks.fract();
            0.
        } else { clock };
        Ok(FallingBody {
            pigment_frame: None,
            timeline,
            stone,
            splinter: super::timber_chip(&grids),
            solid_box: super::solid_box(local_box, &pair_probes),
            unprobed: super::unprobed_cells(&probes, &pair_probes),
            pair_probes,
            local_box,
            id: super::next_body_id(),
            mass: (mass * voxel_size().powi(3)) as f32,
            upload: grids.body_upload().map(std::sync::Arc::new),
            page_index: super::moving_bounds::PageIndex::new(&grids),
            grids: std::sync::Arc::new(grids),
            cracks: std::sync::Arc::new(cracks),
            center_local,
            center,
            radius,
            direction,
            rotation,
            angular,
            velocity,
            inertia,
            immersion,
            probes,
            overlapping,
            anchors,
            resting,
            bricks: std::sync::Arc::new(bricks),
            // The first tick validates saved supports against the restored world.
            revision: Some(u64::MAX),
            contacts_revision: 0,
            contact_axes: None,
            #[cfg(test)]
            isolated_cells: Default::default(),
            clock,
        })
    }
}

pub(crate) fn read(bytes: &[u8]) -> Result<(Saved, &[u8])> {
    let (payload, version) = if let Some(payload) = bytes.strip_prefix(MAGIC) {
        (payload, 1)
    } else if let Some(payload) = bytes.strip_prefix(WITH_CRACKS) {
        (payload, 2)
    } else if let Some(payload) = bytes.strip_prefix(RIGID) {
        (payload, 3)
    } else if let Some(payload) = bytes.strip_prefix(RUNS) {
        (payload, 4)
    } else if let Some(payload) = bytes.strip_prefix(TIMED) {
        (payload, 6)
    } else if let Some(payload) = bytes.strip_prefix(ORDERED) {
        (payload, 5)
    } else if let Some(payload) = bytes.strip_prefix(MATERIAL_RUNS) {
        (payload, 7)
    } else if let Some(payload) = bytes.strip_prefix(PIGMENT_FRAMES) {
        (payload, 8)
    } else {
        return Ok((Saved::default(), bytes));
    };
    let mut r = Reader(payload);
    let timed = if version >= 7 { r.boolean()? } else { version == 6 };
    let mut saved = Saved::default();
    for _ in 0..r.count(24)? {
        saved.water_cuts.push(r.cell()?);
    }
    let count = r.count(96)?;
    let mut order = Vec::new();
    if version >= 5 {
        let mut seen = vec![false; count];
        for _ in 0..count {
            let i = usize::try_from(u64::from_le_bytes(r.bytes()?))
                .map_err(|_| "invalid body order")?;
            if i >= count || std::mem::replace(&mut seen[i], true) {
                return Err("invalid body order");
            }
            order.push(i);
        }
    }
    for _ in 0..count {
        let frame = if version >= 8 && r.boolean()? {
            let mut point = [0; 3];
            for coord in &mut point {
                *coord = i32::from_le_bytes(r.bytes()?);
                if coord.unsigned_abs() > (1 << 24) + frontier_world::highlands::DATUM.unsigned_abs() {
                    return Err("invalid placement pigment origin");
                }
            }
            Some((point, u32::from_le_bytes(r.bytes()?)))
        } else {
            None
        };
        let mut body = r.body(version, timed)?;
        body.pigment_frame = frame;
        saved.bodies.push(body);
    }
    FallingBody::share_payloads(&mut saved.bodies);
    if !order.is_empty() {
        let ids: Vec<_> = saved.bodies.iter().map(|b| b.id).collect();
        for (index, id) in order.into_iter().zip(ids) {
            saved.bodies[index].id = id;
        }
    }
    Ok((saved, r.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::falling_body::STEP;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, World};

    #[test]
    fn reads_both_legacy_rigid_checkpoints() {
        // Two native wood cells, a tilted spinning body, emitted by the v1 writer.
        let hex = concat!(
            "465646414c4c303100000000000000000100000000000000000000000000d83f0000000000483f40",
            "000000000000c4bf0000003d00000000000000000000803f0000000000000000cdcccc3dcdcc4c3e",
            "9a9999be0000c03dae47213fcdccccbe5655d53a00000000000000060000000000000000120339db",
            "f9febcdbf9febc00ee7c7f3ddbf9fe3cdbf9fe3c00ee7c7f3ddbf9febcdbf9fe3c00801203b9dbf9",
            "fe3cdbf9fe3c00801203b9dbf9febcdbf9fe3c00ee7c7fbddbf9febcdbf9febc0001000000000000",
            "00000000000000000000000000020101aa957c04aa957c04",
        );
        let mut original: Vec<_> = hex
            .as_bytes()
            .chunks_exact(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect();
        for version in 1..=2 {
            if version == 2 {
                original[..8].copy_from_slice(WITH_CRACKS);
                original.extend(1u64.to_le_bytes());
                original.extend([0u8; 13]); // One cracked face from the origin to +X.
            }
            let (loaded, remaining) = read(&original).unwrap();
            assert!(remaining.is_empty());
            let body = &loaded.bodies[0];
            assert_eq!(body.cracks.len(), (version - 1) as usize);
            assert_eq!(body.velocity, Vec3::new(0.1, 0.2, -0.3));
            let axis = Vec3::Y.cross(body.direction);
            assert!(body
                .rotation
                .abs_diff_eq(Quat::from_axis_angle(axis, 0.63), 1e-6));
            assert_eq!(body.angular, axis * (-0.4));
            let mut new = Vec::new();
            write(&mut new, &loaded.bodies, std::iter::empty());
            assert_eq!(&new[..8], RIGID);
            let (again, _) = read(&new).unwrap();
            assert_eq!(again.bodies[0].grids.cells, body.grids.cells);
            assert_eq!(again.bodies[0].rotation, body.rotation);
            assert_eq!(again.bodies[0].angular, body.angular);
        }
    }
    #[test]
    fn moving_and_resting_bodies_and_deferred_cuts_survive_a_checkpoint() {
        let mut world = World::new(7);
        let pivot = Cell {
            x: -42,
            y: 516,
            z: 21,
        };
        world.set_batch((-40..40).flat_map(|x| {
            (-10..10).map(move |z| {
                (
                    Cell {
                        x: pivot.x + x,
                        y: pivot.y - 5,
                        z: pivot.z + z,
                    },
                    Material::Stone,
                )
            })
        }));
        let build = |side: i64| {
            FallingBody::new(
                DetachedVoxelBody {
                    pivot: Cell {
                        z: pivot.z + side,
                        ..pivot
                    },
                    module: None,
                    voxels: (0..25)
                        .map(|i| PlantVoxel {
                            cell: Cell {
                                x: pivot.x,
                                y: pivot.y + i,
                                z: pivot.z + side,
                            },
                            material: Material::Wood,
                            color: [0.18, 0.12, 0.09],
                        })
                        .collect(),
                },
                Vec3::X * 8.,
                world.seed(),
            )
        };
        let mut bodies = vec![build(0), build(3)];
        bodies.reverse();
        let mut shuffled = Vec::new();
        write(&mut shuffled, &bodies, std::iter::empty());
        assert!(shuffled.starts_with(ORDERED));
        let (again, tail) = read(&shuffled).unwrap();
        assert!(tail.is_empty());
        assert!(again.bodies[0].id > again.bodies[1].id);
        assert_eq!(again.bodies[0].center, bodies[0].center);
        let mut repeated = Vec::new();
        write(&mut repeated, &again.bodies, std::iter::empty());
        assert_eq!(repeated, shuffled);
        let mut placed = bodies.clone();
        placed[0].pigment_frame = Some(([-8_100_064, 14, 83], u32::MAX));
        let mut tinted = Vec::new();
        write(&mut tinted, &placed, std::iter::empty());
        assert!(tinted.starts_with(PIGMENT_FRAMES));
        let (restored, rest) = read(&tinted).unwrap();
        assert!(rest.is_empty());
        assert_eq!(restored.bodies[0].pigment_frame, placed[0].pigment_frame);
        assert_eq!(restored.bodies[1].pigment_frame, None);
        assert!(read(&tinted[..tinted.len() - 1]).is_err());
        shuffled[24..32].copy_from_slice(&0u64.to_le_bytes());
        assert!(read(&shuffled).is_err());
        shuffled[24..32].copy_from_slice(&2u64.to_le_bytes());
        assert!(read(&shuffled).is_err());
        bodies.reverse();
        for _ in 0..17 {
            bodies[0].advance(&world, STEP);
        }
        for _ in 0..1100 {
            bodies[1].advance(&world, STEP);
        }
        assert!(!bodies[0].resting && bodies[1].resting);
        let pending = [
            pivot,
            Cell {
                x: pivot.x + 2,
                ..pivot
            },
        ];
        let mut bytes = Vec::new();
        write(&mut bytes, &bodies, pending.into_iter());
        let original_len = bytes.len();
        assert!(read(&bytes[..original_len - 1]).is_err());
        bytes.extend(b"FVMWATR2");
        let (mut restored, rest) = read(&bytes).unwrap();
        assert_eq!(rest, b"FVMWATR2");
        assert_eq!(restored.water_cuts, pending);
        let mut roundtrip = Vec::new();
        write(
            &mut roundtrip,
            &restored.bodies,
            restored.water_cuts.iter().copied(),
        );
        assert_eq!(roundtrip, &bytes[..original_len]);
        for (old, new) in bodies.iter_mut().zip(&mut restored.bodies) {
            new.restored(&world);
            for _ in 0..200 {
                old.advance(&world, STEP);
                new.advance(&world, STEP);
            }
            assert_eq!(old.center, new.center);
            assert_eq!(old.rotation, new.rotation);
            assert_eq!(old.resting, new.resting);
        }
    }
}
