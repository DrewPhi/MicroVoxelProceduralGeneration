//! Persist structural ownership and articulated geometry. Reconstruct
//! collision samples and render vertices from the same native assembly.
use super::*;
use crate::aircraft::checkpoint::{read_structure, write_structure, Field};
use crate::spillway::checkpoint::check;
use std::io::Result;

impl FragmentStructure {
    // Charge the same pre-fracture cell counts on both sides. Multiple
    // large wrecks must fail before replacing a reloadable checkpoint.
    fn reserve_cells(kind: ModelKind, mask: u64, budget: &mut usize) -> Result<[usize; COUNT]> {
        let asset = asset_for(kind);
        let mut remaining = [0; COUNT];
        for i in 0..COUNT {
            if live(mask, i) {
                remaining[i] = asset.cells[i].len();
                check(remaining[i] > 0 && remaining[i] <= *budget)?;
                *budget -= remaining[i];
            }
        }
        Ok(remaining)
    }

    pub(crate) fn reserve_fragment(&self, budget: &mut usize) -> Result<()> {
        Self::reserve_cells(self.kind, self.mask, budget).map(|_| ())
    }

    pub(crate) fn write_fragment(&self, out: &mut Vec<u8>) {
        self.kind.write_field(out);
        self.mask.write_field(out);
        self.root_mass.write_field(out);
        self.root_center.write_field(out);
        self.flex.write_field(out);
        write_structure(&self.structure, out);
        for joint in self.joints {
            joint.to_cols_array().write_field(out);
        }
        (self.excluded.len() as u32).write_field(out);
        for c in &self.excluded {
            (c.node as u8).write_field(out);
            (c.part as u8).write_field(out);
            c.cell.to_array().write_field(out);
            c.center.write_field(out);
            c.mass.write_field(out);
        }
    }

    pub(crate) fn read_fragment(
        src: &mut &[u8],
        budget: &mut usize,
    ) -> Result<destruction::Fragment> {
        let kind = ModelKind::read_field(src)?;
        let mask = u64::read_field(src)?;
        check(mask != 0 && mask & !intact(kind) == 0)?;
        let root_mass = f32::read_field(src)?;
        let root_center = Vec3::read_field(src)?;
        let flex = <[f32; 2]>::read_field(src)?;
        if kind == ModelKind::Sr71 {
            // Every jet wreck starts with the full flight mass. Children
            // retain that same root record even after secondary breakage.
            let expected = root_properties(&asset_for(kind).structure, intact(kind), sr71::MASS, Vec3::ZERO);
            check((root_mass, root_center) == expected)?;
        } else {
            check((1. ..=5000.).contains(&root_mass))?;
        }
        check(
            root_center.abs().max_element() < 20.
                && flex.iter().all(|x| x.abs() < 1.),
        )?;
        let structure = read_structure(src, kind)?;
        let mut joints = [Mat4::IDENTITY; Part::COUNT];
        for joint in &mut joints {
            *joint = Mat4::from_cols_array(&Field::read_field(src)?);
            check(joint.is_finite() && joint.to_cols_array().iter().all(|v| v.abs() < 100.))?;
        }
        let mut remaining = Self::reserve_cells(kind, mask, budget)?;
        let asset = asset_for(kind);
        let count = u32::read_field(src)? as usize;
        check(count <= 4 * COUNT)?;
        let mut excluded = Vec::with_capacity(count);
        for _ in 0..count {
            let node = u8::read_field(src)? as usize;
            let index = u8::read_field(src)? as usize;
            check(node < COUNT && index < Part::COUNT && remaining[node] > 1)?;
            let part = Part::ALL[index];
            let cell = IVec3::from_array(Field::read_field(src)?);
            let center = Vec3::read_field(src)?;
            let mass = f32::read_field(src)?;
            let model = &asset.cells[node];
            let &(_, _, color) = model
                .iter()
                .find(|(p, c, _)| *p == part && *c == cell)
                .ok_or(std::io::ErrorKind::InvalidData)?;
            check(
                center.abs().max_element() < 20.
                    && mass == asset.structure[node].mass / model.len() as f32,
            )?;
            check(
                !excluded
                    .iter()
                    .any(|c: &Chip| c.part == part && c.cell == cell),
            )?;
            remaining[node] -= 1;
            excluded.push(Chip {
                node,
                part,
                cell,
                color,
                center,
                mass,
            });
        }
        let source = Self {
            kind,
            mask,
            structure,
            joints,
            root_mass,
            root_center,
            excluded,
            flex,
        };
        Ok(source.create(
            mask,
            DVec3::ZERO,
            Quat::IDENTITY,
            DVec3::ZERO,
            Vec3::ZERO,
            Vec3::ZERO,
        ))
    }
}
