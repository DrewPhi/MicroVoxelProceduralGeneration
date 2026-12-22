//! Session diagnostics for grip contacts. Count energy transfers at their
//! source, before support work can replace a struck body with its children.
//! This ledger does not feed back into the simulation or the save format.
#[derive(Default, Debug)]
pub(super) struct StrikeLedger {
    pub contacts: u64,
    pub target_faces: u64,
    pub tool_faces: u64,
    pub terrain_cells: u64,
    pub tool_cells: u64,
    pub thrown_cells: u64,
    pub target_bonds_j: f64,
    pub tool_bonds_j: f64,
    pub ejection_j: f64,
    // Signed change in a struck body's kinetic energy. A moving target
    // can return energy to the grip rather than absorbing it.
    pub body_motion_j: f64,
    pub grip_loss_j: f64,
    pub dissipated_j: f64,
    pub peak_excess_j: f64,
}

impl StrikeLedger {
    pub fn finish(&mut self, loss: f32, budget: f32, remaining: f32) {
        self.contacts += 1;
        self.grip_loss_j += f64::from(loss);
        // Compute the residual per contact. A positive residual at one
        // contact must never hide excess spending at a different one.
        let residual = f64::from(loss) - f64::from(budget) + f64::from(remaining);
        self.dissipated_j += residual.max(0.);
        self.peak_excess_j = self.peak_excess_j.max(-residual);
    }
    #[cfg(test)]
    pub fn check(&self, mining: &super::Mining) {
        assert_eq!(self.contacts, mining.impacts);
        assert_eq!(self.terrain_cells, mining.mined as u64);
        let cells: usize = mining
            .fractures
            .iter()
            .chain(&mining.bag.pieces)
            .map(|f| f.voxels.len())
            .sum();
        assert_eq!(
            cells as u64 + self.thrown_cells,
            self.terrain_cells + self.tool_cells
        );
        assert!(self.contacts > 0 && self.target_faces > 0 && self.target_bonds_j > 0.);
        let accounted = self.target_bonds_j
            + self.tool_bonds_j
            + self.ejection_j
            + self.body_motion_j
            + self.dissipated_j;
        assert!(
            (accounted - self.grip_loss_j).abs() < 0.001 * self.contacts as f64,
            "{self:?}"
        );
        assert!(self.peak_excess_j < 0.001, "{self:?}");
    }
}
