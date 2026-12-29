//! Pick supported positions in the active, potentially edited volume.
//! Leave a site vacant if it cannot support an animal.
use super::*;
use crate::collision_cache::BedPages;
use frontier_world::EditCursor;

// A local sweep cache repeats every 4 m in X and Z. Larger packs use a
// single hashed, two-way map, never one terrain snapshot per animal.
#[derive(Default)]
pub(super) struct GroundCache {
    local: Option<CollisionCache>,
    pages: BedPages,
    cursor: Option<EditCursor>,
}
impl GroundCache {
    pub(super) fn begin<'a>(
        &'a mut self,
        world: &'a World,
        count: usize,
    ) -> impl FnMut(Cell) -> Option<Material> + 'a {
        // Stay on the wide map after a pack loses members.
        let mut small = if count <= 3 && self.cursor.is_none() {
            Some(self.local.get_or_insert_with(Default::default).begin(world))
        } else {
            self.local = None;
            if let Some(cursor) = &self.cursor {
                match world.edit_candidates(cursor) {
                    Some(edits) => {
                        for c in edits {
                            self.pages.invalidate(c);
                        }
                    }
                    None => self.pages.clear(),
                }
            }
            self.cursor = Some(world.edit_cursor());
            None
        };
        let pages = &mut self.pages;
        move |c| {
            if let Some(local) = small.as_mut() {
                return local(c);
            }
            let m = pages.sample_with(c, || world.blocking_material(c));
            m.is_blocking().then_some(m)
        }
    }
}

// Outward arcs keep the first fox in front of the camera as a pack
// grows. Alternate left/right and vary the angle by row. The angular
// interval sets a minimum chord, not a fixed number of animals per arc.
fn arcs() -> impl Iterator<Item = (f64, f64)> {
    const GAP: f64 = 2.55;
    (0..5).flat_map(|row| {
        let radius = 6.95 + GAP * f64::from(row);
        let step = 2. * (0.5 * GAP / radius).asin();
        let shift = if row % 2 == 0 { 0. } else { 0.5 };
        let n = (0.68 / step + shift).floor() as i32;
        (0..=2 * n)
            .map(move |slot| {
                let k = if slot % 2 == 0 {
                    slot / 2
                } else {
                    -(slot + 1) / 2
                };
                let (sin, cos) = ((f64::from(k) + shift) * step).sin_cos();
                (radius * cos, radius * sin)
            })
            .filter(|&(x, z)| z.abs() <= 0.81 * x)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_cache_survives_conflicting_negative_pages_edits_and_world_changes() {
        let mut a = World::empty(7);
        let b = World::empty(7);
        let mut cache = GroundCache::default();
        let key = |k: i64| Cell {
            x: -131 + k * 64,
            y: 4,
            z: 9,
        };
        a.set(key(0), Material::Stone);
        assert_eq!(cache.begin(&a, 1)(key(0)), Some(Material::Stone));
        for k in 1..16 {
            a.set(key(k), Material::Soil);
        }
        {
            let mut sample = cache.begin(&a, 16);
            for k in (0..16).rev() {
                assert_eq!(sample(key(k)), Some(a.blocking_material(key(k))));
            }
        }
        assert!(cache.local.is_none());
        a.set(key(0), Material::Air);
        assert_eq!(cache.begin(&a, 1)(key(0)), None);
        assert_eq!(cache.begin(&a, 1)(key(1)), Some(Material::Soil));
        assert_eq!(cache.begin(&b, 16)(key(1)), None);
    }
}

pub(super) fn on_ground(
    world: &World,
    camera: Camera,
    ground: &impl Terrain,
    id: u64,
    occupied: &[Actor],
    rig: Rig,
) -> Option<Animal> {
    let (forward, right) = basis(camera);
    let s = rig.pitch;
    let reach = pair::Bounds::new(&rig).reach;
    let candidates = [
        (3.45, 0.),
        (3.7, -2.5),
        (3.7, 2.5),
        (4.55, -0.9),
        (4.55, 0.9),
        (2.65, -1.2),
        (2.65, 1.2),
        (5.5, -1.85),
        (5.5, 1.85),
        (4.8, -2.45),
        (4.8, 2.45),
        (5.8, 0.),
    ];
    let near = if id <= 3 { candidates.len() } else { 0 };
    candidates
        .into_iter()
        .take(near)
        .chain(arcs())
        .find_map(|(ahead, side)| {
            let probe = camera.position + forward * ahead + right * side;
            if occupied.iter().any(|a| {
                !matches!(a.owner,Owner::Flyer|Owner::Flock(_))
                    && (a.home - probe).with_y(0.).length_squared()
                        < (a.bounds.reach + reach).powi(2)
            }) {
                return None;
            }
            let floor = ground.floor(probe, 0.2, 6.)?;
            let mut lo = floor;
            let mut hi = floor;
            for leg in &rig.limbs {
                let paw = (probe + leg.rest).with_y(floor);
                let height = ground.floor(paw, 4. * s, 4. * s)?;
                if world.contains_water(
                    voxel_grid().checked_cell(paw.with_y(height + 0.5 * s).to_array())?,
                ) {
                    return None;
                }
                lo = lo.min(height);
                hi = hi.max(height);
            }
            if hi - lo > 3. * s {
                return None;
            }
            let at = probe.with_y(hi + rig.clearance + 0.1 * s);
            if world.contains_water(
                voxel_grid().checked_cell(probe.with_y(floor + 0.5 * s).to_array())?,
            ) {
                return None;
            }
            let delta = at - camera.position;
            if delta.normalize().dot(camera.direction().as_dvec3()) < 0.7
                || frontier_world::raycast_cells(
                    camera.position.to_array(),
                    delta.to_array(),
                    delta.length(),
                    |c| {
                        let m = ground.material(c);
                        m.is_blocking().then_some(m)
                    },
                )
                .is_some()
            {
                return None;
            }
            let animal = Animal::new(rig.clone(), at).ok()?;
            let free = rig.parts().zip(animal.poses()).all(|(part, pose)| {
                part.cells.iter().all(|b| {
                    voxel_grid()
                        .checked_cell(pose.point(b.center).to_array())
                        .is_some_and(|c| !ground.material(c).is_blocking())
                })
            });
            free.then_some(animal)
        })
}

// Let Population pick local routes and social responses. A home goal
// counters long-term drift. A visible threat always overrides this goal.
pub(super) fn roam(pack: &mut Population, actors: &mut [Actor]) {
    for a in actors {
        if a.damage.active() {
            continue;
        }
        let Owner::Walker(id) = a.owner else {
            continue;
        };
        if a.returning {
            if pack.behavior(id) == Some(Behavior::Arrived) {
                pack.set_goal(id, None).unwrap();
                a.returning = false;
            }
        } else {
            let position = pack.animals().find(|(k, _)| *k == id).unwrap().1.body().at;
            if (position - a.home).with_y(0.).length_squared() > 25. {
                pack.set_goal(id, Some(a.home)).unwrap();
                a.returning = true;
            }
        }
    }
}
