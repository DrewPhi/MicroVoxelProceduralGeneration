//! A small, finite native channel for tools and headless game projects.
//! Flow points along +X. The wall retains a raised pool. Only the downstream
//! drain and optional inlet exchange water with the exterior. Opening the wall
//! changes collision geometry, never the water state or its velocity.
use crate::{discrete_water::DiscreteWater, Cell, Material, World};

pub const DIMENSIONS: [usize; 3] = [24, 12, 10];
const WALL: i64 = 8;
const BED: i64 = 3;
const SURFACE: i64 = 9;
const INITIAL: usize = ((WALL - 1) * (SURFACE - BED) * (DIMENSIONS[2] as i64 - 2)) as usize;

#[derive(Clone)]
pub struct Dam {
    water: DiscreteWater,
    cursor: Option<crate::EditCursor>,
    pending_solids: Vec<Cell>,
    published_wet: Vec<Cell>,
}

/// Whole cells. Multiply counts by voxel_size().powi(3) for cubic meters.
/// Downstream is part of stored volume. Tick counts adaptive solver substeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Balance {
    pub tick: u64,
    pub initial: usize,
    pub stored: usize,
    pub supplied: u64,
    pub escaped: u64,
    pub downstream: usize,
}

impl Balance {
    pub fn conserved(&self) -> bool {
        self.initial as u128 + self.supplied as u128 == self.stored as u128 + self.escaped as u128
    }
}

fn at(origin: Cell, x: i64, y: i64, z: i64) -> Cell {
    Cell {
        x: origin.x + x,
        y: origin.y + y,
        z: origin.z + z,
    }
}

fn cells(origin: Cell) -> impl Iterator<Item = (Cell, [i64; 3])> {
    let [nx, ny, nz] = DIMENSIONS.map(|v| v as i64);
    (0..nx).flat_map(move |x| {
        (0..nz).flat_map(move |z| (0..ny).map(move |y| (at(origin, x, y, z), [x, y, z])))
    })
}

fn drain([x, y, z]: [i64; 3]) -> bool {
    x == DIMENSIONS[0] as i64 - 2 && y == 1 && (1..DIMENSIONS[2] as i64 - 1).contains(&z)
}

impl Dam {
    pub fn new(origin: Cell) -> Result<Self, String> {
        let mut water = DiscreteWater::new(origin, DIMENSIONS)?;
        for (c, [x, y, z]) in cells(origin) {
            if x == 0
                || z == 0
                || x == DIMENSIONS[0] as i64 - 1
                || z == DIMENSIONS[2] as i64 - 1
                || y == 0
                || x == WALL
                || (x < WALL && y <= BED)
            {
                water.set_solid(c, true)?;
            } else if x < WALL && y <= SURFACE {
                water.set_water(c, true)?;
            } else if drain([x, y, z]) {
                water.set_outlet(c, true)?;
            }
        }
        Ok(Self {
            water,
            cursor: None,
            pending_solids: Vec::new(),
            published_wet: Vec::new(),
        })
    }

    pub fn simulation(&self) -> &DiscreteWater {
        &self.water
    }

    /// Enable a drip feed just above the initial surface. Suppressed attempts
    /// do not count as volume entering the system.
    pub fn set_supply(&mut self, cells_per_second: Option<f64>) -> Result<(), String> {
        let c = at(self.water.origin(), 2, SURFACE + 1, 5);
        match cells_per_second {
            Some(rate) => self.water.set_source_rate(c, rate),
            None => self.water.set_source(c, false),
        }
    }

    /// Placement into occupied water is rejected until the cell drains.
    pub fn set_solid(&mut self, c: Cell, solid: bool) -> Result<(), String> {
        let changed = self.water.solid_at(c) != solid;
        self.water.set_solid(c, solid)?;
        if changed {
            self.pending_solids.push(c);
        }
        Ok(())
    }

    fn gate(origin: Cell) -> impl Iterator<Item = Cell> {
        (3..7)
            .flat_map(move |z| (BED + 1..DIMENSIONS[1] as i64).map(move |y| at(origin, WALL, y, z)))
    }

    /// Remove a four-cell-wide gate in a standalone simulation.
    pub fn breach(&mut self) -> Result<usize, String> {
        let mut removed = 0;
        for c in Self::gate(self.water.origin()) {
            if self.water.solid_at(c) {
                self.set_solid(c, false)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Validate the entire live gate before opening it. Feed the cut through
    /// step_published alongside any player edits made since the previous tick.
    pub fn breach_published(&self, world: &mut World) -> Result<usize, String> {
        let mut cuts = Vec::new();
        for c in Self::gate(self.water.origin()) {
            match world.material_without_fluid(c) {
                Material::Stone => cuts.push((c, Material::Air)),
                Material::Air => {}
                _ => return Err(format!("replacement material in channel gate at {c:?}")),
            }
        }
        let removed = cuts.len();
        world.replay_terrain_edits(cuts);
        Ok(removed)
    }

    pub fn balance(&self) -> Balance {
        let ledger = self.water.ledger();
        let wall = self.water.origin().x + WALL;
        Balance {
            tick: self.water.tick(),
            initial: INITIAL,
            stored: self.water.mass(),
            downstream: self.water.occupied_cells().filter(|c| c.x > wall).count(),
            supplied: ledger.source_added,
            escaped: ledger.outlet_removed,
        }
    }

    /// One 60 Hz game step. Never discard time deferred by the CFL budget.
    pub fn step(&mut self) -> Result<Balance, String> {
        let mut remaining = 1.0 / 60.0;
        while remaining > 1e-9 {
            let stats = self.water.step(remaining);
            if stats.deferred_dt >= remaining {
                return Err("water clock stalled".into());
            }
            remaining = stats.deferred_dt;
        }
        let result = self.balance();
        if !result.conserved() {
            return Err("dam volume mismatch".into());
        }
        Ok(result)
    }

    /// Reserve the entire box for this fixture, including its dry air. Apply
    /// structural edits to the simulation first. Solids and fluid have separate
    /// ownership so a dry channel cannot resurrect water from older frames.
    pub fn publish(&self, world: &mut World) {
        let origin = self.water.origin();
        world.replay_terrain_edits(cells(origin).map(|(c, _)| {
            (
                c,
                if self.water.solid_at(c) {
                    Material::Stone
                } else {
                    Material::Air
                },
            )
        }));
        world.set_fluid_occupancy(cells(origin).map(|(c, _)| (c, self.water.water_at(c))));
    }

    /// After initial publication, take live cuts and new obstacles from the
    /// canonical world. Keep placed materials intact. A foreign solid cannot
    /// silently consume fluid or seal an active inlet. Validate the whole
    /// edit set before advancing. The journal is only a fast path.
    pub fn step_published(&mut self, world: &mut World) -> Result<Balance, String> {
        let origin = self.water.origin();
        let full = self.sync_published_geometry(world)?;
        let balance = self.step()?;

        if !self.pending_solids.is_empty() {
            world.replay_terrain_edits(self.pending_solids.drain(..).map(|c| {
                (
                    c,
                    if self.water.solid_at(c) {
                        Material::Stone
                    } else {
                        Material::Air
                    },
                )
            }));
        }
        let wet: Vec<_> = self.water.occupied_cells().collect();
        if full {
            world.set_fluid_occupancy(cells(origin).map(|(c, _)| (c, self.water.water_at(c))));
        } else {
            let dried = self
                .published_wet
                .iter()
                .copied()
                .filter(|&c| !self.water.water_at(c));
            world.set_fluid_occupancy(
                dried
                    .map(|c| (c, false))
                    .chain(wet.iter().map(|&c| (c, true))),
            );
        }
        self.cursor = Some(world.edit_cursor());
        self.published_wet = wet;
        Ok(balance)
    }

    /// Gather new solid edits without advancing time or writing to the world.
    /// The returned flag requests full fluid publication on a journal miss.
    /// The cursor advances only after step_published has written the fluid.
    pub fn sync_published_geometry(&mut self, world: &World) -> Result<bool, String> {
        let origin = self.water.origin();
        let candidates = self.cursor.as_ref().and_then(|c| world.edit_candidates(c));
        let full = candidates.is_none();
        let mut changes = Vec::new();
        for c in candidates.unwrap_or_else(|| cells(origin).map(|(c, _)| c).collect()) {
            if !self.water.contains(c) || self.pending_solids.contains(&c) {
                continue;
            }
            let solid = !matches!(
                world.material_without_fluid(c),
                Material::Air | Material::Water
            );
            if solid != self.water.solid_at(c) {
                if solid
                    && (self.water.water_at(c)
                        || self.water.is_source(c)
                        || self.water.is_outlet(c))
                {
                    return Err("channel obstruction would displace water or an endpoint".into());
                }
                changes.push((c, solid));
            }
        }
        for (c, solid) in changes {
            self.water.set_solid(c, solid)?;
        }
        Ok(full)
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.water.snapshot()
    }

    pub fn restore(bytes: &[u8]) -> Result<Self, String> {
        let water = DiscreteWater::restore(bytes)?;
        let ledger = water.ledger();
        if water.dimensions() != DIMENSIONS
            || water.boundaries().next().is_some()
            || ledger.added != INITIAL as u64
            || ledger.removed != 0
            || ledger.boundary_imported != 0
            || ledger.boundary_exported != 0
            || ledger.migration_imported != 0
            || ledger.migration_exported != 0
        {
            return Err("incompatible dam snapshot".into());
        }
        let origin = water.origin();
        let inlet = at(origin, 2, SURFACE + 1, 5);
        for (c, local) in cells(origin) {
            if water.is_outlet(c) != drain(local) || (water.is_source(c) && c != inlet) {
                return Err("invalid dam endpoints".into());
            }
        }
        let dam = Self {
            water,
            cursor: None,
            pending_solids: Vec::new(),
            published_wet: Vec::new(),
        };
        if !dam.balance().conserved() {
            return Err("dam snapshot volume mismatch".into());
        }
        Ok(dam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ORIGIN: Cell = Cell {
        x: -10,
        y: 16000,
        z: 13,
    };

    #[test]
    fn breach_is_a_solid_edit_and_mid_flood_restart_is_exact() {
        let mut dam = Dam::new(ORIGIN).unwrap();
        for _ in 0..6 {
            let intact = dam.step().unwrap();
            assert_eq!((intact.downstream, intact.escaped), (0, 0));
        }
        let before = dam.balance();
        assert!(dam.breach().unwrap() > 0);
        assert_eq!(dam.breach().unwrap(), 0);
        assert_eq!(before, dam.balance());
        for _ in 0..30 {
            dam.step().unwrap();
        }
        assert!(dam.balance().downstream > 0);
        let mut resumed = Dam::restore(&dam.snapshot()).unwrap();
        for _ in 0..90 {
            assert_eq!(dam.step().unwrap(), resumed.step().unwrap());
        }
        assert_eq!(dam.snapshot(), resumed.snapshot());
        assert_eq!(dam.balance().supplied, 0);
        assert!(dam.balance().escaped > 0);
        let mut world = World::new(3);
        dam.publish(&mut world);
        for (c, _) in cells(ORIGIN) {
            assert_eq!(
                world.material(c) == Material::Water,
                dam.simulation().water_at(c)
            );
        }
    }

    #[test]
    fn live_cut_uses_world_geometry_and_preserves_new_building_materials() {
        let mut world = World::new(3);
        let mut dam = Dam::new(ORIGIN).unwrap();
        dam.publish(&mut world);
        dam.step_published(&mut world).unwrap();
        let gate = at(ORIGIN, WALL, BED + 1, 5);
        let post = at(ORIGIN, WALL + 4, 1, 5);
        world.set_batch([(gate, Material::Air), (post, Material::Wood)]);
        dam.step_published(&mut world).unwrap();
        assert!(!dam.simulation().solid_at(gate));
        assert!(dam.simulation().solid_at(post));
        assert_eq!(world.material(post), Material::Wood);
    }

    #[test]
    fn source_is_metered_and_invalid_edits_preserve_state() {
        let mut dam = Dam::new(ORIGIN).unwrap();
        let saved = dam.snapshot();
        assert!(dam.set_solid(at(ORIGIN, 1, 4, 2), true).is_err());
        assert!(dam.set_supply(Some(f64::NAN)).is_err());
        assert_eq!(saved, dam.snapshot());
        assert!(Dam::restore(&saved[..saved.len() - 1]).is_err());
        dam.set_supply(Some(60.)).unwrap();
        let first = dam.step().unwrap();
        assert_eq!(first.supplied, 1);
        dam.set_supply(None).unwrap();
        assert_eq!(dam.step().unwrap().supplied, first.supplied);
    }
}
