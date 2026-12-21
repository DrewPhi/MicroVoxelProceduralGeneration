//! Explicit collection of intact hand-sized fragments. Storage uses the
//! same occupied cells and colors as a loose body, never a synthetic item.
use super::*;

const REACH: f64 = 1.85;
const VOLUME: f64 = 0.012;
#[derive(Default)]
pub(super) struct Bag {
    pub pieces: Vec<Loose>,
    pub cooldown: f32,
}

impl Bag {
    pub fn volume(&self) -> f64 {
        self.pieces
            .iter()
            .map(|p| p.voxels.len() as f64 * f64::from(p.edge).powi(3))
            .sum()
    }
    pub fn valid(&self) -> bool {
        self.volume() <= VOLUME
            && self.pieces.len() <= 4096
            && self.pieces.iter().all(|p| {
                (p.edge == EDGE || p.edge == voxel_size() as f32)
                    && p.voxels.len() <= 4096
                    && p.body.shape.size.max_element() <= 0.65
                    && p.voxels
                        .iter()
                        .map(|v| v.cell)
                        .collect::<HashSet<_>>()
                        .len()
                        == p.voxels.len()
            })
    }
}

impl Mining {
    pub(crate) fn salvage(
        &mut self,
        world: &World,
        camera: Camera,
        gather: bool,
        release: bool,
        dt: f32,
    ) {
        if !crate::physics::enabled() || !dt.is_finite() || dt <= 0. {
            return;
        }
        self.bag.cooldown = (self.bag.cooldown - dt.min(0.1)).max(0.);
        if self.bag.cooldown > 0. || gather == release || self.stroke.is_some() {
            return;
        }
        self.bag.cooldown = 0.18;
        let eye = camera.position;
        let dir = camera.direction().as_dvec3();
        let mut candidates = Vec::new();
        self.debris.near_walk(
            eye,
            DVec3::splat(REACH + 0.5),
            self.fractures.len(),
            &mut candidates,
        );
        let mut occupied = HashMap::new();
        for &id in &candidates {
            let piece = &self.fractures[id];
            if piece.body.pose.center.distance(eye)
                > REACH + f64::from(piece.body.shape.size.length())
            {
                continue;
            }
            for v in &piece.voxels {
                let local = v.cell.as_vec3() * piece.edge - piece.local_center;
                let cell = Cell::from_meters(
                    (piece.body.pose.center + (piece.body.pose.orientation * local).as_dvec3())
                        .to_array(),
                );
                occupied.entry(cell).or_insert(id);
            }
        }
        let visible = |point: DVec3, ignore: Option<usize>| {
            let d = point - eye;
            let distance = d.length();
            if distance > REACH || distance < 0.01 {
                return false;
            }
            if self
                .detached
                .iter()
                .any(|b| b.ray(eye, d.as_vec3().normalize(), distance).is_some())
            {
                return false;
            }
            frontier_world::raycast_cells(eye.to_array(), d.to_array(), distance, |c| {
                if occupied.get(&c).is_some_and(|&owner| Some(owner) != ignore) {
                    return Some(Material::Stone);
                }
                let m = world.blocking_material(c);
                m.is_blocking().then_some(m)
            })
            .is_none()
        };
        if gather {
            let room = VOLUME - self.bag.volume();
            let mut choices = Vec::new();
            for id in candidates {
                let p = &self.fractures[id];
                if p.voxels.len() as f64 * f64::from(p.edge).powi(3) > room
                    || p.voxels.len() > 4096
                    || self.bag.pieces.len() >= 4096
                    || p.body.shape.size.max_element() > 0.65
                    || p.body.velocity.length_squared() > 2.25
                {
                    continue;
                }
                let d = p.body.pose.center - eye;
                let along = d.dot(dir);
                let miss = d - along * dir;
                if along <= 0. || d.length() > REACH || miss.length_squared() > 0.4 * 0.4 {
                    continue;
                }
                choices.push((miss.length_squared() + 0.025 * d.length_squared(), id));
            }
            choices.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            for (_, id) in choices.into_iter().take(24) {
                let chip = &self.fractures[id];
                if !chip.voxels.iter().any(|v| {
                    let local = v.cell.as_vec3() * chip.edge - chip.local_center;
                    visible(
                        chip.body.pose.center + (chip.body.pose.orientation * local).as_dvec3(),
                        Some(id),
                    )
                }) {
                    continue;
                }
                let p = self.debris.extract(&mut self.fractures, id);
                self.bag.pieces.push(p);
                break;
            }
        } else if let Some(chip) = self.bag.pieces.last() {
            // Drop under gravity. Require clearance along the release ray
            // and keep every voxel outside the player hull.
            for range in [0.9, 0.7, 1.1, 1.4] {
                let destination = eye + dir * range;
                let pose = chip.body.pose;
                if !chip.body.shape.probes.iter().all(|&local| {
                    let pt = destination + (pose.orientation * local).as_dvec3();
                    let d = (pt - eye).abs();
                    d.x.max(d.z) > 0.225 + f64::from(chip.edge) && visible(pt, None)
                }) {
                    continue;
                }
                let mut chip = self.bag.pieces.pop().unwrap();
                chip.body.pose.center = destination;
                chip.previous = chip.body.pose;
                chip.body.velocity = Vec3::ZERO;
                chip.body.angular = Vec3::ZERO;
                chip.body.clock = 0.;
                chip.body.sleep = 0.;
                chip.quiet = 0.;
                chip.support_cell = None;
                chip.exchange = Default::default();
                self.fractures.push(chip);
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(c: Cell) -> Loose {
        Loose::new(
            vec![Voxel {
                cell: IVec3::ZERO,
                color: Rgb::GRAY,
                pinned: false,
            }],
            center(c),
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        )
    }

    #[test]
    fn salvage_requires_reach_visibility_and_preserves_shape_across_save() {
        if !crate::physics::enabled() {
            return;
        }
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let wall = offset(c, IVec3::NEG_Z * 11);
        let mut w = World::new(17);
        let mut m = Mining::new(true);
        let mut camera = Camera {
            position: center(c) - DVec3::Z * 3.,
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        m.fractures.push(chip(c));
        m.salvage(&w, camera, true, false, 0.05);
        assert!(m.bag.pieces.is_empty());
        camera.position = center(c) - DVec3::Z;
        w.set(wall, Material::Stone);
        m.bag.cooldown = 0.;
        m.salvage(&w, camera, true, false, 0.05);
        assert!(m.bag.pieces.is_empty());
        w.set(wall, Material::Air);
        m.bag.cooldown = 0.;
        m.salvage(&w, camera, true, false, 0.05);
        assert!(m.fractures.is_empty());
        let bytes =
            session::encode(&w, &m, &mut crate::play_water::Interactions::default()).unwrap();
        let (mut w, mut m, _) = session::load(World::new(17), true, vec![], Some(&bytes)).unwrap();
        assert_eq!(m.bag.pieces.len(), 1);
        assert!(m.fractures.is_empty());
        m.prepare_foot_contact(center(c) + DVec3::Y, [0., 1.], 0.05, 0.);
        assert_eq!(m.walking_material(c), None);
        assert_eq!(m.foot.impulses, 0);
        w.set(wall, Material::Stone);
        m.salvage(&w, camera, false, true, 0.05);
        assert!(m.fractures.is_empty());
        w.set(wall, Material::Air);
        m.bag.cooldown = 0.;
        m.salvage(&w, camera, false, true, 0.05);
        assert!(m.bag.pieces.is_empty());
        assert_eq!(m.fractures.len(), 1);
        assert_eq!(m.fractures[0].voxels[0].color, Rgb::GRAY);
        assert_eq!(m.fractures[0].voxels[0].cell, IVec3::ZERO);
        m.advance(&mut w, camera, false, 0.05);
        assert!(m.fractures[0].body.velocity.y < 0.);
    }

    #[test]
    fn salvage_repairs_sleeping_indices_without_waking_neighbors() {
        if !crate::physics::enabled() {
            return;
        }
        let mut w = World::new(17);
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let floor = offset(c, IVec3::NEG_Y);
        w.set(floor, Material::Stone);
        let mut m = Mining::new(true);
        for _ in 0..3 {
            let mut piece = chip(c);
            piece.support_cell = Some(floor);
            piece.quiet = 0.5;
            m.fractures.push(piece);
        }
        m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        assert!(m.debris.active.is_empty());
        m.bag.pieces.push(m.debris.extract(&mut m.fractures, 0));
        assert!(m.debris.active.is_empty());
        m.debris.wake(&mut m.fractures, floor);
        m.debris.active.sort_unstable();
        assert_eq!(m.debris.active, [0, 1]);
        m.advance(&mut w, Camera::fixture(), false, 1. / 60.);
        assert_eq!(m.fractures.len(), 2);
        assert_eq!(m.bag.pieces.len(), 1);
    }

    #[test]
    fn salvage_rejects_overfilled_storage() {
        let c = Cell {
            x: 0,
            y: 1200,
            z: 0,
        };
        let mut bag = Bag::default();
        for _ in 0..(VOLUME / voxel_size().powi(3)).floor() as usize {
            bag.pieces.push(chip(c));
        }
        assert!(bag.valid());
        bag.pieces.push(chip(c));
        assert!(!bag.valid());
    }
}
