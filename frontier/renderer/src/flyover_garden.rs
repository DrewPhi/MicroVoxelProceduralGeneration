//! One persistent standing world. Fracture transfers detached cells out of
//! the standing scene. The survey has no simulation clock or debris pass.
use crate::Result;
use frontier_habitat::{atlas, climate, Audit};
use frontier_world::{highlands, raycast, volume_fbm, Cell, Material, World};
use glam::{DVec3, IVec3};
use serde_json::{json, Value};

pub(super) struct Garden {
    original: World,
    root: Cell,
    eye: DVec3,
    slice: Vec<Cell>,
    frame: usize,
}

impl Garden {
    pub(super) fn find(world: &World, x: f64, z: f64) -> Result<Self> {
        if !volume_fbm::earth::enabled() {
            return Err("garden replay requires Earth".into());
        }
        let c = Cell::from_meters([x, 0., z]);
        let y = world.column(c.x, c.z).ground_height_cells();
        let center = IVec3::from_array(crate::highland_edits::point(Cell { y, ..c })
            .ok_or("garden anchor outside the terrain journal")?);
        let origin = (center >> 10u32) - IVec3::splat(112);
        let mut weather = Vec::new();
        climate(origin, &mut weather, world.seed() as u32);
        let recipe = highlands::recipe(world.seed());
        let audit = Audit { atlas: atlas(), climate: &weather, origin, recipe };
        let mut sampler = volume_fbm::Sampler::new(recipe);
        let key = audit.site_key(center);
        let mut offsets: Vec<_> = (-16i32..=16)
            .flat_map(|x| (-16..=16).map(move |z| (x, z)))
            .collect();
        offsets.sort_by_key(|&(x, z)| x * x + z * z);
        for (dx, dz) in offsets {
            for dy in [0, -1, 1, -2, 2] {
                let Some(tree) = audit.site(key + IVec3::new(dx, dy, dz), &mut sampler) else {
                    continue;
                };
                if !tree.is_tree() || tree.height_m(audit.atlas) < 4. {
                    continue;
                }
                let root = Cell {
                    x: tree.root.x.into(),
                    y: (tree.root.y + highlands::DATUM).into(),
                    z: tree.root.z.into(),
                };
                // Leave enough dry native terrain for the wall and excavation.
                if root.y < 64 || [(16, -8), (48, -8), (-48, -36), (-24, -12)]
                    .into_iter().any(|(x, z)| {
                        world.column(root.x + x, root.z + z).ground_height_cells()
                            .abs_diff(root.y) > 16
                    })
                {
                    continue;
                }
                let mut slice = Vec::new();
                tree.visit_occupied(audit.atlas, |v| {
                    if v.y == 24 {
                        let p = Cell { x: root.x + i64::from(v.x), y: root.y + 24,
                            z: root.z + i64::from(v.z) };
                        if world.material(p) == Material::Wood {
                            slice.push(p);
                        }
                    }
                });
                if slice.len() < 6 {
                    continue;
                }
                // A notch in the front third must be visible in the original.
                slice.sort_by_key(|p| (p.z, p.x.abs_diff(root.x)));
                let eye = DVec3::from_array(root.center_m()) + DVec3::new(0., 4.25, -8.5);
                let to = DVec3::from_array(slice[0].center_m()) - eye;
                if super::roof(world, eye.x, eye.z) + 0.5 <= eye.y
                    && raycast(world, eye.to_array(), to.to_array(), to.length())
                        .is_some_and(|hit| hit.cell == slice[0])
                {
                    return Ok(Self { original: world.clone(), root, eye, slice, frame: 0 });
                }
            }
        }
        Err("no unobstructed trunk with dry garden ground near the replay anchor".into())
    }

    pub(super) fn advance(&mut self, world: &mut World) -> Result<([f64; 3], Value)> {
        let mut eye = self.eye;
        let root = self.root;
        let mut released = 0;
        let phase = match self.frame {
            0 => "before",
            1 | 2 => {
                let (front, back) = self.slice.split_at(self.slice.len() / 3);
                let cuts = if self.frame == 1 { front } else { back };
                world.set_batch(cuts.iter().map(|&c| (c, Material::Air)));
                let pieces = world.detach_cut_trees(cuts);
                released = pieces.iter().map(|p| p.voxels.len()).sum::<usize>();
                let crown = pieces.iter().flat_map(|p| &p.voxels)
                    .any(|v| v.cell.y > root.y + 48);
                if crown != (self.frame == 2) {
                    return Err("expected the crown to fall only on completing the cut".into());
                }
                if self.frame == 1 { "partial" } else { "felled" }
            }
            3 | 4 => {
                let wall = self.frame == 3;
                let (xs, zs) = if wall { (16..48, -8..-4) } else { (-48..-24, -36..-12) };
                let mut cells = Vec::new();
                for x in xs {
                    for z in zs.clone() {
                        let (x, z) = (root.x + x, root.z + z);
                        let y = world.column(x, z).ground_height_cells();
                        let ys = if wall { y..root.y + 32 } else { y - 32..y + 8 };
                        cells.extend(ys.map(|y| Cell { x, y, z }));
                    }
                }
                let material = if wall { Material::Stone } else { Material::Air };
                world.set_batch(cells.iter().map(|&c| (c, material)));
                if !wall {
                    released = world.detach_cut_trees(&cells).iter().map(|p| p.voxels.len()).sum();
                }
                if wall { "wall" } else { "dug" }
            }
            5 => {
                eye.x += if eye.x > 0. { -16384. } else { 16384. };
                eye.y = 3200.;
                "away"
            }
            6 => "return",
            7 => {
                *world = self.original.clone();
                "undo"
            }
            _ => return Err("garden replay has eight frames".into()),
        };
        self.frame += 1;
        Ok((eye.to_array(), json!({
            "phase": phase,
            "root": crate::highland_edits::point(root),
            "released": released,
            "edits": world.terrain_edits().len()
        })))
    }
}
