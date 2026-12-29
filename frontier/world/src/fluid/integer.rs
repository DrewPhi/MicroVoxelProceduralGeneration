//! Default integer CA. Gravity first, then uniquely owned horizontal faces.
use super::{BulkFlux, BulkSolver, Cell, OpenFaces, FLUID_CAPACITY};
use std::collections::BTreeSet;

pub struct IntegerFlow;

impl BulkSolver for IntegerFlow {
    fn solve<'a>(
        faces: &mut OpenFaces<'a, impl FnMut(Cell) -> bool, impl Fn(Cell, Cell) -> bool>,
        flux: &mut BulkFlux<'a>,
    ) {
        const DIRECTIONS: [[i64; 3]; 5] =
            [[0, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
        let mut horizontal = BTreeSet::new();
        // Book gravity immediately. All visits and lateral proposals still see
        // tick-N mass, so no candidate or proposal array is required.
        faces.visit(&DIRECTIONS, |face| {
            let (a, b) = face.cells();
            if a.y != b.y {
                flux.transfer(face, FLUID_CAPACITY);
            } else {
                horizontal.insert(if a < b { face } else { face.reverse() });
            }
        });
        for face in horizontal {
            let (ma, mb) = flux.masses(face);
            let diff = ma.abs_diff(mb);
            if diff > 1 {
                let downhill = if ma > mb { face } else { face.reverse() };
                // Cap at half the remaining gap. Even when several faces
                // request the last unit, each accepted exchange decreases the
                // layer's squared mass sum and prevents perpetual 2,0 swaps.
                flux.transfer_limited(downhill, (diff / 8).max(1), |from, to| {
                    from.saturating_sub(to) / 2
                });
            }
        }
    }
}
