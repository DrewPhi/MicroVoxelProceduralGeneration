//! Connect the native pressure solver to the supplied Earth waterways.
//! The watershed identifies a layer, never the occupancy inside it. Read
//! the live wet run and its free space again after every intersecting edit.
use super::*;
use std::collections::HashMap;

fn supplied(world: &World, c: Cell) -> bool {
    world.cell_overrides(c).1.is_none() && world.contains_water(c)
}

fn span(world: &World, x: i64, z: i64) -> Option<[i64; 2]> {
    let [bottom, top] = world.highlands_watershed.as_ref()?.water_span(x, z)?;
    let wet = Cell { x, y: top, z };
    let above = Cell { y: top + 1, ..wet };
    // An excavated surface, a sealed pipe and an explicit fluid override
    // belong to their other owners. Never guess a new head across a gap.
    (supplied(world, wet)
        && world.material(above) == Material::Air
        && world.cell_overrides(above).1.is_none())
        .then_some([bottom, top])
}

impl Patch {
    pub(super) fn channel(world: &World, origin: [i64; 2], stage: f64) -> Self {
        let mut columns = vec![Column::default(); COUNT];
        let mut depth = vec![0.; COUNT];
        for (i, column) in columns.iter_mut().enumerate() {
            let x = origin[0] + (i % SIDE) as i64;
            let z = origin[1] + (i / SIDE) as i64;
            let Some([bottom, top]) = span(world, x, z) else { continue };
            let head = top + 1;
            let count = (1..=10.min(head - bottom))
                .take_while(|&d| supplied(world, Cell { x, y: head - d, z }))
                .count() as u8;
            let room = (head..head + i64::from(MAX_LIFT))
                .take_while(|&y| {
                    let c = Cell { x, y, z };
                    world.cell_overrides(c).1.is_none() && world.material(c) == Material::Air
                })
                .count() as u8;
            *column = Column { head: head as i32, depth: count, room };
            depth[i] = (f32::from(count) * voxel_size() as f32).min(ACTIVE_DEPTH_M);
        }
        // A single survey can contain a lake, a bend and the plunge pool.
        // Their individual currents are applied by Water::current. Adding
        // the velocity at the survey centre would advect unrelated layers.
        Self { stage, ..Self::new(origin, columns, depth, [0.; 2]) }
    }
}

impl Surface {
    /// Exclusive resting and displaced heads, in native world cells.
    pub(super) fn channel_heads(&self, cell: Cell) -> Option<(i64, i64)> {
        self.regions().find_map(|region| {
            let p = region.patch.as_ref()?;
            if p.stage == 0. { return None; }
            let i = p.index([cell.x, cell.z])?;
            let col = p.columns[i];
            let head = i64::from(col.head);
            (col.depth != 0).then(|| (head, head + i64::from(region.positions[i])))
        })
    }

    /// Motion must be injected relative to the resting head, including
    /// when the player is riding a previously published crest.
    pub(crate) fn coupled_stage(&self, world: &World, point: DVec3, stage: f64) -> Option<f64> {
        let dx = voxel_size();
        let c = Cell::from_meters(point.to_array());
        if let Some((head, moved)) = self.channel_heads(c) {
            if stage == head as f64 * dx || (stage - moved as f64 * dx).abs() <= 0.5 * dx {
                return Some(head as f64 * dx);
            }
        }
        if stage > 0. {
            if let Some([bottom, top]) = span(world, c.x, c.z) {
                let head = (top + 1) as f64 * dx;
                let contact = (stage / dx).floor() as i64;
                // A body can report an immersed contact centre. Follow
                // only the contiguous upper layer, never a lower aquifer.
                if contact >= bottom && stage <= head + dx
                    && head - stage <= f64::from(ACTIVE_DEPTH_M)
                    && (contact..=top).all(|y| supplied(world, Cell { y, ..c }))
                {
                    return Some(head);
                }
            }
        }
        (stage.abs() <= f64::from(self.ocean.field.limit() + MAX_LIFT) * dx).then_some(0.)
    }

    pub(super) fn plunge(&mut self, world: &World, dt: f32) {
        if dt <= 0. || world.highlands_watershed.is_none() { return; }
        let dx = voxel_size();
        let mut start = 0;
        while start < self.stream.impacts().len() {
            // The pressure kernel admits a radius up to 55 cm. Divide
            // wide sheets among adjacent contacts. Never bridge a dam.
            let rest = &self.stream.impacts()[start..];
            let width = rest.len().div_ceil(rest.len().div_ceil(15));
            let n = 1 + rest[..width].windows(2).take_while(|w| {
                let (a, b) = (w[0].0, w[1].0);
                a.x + 1 == b.x && a.y == b.y && a.z.abs_diff(b.z) <= 2
            }).count();
            start += n;
            let sheet = &rest[..n];
            let force = sheet.iter().map(|v| v.1).sum::<f64>();
            let cell = sheet[n / 2].0;
            let Some([bottom, top]) = span(world, cell.x, cell.z) else { continue };
            if top != cell.y || force <= 0. { continue; }
            let stage = (top + 1) as f64 * dx;
            // Project the jet load onto the solver's 8.5 cm momentum
            // layer. The deeper column absorbs the remainder.
            let depth = ((top - bottom + 1) as f64 * dx).min(f64::from(ACTIVE_DEPTH_M));
            let impulse = force * (f64::from(IMPULSE_DEPTH_M) / depth).min(1.) * f64::from(dt);
            let at = DVec3::from_array(cell.center_m()).with_y(stage);
            self.push(world, at, stage, -Vec3::Y * impulse as f32, 0.5 * n as f64 * dx);
        }
    }

    /// Publish only the difference from the supplied native water. Sea
    /// crossings read the signed lift directly. Both surfaces also share
    /// the three pressure-residue bits used for reflected-light slopes.
    pub(crate) fn publish_highlands(
        &self,
        cells: &mut HashMap<Cell, bool>,
        mut upload: impl FnMut([i32; 4], &[u8]),
    ) {
        for region in std::iter::once(self).chain(&self.satellites) {
            let Some(p) = region.patch.as_ref().filter(|p| p.age < LIFE || region.bounds.is_some()) else {
                continue;
            };
            let mut packed = [0; COUNT];
            region.pack_surface(&mut packed);
            let channel = p.stage != 0.;
            if channel {
                if let Some((_, b, lifts)) = region.frame() {
                    for z in b.min[2]..b.max[2] {
                        for x in b.min[0]..b.max[0] {
                            let i = z as usize * SIDE + x as usize;
                            let delta = i64::from(lifts[i]);
                            if delta == 0 { continue; }
                            let head = i64::from(p.columns[i].head);
                            for y in head + delta.min(0)..head + delta.max(0) {
                                let c = Cell {
                                    x: p.origin[0] + i64::from(x),
                                    y,
                                    z: p.origin[1] + i64::from(z),
                                };
                                cells.insert(c, delta > 0);
                            }
                        }
                    }
                }
            }
            upload([p.origin[0] as i32, p.origin[1] as i32, i32::from(channel), 0], &packed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlands_contacts_use_published_wake_pressure_without_moving_occupancy() {
        let mut p = super::super::tests::flat();
        p.age = 0.;
        let dx = voxel_size() as f32;
        p.height[0] = -0.25 * dx;
        let mut water = Surface { patch: Some(p), ..Default::default() };
        let mut cells = HashMap::new();
        let mut uploads = 0;
        water.publish_highlands(&mut cells, |_, packed| {
            uploads += 1;
            assert_eq!(packed[0] & 31, 0);
            assert_eq!(packed[0] as i8 >> 5, -2);
        });
        assert_eq!(uploads, 1);
        assert!(cells.is_empty() && water.frame().is_none());

        let p = water.patch.as_mut().unwrap();
        for lift in -8i8..=8 {
            for residue in -4i8..=3 {
                let i = ((lift + 8) as usize) * 8 + (residue + 4) as usize;
                p.occupied[i] = lift;
                p.height[i] = dx * (f32::from(lift) + f32::from(residue) / 8.);
            }
        }
        water.positions.clone_from(&p.occupied);
        water.bounds = p.bounds();
        water.publish_highlands(&mut cells, |_, packed| {
            for (i, &byte) in packed.iter().take(17 * 8).enumerate() {
                let signed = i32::from(byte as i8);
                assert_eq!((signed << 27) >> 27, (i / 8) as i32 - 8);
                assert_eq!(signed >> 5, (i % 8) as i32 - 4);
            }
        });
        assert!(cells.is_empty());
    }

    #[test]
    fn highlands_contacts_use_published_wake_in_a_supplied_pool() {
        let mut world = World::highlands(44);
        let mut basin = frontier_world::highlands_water::generate_watershed(&world, [53204, -94475]).unwrap();
        world.replay_terrain_edits(std::mem::take(&mut basin.spring.edits));
        let spring = &basin.spring;
        world.highlands_spring = Some([spring.source, spring.lip, spring.pool]);
        world.highlands_watershed = Some(std::sync::Arc::new(basin));
        let mut water = crate::play_water::Interactions::default();
        let s = &mut water.motion;
        s.stream.advance(&mut world, 0.);
        let revision = world.revision();
        let mut cells = HashMap::new();
        for _ in 0..24 {
            s.plunge(&world, 1. / 30.);
            s.finish_replay_patch(&world);
            s.advance(1. / 30.);
            s.publish_highlands(&mut cells, |header, _| assert_eq!(header[2], 1));
            if !cells.is_empty() { break; }
        }
        assert!(s.contacts > 0 && !cells.is_empty());
        assert_eq!(world.revision(), revision);
        assert_eq!(cells.values().filter(|v| **v).count() * 2, cells.len());
        s.stream = Default::default();
        let snapshot = s.collision_snapshot();
        for (&c, &wet) in &cells {
            assert_ne!(world.contains_water(c), wet);
            assert_eq!(s.is_water(&world, c), wet);
            assert_eq!(snapshot.is_water(&world, c), wet);
        }
        let crest = *cells.iter().find(|(_, v)| **v).unwrap().0;
        let (head, moved) = s.channel_heads(crest).unwrap();
        let feet = Cell { y: head - 1, ..crest };
        let eye = DVec3::from_array(feet.center_m()) + DVec3::Y * crate::walking::EYE_HEIGHT;
        let swimmer = crate::medium::character(&world, Some(&water), eye);
        assert_eq!(swimmer.surface, Some(moved as f64 * voxel_size()));
        assert_eq!(swimmer.wake_stage, Some(head as f64 * voxel_size()));
        world.set(crest, Material::Stone);
        water.motion.observe(&world);
        assert!(!water.motion.is_water(&world, crest));
        assert!(!water.motion.collision_snapshot().is_water(&world, crest));
    }
}
