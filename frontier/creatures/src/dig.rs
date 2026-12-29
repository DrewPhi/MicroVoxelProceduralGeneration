//! Cell-scale digging. A tool consumes work only at a currently reachable,
//! exposed cell, then uses World::excavate_batch to publish the edit.
//! No clearance mask or proxy terrain ever participates in collision.
use super::{meerkat, Animal, Cell, Drive, Material, Rig, Terrain, World, TICK, V};
use frontier_world::raycast;
mod path;
pub use path::{BentBurrow, TunnelPath};

// Shared rest envelope for straight galleries and waypoint routes.
struct Fit {
    half_width: i64,
    height: i64,
    nose: f64,
    rear: f64,
    fore: [usize; 2],
}
impl Fit {
    fn new(rig: &Rig) -> Result<Self, &'static str> {
        let pitch = rig.pitch;
        let rest = Animal::new(rig.clone(), V::Y * rig.clearance)?;
        let mut bounds = V::ZERO;
        let mut rear = 0_f64;
        // Project every posed cube, including rotated shins, ears and muzzle.
        for (part, p) in rig.parts().zip(rest.poses()) {
            let extent = V::AXES
                .into_iter()
                .map(|a| (p.orientation * a).abs())
                .sum::<V>()
                * (pitch * 0.5);
            for b in &part.cells {
                let mut pt = p.point(b.center);
                pt.z = pt.z.abs();
                rear = rear.max(extent.x - pt.x);
                bounds = bounds.max(pt + extent);
            }
        }
        let half_width = (bounds.z / pitch + 0.35).ceil() as i64;
        let height = (bounds.y / pitch + 0.55).ceil() as i64;
        let nose = bounds.x + 0.2 * pitch;
        if half_width > 64 || height > 128 {
            return Err("unsupported tunnel envelope");
        }
        let front = |side: f64| {
            rig.limbs
                .iter()
                .enumerate()
                .filter(|(_, l)| l.socket.z * side > 0.)
                .max_by(|(_, a), (_, b)| a.socket.x.total_cmp(&b.socket.x))
                .map(|(i, _)| i)
                .ok_or("expected left and right paw sockets")
        };
        let fore = [front(1.)?, front(-1.)?];
        Ok(Self {
            half_width,
            height,
            nose,
            rear,
            fore,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dig {
    /// The target changed, or does not need excavation.
    Empty,
    /// The claw has no purchase on the ground or the rig has fallen.
    Unbraced,
    /// The face is outside the tool's radius.
    TooFar,
    /// The line of action would pass through another occupied cell.
    Occluded(Cell),
    /// The active tool cannot break this material.
    Hard(Material),
    /// One tick of work, as a fraction of the total cost.
    Working(f64),
    /// Only returned once the authoritative terrain has changed.
    Removed(Cell, Material),
}

/// A short-reach soil tool. Work is priced in equivalent cubic metres
/// of loose sand. The caller can use the removed material for inventory,
/// particle or spoil models. No rigid debris or collapse is implied.
pub struct Excavator {
    radius: f64,
    volume_per_tick: f64,
    progress: Option<(Cell, Material, u64, f64)>,
    sand_depth: Option<u8>,
}

impl Excavator {
    /// Radius in metres from the actual paw to the contacted face.
    /// Rate is cubic metres of loose sand per second, one cell per tick
    /// at most. Work never accrues for idle time.
    pub fn new(radius: f64, sand_per_second: f64) -> Result<Self, &'static str> {
        if !radius.is_finite()
            || !(radius > 0.)
            || !sand_per_second.is_finite()
            || !(sand_per_second > 0.)
        {
            return Err("expected positive finite reach and work rate");
        }
        Ok(Self {
            radius,
            volume_per_tick: sand_per_second * TICK,
            progress: None,
            sand_depth: None,
        })
    }

    /// For a host-designated dune only. The native Earth source labels
    /// every solid as Stone, including sand. Price the top layer as loose
    /// sand, measured from the original column, never the moving face.
    /// Refuse authored cells, runway grades, plants and deeper material.
    pub fn on_earth_dune(mut self, depth_cells: u8) -> Self {
        self.sand_depth = Some(depth_cells);
        self
    }

    fn resistance_at(&self, world: &World, c: Cell, m: Material) -> Option<f64> {
        let Some(depth) = self.sand_depth else {
            return Self::resistance(m);
        };
        if depth == 0
            || m != Material::Stone
            || world.has_cell_override(c)
            || !world.is_highlands()
            || !frontier_world::volume_fbm::earth::enabled()
            || world.fbm_terrain()?.dirt_runway().is_some()
            || frontier_world::highlands::material(world.seed(), c) != Material::Stone
        {
            return None;
        }
        let top = world.column(c.x, c.z).ground_height_cells();
        (c.y < top && c.y >= top - i64::from(depth)).then_some(1.)
    }

    fn resistance(material: Material) -> Option<f64> {
        match material {
            Material::Snow => Some(0.6),
            Material::Sand => Some(1.),
            Material::Soil => Some(1.8),
            Material::Grass => Some(2.2),
            _ => None,
        }
    }

    /// One tick of work by a braced animal on a world-space aim point.
    /// Aim a little inside the intended voxel. A nearer obstruction never
    /// receives work intended for another cell. Partial work is discarded
    /// on retargeting, occlusion or a world revision change.
    pub fn rake(&mut self, world: &mut World, animal: &Animal, limb: usize, aim: V) -> Dig {
        match self.stroke(world, animal, limb, aim) {
            Err(outcome) => outcome,
            Ok((target, material)) => {
                if world.excavate_batch([target]).is_empty() {
                    Dig::Empty
                } else {
                    Dig::Removed(target, material)
                }
            }
        }
    }

    /// Complete a work stroke without changing the world. A host that
    /// checkpoints a group before committing edits can publish the returned
    /// cell after staging the record. Commit only on the same snapshot.
    pub fn stroke(
        &mut self,
        world: &World,
        animal: &Animal,
        limb: usize,
        aim: V,
    ) -> Result<(Cell, Material), Dig> {
        let previous = self.progress.take();
        let Some(paw) = animal.feet().get(limb) else {
            return Err(Dig::Unbraced);
        };
        if paw.strength() == 0.
            || animal.recovering()
            || !animal
                .feet()
                .iter()
                .enumerate()
                .any(|(i, f)| i != limb && f.load > 0. && f.grounded)
        {
            return Err(Dig::Unbraced);
        }
        let grid = world.grid();
        let Some(target) = grid.checked_cell(aim.to_array()) else {
            return Err(Dig::TooFar);
        };
        let direction = aim - paw.at;
        if !direction.is_finite() || direction.length() > self.radius + grid.size_m() * 3_f64.sqrt()
        {
            return Err(Dig::TooFar);
        }
        let material = world.material(target);
        if material == Material::Air {
            return Err(Dig::Empty);
        }
        let Some(hit) = raycast(world, paw.at.to_array(), direction.to_array(), self.radius) else {
            return Err(Dig::TooFar);
        };
        if hit.cell != target {
            return Err(Dig::Occluded(hit.cell));
        }
        let Some(strength) = self.resistance_at(world, target, material) else {
            return Err(Dig::Hard(material));
        };
        let cost = grid.size_m().powi(3) * strength;
        let work = self.volume_per_tick * paw.strength()
            + previous
                .filter(|&(c, m, r, _)| c == target && m == material && r == world.revision())
                .map_or(0., |p| p.3);
        if work < cost {
            self.progress = Some((target, material, world.revision(), work));
            return Err(Dig::Working(work / cost));
        }
        Ok((target, material))
    }
}

/// Positive local X points down the tunnel. The centre line follows a
/// horizontal grid edge. The floor is at the origin vertex's Y.
#[derive(Clone, Copy, Debug)]
pub enum Direction {
    PosX,
    NegX,
    PosZ,
    NegZ,
}
impl Direction {
    /// Unit vectors for forward (+X) and lateral (+Z) travel.
    pub fn axes(self) -> (V, V) {
        let face = match self {
            Self::PosX => V::X,
            Self::NegX => -V::X,
            Self::PosZ => V::Z,
            Self::NegZ => -V::Z,
        };
        (face, face.cross(V::Y))
    }
    /// Map a local voxel address to a cell relative to the entrance vertex.
    pub fn offset(self, u: i64, h: i64, w: i64) -> Cell {
        let (x, z) = match self {
            Self::PosX => (u, w),
            Self::NegX => (-u - 1, -w - 1),
            Self::PosZ => (-w - 1, u),
            Self::NegZ => (w, -u - 1),
        };
        Cell { x, y: h, z }
    }
}

/// The actuator command for a straight burrow. Target cells are consumed
/// face by face. Ground motion remains the responsibility of Animal::step.
pub struct Tunnel {
    origin: Cell,
    direction: Direction,
    length: i64,
    speed: f64,
    tool: Excavator,
    pitch: f64,
    half_width: i64,
    height: i64,
    nose: f64,
    fore: [usize; 2],
    face: i64,
    targets: Vec<(Cell, usize)>,
    revision: Option<u64>,
    unsupported: bool,
    brace: bool,
    limbs: usize,
    cue: &'static str,
    finished: bool,
}

impl Tunnel {
    /// The length bounds the excavation in native cells. The approach
    /// and exit must be included. The leader stops one nose length
    /// short of the end to keep its head inside the checked corridor.
    pub fn new(
        rig: &Rig,
        origin: Cell,
        direction: Direction,
        length: i64,
        speed: f64,
        tool: Excavator,
    ) -> Result<Self, &'static str> {
        if !(speed > 0. && speed.is_finite()) || length <= 0 {
            return Err("invalid tunnel length or speed");
        }
        let pitch = rig.pitch;
        let Fit {
            half_width,
            height,
            nose,
            fore,
            ..
        } = Fit::new(rig)?;
        if length as f64 * pitch <= nose
            || [origin.x, origin.y, origin.z]
                .into_iter()
                .any(|v| (v as i128).abs() + length as i128 + 128 >= 1 << 52)
        {
            return Err("unsupported tunnel envelope");
        }
        Ok(Self {
            origin,
            direction,
            length,
            speed,
            tool,
            pitch,
            half_width,
            height,
            nose,
            fore,
            face: 0,
            targets: vec![],
            revision: None,
            unsupported: false,
            brace: false,
            limbs: rig.limbs.len(),
            cue: "Approach",
            finished: false,
        })
    }

    pub fn cue(&self) -> &'static str {
        self.cue
    }
    pub fn finished(&self) -> bool {
        self.finished
    }
    pub fn opening_cells(&self) -> [i64; 2] {
        [self.half_width * 2, self.height]
    }

    /// Keep the body centred even during a reach, and brake before
    /// unloading a planted paw. Useful on long cuts, where repeated
    /// off-axis reaches can walk a lightly loaded torso sideways.
    pub fn with_bracing(mut self) -> Self {
        self.brace = true;
        self
    }

    fn cell(&self, u: i64, h: i64, w: i64) -> Cell {
        let d = self.direction.offset(u, h, w);
        Cell {
            x: self.origin.x + d.x,
            y: self.origin.y + d.y,
            z: self.origin.z + d.z,
        }
    }
    fn scan(&mut self, world: &World, along: f64) {
        // An unrelated edit can fill a formerly empty section. Invalidate
        // the short horizon and pending work on any external revision.
        if self.revision != Some(world.revision()) {
            self.face = (along / self.pitch).floor().max(0.) as i64;
            self.targets.clear();
            self.tool.progress = None;
            self.unsupported = false;
            self.revision = Some(world.revision());
        }
        let horizon =
            along + self.nose + (self.speed * 0.25).min(12. * self.pitch) + 2. * self.pitch;
        while !self.unsupported
            && self.targets.is_empty()
            && self.face < self.length
            && self.face as f64 * self.pitch <= horizon
        {
            if (-self.half_width..self.half_width)
                .any(|w| !world.material(self.cell(self.face, -1, w)).is_blocking())
            {
                self.unsupported = true;
                break;
            }
            // Pop one paw's side at a time, top down. Never remove the
            // floor or a roof cell outside this individual's envelope.
            for i in 0..2 {
                for y in 0..self.height {
                    for d in 0..self.half_width {
                        let c = self.cell(self.face, y, if i == 0 { d } else { -d - 1 });
                        if world.material(c) != Material::Air {
                            self.targets.push((c, self.fore[i]));
                        }
                    }
                }
            }
            if self.targets.is_empty() {
                self.face += 1;
            }
        }
    }

    /// Advance the same fixed step as the locomotion controller. If soil
    /// was removed, return the authoritative cell and its old material.
    pub fn step(&mut self, world: &mut World, a: &mut Animal) -> Option<(Cell, Material)> {
        self.step_with_motion(world, a, |world, a, drive, reach| {
            if let Some((limb, target)) = reach {
                a.step_reaching(world, drive, limb, target)
            } else {
                a.step(world, drive);
                true
            }
        })
    }

    /// Same operation for hosts with a read-through ground cache. The
    /// callback must advance one tick against this snapshot, returning
    /// whether a requested reach was accepted. Its read-only borrow ends
    /// before the tool ray and the native edit, so the next tick always
    /// sees the revision written by this one.
    pub fn step_with_motion(
        &mut self,
        world: &mut World,
        a: &mut Animal,
        motion: impl FnOnce(&World, &mut Animal, Drive, Option<(usize, V)>) -> bool,
    ) -> Option<(Cell, Material)> {
        let s = self.pitch;
        let (fwd, side) = self.direction.axes();
        let heading = (-fwd.z).atan2(fwd.x);
        let offset = a.body().at
            - V::new(
                self.origin.x as f64,
                self.origin.y as f64,
                self.origin.z as f64,
            ) * s;
        let along = offset.dot(fwd);
        let center = fwd - side * (offset.dot(side) / s * 0.32).clamp(-0.55, 0.55);
        let mut drive = Drive {
            heading,
            gaze: center,
            ..Drive::default()
        };
        if s != world.grid().size_m() || s != a.rig().pitch || self.limbs != a.feet().len() {
            self.cue = "Wrong rig or scale";
            motion(world, a, drive, None);
            return None;
        }
        self.scan(world, along);
        let gap = self.face as f64 * s - along - self.nose;
        let lateral = offset.dot(side);
        self.finished = self.face >= self.length && gap <= 0.25 * s && a.velocity().length() < 0.06;
        if self.finished {
            self.cue = "Through";
            motion(world, a, drive, None);
            return None;
        }
        if self.unsupported && gap < 0.30 * s {
            self.cue = "No floor";
            motion(world, a, drive, None);
            return None;
        }
        if let Some(&(c, leg)) = self.targets.last().filter(|_| gap < 0.30 * s) {
            let mat = world.material(c);
            if self.tool.resistance_at(world, c, mat).is_none() {
                self.cue = "Blocked";
                motion(world, a, drive, None);
                return None;
            }
            let point = V::from_array(c.center_m()) - fwd * (0.49 * s);
            if self.brace {
                if lateral.abs() > 0.48 * s || gap < -0.55 * s {
                    self.cue = "Brace";
                    drive.velocity = (fwd * gap - side * lateral).clamp_length_max(0.8 * s) * 4.;
                    motion(world, a, drive, None);
                    return None;
                }
                drive.velocity = -side * (lateral * 3.);
                if a.feet()[leg].grounded
                    && (a.velocity().length() > 0.1 || a.spin().length() > 0.9)
                {
                    self.cue = "Brace";
                    motion(world, a, drive, None);
                    return None;
                }
            }
            drive.gaze = center.lerp((point - a.body().at).normalize_or_zero(), 0.5);
            if !motion(world, a, drive, Some((leg, point))) {
                self.cue = "Brace";
                return None;
            }
            self.cue = "Dig";
            match self.tool.rake(world, a, leg, point) {
                Dig::Removed(cell, material) => {
                    self.targets.pop();
                    if self.targets.is_empty() {
                        self.face += 1;
                    }
                    self.revision = Some(world.revision());
                    return Some((cell, material));
                }
                Dig::Occluded(_) => self.cue = "Occluded",
                Dig::TooFar => self.cue = "Reach",
                Dig::Hard(_) => self.cue = "Blocked",
                Dig::Unbraced => self.cue = "Brace",
                _ => {}
            }
        } else {
            let speed = (gap * if self.brace { 4. } else { 8. }).clamp(0., self.speed);
            drive.velocity = fwd * speed - side * (lateral * 4.).clamp(-0.2, 0.2);
            self.cue = if self.face == self.length {
                "Emerge"
            } else {
                "Advance"
            };
            motion(world, a, drive, None);
        }
        None
    }
}

/// Short lab hill. No pre-cut tunnel. Y < 0 is the separate sand floor.
pub fn bank() -> Vec<(Cell, Material)> {
    let mut cells = vec![];
    for x in 12i64..21 {
        for z in -8i64..8 {
            let height = 11 + (x - 12).min(20 - x) - (z.abs() - 4).max(0);
            for y in 0..height {
                let mat = if y + 1 == height {
                    Material::Grass
                } else if y >= 9 || y == 3 {
                    Material::Soil
                } else {
                    Material::Sand
                };
                cells.push((Cell { x, y, z }, mat));
            }
        }
    }
    cells
}

/// Reproducible, accelerated cutaway study. The tool radius models a
/// loose patch dislodged by a paw, not a single nail touching its centre.
pub struct Burrow {
    pub world: World,
    pub animal: Animal,
    pub bank: Vec<(Cell, Material)>,
    pub removed: Vec<Cell>,
    tunnel: Tunnel,
}
impl Burrow {
    pub fn new(seed: u32) -> Self {
        let rig = meerkat::rig(seed);
        let s = rig.pitch;
        let mut world = World::empty(seed as u64);
        let bank = bank();
        world.set_batch(
            (-28..80)
                .flat_map(|x| (-20..20).map(move |z| (Cell { x, y: -1, z }, Material::Sand)))
                .chain(bank.iter().copied()),
        );
        let tool = Excavator::new(s * 5.5, s.powi(3) / TICK).unwrap();
        let mut tunnel =
            Tunnel::new(&rig, Cell::default(), Direction::PosX, 45, 0.56, tool).unwrap();
        // All ages use the adult rest reach so the younger animals stop
        // with room for the head to tilt while raising a paw.
        tunnel.nose = tunnel.nose.max((7.63 + 0.2) * s);
        let animal = Animal::new(rig.clone(), V::Y * rig.clearance).unwrap();
        Self {
            world,
            animal,
            bank,
            removed: vec![],
            tunnel,
        }
    }
    pub fn step(&mut self) {
        if let Some((cell, _)) = self.tunnel.step(&mut self.world, &mut self.animal) {
            self.removed.push(cell);
        }
    }
    pub fn cue(&self) -> &'static str {
        match self.tunnel.cue() {
            "Advance" | "Brace" | "Reach" | "Occluded" | "Dig" => {
                if self.removed.is_empty() {
                    "Approach"
                } else if self.tunnel.face >= 21 {
                    "Emerge"
                } else {
                    "Dig"
                }
            }
            cue => cue,
        }
    }
    pub fn finished(&self) -> bool {
        self.tunnel.finished()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_limited_by_load_reach_occlusion_material_and_revisions() {
        let mut b = Burrow::new(68);
        let (w, a) = (&mut b.world, &mut b.animal);
        let s = a.rig().pitch;
        let rate = s.powi(3) * 0.5 / TICK;
        assert!(Excavator::new(0., rate).is_err());
        assert!(Excavator::new(s, f64::NAN).is_err());
        let mut tool = Excavator::new(4. * s, rate).unwrap();
        let cell = Cell { x: 5, y: 0, z: 1 };
        let blocker = Cell { x: 4, ..cell };
        let point = V::from_array(cell.center_m());
        w.set(cell, Material::Sand);
        assert_eq!(tool.rake(w, a, 0, point), Dig::Unbraced);
        for _ in 0..48 {
            a.step(w, Drive::default());
        }
        assert_eq!(tool.rake(w, a, 999, point), Dig::Unbraced);
        a.set_leg_strength(0, 0.).unwrap();
        assert_eq!(tool.rake(w, a, 0, point), Dig::Unbraced);
        a.set_leg_strength(0, 1.).unwrap();
        assert_eq!(tool.rake(w, a, 0, V::NAN), Dig::TooFar);
        let mut short = Excavator::new(s, rate).unwrap();
        assert_eq!(short.rake(w, a, 0, point), Dig::TooFar);
        w.set(blocker, Material::Stone);
        assert_eq!(tool.rake(w, a, 0, point), Dig::Occluded(blocker));
        w.set(blocker, Material::Air);
        for hard in [Material::Stone, Material::Wood, Material::Water] {
            w.set(cell, hard);
            assert_eq!(tool.rake(w, a, 0, point), Dig::Hard(hard));
        }
        w.set(cell, Material::Sand);
        let half = tool.rake(w, a, 0, point);
        assert!(matches!(half,Dig::Working(f) if (f-0.5).abs()<1e-8));
        w.set(cell, Material::Air);
        w.set(cell, Material::Sand);
        assert_eq!(tool.rake(w, a, 0, point), half);
        assert_eq!(
            tool.rake(w, a, 0, point),
            Dig::Removed(cell, Material::Sand)
        );
        assert_eq!(tool.rake(w, a, 0, point), Dig::Empty);
        assert_eq!(w.material(cell), Material::Air);
    }

    #[test]
    fn rebuilding_the_face_invalidates_work_and_stops_traversal() {
        let mut b = Burrow::new(68);
        for _ in 0..280 {
            b.step();
            if b.removed.len() == 1 {
                break;
            }
        }
        let cell = b.removed[0];
        b.world.set(cell, Material::Stone);
        for _ in 0..120 {
            b.step();
        }
        assert_eq!(b.cue(), "Blocked");
        assert_eq!(b.world.material(cell), Material::Stone);
        assert_eq!(b.removed.len(), 1);
        assert!(b.animal.body().at.x < 0.75);
    }

    fn through(seed: u32) -> (Vec<Cell>, V) {
        let mut b = Burrow::new(seed);
        let start_rev = b.world.revision();
        let [width, height] = b.tunnel.opening_cells();
        for tick in 0..2880 {
            let n = b.removed.len();
            b.step();
            assert!(b.removed.len() - n <= 1);
            assert_eq!(b.world.revision(), start_rev + b.removed.len() as u64);
            assert!((b.animal.body().orientation * V::Y).y > 0.90);
            if tick % 8 == 0 {
                let a = &b.animal;
                for (part, p) in a.rig().parts().zip(a.poses()) {
                    for c in &part.cells {
                        let at = p.point(c.center);
                        let cell = Cell::from_meters(at.to_array());
                        if cell.y >= 0 {
                            assert!(
                                !b.world.material(cell).is_blocking(),
                                "seed {seed} tick {tick} {} in {cell:?}",
                                part.name
                            );
                        }
                    }
                }
            }
            if b.finished() {
                break;
            }
        }
        assert!(b.finished() && b.animal.body().at.x > 2.2, "seed {seed}");
        assert_eq!(b.removed.len() as i64, 9 * width * height);
        for &(cell, material) in &b.bank {
            let inside = (-width / 2..width / 2).contains(&cell.z) && cell.y < height;
            assert_eq!(
                b.world.material(cell),
                if inside { Material::Air } else { material }
            );
            assert_eq!(b.world.material(Cell { y: -1, ..cell }), Material::Sand);
        }
        (b.removed, b.animal.body().at)
    }

    #[test]
    fn individuals_excavate_to_fit_and_walk_through_the_actual_edits() {
        let end = through(68);
        assert_eq!(end, through(68));
        for seed in [0, 179, 1, 90, u32::MAX] {
            through(seed);
        }
    }

    #[test]
    fn cardinal_tunnel_addresses_are_grid_aligned_on_both_sides_of_zero() {
        let rig = meerkat::rig(68);
        let o = Cell {
            x: -22,
            y: -6,
            z: 18,
        };
        let base = V::new(o.x as f64, o.y as f64, o.z as f64);
        for d in [
            Direction::PosX,
            Direction::NegX,
            Direction::PosZ,
            Direction::NegZ,
        ] {
            let tool = Excavator::new(4. * rig.pitch, 0.02).unwrap();
            let t = Tunnel::new(&rig, o, d, 50, 0.4, tool).unwrap();
            let (face, side) = d.axes();
            for u in [0, 1, 12, 49] {
                for w in -3..3 {
                    let center =
                        base + face * (u as f64 + 0.5) + side * (w as f64 + 0.5) + V::Y * 4.5;
                    assert_eq!(
                        V::from_array(t.cell(u, 4, w).center_m()),
                        center * rig.pitch
                    );
                }
            }
        }
    }

    #[test]
    fn no_floor_or_missing_forepaw_prevents_tunneling() {
        let mut b = Burrow::new(68);
        b.world.set(Cell { x: 10, y: -1, z: 0 }, Material::Air);
        for _ in 0..200 {
            b.step();
        }
        assert_eq!(b.cue(), "No floor");
        assert!(b.removed.is_empty());
        b.animal.detach_leg(0).unwrap();
        b.step();
        assert_eq!(b.cue(), "Wrong rig or scale");
        assert!(b.removed.is_empty());
    }

    #[test]
    fn reachable_paw_rises_and_replants_after_target_release() {
        let mut b = Burrow::new(68);
        let a = &mut b.animal;
        let s = a.rig().pitch;
        let w = &b.world;
        let drive = Drive::default();
        let rest = a.feet()[0].at;
        let target = rest + V::new(1., 1.5, 0.) * s;
        assert!(!a.step_reaching(w, drive, 0, target));
        for _ in 0..64 {
            a.step(w, drive);
        }
        for _ in 0..22 {
            a.step_reaching(w, drive, 0, target);
        }
        assert!(a.feet()[0].at.y > rest.y + 0.75 * s);
        assert!(a.feet().iter().skip(1).any(|f| f.load > 0.));
        for _ in 0..128 {
            a.step(w, drive);
        }
        assert!(a.feet()[0].grounded);
        assert!(a.feet()[0].load > 0.);
    }
}
