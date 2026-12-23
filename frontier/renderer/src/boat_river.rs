//! Cache static ocean and river columns. Terrain or fluid edits can
//! split one column into disconnected runs, so sample those by depth.
use super::*;
use crate::voxel_waves::SeaColumn;
use frontier_world::{EditCursor, World};

// Outside the supported pose range, with headroom for depth scaling.
const DRY: f32 = -1e12;

#[derive(Clone, Copy)]
enum Column {
    Fixed(Head),
    Sea(SeaColumn),
    Highlands(SeaBand),
}

/// Static state for the four metres around sea level. Cache only probed
/// cells. The same X,Z can contain a shelf, a dry cave and an open ocean.
/// Wave phase never enters this cache and edits invalidate its whole slot.
#[derive(Default, Clone, Copy)]
struct SeaBand {
    known: u64,
    natural: u64,
    air: u64,
    wet: u64,
}

impl SeaBand {
    fn material(&mut self, w: &World, c: Cell, head: i64) -> Material {
        let bit = if (-32..32).contains(&c.y) { 1u64 << (c.y + 32) } else { 0 };
        if bit == 0 || self.known & bit == 0 {
            let base = w.material(c);
            self.known |= bit;
            if matches!(base, Material::Air | Material::Water) && !w.has_cell_override(c) {
                self.natural |= bit;
                return if c.y < head { Material::Water } else { Material::Air };
            }
            if base == Material::Water { self.wet |= bit; }
            if base == Material::Air { self.air |= bit; }
            return base;
        }
        if self.natural & bit != 0 {
            if c.y < head { Material::Water } else { Material::Air }
        } else if self.wet & bit != 0 {
            Material::Water
        } else if self.air & bit != 0 {
            Material::Air
        } else {
            Material::Stone // all other samples stop the connected run
        }
    }

    fn sample(&mut self, w: &World, c: Cell, head: i64) -> (f32, bool) {
        let at = |y| Cell { y, ..c };
        let mut y = c.y;
        match self.material(w, c, head) {
            Material::Water => {
                // A submerged hull can sink far below the coupled slab.
                // Jump static runs below both the crest and the datum.
                if y < head.min(0) - 32 {
                    let end = w.column(c.x, c.z).water_top(y).unwrap_or(y + 1);
                    y = (end - 1).min(head.min(0) - 1);
                }
                y += 1;
                while self.material(w, at(y), head) == Material::Water {
                    if y >= head.max(0) {
                        y = w.column(c.x, c.z).water_top(y).unwrap_or(y + 1);
                        break;
                    }
                    y += 1;
                }
            }
            Material::Air => {
                // Match the legacy three-cell oar blade's partial immersion.
                match self.material(w, at(y - 1), head) {
                    Material::Water => (),
                    Material::Air if self.material(w, at(y - 2), head) == Material::Water => y -= 1,
                    _ => return (DRY, false),
                }
            }
            _ => return (DRY, false),
        }
        (y as f32 * E, y == head && !w.has_cell_override(at(y - 1)))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Head {
    Dry,
    Stage(i16),
    Edited,
}

impl Head {
    #[inline]
    pub(super) fn sample(self, w: Option<&World>, c: Cell, y: f64) -> f32 {
        match self {
            Self::Dry => DRY,
            Self::Stage(h) => f32::from(h) * E,
            Self::Edited => Self::native_head(w.unwrap(), c, y),
        }
    }

    // An edit disables analytical waves for this column, but does not
    // erase intact water. Resolve the run touching this particular probe.
    // A three-cell blade can still be partially immersed two air cells
    // above the head. Never reach through a solid or another liquid run.
    fn native_head(w: &World, c: Cell, y: f64) -> f32 {
        let col = w.column(c.x, c.z);
        let y = Cell::from_meters([0., y, 0.]).y;
        match col.material(y) {
            Material::Water => col.water_top(y).map_or(DRY, |h| h as f32 * E),
            Material::Air if col.material(y - 1) == Material::Water => y as f32 * E,
            Material::Air if col.material(y - 1) == Material::Air
                && col.material(y - 2) == Material::Water => (y-1) as f32 * E,
            _ => DRY,
        }
    }
}

fn slot(c: Cell) -> usize {
    (c.x as usize & 127) + 128 * (c.z as usize & 127)
}

#[derive(Default)]
pub(super) struct Channel {
    source: Option<World>,
    stage: i64,
    current: Option<([i64; 2], u64, Vec3)>,
    columns: Vec<Option<(i64, i64, Column)>>,
    limit: i32,
    cursor: Option<(u64, EditCursor)>,
}

impl Channel {
    pub(super) fn observe(&mut self, w: &World, stage: i64, limit: i32) {
        // Only the legacy coast certificate depends on wave amplitude.
        let limit = if w.is_highlands() { 0 } else { limit };
        if self.stage != stage
            || self.limit != limit
            || self
                .source
                .as_ref()
                .is_none_or(|old| !w.shares_source_lineage(old))
        {
            self.source = Some(w.clone());
            self.stage = stage;
            self.limit = limit;
            self.current = None;
            self.columns.resize(128 * 128, None);
            self.columns.fill(None);
        } else if let Some((revision, cursor)) = &self.cursor {
            if *revision == w.revision() {
                return;
            }
            // Invalidate touched columns, including edits reverted on a
            // divergent branch. Evicted journal history requires a full reset.
            if let Some(changed) = w.edit_candidates(cursor) {
                for c in changed {
                    self.columns[slot(c)] = None;
                }
            } else {
                self.columns.fill(None);
            }
        }
        self.cursor = Some((w.revision(), w.edit_cursor()));
    }

    pub(super) fn highlands_sample(&mut self, w: &World, c: Cell, top: i16) -> (f32, bool) {
        let entry = &mut self.columns[slot(c)];
        if !matches!(entry, Some((x, z, Column::Highlands(_))) if *x == c.x && *z == c.z) {
            *entry = Some((c.x, c.z, Column::Highlands(SeaBand::default())));
        }
        let Some((_, _, Column::Highlands(band))) = entry else { unreachable!() };
        band.sample(w, c, i64::from(top))
    }

    pub(super) fn head(&mut self, w: &World, field: &Field, c: Cell) -> Head {
        if w.is_highlands() {
            // Cache the undisturbed ocean plane per integration batch.
            // highlands_sample clips it at the actual depth of every probe.
            return Head::Stage(field.displacement(c.x, c.z) as i16);
        }
        let entry = &mut self.columns[slot(c)];
        let column = match *entry {
            Some((x, z, col)) if x == c.x && z == c.z => col,
            _ => {
                let col = Self::resolve(w, field, c, self.stage);
                *entry = Some((c.x, c.z, col));
                col
            }
        };
        match column {
            Column::Highlands(_) => unreachable!("source changes invalidate the channel"),
            Column::Fixed(h) => h,
            Column::Sea(col) => {
                let (bed, top) = col.level(field, c, 0);
                if top > bed {
                    Head::Stage(top as i16)
                } else {
                    Head::Dry
                }
            }
        }
    }

    fn resolve(w: &World, field: &Field, c: Cell, stage: i64) -> Column {
        if stage == 0 {
            if let Some(sea) = SeaColumn::resolve(w, field.limit(), c) {
                return Column::Sea(sea);
            }
        }
        if (w.terrain_edits().len() != 0 || w.fluid_edits().len() != 0)
            && !w
                .edit_boundaries_in_columns([c.x, c.z], [c.x + 1, c.z + 1])
                .is_empty()
        {
            return Column::Fixed(Head::Edited);
        }
        if stage == 0 {
            return Column::Fixed(Head::Dry);
        }
        let col = w.column(c.x, c.z);
        let top = col.terrain_column().and_then(|base| {
            if base.visible_top.abs_diff(stage) > 16 || base.visible_top <= base.ground_top {
                return None;
            }
            let top = col.water_top(base.visible_top - 1)?;
            (!col.material(top).is_blocking()).then_some(top)
        });
        Column::Fixed(top.map_or(Head::Dry, |h| Head::Stage(h as i16)))
    }

    // The generated channel flow is constant within a native column.
    // Only reuse that term. The moving wake is sampled at every site.
    pub(super) fn current(&mut self, w: &World, p: DVec3, stage: f64) -> Vec3 {
        let c = Cell::from_meters(p.to_array());
        let key = [c.x, c.z];
        if let Some((at, level, velocity)) = self.current {
            if at == key && level == stage.to_bits() {
                return velocity;
            }
        }
        let velocity = crate::medium::Water {
            world: w,
            surface: None,
        }
        .current(p, stage);
        self.current = Some((key, stage.to_bits(), velocity));
        velocity
    }
}

impl Boat {
    pub fn stage(&self) -> f64 {
        self.start.y
    }

    pub(super) fn highlands_start() -> DVec3 {
        let [x, z] = crate::aircraft::highlands_runway().center_m();
        DVec3::new(x, 0., z + 25.)
    }

    pub fn launch_highlands(&mut self, world: &World) -> crate::Result<()> {
        let strip = world.fbm_terrain().and_then(|t| t.dirt_runway()).ok_or("Missing Highlands strip")?;
        let p = Self::highlands_start();
        if world.seed()!=8 || !world.is_highlands() || strip.center_m()!=[p.x,p.z-25.] {
            return Err("Wrong Highlands airfield".into());
        }
        for dx in -3..=3 {
            for dz in -3..=3 {
                let c = Cell::from_meters([p.x + dx as f64, -0.5, p.z + dz as f64]);
                if !world.contains_water(c) || world.material(Cell { y: 2, ..c }).is_blocking() {
                    return Err("Highlands boat launch obstructed".into());
                }
            }
        }
        self.set_launch(p, Quat::IDENTITY);
        Ok(())
    }

    pub fn launch_river(&mut self, world: &World) -> crate::Result<()> {
        if !self.trial() || world.seed() != 19 {
            return Err("River trial requires the seed 19 channel".into());
        }
        // Search around the surveyed pool below the waterfall. Confirm clearance
        // over the footprint, including the propulsive blades.
        let lip = Cell::from_meters([1862.4, 140.625, 3665.84]);
        for radius in 0_i64..=12 {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    if dx.abs().max(dz.abs()) != radius {
                        continue;
                    }
                    let (x, z) = (lip.x + dx * 32, lip.z + dz * 32);
                    let Some(base) = world.column(x, z).terrain_column() else {
                        continue;
                    };
                    let head = base.visible_top;
                    if head.abs_diff(lip.y) > 160 || head - base.ground_top < 9 {
                        continue;
                    }
                    if !(-29..=29).all(|k| {
                        (-16..=16).all(|j| {
                            let col = world.column(x + j, z + k);
                            col.terrain_column().is_some_and(|b| {
                                b.visible_top.abs_diff(head) <= 1 && head - b.ground_top >= 8
                            }) && col.material(head - 2) == Material::Water
                                && !col.material(head + 1).is_blocking()
                        })
                    }) {
                        continue;
                    }
                    let p = DVec3::new(x as f64 + 0.5, head as f64, z as f64 + 0.5) * f64::from(E);
                    self.set_launch(p, Quat::IDENTITY);
                    return Ok(());
                }
            }
        }
        Err("No clear river reach".into())
    }

    #[cfg(test)]
    pub(crate) fn river_trial(world: &World) -> (Self, crate::mining::Mining) {
        let (mut boat, pieces) = Self::configured(false, true);
        boat.launch_river(world).unwrap();
        let mut models = crate::mining::Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, world.seed());
        (boat, models)
    }
}

#[test]
fn edited_column_samples_the_water_run_at_each_hull_probe() {
    let mut world = World::new(7);
    // Above the dry trench, build two suspended layers with an air gap.
    let cell = |y| Cell { x: 60, y, z: -30 };
    let mut channel = Channel::default();
    let field = Field::default();
    let mut query = |w: &World| {
        channel.observe(w, 0, field.limit());
        channel.head(w, &field, cell(0))
    };
    assert!(matches!(query(&world), Head::Dry));
    world.set_fluid_occupancy([-6, -5, -2, -1].map(|y| (cell(y), true)));
    let head = query(&world);
    let sample = |y: f64| head.sample(Some(&world), cell(0), y * f64::from(E));
    assert_eq!(sample(-5.5), -4. * E);
    assert_eq!(sample(-3.75), -4. * E); // partial immersion
    // A three-cell blade reaches into the gap where a hull voxel is dry.
    let blade_head = sample(-2.75);
    assert_eq!(blade_head, -4. * E);
    let wet = |size: f32| ((blade_head + 2.75 * E) / (size * E) + 0.5).clamp(0., 1.);
    assert_eq!(wet(1.), 0.);
    assert!(wet(3.) > 0.);
    assert_eq!(sample(3.), DRY);
    assert_eq!(sample(-0.5), 0.);
    world.set_fluid_occupancy([(cell(-1), false)]);
    assert_eq!(
        query(&world).sample(Some(&world), cell(0), -1.5 * f64::from(E)),
        -E
    );
}


#[test]
fn highlands_shared_hull_stays_afloat_and_rechecks_edited_layers() {
    let mut world = crate::highlands::airfield(8, crate::aircraft::highlands_runway());
    let (mut boat, _) = Boat::configured(false, true);
    boat.launch_highlands(&world).unwrap();
    let mut sea = crate::voxel_waves::Surface::default();
    sea.observe(&world);
    for _ in 0..120 {
        boat.advance_on(&world, &sea, Vec3::ZERO, 1. / 60., [0.; 2]);
    }
    assert!(boat.elapsed > 1.9 && boat.position().y.abs() < 0.5);
    let origin = Cell::from_meters(Boat::highlands_start().to_array());
    let at = |y| Cell { y, ..origin };
    let mut ch = Channel::default();
    let mut sample = |world: &World, probe, plane| {
        ch.observe(world, 0, 8);
        ch.highlands_sample(world, at(probe), plane).0
    };
    // A crest and a trough pass the same native cells without invalidating
    // terrain. A new low ceiling splits the water at the edited voxel.
    assert_eq!(sample(&world, -3, 2), 2. * E);
    assert_eq!(sample(&world, -3, -1), -E);
    world.set(at(-2), Material::Stone);
    assert_eq!(sample(&world, -3, 2), -2. * E);
    assert_eq!(sample(&world, -2, 2), DRY);
    assert_eq!(sample(&world, -1, 2), 2. * E);
    world.set_fluid_occupancy([(at(-1), false)]);
    assert_eq!(sample(&world, -1, 2), DRY);
}
