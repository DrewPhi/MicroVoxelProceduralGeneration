//! On-foot construction with material gathered through the native salvage bag.

use super::*;
use crate::{player_edit, shared_world::Reach};
use frontier_world::construction::{Blueprint, EditPreview, History, QuarterTurn};
use winit::{event::ElementState, keyboard::KeyCode};

// Standing eye height is 1.6875 m. The working distance leaves room
// to aim over the last row and extend it without standing on the edge.
const REACH: f64 = 2.35;
const MAX_CELLS: usize = 256;

#[derive(Default)]
pub(super) struct Build {
    enabled: bool,
    message: String,
    cells: Vec<Cell>,
}

struct Deck {
    material: Material,
    pieces: Vec<usize>,
    edit: EditPreview,
}

fn native_materials(piece: &Loose) -> Option<&[Material]> {
    if piece.edge != voxel_size() as f32 {
        return None;
    }
    piece
        .materials
        .as_deref()
        .filter(|m| m.len() == piece.voxels.len())
}

// A ray to the centre can miss a moving corner. Check the entire
// footprint against the current native pose, irrespective of sleep state.
fn intersects_deck(
    body: &crate::falling_body::FallingBody,
    edit: &EditPreview,
    eye: DVec3,
) -> bool {
    body.lattice_overlap(
        destruction::Pose {
            center: eye,
            orientation: Quat::IDENTITY,
        },
        voxel_size() as f32,
        edit.changes()
            .iter()
            .map(|c| (center(c.cell) - eye).as_vec3()),
    )
    .is_some()
}

fn loose_overlap(piece: &Loose, targets: &[DVec3]) -> bool {
    // Scale the comparison into the tool's units so both native terrain
    // and smaller instrument fragments use the same 15-axis box test.
    let scale = EDGE / piece.edge;
    let edge = voxel_size() as f32;
    let radius = f64::from((piece.edge + edge) * 0.867);
    let rotation = Mat3::from_quat(piece.body.pose.orientation);
    piece.voxels.iter().any(|voxel| {
        let local = voxel.cell.as_vec3() * piece.edge - piece.local_center;
        let origin = piece.body.pose.center + (rotation * local).as_dvec3();
        targets.iter().any(|&p| {
            let d = p - origin;
            d.length_squared() < radius * radius
                && pickaxe::separation_scaled(
                    Vec3::ZERO,
                    rotation,
                    d.as_vec3() * scale,
                    Mat3::IDENTITY,
                    edge * scale,
                )
                .0 < -1e-6
        })
    })
}

impl Mining {
    /// A tied edge hit can place a cube off the exact line of sight.
    /// Query sleepers out to the opposite corner of that cube as well.
    pub(crate) fn blocks_edit(
        &self, eye: DVec3, direction: Vec3, distance: f64, place: Option<Cell>,
    ) -> bool {
        // An upright torch can extend farther from the eye than its base.
        // Expand the search for sleepers, keeping the actual ray at the hit.
        let far = place.map_or(distance, |cell| distance.max(eye.distance(center(cell))));
        let range = (far + 2. * voxel_size()) as f32;
        if self.creature_models().any(|body|
            body.ray(eye, direction, distance).is_some()
                || place.is_some_and(|c| body.overlaps_voxel(c))) {
            return true;
        }
        for index in self.contacts.near(&self.detached, eye, range) {
            let body = &self.detached[index];
            if body.ray(eye, direction, distance).is_some()
                || place.is_some_and(|c| body.overlaps_voxel(c))
            {
                return true;
            }
        }
        let Some(cell) = place.filter(|_| !self.fractures.is_empty()) else { return false };
        let point = center(cell);
        let mut loose = Vec::new();
        self.debris.near_walk(point, DVec3::splat(voxel_size()), self.fractures.len(), &mut loose);
        loose.into_iter().any(|index| {
            let piece = &self.fractures[index];
            piece.body.pose.center.distance(point)
                <= voxel_size() + f64::from(piece.body.shape.size.length())
                && loose_overlap(piece, &[point])
        })
    }

    fn plan_deck(
        &self,
        world: &World,
        camera: Camera,
        physical_eye: [f64; 3],
        owns: impl Fn(Cell) -> bool,
        reach: Reach<'_>,
    ) -> Result<Deck, String> {
        let (eye, direction) = crate::camera::pick_ray(world, camera);
        let hit = frontier_world::raycast_solid(
            world,
            eye.to_array(),
            direction.as_dvec3().to_array(),
            REACH,
        )
        .ok_or("Aim at the edge of a solid bank or deck")?;
        if hit.normal[1] < 0 || hit.normal == [0; 3] || !owns(hit.cell) {
            return Err("Aim at an exposed, loaded top or side".into());
        }
        if reach.blocked(eye, direction, hit.distance) {
            return Err("A vehicle blocks the target".into());
        }
        let width = (0.5 / voxel_size()).ceil().clamp(1., MAX_CELLS as f64) as usize;
        let mut batches: Vec<(Material, Vec<usize>, usize)> = Vec::new();
        for (index, piece) in self.bag.pieces.iter().enumerate().rev() {
            let Some(media) = native_materials(piece) else {
                continue;
            };
            let Some(&material) = media.first() else {
                continue;
            };
            if !material.is_blocking() || !media.iter().all(|&m| m == material) {
                continue;
            }
            let i = batches
                .iter()
                .position(|b| b.0 == material)
                .unwrap_or_else(|| {
                    batches.push((material, vec![], 0));
                    batches.len() - 1
                });
            let (_, pieces, count) = &mut batches[i];
            if *count + media.len() <= MAX_CELLS {
                pieces.push(index);
                *count += media.len();
            }
        }
        // A single recently collected stone must not hide a full row of timber.
        let i = batches.iter().position(|b| b.2 >= width).unwrap_or(0);
        if batches.is_empty() {
            return Err("Collect native fragments of a solid material with [".into());
        }
        let (material, pieces, count) = batches.swap_remove(i);
        if count < width {
            return Err(format!(
                "Need {width} {material:?} cells for one deck row. Carrying {count}."
            ));
        }
        let normal = IVec3::from_array(hit.normal);
        let along = if normal.y == 0 {
            normal
        } else if direction.x.abs() >= direction.z.abs() {
            IVec3::X * if direction.x < 0. { -1 } else { 1 }
        } else {
            IVec3::Z * if direction.z < 0. { -1 } else { 1 }
        };
        let start = if normal.y == 0 {
            offset(hit.cell, normal)
        } else {
            // From behind the edge its outward face is invisible. Looking
            // down on the deck still extends it in the direction of play.
            let mut found = None;
            let cells = (0.75 / voxel_size()).ceil().min(MAX_CELLS as f64) as i32;
            for distance in 1..=cells {
                let next = offset(hit.cell, along * distance);
                if !owns(next) || !player_edit::reachable(next, camera, REACH) {
                    break;
                }
                if !world.blocking_material(next).is_blocking() {
                    found = Some(next);
                    break;
                }
            }
            found.ok_or("Aim down near the edge of the bank or the last deck row")?
        };
        let across = IVec3::new(-along.z, 0, along.x);
        let cells: Vec<_> = (0..count)
            .map(|index| {
                let row = (index / width) as i32;
                let row_width = (count - row as usize * width).min(width);
                let lateral = (index % width) as i32 - (row_width / 2) as i32;
                offset(Cell::default(), along * row + across * lateral)
            })
            .collect();

        let blueprint = Blueprint::new(cells.into_iter().map(|c| (c, material)).collect())
            .map_err(|e| e.to_string())?;
        let edit = blueprint
            .preview_place(world, start, QuarterTurn::Zero)
            .map_err(|e| e.to_string())?;
        let bodies: Vec<_> = self
            .contacts
            .near(&self.detached, eye, (REACH + voxel_size()) as f32)
            .into_iter()
            .map(|i| &self.detached[i])
            .chain(self.creature_models().filter(|b| b.within(eye, REACH + voxel_size())))
            .collect();
        let mut loose = Vec::new();
        self.debris.near_walk(
            eye,
            DVec3::splat(REACH + 0.5),
            self.fractures.len(),
            &mut loose,
        );
        // near_walk includes all awake and newly restored debris. Only
        // nearby pieces should participate in the preview's work limit.
        loose.retain(|&i| {
            let chip = &self.fractures[i].body;
            chip.pose.center.distance(eye)
                <= REACH + voxel_size() + f64::from(chip.shape.size.length())
        });
        if bodies.len() > 128 || loose.len() > 128 {
            return Err("Clear nearby debris before building".into());
        }
        let targets = edit
            .changes()
            .iter()
            .map(|c| center(c.cell))
            .collect::<Vec<_>>();
        if loose
            .iter()
            .any(|&index| loose_overlap(&self.fractures[index], &targets))
            || bodies.iter().any(|b| intersects_deck(b, &edit, eye))
        {
            return Err("Move the debris out of the deck footprint".into());
        }
        for change in edit.changes() {
            let cell = change.cell;
            if !owns(cell)
                || !player_edit::reachable(cell, camera, REACH)
                || player_edit::intersects_player(cell, physical_eye)
            {
                return Err(
                    "Deck footprint is outside reach, overlaps the player or is still loading"
                        .into(),
                );
            }
            let delta = DVec3::from_array(cell.center_m()) - eye;
            let direction = delta.as_vec3().normalize_or_zero();
            let range = delta.length() + voxel_size() * 0.5;
            if reach.overlaps(cell)
                || reach.blocked(eye, direction, range)
                || bodies
                    .iter()
                    .any(|b| b.ray(eye, direction, range).is_some())
            {
                return Err("A vehicle or detached body blocks the footprint".into());
            }
        }
        Ok(Deck {
            material,
            pieces,
            edit,
        })
    }

    fn place_deck(&mut self, world: &mut World, deck: Deck) -> Result<(), String> {
        // Validate all deductions before committing even one cell. An
        // inventory change does not advance the terrain revision.
        let mut count = 0;
        for &index in &deck.pieces {
            let Some(media) = self.bag.pieces.get(index).and_then(native_materials) else {
                return Err("Carried materials changed".into());
            };
            if !media.iter().all(|&m| m == deck.material) {
                return Err("Carried materials changed".into());
            }
            count += media.len();
        }
        if count != deck.edit.changes().len() {
            return Err("Carried materials changed".into());
        }
        let cells: Vec<_> = deck
            .edit
            .changes()
            .iter()
            .map(|change| change.cell)
            .collect();
        History::default()
            .apply(world, deck.edit)
            .map_err(|e| e.to_string())?;
        for index in deck.pieces {
            self.bag.pieces.remove(index);
        }
        self.startle_near_edit(&cells);
        self.terrain_changed(world, cells, Vec3::ZERO);
        self.build.cells.clear();
        Ok(())
    }

    pub(super) fn build_overlay(
        &self,
        camera: Camera,
        aspect: f32,
    ) -> (Vec<[[f32; 2]; 4]>, Option<String>) {
        if !self.build.enabled {
            return (Vec::new(), None);
        }
        let matrix = camera.matrix(camera.position, aspect);
        let edge = voxel_size();
        let outlines = self
            .build
            .cells
            .iter()
            .filter_map(|&cell| {
                let base = DVec3::from_array(cell.center_m()) - camera.position;
                let mut outline = [[0.; 2]; 4];
                for (point, (u, v)) in
                    outline
                        .iter_mut()
                        .zip([(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)])
                {
                    let position = base + DVec3::new(u, 1.01, v) * edge * 0.5;
                    let clip = matrix * position.as_vec3().extend(1.);
                    if clip.w <= 0.025 {
                        return None;
                    }
                    *point = [clip.x / clip.w, clip.y / clip.w];
                }
                Some(outline)
            })
            .collect();
        (outlines, Some(self.build.message.clone()))
    }
}

impl crate::Viewer {
    fn deck(&self) -> Result<Deck, String> {
        let mining = self.game.mining.as_ref().ok_or("Mining unavailable")?;
        let gpu = self.gpu.as_ref().ok_or("Native terrain unavailable")?;
        if gpu.rolling.is_none() && !gpu.earth.active() {
            return Err("Native terrain unavailable".into());
        }
        let eye = self.game.camera.position;
        let deck = mining.plan_deck(
            &self.game.world,
            self.game.camera,
            self.game.walking.physical_eye().unwrap_or(eye.to_array()),
            |cell| gpu.earth.active() || gpu.rolling.as_ref().is_some_and(|r| r.owns_column(cell)),
            Reach::near(eye, self.game.rowing.as_ref(), self.game.parked_aircraft.as_ref()),
        )?;
        if self.game.rowing.as_ref().is_some_and(|(_, models)| {
            models
                .detached
                .iter()
                .any(|b| intersects_deck(b, &deck.edit, eye))
        }) {
            return Err("A vessel blocks the footprint".into());
        }
        if let Some(project) = &self.game.project {
            if deck
                .edit
                .changes()
                .iter()
                .any(|change| project.session.reserved_water_endpoint(change.cell))
            {
                return Err("Keep the channel inlet and outlet clear".into());
            }
        }
        Ok(deck)
    }

    pub(crate) fn update_build_preview(&mut self) {
        if !self.can_mine() || !self.game.mining.as_ref().is_some_and(|m| m.build.enabled) {
            return;
        }
        let preview = self.deck();
        let build = &mut self.game.mining.as_mut().unwrap().build;
        build.cells.clear();
        build.message = match preview {
            Ok(deck) => {
                build
                    .cells
                    .extend(deck.edit.changes().iter().map(|change| change.cell));
                format!(
                    "K place {} {:?} cells · [ collect · J exit build",
                    build.cells.len(),
                    deck.material
                )
            }
            Err(message) => format!("{message} · J exit build"),
        };
    }

    pub(crate) fn build_key(&mut self, key: KeyCode, state: ElementState, repeat: bool) -> bool {
        if !crate::physics::enabled()
            || self.game.player_edit.enabled
            || self.game.voyage.is_some()
            || !self.visual_settings.native_lattice
            || !self.can_mine()
        {
            return false;
        }
        if key == KeyCode::KeyJ {
            let build = &mut self.game.mining.as_mut().unwrap().build;
            if state == ElementState::Pressed && !repeat {
                build.enabled = !build.enabled;
                build.cells.clear();
                build.message.clear();
            }
            return true;
        }
        if key != KeyCode::KeyK || !self.game.mining.as_ref().unwrap().build.enabled {
            return false;
        }
        if state != ElementState::Pressed || repeat {
            return true;
        }
        match self.deck() {
            Ok(deck) => {
                if let Err(message) = self
                    .game.mining
                    .as_mut()
                    .unwrap()
                    .place_deck(&mut self.game.world, deck)
                {
                    eprintln!("Deck placement rejected: {message}");
                }
            }
            Err(message) => eprintln!("Deck placement rejected: {message}"),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fragment(count: usize, material: Material) -> Loose {
        let voxels = (0..count)
            .map(|i| Voxel {
                cell: IVec3::new((i % 4) as i32, 0, (i / 4) as i32),
                color: Rgb::GRAY,
                pinned: false,
            })
            .collect();
        Loose::from_cells(
            voxels,
            Some(vec![material; count].into_boxed_slice()),
            DVec3::ZERO,
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            voxel_size() as f32,
        )
    }

    #[test]
    fn native_salvage_deck_rejects_stale_and_replayed_edits_and_survives_reload() {
        let mut world = World::new(19);
        let mut mining = Mining::new(false);
        let edge = voxel_size();
        // Two full rows of the same wood came from carried native fragments.
        let width = (0.5 / edge).ceil() as usize;
        let wood_cells = width * 2;
        mining.bag.pieces.extend([
            fragment(3, Material::Stone),
            fragment(width, Material::Wood),
            fragment(width, Material::Wood),
        ]);
        let bank = Cell { x: 0, y: 640, z: 0 };
        world.set_batch(
            (-((width as i64) / 2)..=width as i64)
                .flat_map(|x| (-20..=0).map(move |z| (Cell { x, z, ..bank }, Material::Stone))),
        );
        let mut footing = Vec::new();
        for x in -(width as i64 / 2)..(width as i64 / 2) {
            let ground = world.column(x, bank.z).ground_height_cells();
            footing.extend((ground - 1..bank.y).map(|y| (Cell { x, y, ..bank }, Material::Stone)));
        }
        world.set_batch(footing);
        let target = DVec3::from_array(bank.center_m());
        let foot_height = target.y + edge * 0.5;
        let eye = DVec3::new(
            target.x,
            foot_height + crate::walking::EYE_HEIGHT,
            target.z - 0.6,
        );
        let mut camera = Camera::fixture();
        camera.set_explicit_pose(Some(eye.to_array()), Some(target.to_array()));
        let preview = |mining: &Mining, world: &World| {
            mining.plan_deck(world, camera, eye.to_array(), |_| true, Reach::default())
        };
        // An incomplete stack of another material does not hide the wood.
        mining.bag.pieces.push(fragment(1, Material::Ice));
        let invalid = preview(&mining, &world).unwrap();
        assert_eq!(invalid.material, Material::Wood);
        mining.bag.pieces.pop();
        let moved = mining.bag.pieces.pop().unwrap();
        let revision = world.revision();
        assert!(mining.place_deck(&mut world, invalid).is_err());
        assert_eq!(world.revision(), revision);
        mining.bag.pieces.push(moved);
        let stale = preview(&mining, &world).unwrap();
        assert_eq!(stale.edit.changes().len(), wood_cells);
        assert!(stale
            .edit
            .changes()
            .iter()
            .all(|c| c.cell.y == bank.y && c.cell.z > 0));
        let obstruction = stale.edit.changes()[0].cell;
        let mut chip = fragment(1, Material::Stone);
        chip.body.pose.center = center(obstruction) + DVec3::Y * edge * 0.8;
        chip.body.pose.orientation = Quat::from_rotation_z(0.3);
        mining.fractures.push(chip);
        assert!(preview(&mining, &world).is_err());
        mining.fractures.clear();
        world.set(obstruction, Material::Stone);
        assert!(preview(&mining, &world).is_err());
        assert!(mining.place_deck(&mut world, stale).is_err());
        assert_eq!(
            mining
                .bag
                .pieces
                .iter()
                .map(|p| p.voxels.len())
                .sum::<usize>(),
            wood_cells + 3
        );
        assert_eq!(world.material(obstruction), Material::Stone);

        world.set(obstruction, Material::Air);
        let deck = preview(&mining, &world).unwrap();
        let cells: Vec<_> = deck.edit.changes().iter().map(|c| c.cell).collect();
        let retry = Deck {
            material: deck.material,
            pieces: deck.pieces.clone(),
            edit: deck.edit.clone(),
        };
        mining.place_deck(&mut world, deck).unwrap();
        let revision = world.revision();
        assert!(mining.place_deck(&mut world, retry).is_err());
        assert_eq!(world.revision(), revision);
        assert!(cells
            .iter()
            .all(|&cell| world.material(cell) == Material::Wood));
        assert_eq!(mining.bag.pieces.len(), 1);

        mining.finish_pending(&mut world).unwrap();
        let data = session::encode(&world, &mining, &mut Default::default()).unwrap();
        let (loaded, mining, _) =
            session::load(World::new(19), false, vec![], Some(&data)).unwrap();
        assert!(cells
            .iter()
            .all(|&cell| loaded.material(cell) == Material::Wood));
        assert_eq!(mining.bag.pieces.len(), 1);
        assert_eq!(
            native_materials(&mining.bag.pieces[0]),
            Some(&[Material::Stone; 3][..])
        );
        assert_eq!(
            loaded
                .terrain_edits()
                .filter(|&(_, m)| m == Material::Wood)
                .count(),
            wood_cells
        );
    }
}
