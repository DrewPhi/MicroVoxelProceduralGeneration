//! One shared activation, conservation and publication protocol for bulk transport.
use super::{offset, Cell, FluidStep, FluidWorld, FLUID_CAPACITY, NEIGHBORS};
use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;

/// A stateless transport policy. Choose a solver at the call site. Its decisions
/// must depend only on the current tick and domain so checkpoints stay complete.
/// No geometry, schedule, persistence or terrain edits belong to the policy.
pub trait BulkSolver {
    fn solve<'a>(
        faces: &mut OpenFaces<'a, impl FnMut(Cell) -> bool, impl Fn(Cell, Cell) -> bool>,
        flux: &mut BulkFlux<'a>,
    );
}

/// A directed, resident, non-solid face validated for this tick alone.
/// Open faces are symmetric. Sorting compares (source, destination).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OpenFace<'a>(Cell, Cell, PhantomData<&'a FluidWorld>);

impl OpenFace<'_> {
    pub fn cells(self) -> (Cell, Cell) {
        (self.0, self.1)
    }

    pub fn reverse(self) -> Self {
        Self(self.1, self.0, PhantomData)
    }
}

/// Read-only view of awake wet sources and open connections to their neighbors.
pub struct OpenFaces<'a, S, O> {
    world: &'a FluidWorld,
    solid: S,
    open: O,
}

impl<'a, S: FnMut(Cell) -> bool, O: Fn(Cell, Cell) -> bool> OpenFaces<'a, S, O> {
    pub fn tick(&self) -> u64 {
        self.world.tick
    }

    /// Visit wet sources in cell order and faces in the requested cardinal
    /// order. A face shared by two wet sources may appear in both directions.
    pub fn visit(&mut self, directions: &[[i64; 3]], mut visit: impl FnMut(OpenFace<'a>)) {
        assert!(directions.iter().all(|d| NEIGHBORS.contains(d)));
        for &c in self.world.awake.keys() {
            if self.world.cells[&c] == 0 || (self.solid)(c) {
                continue;
            }
            for &d in directions {
                if let Some(n) = offset(c, d) {
                    if self.world.loaded.contains(&n) && (self.open)(c, n) && !(self.solid)(n) {
                        visit(OpenFace(c, n, PhantomData));
                    }
                }
            }
        }
    }
}

/// Tick-N mass and conservative reservations. No incoming water can be
/// spent, or outgoing space reused, until the next tick.
pub struct BulkFlux<'a> {
    world: &'a FluidWorld,
    changed: &'a mut BTreeSet<Cell>,
    outgoing: BTreeMap<Cell, u16>,
    incoming: BTreeMap<Cell, u16>,
    transfers: usize,
}

impl<'a> BulkFlux<'a> {
    pub fn masses(&self, face: OpenFace<'a>) -> (u16, u16) {
        (self.world.cells[&face.0], self.world.cells[&face.1])
    }

    /// Reserve up to amount units and return the number accepted.
    pub fn transfer(&mut self, face: OpenFace<'a>, amount: u16) -> u16 {
        self.transfer_limited(face, amount, |_, _| u16::MAX)
    }

    /// Additionally cap by a function of the projected source and destination
    /// masses (including all earlier reservations). Useful for equalization.
    pub fn transfer_limited(
        &mut self,
        face: OpenFace<'a>,
        amount: u16,
        limit: impl FnOnce(u16, u16) -> u16,
    ) -> u16 {
        let (s, t) = face.cells();
        let target = self.world.cells[&t];
        if target == FLUID_CAPACITY || amount == 0 {
            return 0;
        }
        let available = self.world.cells[&s] - self.outgoing.get(&s).copied().unwrap_or(0);
        let reserved = target + self.incoming.get(&t).copied().unwrap_or(0);
        let mut a = amount.min(available).min(FLUID_CAPACITY - reserved);
        if a != 0 {
            let from = available + self.incoming.get(&s).copied().unwrap_or(0);
            let to = reserved - self.outgoing.get(&t).copied().unwrap_or(0);
            a = a.min(limit(from, to));
        }
        if a > 0 {
            *self.outgoing.entry(s).or_default() += a;
            *self.incoming.entry(t).or_default() += a;
            self.changed.insert(s);
            self.changed.insert(t);
            self.transfers += 1;
        }
        a
    }
}

impl FluidWorld {
    /// Advance a single native bulk tick using the selected transport policy.
    /// As in step_with_faces, open must be symmetric. Only active cells step.
    pub fn step_with_solver<Solver: BulkSolver>(
        &mut self,
        mut solid: impl FnMut(Cell) -> bool,
        open: impl Fn(Cell, Cell) -> bool,
    ) -> FluidStep {
        self.tick = self.tick.saturating_add(1);
        // External edits and activation already woke their neighbors. Publish
        // their dirty cells without repeatedly waking unchanged dry interiors.
        let published_dirty = std::mem::take(&mut self.dirty);
        let mut changed = BTreeSet::new();
        // Handle newly solid cells even when callers only wake an edited region.
        // Only solids need mutation. The common step without an edit does
        // not need a temporary copy of the entire active set.
        changed.extend(
            self.awake
                .keys()
                .copied()
                .filter(|c| self.cells[c] > 0 && solid(*c)),
        );
        for &c in &changed {
            self.notify_edit(c, true);
        }
        // Deterministic bounded displacement. No mass is silently destroyed when
        // the six-cell neighborhood is full or absent.
        // Dormant pending mass is authoritative history, not active tick work.
        // Iterate the smaller ordered index and copy only resident entries.
        let pending: Vec<_> = if self.displaced.len() <= self.loaded.len() {
            self.displaced
                .keys()
                .filter(|c| self.loaded.contains(c))
                .copied()
                .collect()
        } else {
            self.loaded
                .iter()
                .filter(|c| self.displaced.contains_key(c))
                .copied()
                .collect()
        };
        for c in pending {
            let mut remaining = self.displaced[&c];
            for n in std::iter::once(c).chain(NEIGHBORS.into_iter().filter_map(|d| offset(c, d))) {
                if remaining == 0 {
                    break;
                }
                if self.loaded.contains(&n) && (c == n || open(c, n)) && !solid(n) {
                    let m = self.cells.get_mut(&n).unwrap();
                    let amount = remaining.min((FLUID_CAPACITY - *m) as u64);
                    if amount > 0 {
                        *m += amount as u16;
                        remaining -= amount;
                        self.resident_mass += amount;
                        self.displaced_mass -= amount;
                        changed.insert(n);
                    }
                }
            }
            if remaining == 0 {
                self.displaced.remove(&c);
            } else {
                self.displaced.insert(c, remaining);
            }
        }
        for &c in &changed {
            self.wake(c);
        }
        let visited_cells = self.awake.len();
        let mut faces = OpenFaces {
            world: self,
            solid,
            open,
        };
        let mut flux = BulkFlux {
            world: self,
            changed: &mut changed,
            outgoing: BTreeMap::new(),
            incoming: BTreeMap::new(),
            transfers: 0,
        };
        Solver::solve(&mut faces, &mut flux);
        let BulkFlux {
            outgoing,
            incoming,
            transfers,
            ..
        } = flux;
        for (c, a) in outgoing {
            *self.cells.get_mut(&c).unwrap() -= a;
        }
        for (c, a) in incoming {
            *self.cells.get_mut(&c).unwrap() += a;
        }
        // A stable region sleeps only after no legal transfer for this many ticks.
        let settle = self.config.sleep_ticks.max(1);
        self.awake.retain(|_, idle| {
            *idle = idle.saturating_add(1);
            *idle < settle
        });
        for &c in &changed {
            self.wake(c);
        }
        changed.extend(published_dirty);
        changed.append(&mut self.dirty);
        debug_assert!(self.diagnostics().conserved());
        FluidStep {
            changed: changed.into_iter().collect(),
            transfers,
            visited_cells,
        }
    }
}
