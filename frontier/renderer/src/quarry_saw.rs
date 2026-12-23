//! An optional excavation tool. The selected native face establishes a cut
//! plane. The kerf goes into the edit journal, and gravity acts on the rest.
use super::*;

const REACH: f64 = 64.;
const DEPTH: i32 = 192;
const HALF_WIDTH: i32 = 48;

// Coordinates are relative to the hit, in the blade's frame. Visit only
// stone connected to that face inside the kerf. Never jump an air gap.
fn slot(world: &World, hit: RayHit, vertical: bool) -> Vec<Cell> {
    if hit.material != Material::Stone || hit.normal == [0; 3] {
        return Vec::new();
    }
    let inward = -IVec3::from_array(hit.normal);
    let (across, second) = if inward.y != 0 {
        if vertical {
            (IVec3::Z, IVec3::X)
        } else {
            (IVec3::X, IVec3::Z)
        }
    } else if vertical {
        (IVec3::Y, inward.cross(IVec3::Y))
    } else {
        (inward.cross(IVec3::Y), IVec3::Y)
    };
    let width = HALF_WIDTH * 2 + 1;
    let mut seen = vec![false; (width * DEPTH * 2) as usize];
    let mut pending = vec![IVec3::ZERO];
    let mut cells = Vec::new();
    while let Some(q) = pending.pop() {
        if !(0..DEPTH).contains(&q.x) || q.y.abs() > HALF_WIDTH || !(0..2).contains(&q.z) {
            continue;
        }
        let index = ((q.x * width + q.y + HALF_WIDTH) * 2 + q.z) as usize;
        if std::mem::replace(&mut seen[index], true) {
            continue;
        }
        let p = offset(hit.cell, inward * q.x + across * q.y + second * q.z);
        if world.material_without_fluid(p) == Material::Stone {
            cells.push(p);
            pending.extend(DIRECTIONS.map(|d| q + d));
        }
    }
    cells.sort_unstable();
    cells
}

#[derive(Default)]
pub(super) struct Trial {
    pulse: Option<(DVec3, f32)>,
    elapsed: f64,
    shot: Option<Instant>,
    initial_y: Option<f64>,
    sample: usize,
}

impl Trial {
    pub(super) fn pulse(&self, camera: Camera, aspect: f32) -> Option<[f32; 2]> {
        let (point, _) = self.pulse?;
        let clip =
            camera.matrix(camera.position, aspect) * (point - camera.position).as_vec3().extend(1.);
        (clip.w > 0.025 && clip.x.abs() <= clip.w && clip.y.abs() <= clip.w)
            .then(|| [clip.x / clip.w, clip.y / clip.w])
    }
}

impl Mining {
    // Bind the scripted input to a specific disposable checkpoint. Never
    // construct the detached body here or force a support job to finish.
    pub(super) fn quarry_trial(&mut self, world: &mut World, camera: Camera, dt: f32) {
        if let Some((_, remaining)) = &mut self.quarry.pulse {
            *remaining -= dt;
            if *remaining <= 0. {
                self.quarry.pulse = None;
            }
        }
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| {
            std::env::var_os("FRONTIER_LASER_TRIAL").is_some_and(|p| {
                !p.is_empty() && Some(p) == std::env::var_os("FRONTIER_WORLD_SAVE")
            })
        }) {
            return;
        }
        self.quarry.elapsed += f64::from(dt);
        if self.quarry.elapsed < 2. {
            return;
        }
        let Some(shot) = self.quarry.shot else {
            let start = Instant::now();
            self.quarry.shot = Some(start);
            let removed = self.quarry_cut(world, camera, true);
            eprintln!(
                "quarry_fire cells={removed} ms={:.3}",
                start.elapsed().as_secs_f64() * 1000.
            );
            return;
        };
        let sample = (self.quarry.elapsed * 10.) as usize;
        if self.quarry.initial_y.is_some() && sample == self.quarry.sample {
            return;
        }
        let Some(main) = self.detached.iter().max_by_key(|b| b.native_cells()) else {
            return;
        };
        let y = main.world_pose().0.y;
        let initial = *self.quarry.initial_y.get_or_insert(y);
        self.quarry.sample = sample;
        let cells: usize = self.detached.iter().map(|b| b.native_cells()).sum();
        let asleep = self.detached.iter().filter(|b| b.sleeping()).count();
        eprintln!(
            "quarry_state ms={:.3} cells={cells} drop_m={:.4} bodies={} asleep={asleep}",
            shot.elapsed().as_secs_f64() * 1000.,
            initial - y,
            self.detached.len()
        );
    }
}

impl Mining {
    pub(crate) fn quarry_cut(
        &mut self,
        world: &mut World,
        camera: Camera,
        vertical: bool,
    ) -> usize {
        if self.held.is_some() || self.stroke.is_some() || !self.accepts_input {
            return 0;
        }
        let dir = camera.direction();
        let Some(hit) = frontier_world::raycast_solid(
            world,
            camera.position.to_array(),
            dir.as_dvec3().to_array(),
            REACH,
        ) else {
            return 0;
        };
        if self
            .contacts
            .near(&self.detached, camera.position, hit.distance as f32 + 0.001)
            .into_iter()
            .any(|i| {
                self.detached[i]
                    .ray(camera.position, dir, hit.distance)
                    .is_some()
            })
        {
            return 0;
        }
        let cells = slot(world, hit, vertical);
        let count = cells.len();
        if count == 0 {
            return 0;
        }
        self.quarry.pulse = Some((camera.position + dir.as_dvec3() * hit.distance, 0.18));
        self.impacts += 1;
        self.remove_terrain(world, cells, Vec3::ZERO);
        self.aim_signature = None;
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_stone_slot_respects_gaps_orientation_and_blockers() {
        let mut world = World::new(7);
        let root = Cell {
            x: -99,
            y: 1600,
            z: -44,
        };
        let cell = |x, y, z| offset(root, IVec3::new(x, y, z));
        let mut material = Vec::new();
        for z in 0..=DEPTH {
            for x in -2..=2 {
                for y in -2..=2 {
                    material.push((cell(x, y, z), Material::Stone));
                }
            }
        }
        world.set_batch(material);
        let camera = Camera {
            position: center(root) - DVec3::Z,
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        let hit = frontier_world::raycast_solid(
            &world,
            camera.position.to_array(),
            DVec3::Z.to_array(),
            REACH,
        )
        .unwrap();
        assert_eq!(hit.cell, root);
        let horizontal = slot(&world, hit, false);
        assert_eq!(horizontal.len(), DEPTH as usize * 10);
        assert!(horizontal.contains(&cell(2, 0, 0)));
        assert!(!horizontal.contains(&cell(0, 2, 0)));
        assert!(!horizontal.contains(&cell(0, 0, DEPTH)));
        let vertical = slot(&world, hit, true);
        assert!(vertical.contains(&cell(0, 2, 0)));
        assert!(!vertical.contains(&cell(2, 0, 0)));
        for x in -2..=2 {
            world.set_batch((0..2).map(|y| (cell(x, y, 3), Material::Air)));
        }
        assert_eq!(slot(&world, hit, false).len(), 30);
        world.set_batch([(cell(0, 0, -2), Material::Wood)]);
        let mut mining = Mining::new(true);
        let rev = world.revision();
        assert_eq!(mining.quarry_cut(&mut world, camera, false), 0);
        assert_eq!(world.revision(), rev);
    }
}
