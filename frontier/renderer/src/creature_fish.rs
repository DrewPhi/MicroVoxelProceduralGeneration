//! Earth swimming uses current full occupancy. The ordinary solid-only
//! character cache intentionally erases water, so never sample it here.
use super::*;
use crate::collision_cache::BedPages;
use frontier_creatures::{
    swim::{self, Swimmer},
    Drive,
};

pub(super) struct Koi {
    pub swimmer: Swimmer,
    pub birth: u64,
    pub(super) center: DVec3,
    pub(super) right: DVec3,
    pub(super) forward: DVec3,
    pub(super) heading: f64,
    pub(super) flees: f64,
}
const START: f64 = -0.46;
fn orbit(forward: DVec3, right: DVec3, angle: f64) -> (DVec3, DVec3) {
    let (s, c) = angle.sin_cos();
    let offset = right * (0.88 * s) - forward * (0.57 * c) + DVec3::Y * (0.07 * s);
    let velocity = (right * (0.88 * c) + forward * (0.57 * s) + DVec3::Y * (0.07 * c)) * 0.8;
    (offset, velocity)
}
impl Koi {
    pub fn spawn(world: &World, camera: Camera, tick: u64, actors: &[Actor]) -> Option<Self> {
        let (forward, right) = basis(camera);
        let (offset, tangent) = orbit(forward, right, START);
        let heading = (-tangent.z).atan2(tangent.x);
        let seed = individual_seed(world.seed(), 0x6b6f69);
        let survey = RefCell::new(BedPages::default());
        let wet = |p: DVec3| {
            voxel_grid().checked_cell(p.to_array()).is_some_and(|c| {
                survey.borrow_mut().sample_with(c, || world.material(c)) == Material::Water
            })
        };
        let controller = blueprint::Controller::Swim;
        let mut rig = blueprint::configured(controller)
            .ok()?
            .map(|text| blueprint::model(controller, text, seed))
            .transpose()
            .ok()?;
        // Check the view ray first, then a few neighbouring depths. Do
        // not create a pond or move the player to make a spawn succeed.
        for (ahead, side) in [(2.32, -0.38), (2.5, 0.32), (1.84, -0.22), (3.05, -0.20)] {
            let aim = camera.position
                + forward * ahead
                + right * side
                + DVec3::Y * ((camera.pitch as f64).tan() * ahead).clamp(-2.5, 1.);
            for dy in [0., -0.25, -0.55, -0.95, -1.35, -1.80, 0.35] {
                let at = aim + DVec3::Y * dy;
                let delta = at - camera.position;
                if camera.direction().as_dvec3().dot(delta.normalize()) < 0.79
                    || actors.iter().any(|a| a.home.distance_squared(at) < 1.45)
                    || !wet(at)
                    || !wet(at + DVec3::Y * 0.24)
                    || !wet(at - DVec3::Y * 0.24)
                {
                    continue;
                }
                if frontier_world::raycast_solid(
                    world,
                    camera.position.to_array(),
                    delta.to_array(),
                    delta.length(),
                )
                .is_some()
                {
                    continue;
                }
                let rig = rig.get_or_insert_with(|| swim::rig(seed));
                let swimmer = Swimmer::new(rig.clone(), at).ok()?.facing(heading);
                let free = rig
                    .parts()
                    .zip(swimmer.poses())
                    .all(|(part, pose)| part.cells.iter().all(|v| wet(pose.point(v.center))));
                if free {
                    return Some(Self {
                        swimmer,
                        birth: tick,
                        center: at - offset,
                        right,
                        forward,
                        heading,
                        flees: 0.,
                    });
                }
            }
        }
        None
    }
    pub fn push(&mut self, p: DVec3, j: DVec3) {
        self.swimmer.push(p, j);
        self.flees = 0.65;
    }
    pub fn step(
        &mut self,
        world: &World,
        player: Option<(Cell, Cell)>,
        tick: u64,
        surface: Option<&crate::voxel_waves::Surface>,
        water: &mut water::Aquatic,
        steering: Option<Drive>,
    ) {
        if let Some(mut d) = steering {
            self.heading = d.heading;
            d.enabled = self.swimmer.wet() > 0.01;
            water.swim(&mut self.swimmer, world, player, surface, d);
            return;
        }
        // A home-relative loiter only requests a velocity. The tail has
        // to move actual water and there is no camera-follow correction.
        let phase = START + 0.8 * (tick - self.birth) as f64 * TICK;
        let (offset, tangent) = orbit(self.forward, self.right, phase);
        let error = self.center + offset - self.swimmer.body().at;
        let mut v = (tangent + error * 1.42).clamp_length_max(0.95);
        if self.flees > 0. {
            v = v.lerp(
                self.swimmer.velocity().with_y(0.).normalize_or_zero(),
                (self.flees * 3.).min(1.),
            );
            self.flees = (self.flees - TICK).max(0.);
        }
        v.y = v.y.clamp(-0.28, 0.28);
        if v.with_y(0.).length_squared() > 0.01 {
            let d = (-v.z).atan2(v.x) - self.heading;
            self.heading += d.sin().atan2(d.cos()).clamp(-2.4 * TICK, 2.4 * TICK);
        }
        let enabled = self.swimmer.wet() > 0.01;
        water.swim(
            &mut self.swimmer,
            world,
            player,
            surface,
            Drive {
                velocity: v,
                heading: self.heading,
                gaze: v.normalize_or_zero(),
                enabled,
            },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn calm() -> Air<'static> {
        Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        }
    }
    fn pool() -> (World, Camera) {
        let world = World::empty(44);
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some([0., 2., 0.]), Some([0., 1.9, 3.2]));
        (world, camera)
    }
    fn fill(world: &mut World, wet: bool) {
        world.set_fluid_occupancy((-17..=21).flat_map(|x| {
            (21..=39).flat_map(move |y| (24..=53).map(move |z| (Cell { x, y, z }, wet)))
        }));
    }
    #[test]
    fn dry_ground_cannot_spawn_and_draining_the_pool_removes_support() {
        let (mut world, camera) = pool();
        assert!(Scene::spawn(&world, camera, false, 0, true).is_none());
        fill(&mut world, true);
        assert!(Scene::spawn(&world, camera, false, 0, false).is_none());
        let mut s = Scene::spawn(&world, camera, false, 0, true).unwrap();
        for _ in 0..6 {
            s.advance(&world, camera, 1. / 30., calm(), None);
        }
        let fish = &s.koi.as_ref().unwrap().swimmer;
        assert!(fish.wet() > 0.99);
        let at = fish.center();
        fill(&mut world, false);
        for _ in 0..6 {
            s.advance(&world, camera, 1. / 30., calm(), None);
        }
        let fish = &s.koi.as_ref().unwrap().swimmer;
        assert_eq!(fish.wet(), 0.);
        assert!(fish.center().y < at.y - 0.14 && fish.velocity().y < -1.6);
        let mut mining = Mining::default();
        let ticks = s.ticks();
        mining.companion.scene = Some(Box::new(s));
        assert_eq!(mining.creature_stats(Species::Koi), (6, ticks));
        for species in [Species::Conure, Species::Fox] {
            assert_eq!(mining.creature_stats(species), (0, 0));
            assert!(mining.creature_positions(species).is_empty());
        }
    }
    #[test]
    fn registered_fins_share_the_clock_and_receive_real_off_center_impulses() {
        let (mut world, camera) = pool();
        fill(&mut world, true);
        let revision = world.revision();
        let mut s = Scene::spawn(&world, camera, true, 0, true).unwrap();
        let id = s
            .actors
            .iter()
            .find(|a| a.owner == Owner::Koi)
            .unwrap()
            .parts
            .end
            - 1;
        let proxy = s.models[id].id;
        for _ in 0..12 {
            s.advance(&world, camera, 1. / 30., calm(), None);
        }
        assert_eq!(s.ticks(), 96);
        let fish = &s.koi.as_ref().unwrap().swimmer;
        let p = fish.poses().last().unwrap().at;
        assert!(fish.poses().iter().all(|p| p.orientation.is_normalized()));
        let mut scene = Mining::default();
        scene.companion.scene = Some(Box::new(s));
        let site = scene.creature_site(Some(proxy), p).unwrap();
        let j = Vec3::new(0.5, 1.25, -1.0);
        let expected = site.velocity + site.response(j);
        let swimming = scene.companion.scene.as_mut().unwrap();
        let initial = swimming.koi.as_ref().unwrap().swimmer.spin();
        swimming.push(site, j.as_dvec3());
        let after = scene.creature_site(Some(proxy), p).unwrap();
        assert!(after.velocity.distance(expected) < 1e-5);
        let fish = &scene
            .companion
            .scene
            .as_ref()
            .unwrap()
            .koi
            .as_ref()
            .unwrap()
            .swimmer;
        assert!(fish.spin().distance(initial) > 0.001);
        let v = fish.velocity();
        let blast = fish.center() - DVec3::Z * 0.7;
        scene.blast_creature(&world, blast, 1.);
        let fish = &scene
            .companion
            .scene
            .as_ref()
            .unwrap()
            .koi
            .as_ref()
            .unwrap()
            .swimmer;
        assert!(fish.velocity().z > v.z + 2.);
        assert_eq!(world.revision(), revision);
    }
    #[test]
    fn earth_lake_launch_has_a_visible_swimmer_without_camera_warp() {
        if !frontier_world::volume_fbm::earth::enabled() {
            return;
        }
        let world = crate::highlands::world(44);
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(
            Some([-12976., -0.56, 45056.]),
            Some([-12976., -0.66, 45059.2]),
        );
        let revision = world.revision();
        let mut s = Scene::spawn(&world, camera, false, 0, true).expect("surveyed seed 44 lake");
        let first = s.koi.as_ref().unwrap().swimmer.center();
        let mut seen = 0;
        let mut travel: f64 = 0.;
        for _ in 0..150 {
            s.advance(&world, camera, 1. / 30., calm(), None);
            let fish = &s.koi.as_ref().unwrap().swimmer;
            assert!(fish.wet() > 0.92 && fish.velocity().is_finite());
            let delta = fish.body().at - camera.position;
            if delta.normalize().dot(camera.direction().as_dvec3()) > 0.87
                && delta.length() < 4.8
                && delta.length() > 1.
            {
                seen += 1;
            }
            travel = travel.max(fish.center().distance(first));
        }
        assert!(seen > 135 && travel > 0.55, "seen={seen} travel={travel}");
        let at = s.koi.as_ref().unwrap().swimmer.center();
        camera.position += DVec3::X * 100.;
        s.advance(&world, camera, 1. / 30., calm(), None);
        assert!(s.koi.as_ref().unwrap().swimmer.center().distance(at) < 0.1);
        assert_eq!(world.revision(), revision);
    }
}
