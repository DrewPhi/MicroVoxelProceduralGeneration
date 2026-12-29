use frontier_world::{Cell, Material, World};
use glam::{DVec3, IVec3};

pub(super) const SKY: DVec3 = DVec3::new(0.33, 0.54, 0.85);

// Normal order -X, +X, +Y, -Z, +Z. The downward camera never sees -Y.
pub(super) const NORMAL: [IVec3; 5] = [IVec3::NEG_X, IVec3::X, IVec3::Y, IVec3::NEG_Z, IVec3::Z];

pub(super) struct Run {
    pub lo: i32,
    pub top: i32,
    pub lit: u32,
}

pub(super) struct Scene {
    pub side: i32,
    pub height: i32,
    pub accelerated: bool,
    pub palette: Vec<[DVec3; 5]>,
    offsets: Vec<usize>,
    runs: Vec<Run>,
}

impl Scene {
    pub fn column(&self, x: i32, z: i32) -> &[Run] {
        let i = (z * self.side + x) as usize;
        &self.runs[self.offsets[i]..self.offsets[i + 1]]
    }

    pub fn bytes(&self) -> usize {
        self.palette.capacity() * std::mem::size_of::<[DVec3; 5]>()
            + self.runs.capacity() * std::mem::size_of::<Run>()
            + self.offsets.capacity() * std::mem::size_of::<usize>()
    }

    pub fn build(src: &Volume, sun: Option<DVec3>, merge: bool) -> Self {
        let mut runs: Vec<Run> = Vec::new();
        let mut offsets = Vec::with_capacity((src.side * src.side + 1) as usize);
        let mut palette = Vec::new();
        let mut indices = std::collections::HashMap::new();
        for z in 0..src.side {
            for x in 0..src.side {
                offsets.push(runs.len());
                let first = runs.len();
                for y in (0..src.height).rev() {
                    let p = IVec3::new(x, y, z);
                    if let Some(c) = src.get(p) {
                        // Only the first of consecutive opaque cells can be seen
                        // through a given face. Evaluate exposure against the entire
                        // input, never an already-culled neighbourhood. A ray from
                        // above cannot enter through -Y. Grazing ties have zero area.
                        if merge && NORMAL.iter().all(|n| src.get(p + *n).is_some()) {
                            // Keep solid interiors opaque. Removing them entirely
                            // makes a rounded grid-edge fragment propagate through
                            // an artificial cavity. There is always a run above,
                            // and no possible view of the new interior side faces.
                            let above = runs.last_mut().unwrap();
                            debug_assert_eq!(above.lo, y + 1);
                            above.lo = y;
                            continue;
                        }
                        let light = NORMAL.map(|n| src.shade(p, n, c, sun));
                        let key = light.map(|v| v.to_array().map(f64::to_bits));
                        let lit = *indices.entry(key).or_insert_with(|| {
                            palette.push(light);
                            (palette.len() - 1) as u32
                        });
                        if merge && runs.len() > first {
                            let above = runs.last_mut().unwrap();
                            if above.lo == y + 1 && above.lit == lit {
                                above.lo = y;
                                continue;
                            }
                        }
                        runs.push(Run {
                            lo: y,
                            top: y + 1,
                            lit,
                        });
                    }
                }
            }
        }
        offsets.push(runs.len());
        runs.shrink_to_fit();
        palette.shrink_to_fit();
        Self {
            palette,
            side: src.side,
            height: src.height,
            offsets,
            runs,
            accelerated: merge,
        }
    }
}

pub(super) struct Volume {
    pub side: i32,
    pub height: i32,
    cells: Vec<Option<DVec3>>,
}

impl Volume {
    pub fn new(side: i32, height: i32, source: impl Fn(IVec3) -> Option<DVec3> + Sync) -> Self {
        let mut cells = vec![None; (side * side * height) as usize];
        std::thread::scope(|scope| {
            for (k, chunk) in cells.chunks_mut((side * height * 8) as usize).enumerate() {
                let source = &source;
                scope.spawn(move || {
                    for (j, c) in chunk.iter_mut().enumerate() {
                        let i = j as i32;
                        *c = source(IVec3::new(
                            i / height % side,
                            i % height,
                            k as i32 * 8 + i / height / side,
                        ));
                    }
                });
            }
        });
        Self {
            side,
            height,
            cells,
        }
    }

    // The fixed meadow starts as a pristine Earth world entirely above sea
    // level. Bulk-sample the native 8³ rock masks and only ask the common
    // plant provider about non-rock cells. Edited/graded scenes use world().
    pub fn meadow(seed: u64, origin: IVec3, side: i32, height: i32) -> Self {
        assert!(origin.y >= 0);
        let world = frontier_habitat::world(seed);
        let stone = DVec3::from(Material::Stone.color().map(f64::from)).powf(2.2);
        let mut cells = vec![None; (side * side * height) as usize];
        // Alignment is world-relative even when the captured region is not.
        let lower = origin & IVec3::splat(!7);
        let upper = origin + IVec3::new(side, height, side);
        std::thread::scope(|scope| {
            let mut rest = cells.as_mut_slice();
            for z in (lower.z..upper.z).step_by(8) {
                let z0 = z.max(origin.z);
                let z1 = (z + 8).min(upper.z);
                let (rows, r) = rest.split_at_mut(((z1 - z0) * side * height) as usize);
                rest = r;
                let world = &world;
                scope.spawn(move || {
                    for x in (lower.x..upper.x).step_by(8) {
                        for y in (lower.y..upper.y).step_by(8) {
                            let bits = frontier_world::highlands::rock_page(
                                seed,
                                Cell {
                                    x: x as i64,
                                    y: y as i64,
                                    z: z as i64,
                                },
                            )
                            .expect("bounded Earth study must fit native pages");
                            for k in z0..z1 {
                                for i in x.max(origin.x)..(x + 8).min(upper.x) {
                                    for j in y.max(origin.y)..(y + 8).min(upper.y) {
                                        let m = &mut rows[(((k - z0) * side + i - origin.x)
                                            * height
                                            + j
                                            - origin.y)
                                            as usize];
                                        if bits[(k - z) as usize] & (1 << ((i - x) + 8 * (j - y)))
                                            != 0
                                        {
                                            *m = Some(stone);
                                        } else if let Some(v) = world.vegetation_voxel(Cell {
                                            x: i as i64,
                                            y: j as i64,
                                            z: k as i64,
                                        }) {
                                            *m =
                                                Some(DVec3::from(v.color.map(f64::from)).powf(2.2));
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
            }
        });
        Self {
            cells,
            side,
            height,
        }
    }

    pub fn same_cells(&self, b: &Self) -> bool {
        self.cells == b.cells && self.side == b.side && self.height == b.height
    }

    pub fn world(world: &World, origin: IVec3, side: i32, height: i32) -> Self {
        Self::new(side, height, |p| {
            let v = origin + p;
            let cell = Cell {
                x: v.x as i64,
                y: v.y as i64,
                z: v.z as i64,
            };
            let m = world.material(cell);
            if m == Material::Air {
                return None;
            }
            let c = if matches!(m, Material::Flower | Material::Wood | Material::Leaf) {
                world
                    .vegetation_voxel(cell)
                    .map_or_else(|| m.color(), |v| v.color)
            } else {
                m.color()
            };
            Some(DVec3::from(c.map(f64::from)).powf(2.2))
        })
    }

    pub fn get(&self, p: IVec3) -> Option<DVec3> {
        if p.min_element() < 0 || p.x >= self.side || p.z >= self.side || p.y >= self.height {
            return None;
        }
        self.cells[((p.z * self.side + p.x) * self.height + p.y) as usize]
    }

    // Fixed per-face radiance for the visibility experiment. A centre
    // shadow ray sees every other solid inside the same source volume.
    pub fn shade(&self, p: IVec3, n: IVec3, c: DVec3, sun: Option<DVec3>) -> DVec3 {
        let Some(s) = sun else {
            return c;
        };
        let cosine = s.dot(n.as_dvec3());
        let direct = if cosine > 0.
            && self
                .walk(p.as_dvec3() + DVec3::splat(0.5) + 0.5 * n.as_dvec3(), s)
                .is_none()
        {
            cosine
        } else {
            0.
        };
        c * (0.32 + 0.16 * n.y as f64 + 1.22 * direct)
    }

    // Independent point reference. Walk individual cells without consulting runs.
    pub fn walk(&self, origin: DVec3, d: DVec3) -> Option<(IVec3, IVec3, DVec3)> {
        let t = if origin.y > self.height as f64 {
            (self.height as f64 - origin.y) / d.y
        } else {
            0.
        };
        let at = origin + d * t;
        let mut p = at.floor().as_ivec3();
        let step = d.signum().as_ivec3();
        for i in 0..3 {
            if at[i] == p[i] as f64 && d[i] < 0. {
                p[i] -= 1;
            }
        }
        let mut face = IVec3::Y;
        if t > 0. {
            p.y = self.height - 1;
        }
        while p.min_element() >= 0 && p.x < self.side && p.z < self.side && p.y < self.height {
            if let Some(c) = self.get(p) {
                return Some((p, face, c));
            }
            let mut next = f64::INFINITY;
            let mut axis = 0;
            for i in 0..3 {
                if d[i] == 0. {
                    continue;
                }
                let t = (f64::from(p[i] + i32::from(d[i] > 0.)) - origin[i]) / d[i];
                if t < next {
                    next = t;
                    axis = i;
                }
            }
            p[axis] += step[axis];
            face = IVec3::ZERO;
            face[axis] = -step[axis];
        }
        None
    }
}
