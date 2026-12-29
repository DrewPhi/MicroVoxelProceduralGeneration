//! Independent six-face reference and ownership check at first transfer.
//! Posed bodies are checked again in flight, without pinning their payloads.
use super::*;
use frontier_world::{volume::Volume, volume_summary::CellBounds};

// One-cell guard around every side allows all six neighbors in the flood.
const WIDTH: usize = 258;
const PLANE: usize = WIDTH * 266;
const EMPTY: u8 = 0;
const PENDING: u8 = 1;
const CUT: u8 = 2;
const STANDING_CELL: u8 = 3;
const FREE: u8 = 4;
const TRANSFERRED: u8 = 5;

fn address(p: IVec3) -> Option<usize> {
    if !(-128..128).contains(&p.x) || !(0..264).contains(&p.y) || !(-64..64).contains(&p.z) {
        return None;
    }
    Some((p.x + 129) as usize + (p.y + 1) as usize * WIDTH + (p.z + 65) as usize * PLANE)
}

fn flood(cells: &mut [u8], stack: &mut Vec<usize>, seed: usize, mark: u8) -> usize {
    cells[seed] = mark;
    stack.push(seed);
    let mut count = 0;
    while let Some(k) = stack.pop() {
        count += 1;
        for n in [k - 1, k + 1, k - WIDTH, k + WIDTH, k - PLANE, k + PLANE] {
            if cells[n] == PENDING {
                cells[n] = mark;
                stack.push(n);
            }
        }
    }
    count
}

struct Probe {
    body: u64,
    // At the instant of release, both points are in the body's own grid.
    hole: Cell,
    wood: Cell,
    y: f64,
}

impl Probe {
    // Raycast the physical collider and the actual uploaded native words
    // along the same transformed line. This is CPU evidence, no GPU readback.
    fn ray(&self, b: &FallingBody, c: Cell, solid: bool) -> bool {
        let edge = voxel_size();
        let (point, q) = b.face_pose(c);
        let up = q * Vec3::Y;
        let eye = point + up.as_dvec3() * edge;
        let collision = b.ray(eye, -up, edge * 5.);
        let (pivot, rot) = b.model_pose();
        let start = (rot.conjugate() * (eye - pivot).as_vec3()).as_dvec3() + DVec3::splat(edge * 0.5);
        let dir = (rot.conjugate() * -up).as_dvec3();
        let grids = b.upload.as_deref().unwrap_or(&b.grids);
        let render = frontier_world::raycast_cells(start.to_array(), dir.to_array(), edge * 5., |at| {
            grids.grid.iter().find_map(|grid| {
                let word = grid.sample(coords(at), &grids.cells);
                (word != 0).then(|| Material::ALL[(word >> 24) as usize])
            })
        });
        [render, collision].into_iter().all(|hit| {
            if solid {
                hit.is_some_and(|h| h.material == Material::Wood && h.cell == c)
            } else {
                hit.is_none()
            }
        })
    }

    fn clear(&self, b: &FallingBody) -> bool {
        self.ray(b, self.hole, false) && self.ray(b, self.wood, true)
    }
}

pub(super) struct Audit {
    states: Vec<u8>,
    expected_cut: usize,
    expected_standing: usize,
    expected_moving: usize,
    standing: usize,
    moving: usize,
    duplicates: usize,
    extra: usize,
    rest: usize,
    released_bores: usize,
    flown: u64,
    panels: Vec<Probe>,
    unique: Option<bool>,
}

impl Audit {
    pub(super) fn new(layout: Layout, row: &Blueprint) -> crate::Result<Self> {
        let mut states = vec![EMPTY; PLANE * 130];
        let mut expected_cut = 0;
        let mut roots = Vec::new();
        for j in STATIONS {
            for &(c, m) in row.voxels() {
                let p = coords(c) + IVec3::Z * j;
                let k = address(p).ok_or("Hangar outside the reference lattice")?;
                if m != Material::Wood || states[k] != EMPTY || layout.local(layout.at_local(p)) != p {
                    return Err("Overlapping, misaligned or non-timber bay".into());
                }
                // Independent squared-distance test, no shared blast traversal.
                if (p - ORIGIN).length_squared() <= 100 * 100 {
                    states[k] = CUT;
                    expected_cut += 1;
                } else {
                    states[k] = PENDING;
                    if p.y == 0 {
                        roots.push(k);
                    }
                }
            }
        }
        let mut stack = Vec::new();
        let mut expected_standing = 0;
        for k in roots {
            if states[k] == PENDING {
                expected_standing += flood(&mut states, &mut stack, k, STANDING_CELL);
            }
        }
        let mut expected_moving = 0;
        for (i, j) in stations() {
            let marker = address(IVec3::new(i - 3, 143, j)).unwrap();
            if states[marker] != PENDING {
                return Err("Panel remains attached to grade or shares a surviving face".into());
            }
            expected_moving += flood(&mut states, &mut stack, marker, FREE);
        }
        if (expected_cut, expected_standing, expected_moving) != (69_070, 280_208, 64_418)
            || expected_cut + expected_standing + expected_moving != STANDING
        {
            return Err("Hangar cut or connectivity differs from the fixture".into());
        }
        Ok(Self {
            states,
            expected_cut,
            expected_standing,
            expected_moving,
            standing: 0,
            moving: 0,
            duplicates: 0,
            extra: 0,
            rest: 0,
            released_bores: 0,
            flown: 0,
            panels: Vec::with_capacity(BLOCKS),
            unique: None,
        })
    }

    pub(super) fn check_rest(&mut self, world: &World, layout: Layout) -> crate::Result<()> {
        self.rest = 0;
        for (i, j) in stations() {
            for (x, solid) in [(i - 4, false), (i - 3, true)] {
                let top = layout.at_local(IVec3::new(x, 143, j));
                let eye = center(top) + DVec3::Y * voxel_size();
                let hit =
                    frontier_world::raycast_solid(world, eye.to_array(), [0., -1., 0.], voxel_size() * 5.);
                let expected = if solid { Material::Wood } else { Material::Air };
                if hit.map(|h| (h.cell, h.material)) != solid.then_some((top, Material::Wood))
                    || (0..4).any(|y| world.material(offset(top, -IVec3::Y * y)) != expected)
                {
                    return Err("Incorrect standing panel bore or missing rim".into());
                }
            }
            self.rest += 1;
        }
        Ok(())
    }

    pub(super) fn transfer(&mut self, layout: Layout, body: &FallingBody) {
        let (pivot, q) = body.model_pose();
        if q != Quat::IDENTITY {
            self.extra += body.native_cells();
            return;
        }
        let base = Cell::from_meters(pivot.to_array());
        let domain = CellBounds {
            min: Cell {
                x: i32::MIN as i64,
                y: i32::MIN as i64,
                z: i32::MIN as i64,
            },
            max: Cell {
                x: i32::MAX as i64 + 1,
                y: i32::MAX as i64 + 1,
                z: i32::MAX as i64 + 1,
            },
        };
        let mut probe = None;
        body.solids(domain, &mut |r, m| {
            for x in r.min.x..r.max.x {
                for y in r.min.y..r.max.y {
                    for z in r.min.z..r.max.z {
                        let local = Cell { x, y, z };
                        let p = layout.local(offset(base, coords(local)));
                        let Some(k) = address(p) else {
                            self.extra += 1;
                            continue;
                        };
                        match self.states[k] {
                            FREE if m == Material::Wood => {
                                self.states[k] = TRANSFERRED;
                                self.moving += 1;
                                if p.y == 143 && STATIONS.contains(&(p.x + 3)) && STATIONS.contains(&p.z) {
                                    if probe.is_some() {
                                        self.duplicates += 1;
                                    }
                                    probe = Some(Probe {
                                        body: body.id,
                                        hole: offset(local, -layout.across),
                                        wood: local,
                                        y: body.world_pose().0.y,
                                    });
                                }
                            }
                            TRANSFERRED => self.duplicates += 1,
                            _ => self.extra += 1,
                        }
                    }
                }
            }
        });
        if let Some(probe) = probe {
            self.released_bores += usize::from(probe.clear(body));
            self.panels.push(probe);
        }
    }

    pub(super) fn track(&mut self, bodies: &[FallingBody]) {
        if self.flown == u64::MAX {
            return;
        }
        for (i, probe) in self.panels.iter().take(BLOCKS).enumerate() {
            if self.flown & (1 << i) != 0 {
                continue;
            }
            if let Some(b) = bodies.iter().find(|b| b.id == probe.body) {
                if !b.sleeping() && probe.y - b.world_pose().0.y > 2. * voxel_size() && probe.clear(b) {
                    self.flown |= 1 << i;
                }
            }
        }
    }

    pub(super) fn panels(&self) -> usize {
        self.panels.len()
    }
    pub(super) fn finished(&self) -> bool {
        self.unique.is_some()
    }

    pub(super) fn finish(&mut self, world: &World, layout: Layout, direct: usize) {
        for (c, m) in world.terrain_edits() {
            let Some(k) = address(layout.local(c)) else {
                continue;
            };
            if m == Material::Wood && self.states[k] == STANDING_CELL {
                self.standing += 1;
            } else if m != Material::Air && self.states[k] != EMPTY {
                self.duplicates += 1;
            }
        }
        self.unique = Some(
            self.duplicates == 0
                && self.extra == 0
                && self.standing == self.expected_standing
                && self.moving == self.expected_moving
                && direct == self.expected_cut,
        );
        // Body IDs and local probe cells are all we need after transfer.
        self.discard_reference();
    }

    pub(super) fn discard_reference(&mut self) {
        self.states = Vec::new();
    }

    pub(super) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "expected_direct":self.expected_cut,
            "expected_standing":self.expected_standing,
            "expected_released":self.expected_moving,
            "standing_after":self.standing,
            "released":self.moving,
            "released_kg":kg(self.moving),
            "panels_released":self.panels.len(),
            "bores_at_rest":self.rest,
            "bores_at_release":self.released_bores,
            "bores_in_flight":self.flown.count_ones(),
            "duplicate_cells":self.duplicates,
            "unexpected_cells":self.extra,
            "unique_standing_transfer":self.unique,
        })
    }
}
