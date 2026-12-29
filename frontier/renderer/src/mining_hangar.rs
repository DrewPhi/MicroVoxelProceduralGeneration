//! Native runway hangar. All standing material goes through Blueprint,
//! and the blocks enter the same rigid-body system as released timber.
use super::*;
use crate::falling_body::FallingBody;
use frontier_world::{
    construction::{Blueprint, QuarterTurn},
    mechanics::density,
    tree_felling::DetachedVoxelBody,
    vegetation::PlantVoxel,
    DirtRunway,
};

#[path = "mining_hangar_audit.rs"]
mod audit;
use audit::Audit;

const FRAME: u64 = 120;
const STANDING: usize = 413_696;
const BLOCKS: usize = 64;
const LOOSE: usize = BLOCKS * 8;
const STATIONS: [i32; 8] = [-56, -40, -24, -8, 8, 24, 40, 56];
const ORIGIN: IVec3 = IVec3::new(0, 256, 0);

fn kg(cells: usize) -> f64 {
    cells as f64 * density(Material::Wood) * voxel_size().powi(3)
}

fn coords(c: Cell) -> IVec3 {
    IVec3::new(c.x as i32, c.y as i32, c.z as i32)
}

fn stations() -> impl Iterator<Item = (i32, i32)> {
    STATIONS
        .into_iter()
        .flat_map(|j| STATIONS.into_iter().map(move |i| (i, j)))
}

#[derive(Clone, Copy)]
struct Layout {
    floor: Cell,
    across: IVec3,
    along: IVec3,
    turn: QuarterTurn,
}

impl Layout {
    fn at(strip: DirtRunway, parked: Camera) -> crate::Result<Self> {
        let axis = if strip.along_x() { IVec3::X } else { IVec3::Z };
        let facing = parked.direction().dot(axis.as_vec3());
        if !facing.is_finite() || facing.abs() < 0.98 {
            return Err("Hangar needs a plane aligned with the runway".into());
        }
        // Right-handed native frame. Local +Z follows the parked nose,
        // +Y is vertical and local +X is +Y cross +Z.
        let along = if facing < 0. { -axis } else { axis };
        let across = IVec3::Y.cross(along);
        let turn = match (along.x, along.z) {
            (1, _) => QuarterTurn::Three,
            (-1, _) => QuarterTurn::One,
            (_, 1) => QuarterTurn::Zero,
            _ => QuarterTurn::Two,
        };
        let floor = Cell::from_meters(parked.position.with_y(strip.height_m()).to_array());
        let layout = Self {
            floor,
            across,
            along,
            turn,
        };
        let ([x0, z0], [x1, z1]) = strip.native_bounds();
        for x in [-128, 127] {
            for z in [-63, 63] {
                let c = layout.at_local(IVec3::new(x, 0, z));
                if !(x0..x1).contains(&c.x) || !(z0..z1).contains(&c.z) {
                    return Err("Hangar extends beyond the graded native runway".into());
                }
            }
        }
        Ok(layout)
    }

    fn at_local(self, p: IVec3) -> Cell {
        offset(self.floor, self.across * p.x + IVec3::Y * p.y + self.along * p.z)
    }

    fn local(self, c: Cell) -> IVec3 {
        let d = IVec3::new(
            (c.x - self.floor.x) as i32,
            (c.y - self.floor.y) as i32,
            (c.z - self.floor.z) as i32,
        );
        IVec3::new(d.dot(self.across), d.y, d.dot(self.along))
    }

    fn grade(self) -> DVec3 {
        center(self.floor) - DVec3::Y * voxel_size() * 0.5
    }

    fn frame(self, camera: &mut Camera, scripted: bool) {
        let grade = self.grade();
        // Keep both front footings and the full roof in the initial
        // 60-degree view at standing height. The orbit has its own origin.
        let (eye, height) = if scripted {
            (grade + DVec3::new(0., 8., -24.), 7.)
        } else {
            (grade - self.along.as_dvec3() * 18.5 + DVec3::Y * 1.6875, 8.)
        };
        camera.set_explicit_pose(Some(eye.to_array()), Some((grade + DVec3::Y * height).to_array()));
        camera.roll = 0.;
    }

    fn charge(self) -> DVec3 {
        center(self.at_local(ORIGIN))
    }
}

fn cuboid([x, y, z]: [i32; 3], [w, h, d]: [i32; 3]) -> impl Iterator<Item = IVec3> {
    (x..x + w).flat_map(move |i| (y..y + h).flat_map(move |j| (z..z + d).map(move |k| IVec3::new(i, j, k))))
}

// One repeated bay fits the canonical blueprint limit. Neighbouring
// panels have a one-cell gutter. Every hanger touches its own beam.
fn bay() -> Result<Blueprint, frontier_world::construction::ConstructionError> {
    let mut cells = Vec::with_capacity(STANDING / 8);
    let mut add = |p| cells.push((offset(Cell::default(), p), Material::Wood));
    for x in [-128, 120] {
        cuboid([x, 0, -4], [8, 256, 8]).for_each(&mut add);
    }
    cuboid([-128, 256, -2], [256, 8, 4]).for_each(&mut add);
    for i in STATIONS {
        cuboid([i, 144, 0], [2, 112, 2]).for_each(&mut add);
        cuboid([i - 7, 140, -7], [15, 4, 15])
            .filter(|p| p.x != i - 4 || p.z != 0)
            .for_each(&mut add);
    }
    Blueprint::new(cells)
}

pub(super) struct Trial {
    layout: Layout,
    scripted: bool,
    fired: Option<Instant>,
    blocks: Vec<u64>,
    slept: u64,
    woke: u64,
    direct: usize,
    initial_mined: usize,
    first_release: Option<u64>,
    release_frame: Option<u64>,
    release_ms: Option<f64>,
    peak_active: usize,
    peak_bodies: usize,
    audit: Audit,
}

impl Trial {
    pub(super) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "scripted": self.scripted,
            "grade_m": self.layout.grade().to_array(),
            "across": self.layout.across.to_array(),
            "along": self.layout.along.to_array(),
            "standing": STANDING, "loose": LOOSE, "mass_kg": kg(STANDING + LOOSE),
            "sleeping_at_charge": self.slept.count_ones(),
            "blocks_woken": self.woke.count_ones(),
            "cut_frame": self.fired.map(|_| FRAME),
            "direct": self.direct,
            "first_release_frame": self.first_release,
            "full_release_frame": self.release_frame,
            "full_release_ms": self.release_ms,
            "peak_active":self.peak_active, "peak_bodies":self.peak_bodies,
            "audit":self.audit.report(),
        })
    }
}

impl Mining {
    pub(crate) fn setup_hangar(
        &mut self,
        world: &mut World,
        camera: &mut Camera,
        parked: Camera,
        scripted: bool,
    ) -> crate::Result<()> {
        if !world.is_highlands() || voxel_size() != 0.0625 {
            return Err("The hangar requires Earth at native resolution".into());
        }
        if scripted && world.seed() != 44 {
            return Err("The scripted hangar benchmark requires Earth seed 44".into());
        }
        if self.pending() || !self.detached.is_empty() || !self.fractures.is_empty() {
            return Err("The hangar needs an empty physics scene".into());
        }
        let strip = world
            .fbm_terrain()
            .and_then(|t| t.dirt_runway())
            .ok_or("Hangar requires the graded Earth runway")?;
        let layout = Layout::at(strip, parked)?;
        let row = bay()?;
        let mut audit = Audit::new(layout, &row)?;
        // Stage every row before publishing. The bay asset remains local
        // and immutable. No partial hangar survives a conflicting edit.
        let mut staged = world.clone();
        let mut cells = Vec::with_capacity(STANDING);
        for j in STATIONS {
            let origin = layout.at_local(IVec3::Z * j);
            let edit = row.preview_place(&staged, origin, layout.turn)?;
            cells.extend(edit.commit(&mut staged)?);
        }
        let mut pieces = Vec::with_capacity(BLOCKS);
        for (i, j) in stations() {
            let mut voxels = Vec::with_capacity(8);
            for p in cuboid([i + 4, 145, j], [2, 2, 2]) {
                let cell = layout.at_local(p);
                if staged.material(cell) != Material::Air {
                    return Err("A loose hangar block overlaps the standing scene".into());
                }
                voxels.push(PlantVoxel {
                    cell,
                    material: Material::Wood,
                    color: Material::Wood.color(),
                });
            }
            pieces.push(DetachedVoxelBody {
                pivot: voxels[0].cell,
                module: None,
                voxels,
            });
        }
        if cells.len() != STANDING || pieces.len() != BLOCKS || kg(STANDING + LOOSE) != 60_675. {
            return Err("Unexpected hangar geometry or native wood density".into());
        }
        audit.check_rest(&staged, layout)?;
        if !scripted {
            // Live edits can change the fixture before the player fires.
            // The reference flood is useful only for the scripted cut.
            audit.discard_reference();
        }
        *world = staged;
        self.terrain_changed(world, cells, Vec3::ZERO);
        self.finish_pending(world)?;
        if !self.detached.is_empty() {
            return Err("Standing hangar separated during initial support resolution".into());
        }
        self.ingest_detached(pieces, Vec3::ZERO, world.seed());
        let mut blocks: Vec<u64> = self.detached.iter().map(|b| b.id).collect();
        blocks.sort_unstable();
        if blocks.len() != BLOCKS
            || blocks.windows(2).any(|w| w[0] == w[1])
            || self
                .detached
                .iter()
                .any(|b| b.native_cells() != 8 || b.sleeping())
        {
            return Err("Hangar loose blocks did not enter as unique awake owners".into());
        }
        layout.frame(camera, scripted);
        self.hangar = Some(Trial {
            layout,
            scripted,
            fired: None,
            blocks,
            slept: 0,
            woke: 0,
            direct: 0,
            initial_mined: self.mined,
            first_release: None,
            release_frame: None,
            release_ms: None,
            peak_active: BLOCKS,
            peak_bodies: BLOCKS,
            audit,
        });
        Ok(())
    }

    pub(super) fn hangar_center(&self) -> Option<DVec3> {
        self.hangar.as_ref().map(|h| h.layout.grade())
    }

    pub(super) fn hangar_point(&self) -> Option<DVec3> {
        self.hangar.as_ref().map(|h| h.layout.charge())
    }

    // Called once at publication, before the first pose integration.
    pub(super) fn hangar_transfer(&mut self, start: usize) {
        let Some(t) = self
            .hangar
            .as_mut()
            .filter(|h| h.fired.is_some() && !h.audit.finished())
        else {
            return;
        };
        for body in &self.detached[start..] {
            t.audit.transfer(t.layout, body);
        }
    }

    pub(crate) fn hangar_frame(
        &mut self,
        world: &mut World,
        frame: u64,
        flight: Option<&mut FlightScene<'_>>,
    ) -> crate::Result<()> {
        self.hangar_step(world, frame, flight, true)
    }

    pub(super) fn hangar_step(
        &mut self,
        world: &mut World,
        frame: u64,
        flight: Option<&mut FlightScene<'_>>,
        barrier: bool,
    ) -> crate::Result<()> {
        let Some(t) = self.hangar.as_mut().filter(|h| h.scripted) else {
            return Ok(());
        };
        if frame == FRAME && t.fired.is_none() {
            let mut ids: Vec<_> = self.detached.iter().map(|b| b.id).collect();
            ids.sort_unstable();
            if ids != t.blocks || !self.bomb.ready() {
                return Err("Hangar ownership changed before scheduled charge".into());
            }
            for b in self.detached.iter().filter(|b| b.sleeping()) {
                t.slept |= 1 << t.blocks.binary_search(&b.id).unwrap();
            }
            t.audit.check_rest(world, t.layout)?;
            t.fired = Some(Instant::now());
            let point = t.layout.charge();
            self.blast_at_strength_in(world, point, 125, flight, None);
            // Publish the complete cut before this frame's actor step.
            // A fast support worker must not advance the panels a tick
            // sooner than a slow one or let a secondary hit enter the audit.
            if barrier {
                self.finish_pending(world)?;
            }
            if self.support.cutting {
                return Err("Scripted hangar charge did not fit the graded runway cut".into());
            }
        }
        let t = self.hangar.as_mut().unwrap();
        t.peak_bodies = t.peak_bodies.max(self.detached.len());
        t.peak_active = t
            .peak_active
            .max(self.detached.iter().filter(|b| !b.sleeping()).count());
        let Some(start) = t.fired else { return Ok(()) };
        if t.woke != t.slept {
            for b in self.detached.iter().filter(|b| !b.sleeping()) {
                if let Ok(i) = t.blocks.binary_search(&b.id) {
                    t.woke |= (1u64 << i) & t.slept;
                }
            }
        }
        if !t.audit.finished() {
            t.direct = self.mined.saturating_sub(t.initial_mined);
            if t.audit.panels() > 0 {
                t.first_release.get_or_insert(frame);
            }
            if t.audit.panels() == BLOCKS && t.release_frame.is_none() {
                t.release_frame = Some(frame);
                t.release_ms = Some(start.elapsed().as_secs_f64() * 1000.);
            }
            if !self.support.cutting && !self.support.active() && t.direct > 0 {
                t.audit.finish(world, t.layout, t.direct);
            }
        }
        t.audit.track(&self.detached);
        Ok(())
    }
}

#[cfg(test)]
#[path = "mining_hangar_tests.rs"]
mod tests;
