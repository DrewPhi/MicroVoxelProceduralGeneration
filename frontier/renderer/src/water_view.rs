//! Read-only publication of the latest complete water state. The terrain
//! backend sees signed native displacement and hull exclusions. Airborne
//! instances borrow the original lists, including the supplied jet prefix.
use crate::{
    play_water::Interactions, rowboat::WaterMask, spillway::WaterRun, voxel_waves, OceanField,
};
use frontier_world::Cell;
use std::collections::HashMap;

pub(crate) use voxel_waves::{MAX_LIFT, REGIONS, SIDE};

#[derive(Clone, Copy, Default)]
pub(crate) struct Surface<'a>(Option<&'a voxel_waves::Surface>);

impl<'a> Surface<'a> {
    pub fn new(water: Option<&'a Interactions>) -> Self {
        Self(water.map(|w| &w.motion))
    }

    pub fn field(self) -> OceanField {
        self.0.map_or_else(Default::default, |s| s.ocean.field)
    }

    pub fn hull(self) -> WaterMask {
        self.0
            .and_then(|s| s.dry_hull.as_ref())
            .map(|h| h.water_mask())
            .unwrap_or_default()
    }

    pub fn publish(self, cells: &mut HashMap<Cell, bool>, upload: impl FnMut([i32; 4], &[u8])) {
        cells.clear();
        if let Some(surface) = self.0 {
            surface.publish_highlands(cells, upload);
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Airborne<'a> {
    jet: &'a [Cell],
    optics: &'a [u8],
    spray: &'a [Cell],
    pub runs: &'a [WaterRun],
}

impl<'a> Airborne<'a> {
    pub fn new(water: Option<&'a Interactions>, spring: bool) -> Self {
        let Some(water) = water else {
            return Self::default();
        };
        let stream = &water.motion.stream;
        Self {
            jet: if spring { &stream.cells } else { &[] },
            optics: if spring { &stream.optics } else { &[] },
            spray: water.voxels.cells(),
            runs: water.voxels.runs(),
        }
    }

    pub fn is_empty(self) -> bool {
        self.jet.is_empty() && self.spray.is_empty() && self.runs.is_empty()
    }

    pub fn cells(self) -> impl Iterator<Item = (Cell, u8)> + 'a {
        debug_assert!(self.optics.len() <= self.jet.len());
        self.jet
            .iter()
            .enumerate()
            .map(move |(i, &cell)| (cell, self.optics.get(i).copied().unwrap_or(0)))
            .chain(self.spray.iter().map(|&cell| (cell, 0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_cells_keep_their_optics_and_precede_local_spray() {
        let jet = [Cell { x: -2, y: 3, z: 4 }, Cell { x: -1, y: 2, z: 4 }];
        let spray = [Cell { x: 0, y: 1, z: 4 }];
        let frame = Airborne {
            jet: &jet,
            optics: &[9],
            spray: &spray,
            runs: &[],
        };
        assert_eq!(
            frame.cells().collect::<Vec<_>>(),
            [(jet[0], 9), (jet[1], 0), (spray[0], 0)]
        );
        assert!(Airborne::new(None, true).is_empty());
    }

    #[test]
    fn removing_water_clears_displaced_cells_before_the_next_render() {
        let mut cells = HashMap::from([(
            Cell {
                x: 11,
                y: -1,
                z: -4,
            },
            true,
        )]);
        Surface::default().publish(&mut cells, |_, _| panic!("unexpected wake upload"));
        assert!(cells.is_empty());
    }
}
