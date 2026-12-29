//! Trial transition between the seat and the ordinary character controller.
use super::{mining::Mining, rowboat::Boat, walking, Viewer};
use frontier_world::World;
use glam::DVec3;

fn exit(boat: &mut Boat, models: &mut Mining, world: &World) -> Option<(DVec3, DVec3)> {
    let model = models.detached.first_mut()?;
    let (pivot, rotation) = boat.poses()[0];
    model.set_model_pose(pivot, rotation);
    let hull = model.model_collider();
    for side in [-1., 1.] {
        let eye = boat.exit_eye(side);
        if !eye.is_finite()
            || walking::aabb_blocked(eye.to_array(), |cell| {
                hull.material(cell)
                    .unwrap_or_else(|| world.blocking_material(cell))
            })
        {
            continue;
        }
        if let Some(speed) = boat.disembark(eye) {
            return Some((eye, speed));
        }
    }
    None
}

// Search above the middle thwart in the same world-cell grid as walking.
// Require actual timber below the feet, then check the whole head clearance.
fn stand(boat: &mut Boat, models: &mut Mining, world: &World) -> Option<(DVec3, DVec3)> {
    let model = models.detached.first_mut()?;
    let (pivot, rotation) = boat.poses()[0];
    model.set_model_pose(pivot, rotation);
    let hull = model.model_collider();
    let seat = boat.standing_origin();
    let step = frontier_world::voxel_size();
    for dy in -2..=6 {
        let floor = ((seat.y / step).ceil() + f64::from(dy)) * step;
        let eye = seat.with_y(floor + walking::EYE_HEIGHT);
        // A tilted or yawed thwart can have its highest support under
        // the edge of a foot, one native row above the cell at the centre.
        if !walking::aabb_blocked((eye-DVec3::Y*(0.5*step)).to_array(), |c|
            hull.material(c).unwrap_or(frontier_world::Material::Air)) {
            continue;
        }
        if walking::aabb_blocked(eye.to_array(), |c| {
            hull.material(c)
                .unwrap_or_else(|| world.blocking_material(c))
        }) {
            continue;
        }
        return Some((eye, boat.disembark(eye)?));
    }
    None
}

pub(super) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::physics::enabled()
        && *ENABLED
            .get_or_init(|| crate::flags::enabled("FRONTIER_BOARDING", false))
}

impl Viewer {
    pub(super) fn sync_carried_load(&mut self) {
        if let Some((boat, _)) = &mut self.game.rowing {
            boat.set_carried_kg(self.game.mining.as_ref().map_or(0., Mining::carried_kg));
        }
    }

    pub(super) fn stand_or_sit(&mut self) {
        self.sync_carried_load();
        let Some((boat, models)) = &mut self.game.rowing else {
            return;
        };
        if !enabled() || !boat.trial() {
            return;
        }
        if !boat.aboard() {
            self.change_seat();
            return;
        }
        let Some((eye, speed)) = stand(boat, models, &self.game.world) else {
            eprintln!("No clear standing space over the middle seat");
            return;
        };
        let forward = (boat.poses()[0].1 * glam::Vec3::Z).as_dvec3();
        self.game.camera.set_explicit_pose(
            Some(eye.to_array()),
            Some((eye + forward.with_y(-0.28)).to_array()),
        );
        self.set_walking(true);
        self.game.walking.leave_seat(eye.to_array(), speed.to_array());
        self.keys.clear();
        self.pointer = None;
    }

    pub(super) fn seat_replay(&mut self) -> crate::Result<()> {
        // Normal controls, no pose changes outside the seat transition.
        let seconds = self.game.rowing.as_ref().unwrap().0.elapsed;
        let aboard = seconds >= 4.;
        if seconds >= 2. && self.game.rowing.as_ref().unwrap().0.aboard() != aboard {
            self.change_seat();
            if self.game.rowing.as_ref().unwrap().0.aboard() != aboard {
                return Err("Seat transition failed during scripted trial".into());
            }
            eprintln!("Boarding trial at {seconds:.3} s, aboard={aboard}");
        }
        Ok(())
    }

    pub(super) fn change_seat(&mut self) {
        self.sync_carried_load();
        let Some((boat, models)) = self.game.rowing.as_mut() else {
            return;
        };
        if !boat.trial() || !enabled() {
            return;
        }
        if boat.aboard() {
            let Some((eye, speed)) = exit(boat, models, &self.game.world) else {
                eprintln!("No clear space alongside the boat");
                return;
            };
            // Face the gunwale with the horizon in view when the rider
            // settles into the water, instead of looking at their feet.
            let aim = boat.position().with_y(eye.y);
            self.game.camera
                .set_explicit_pose(Some(eye.to_array()), Some(aim.to_array()));
            self.set_walking(true);
            self.game.walking.leave_seat(eye.to_array(), speed.to_array());
        } else {
            let eye = self
                .game.walking
                .physical_eye()
                .map(DVec3::from_array)
                .unwrap_or(self.game.camera.position);
            if !boat.reboard(eye, DVec3::from_array(self.game.walking.velocity())) {
                eprintln!("Move alongside the upright boat to board");
                return;
            }
            self.set_walking(false);
        }
        self.keys.clear();
        self.pointer = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walking::WalkingCamera;
    use frontier_world::{Cell, Material};
    use glam::Vec3;

    #[test]
    fn pack_load_moves_between_the_seat_and_standing_contact_once() {
        if !crate::physics::enabled() {
            return;
        }
        let (mut b, _) = Boat::configured(false, true);
        let mut ocean = crate::ocean::Ocean::default();
        ocean.advance(b.position(), 7, 1. / 30., |_| glam::Vec2::ZERO);
        b.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        let dry = b.contact_site(b.position()).inverse_mass.recip();
        b.set_carried_kg(16.);
        let loaded = b.contact_site(b.position()).inverse_mass.recip();
        assert!((loaded - dry - 16.).abs() < 0.001);
        assert!(b.walk_speed_factor() < 1.);
        let bytes = b.encode(&ocean).unwrap();
        let (mut b, mut models, _) = Boat::decode(&bytes).unwrap();
        assert_eq!(loaded, b.contact_site(b.position()).inverse_mass.recip());
        let mut world = World::new(7);
        let p = Cell::from_meters(b.standing_origin().to_array());
        let mut clear = Vec::new();
        for x in -6..=6 {
            for z in -6..=6 {
                for y in -2..=35 {
                    clear.push((
                        Cell {
                            x: p.x + x,
                            y: p.y + y,
                            z: p.z + z,
                        },
                        Material::Air,
                    ));
                }
            }
        }
        world.set_batch(clear);
        let (eye, v) = stand(&mut b, &mut models, &world).expect("free seat");
        assert!((loaded - b.contact_site(b.position()).inverse_mass.recip() - 101.).abs() < 0.001);
        assert!(b.reboard(eye, v));
        assert_eq!(loaded, b.contact_site(b.position()).inverse_mass.recip());
    }

    #[test]
    fn step_into_water_swim_and_return_to_a_live_hull() {
        if !crate::physics::enabled() {
            return;
        }
        let (mut boat, pieces) = Boat::configured(false, true);
        let mut models = Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, 7);
        let field = crate::ocean::Field::default();
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let mut world = World::from_fbm_terrain(
            FbmTerrain::new(
                7,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail(),
        );
        for _ in 0..70 {
            boat.advance(&field, Vec3::ZERO, 1. / 60., [0.; 2]);
        }
        let blocked: Vec<_> = [-1., 1.]
            .map(|side| Cell::from_meters(boat.exit_eye(side).to_array()))
            .into_iter()
            .collect();
        for &cell in &blocked {
            world.set(cell, Material::Stone);
        }
        assert!(exit(&mut boat, &mut models, &world).is_none());
        assert!(boat.aboard());
        for &cell in &blocked {
            world.set(cell, Material::Air);
        }
        let (eye, speed) = exit(&mut boat, &mut models, &world).expect("clear gunwale");
        let mut walker = WalkingCamera::default();
        walker.leave_seat(eye.to_array(), speed.to_array());
        let mut p = eye.to_array();
        for _ in 0..120 {
            boat.advance(&field, Vec3::ZERO, 1. / 60., [0.; 2]);
            let (pivot, rot) = boat.poses()[0];
            let model = &mut models.detached[0];
            model.set_model_pose(pivot, rot);
            let hull = model.model_collider();
            let pos = DVec3::from_array(p);
            let stage = crate::play_water::surface(&world, pos, pos.y - walking::EYE_HEIGHT);
            walker.water_input(stage, false, [0.; 2]);
            p = walker.advance_presented_sampled(p, [0.; 2], false, 1. / 60., false, |cell| {
                hull.material(cell)
                    .unwrap_or_else(|| world.blocking_material(cell))
            });
            assert!(!walking::aabb_blocked(p, |cell| hull
                .material(cell)
                .unwrap_or(Material::Air)));
        }
        assert!(walker.wet_fraction() > 0.7);
        assert!(boat.reboard(DVec3::from_array(p), DVec3::from_array(walker.velocity())));
        assert!(boat.aboard());
    }
}
