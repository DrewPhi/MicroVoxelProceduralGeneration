//! Exact native cell membership for one rigid compartment. Built on edits.
//! The local liquid plane moves independently of the occupancy bits.
use glam::IVec3;

#[derive(Default, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(super) struct Interior {
    origin: [i32; 4],
    extent: [u32; 4],
    bits: [[[u32; 4]; 32]; 3],
}

impl Interior {
    pub(super) fn build(cells: impl Iterator<Item = IVec3> + Clone) -> Option<Self> {
        let lo = cells.clone().reduce(IVec3::min)?;
        let hi = cells.clone().reduce(IVec3::max)?;
        let size = hi.as_i64vec3() - lo.as_i64vec3() + 1;
        if size.max_element() > 12288 || size.element_product() > 12288 {
            return None;
        }
        let mut grid = Self {
            origin: lo.extend(0).to_array(),
            extent: size.as_uvec3().extend(0).to_array(),
            ..Self::default()
        };
        for cell in cells {
            let (block, row, lane, bit) = grid.index(cell)?;
            grid.bits[block][row][lane] |= bit;
        }
        Some(grid)
    }

    fn index(&self, cell: IVec3) -> Option<(usize, usize, usize, u32)> {
        let [x, y, z, _] = self.origin;
        let d = (cell - IVec3::new(x, y, z)).as_uvec3();
        let [w, h, l, _] = self.extent;
        if d.x >= w || d.y >= h || d.z >= l {
            return None;
        }
        let i = (d.x + w * (d.y + h * d.z)) as usize;
        Some((i / 4096, i / 128 % 32, i / 32 % 4, 1 << (i % 32)))
    }

    // Mirrors dry_interior in native_lattice.wgsl. The packed mask uses
    // cell centres at integer local coordinates and half-open boundaries.
    pub(super) fn dry(&self, local: glam::Vec3) -> bool {
        local.y > f32::from_bits(self.extent[3])
            && self
                .index((local + glam::Vec3::splat(0.5)).floor().as_ivec3())
                .is_some_and(|(a, b, l, m)| self.bits[a][b][l] & m != 0)
    }

    pub(super) fn with_optics(mut self, empty: bool) -> Self {
        self.origin[3] = if empty { 2 } else { 1 };
        self
    }

    pub(super) fn flooded_to(mut self, height: f32) -> Self {
        self.extent[3] = height.to_bits();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asymmetric_hold_has_no_phantom_dry_cells() {
        let cells = [
            IVec3::new(-4, 0, -19),
            IVec3::new(3, 3, 13),
            IVec3::new(11, 7, 76),
        ];
        let grid = Interior::build(cells.into_iter()).unwrap().flooded_to(2.25);
        assert_eq!(f32::from_bits(grid.extent[3]), 2.25);
        for z in -20..=77 {
            for y in -1..=8 {
                for x in -5..=12 {
                    let c = IVec3::new(x, y, z);
                    let hit = grid
                        .index(c)
                        .is_some_and(|(a, b, l, m)| grid.bits[a][b][l] & m != 0);
                    assert_eq!(hit, cells.contains(&c));
                }
            }
        }
        assert!(Interior::build([IVec3::MIN, IVec3::MAX].into_iter()).is_none());
    }
}
