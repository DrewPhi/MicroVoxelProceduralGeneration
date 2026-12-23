//! Reserve each occupied brick at its exact stored dimensions and fill the
//! native GPU words in place. Sparse structures retain sparse address storage.
use super::*;

struct BrickBounds {
    key: IVec3,
    min: IVec3,
    max: IVec3,
    grid: usize,
    occupied: usize,
}

enum Locations {
    Dense {
        min: IVec3,
        stride_y: usize,
        stride_z: usize,
        slots: Vec<usize>,
    },
    Sparse(HashMap<IVec3, usize>),
}

pub(super) struct PackedBuilder {
    locations: Locations,
    bounds: Vec<BrickBounds>,
}

fn dense_index(p: IVec3, stride_y: usize, stride_z: usize) -> usize {
    p.x as usize + p.y as usize * stride_y + p.z as usize * stride_z
}

impl PackedBuilder {
    pub(super) fn new(min: IVec3, max: IVec3, count: usize) -> Self {
        let min = min >> 4;
        let dims: IVec3 = (max >> 4) - min + IVec3::ONE;
        let span = dims.as_uvec3().to_array().map(|n| n as usize);
        let capacity = span.into_iter().try_fold(1usize, usize::checked_mul);
        let locations =
            if let Some(size) = capacity.filter(|&n| n <= count.saturating_add(64).min(262144)) {
                Locations::Dense {
                    min,
                    stride_y: span[0],
                    stride_z: span[0] * span[1],
                    slots: vec![usize::MAX; size],
                }
            } else {
                Locations::Sparse(HashMap::new())
            };
        Self {
            locations,
            bounds: Vec::new(),
        }
    }

    pub(super) fn include(&mut self, cell: IVec3) -> usize {
        let key = cell >> 4;
        let slot = match &mut self.locations {
            Locations::Dense {
                min,
                stride_y,
                stride_z,
                slots,
            } => {
                let p: IVec3 = key - *min;
                &mut slots[dense_index(p, *stride_y, *stride_z)]
            }
            Locations::Sparse(map) => map.entry(key).or_insert(usize::MAX),
        };
        if *slot == usize::MAX {
            *slot = self.bounds.len();
            self.bounds.push(BrickBounds {
                key,
                min: cell,
                max: cell,
                grid: 0,
                occupied: 0,
            });
        } else {
            let b = &mut self.bounds[*slot];
            b.min = b.min.min(cell);
            b.max = b.max.max(cell);
        }
        *slot
    }

    pub(super) fn include_vertical(&mut self, low: IVec3, top: i32) {
        let i = self.include(low);
        if top != low.y {
            self.include(low.with_y(top));
        }
        self.bounds[i].occupied += (top - low.y + 1) as usize;
    }

    pub(super) fn allocate(&mut self, edge: f32) -> (Grids, HashMap<IVec3, usize>) {
        self.allocate_blocks(edge, None)
    }

    pub(super) fn allocate_blocks(
        &mut self,
        edge: f32,
        uniform: Option<(u32, bool)>,
    ) -> (Grids, HashMap<IVec3, usize>) {
        let mut order: Vec<_> = (0..self.bounds.len()).collect();
        order.sort_unstable_by_key(|&i| self.bounds[i].key.to_array());
        let mut grids = Grids::default();
        let mut addresses = HashMap::with_capacity(order.len());
        if let Some((word, _)) = uniform {
            grids.cells.resize(4096, word);
        }
        for i in order {
            let b = &mut self.bounds[i];
            b.grid = grids.grid.len();
            addresses.insert(b.key, b.grid);
            let volume = (b.max - b.min + IVec3::ONE).element_product() as usize;
            if uniform.is_some_and(|(_, full)| full || b.occupied == volume) {
                grids.share_first_block(edge, b.min, b.max);
                continue;
            }
            grids.reserve_block(
                pickaxe::Pose {
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                },
                edge,
                b.min,
                b.max,
            );
        }
        (grids, addresses)
    }

    pub(super) fn address(&self, grids: &[crate::pickaxe_demo::Grid], cell: IVec3) -> usize {
        let key = cell >> 4;
        let i = match &self.locations {
            Locations::Dense {
                min,
                stride_y,
                stride_z,
                slots,
            } => {
                let p: IVec3 = key - *min;
                slots[dense_index(p, *stride_y, *stride_z)]
            }
            Locations::Sparse(map) => map[&key],
        };
        grids[self.bounds[i].grid]
            .address(cell)
            .expect("reserved native voxel")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_native_extents_reserve_only_their_occupied_bricks() {
        let a = IVec3::splat(-500_000);
        let b = IVec3::splat(500_000);
        let mut builder = PackedBuilder::new(a, b, 2);
        builder.include(a);
        builder.include(b);
        let (mut grids, index) = builder.allocate(voxel_size() as f32);
        assert_eq!(grids.cells.len(), 2);
        assert_eq!(index.len(), 2);
        let i = builder.address(&grids.grid, a);
        let j = builder.address(&grids.grid, b);
        assert_ne!(i, j);
        grids.cells[i] = 1;
        grids.cells[j] = 2;
        assert_eq!(grids.grid[index[&(a >> 4)]].sample(a, &grids.cells), 1);
        assert_eq!(grids.grid[index[&(b >> 4)]].sample(b, &grids.cells), 2);
    }
}
