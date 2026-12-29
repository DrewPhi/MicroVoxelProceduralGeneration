//! Live construction. Salvage decks spend intact fragments. Solid boxes
//! use the same unrestricted building supply as a single right-click.

use super::*;
use crate::{player_edit, shared_world::Reach};
use frontier_world::construction::{Blueprint, EditPreview, QuarterTurn};
use winit::{event::ElementState, keyboard::KeyCode};

#[path = "mining_box.rs"]
mod solid;
#[path = "mining_build_overlay.rs"]
mod display;
#[path = "mining_build_trial.rs"]
mod trial;
pub(crate) use trial::BuildStudy;
pub(super) use display::BuildOverlay;
pub(super) use solid::{obstructed, Tool as BuildTool};

// Standing eye height is 1.6875 m. The working distance leaves room
// to aim over the last row and extend it without standing on the edge.
const REACH: f64 = 2.35;
const MAX_CELLS: usize = 256;

#[derive(Default)]
pub(super) enum Build {
    #[default]
    Off,
    Deck { message: String, cells: Vec<Cell> },
    Solid(Box<solid::Tool>),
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

impl Mining {
    pub(super) fn stow_build(&mut self) {
        if matches!(self.build, Build::Solid(_)) {
            let Build::Solid(mut tool) = std::mem::take(&mut self.build) else { unreachable!() };
            tool.stow();
            self.stowed_build = Some(tool);
        }
    }

    pub(super) fn has_blueprint(&self) -> bool {
        match &self.build {
            Build::Solid(tool) => tool.has_blueprint(),
            _ => self.stowed_build.as_ref().is_some_and(|tool| tool.has_blueprint()),
        }
    }

    // Manual restore swaps the world, camera and simulation. Only the
    // in-session clipboard and slot follow the player into the new scene.
    pub(crate) fn keep_blueprint(&mut self, previous: &mut Self) {
        previous.stow_build();
        self.stowed_build = previous.stowed_build.take();
    }

    fn toggle_build(&mut self, key: KeyCode) {
        let exit = matches!((key, &self.build),
            (KeyCode::KeyJ, Build::Deck { .. }) | (KeyCode::Digit0, Build::Solid(_)));
        self.stow_build();
        self.build = if exit {
            Build::Off
        } else if key == KeyCode::KeyJ {
            Build::Deck { message: String::new(), cells: Vec::new() }
        } else {
            Build::Solid(self.stowed_build.take().unwrap_or_default())
        };
    }

    /// A tied edge hit can place a cube off the exact line of sight.
    /// Query sleepers out to the opposite corner of that cube as well.
    pub(crate) fn blocks_edit(
        &self, eye: DVec3, direction: Vec3, distance: f64, place: Option<Cell>, wreckage: &[Fragment],
    ) -> bool {
        // An upright torch can extend farther from the eye than its base.
        // Expand the search for sleepers, keeping the actual ray at the hit.
        let far = place.map_or(distance, |cell| distance.max(eye.distance(center(cell))));
        let range = (far + 2. * voxel_size()) as f32;
        for index in self.contacts.near(&self.detached, eye, range) {
            let body = &self.detached[index];
            if body.ray(eye, direction, distance).is_some()
                || place.is_some_and(|c| body.overlaps_voxel(c))
            {
                return true;
            }
        }
        let target = eye + direction.normalize_or_zero().as_dvec3() * distance;
        solid::hand_blocked(self, eye, target, place, wreckage, None)
    }

    fn plan_deck(
        &self,
        world: &World,
        camera: Camera,
        walker: Option<&crate::walking::WalkingCamera>,
        wreckage: &[Fragment],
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
            .near(&self.detached, eye, (REACH + 2. * voxel_size()) as f32)
            .into_iter()
            .map(|i| &self.detached[i])
            .chain(self.creature_models().filter(|b| b.within(eye, REACH + 2. * voxel_size())))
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
                <= REACH + 2. * voxel_size() + f64::from(chip.shape.size.length())
        });
        if bodies.len() > 128 || loose.len() > 128 {
            return Err("Clear nearby debris before building".into());
        }
        let anchor = eye + direction.as_dvec3() * hit.distance;
        if solid::hand_blocked(self, eye, anchor, None, wreckage, Some(&loose))
            || bodies.iter().any(|b| b.ray(eye, direction, hit.distance).is_some()
                || intersects_deck(b, &edit, eye))
        {
            return Err("Move the debris out of the deck footprint".into());
        }
        for change in edit.changes() {
            let cell = change.cell;
            if !owns(cell)
                || !player_edit::reachable(cell, camera, REACH)
                || player_edit::intersects_body(cell, walker, camera.position)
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
                || solid::hand_blocked(self, eye, center(cell), Some(cell), wreckage, Some(&loose))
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
        self.apply_build(world, deck.edit)?;
        for index in deck.pieces {
            self.bag.pieces.remove(index);
        }
        if let Build::Deck { cells, .. } = &mut self.build {
            cells.clear();
        }
        Ok(())
    }

    pub(in crate::mining) fn apply_build(&mut self, world: &mut World, edit: EditPreview) -> Result<(), String> {
        // Each operation either fills dry air or removes occupied cells.
        // As with a quarry kerf, cut cells leave play. Only disconnected
        // survivors transfer into the body simulation via the support job.
        let cut = edit.changes().first().is_some_and(|c| c.before != Material::Air);
        let cells = edit.commit(world).map_err(|e| e.to_string())?;
        if cut {
            self.impacts += 1;
            self.mined += cells.len();
        }
        self.startle_near_edit(&cells);
        self.terrain_changed(world, cells, Vec3::ZERO);
        Ok(())
    }
}

// The viewer owns the scene and window. Keep key transitions with the
// tool so headless play uses the same repeat, release and tape rules.
#[derive(Debug, Eq, PartialEq)]
enum BuildEvent {
    Pass,
    Handled,
    Confirm,
    Bore(i32),
    Deck,
}

impl Mining {
    fn build_event(
        &mut self,
        key: KeyCode,
        state: ElementState,
        repeat: bool,
        library: Option<&std::path::Path>,
    ) -> BuildEvent {
        let pressed = state == ElementState::Pressed && !repeat;
        if matches!(key, KeyCode::KeyJ | KeyCode::Digit0) {
            if pressed {
                self.toggle_build(key);
            }
            return BuildEvent::Handled;
        }
        if let Build::Solid(tool) = &mut self.build {
            match key {
                KeyCode::KeyU if matches!(tool.mode, solid::Mode::Fill | solid::Mode::Cut) => {
                    if pressed {
                        return BuildEvent::Bore(tool.layers);
                    }
                }
                KeyCode::Insert | KeyCode::Home | KeyCode::End => {
                    if let Some(root) = library.filter(|_| pressed) {
                        tool.library_action(root, key);
                    }
                }
                KeyCode::KeyK => {
                    if pressed {
                        return BuildEvent::Confirm;
                    }
                }
                _ if !tool.adjust(key, state, repeat) => return BuildEvent::Pass,
                _ => {}
            }
            return BuildEvent::Handled;
        }
        if key != KeyCode::KeyK || matches!(self.build, Build::Off) {
            return BuildEvent::Pass;
        }
        if pressed {
            BuildEvent::Deck
        } else {
            BuildEvent::Handled
        }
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
            self.visual_settings.walking.then_some(&self.game.walking),
            &self.game.destruction.bodies,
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

    fn update_box(&mut self, confirm: bool) {
        let Some(gpu) = &self.gpu else { return };
        let mining = self.game.mining.as_mut().unwrap();
        let Build::Solid(mut tool) = std::mem::take(&mut mining.build) else { unreachable!() };
        let scene = solid::Scene {
            world: &self.game.world,
            camera: self.game.camera,
            unreserved_earth: gpu.earth.active() && self.game.project.is_none(),
            walker: self.visual_settings.walking.then_some(&self.game.walking),
            reach: Reach::near(self.game.camera.position, self.game.rowing.as_ref(), self.game.parked_aircraft.as_ref()),
            wreckage: &self.game.destruction.bodies,
            mining,
        };
        let earth = gpu.earth.active();
        let project = self.game.project.as_ref();
        let action = tool.step(&scene, confirm, |cell| {
            (if earth { crate::highland_edits::point(cell).is_some() }
                else { gpu.rolling.as_ref().is_some_and(|r| r.owns_column(cell)) })
                && project.is_none_or(|p| !p.session.reserved_water_endpoint(cell))
        });
        if let Some(edit) = action {
            if let Err(message) = mining.apply_build(&mut self.game.world, edit) {
                eprintln!("Construction edit rejected: {message}");
            }
        }
        mining.build = Build::Solid(tool);
    }

    pub(crate) fn update_build_preview(&mut self) {
        let Some(mining) = &self.game.mining else { return };
        if matches!(mining.build, Build::Off) || !self.can_mine() {
            return;
        }
        if matches!(mining.build, Build::Solid(_)) {
            self.update_box(false);
            return;
        }
        let preview = self.deck();
        let Build::Deck { cells, message } = &mut self.game.mining.as_mut().unwrap().build else { return };
        cells.clear();
        *message = match preview {
            Ok(deck) => {
                cells.extend(deck.edit.changes().iter().map(|change| change.cell));
                format!(
                    "K place {} {:?} cells · [ collect · 0 box · J exit",
                    cells.len(),
                    deck.material
                )
            }
            Err(message) => format!("{message} · 0 box · J exit"),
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
        let library = self.control_trace.is_none().then_some(std::path::Path::new("output"));
        match self.game.mining.as_mut().unwrap().build_event(key, state, repeat, library) {
            BuildEvent::Pass => return false,
            BuildEvent::Handled => return true,
            BuildEvent::Confirm => {
                self.update_box(true);
                return true;
            }
            BuildEvent::Bore(layers) => {
                let result = self.bore(layers);
                if let Build::Solid(tool) = &mut self.game.mining.as_mut().unwrap().build {
                    tool.bore_result(result);
                }
                return true;
            }
            BuildEvent::Deck => {}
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
            mining.plan_deck(world, camera, None, &[], |_| true, Reach::default())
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
        let wreck = Fragment::voxel(
            destruction::Pose { center: center(obstruction), orientation: Quat::IDENTITY },
            Vec3::ZERO, Vec3::ZERO, edge as f32, 1., [1.; 3],
        );
        let wreckage = std::slice::from_ref(&wreck);
        assert!(mining.plan_deck(&world, camera, None, wreckage, |_| true, Reach::default()).is_err());
        assert!(mining.blocks_edit(eye, Vec3::Y, edge, Some(obstruction), wreckage));
        assert!(!mining.blocks_edit(eye, Vec3::Y, edge, Some(obstruction), &[]));
        assert!(preview(&mining, &world).is_ok());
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
