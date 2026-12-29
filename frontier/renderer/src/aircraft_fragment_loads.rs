//! Inertial relief for a freely moving assembly. Its contact impulse
//! accelerates the entire body. Only the remaining internal loads can
//! strain its joints. All inputs here are in the assembly frame.
use super::*;

impl FragmentStructure {
    /// Use the same mass, local center and central tensor when building
    /// the rigid shape and when distributing its acceleration.
    pub(super) fn station(&self, asset: &Asset, i: usize) -> (f32, Vec3, Mat3) {
        if i != 0 {
            let node = asset.structure[i];
            return (node.mass, node.center, asset.inertia[i]);
        }
        let inertia = if self.kind == ModelKind::Sr71 {
            asset.inertia[0]
        } else {
            Mat3::from_diagonal(Vec3::new(2., 1.7, 0.52) * self.root_mass)
        };
        (self.root_mass, self.root_center, inertia)
    }

    pub(super) fn balanced_loads(
        &self, shape: &destruction::Shape, struck: usize, point: Vec3, force: Vec3,
    ) -> [Load; COUNT] {
        let asset = asset_for(self.kind);
        let acceleration = force / shape.mass;
        let alpha = shape.inverse_inertia * (point - shape.center).cross(force);
        let mut loads = [Load::default(); COUNT];
        let mut relieve = |i: usize, mass: f32, center: Vec3, inertia: Mat3| {
            let local = acceleration + alpha.cross(center - shape.center);
            // The structural solver expects moments about the station.
            loads[i].apply(-mass * local, center - asset.structure[i].center);
            loads[i].moment -= inertia * alpha + (FRAGMENT_INERTIA * mass) * alpha;
        };
        for i in (0..COUNT).filter(|&i| live(self.mask, i)) {
            let (mass, center, inertia) = self.station(asset, i);
            relieve(i, mass, center, inertia);
        }
        // Match create() exactly. An ejected cell has already left both
        // the station's first moment and its parallel-axis contribution.
        for chip in &self.excluded {
            if live(self.mask, chip.node) {
                relieve(chip.node, -chip.mass, chip.center, Mat3::ZERO);
            }
        }
        loads[struck].apply(force, point - asset.structure[struck].center);
        loads
    }
}

#[cfg(test)]
#[test]
fn highlands_clearance_wreckage_balances_off_center_loads_after_chip_loss() {
    let mut source = FragmentStructure { mask: 0b1111 << 5, ..test_wing() };
    let asset = asset_for(source.kind);
    let point = asset.structure[8].center + Vec3::new(0.43, 0.14, -0.21);
    let force = Vec3::new(7800., -12500., 2900.);
    for chipped in [false, true] {
        if chipped {
            let cells = &asset.cells[7];
            for &(part, cell, color) in cells.iter().take(4) {
                let rest = (cell.as_vec3() + 0.5) * EDGE;
                let moved = source.joints[part as usize].transform_point3(rest);
                source.excluded.push(Chip {
                    node: 7, part, cell, color,
                    center: flex_point(source.kind, moved, rest.x, source.flex),
                    mass: asset.structure[7].mass / cells.len() as f32,
                });
            }
        }
        let part = source.create(
            source.mask, DVec3::ZERO, Quat::IDENTITY, DVec3::ZERO, Vec3::ZERO, Vec3::ZERO,
        );
        let loads = source.balanced_loads(&part.shape, 8, point, force);
        let mut net = Load::default();
        for (load, station) in loads.iter().zip(&asset.structure) {
            net.apply(load.force, station.center - part.shape.center);
            net.moment += load.moment;
        }
        // The external wrench is real. Only the residual of the joint
        // loads should vanish, both with and without a missing chip.
        let torque = (point - part.shape.center).cross(force);
        assert!(torque.length() > 1_000. && loads[8].force.length() > 1.);
        assert!(net.force.length() < 2e-5 * force.length(), "{net:?}");
        assert!(net.moment.length() < 2e-5 * torque.length(), "{net:?}");
    }
}
