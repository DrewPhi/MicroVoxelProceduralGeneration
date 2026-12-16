//! Native play checkpoints. Dynamic occupancy is rebuilt from the saved rigid
//! grids before validating the hydraulic bed. It never enters the edit map.
use super::*;
use crate::{
    grid_checkpoint,
    play_water::Interactions,
    spillway::checkpoint::{fingerprint, word},
    water_voxels::WaterVoxels,
    Result,
};
use std::{
    io::{Read, Write},
    path::Path,
};

const MAGIC: &[u8; 8] = b"FVPLAY01";
const MAX_BYTES: u64 = 2 << 30;

#[derive(Default)]
pub(crate) struct RubbleBed {
    enabled: bool,
    source: Option<World>,
    projected: Option<World>,
    snapshots: Vec<(u64, (DVec3, Quat), Arc<crate::pickaxe_demo::Grids>)>,
}

impl RubbleBed {
    pub(crate) fn update<'a>(
        &'a mut self,
        world: &'a World,
        mining: Option<&Mining>,
        water: &WaterVoxels,
    ) -> &'a World {
        if !self.enabled {
            return world;
        }
        let bodies = mining.map_or(&[][..], |m| m.detached.as_slice());
        let resting = || bodies.iter().filter(|b| b.sleeping());
        let mut stored = self.snapshots.iter();
        let same = resting().all(|b| {
            stored.next().is_some_and(|(id, pose, g)| {
                *id == b.id && *pose == b.world_pose() && Arc::ptr_eq(g, &b.grids)
            })
        }) && stored.next().is_none();
        if !same
            || self.source.as_ref().is_none_or(|s| {
                s.revision() != world.revision() || !s.shares_terrain_source_lineage(world)
            })
        {
            self.snapshots.clear();
            let mut projected = world.clone();
            let mut occupied = Vec::new();
            for body in resting() {
                self.snapshots
                    .push((body.id, body.world_pose(), body.grids.clone()));
                body.settled_cells(|x, z| water.has_column(x, z), |c, m| occupied.push((c, m)));
            }
            occupied.sort_unstable_by_key(|(c, _)| *c);
            occupied.dedup_by_key(|(c, _)| *c);
            projected.set_batch(occupied);
            self.source = Some(world.clone());
            self.projected = Some(projected);
        }
        self.projected.as_ref().unwrap()
    }
}

fn identity(world: &World) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend(world.seed().to_le_bytes());
    bytes.extend(voxel_size().to_le_bytes());
    bytes.extend([
        world.vegetation_enabled() as u8,
        world.module_flora_enabled() as u8,
        world.fbm_terrain().is_some() as u8,
    ]);
    if let Some(t) = world.fbm_terrain() {
        let p = t.params();
        bytes.extend([
            p.recipe as u8,
            t.native_detail_enabled() as u8,
            t.native_lattice_enabled() as u8,
            t.physical_waterfalls() as u8,
        ]);
        bytes.extend(p.octaves.to_le_bytes());
        for n in [p.horizontal_scale, p.amplitude, p.roughness] {
            bytes.extend(n.to_le_bytes());
        }
    }
    bytes
}

fn cell(out: &mut Vec<u8>, c: Cell) {
    for n in [c.x, c.y, c.z] {
        out.extend(n.to_le_bytes());
    }
}

pub(super) fn encode(world: &World, m: &Mining, water: &mut Interactions) -> Result<Vec<u8>> {
    let mut out = identity(world);
    out.extend(grid_checkpoint::header(
        MAGIC,
        world,
        &m.detached,
        std::iter::empty(),
    ));
    grid_checkpoint::write_terrain_edits(&mut out, world.terrain_edits());
    out.extend((world.fluid_edits().len() as u64).to_le_bytes());
    for (c, wet) in world.fluid_edits() {
        cell(&mut out, c);
        out.push(wet as u8);
    }
    out.extend((m.mined as u64).to_le_bytes());
    out.extend(m.impacts.to_le_bytes());
    let mut faces: Vec<_> = m.broken_faces.iter().collect();
    faces.sort_unstable_by_key(|(key, _)| **key);
    out.extend((faces.len() as u64).to_le_bytes());
    for (&[a, b], &[x, y]) in faces {
        cell(&mut out, a);
        cell(&mut out, b);
        out.extend([x as u8, y as u8]);
    }
    out.extend((m.fractures.len() as u64).to_le_bytes());
    for p in &m.fractures {
        let b = &p.body;
        for n in b.pose.center.to_array() {
            out.extend(n.to_le_bytes());
        }
        for n in b
            .pose
            .orientation
            .to_array()
            .into_iter()
            .chain(b.velocity.to_array())
            .chain(b.angular.to_array())
            .chain([b.clock, b.sleep, p.edge, p.quiet])
        {
            out.extend(n.to_le_bytes());
        }
        out.push(p.support_cell.is_some() as u8);
        if let Some(c) = p.support_cell {
            cell(&mut out, c);
        }
        out.extend((p.voxels.len() as u64).to_le_bytes());
        for v in &p.voxels {
            for n in v.cell.to_array() {
                out.extend(n.to_le_bytes());
            }
            out.extend(v.color.0);
            out.push(v.pinned as u8);
        }
    }
    water.write_local(world, &mut out)?;
    if water.rubble.enabled {
        let bed = water.rubble.update(world, Some(m), &water.voxels);
        water
            .voxels
            .advance_with_columns(bed, DVec3::ZERO, 0., &water.motion, true);
        out.extend(water.voxels.checkpoint(bed)?);
    }
    out.extend(fingerprint(&out).to_le_bytes());
    if out.len() as u64 > MAX_BYTES {
        return Err("Native play save exceeds 2 GiB".into());
    }
    Ok(out)
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut b = [0; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
    fn boolean(&mut self) -> Result<bool> {
        match self.bytes()? {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err("Invalid flag".into()),
        }
    }
    fn count(&mut self, size: usize) -> Result<usize> {
        let n = usize::try_from(word(&mut self.0)?)?;
        if n > self.0.len() / size {
            return Err("Invalid record count".into());
        }
        Ok(n)
    }
    fn cell(&mut self) -> Result<Cell> {
        let mut coord = || -> Result<i64> {
            let v = i64::from_le_bytes(self.bytes()?);
            if v.unsigned_abs() > 1 << 48 {
                return Err("Invalid cell".into());
            }
            Ok(v)
        };
        Ok(Cell {
            x: coord()?,
            y: coord()?,
            z: coord()?,
        })
    }
    fn material(&mut self) -> Result<Material> {
        Ok(*Material::ALL
            .get(self.bytes::<1>()?[0] as usize)
            .ok_or("Invalid material")?)
    }
    fn chip(&mut self) -> Result<Loose> {
        let mut pos = [0.; 3];
        for p in &mut pos {
            *p = f64::from_le_bytes(self.bytes()?);
        }
        let mut data = [0.; 14];
        for n in &mut data {
            *n = f32::from_le_bytes(self.bytes()?);
        }
        let center = DVec3::from_array(pos);
        let rotation = Quat::from_slice(&data);
        let velocity = Vec3::from_slice(&data[4..]);
        let angular = Vec3::from_slice(&data[7..]);
        let [clock, sleep, edge, quiet] = data[10..].try_into().unwrap();
        let support_cell = if self.boolean()? {
            Some(self.cell()?)
        } else {
            None
        };
        if !center.is_finite()
            || center.abs().max_element() > 1e11
            || !rotation.is_normalized()
            || data.iter().any(|v| !v.is_finite() || v.abs() > 1e8)
            || edge <= 0.
            || edge > 100.
            || quiet < 0.
            || (quiet >= 0.4 && support_cell.is_none())
        {
            return Err("Invalid chip state".into());
        }
        let n = self.count(16)?;
        if n == 0 || n > 65536 {
            return Err("Invalid chip volume".into());
        }
        let mut voxels = Vec::with_capacity(n);
        for _ in 0..n {
            let mut c = [0; 3];
            for coord in &mut c {
                *coord = i32::from_le_bytes(self.bytes()?);
            }
            voxels.push(Voxel {
                cell: IVec3::from_array(c),
                color: Rgb(self.bytes()?),
                pinned: self.boolean()?,
            });
        }
        let mut p = Loose::new(voxels, DVec3::ZERO, rotation, Vec3::ZERO, angular, edge);
        p.body.pose.center = center;
        p.previous = p.body.pose;
        p.body.velocity = velocity;
        p.body.sleep = sleep;
        p.body.clock = clock;
        p.quiet = quiet;
        p.support_cell = support_cell;
        Ok(p)
    }
}

pub(super) fn load(
    mut world: World,
    red: bool,
    anchors: Vec<DVec3>,
    file: Option<&[u8]>,
) -> Result<(World, Mining, Interactions)> {
    let mut m = Mining::new(red);
    let mut water = Interactions::default();
    let mut hydraulics = &[][..];
    if let Some(bytes) = file {
        let (data, mut sum) = bytes
            .split_at_checked(bytes.len().saturating_sub(8))
            .ok_or("Truncated play save")?;
        if fingerprint(data) != word(&mut sum)? {
            return Err("Native play save checksum mismatch".into());
        }
        let data = data
            .strip_prefix(identity(&world).as_slice())
            .ok_or("Incompatible native world settings or seed")?;
        let (history, mut saved, bytes) = grid_checkpoint::payload(data, &world)?;
        let bytes = bytes
            .strip_prefix(MAGIC)
            .ok_or("Invalid native play version")?;
        let mut pos = 0;
        let edits = grid_checkpoint::read_terrain_edits(bytes, &mut pos)?;
        grid_checkpoint::restore_terrain(&mut world, history, edits, &mut saved);
        if !saved.water_cuts.is_empty() {
            return Err("Unexpected pending native cuts".into());
        }
        let mut reader = Reader(&bytes[pos..]);
        let mut fluid = Vec::new();
        for _ in 0..reader.count(25)? {
            fluid.push((reader.cell()?, reader.boolean()?));
        }
        world.set_fluid_occupancy(fluid);
        m.detached = saved.bodies;
        for b in &mut m.detached {
            b.restored(&world);
        }
        m.mined = usize::try_from(word(&mut reader.0)?)?;
        m.impacts = word(&mut reader.0)?;
        for _ in 0..reader.count(50)? {
            let pair = [reader.cell()?, reader.cell()?];
            m.broken_faces
                .insert(pair, [reader.material()?, reader.material()?]);
        }
        for _ in 0..reader.count(89)? {
            m.fractures.push(reader.chip()?);
        }
        water.read_local(&world, &mut reader.0)?;
        hydraulics = reader.0;
        if anchors.is_empty() != hydraulics.is_empty() {
            return Err("Use the original FRONTIER_WATER_ANCHORS for this save".into());
        }
        m.contacts.advance(&mut m.detached, &world, 0.);
    }
    if !anchors.is_empty() {
        water.voxels = WaterVoxels::fixed_reaches(&world, anchors)?;
        water.rubble.enabled = true;
        let bed = water.rubble.update(&world, Some(&m), &water.voxels);
        water
            .voxels
            .advance_with_columns(bed, DVec3::ZERO, 0., &water.motion, true);
        if !hydraulics.is_empty() {
            water.voxels.resume(hydraulics, world.seed())?;
        }
    }
    Ok((world, m, water))
}

pub(crate) fn start(
    path: &Path,
    world: &World,
    red: bool,
) -> Result<(World, Mining, Interactions)> {
    let anchors = if std::env::var_os("FRONTIER_WATER_ANCHORS").is_some() {
        WaterVoxels::requested_anchors()?
    } else {
        Vec::new()
    };
    let file = if path.try_exists()? {
        if path.metadata()?.len() > MAX_BYTES {
            return Err("Oversized native play save".into());
        }
        Some(std::fs::read(path)?)
    } else {
        None
    };
    load(world.clone(), red, anchors, file.as_deref())
}

pub(crate) fn save(
    path: &Path,
    world: &mut World,
    m: &mut Mining,
    water: &mut Interactions,
) -> Result<()> {
    m.finish_pending(world)?;
    water.finish_local(world)?;
    let bytes = encode(world, m, water)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let mut f = std::fs::File::create_new(&tmp)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

    #[test]
    fn damaged_terrain_loose_rock_and_wet_cells_resume_together() {
        let base = World::new(19);
        let (mut world, mut mining, mut water) = load(base.clone(), false, vec![], None).unwrap();
        let c = Cell {
            x: 500,
            y: 900,
            z: -800,
        };
        let d = Cell { x: 501, ..c };
        world.set_batch([(c, Material::Stone), (d, Material::Stone)]);
        world.set_fluid_occupancy([(Cell { x: 502, ..c }, true)]);
        mining.broken_faces.insert([c, d], [Material::Stone; 2]);
        mining.fractures.push(Loose::new(
            vec![Voxel {
                cell: IVec3::Y,
                color: Rgb([41, 51, 61]),
                pinned: false,
            }],
            center(c) + DVec3::Y,
            Quat::from_rotation_x(0.2),
            Vec3::X,
            Vec3::Z,
            EDGE,
        ));
        let save = encode(&world, &mining, &mut water).unwrap();
        let (mut next, mut restored, mut wet) =
            load(base.clone(), false, vec![], Some(&save)).unwrap();
        assert_eq!(encode(&next, &restored, &mut wet).unwrap(), save);
        for _ in 0..90 {
            mining.advance(&mut world, Camera::fixture(), false, 1. / 60.);
            restored.advance(&mut next, Camera::fixture(), false, 1. / 60.);
        }
        assert_eq!(
            encode(&world, &mining, &mut water).unwrap(),
            encode(&next, &restored, &mut wet).unwrap()
        );
        assert!(load(World::new(20), false, vec![], Some(&save)).is_err());
        let mut corrupt = save.clone();
        corrupt[36] ^= 1;
        assert!(load(base.clone(), false, vec![], Some(&corrupt)).is_err());
        for n in [0, 1, 8, save.len() - 1] {
            assert!(load(base.clone(), false, vec![], Some(&save[..n])).is_err());
        }
    }

    fn flow(world: &World, m: &Mining, w: &mut Interactions, eye: DVec3, dt: f32) {
        let bed = w.rubble.update(world, Some(m), &w.voxels);
        w.voxels.advance_with_columns(bed, eye, dt, &w.motion, true);
    }

    #[test]
    fn falling_rock_blocks_a_real_inlet_and_resumes_at_distance() {
        river_block(2, 4);
    }

    #[test]
    #[ignore = "five metre rubble impact, river diversion and native reload"]
    fn five_metre_river_impact() {
        river_block(40, 12);
    }

    fn river_block(radius: i64, height: i64) {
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
        let lip = DVec3::new(1850.48, 151.05, 3660.75);
        let far = lip + DVec3::Y * 6000.;
        let (mut world, mut m, mut w) = load(base.clone(), true, vec![lip], None).unwrap();
        let faces = w.voxels.upstream_faces();
        let (lip_cell, head, [dx, dz]) = *faces
            .iter()
            .min_by_key(|(cell, head, _)| head - cell.y)
            .unwrap();
        let c = Cell {
            x: lip_cell.x + radius * dx,
            z: lip_cell.z + radius * dz,
            ..lip_cell
        };
        eprintln!("{} open faces, chosen {:?}, head {}", faces.len(), c, head);
        // Form a flat native plinth one cell below the pressure head. A
        // two-cell prop holds a rectangular test block just above the lip.
        let mut build = Vec::new();
        let border = radius + 1;
        for x in c.x - border..=c.x + border {
            for z in c.z - border..=c.z + border {
                if x.abs_diff(c.x) == border as u64 || z.abs_diff(c.z) == border as u64 {
                    build.extend(
                        (head..head + height + 2).map(|y| (Cell { x, y, z }, Material::Air)),
                    );
                    continue;
                }
                let bed = world.column(x, z).ground_height_cells();
                for y in bed.min(head - 2)..head + height + 5 {
                    let m = if y < head - 1 || (head + 1..head + height + 1).contains(&y) {
                        Material::Stone
                    } else {
                        Material::Air
                    };
                    build.push((Cell { x, y, z }, m));
                }
            }
        }
        let prop = [Cell { y: head - 1, ..c }, Cell { y: head, ..c }];
        world.set_batch(build);
        world.set_batch(prop.map(|p| (p, Material::Stone)));
        for _ in 0..30 {
            flow(&world, &m, &mut w, far, 1. / 30.);
        }
        world.set_batch(prop.map(|p| (p, Material::Air)));
        m.support.request(&world, prop.to_vec(), Vec3::ZERO);
        m.finish_pending(&mut world).unwrap();
        assert_eq!(m.detached.len(), 1);
        let initial = m.detached[0].world_pose().0.y;
        eprintln!(
            "{} native cells released, support/preparation {:?} ms",
            m.detached[0].grids.cells.len(),
            m.support.times_ms
        );
        if let Some(path) = std::env::var_os("FRONTIER_EXPORT_RIVER_FIXTURE") {
            let bytes = encode(&world, &m, &mut w).unwrap();
            std::fs::File::create_new(path)
                .unwrap()
                .write_all(&bytes)
                .unwrap();
        }
        flow(&world, &m, &mut w, far, 0.);
        let open = w.voxels.upstream_faces();
        assert!(open
            .iter()
            .any(|(p, _, _)| p.x == lip_cell.x && p.z == lip_cell.z));
        let mut frames = 0;
        for i in 1..=360 {
            m.advance(&mut world, Camera::fixture(), false, 1. / 60.);
            if m.pending() {
                m.finish_pending(&mut world).unwrap();
            }
            flow(&world, &m, &mut w, far, 1. / 60.);
            frames = i;
            if m.detached.iter().all(|b| b.sleeping()) && !m.pending() {
                break;
            }
        }
        m.finish_pending(&mut world).unwrap();
        flow(&world, &m, &mut w, far, 0.);
        let closed = w.voxels.upstream_faces();
        eprintln!(
            "{} bodies after {frames} frames, {} resting, {} open → {} open, {:?}",
            m.detached.len(),
            m.detached.iter().filter(|b| b.sleeping()).count(),
            open.len(),
            closed.len(),
            w.voxels.spillway_counts()
        );
        assert!(m
            .detached
            .iter()
            .any(|b| b.sleeping() && b.world_pose().0.y < initial - 0.05));
        assert!(closed.len() < open.len());
        let contact = Cell { y: head, ..c };
        assert_eq!(m.settled_material(contact), Some(Material::Stone));
        assert_eq!(world.material(contact), Material::Air);
        let save = encode(&world, &m, &mut w).unwrap();
        let (restored, mut n, mut v) = load(base, true, vec![lip], Some(&save)).unwrap();
        assert_eq!(n.settled_material(contact), Some(Material::Stone));
        assert_eq!(v.voxels.upstream_faces(), closed);
        assert!(
            encode(&restored, &n, &mut v).unwrap() == save,
            "combined checkpoint diverged at load"
        );
        for _ in 0..30 {
            flow(&world, &m, &mut w, far, 1. / 30.);
            flow(&restored, &n, &mut v, lip, 1. / 30.);
        }
        assert!(
            encode(&world, &m, &mut w).unwrap() == encode(&restored, &n, &mut v).unwrap(),
            "restarted checkpoint diverged after 90 ticks"
        );
        let eye = center(contact) + DVec3::Y * (1. + (height - 4) as f64 * voxel_size());
        let b = n
            .detached
            .iter()
            .find(|b| b.ray(eye, -Vec3::Y, 1.5).is_some())
            .unwrap();
        let hit = b.ray(eye, -Vec3::Y, 1.5).unwrap();
        let before_strike = n.detached.len();
        n.strike_body(
            b.id,
            hit.cell,
            eye - DVec3::Y * hit.distance,
            Vec3::X * 80.,
            &mut 500.,
        );
        let mut restored = restored;
        n.finish_pending(&mut restored).unwrap();
        flow(&restored, &n, &mut v, lip, 0.);
        eprintln!(
            "{} save bytes, {} pieces after mining, {} reopened faces",
            save.len(),
            n.detached.len(),
            v.voxels.upstream_faces().len()
        );
        assert!(n.detached.len() > before_strike);
        assert!(v.voxels.upstream_faces().len() > closed.len());
    }
}
