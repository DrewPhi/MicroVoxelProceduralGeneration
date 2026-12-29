//! Capture placed solids only. Retain a canonical native Blueprint and a
//! disjoint cover of the same cells for the ghost and actor-clearance tests.
use super::*;

#[derive(Clone, Copy)]
struct Part {
    bounds: Bounds,
    material: Material,
    exposed: u8,
}

fn xyz(c: Cell) -> [i64; 3] {
    [c.x, c.y, c.z]
}

fn translate(c: Cell, origin: Cell) -> Cell {
    Cell {
        x: c.x + origin.x,
        y: c.y + origin.y,
        z: c.z + origin.z,
    }
}

fn relative(c: Cell, pivot: Cell) -> Cell {
    Cell {
        x: c.x - pivot.x,
        y: c.y - pivot.y,
        z: c.z - pivot.z,
    }
}

impl Bounds {
    fn translated(self, origin: Cell) -> Self {
        Self {
            min: translate(self.min, origin),
            max: translate(self.max, origin),
        }
    }

    fn turned(self, rotation: QuarterTurn) -> Self {
        // Local coordinates are bounded by the 16,384-cell selection.
        let turn = |c| rotation.transform(c, Cell::default()).unwrap();
        Self::between(turn(self.min), turn(self.max))
    }
}

impl Part {
    fn merge(parts: &mut Vec<Self>, axis: usize) {
        let a = (axis + 1) % 3;
        let b = (axis + 2) % 3;
        let key = |p: &Part| {
            let lo = xyz(p.bounds.min);
            let hi = xyz(p.bounds.max);
            (p.material as u8, lo[a], hi[a], lo[b], hi[b])
        };
        parts.sort_unstable_by_key(|p| (key(p), xyz(p.bounds.min)[axis]));
        parts.dedup_by(|next, previous| {
            if key(next) != key(previous)
                || xyz(previous.bounds.max)[axis] + 1 != xyz(next.bounds.min)[axis]
            {
                return false;
            }
            previous.bounds.max = next.bounds.max;
            true
        });
    }
}

pub(super) struct Stamp {
    pub blueprint: Blueprint,
    pub turn: QuarterTurn,
    bounds: Bounds,
    parts: Vec<Part>,
    // Collision and residency do not depend on pigment. A mosaic may
    // have 16,384 distinct faces yet just one filled volume.
    coverage: Option<Vec<Part>>,
    // Zero is a hole. An occupied cell names its one-based merged
    // collision volume, even across materials. Bounded to 32 KiB.
    owners: Vec<u16>,
    contacts: [Cell; 6],
}

impl Stamp {
    pub(super) fn capture(
        world: &World,
        bounds: Bounds,
        pivot: Cell,
    ) -> Result<Blueprint, ConstructionError> {
        Blueprint::new(
            bounds
                .cells()
                .filter(|&c| world.is_constructed_solid(c))
                .map(|c| (relative(c, pivot), world.material_without_fluid(c)))
                .collect(),
        )
    }

    pub(super) fn new(blueprint: Blueprint) -> Self {
        let bounds = Self::extents(&blueprint);
        let mut parts = Vec::with_capacity(blueprint.voxels().len());
        for &(c, material) in blueprint.voxels() {
            parts.push(Part {
                bounds: Bounds::between(c, c),
                material,
                exposed: 0,
            });
        }
        for axis in [2, 1, 0] {
            Part::merge(&mut parts, axis);
        }
        parts.shrink_to_fit();
        let coverage = if parts.windows(2).any(|p| p[0].material != p[1].material) {
            let mut union = parts.clone();
            for p in &mut union {
                p.material = Material::Stone;
            }
            for axis in [2, 1, 0] {
                Part::merge(&mut union, axis);
            }
            union.shrink_to_fit();
            (union.len() < parts.len()).then_some(union)
        } else {
            None
        };
        let mut stamp = Self {
            blueprint,
            turn: QuarterTurn::Zero,
            parts,
            bounds,
            coverage,
            owners: vec![0; bounds.count() as usize],
            contacts: [Cell::default(); 6],
        };
        stamp.index();
        stamp
    }

    fn volumes(&self) -> &[Part] {
        self.coverage.as_deref().unwrap_or(&self.parts)
    }

    fn index(&mut self) {
        self.contacts = DIRECTIONS.map(|normal| self.contact(normal));
        const _: () = assert!(CELL_LIMIT <= u16::MAX as u64);
        self.owners.fill(0);
        let span = IVec3::from_array(self.bounds.dimensions().map(|v| v as i32));
        let min = self.bounds.min;
        let linear = |p: IVec3| (p.x + span.x * (p.y + span.y * p.z)) as usize;
        let grid = |cell: Cell| IVec3::from_array(xyz(relative(cell, min)).map(|v| v as i32));
        let parts = self.coverage.as_deref().unwrap_or(&self.parts);
        for (id, part) in parts.iter().enumerate() {
            for cell in part.bounds.cells() {
                self.owners[linear(grid(cell))] = (id + 1) as u16;
            }
        }
        // Store which faces are exposed once per orientation. Away from
        // the outer skin, even a full checkerboard emits no UI geometry.
        for part in &mut self.parts {
            part.exposed = 0;
            for c in part.bounds.cells() {
                let p = grid(c);
                for (i, n) in DIRECTIONS.iter().enumerate() {
                    if part.exposed & (1 << i) != 0 {
                        continue;
                    }
                    let q = p + *n;
                    let visible = if q.min_element() < 0 || q.cmpge(span).any() {
                        true
                    } else {
                        let k = linear(q);
                        self.owners[k] == 0
                    };
                    if visible {
                        part.exposed |= 1 << i;
                    }
                }
            }
        }
    }

    fn extents(blueprint: &Blueprint) -> Bounds {
        let mut bounds = Bounds::between(blueprint.voxels()[0].0, blueprint.voxels()[0].0);
        for &(c, _) in blueprint.voxels() {
            bounds.min = Bounds::between(bounds.min, c).min;
            bounds.max = Bounds::between(bounds.max, c).max;
        }
        bounds
    }

    pub(super) fn decode(bytes: &[u8]) -> Result<Self, ConstructionError> {
        let mut blueprint = Blueprint::decode(bytes)?;
        let bounds = Self::extents(&blueprint);
        let diameter = (2. * REACH / voxel_size()).ceil() as u64 + 2;
        if bounds.count() > CELL_LIMIT || bounds.dimensions().into_iter().any(|n| n > diameter) {
            return Err(ConstructionError::TooManyCells);
        }
        // Local captures have a solid pivot at zero. An imported asset
        // may use a remote origin. Rebase before any narrow arithmetic.
        if !blueprint.voxels().iter().any(|&(c, _)| c == Cell::default()) {
            let pivot = blueprint.voxels()[0].0;
            blueprint = Blueprint::new(
                blueprint
                    .voxels()
                    .iter()
                    .map(|&(c, m)| (relative(c, pivot), m))
                    .collect(),
            )?;
        }
        Ok(Self::new(blueprint))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>, ConstructionError> {
        // Save the orientation being shown. On recall this is the new 0°.
        if self.turn == QuarterTurn::Zero {
            return Ok(self.blueprint.encode());
        }
        let cells = self
            .blueprint
            .voxels()
            .iter()
            .map(|&(c, m)| Ok((self.turn.transform(c, Cell::default())?, m)))
            .collect::<Result<Vec<_>, ConstructionError>>()?;
        Ok(Blueprint::new(cells)?.encode())
    }

    pub(super) fn rotate(&mut self, forward: bool) {
        use QuarterTurn::*;
        let step = if forward { One } else { Three };
        self.turn = match (self.turn, forward) {
            (Zero, true) | (Two, false) => One,
            (One, true) | (Three, false) => Two,
            (Two, true) | (Zero, false) => Three,
            (Three, true) | (One, false) => Zero,
        };
        self.bounds = self.bounds.turned(step);
        for part in self.parts.iter_mut().chain(self.coverage.iter_mut().flatten()) {
            part.bounds = part.bounds.turned(step);
        }
        self.index();
    }

    fn contact(&self, n: IVec3) -> Cell {
        // Put an actual occupied cell on the target, even under an arch.
        // Choose the extreme layer facing the support, breaking ties by
        // distance to the originally picked cell, then in native order.
        let closest = |a: i64, b: i64, n: i32| match n {
            1 => a,
            -1 => b,
            _ => 0i64.clamp(a, b),
        };
        self.volumes()
            .iter()
            .map(|p| {
                let Bounds { min, max } = p.bounds;
                Cell {
                    x: closest(min.x, max.x, n.x),
                    y: closest(min.y, max.y, n.y),
                    z: closest(min.z, max.z, n.z),
                }
            })
            .min_by_key(|c| {
                let dot = c.x * i64::from(n.x) + c.y * i64::from(n.y) + c.z * i64::from(n.z);
                (dot, c.x * c.x + c.y * c.y + c.z * c.z, *c)
            })
            .unwrap()
    }

    pub(super) fn place(&self, anchor: Anchor) -> Placement<'_> {
        let contact = self.contacts[DIRECTIONS.iter().position(|&n| n == anchor.normal).unwrap()];
        Placement {
            stamp: self,
            origin: relative(anchor.first, contact),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Placement<'a> {
    pub stamp: &'a Stamp,
    pub origin: Cell,
}

impl<'a> Placement<'a> {
    pub(super) fn bounds(self) -> Bounds {
        self.stamp.bounds.translated(self.origin)
    }

    pub(super) fn parts(self) -> impl Iterator<Item = (Bounds, Material, u8)> + 'a {
        self.stamp
            .parts
            .iter()
            .filter(|p| p.exposed != 0)
            .map(move |p| (p.bounds.translated(self.origin), p.material, p.exposed))
    }

    pub(super) fn volumes(self) -> impl ExactSizeIterator<Item = Bounds> + 'a {
        self.stamp
            .volumes()
            .iter()
            .map(move |p| p.bounds.translated(self.origin))
    }

    // A small body in a hole must not scan thousands of disjoint
    // volumes. Each potential collision includes a native stamp cell
    // within one half-diagonal of the body's enclosing sphere. Pad by
    // a full cell, then run the original exact test on each touched
    // volume once, at the low corner of its intersection with the query.
    pub(super) fn any_near(
        self, body: &FallingBody, mut test: impl FnMut(Bounds) -> bool,
    ) -> bool {
        let parts = self.stamp.volumes();
        if parts.len() <= 32 {
            return self.volumes().any(test);
        }
        let edge = voxel_size();
        let p = (body.world_pose().0 - center(self.bounds().min)) / edge;
        let r = f64::from(body.contact_radius()) / edge + 1.;
        let span = IVec3::from_array(self.stamp.bounds.dimensions().map(|n| n as i32));
        let lo = (p - r).ceil().as_ivec3().max(IVec3::ZERO);
        let hi = (p + r).floor().as_ivec3().min(span - IVec3::ONE);
        if lo.cmpgt(hi).any() {
            return false;
        }
        if (hi - lo + IVec3::ONE).element_product() as usize >= parts.len() {
            return self.volumes().any(test);
        }
        let first = self.stamp.bounds.min;
        for z in lo.z..=hi.z {
            for y in lo.y..=hi.y {
                let row = span.x * (y + span.y * z);
                for x in lo.x..=hi.x {
                    let id = self.stamp.owners[(row + x) as usize];
                    if id == 0 { continue; }
                    let part = parts[id as usize - 1].bounds;
                    if (x == lo.x || part.min.x == first.x + i64::from(x))
                        && (y == lo.y || part.min.y == first.y + i64::from(y))
                        && (z == lo.z || part.min.z == first.z + i64::from(z))
                        && test(part.translated(self.origin))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    // For a fragmented stamp, visit each chip or articulated cell once,
    // clipping its exact OBB query against the occupied stamp cells.
    pub(super) fn overlaps_group(
        self,
        pose: destruction::Pose,
        size: Vec3,
        mut points: impl Iterator<Item = Vec3>,
    ) -> bool {
        let edge = voxel_size() as f32;
        let bounds = self.bounds();
        let span = IVec3::from_array(bounds.dimensions().map(|n| n as i32));
        let origin = (pose.center - center(bounds.min)).as_vec3();
        let half = (Mat3::from_quat(pose.orientation).abs() * size + Vec3::splat(edge)) * 0.5 + 0.00001;
        let sat = sweep::BoxSweep::new(pose.orientation, size, edge, 0.);
        points.any(|local| {
            let p = origin + pose.orientation * local;
            let lo = ((p - half) / edge).ceil().as_ivec3().max(IVec3::ZERO);
            let hi = ((p + half) / edge).floor().as_ivec3().min(span - IVec3::ONE);
            for z in lo.z..=hi.z {
                for y in lo.y..=hi.y {
                    let start = span.x * (y + span.y * z);
                    for x in lo.x..=hi.x {
                        let k = (start + x) as usize;
                        if self.stamp.owners[k] == 0 {
                            continue;
                        }
                        let delta = p - IVec3::new(x, y, z).as_vec3() * edge;
                        if sat.entry(delta, delta).is_some() {
                            return true;
                        }
                    }
                }
            }
            false
        })
    }
}
