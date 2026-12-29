//! Native wildlife for exploration. The camera schedules residency only.
//! Group identities and spawn positions come from seed + territory key.
//! The ring is deliberately small while all live bodies run at 240 Hz.
use super::*;
use frontier_creatures::{
    checkpoint::{take, Motion},
    territory::{nearby, Habitat, Key},
};
use std::collections::BTreeMap;

#[path = "creature_background.rs"]
mod background;
#[path = "creature_travel.rs"]
mod travel;

pub(super) const LEGACY: &[u8; 8] = b"FVWILD01";
const ROTATING: &[u8; 8] = b"FVWILD02";
const HEADER: &[u8; 8] = b"FVWILD03";
pub(super) fn recognized(bytes: &[u8]) -> bool {
    [HEADER, ROTATING, LEGACY]
        .iter()
        .any(|tag| bytes.starts_with(*tag))
}
// Four nearby groups, with two extra places for distant groups that
// have not yet left the view, the shadow volume or player control.
const LOCAL: usize = 4;
pub(super) const ACTIVE: usize = LOCAL + 2;
const LOAD: f64 = 165.;
// Keep casters beyond the 260 m contact-shadow range.
const RETAIN: f64 = 270.;
// Refuse further expansion before discarding any already seen animal.
const HISTORY: usize = 2048;
const MAX_HISTORY_BYTES: usize = 48 * 1024 * 1024;

pub(crate) fn expedition_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FRONTIER_EXPEDITION").as_deref() == Ok("1"))
}

pub(super) struct Parked {
    last_epoch: u64,
    data: Vec<u8>,
    positions: Vec<DVec3>,
}

impl Parked {
    fn new(scene: &Scene, data: Vec<u8>) -> Self {
        Self {
            last_epoch: 0,
            data,
            positions: scene.actors.iter().map(|a| scene.marker_at(a)).collect(),
        }
    }
}

#[derive(Default)]
pub(super) struct Expedition {
    pub live: BTreeMap<Key, Box<Scene>>,
    pub sleeping: BTreeMap<Key, Parked>,
    pending: Vec<Key>,
    previous: Option<(DVec3, DVec3)>,
    bytes: usize,
    background: background::Rotation,
    custom: Option<std::sync::Arc<species::Definition>>,
}

impl Trial {
    pub(super) fn scenes(&self) -> impl Iterator<Item = &Scene> {
        self.scene.as_deref().into_iter().chain(
            self.expedition
                .iter()
                .flat_map(|e| e.live.values().map(Box::as_ref)),
        )
    }
    pub(super) fn scenes_mut(&mut self) -> impl Iterator<Item = &mut Scene> {
        self.scene.as_deref_mut().into_iter().chain(
            self.expedition
                .iter_mut()
                .flat_map(|e| e.live.values_mut().map(Box::as_mut)),
        )
    }
    pub(super) fn selected(&self) -> Option<&Scene> {
        self.scenes().find(|s| s.orders.selected())
    }
    pub(super) fn selected_mut(&mut self) -> Option<&mut Scene> {
        self.scenes_mut().find(|s| s.orders.selected())
    }
}

impl Scene {
    // Test the actual body bounds, including any severed parts that have
    // moved well outside a nominal territory. Be conservative for all FOVs.
    fn out_of_sight(&self, camera: Camera, aspect: f32, distance: f64) -> bool {
        let eye = camera.position;
        let view = camera.direction().as_dvec3().normalize_or_zero();
        let right = view.cross(camera.view_up().as_dvec3()).normalize_or_zero();
        let up = right.cross(view);
        let height = (f64::from(camera.fov_y).to_radians() * 0.5).tan();
        let width = height * f64::from(aspect);
        self.actors.iter().all(|a| {
            let (lo, hi) = a.damage.span().unwrap_or_else(|| {
                let at = match a.owner {
                    Owner::Walker(id) => self.animal(id).body().at,
                    Owner::Flock(i) => self.wild.bird(i).body().at,
                    Owner::School(i) => self.wild.fish(i).body().at,
                    _ => unreachable!("expedition members are social"),
                };
                (at, at)
            });
            let center = (lo + hi) * 0.5;
            let radius = a.bounds.reach + 0.5 * (hi - lo).length() + 1.;
            let delta = center - eye;
            let depth = delta.dot(view);
            // Signed distances to the four side planes. Expand by the
            // bounding sphere and leave the near plane alone.
            let outside = |axis: DVec3, slope: f64| {
                delta.dot(axis).abs() - slope * depth > radius * slope.hypot(1.)
            };
            delta.length_squared() > (distance + radius).powi(2)
                && (depth < -radius
                    || outside(right, width)
                    || outside(up, height)
                    || delta.length_squared() > (f64::from(camera.far) + radius).powi(2))
        })
    }
}

impl Expedition {
    pub(super) fn configured() -> Box<Self> {
        Box::new(Self {
            custom: species::configured().expect("validated expedition definition"),
            ..Self::default()
        })
    }
    // Checkpoint an entire group at a tick boundary, before reclaiming
    // native models or contact caches. No interpolation, pose reset, or
    // re-seeding on return. Sleeping groups do not accrue simulation debt.
    pub(super) fn park(&mut self, key: Key, world: &World) -> bool {
        let scene = &self.live[&key];
        let mut data = vec![];
        if scene.write_record(&mut data, Some(world)).is_err()
            || self.bytes + data.len() > MAX_HISTORY_BYTES
        {
            return false;
        }
        self.bytes += data.len();
        let mut parked = Parked::new(scene, data);
        parked.last_epoch = self.background.now();
        self.background.insert(key, &parked);
        self.sleeping.insert(key, parked);
        self.live.remove(&key);
        true
    }
    fn restore(
        world: &World,
        key: Key,
        bytes: &[u8],
        presentation: Presentation,
    ) -> crate::Result<Box<Scene>> {
        let mut src = bytes;
        let anchor = key.anchor(world.seed());
        let scene = Scene::read_record(world, anchor.seed, &mut src, presentation)?;
        if !src.is_empty()
            || !scene.wild.enabled
            || scene.burrow.is_some()
            || scene.actors.len()
                != scene.profile.map_or(anchor.count, |v| v.group) + scene.life.births()
            || scene.actors.iter().enumerate().any(|(i, a)| {
                a.definition.is_some() != scene.profile.is_some()
                    || match key.habitat {
                        Habitat::Herd => a.owner != Owner::Walker(i as u64 + 1) || a.role.is_none(),
                        Habitat::Flock => a.owner != Owner::Flock(i),
                        Habitat::School => a.owner != Owner::School(i),
                    }
            })
        {
            return Err("invalid wildlife territory record".into());
        }
        let (birds, fish) = scene.wild.counts();
        let valid = match key.habitat {
            Habitat::Herd => birds == 0 && fish == 0,
            Habitat::Flock => birds > 0 && birds == scene.actors.len(),
            Habitat::School => fish > 0 && fish == scene.actors.len(),
        };
        if !valid {
            return Err("wildlife habitat mismatch".into());
        }
        Ok(scene)
    }

    fn full(&self, eye: DVec3) -> bool {
        self.live.len() >= ACTIVE
            || self
                .live
                .values()
                .filter(|s| {
                    s.actors
                        .iter()
                        .any(|a| (s.marker_at(a) - eye).with_y(0.).length_squared() <= LOAD * LOAD)
                })
                .take(LOCAL)
                .count()
                == LOCAL
    }

    fn refresh(&mut self, world: &World, camera: Camera, aspect: f32) {
        let eye = camera.position;
        let view = camera.direction().as_dvec3();
        self.previous = Some((eye, view));
        self.pending.clear();
        let leaves: Vec<_> = self
            .live
            .iter()
            .filter_map(|(&key, s)| {
                (!s.orders.selected()
                    && s.actors.iter().all(|a| {
                        (s.marker_at(a) - eye).with_y(0.).length_squared() > RETAIN * RETAIN
                    })
                    && s.out_of_sight(camera, aspect, RETAIN))
                .then_some(key)
            })
            .collect();
        for key in leaves {
            self.park(key, world);
        }
        if self.full(eye) {
            return;
        }
        // Use last actual positions to find animals that walked or flew out
        // of their birth territory. Never admit a second copy at the anchor.
        let mut wake: Vec<_> = self
            .background
            .nearby(eye)
            .into_iter()
            .filter_map(|key| {
                let s = &self.sleeping[&key];
                let distance = s
                    .positions
                    .iter()
                    .map(|p| (*p - eye).with_y(0.).length_squared())
                    .fold(f64::INFINITY, f64::min);
                (distance <= LOAD * LOAD).then_some((key, distance))
            })
            .collect();
        wake.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        self.pending.extend(wake.into_iter().map(|a| a.0));
        self.pending.extend(
            nearby(world.seed(), eye, LOAD)
                .into_iter()
                .map(|a| a.key)
                .filter(|k| !self.live.contains_key(k) && !self.sleeping.contains_key(k)),
        );
    }

    pub(super) fn stream(&mut self, world: &World, camera: Camera, aspect: f32) {
        let initial = self.previous.is_none();
        if self.previous.is_none_or(|(p, d)| {
            p.distance_squared(camera.position) >= 36.
                || d.dot(camera.direction().as_dvec3()) <= 0.94
        }) {
            self.refresh(world, camera, aspect);
        }
        // Resolve a single proposal per displayed frame after startup,
        // including failed placements and visible proposals. Each attempt
        // uses the latest terrain, water and view. No latent world snapshot.
        let budget = if initial { self.pending.len() } else { 1 };
        for _ in 0..budget {
            if self.pending.is_empty() || self.full(camera.position) {
                self.pending.clear();
                break;
            }
            let Some((index, _)) = self.pending.iter().enumerate().min_by_key(|(_, key)| {
                (
                    !self.sleeping.contains_key(key),
                    self.custom.as_ref().is_some_and(|d| {
                        !self.live.values().any(|s| s.profile.is_some())
                            && (key.habitat != d.habitat()
                                || key.anchor(world.seed()).seed % 3 == 0)
                    }),
                    self.live.keys().any(|k| k.habitat == key.habitat),
                )
            }) else {
                break;
            };
            let key = self.pending.remove(index);
            let candidate = if let Some(parked) = self.sleeping.get(&key) {
                let Ok(mut s) = Self::restore(world, key, &parked.data, Presentation::Visible)
                else {
                    continue;
                };
                let elapsed = self.background.now().saturating_sub(parked.last_epoch);
                s.elapse_unobserved(world, elapsed);
                if key.habitat == Habitat::Herd {
                    s.life.defer_time(elapsed);
                }
                s.publish();
                s
            } else {
                if self.live.len() + self.sleeping.len() >= HISTORY
                    || self.bytes >= MAX_HISTORY_BYTES
                {
                    continue;
                }
                let Some(s) =
                    habitat::populate_with(world, key.anchor(world.seed()), self.custom.as_deref())
                else {
                    continue;
                };
                s
            };
            if !initial && !candidate.out_of_sight(camera, aspect, 8.) {
                continue;
            }
            if let Some(parked) = self.sleeping.remove(&key) {
                self.background.remove(key, &parked);
                self.bytes -= parked.data.len();
            }
            self.live.insert(key, candidate);
        }
    }
    pub(super) fn write(&self, out: &mut Vec<u8>, world: Option<&World>) -> crate::Result<()> {
        out.extend(HEADER);
        self.previous.is_some().write_motion(out);
        if let Some((eye, view)) = self.previous {
            eye.write_motion(out);
            view.write_motion(out);
        }
        self.live.len().write_motion(out);
        self.sleeping.len().write_motion(out);
        for (key, s) in &self.live {
            key.write_motion(out);
            s.write_record(out, world)?;
        }
        // Encode the queue by writing records in turn order.
        for key in self.background.keys() {
            let bytes = &self.sleeping[key].data;
            key.write_motion(out);
            bytes.len().write_motion(out);
            out.extend(bytes);
        }
        self.pending.len().write_motion(out);
        for key in &self.pending {
            key.write_motion(out);
        }
        self.background.write(out);
        for key in self.background.keys() {
            self.sleeping[key].last_epoch.write_motion(out);
        }
        self.custom.is_some().write_motion(out);
        if let Some(d) = &self.custom {
            blueprint::write(&d.text, out);
        }
        Ok(())
    }
    pub(super) fn read(world: &World, input: &mut &[u8]) -> crate::Result<Self> {
        let legacy = input.starts_with(LEGACY);
        let current = input.starts_with(HEADER);
        let mut src = input
            .strip_prefix(if legacy {
                LEGACY
            } else if current {
                HEADER
            } else {
                ROTATING
            })
            .ok_or("missing expedition header")?;
        let mut e = Self::default();
        if take(&mut src)? {
            let eye = take(&mut src)?;
            let view: DVec3 = take(&mut src)?;
            if (view.length_squared() - 1.).abs() > 1e-5 {
                return Err("invalid expedition view".into());
            }
            e.previous = Some((eye, view));
        }
        let live: usize = take(&mut src)?;
        let asleep: usize = take(&mut src)?;
        if live > ACTIVE || asleep > HISTORY - live {
            return Err("invalid wildlife territory count".into());
        }
        let mut imported = None;
        for i in 0..live + asleep {
            let key: Key = take(&mut src)?;
            if e.live.contains_key(&key)
                || e.sleeping.contains_key(&key)
                || voxel_grid()
                    .checked_cell(key.anchor(world.seed()).at.to_array())
                    .is_none()
            {
                return Err("invalid wildlife territory".into());
            }
            if i < live {
                let n = save::record_length(src)?;
                let (data, rest) = src.split_at_checked(n).ok_or("truncated group")?;
                let s = Self::restore(world, key, data, Presentation::Visible)?;
                if s.profile.is_some() {
                    let def = s.actors[0].definition.as_ref().unwrap();
                    if imported.get_or_insert_with(|| def.clone()) != def {
                        return Err("mixed wildlife profiles".into());
                    }
                }
                if s.orders.selected() && e.live.values().any(|a| a.orders.selected()) {
                    return Err("duplicate wildlife selection".into());
                }
                e.live.insert(key, s);
                src = rest;
            } else {
                let n: usize = take(&mut src)?;
                if n > MAX_HISTORY_BYTES - e.bytes {
                    return Err("oversized wildlife history".into());
                }
                let (bytes, rest) = src
                    .split_at_checked(n)
                    .ok_or("truncated sleeping territory")?;
                let s = Self::restore(world, key, bytes, Presentation::PhysicsOnly)?;
                if s.profile.is_some() {
                    let def = s.actors[0].definition.as_ref().unwrap();
                    if imported.get_or_insert_with(|| def.clone()) != def {
                        return Err("mixed wildlife profiles".into());
                    }
                }
                if s.orders.selected() {
                    return Err("selected wildlife cannot sleep".into());
                }
                e.bytes += n;
                let parked = Parked::new(&s, bytes.to_vec());
                e.background.insert(key, &parked);
                e.sleeping.insert(key, parked);
                src = rest;
            }
        }
        let pending: usize = take(&mut src)?;
        if pending > HISTORY + 48 || (pending > 0 && e.previous.is_none()) {
            return Err("invalid wildlife proposals".into());
        }
        let mut unique = std::collections::BTreeSet::new();
        for _ in 0..pending {
            let key: Key = take(&mut src)?;
            if !unique.insert(key)
                || e.live.contains_key(&key)
                || (!e.sleeping.contains_key(&key)
                    && key.anchor(world.seed()).distance(e.previous.unwrap().0) > LOAD)
            {
                return Err("invalid wildlife proposal".into());
            }
            e.pending.push(key);
        }
        if !legacy {
            e.background.read(&mut src)?;
        }
        for key in e.background.keys() {
            let last = if current {
                take(&mut src)?
            } else {
                e.background.now()
            };
            if last > e.background.now() {
                return Err("wildlife time exceeds clock".into());
            }
            e.sleeping.get_mut(key).unwrap().last_epoch = last;
        }
        if current && take(&mut src)? {
            e.custom = Some(std::sync::Arc::new(species::Definition::read(&mut src)?));
        }
        if imported.is_some() && imported.as_ref() != e.custom.as_ref().map(|d| &d.text) {
            return Err("wildlife definition mismatch".into());
        }
        *input = src;
        Ok(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;
    fn bytes(trial: &Trial, w: &World) -> Vec<u8> {
        let mut b = Vec::new();
        trial.write(&mut b, Some(w)).unwrap();
        b
    }
    fn camera(eye: DVec3, view: DVec3) -> Camera {
        let mut c = Camera::fixture();
        c.set_explicit_pose(Some(eye.to_array()), Some((eye + view).to_array()));
        c
    }
    fn flock(world: &World, x: i64) -> (Key, Box<Scene>) {
        let key = Key {
            x,
            z: 0,
            habitat: Habitat::Flock,
        };
        let scene = habitat::populate(world, key.anchor(world.seed())).unwrap();
        (key, scene)
    }
    #[test]
    fn profiles_survive_live_and_parked_reload_without_the_source_file() {
        use frontier_creatures::blueprint::{BEETLE, KINGFISHER, TROUT};
        for (source, habitat, spec) in [
            (
                BEETLE,
                Habitat::Herd,
                r#"{"habitat":"grass","group":3,"diet":"plants","breed":true,"den":"nest"}"#,
            ),
            (KINGFISHER, Habitat::Flock, r#"{"habitat":"air","group":3}"#),
            (TROUT, Habitat::School, r#"{"habitat":"water","group":3}"#),
        ] {
            let text = source.replacen('{', &format!(r#"{{"wildlife":{spec},"#), 1);
            let d = std::sync::Arc::new(species::Definition::parse(text.clone()).unwrap());
            let mut world = World::empty(78);
            let a = (0..64)
                .map(|x| Key { x, z: -31, habitat }.anchor(world.seed()))
                .find(|a| a.seed % 3 != 0)
                .unwrap();
            let c = voxel_grid().checked_cell(a.at.to_array()).unwrap();
            if habitat == Habitat::Herd {
                world.set_batch((c.x - 90..=c.x + 90).flat_map(|x| {
                    (c.z - 90..=c.z + 90).map(move |z| (Cell { x, y: -1, z }, Material::Grass))
                }));
            } else if habitat == Habitat::School {
                world.set_batch((c.x - 64..=c.x + 64).flat_map(|x| {
                    (c.z - 64..=c.z + 64).flat_map(move |z| {
                        (-36..=-10).map(move |y| (Cell { x, y, z }, Material::Water))
                    })
                }));
            }
            let s = habitat::populate_with(&world, a, Some(&d)).expect(spec);
            assert_eq!(s.profile, Some(d.spec));
            assert_eq!(s.actors.len(), 3);
            let mut e = Expedition {
                custom: Some(d),
                ..Default::default()
            };
            e.live.insert(a.key, s);
            let air = Air {
                frame: None,
                fraction: 0.,
                fallback: Vec3::ZERO,
            };
            for parked in [false, true] {
                if parked {
                    assert!(e.park(a.key, &world));
                }
                e.advance(&mut world, Camera::fixture(), 1. / 60., air, None, None);
                let mut bytes = vec![];
                e.write(&mut bytes, Some(&world)).unwrap();
                let mut input = bytes.as_slice();
                e = Expedition::read(&world, &mut input).unwrap();
                assert!(input.is_empty());
                assert_eq!(e.custom.as_ref().unwrap().text, text);
                let restored;
                let scene = if parked {
                    restored = Expedition::restore(
                        &world,
                        a.key,
                        &e.sleeping[&a.key].data,
                        Presentation::Visible,
                    )
                    .unwrap();
                    &restored
                } else {
                    &e.live[&a.key]
                };
                assert_eq!(scene.actors.len(), 3);
                assert!(scene
                    .actors
                    .iter()
                    .all(|a| a.definition.as_ref() == Some(&text)));
                assert_eq!(scene.ticks(), if parked { 8 } else { 4 });
                assert!(Expedition::read(&world, &mut &bytes[..bytes.len() - 1]).is_err());
            }
        }
    }

    #[test]
    fn no_visible_eviction_or_reseeding_on_return() {
        let w = World::empty(666);
        let (key, mut scene) = flock(&w, 0);
        let at = scene.wild.bird(1).body().at;
        let c = camera(at + DVec3::X * 350., -DVec3::X);
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        for _ in 0..7 {
            scene.advance(&w, c, 1. / 30., air, None);
        }
        let hit = scene.wild.bird(1).body().at;
        damage::impact(&mut scene, Owner::Flock(1), 1, hit, 10., 0.002);
        scene.advance(&w, c, 1. / 30., air, None);
        let mut before = vec![];
        scene.write_record(&mut before, Some(&w)).unwrap();
        let mut e = Expedition::default();
        e.live.insert(key, scene);
        e.stream(&w, c, 16. / 9.);
        assert!(
            e.live.contains_key(&key),
            "a watched bird 350m away disappeared"
        );
        e.stream(&w, camera(c.position, DVec3::X), 16. / 9.);
        assert!(!e.live.contains_key(&key));
        assert_eq!(e.sleeping.get(&key).map(|p| &p.data), Some(&before));
        let t = Trial {
            expedition: Some(Box::new(e)),
            ..Default::default()
        };
        let checkpoint = bytes(&t, &w);
        let mut loaded = Trial::read(&w, &mut checkpoint.as_slice()).unwrap();
        assert_eq!(bytes(&loaded, &w), checkpoint);
        assert!(Trial::read(&w, &mut &checkpoint[..checkpoint.len() - 1]).is_err());
        let e = loaded.expedition.as_mut().unwrap();
        e.stream(&w, camera(at - DVec3::X * 65., -DVec3::X), 16. / 9.);
        let after = &e.live[&key];
        let mut data = vec![];
        after.write_record(&mut data, Some(&w)).unwrap();
        assert!(data == before);
        assert!(after.actors[1].damage.active());
    }

    #[test]
    fn away_from_home_reactivation_uses_last_position_and_budgets_admissions() {
        let w = World::empty(156);
        let (key, mut scene) = flock(&w, 0);
        let anchor = key.anchor(w.seed());
        let at = anchor.at + DVec3::new(850., 10., 0.);
        scene.wild.flock = Some(frontier_creatures::flock::Flock::new(
            anchor.seed ^ wildlife::SKY,
            anchor.count,
            at,
            anchor.heading,
        ));
        scene.publish();
        let mut e = Expedition::default();
        e.live.insert(key, scene);
        assert!(e.park(key, &w));
        let c = camera(at - DVec3::X * 42., -DVec3::X);
        e.previous = Some((anchor.at, DVec3::X));
        e.stream(&w, c, 16. / 9.);
        assert!(e.live.contains_key(&key));
        assert_eq!(e.live.len(), 1);
        assert!(!e.pending.is_empty());
        let mut data = vec![];
        e.write(&mut data, Some(&w)).unwrap();
        let mut again = Expedition::read(&w, &mut data.as_slice()).unwrap();
        assert_eq!(again.pending, e.pending);
        for _ in 0..6 {
            let before = e.live.len();
            e.stream(&w, c, 16. / 9.);
            again.stream(&w, c, 16. / 9.);
            assert!(e.live.len() <= before + 1);
            assert!(again.live.keys().eq(e.live.keys()));
            assert_eq!(again.pending, e.pending);
        }
    }

    #[test]
    fn parked_flock_can_approach_a_stationary_observer() {
        let mut w = World::empty(756);
        let mut e = Expedition::default();
        let (k, s) = flock(&w, 8);
        let v = s.wild.bird(0).velocity().with_y(0.).normalize();
        let front = s
            .actors
            .iter()
            .map(|a| s.marker_at(a))
            .max_by(|a, b| a.dot(v).total_cmp(&b.dot(v)))
            .unwrap();
        let c = camera(front + v * (LOAD + 0.01), v);
        e.previous = Some((c.position, c.direction().as_dvec3()));
        e.live.insert(k, s);
        assert!(e.park(k, &w));
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        for _ in 0..8 {
            e.advance(&mut w, c, 1. / 60., air, None, None);
            e.stream(&w, c, 16. / 9.);
            if e.live.contains_key(&k) {
                return;
            }
        }
        panic!("approaching flock failed to wake");
    }

    #[test]
    fn offscreen_work_rotates_by_native_ticks_and_resumes_mid_turn() {
        let mut w = World::empty(756);
        let mut e = Expedition::default();
        let mut keys = vec![];
        for x in [8, -42, 3, 2] {
            let (k, s) = flock(&w, x);
            e.live.insert(k, s);
            assert!(e.park(k, &w));
            keys.push(k);
        }
        let original = e.sleeping[&keys[0]].positions.clone();
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        let mut run = |e: &mut Expedition, n: usize| {
            for _ in 0..n {
                assert!(e
                    .advance(&mut w, Camera::fixture(), 1. / 60., air, None, None)
                    .is_empty());
            }
        };
        run(&mut e, 21);
        assert_eq!(e.background_counts(), (84, 0));
        assert_ne!(e.sleeping[&keys[0]].positions, original);
        let encode = |e: &Expedition| {
            let mut data = vec![];
            e.write(&mut data, None).unwrap();
            data
        };
        let data = encode(&e);
        let world = World::empty(756);
        let mut loaded = Expedition::read(&world, &mut data.as_slice()).unwrap();
        assert!(encode(&loaded) == data);
        run(&mut e, 44);
        run(&mut loaded, 44);
        assert!(encode(&e) == encode(&loaded));
        assert_eq!(e.background_counts(), (260, 0));
        for (i, k) in keys.iter().enumerate() {
            let p = &e.sleeping[k];
            assert_eq!(p.last_epoch, [260, 120, 180, 240][i]);
            let s = Expedition::restore(&world, *k, &p.data, Presentation::PhysicsOnly).unwrap();
            assert_eq!(s.ticks(), if i == 0 { 80 } else { 60 });
            assert!(s.models.is_empty());
            assert!(e.background.nearby(p.positions[0]).contains(k));
        }
        assert_eq!(
            e.bytes,
            e.sleeping.values().map(|p| p.data.len()).sum::<usize>()
        );
        // Old files stored only the checkpoint map and pending list.
        let mut old = encode(&e);
        old.truncate(old.len() - 1 - e.sleeping.len() * 8);
        old[..8].copy_from_slice(ROTATING);
        let v2 = Expedition::read(&world, &mut old.as_slice()).unwrap();
        assert!(v2.sleeping.values().all(|p| p.last_epoch == 260));
        old[..8].copy_from_slice(LEGACY);
        old.truncate(old.len() - 5 * 8);
        let old = Trial::read(&world, &mut old.as_slice()).unwrap();
        let imported = old.expedition.unwrap();
        assert_eq!(imported.background_counts(), (0, 0));
        assert!(e
            .sleeping
            .iter()
            .all(|(k, p)| imported.sleeping[k].data == p.data));
    }

    #[test]
    fn waking_the_current_worker_does_not_advance_it_twice_or_steal_the_next_turn() {
        let mut w = World::empty(96);
        let mut e = Expedition::default();
        let mut keys = vec![];
        for x in [0, 11] {
            let (k, s) = flock(&w, x);
            e.live.insert(k, s);
            e.park(k, &w);
            keys.push(k);
        }
        let at = e.sleeping[&keys[0]].positions[0];
        let c = camera(at - DVec3::X * 45., -DVec3::X);
        let air = Air {
            frame: None,
            fraction: 0.,
            fallback: Vec3::ZERO,
        };
        e.advance(&mut w, c, 1. / 30., air, None, None);
        e.previous = Some((DVec3::splat(1e3), DVec3::Y));
        e.stream(&w, c, 16. / 9.);
        assert_eq!(e.live[&keys[0]].ticks(), 8);
        assert!(!e.background.nearby(at).contains(&keys[0]));
        e.advance(&mut w, c, 1. / 30., air, None, None);
        assert_eq!(e.live[&keys[0]].ticks(), 16);
        let s = Expedition::restore(
            &w,
            keys[1],
            &e.sleeping[&keys[1]].data,
            Presentation::Visible,
        )
        .unwrap();
        assert_eq!(s.ticks(), 8);
    }

    #[test]
    fn repeated_local_slot_numbers_keep_player_control_and_damage_separate() {
        let w = World::empty(68);
        let mut m = Mining::default();
        let (ka, a) = flock(&w, 0);
        let (kb, b) = flock(&w, 1);
        let count = a.actors.len() + b.actors.len();
        let model = b.models[0].id;
        let p = b.wild.bird(0).body().at;
        let c = camera(p + DVec3::Z * 0.10, -DVec3::Z);
        let mut e = Expedition::default();
        e.live.insert(ka, a);
        e.live.insert(kb, b);
        m.companion.expedition = Some(Box::new(e));
        for _ in 0..=count {
            assert!(m.creature_order(&w, c, KeyCode::F2));
        }
        assert!(m.creature_motor_key(KeyCode::ArrowRight, true));
        let s = m.companion.selected().unwrap();
        assert_eq!(s.models[0].id, model);
        let saved = bytes(&m.companion, &w);
        m.companion = Trial::read(&w, &mut saved.as_slice()).unwrap();
        assert!(m.creature_order(&w, c, KeyCode::F1));
        let site = m
            .creature_site(
                Some(m.companion.expedition.as_ref().unwrap().live[&kb].models[0].id),
                p,
            )
            .unwrap();
        m.transfer_to_creature(site, Vec3::Y * 10., 5.);
        let e = m.companion.expedition.as_ref().unwrap();
        assert!(e.live[&kb].actors[0].damage.active());
        assert!(!e.live[&ka].actors[0].damage.active());
    }
}
