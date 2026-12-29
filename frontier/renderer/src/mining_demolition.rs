//! Playable construction and demolition range. The replay uses the same
//! native blueprint, terrain, bond transfer, blast and contact paths as play.
use super::*;
use frontier_world::construction::{Blueprint, QuarterTurn};

#[path = "mining_range_ui.rs"]
mod range_ui;
pub(crate) use range_ui::{hangar_requested, requested, RangeInfo};

pub(crate) fn checkpoint(world: &World) -> Option<std::path::PathBuf> {
    let key = session::earth_checkpoint_key(world)?;
    Some(
        std::path::Path::new("output/earth-play")
            .join(format!("demolition-{}-{key:016x}.bin", world.seed())),
    )
}

const TRIGGER: u64 = 24;

pub(super) struct Trial {
    charge: DVec3,
    placed: usize,
    scripted: bool,
    fired: bool,
    first_release: Option<u64>,
    peak_bodies: usize,
    peak_active: usize,
    first_center: Option<(u64, f64)>,
    drop_m: f64,
    direct_ms: f64,
}

impl Trial {
    pub(super) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "placed": self.placed,
            "scripted": self.scripted,
            "cut_frame": self.fired.then_some(TRIGGER),
            "first_release": self.first_release,
            "peak_bodies": self.peak_bodies,
            "peak_active": self.peak_active,
            "largest_piece_drop_m": self.drop_m,
            "direct_ms": self.direct_ms,
        })
    }
}

// Build a pier with masonry feet, a timber deck, open windows, a pitched
// stone roof and a ridge. Half-open boxes are in native cell coordinates.
// Nothing is anchored artificially or assigned an animation or break line.
fn lookout() -> Result<Blueprint, frontier_world::construction::ConstructionError> {
    use Material::{Sand, Stone, Wood};
    let mut cells = HashMap::new();
    let mut fill = |[x0, y0, z0]: [i64; 3], [x1, y1, z1]: [i64; 3], m| {
        for x in x0..x1 {
            for y in y0..y1 {
                for z in z0..z1 {
                    cells.insert(Cell { x, y, z }, m);
                }
            }
        }
    };
    for x in [-9, 9] {
        for z in [-9, 9] {
            fill([x - 3, 0, z - 3], [x + 4, 6, z + 4], Stone);
            fill([x - 2, 6, z - 2], [x + 3, 8, z + 3], Sand);
            fill([x - 1, 8, z - 1], [x + 2, 42, z + 2], Wood);
            for i in 0..8 {
                let dx = x - x.signum() * i;
                let dz = z - z.signum() * i;
                fill([dx, 29 + i, z], [dx + 1, 32 + i, z + 1], Wood);
                fill([x, 29 + i, dz], [x + 1, 32 + i, dz + 1], Wood);
            }
        }
    }
    for i in [-9, 9] {
        fill([-15, 37, i - 1], [16, 40, i + 2], Wood);
        fill([i - 1, 40, -15], [i + 2, 42, 16], Wood);
        fill([i - 1, 68, -16], [i + 2, 70, 17], Wood);
    }
    fill([-17, 42, -17], [18, 44, 18], Wood);
    for j in [-13, 13] {
        for i in [-13, 0, 13] {
            fill([i - 1, 44, j - 1], [i + 2, 70, j + 2], Wood);
            fill([j - 1, 44, i - 1], [j + 2, 70, i + 2], Wood);
        }
        for i in [-10, -7, -4, 4, 7, 10] {
            fill([i, 44, j], [i + 1, 53, j + 1], Wood);
            fill([j, 44, i], [j + 1, 53, i + 1], Wood);
        }
        for y in [52, 66] {
            fill([-15, y, j - 1], [16, y + 2, j + 2], Sand);
            fill([j - 1, y, -15], [j + 2, y + 2, 16], Sand);
        }
        for x in -14_i64..=14 {
            fill([x, 68, j], [x + 1, 77 - x.abs() / 2, j + 1], Wood);
        }
    }
    for x in -18_i64..=18 {
        let y = 77 - x.abs() / 2;
        fill([x, y, -18], [x + 1, y + 2, 19], Stone);
    }
    fill([-1, 79, -19], [2, 81, 20], Sand);
    Blueprint::new(cells.into_iter().collect())
}

impl Mining {
    pub(crate) fn setup_demolition(
        &mut self,
        world: &mut World,
        camera: &mut Camera,
        scripted: bool,
    ) -> crate::Result<()> {
        let site = world
            .fbm_terrain()
            .and_then(|t| t.dirt_runway())
            .ok_or("Demolition needs a level native construction site")?;
        let [x, z] = site.center_m();
        let origin = Cell::from_meters([x, site.height_m(), z]);
        let preview = lookout()?.preview_place(world, origin, QuarterTurn::Zero)?;
        let cells = preview.commit(world)?;
        let placed = cells.len();
        self.terrain_changed(world, cells, Vec3::ZERO);
        self.finish_pending(world)?;
        if !self.detached.is_empty() {
            return Err("The construction detached before the experiment".into());
        }
        let base = center(origin);
        camera.position = base + DVec3::new(-3.4, 2.1, -6.7);
        let dir = (base + DVec3::Y * 2.35 - camera.position).normalize();
        camera.yaw = dir.x.atan2(dir.z) as f32;
        camera.pitch = dir.y.asin() as f32;
        self.demolition = Some(Trial {
            charge: center(offset(origin, IVec3::new(-2, 13, -2))),
            placed,
            scripted,
            fired: false,
            first_release: None,
            peak_bodies: 0,
            peak_active: 0,
            first_center: None,
            drop_m: 0.,
            direct_ms: 0.,
        });
        eprintln!("Earth demolition range: {placed} native voxels. F4 triggers the base charge. G throws. 0 selects the box tool. K sets corners.");
        Ok(())
    }

    // The range remote is a practice tool. Its target stays at the same
    // foundation even after rebuilding or loading a manual checkpoint.
    pub(crate) fn range_remote(&mut self, world: &mut World, flight: Option<&mut FlightScene<'_>>) {
        if !self.bomb.ready() {
            return;
        }
        if let Some(point) = self.hangar_point() {
            self.blast_at_strength_in(world, point, 125, flight, None);
            return;
        }
        if let Some(site) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
            let [x, z] = site.center_m();
            let origin = Cell::from_meters([x, site.height_m(), z]);
            let point = center(offset(origin, IVec3::new(-2, 13, -2)));
            self.blast_at_strength(world, point, bomb::strength());
        }
    }

    fn orbit(center: DVec3, camera: &mut Camera, seconds: f64) {
        let a = std::f64::consts::PI * (seconds / 10. - 0.8);
        camera.position = center + DVec3::new(24. * a.sin(), 8., 24. * a.cos());
        camera.yaw = (center.x - camera.position.x).atan2(center.z - camera.position.z) as f32;
        camera.pitch = 0.;
    }

    pub(crate) fn live_range_step(
        &mut self,
        world: &mut World,
        step: u64,
        camera: &mut Camera,
        flight: &mut FlightScene<'_>,
    ) -> crate::Result<()> {
        let center = self.hangar_center().ok_or("Missing hangar layout")?;
        let hz = crate::physics::HZ / crate::physics::VEHICLE;
        Self::orbit(center, camera, step as f64 / hz as f64);
        // Use the film's 60 Hz timestamps for the common audit, even though
        // live presentation can contain any number of vehicle steps.
        self.hangar_step(world, 60 * step / hz, Some(flight), false)
    }

    pub(crate) fn range_frame(
        &mut self,
        world: &mut World,
        frame: u64,
        camera: &mut Camera,
        flight: &mut FlightScene<'_>,
    ) -> crate::Result<()> {
        if let Some(center) = self.hangar_center() {
            // 20 s per revolution at 60 fixed presentations per second.
            Self::orbit(center, camera, frame as f64 / 60.);
            self.hangar_frame(world, frame, Some(flight))?;
        } else {
            self.demolition_frame(world, frame);
            // Remove worker scheduling from the scripted first contact.
            // F4 in live play keeps the ordinary asynchronous poll.
            if frame == TRIGGER && self.demolition.as_ref().is_some_and(|t| t.fired) {
                self.finish_pending(world)?;
            }
        }
        Ok(())
    }

    pub(crate) fn demolition_frame(&mut self, world: &mut World, frame: u64) {
        let Some(trial) = &mut self.demolition else {
            return;
        };
        if !trial.scripted {
            return;
        }
        if frame == TRIGGER && !trial.fired {
            trial.fired = true;
            let point = trial.charge;
            let start = Instant::now();
            self.blast_at_strength(world, point, 1);
            self.demolition.as_mut().unwrap().direct_ms = start.elapsed().as_secs_f64() * 1e3;
            return;
        }
        if !trial.fired || self.detached.is_empty() {
            return;
        }
        trial.peak_bodies = trial.peak_bodies.max(self.detached.len());
        trial.peak_active = trial
            .peak_active
            .max(self.detached.iter().filter(|b| !b.sleeping()).count());
        trial.first_release.get_or_insert(frame);
        let &mut (id, height) = trial.first_center.get_or_insert_with(|| {
            let b = self
                .detached
                .iter()
                .max_by_key(|b| b.native_cells())
                .unwrap();
            (b.id, b.world_pose().0.y)
        });
        if let Some(b) = self.detached.iter().find(|b| b.id == id) {
            trial.drop_m = trial.drop_m.max(height - b.world_pose().0.y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlands_lookout_is_built_then_released_and_reloadable() {
        let fresh = || frontier_habitat::airfield(44, crate::aircraft::highlands_runway());
        let mut world = fresh();
        let mut mining = Mining::new(false);
        let mut camera = Camera::fixture();
        mining
            .setup_demolition(&mut world, &mut camera, true)
            .unwrap();
        let placed = mining.demolition.as_ref().unwrap().placed;
        assert!(placed > 10_000 && mining.detached.is_empty());
        mining.demolition_frame(&mut world, TRIGGER);
        mining.finish_pending(&mut world).unwrap();
        mining.demolition_frame(&mut world, TRIGGER + 1);
        assert!(
            mining
                .detached
                .iter()
                .map(|b| b.native_cells())
                .sum::<usize>()
                > placed / 2
        );
        let body = mining
            .detached
            .iter()
            .max_by_key(|b| b.native_cells())
            .unwrap();
        let high = body.world_pose().0.y;
        let bytes = session::encode(&world, &mining, &mut Default::default()).unwrap();
        let (mut scene, mut saved, _) =
            session::load(fresh(), false, vec![], Some(&bytes)).unwrap();
        assert!(scene.terrain_edits().eq(world.terrain_edits()));
        assert_eq!(saved.detached.len(), mining.detached.len());
        assert_eq!(saved.fractures.len(), mining.fractures.len());
        for _ in 0..20 {
            saved.advance(&mut scene, camera, false, 1. / 60.);
        }
        let b = saved
            .detached
            .iter()
            .max_by_key(|b| b.native_cells())
            .unwrap();
        assert!(b.world_pose().0.y < high - 0.2);
    }
}
