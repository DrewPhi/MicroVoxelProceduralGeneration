//! Bounded scene inspection shared by headless hosts and editor clients.

use super::{offset, BodyVoxels, Result, Session, Update};
use frontier_world::{mechanics, raycast_solid, voxel_size, Cell, Material, World};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MAX_REGION_CELLS: u64 = 4096;
const MAX_RAY_M: f64 = 256.;
const MAX_NEAREST_M: f64 = 32.;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Scene,
    Materials,
    Cell {
        at: [i64; 3],
    },
    /// Half-open bounds in project-local cell coordinates.
    Mass {
        min: [i64; 3],
        max: [i64; 3],
    },
    Bounds {
        min: [i64; 3],
        max: [i64; 3],
    },
    /// Origin in meters relative to the project datum cell center.
    Ray {
        origin_m: [f64; 3],
        direction: [f64; 3],
        max_distance_m: f64,
    },
    Part {
        id: String,
    },
    /// Compare distance from a local cell center to occupied voxel centers.
    NearestPart {
        at: [i64; 3],
        max_distance_m: f64,
    },
}

fn axes(cell: Cell) -> [i64; 3] {
    [cell.x, cell.y, cell.z]
}

fn local(datum: Cell, cell: Cell) -> [i64; 3] {
    let datum = axes(datum);
    std::array::from_fn(|axis| axes(cell)[axis] - datum[axis])
}

fn name(material: Material) -> String {
    format!("{material:?}").to_ascii_lowercase()
}

fn bounds(cells: impl Iterator<Item = [i64; 3]>) -> Option<Value> {
    let mut cells = cells;
    let mut min = cells.next()?;
    let mut max = min;
    for cell in cells {
        min = std::array::from_fn(|axis| min[axis].min(cell[axis]));
        max = std::array::from_fn(|axis| max[axis].max(cell[axis]));
    }
    Some(json!({ "min": min, "max": max.map(|axis| axis + 1) }))
}

fn matches_current(world: &World, cell: Cell, material: Material) -> bool {
    world.is_constructed_solid(cell) && world.material_without_fluid(cell) == material
}

impl Session {
    pub fn query(&self, world: &World, query: Query) -> Result<Value> {
        let datum = self.origin;
        let value = match query {
            Query::Scene => json!({
                "description": self.describe(),
                "schema_version": 1,
                "units": {
                    "cell": "native lattice integer",
                    "voxel_edge_m": voxel_size(),
                    "world_datum_center_m": datum.center_m(),
                    "project_distance": "m relative to datum center",
                    "bounds": "min inclusive, max exclusive",
                    "project_tick_hz": 60,
                    "mass": "kg",
                    "force": "N",
                    "moment": "N m",
                },
                "limits": {
                    "region_cells": MAX_REGION_CELLS,
                    "ray_m": MAX_RAY_M,
                    "nearest_m": MAX_NEAREST_M,
                },
                "camera": { "world_eye_m": self.eye, "world_target_m": self.target },
                "ray_scope": "static solid world",
                "part_scope": "authored coordinates matching current construction material",
            }),
            Query::Materials => json!(Material::ALL.map(|m| {
                let (compression, tension) = mechanics::joint_strength(m);
                let toughness = mechanics::toughness(m);
                json!({
                    "id": name(m), "blocking": m.is_blocking(), "density_kg_m3": mechanics::density(m),
                    "color": m.color(), "compression_pa": compression, "tension_pa": tension,
                    "shear_pa": mechanics::shear_strength(m),
                    "crush_j_m3": toughness.is_finite().then_some(toughness)
                })
            })),
            Query::Cell { at } => {
                let cell = offset(datum, at)?;
                json!({
                    "at": at, "world_cell": axes(cell), "material": name(world.material(cell)),
                    "substrate": name(world.material_without_fluid(cell)),
                    "part_id": self.part_at(world, cell)
                })
            }
            Query::Mass { min, max } | Query::Bounds { min, max } => {
                let first = offset(datum, min)?;
                let end = offset(datum, max)?;
                let size: [i64; 3] = std::array::from_fn(|axis| max[axis] - min[axis]);
                if size.iter().any(|&n| n <= 0) {
                    return Err("bounds must have positive extents".into());
                }
                let count = size.into_iter().map(|n| n as u64).product::<u64>();
                if count > MAX_REGION_CELLS {
                    return Err("bounds exceed the maximum query volume".into());
                }
                if matches!(query, Query::Mass { .. }) {
                    let bounds = frontier_world::volume_summary::CellBounds { min:first, max:end };
                    crate::moments::solid_mass(world,bounds,datum).map_or(Value::Null, |m|
                        json!({"kg":m.kg,"center_m":m.center.to_array(),"inertia_kg_m2":m.inertia.to_cols_array()}))
                } else {
                    let mut counts = [0_u64; Material::ALL.len()];
                    use frontier_world::{volume::Volume, volume_summary::CellBounds};
                    world.boxes(CellBounds { min: first, max: end }, &mut |b, m| {
                        counts[m as usize] += b.min.x.abs_diff(b.max.x)
                            * b.min.y.abs_diff(b.max.y)
                            * b.min.z.abs_diff(b.max.z);
                    });
                    let histogram: BTreeMap<_, _> = Material::ALL.into_iter().zip(counts)
                        .filter(|&(_, count)| count != 0)
                        .map(|(m, count)| (name(m), count)).collect();
                    json!({ "min": min, "max": max, "cells": count, "materials": histogram })
                }
            }
            Query::Ray { origin_m, direction, max_distance_m } => {
                if origin_m.iter().any(|n| !n.is_finite() || n.abs() > 6000.)
                    || direction.iter().any(|n| !n.is_finite())
                    || direction == [0.; 3]
                    || !(0. ..=MAX_RAY_M).contains(&max_distance_m)
                {
                    return Err("invalid ray origin, direction or distance".into());
                }
                let world_origin = datum.center_m();
                let origin = std::array::from_fn(|axis| world_origin[axis] + origin_m[axis]);
                json!(raycast_solid(world, origin, direction, max_distance_m).map(|hit| json!({
                    "at": local(datum, hit.cell), "world_cell": axes(hit.cell), "normal": hit.normal,
                    "distance_m": hit.distance, "material": name(hit.material),
                    "part_id": self.part_at(world, hit.cell)
                })))
            }
            Query::Part { id } => {
                let blueprint = self.parts.get(&id).ok_or("unknown authored part")?;
                let authored = blueprint.voxels();
                let surviving = authored.iter().filter(|&&(c, m)| matches_current(world, c, m)).count();
                json!({
                    "id": id, "authored_cells": authored.len(), "matching_cells": surviving,
                    "authored_bounds": bounds(authored.iter().map(|&(c, _)| local(datum, c)))
                })
            }
            Query::NearestPart { at, max_distance_m } => {
                if !(0. ..=MAX_NEAREST_M).contains(&max_distance_m) {
                    return Err("invalid nearest-part distance".into());
                }
                let origin = offset(datum, at)?;
                let edge = voxel_size();
                let limit_x = (max_distance_m / edge).ceil().min(65536.) as i64;
                let mut best = None;
                let mut best_squared = max_distance_m.powi(2);
                for (id, part) in &self.parts {
                    let voxels = part.voxels();
                    let low = voxels.partition_point(|&(cell, _)| cell.x < origin.x - limit_x);
                    for &(cell, material) in voxels[low..].iter().take_while(|&&(c, _)| c.x <= origin.x + limit_x) {
                        let squared = local(origin, cell).map(|v| (v as f64 * edge).powi(2)).into_iter().sum::<f64>();
                        if (squared < best_squared || squared == best_squared && best.is_none())
                            && matches_current(world, cell, material)
                        {
                            best = Some((id, cell));
                            best_squared = squared;
                        }
                    }
                }
                json!(best.map(|(id, cell)| json!({
                    "id": id, "at": local(datum, cell), "distance_m": best_squared.sqrt()
                })))
            }
        };
        Ok(json!({ "tick": self.tick, "revision": world.revision(), "result": value }))
    }

    fn part_at(&self, world: &World, cell: Cell) -> Option<&str> {
        if !world.is_constructed_solid(cell) {
            return None;
        }
        let material = world.material_without_fluid(cell);
        self.parts.iter().find_map(|(id, part)| {
            let voxels = part.voxels();
            let index = voxels.binary_search_by_key(&cell, |&(c, _)| c).ok()?;
            (voxels[index].1 == material).then_some(id.as_str())
        })
    }
}

impl Update {
    /// Handoff geometry is reported in its world cells at the time of release.
    /// Query the host's rigid body registry for its subsequent pose.
    pub fn status(&self) -> Value {
        let mut bodies = Vec::with_capacity(self.bodies.len().min(64));
        let mut released_kg = 0.;
        let mut released_cells = 0usize;
        let mut released_runs = 0usize;
        for body in &self.bodies {
            let mass = body.voxels.mass_kg();
            let runs = match &body.voxels {
                BodyVoxels::Detailed(_) => 0,
                BodyVoxels::Terrain(piece) => piece.runs().len(),
            };
            released_kg += mass;
            released_cells += body.voxels.len();
            released_runs += runs;
            if bodies.len() < 64 {
                let world_bounds = match &body.voxels {
                    BodyVoxels::Detailed(cells) => bounds(cells.iter().map(|v| axes(v.cell))),
                    BodyVoxels::Terrain(piece) => bounds(piece.runs().iter().flat_map(|&(base,top,_)| {
                        [axes(base), [base.x, top, base.z]]
                    })),
                };
                bodies.push(json!({
                    "pivot_world_cell": axes(body.pivot),
                    "cells": body.voxels.len(),
                    "mass_kg": mass,
                    "terrain_runs": runs,
                    "world_bounds": world_bounds,
                }));
            }
        }
        json!({
            "events": &self.events[..self.events.len().min(128)],
            "event_count": self.events.len(),
            "released_count": self.bodies.len(),
            "released_cells": released_cells,
            "released_kg": released_kg,
            "released_terrain_runs": released_runs,
            "released_sample": bodies,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::construction::Blueprint;
    use std::collections::VecDeque;

    #[test]
    fn queries_track_current_authored_material_and_reject_large_regions() {
        let origin = Cell {
            x: 10,
            y: 700,
            z: -9,
        };
        let mut world = World::new(7);
        world.set(origin, Material::Wood);
        let blueprint = Blueprint::new(vec![(origin, Material::Wood)]).unwrap();
        let session = Session {
            mechanisms: None,
            source: Vec::new(),
            origin,
            eye: [0.; 3],
            target: [0.; 3],
            placed: 1,
            parts: BTreeMap::from([("deck".into(), blueprint.into())]),
            actions: VecDeque::new(),
            channel: None,
            tick: 5,
        };
        let nearest = || Query::NearestPart {
            at: [0, 2, 0],
            max_distance_m: 2.,
        };
        let ray = || Query::Ray {
            origin_m: [0., 1., 0.],
            direction: [0., -1., 0.],
            max_distance_m: 2.,
        };
        let response = session.query(&world, nearest()).unwrap();
        assert_eq!(response["tick"], 5);
        assert_eq!(response["result"]["id"], "deck");
        assert_eq!(
            session.query(&world, ray()).unwrap()["result"]["part_id"],
            "deck"
        );
        assert!(session
            .query(
                &world,
                Query::Bounds {
                    min: [0; 3],
                    max: [20; 3]
                }
            )
            .is_err());
        let bounds = session
            .query(
                &world,
                Query::Bounds {
                    min: [0; 3],
                    max: [1; 3],
                },
            )
            .unwrap();
        assert_eq!(bounds["result"]["materials"]["wood"], 1);

        world.set(origin, Material::Stone);
        assert!(session.query(&world, nearest()).unwrap()["result"].is_null());
        let hit = session.query(&world, ray()).unwrap();
        assert_eq!(hit["result"]["material"], "stone");
        assert!(hit["result"]["part_id"].is_null());
    }

    #[test]
    fn documented_query_examples_deserialize_and_reject_unknown_fields() {
        let examples = include_str!("../../examples/queries.json");
        assert_eq!(
            serde_json::from_str::<Vec<Query>>(examples).unwrap().len(),
            7
        );
        assert!(
            serde_json::from_str::<Query>(r#"{"op":"cell","at":[0,0,0],"ignored":true}"#).is_err()
        );
    }
}
