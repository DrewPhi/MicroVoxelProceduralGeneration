//! Reserve capacity before committing solid edits. A connected wet path can
//! transmit a unit of pressure to its free surface. Sealed tanks reject edits.
use super::*;

impl DiscreteWater {
    pub fn place_solid(&mut self, c: Cell) -> Result<(), String> {
        let i = self.index(c).ok_or("cell outside water region")?;
        if self.flags[i] != 1 {
            return self.set_solid(c, true);
        }
        let reserved = |j: usize| {
            self.sources.contains_key(&j)
                || self.outlets.contains(&j)
                || self.boundaries.iter().any(|b| b.index == j)
        };
        if reserved(i) {
            return Err("solid overlaps a water boundary".into());
        }
        let mut seen = vec![false; self.flags.len()];
        let mut queue = std::collections::VecDeque::from([i]);
        seen[i] = true;
        while let Some(p) = queue.pop_front() {
            for (axis, positive) in [
                (1, true),
                (0, false),
                (0, true),
                (2, false),
                (2, true),
                (1, false),
            ] {
                let Some(j) = self.neighbor(p, axis, positive) else {
                    continue;
                };
                if seen[j] || self.flags[j] == 2 {
                    continue;
                }
                seen[j] = true;
                if self.flags[j] == 1 {
                    queue.push_back(j);
                } else if !reserved(j) {
                    // This is internal transport, neither an import nor export.
                    // The solid absorbs the displaced unit's momentum.
                    self.flags[i] = 2;
                    self.flags[j] = 1;
                    self.wet.set(i, false);
                    self.wet.set(j, true);
                    self.reset_cell(i);
                    self.reset_cell(j);
                    return Ok(());
                }
            }
        }
        Err("no connected capacity for displaced water".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displacement_conserves_a_blocked_channel_and_round_trips() {
        let p = |x| Cell { x, y: 0, z: 0 };
        let mut w = DiscreteWater::new(p(0), [7, 1, 1]).unwrap();
        for x in 0..4 {
            w.set_water(p(x), true).unwrap();
        }
        w.set_solid(p(4), true).unwrap();
        let original = w.snapshot();
        assert!(w.place_solid(p(1)).is_err());
        assert_eq!(original, w.snapshot());
        w.set_solid(p(4), false).unwrap();
        let ledger = w.ledger();
        w.place_solid(p(1)).unwrap();
        assert!(w.solid_at(p(1)) && w.water_at(p(4)));
        assert_eq!(w.mass(), 4);
        assert_eq!(w.ledger(), ledger);
        let mut copy = DiscreteWater::restore(&w.snapshot()).unwrap();
        for _ in 0..90 {
            copy.step(1. / 90.);
            w.step(1. / 90.);
            assert_eq!(w.mass(), 4);
        }
        assert_eq!(w.snapshot(), copy.snapshot());
    }

    #[test]
    fn finite_spring_drains_after_shutdown() {
        let c = |y| Cell { x: 0, y, z: 0 };
        let mut w = DiscreteWater::new(c(0), [1, 12, 1]).unwrap();
        w.set_source_rate(c(11), 12.).unwrap();
        w.set_outlet(c(0), true).unwrap();
        for _ in 0..180 {
            w.step(1. / 90.);
        }
        assert!(w.place_solid(c(11)).is_err());
        let incoming = w.ledger().source_added;
        assert!(incoming > 0 && w.mass() > 0);
        w.set_source(c(11), false).unwrap();
        for _ in 0..360 {
            w.step(1. / 90.);
        }
        assert_eq!(w.ledger().source_added, incoming);
        assert_eq!(w.ledger().outlet_removed, incoming);
        assert_eq!(w.mass(), 0);
    }
}
