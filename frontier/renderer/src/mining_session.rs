//! Native play checkpoints. Dynamic occupancy is rebuilt from the saved rigid
//! grids before validating the hydraulic bed. It never enters the edit map.
use super::*;
#[path = "mining_tool_save.rs"]
mod tool_save;
use crate::{
    falling_body::{
        rubble_contact::{Bounds, Rubble},
        FallingBody,
    },
    grid_checkpoint,
    play_water::Interactions,
    spillway::checkpoint::{fingerprint, word},
    walking::save::{Player, PlayerView},
    water_voxels::{Bed, WaterVoxels},
    Result,
};
use std::{io::Read, path::Path};

const MAGIC: &[u8; 8] = b"FVPLAY01";
const BAG: &[u8; 8] = b"FVBAG001";
const SURVEY: &[u8; 8] = b"FVREACH1";
const HABITAT: &[u8; 8] = b"FVHABT01";
const MAX_BYTES: u64 = 2 << 30;

type Resting = (u64, (DVec3, Quat), Arc<crate::pickaxe_demo::Grids>);

struct Projection {
    contacts: Rubble,
    snapshots: Vec<Resting>,
    bounds: Vec<Bounds>,
    pieces: Vec<Rubble>,
}

impl Projection {
    fn build<B: std::borrow::Borrow<FallingBody>>(
        snapshots: Vec<Resting>,
        bounds: Vec<Bounds>,
        mut reuse: Vec<Option<Rubble>>,
        changed: impl IntoIterator<Item = (usize, B)>,
    ) -> Self {
        for (i, body) in changed {
            reuse[i] = Some(body.borrow().project_rubble(&bounds));
        }
        let pieces: Vec<_> = reuse.into_iter().map(Option::unwrap).collect();
        Self {
            contacts: Rubble::combine(&pieces),
            pieces,
            snapshots,
            bounds,
        }
    }

    fn matches((id, pose, g): &Resting, b: &FallingBody) -> bool {
        *id == b.id && *pose == b.world_pose() && Arc::ptr_eq(g, &b.grids)
    }

    // Only poses and geometry determine occupancy. Terrain and fluid edits
    // are composed at query time, including while a new body is in flight.
    fn valid(&self, bodies: &[FallingBody], bounds: &[Bounds]) -> bool {
        let mut resting = bodies.iter().filter(|b| b.sleeping());
        self.bounds == bounds
            && self
                .snapshots
                .iter()
                .all(|snapshot| resting.any(|b| Self::matches(snapshot, b)))
    }
}

#[derive(Default)]
pub(crate) struct RubbleBed {
    enabled: bool,
    selected: Vec<DVec3>,
    current: Option<Projection>,
    pending: Option<std::thread::JoinHandle<Projection>>,
}

impl RubbleBed {
    pub(crate) fn update<'a>(
        &'a mut self,
        world: &'a World,
        mining: Option<&Mining>,
        water: &WaterVoxels,
    ) -> Bed<'a> {
        self.update_frame(world, mining, water, false)
    }

    pub(crate) fn update_frame<'a>(
        &'a mut self,
        world: &'a World,
        mining: Option<&Mining>,
        water: &WaterVoxels,
        interactive: bool,
    ) -> Bed<'a> {
        if !self.enabled {
            return world.into();
        }
        let bodies = mining.map_or(&[][..], |m| m.detached.as_slice());
        let bounds = water.bed_bounds();
        // A committed dam may never vanish for a frame during a recut.
        // Only additions may wait on a worker. Keep unchanged projections
        // when another body splits or moves away.
        let invalidated = self
            .current
            .as_ref()
            .is_some_and(|p| !p.valid(bodies, &bounds));
        let mut allow_worker = interactive && !invalidated;
        if let Some(job) = &self.pending {
            if !allow_worker || job.is_finished() {
                match self.pending.take().unwrap().join() {
                    Ok(result) => {
                        let valid = result.valid(bodies, &bounds);
                        if Mining::profile_physics().is_some() {
                            eprintln!(
                                "rubble_projection bodies={} accepted={valid}",
                                result.snapshots.len()
                            );
                        }
                        if valid {
                            self.current = Some(result);
                        }
                    }
                    Err(_) => allow_worker = false,
                }
            }
        }
        let count = bodies.iter().filter(|b| b.sleeping()).count();
        if count == 0 || bounds.is_empty() {
            self.current = None;
            return world.into();
        }
        if self.pending.is_none()
            && (invalidated || count > self.current.as_ref().map_or(0, |p| p.snapshots.len()))
        {
            let resting: Vec<_> = bodies.iter().filter(|b| b.sleeping()).collect();
            let mut reuse = vec![None; count];
            if let Some(old) = self.current.as_ref().filter(|p| p.bounds == bounds) {
                let by_id: HashMap<_, _> = old
                    .snapshots
                    .iter()
                    .zip(&old.pieces)
                    .map(|(s, piece)| (s.0, (s, piece)))
                    .collect();
                for (slot, body) in reuse.iter_mut().zip(&resting) {
                    if let Some(&(s, piece)) = by_id.get(&body.id) {
                        if Projection::matches(s, body) {
                            *slot = Some(piece.clone());
                        }
                    }
                }
            }
            let mut budget = 65536usize;
            for (b, prior) in resting.iter().zip(&mut reuse) {
                if prior.is_some() {
                    continue;
                }
                let work = b.projection_work(&bounds, budget);
                if work == 0 {
                    *prior = Some(Rubble::default());
                }
                budget = budget.saturating_sub(work);
                if budget == 0 {
                    break;
                }
            }
            // A packed dam may have a large footprint but only one cached
            // payload. Reusing its intervals also avoids cloning its physics
            // state when sending a newly settled neighbour to the worker.
            let snapshots: Vec<_> = resting
                .iter()
                .map(|b| (b.id, b.world_pose(), b.grids.clone()))
                .collect();
            let changed: Vec<_> = resting
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| reuse[*i].is_none())
                .collect();
            if allow_worker && budget == 0 {
                let area = bounds.clone();
                let prior = reuse.clone();
                let ids = snapshots.clone();
                let pieces: Vec<_> = changed.iter().map(|&(i, b)| (i, b.clone())).collect();
                if let Ok(job) = std::thread::Builder::new()
                    .name("frontier-rubble".into())
                    .spawn(move || Projection::build(ids, area, prior, pieces))
                {
                    self.pending = Some(job);
                }
            }
            if self.pending.is_none() {
                self.current = Some(Projection::build(snapshots, bounds, reuse, changed));
            }
        }
        Bed {
            world,
            rubble: self.current.as_ref().map(|p| &p.contacts),
        }
    }
}

// Partition manual Earth checkpoints by the same generator, spring geometry
// and settings that the loader checks. The full identity still gates restore.
pub(crate) fn earth_checkpoint_key(world: &World) -> Option<u64> {
    (world.is_highlands() && frontier_world::volume_fbm::earth::enabled())
        .then(|| fingerprint(&identity(world)))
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
        // Keep the old Highlands byte sequence intact. Earth used to
        // alias it, even though the same seed generates different rock
        // and flora. Include the Earth revision before any optional
        // spring or runway, including when loading a bare landscape.
        if t.is_highlands() && frontier_world::volume_fbm::earth::enabled() {
            bytes.extend(b"Earth");
            bytes.extend(t.source_version().to_le_bytes());
        }
        if let Some(points) = world.highlands_spring {
            if world.highlands_watershed.is_some() { bytes.extend(b"HighlandsWatershed01"); }
            bytes.extend(b"HighlandsSpring01");
            for p in points {
                for v in [p.x,p.y,p.z] { bytes.extend(v.to_le_bytes()); }
            }
        }
        if let Some(r) = t.dirt_runway().filter(|_| t.is_highlands()) {
            bytes.extend(b"HighlandsStrip01");
            bytes.extend(r.top_cells().to_le_bytes());
            let (lo, hi) = r.native_bounds();
            for c in lo.into_iter().chain(hi) {
                bytes.extend(c.to_le_bytes());
            }
        }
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

pub(crate) fn encode(world: &World, m: &Mining, water: &mut Interactions) -> Result<Vec<u8>> {
    encode_player(world, m, water, None, None)
}

pub(crate) fn trace_state(m: &Mining) -> Result<u64> {
    let mut bytes = Vec::new();
    crate::falling_body::checkpoint::write(&mut bytes, &m.detached, std::iter::empty());
    write_mining_state(&mut bytes, m)?;
    m.companion.write(&mut bytes, None)?;
    Ok(fingerprint(&bytes))
}

fn write_mining_state(out: &mut Vec<u8>, m: &Mining) -> Result<()> {
    out.extend((m.mined as u64).to_le_bytes());
    out.extend(m.impacts.to_le_bytes());
    let mut faces: Vec<_> = m.broken_faces.iter().collect();
    faces.sort_unstable_by_key(|(key, _)| **key);
    out.extend((faces.len() as u64).to_le_bytes());
    for (&[a, b], &[x, y]) in faces {
        cell(out, a);
        cell(out, b);
        out.extend([x as u8, y as u8]);
    }
    out.extend(((m.fractures.len() + m.bag.pieces.len()) as u64).to_le_bytes());
    for p in m.fractures.iter().chain(&m.bag.pieces) {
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
            cell(out, c);
        }
        // A chip count is bounded by 65,536. Its high bit tags per-cell
        // materials. Old tool and terrain records remain byte-identical.
        let tagged = (p.materials.is_some() as u64) << 63;
        out.extend((tagged | p.voxels.len() as u64).to_le_bytes());
        for (index, v) in p.voxels.iter().enumerate() {
            for n in v.cell.to_array() {
                out.extend(n.to_le_bytes());
            }
            out.extend(v.color.0);
            out.push(v.pinned as u8);
            if let Some(materials) = &p.materials {
                out.push(materials[index] as u8);
            }
        }
    }
    tool_save::write(out, m);
    if !m.bag.pieces.is_empty() {
        if !m.bag.valid() {
            return Err("Invalid fragment storage".into());
        }
        out.extend(BAG);
        out.extend((m.bag.pieces.len() as u64).to_le_bytes());
    }
    m.labels.write(out, &m.detached);
    Ok(())
}

fn encode_player(world: &World, m: &Mining, water: &mut Interactions, player: Option<PlayerView<'_>>, fleet: Option<crate::shared_world::View<'_>>) -> Result<Vec<u8>> {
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
    write_mining_state(&mut out, m)?;
    water.write_local(world, &mut out)?;
    water.write_motion(world, &mut out)?;
    if let Some(player) = player {
        player.write(&mut out)?;
        if let Some(fleet) = fleet {
            fleet.write(world, &mut out)?;
        }
    } else if fleet.is_some() {
        return Err("A shared checkpoint requires an active player".into());
    }
    let creatures = out.len();
    m.companion.write(&mut out, Some(world))?;
    // A native crown cut or pending bite has a different meaning over a
    // bare terrain source. Keep the original file identity and slot key
    // so previous checkpoints and worlds without actors are unaffected.
    if out.len() != creatures && world.is_highlands() {
        out.extend(HABITAT);
        out.push(world.has_highlands_flora() as u8);
    }
    if water.rubble.enabled {
        if !water.rubble.selected.is_empty() {
            out.extend(SURVEY);
            out.extend((water.rubble.selected.len() as u64).to_le_bytes());
            for anchor in &water.rubble.selected {
                for value in anchor.to_array() {
                    out.extend(value.to_le_bytes());
                }
            }
        }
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
        let count = word(&mut self.0)?;
        let tagged = count >> 63 != 0;
        let n = usize::try_from(count & !(1u64 << 63))?;
        if tagged && !crate::physics::enabled() {
            return Err("Material-bearing debris requires FRONTIER_PHYSICS_64=1".into());
        }
        if n == 0 || n > 65536 || n > self.0.len() / (16 + usize::from(tagged)) {
            return Err("Invalid chip volume".into());
        }
        if tagged && edge != voxel_size() as f32 {
            return Err("Loose terrain must use the native cell size".into());
        }
        let mut materials = tagged.then(|| Vec::with_capacity(n));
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
            if let Some(media) = &mut materials {
                let material = self.material()?;
                // Terrain chips originate inside the strike patch. Guard
                // that native frame before computing moments or repacking.
                if !material.is_blocking() || c.iter().any(|x| x.unsigned_abs() > PICK_PATCH as u32) {
                    return Err("Invalid loose terrain material or coordinate".into());
                }
                media.push(material);
            }
        }
        let mut p = Loose::from_cells(voxels, materials.map(Vec::into_boxed_slice),
            DVec3::ZERO, rotation, Vec3::ZERO, angular, edge);
        if !(p.body.shape.mass > 0. && p.body.shape.mass.is_finite()
            && p.body.shape.inverse_inertia.is_finite()) {
            return Err("Invalid chip inertia".into());
        }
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

pub(crate) fn load(world: World, red: bool, anchors: Vec<DVec3>, file: Option<&[u8]>) -> Result<(World, Mining, Interactions)> {
    let (world, mining, water, _) = load_player(world, red, anchors, file)?;
    Ok((world, mining, water))
}

#[cfg(test)]
pub(crate) fn restore_test(world: World, red: bool, bytes: &[u8]) -> Result<(World, Mining, Interactions, Option<Player>)> {
    load_player(world, red, vec![], Some(bytes))
}

fn load_player(
    mut world: World,
    red: bool,
    mut anchors: Vec<DVec3>,
    file: Option<&[u8]>,
) -> Result<(World, Mining, Interactions, Option<Player>)> {
    let mut player = None;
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
        let mut fluid = std::collections::BTreeMap::new();
        for _ in 0..reader.count(25)? {
            if fluid.insert(reader.cell()?, reader.boolean()?).is_some() {
                return Err("Duplicate saved fluid cell".into());
            }
        }
        world.restore_fluid_edits(fluid);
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
        reader.tool(&mut m, world.revision())?;
        if let Some(rest) = reader.0.strip_prefix(BAG) {
            reader.0 = rest;
            let n = usize::try_from(word(&mut reader.0)?)?;
            if !(1..=m.fractures.len()).contains(&n) {
                return Err("Invalid stored fragment count".into());
            }
            m.bag.pieces = m.fractures.split_off(m.fractures.len() - n);
            if !m.bag.valid() {
                return Err("Invalid stored fragment volume".into());
            }
        }
        m.labels = body_labels::Labels::read(&mut reader.0, &m.detached)?;
        water.read_local(&world, &mut reader.0)?;
        water.read_motion(&world, &mut reader.0)?;
        player = Player::read(&mut reader.0)?;
        if let Some(person) = &mut player {
            person.read_fleet(&mut reader.0, &world)?;
        }
        let creatures = reader.0.len();
        m.companion = creature_trial::Trial::read(&world, &mut reader.0)?;
        if reader.0.len() != creatures && world.is_highlands() {
            if let Some(rest) = reader.0.strip_prefix(HABITAT) {
                reader.0 = rest;
                if reader.boolean()? != world.has_highlands_flora() {
                    return Err("Checkpoint requires matching Highlands vegetation".into());
                }
            }
        }
        if let Some(rest) = reader.0.strip_prefix(SURVEY) {
            reader.0 = rest;
            let count = reader.count(24)?;
            if !(1..=crate::water_voxels::MAX_SOURCES).contains(&count) {
                return Err("Invalid waterfall count".into());
            }
            for _ in 0..count {
                let mut p = DVec3::ZERO;
                for axis in 0..3 {
                    p[axis] = f64::from_le_bytes(reader.bytes()?);
                }
                if !p.is_finite() || p.abs().max_element() >= 1e10 {
                    return Err("Invalid saved waterfall anchor".into());
                }
                water.rubble.selected.push(p);
            }
            if !anchors.is_empty() && anchors != water.rubble.selected {
                return Err("This save owns its waterfall locations".into());
            }
            anchors.clone_from(&water.rubble.selected);
        }
        hydraulics = reader.0;
        if anchors.is_empty() != hydraulics.is_empty() {
            return Err("Use the original FRONTIER_WATER_ANCHORS for this save".into());
        }
        m.contacts.advance(&mut m.detached, &world, 0.);
    } else {
        // The first edits can precede the first fluid tick. Set the same
        // clean observation point as a freshly loaded checkpoint.
        water.read_local(&world, &mut &[][..])?;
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
    Ok((world, m, water, player))
}

const FILE_LIMIT: u64 = MAX_BYTES + crate::save_file::EXTRA as u64 + 24;

fn previous(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".previous");
    name.into()
}

// Only recover torn writes or corruption. A different seed, launch mode,
// world settings or unsupported format must still fail explicitly.
fn intact(bytes: &[u8]) -> bool {
    let Ok((scene, _)) = crate::save_file::split_play(bytes) else {
        return false;
    };
    let Some((data, mut sum)) = scene.split_at_checked(scene.len().saturating_sub(8)) else {
        return false;
    };
    scene.len() as u64 <= MAX_BYTES
        && data.starts_with(MAGIC)
        && word(&mut sum).is_ok_and(|expected| fingerprint(data) == expected)
}

pub(crate) fn has_generation(path: &Path) -> Result<bool> {
    Ok(path.try_exists()? || previous(path).try_exists()?)
}

fn read_play(path: &Path) -> Result<Vec<u8>> {
    let primary_problem = match crate::save_file::read_bounded(path, FILE_LIMIT) {
        Ok(bytes) if intact(&bytes) => return Ok(bytes),
        Ok(bytes)
            if bytes.len() >= 8 && !bytes.starts_with(MAGIC) && !bytes.starts_with(b"FVPLAYW1") =>
        {
            return Err("Unrecognized native play format".into());
        }
        Ok(_) => "Damaged",
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "Missing",
        Err(error) => return Err(error.into()),
    };
    let backup = previous(path);
    let prior = crate::save_file::read_bounded(&backup, FILE_LIMIT).map_err(|error| {
        format!(
            "{primary_problem} checkpoint {}. Cannot read {} ({error})",
            path.display(),
            backup.display()
        )
    })?;
    if !intact(&prior) {
        return Err(
            format!("{primary_problem} native play checkpoint and invalid previous generation").into(),
        );
    }
    eprintln!(
        "{primary_problem} checkpoint {}. Loading previous generation {}. Recent edits may be missing.",
        path.display(),
        backup.display()
    );
    Ok(prior)
}

/// Keep exactly one previous generation. Stage it separately so a failed
/// copy leaves the original slot and the last good backup untouched.
pub(crate) fn retain_previous(path: &Path) -> Result<()> {
    if path.try_exists()? {
        let bytes = crate::save_file::read_bounded(path, FILE_LIMIT)?;
        if intact(&bytes) {
            crate::save_file::publish(&previous(path), &bytes)?;
        } else {
            // A recovered session may replace a torn primary. Never rotate
            // corrupt bytes over its valid backup, or destroy an unknown file.
            read_play(path)?;
        }
    }
    Ok(())
}

pub(crate) fn start(
    path: &Path,
    world: &World,
    red: bool,
    spawn: DVec3,
    require_save: bool,
    shared: bool,
    mut sky: crate::save_file::Atmosphere,
) -> Result<(World, Mining, Interactions, Option<Player>)> {
    let exists = has_generation(path)?;
    if require_save && !exists {
        return Err("No mining checkpoint yet".into());
    }
    let setting = std::env::var("FRONTIER_WATER_ANCHORS").unwrap_or_default();
    let automatic = setting == "auto" || setting.starts_with("auto:");
    let anchors = if automatic && !exists {
        let limit = setting.strip_prefix("auto:").unwrap_or("1").parse()?;
        WaterVoxels::survey_anchors(world, spawn, limit)?
    } else if !automatic && std::env::var_os("FRONTIER_WATER_ANCHORS").is_some() {
        WaterVoxels::requested_anchors()?
    } else {
        Vec::new()
    };
    let file = if exists { Some(read_play(path)?) } else { None };
    let selected = automatic.then(|| anchors.clone());
    let (payload, climate) = match file.as_deref() {
        None => (None, None),
        Some(bytes) => {
            let (data, climate) = crate::save_file::split_play(bytes)?;
            if data.len() as u64 > MAX_BYTES {return Err("Oversized native play save".into());}
            (Some(data), climate)
        }
    };
    let (world, m, mut water, player) = load_player(world.clone(), red, anchors, payload)?;
    if let Some(selected) = selected {
        if file.is_none() {
            water.rubble.selected = selected;
        } else if water.rubble.selected.is_empty() {
            return Err("Use a fresh save for automatic waterfall discovery".into());
        }
    }
    if exists && shared != player.as_ref().is_some_and(|p|p.fleet.is_some()) {
        return Err("Use the matching shared or mining launcher for this checkpoint".into());
    }
    sky.restore(climate)?;
    if automatic {
        eprintln!("Persistent waterfalls at {:?}", water.rubble.selected);
    }
    Ok((world, m, water, player))
}

#[cfg(test)]
pub(crate) fn save(
    path: &Path, world: &mut World, m: &mut Mining, water: &mut Interactions,
) -> Result<()> {
    save_play(path, world, m, water, None, None, None)
}

pub(crate) fn save_play(
    path: &Path,
    world: &mut World,
    m: &mut Mining,
    water: &mut Interactions,
    sky: Option<crate::save_file::Atmosphere>,
    player: Option<PlayerView<'_>>,
    fleet: Option<crate::shared_world::View<'_>>,
) -> Result<()> {
    // A replay drain can deliberately leave a multi-batch cut open.
    // Never persist a partial sphere or an unpublished support frontier.
    m.check_bomb_save()?;
    m.finish_pending(world)?;
    water.finish_local(world)?;
    let bytes = encode_player(world, m, water, player, fleet)?;
    if let Some(sky) = sky {
        sky.publish(path, &bytes)?;
    } else {
        crate::save_file::publish(path, &bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    mod mixed_replay { include!("mixed_replay.rs"); }
    mod release_replay {
        include!("release_replay.rs");
    }
    use super::*;
    use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

    #[test]
    fn highlands_save_identity_includes_the_earth_source() {
        let world = World::highlands(44);
        let id = identity(&world);
        let mut tag = b"Earth".to_vec();
        tag.extend(frontier_world::highlands::EARTH_SOURCE_VERSION.to_le_bytes());
        // Magic, seed, voxel pitch and the three world settings.
        let header = MAGIC.len() + 8 + 8 + 3;
        assert_eq!(
            id[header..].starts_with(&tag),
            frontier_world::volume_fbm::earth::enabled()
        );
    }

    #[test]
    fn torn_play_slot_recovers_verified_previous_generation() {
        let path =
            std::env::temp_dir().join(format!("frontier-generation-{}.bin", std::process::id()));
        let backup = previous(&path);
        let world = World::new(19);
        let original = encode(&world, &Mining::new(false), &mut Interactions::default()).unwrap();
        crate::save_file::publish(&path, &original).unwrap();
        retain_previous(&path).unwrap();
        crate::save_file::publish(&path, &original[..original.len() / 2]).unwrap();
        assert_eq!(read_play(&path).unwrap(), original);
        retain_previous(&path).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        assert!(load(
            World::new(21),
            false,
            vec![],
            Some(&read_play(&path).unwrap())
        )
        .is_err());
        crate::save_file::publish(&backup, b"broken").unwrap();
        assert!(read_play(&path).is_err());
        assert!(retain_previous(&path).is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&backup).unwrap();
    }

    #[test]
    fn missing_primary_recovers_previous_without_treating_it_as_a_new_world() {
        let path = std::env::temp_dir()
            .join(format!("frontier-missing-primary-{}.bin", std::process::id()));
        let backup = previous(&path);
        let world = World::new(19);
        let bytes = encode(&world, &Mining::new(false), &mut Interactions::default()).unwrap();
        crate::save_file::publish(&backup, &bytes).unwrap();
        assert!(!path.exists());
        assert!(has_generation(&path).unwrap());
        assert!(read_play(&path).unwrap() == bytes);
        retain_previous(&path).unwrap();
        assert!(std::fs::read(&backup).unwrap() == bytes);
        crate::save_file::publish(&path, b"FVNEWFMT").unwrap();
        assert!(read_play(&path).is_err());
        std::fs::remove_file(&path).unwrap();
        crate::save_file::publish(&backup, b"broken").unwrap();
        assert!(has_generation(&path).unwrap());
        assert!(read_play(&path).is_err());
        std::fs::remove_file(&backup).unwrap();
        assert!(!has_generation(&path).unwrap());
    }

    #[test]
    fn mixed_density_chip_and_tool_piece_restore_their_distinct_mass_and_spin() {
        if !crate::physics::enabled() { return; }
        let world = World::new(19);
        let mut m = Mining::new(false);
        let voxels = [IVec3::ZERO, IVec3::X].map(|cell| Voxel {
            cell, color: Rgb::GRAY, pinned: false,
        });
        let edge = voxel_size() as f32;
        for media in [Some(vec![Material::Stone, Material::Wood].into_boxed_slice()), None] {
            m.fractures.push(Loose::from_cells(voxels.to_vec(), media, DVec3::Y * 800.,
                Quat::IDENTITY, Vec3::X, Vec3::Z, edge));
        }
        let chip = &m.fractures[0];
        assert!((chip.local_center.x / edge - 600. / 3250.).abs() < 1e-6);
        assert_eq!(chip.body.shape.mass, 3250. * edge.powi(3));
        let tool = &m.fractures[1];
        assert_eq!(tool.local_center.x, edge / 2.);
        assert_eq!(tool.body.shape.mass, 2. * VOXEL_MASS * (edge / EDGE).powi(3));
        let bytes = encode(&world, &m, &mut Interactions::default()).unwrap();
        let (_, restored, _) = load(World::new(19), false, vec![], Some(&bytes)).unwrap();
        assert_eq!(restored.fractures.len(), 2);
        for (a, b) in m.fractures.iter().zip(&restored.fractures) {
            assert_eq!(a.materials, b.materials);
            assert_eq!(a.body.shape.mass, b.body.shape.mass);
            assert_eq!(a.local_center, b.local_center);
            assert_eq!(a.body.shape.inverse_inertia, b.body.shape.inverse_inertia);
            assert_eq!(a.body.velocity, b.body.velocity);
            assert_eq!(a.body.angular, b.body.angular);
        }
    }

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
        let dry = Cell { x: 503, ..c };
        let covered = Cell { x: 504, ..c };
        world.set_fluid_occupancy([(Cell { x: 502, ..c }, true), (dry, true), (covered, true)]);
        world.set_fluid_occupancy([(dry, false)]);
        world.set_batch([(covered, Material::Stone)]);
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
        let mut mount = base.clone();
        mount.set_fluid_occupancy([(Cell { x: 505, ..c }, true)]);
        let (mut next, mut restored, mut wet) = load(mount, false, vec![], Some(&save)).unwrap();
        assert!(world.changed_override_cells(&next).is_empty());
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
    fn generated_reach_is_selected_at_creation_and_resumes_without_coordinates() {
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
        let base = World::from_fbm_terrain(terrain);
        let lip = DVec3::new(1845.53, 158.65, 3651.22);
        let spawn = lip + DVec3::new(450., 200., 300.);
        let anchors = WaterVoxels::survey_anchors(&base, spawn, 1).unwrap();
        assert_eq!(anchors.len(), 1);
        assert!(anchors[0].distance(lip) < 1.);
        let (world, m, mut w) = load(base.clone(), true, anchors.clone(), None).unwrap();
        w.rubble.selected = anchors.clone();
        for _ in 0..120 {
            flow(&world, &m, &mut w, lip + DVec3::Y * 6000., 1. / 30.);
        }
        assert!(w.voxels.counts()[0] > 0);
        let bytes = encode(&world, &m, &mut w).unwrap();
        let (restored, n, mut v) = load(base, true, Vec::new(), Some(&bytes)).unwrap();
        assert_eq!(v.rubble.selected, anchors);
        for _ in 0..10 {
            flow(&world, &m, &mut w, spawn, 1. / 30.);
            flow(&restored, &n, &mut v, lip, 1. / 30.);
        }
        assert_eq!(
            fingerprint(&encode(&world, &m, &mut w).unwrap()),
            fingerprint(&encode(&restored, &n, &mut v).unwrap())
        );
    }

    #[test]
    #[ignore = "seed 19 entire inlet dam, drain, distant restart and breach"]
    fn river_dam_stops_supply_and_reopens_at_a_distant_camera() {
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
        let base = World::from_fbm_terrain(terrain);
        let lip = DVec3::new(1850.48, 151.05, 3660.75);
        let far = lip + DVec3::X * 5999.;
        let (mut world, m, mut w) = load(base.clone(), true, vec![lip], None).unwrap();
        let check = |w: &Interactions| {
            let [imports, upper, film, pool, export, _, initial, back] = w.voxels.spillway_counts();
            assert_eq!(
                imports + initial + back,
                upper + film + pool + export + w.voxels.counts()[1]
            );
        };
        for _ in 0..120 {
            flow(&world, &m, &mut w, far, 1. / 30.);
            check(&w);
        }
        let before = w.voxels.upstream_faces();
        let mut gate = std::collections::BTreeMap::new();
        for &(p, head, _) in &before {
            // Close the full receiving column, including deep unsupported
            // steps where the surveyed sill is above the bed.
            let bottom = world.column(p.x, p.z).ground_height_cells();
            for y in bottom..head + 1 {
                let c = Cell { y, ..p };
                gate.insert(c, world.material_without_fluid(c));
            }
        }
        let airborne = w.voxels.counts()[1];
        assert!(airborne > 0);
        world.set_batch(gate.keys().map(|&c| (c, Material::Stone)));
        flow(&world, &m, &mut w, far, 0.);
        let closed = w.voxels.upstream_faces();
        eprintln!(
            "{} gate cells, {} open faces -> {}, {airborne} airborne",
            gate.len(),
            before.len(),
            closed.len()
        );
        assert!(closed.is_empty());
        let incoming = w.voxels.spillway_counts()[0];
        let bytes = encode(&world, &m, &mut w).unwrap();
        let (mut other, n, mut v) = load(base, true, vec![lip], Some(&bytes)).unwrap();
        for _ in 0..240 {
            flow(&world, &m, &mut w, far, 1. / 30.);
            flow(&other, &n, &mut v, lip, 1. / 30.);
            assert_eq!(w.voxels.spillway_counts()[0], incoming);
            check(&w);
            check(&v);
        }
        eprintln!(
            "after 8 seconds {:?}, ledger {:?}",
            w.voxels.counts(),
            w.voxels.spillway_counts()
        );
        assert!(w.voxels.counts()[1] < airborne);
        assert!(encode(&world, &m, &mut w).unwrap() == encode(&other, &n, &mut v).unwrap());
        world.set_batch(gate.iter().map(|(&c, &material)| (c, material)));
        other.set_batch(gate.into_iter());
        for _ in 0..90 {
            flow(&world, &m, &mut w, far, 1. / 30.);
            flow(&other, &n, &mut v, lip, 1. / 30.);
            check(&w);
        }
        assert_eq!(w.voxels.upstream_faces(), before);
        assert!(w.voxels.spillway_counts()[0] > incoming);
        assert!(w.voxels.counts()[1] > 0);
        assert!(encode(&world, &m, &mut w).unwrap() == encode(&other, &n, &mut v).unwrap());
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
        if radius == 40 {
            // Aim down the air slot at the lower end of the temporary
            // support, using the exact same operation as the live X key.
            let camera = Camera {
                position: center(prop[0]) - DVec3::Z * 0.5,
                yaw: 0.,
                pitch: 0.,
                ..Camera::fixture()
            };
            assert_eq!(m.quarry_cut(&mut world, camera, false), 2);
            assert!(prop.iter().all(|&p| world.material_without_fluid(p) == Material::Air));
        } else {
            world.set_batch(prop.map(|p| (p, Material::Air)));
            m.support.request(&world, prop.to_vec(), Vec3::ZERO);
        }
        m.finish_pending(&mut world).unwrap();
        assert_eq!(m.detached.len(), 1);
        let initial = m.detached[0].world_pose().0.y;
        eprintln!(
            "{} native cells released, support/preparation {:?} ms",
            m.detached[0].native_cells(),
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
