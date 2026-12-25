//! Optional Earth sandbox tool. Only the resulting native edits belong to the world.
use super::*;

pub(crate) fn bombs_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("FRONTIER_EARTH_BOMBS").as_deref() == Ok("1")
            && frontier_world::volume_fbm::earth::enabled()
    })
}

const FUSE: f64 = 3.;
const FLASH: f32 = 0.55;
const RADIUS: i32 = 20;

static STRENGTH: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

pub(crate) fn configure_bomb_strength() -> crate::Result<()> {
    if bombs_enabled() {
        let value = match std::env::var_os("FRONTIER_BOMB_STRENGTH") {
            None => 1,
            Some(raw) => raw
                .to_str()
                .and_then(|s| s.parse::<std::num::NonZeroU64>().ok())
                .ok_or("Bomb strength must be a positive integer representable as a u64")?
                .get(),
        };
        STRENGTH.get_or_init(|| value);
    }
    Ok(())
}

fn strength() -> u64 {
    STRENGTH.get().copied().unwrap_or(1)
}

// Traverse from the point of impact, avoiding empty corners of the enclosing box.
// Even at u64::MAX the radius fits i32 and the squared radius fits i64.
fn symmetric(bound: i32) -> impl Iterator<Item = i32> {
    (0..=2 * bound).map(|n| if n % 2 == 0 { n / 2 } else { -(n / 2 + 1) })
}

fn blast_columns(multiplier: u64) -> impl Iterator<Item = (i32, i32, i32)> {
    let r = f64::from(RADIUS) * (multiplier as f64).cbrt();
    let squared = (r * r + 1e-9).floor() as i64;
    symmetric(squared.isqrt() as i32).flat_map(move |z| {
        let slice = squared - i64::from(z).pow(2);
        symmetric(slice.isqrt() as i32)
            .map(move |x| (x, z, (slice - i64::from(x).pow(2)).isqrt() as i32))
    })
}

fn offsets(multiplier: u64) -> impl Iterator<Item = IVec3> {
    blast_columns(multiplier).flat_map(|(x, z, h)| symmetric(h).map(move |y| IVec3::new(x, y, z)))
}

// Bound temporary work per update, never the size of the requested sphere.
const BATCH: usize = 1 << 20;
type Remaining = std::iter::Peekable<Box<dyn Iterator<Item = IVec3> + Send + Sync>>;

#[derive(Default)]
pub(super) enum State {
    #[default]
    Ready,
    Armed {
        point: DVec3,
        velocity: DVec3,
        left: f64,
        stuck: bool,
    },
    Burst {
        point: DVec3,
        age: f32,
        removed: usize,
        remaining: Remaining,
    },
}

impl State {
    pub(super) fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Ready => format!("G   Throw bomb    {}×", strength()),
            Self::Armed { left, .. } => format!("G   Detonate    {left:.1} s"),
            Self::Burst { removed, .. } => format!("{removed} voxels removed"),
        }
    }

    pub(super) fn draw(
        &self,
        camera: Camera,
        active: bool,
        grids: &mut crate::pickaxe_demo::Grids,
    ) {
        let (position, rotation, hot) = match *self {
            Self::Ready if !active => return,
            Self::Ready => {
                let basis = grip_basis(camera);
                (basis * Vec3::new(-0.37, -0.26, 0.77), basis, false)
            }
            Self::Armed {
                point, left, stuck, ..
            } => {
                let spin = if stuck { 0. } else { (FUSE - left) as f32 * 6. };
                (
                    (point - camera.position).as_vec3(),
                    Quat::from_rotation_x(spin),
                    (left * 10.) as i32 % 2 == 0,
                )
            }
            Self::Burst { age, .. } if age >= FLASH => return,
            Self::Burst { point, age, .. } => {
                // Short-lived visual sparks. No artificial solids in the edit journal.
                let t = age / FLASH;
                let scale = (strength() as f32).cbrt();
                for i in 0..18 {
                    let a = i as f32 * 2.399963;
                    let y = (i as f32 + 0.5) / 9. - 1.;
                    let r = (1. - y * y).sqrt();
                    let delta = Vec3::new(a.cos() * r, y, a.sin() * r) * (0.18 + t * (2.6 - t))
                        + Vec3::Y * t * (1.4 - t);
                    let color = Rgb([255, (224. - 170. * t) as u8, 30]);
                    grids.push(
                        Pose {
                            position: (point - camera.position).as_vec3() + delta * scale,
                            rotation: Quat::from_rotation_z(a + t * 4.),
                        },
                        (0.15 * (1. - t) + 0.015) * scale,
                        std::iter::once(Voxel {
                            cell: IVec3::ZERO,
                            pinned: false,
                            color,
                        }),
                    );
                }
                return;
            }
        };
        let model = (0..125).filter_map(|i| {
            let cell = IVec3::new(i % 5, i / 5 % 5, i / 25) - IVec3::splat(2);
            if cell.length_squared() > 6 {
                return None;
            }
            let color = if cell.y == 0 {
                if hot {
                    Rgb([255, 244, 135])
                } else {
                    Rgb([255, 75, 22])
                }
            } else if cell == IVec3::Y * 2 {
                Rgb([255, 205, 46])
            } else {
                Rgb([46, 52, 64])
            };
            Some(Voxel {
                cell,
                pinned: false,
                color,
            })
        });
        grids.push(Pose { position, rotation }, 0.04, model);
    }
}

impl Mining {
    pub(crate) fn throw_or_detonate(&mut self, world: &mut World, camera: Camera) {
        match self.bomb {
            State::Ready => {
                let (point, dir) = crate::highlands::pick_ray(world, camera);
                self.bomb = State::Armed {
                    point,
                    velocity: dir.as_dvec3().normalize() * 15. + DVec3::Y * 2.,
                    left: FUSE,
                    stuck: false,
                };
            }
            State::Armed { point, .. } => self.blast(world, point),
            State::Burst { .. } => {}
        }
    }

    pub(super) fn advance_bomb(&mut self, world: &mut World, dt: f32) {
        if !dt.is_finite() || dt <= 0. {
            return;
        }
        if let State::Burst { age, remaining, .. } = &mut self.bomb {
            *age += dt;
            if remaining.peek().is_none() {
                if *age >= FLASH {
                    self.bomb = State::Ready;
                }
            } else if !self.support.active() {
                self.advance_blast(world);
            }
            return;
        }
        let State::Armed {
            point,
            velocity,
            left,
            stuck,
        } = &mut self.bomb
        else {
            return;
        };
        let mut remaining = f64::from(dt);
        while remaining > 0. && *left > 0. {
            let step = remaining.min(*left).min(1. / 60.);
            remaining -= step;
            *left -= step;
            if *stuck {
                continue;
            }
            let gravity = DVec3::NEG_Y * 9.81;
            let delta = (*velocity + gravity * (step * 0.5)) * step;
            *velocity += gravity * step;
            let length = delta.length();
            if length < 1e-12 {
                continue;
            }
            let dir = delta / length;
            if let Some(hit) =
                frontier_world::raycast_solid(world, point.to_array(), dir.to_array(), length)
            {
                *point += dir * hit.distance + IVec3::from_array(hit.normal).as_dvec3() * 0.09;
                *stuck = true;
                *left = left.min(0.85);
            } else {
                *point += delta;
            }
        }
        if *left <= 0. {
            let location = *point;
            self.blast(world, location);
        }
    }

    fn blast(&mut self, world: &mut World, point: DVec3) {
        self.blast_at_strength(world, point, strength());
    }

    fn blast_at_strength(&mut self, world: &mut World, point: DVec3, multiplier: u64) {
        let cells: Box<dyn Iterator<Item = IVec3> + Send + Sync> = Box::new(offsets(multiplier));
        self.bomb = State::Burst {
            point,
            age: 0.,
            removed: 0,
            remaining: cells.peekable(),
        };
        self.advance_blast(world);
    }

    fn advance_blast(&mut self, world: &mut World) {
        let State::Burst {
            point,
            remaining,
            removed,
            ..
        } = &mut self.bomb
        else {
            return;
        };
        let root = Cell::from_meters(point.to_array());
        let cells: Vec<_> = remaining
            .by_ref()
            .take(BATCH)
            .map(|delta| offset(root, delta))
            .filter(|&cell| {
                !matches!(
                    world.material_without_fluid(cell),
                    Material::Air | Material::Water
                )
            })
            .collect();
        if !cells.is_empty() {
            if *removed == 0 {
                self.impacts += 1;
            }
            *removed += cells.len();
            self.remove_terrain(world, cells, Vec3::ZERO);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strength_scales_native_volume() {
        let count = |n| blast_columns(n).map(|(_, _, h)| 2 * h + 1).sum::<i32>();
        let base = count(1);
        assert_eq!(base, 33401);
        let large = count(25);
        assert!((large - 25 * base).abs() < 25 * base / 100);
        let half_height = |n| {
            blast_columns(n)
                .find(|&(x, z, _)| x == 0 && z == 0)
                .unwrap()
                .2
        };
        assert_eq!(half_height(8), 40);
        assert_eq!(half_height(25), 58);
        assert_eq!(half_height(100), 92);
        assert_eq!(half_height(101), 93);
        assert_eq!(half_height(1000), 200);
        assert!(half_height(u64::MAX) > 50_000_000);
        assert_eq!(offsets(u64::MAX).next(), Some(IVec3::ZERO));
        let mut small: Vec<_> = offsets(1).map(|v| v.to_array()).collect();
        small.sort_unstable();
        small.dedup();
        assert_eq!(small.len(), base as usize);
    }

    #[test]
    fn uncapped_blast_continues_across_batches() {
        let mut world = World::empty(24);
        let mut mining = Mining::new(false);
        let root = Cell::from_meters([0.; 3]);
        let late = offset(root, offsets(125).nth(BATCH).unwrap());
        world.set_batch([(root, Material::Wood), (late, Material::Stone)]);
        mining.blast_at_strength(&mut world, center(root), 125);
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(world.material(late), Material::Stone);
        mining
            .support
            .finish(&mut world, &mut mining.detached)
            .unwrap();
        mining.advance_bomb(&mut world, 1.);
        assert_eq!(world.material(late), Material::Air);
        assert_eq!(mining.impacts, 1);
    }

    #[test]
    #[ignore = "requires Earth provider at startup"]
    fn earth_throw_changes_native_ground_and_render_edits() {
        let seed = 3744885251;
        assert!(frontier_world::volume_fbm::earth::enabled());
        let mut world = crate::highlands::world(seed);
        let x = 11150 * 16;
        let z = 19104 * 16;
        let y = frontier_world::highlands::column(seed, x, z).ground_top;
        let ground = Cell { x, y: y - 1, z };
        let camera = Camera {
            position: center(ground) + DVec3::Y * 1.75,
            pitch: -std::f32::consts::FRAC_PI_2,
            yaw: 0.,
            ..Camera::fixture()
        };
        let mut mining = Mining::new(false);
        let before = crate::highland_edits::pack(&world);
        assert!(world.material(ground).is_blocking());
        let mut grids = crate::pickaxe_demo::Grids::default();
        mining.bomb.draw(camera, true, &mut grids);
        assert_eq!(grids.grid.len(), 1);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 1.3);
        assert!(mining.mined > 100);
        assert_eq!(world.material_without_fluid(ground), Material::Air);
        assert_ne!(crate::highland_edits::pack(&world), before);
        assert!(world
            .material_without_fluid(offset(ground, IVec3::NEG_Y * 25))
            .is_blocking());
        let small = mining.mined;
        mining.blast_at_strength(&mut world, center(ground), 25);
        assert!(mining.mined > small);
        assert_eq!(
            world.material_without_fluid(offset(ground, IVec3::NEG_Y * 25)),
            Material::Air
        );
        assert!(!crate::highland_edits::pack(&world).is_empty());
    }

    #[test]
    fn swept_throw_stops_on_single_cell_wall_then_auto_detonates() {
        let mut world = World::empty(7);
        let camera = Camera {
            position: DVec3::new(-1., 0., 0.),
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        let wall = Cell::from_meters([-1., 0., 3.]);
        world.set_batch((-5..=14).map(|y| (offset(wall, IVec3::Y * y), Material::Stone)));
        let mut mining = Mining::new(false);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 0.45);
        assert!(
            matches!(mining.bomb, State::Armed { point, stuck: true, .. } if point.z < 3. && point.z > 2.8)
        );
        assert_eq!(world.material(wall), Material::Stone);
        mining.advance_bomb(&mut world, 0.9);
        assert_eq!(world.material(wall), Material::Air);
        assert_eq!(mining.mined, 20);
        assert_eq!(mining.impacts, 1);
        mining.advance_bomb(&mut world, FLASH);
        assert!(mining.bomb.ready());
    }

    #[test]
    fn remote_blast_respects_native_radius_and_can_rearm() {
        let mut world = World::empty(42);
        let camera = Camera {
            position: DVec3::splat(-0.125),
            ..Camera::fixture()
        };
        let mut mining = Mining::new(false);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 0.3);
        let State::Armed { point, .. } = mining.bomb else {
            panic!()
        };
        let root = Cell::from_meters(point.to_array());
        let edge = offset(root, IVec3::X * RADIUS);
        let outside = offset(edge, IVec3::Y);
        world.set_batch([
            (root, Material::Wood),
            (edge, Material::Leaf),
            (outside, Material::Stone),
        ]);
        mining.throw_or_detonate(&mut world, camera);
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(world.material(edge), Material::Air);
        assert_eq!(world.material(outside), Material::Stone);
        mining.advance_bomb(&mut world, 1.);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 3.1);
        assert!(matches!(mining.bomb, State::Burst { .. }));
    }
}
