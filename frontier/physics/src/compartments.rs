//! Topology at edit time. An enclosed cell must be between two solid
//! cells on its X row. Search connected runs of these candidates first
//! so the empty space between widely separated objects costs no voxels.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
struct Gap {
    y: i32,
    z: i32,
    lo: i32,
    hi: i32,
}

struct Row {
    lo: i32,
    hi: i32,
    gaps: std::ops::Range<usize>,
}

fn order(p: &IVec3) -> (i32, i32, i32) {
    (p.z, p.y, p.x)
}

impl Hold {
    /// Find six-connected compartments, ordered by their first (z,y,x)
    /// cell. The caller specifies virtual lid cells above open rims and
    /// removed boundary cells that exchange water with the exterior.
    /// A puncture belongs to exactly one compartment and adds its own
    /// volume. To join two compartments remove a partition cell without
    /// declaring it an exterior port. Invalid or ambiguous ports fail.
    pub fn discover(
        solids: impl IntoIterator<Item = IVec3>,
        lids: impl IntoIterator<Item = IVec3>,
        ports: impl IntoIterator<Item = IVec3>,
        edge: f64,
        density: f64,
    ) -> Option<Vec<Self>> {
        if !(edge.is_finite() && edge > 0. && density.is_finite() && density > 0.) {
            return None;
        }
        let mut walls = BTreeMap::<(i32, i32), Vec<i32>>::new();
        for p in solids.into_iter().chain(lids) {
            walls.entry((p.z, p.y)).or_default().push(p.x);
        }
        let mut openings = BTreeSet::new();
        for p in ports {
            let row = walls.entry((p.z, p.y)).or_default();
            if row.contains(&p.x) {
                return None;
            }
            openings.insert(order(&p));
            row.push(p.x);
        }
        let mut gaps = Vec::new();
        let mut rows = BTreeMap::new();
        for ((z, y), mut xs) in walls {
            xs.sort_unstable();
            xs.dedup();
            let start = gaps.len();
            for pair in xs.windows(2) {
                if pair[0] + 1 < pair[1] {
                    gaps.push(Gap {
                        z,
                        y,
                        lo: pair[0] + 1,
                        hi: pair[1] - 1,
                    });
                }
            }
            rows.insert(
                (i64::from(z), i64::from(y)),
                Row {
                    lo: xs[0],
                    hi: *xs.last()?,
                    gaps: start..gaps.len(),
                },
            );
        }
        let mut owners = vec![None; gaps.len()];
        let mut visited = vec![false; gaps.len()];
        let mut queue = Vec::new();
        let mut groups = Vec::new();
        for start in 0..gaps.len() {
            if visited[start] {
                continue;
            }
            visited[start] = true;
            queue.clear();
            queue.push(start);
            let mut i = 0;
            let mut exterior = false;
            while i < queue.len() {
                let gap = gaps[queue[i]];
                i += 1;
                let (y, z) = (i64::from(gap.y), i64::from(gap.z));
                for key in [(z + 1, y), (z - 1, y), (z, y + 1), (z, y - 1)] {
                    let Some(row) = rows.get(&key) else {
                        exterior = true;
                        continue;
                    };
                    exterior |= gap.lo < row.lo || gap.hi > row.hi;
                    let first =
                        row.gaps.start + gaps[row.gaps.clone()].partition_point(|g| g.hi < gap.lo);
                    for j in first..row.gaps.end {
                        if gaps[j].lo > gap.hi {
                            break;
                        }
                        if !visited[j] {
                            visited[j] = true;
                            queue.push(j);
                        }
                    }
                }
            }
            if exterior {
                continue;
            }
            let mut cells = Vec::new();
            for &j in &queue {
                owners[j] = Some(groups.len());
                let gap = gaps[j];
                cells.extend((gap.lo..=gap.hi).map(|x| IVec3::new(x, gap.y, gap.z)));
            }
            groups.push((cells, Vec::new()));
        }
        for (z, y, x) in openings {
            let p = IVec3::new(x, y, z);
            let mut owner = None;
            let mut exterior = false;
            for step in [
                IVec3::X,
                IVec3::Y,
                IVec3::Z,
                IVec3::NEG_X,
                IVec3::NEG_Y,
                IVec3::NEG_Z,
            ] {
                let q = p.as_i64vec3() + step.as_i64vec3();
                let Some(row) = rows.get(&(q.z, q.y)) else {
                    exterior = true;
                    continue;
                };
                if q.x < i64::from(row.lo) || q.x > i64::from(row.hi) {
                    exterior = true;
                    continue;
                }
                let x = q.x as i32;
                let j = row.gaps.start + gaps[row.gaps.clone()].partition_point(|g| g.hi < x);
                if j == row.gaps.end || gaps[j].lo > x {
                    continue;
                }
                if let Some(id) = owners[j] {
                    if owner.replace(id).is_some_and(|prev| prev != id) {
                        return None;
                    }
                } else {
                    exterior = true;
                }
            }
            if !exterior {
                return None;
            }
            let group = &mut groups[owner?];
            group.0.push(p);
            group.1.push(p);
        }
        groups
            .into_iter()
            .map(|(mut cells, ports)| {
                cells.sort_unstable_by_key(order);
                let mut hold =
                    Self::build(cells.iter().map(|p| p.as_dvec3() * edge), edge, density)?;
                hold.surface = slosh::Surface::build(&cells, edge);
                hold.cells = cells;
                hold.ports = ports;
                Some(hold)
            })
            .collect()
    }

    /// Native voids returned by discovery. Directly integrated layers
    /// created with build() have no associated native topology.
    pub fn native_cells(&self) -> &[IVec3] {
        &self.cells
    }

    pub fn ports(&self) -> &[IVec3] {
        &self.ports
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EDGE: f64 = 1. / 16.;

    fn box_cells(at: IVec3) -> Vec<IVec3> {
        let mut cells = Vec::new();
        for z in -2i32..=2 {
            for y in -2i32..=2 {
                for x in -2i32..=2 {
                    if x.abs().max(y.abs()).max(z.abs()) == 2 {
                        cells.push(at + IVec3::new(x, y, z));
                    }
                }
            }
        }
        cells
    }

    #[test]
    fn sealed_open_and_breached_cups() {
        let mut shell = box_cells(IVec3::ZERO);
        let mut sealed = Hold::discover(shell.clone(), [], [], EDGE, 1000.).unwrap();
        assert_eq!(sealed.len(), 1);
        assert_eq!(sealed[0].native_cells().len(), 27);
        assert_eq!(sealed[0].exchange_ports(1., |_| panic!()), 0.);
        let lid: Vec<_> = shell.iter().copied().filter(|p| p.y == 2).collect();
        shell.retain(|p| p.y < 2);
        assert!(Hold::discover(shell.clone(), [], [], EDGE, 1000.)
            .unwrap()
            .is_empty());
        let cup = Hold::discover(shell.clone(), lid.clone(), [], EDGE, 1000.).unwrap();
        assert_eq!(cup[0].native_cells(), sealed[0].native_cells());
        let hole = -2 * IVec3::Y;
        shell.retain(|p| *p != hole);
        assert!(Hold::discover(shell.clone(), lid.clone(), [], EDGE, 1000.)
            .unwrap()
            .is_empty());
        let mut damaged = Hold::discover(shell, lid, [hole], EDGE, 1000.).unwrap();
        assert_eq!(damaged[0].native_cells().len(), 28);
        let debit = damaged[0].exchange_ports(1. / 120., |p| {
            assert_eq!(p, hole.as_dvec3() * EDGE);
            0.25
        });
        assert!(debit > 0. && debit < EDGE.powi(3));
        assert_eq!(damaged[0].payload().0.kg, debit * 1000.);
        assert_eq!(sealed[0].fluid.exchange(debit), debit);
        assert_eq!(sealed[0].exchange_ports(1., |_| panic!()), 0.);
        assert_eq!(sealed[0].fluid.exchange(-1.), -debit);
    }

    #[test]
    fn bulkhead_cargo_and_exterior_hole_have_distinct_ownership() {
        let mut boat = box_cells(IVec3::ZERO);
        let hole = IVec3::new(3, -2, 0);
        boat.extend(box_cells(4 * IVec3::X));
        boat.push(IVec3::X);
        boat.retain(|p| *p != hole);
        let mut holds = Hold::discover(boat.clone(), [], [hole], EDGE, 1000.).unwrap();
        assert_eq!(holds.len(), 2);
        assert_eq!(holds[0].native_cells().len(), 26);
        assert_eq!(holds[1].native_cells().len(), 28);
        assert!(holds[1].exchange_ports(1. / 120., |_| 0.5) > 0.);
        assert_eq!(holds[0].fluid.water(), 0.);
        boat.retain(|p| *p != 2 * IVec3::X);
        // Cargo directly behind the cut still plugs the passage. Moving
        // it one cell aft opens the six-connected route.
        let plugged = Hold::discover(boat.clone(), [], [hole], EDGE, 1000.).unwrap();
        assert_eq!(plugged.len(), 2);
        boat.retain(|p| *p != IVec3::X);
        boat.push(IVec3::X - IVec3::Z);
        let merged = Hold::discover(boat, [], [hole], EDGE, 1000.).unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].native_cells().len(), 55);
    }

    #[test]
    fn disconnected_geometry_skips_empty_distance() {
        for width in [131071, 131072, 131073, 1_000_000_000] {
            let mut shell = box_cells(IVec3::new(-250, -4, 77));
            shell.extend(box_cells(IVec3::new(-250 + width - 5, -4, 77)));
            shell.reverse();
            let groups = Hold::discover(shell, [], [], EDGE, 1000.).unwrap();
            assert_eq!(groups.len(), 2);
            for h in groups {
                assert_eq!(h.native_cells().len(), 27);
            }
        }
    }
}
