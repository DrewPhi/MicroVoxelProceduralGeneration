//! Draw a rectangle or straight beam on a picked face. Build outward or
//! cut inward in native layers. The second corner can span a gap.
use super::*;
use crate::falling_body::{sweep, FallingBody};
use frontier_world::{construction::ConstructionError, EditCursor};

#[path = "mining_library.rs"]
mod library;
#[path = "mining_stamp.rs"]
mod stamp;
use stamp::{Placement, Stamp};

const REACH: f64 = crate::EDIT_REACH;
const CELL_LIMIT: u64 = 16_384;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Bounds {
    pub min: Cell,
    pub max: Cell,
}

impl Bounds {
    fn between(a: Cell, b: Cell) -> Self {
        Self {
            min: Cell {
                x: a.x.min(b.x),
                y: a.y.min(b.y),
                z: a.z.min(b.z),
            },
            max: Cell {
                x: a.x.max(b.x),
                y: a.y.max(b.y),
                z: a.z.max(b.z),
            },
        }
    }

    pub(super) fn dimensions(self) -> [u64; 3] {
        let Self { min, max } = self;
        [
            min.x.abs_diff(max.x),
            min.y.abs_diff(max.y),
            min.z.abs_diff(max.z),
        ]
        .map(|d| d.saturating_add(1))
    }

    pub(super) fn count(self) -> u64 {
        self.dimensions().into_iter().fold(1, u64::saturating_mul)
    }

    pub(super) fn corners(self) -> [Cell; 8] {
        let Self { min, max } = self;
        std::array::from_fn(|i| Cell {
            x: if i & 1 == 0 { min.x } else { max.x },
            y: if i & 2 == 0 { min.y } else { max.y },
            z: if i & 4 == 0 { min.z } else { max.z },
        })
    }

    fn center(self) -> DVec3 {
        (center(self.min) + center(self.max)) * 0.5
    }

    fn size(self) -> Vec3 {
        Vec3::from_array(self.dimensions().map(|n| (n as f64 * voxel_size()) as f32))
    }

    fn cells(self) -> impl Iterator<Item = Cell> {
        let Self { min, max } = self;
        (min.x..=max.x).flat_map(move |x| {
            (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| Cell { x, y, z }))
        })
    }

    fn intersects_player(self, scene: &Scene<'_>) -> bool {
        // Player occupancy is an axis-aligned interval on each axis.
        // Test the nearest cell to an interior point of that interval.
        let p = scene
            .walker
            .and_then(|w| w.occupied_bounds())
            .map_or(scene.camera.position, |(lo, hi)| (lo + hi) * 0.5);
        let c = Cell::from_meters(p.to_array());
        let nearest = Cell {
            x: c.x.clamp(self.min.x, self.max.x),
            y: c.y.clamp(self.min.y, self.max.y),
            z: c.z.clamp(self.min.z, self.max.z),
        };
        player_edit::intersects_body(nearest, scene.walker, scene.camera.position)
    }
}

#[derive(Clone, Copy)]
struct Anchor {
    support: Cell,
    material: Material,
    normal: IVec3,
    contact: DVec3,
    first: Cell,
}

impl Anchor {
    fn pick(world: &World, eye: DVec3, dir: DVec3) -> Result<Self, &'static str> {
        let hit = frontier_world::raycast_solid(world, eye.to_array(), dir.to_array(), REACH)
            .ok_or("Aim at a solid face within 8 m")?;
        let first = player_edit::neighbor(hit).ok_or("Choose an exposed face")?;
        Ok(Self {
            support: hit.cell,
            material: hit.material,
            normal: IVec3::from_array(hit.normal),
            contact: eye + dir.normalize() * hit.distance,
            first,
        })
    }

    fn project(self, world: &World, eye: DVec3, dir: DVec3) -> Result<(Cell, DVec3), &'static str> {
        if world.blocking_hit(self.support) != Some(self.material) {
            return Err("Support changed");
        }
        let to_anchor = self.contact - eye;
        let normal = self.normal.as_dvec3();
        if to_anchor.length() > REACH || normal.dot(to_anchor) >= 0. {
            return Err("Return to the exposed side within 8 m");
        }
        // Leave the hit surface itself out of the occlusion test.
        let before = (to_anchor.length() - voxel_size() * 1e-5).max(0.);
        if frontier_world::raycast_solid(world, eye.to_array(), to_anchor.to_array(), before).is_some() {
            return Err("First corner hidden");
        }
        if normal.dot(dir) >= 0. {
            return Err("Aim back at the face plane");
        }
        // Follow exactly the same half-open cells and tied crossings as
        // the picker. Stop on reaching the supporting plane even in air.
        let on_plane = |c: Cell| match self.normal.to_array() {
            [0, 0, _] => c.z == self.support.z,
            [0, _, 0] => c.y == self.support.y,
            _ => c.x == self.support.x,
        };
        let hit = frontier_world::raycast_cells(eye.to_array(), dir.to_array(), REACH, |c| {
            if on_plane(c) {
                Some(self.material)
            } else {
                world.blocking_hit(c)
            }
        })
        .ok_or("Aim at the face plane within 8 m")?;
        if !on_plane(hit.cell) {
            return Err("Second corner hidden");
        }
        Ok((hit.cell, eye + dir.normalize() * hit.distance))
    }

    // Snap only the two in-plane coordinates. Absolute cell differences
    // give the same axis on either side of zero, including at signed seams.
    fn beam_end(self, c: Cell) -> Cell {
        let first = self.support;
        let x = first.x.abs_diff(c.x);
        let y = first.y.abs_diff(c.y);
        let z = first.z.abs_diff(c.z);
        if x >= y && x >= z {
            Cell { x: c.x, ..first }
        } else if y >= z {
            Cell { y: c.y, ..first }
        } else {
            Cell { z: c.z, ..first }
        }
    }
}

pub(super) struct Scene<'a> {
    pub world: &'a World,
    pub camera: Camera,
    pub walker: Option<&'a crate::walking::WalkingCamera>,
    pub reach: Reach<'a>,
    pub wreckage: &'a [Fragment],
    pub mining: &'a Mining,
    // Earth without a project uses an axis-aligned journal address range.
    pub unreserved_earth: bool,
}

// A body can obstruct either sight line or enter the volume between
// corners. Its pose can change without a world revision, even while the
// camera is stationary. The solid box needs just one SAT query per chip.
struct Selection<'a> {
    eye: DVec3,
    targets: [DVec3; 2],
    bounds: Option<Bounds>,
    stamp: Option<Placement<'a>>,
}

// A bore can target a detached body. Its picker already handles terrain,
// movable structures and vessels. Test only the other physical owners.
pub(in crate::mining) fn obstructed(
    mining: &Mining,
    eye: DVec3,
    target: DVec3,
    wreckage: &[Fragment],
) -> bool {
    hand_blocked(mining, eye, target, None, wreckage, None)
}

// Right-click and salvage placements use the box tool’s physical owners.
// A deck already has a broad-phase list shared across its short rays.
pub(super) fn hand_blocked(
    mining: &Mining, eye: DVec3, target: DVec3, place: Option<Cell>,
    wreckage: &[Fragment], nearby: Option<&[usize]>,
) -> bool {
    Selection {
        eye,
        targets: [target; 2],
        bounds: place.map(|cell| Bounds::between(cell, cell)),
        stamp: None,
    }
    .clear_other_owners(mining, wreckage, nearby)
    .is_err()
}

impl Selection<'_> {
    fn targets(&self) -> &[DVec3] {
        &self.targets[..if self.targets[0] == self.targets[1] { 1 } else { 2 }]
    }

    fn parts(&self) -> impl Iterator<Item = Bounds> + '_ {
        self.stamp
            .into_iter()
            .flat_map(Placement::volumes)
            .chain(self.bounds.filter(|_| self.stamp.is_none()))
    }

    fn blocked_by(&self, body: &FallingBody) -> bool {
        let origin = body.world_pose().0;
        if self.targets().iter().any(|&target| {
            // The reach query also finds bodies behind or beside the
            // camera. Don't trace the native lattice for a missed chord.
            let delta = target - self.eye;
            let length2 = delta.length_squared();
            let t = if length2 > 0. {
                ((origin - self.eye).dot(delta) / length2).clamp(0., 1.)
            } else {
                0.
            };
            body.within(self.eye + delta * t, voxel_size())
                && body.ray(self.eye, delta.as_vec3(), length2.sqrt()).is_some()
        }) {
            return true;
        }
        let Some(bounds) = self.bounds else { return false };
        // One cell covers the half-diagonal from a boundary centre to
        // the outer corner. A thin floor's diagonal sphere can contain
        // an entire pile well clear of every occupied stamp column.
        let nearest = origin.clamp(center(bounds.min), center(bounds.max));
        if !body.within(nearest, voxel_size()) {
            return false;
        }
        let Some(stamp) = self.stamp else {
            return sweep::intersects_box(body, bounds.center(), bounds.size());
        };
        stamp.any_near(body, |part| {
            let center = part.center();
            let size = part.size();
            body.within(center, f64::from(size.length()) * 0.5 + voxel_size())
                && sweep::intersects_box(body, center, size)
        })
    }

    fn blocked_by_group(
        &self,
        pose: destruction::Pose,
        size: Vec3,
        points: impl Iterator<Item = Vec3> + Clone,
        radius: f32,
    ) -> bool {
        let start = pose.center - self.eye;
        let ends = self.targets().iter().map(|&p| pose.center - p);
        if ends
            .clone()
            .any(|end| sweep::reaches(start, end, f64::from(radius)))
        {
            let ray = sweep::BoxSweep::new(pose.orientation, size, 0., 0.);
            if points.clone().any(|local| {
                let arm = pose.orientation * local;
                ends.clone()
                    .any(|end| ray.entry(start.as_vec3() + arm, end.as_vec3() + arm).is_some())
            }) {
                return true;
            }
        }
        let Some(bounds) = self.bounds else { return false };
        let gap = (pose.center - bounds.center()).abs() - bounds.size().as_dvec3() * 0.5;
        if gap.max_element() > f64::from(radius) {
            return false;
        }
        if let Some(stamp) = self.stamp.filter(|p| p.volumes().len() > 4) {
            return stamp.overlaps_group(pose, size, points);
        }
        self.parts().any(|part| {
            let relative = (pose.center - part.center()).as_vec3();
            let dimensions = part.size();
            if (relative.abs() - dimensions * 0.5).max_element() > radius {
                return false;
            }
            let volume = sweep::BoxSweep::boxes(pose.orientation, size, dimensions);
            points.clone().any(|local| {
                let p = relative + pose.orientation * local;
                volume.entry(p, p).is_some()
            })
        })
    }

    fn clear(&self, scene: &Scene<'_>) -> Result<(), &'static str> {
        if self.bounds.is_some_and(|b| b.intersects_player(scene))
            && (self.stamp.is_none() || self.parts().any(|b| b.intersects_player(scene)))
        {
            return Err("Move clear of the box");
        }
        if self.targets().iter().any(|p| {
            let delta = *p - self.eye;
            scene.reach.blocked(self.eye, delta.as_vec3(), delta.length())
        }) {
            return Err("Vehicle blocks a corner");
        }
        let mining = scene.mining;
        // Include the far corner of a reachable cell when querying sleepers.
        let range = REACH + 2. * voxel_size();
        if mining
            .contacts
            .near(&mining.detached, self.eye, range as f32)
            .into_iter()
            .any(|index| self.blocked_by(&mining.detached[index]))
        {
            return Err("Body obstructs the box");
        }
        self.clear_other_owners(mining, scene.wreckage, None)
    }

    fn clear_other_owners(
        &self, mining: &Mining, wreckage: &[Fragment], nearby: Option<&[usize]>,
    ) -> Result<(), &'static str> {
        if let bomb::State::Armed { point, .. } = &mining.bomb {
            if self.parts().any(|b| {
                let gap = (*point - b.center()).abs() - b.size().as_dvec3() * 0.5;
                gap.max(DVec3::ZERO).length_squared() < bomb::BODY_RADIUS.powi(2)
            }) || self
                .targets()
                .iter()
                .any(|p| sweep::reaches(self.eye - *point, *p - *point, bomb::BODY_RADIUS))
            {
                return Err("Armed charge obstructs the box");
            }
        }
        // Deck previews submit their own list of nearby creatures along
        // with the detached bodies, preserving the shared work bound.
        if (nearby.is_none() && mining.creature_models().any(|body| self.blocked_by(body)))
            || mining.rotor_models().iter().any(|body| self.blocked_by(body))
        {
            return Err("Body obstructs the box");
        }
        if !mining.fractures.is_empty() {
            let mut candidates = Vec::new();
            let nearby = if let Some(nearby) = nearby {
                nearby
            } else {
                // A stacked torch can project beyond the supporting face.
                let reach = self.bounds.filter(|b| b.min == b.max)
                    .map_or(REACH, |b| REACH.max(self.eye.distance(center(b.min))));
                let range = reach + 2. * voxel_size();
                mining.debris.near_walk(
                    self.eye, DVec3::splat(range), mining.fractures.len(), &mut candidates,
                );
                candidates.as_slice()
            };
            for &index in nearby {
                let piece = &mining.fractures[index];
                if self.blocked_by_group(
                    piece.body.pose,
                    Vec3::splat(piece.edge),
                    piece
                        .voxels
                        .iter()
                        .map(|v| v.cell.as_vec3() * piece.edge - piece.local_center),
                    piece.body.shape.size.length(),
                ) {
                    return Err("Loose debris obstructs the box");
                }
            }
        }
        if wreckage.iter().any(|body| {
            body.any_contact_group(|pose, edge, points, radius| {
                self.blocked_by_group(pose, edge, points.iter().copied(), radius)
            })
        }) {
            return Err("Wreckage obstructs the box");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Mode {
    Fill,
    Cut,
    Copy,
    Stamp,
}

enum Draft {
    Edit(EditPreview),
    Copy(Blueprint),
}

struct Prepared {
    bounds: Bounds,
    mode: Mode,
    material: Material,
    source: EditCursor,
    revision: u64,
    draft: Result<Draft, ConstructionError>,
}

pub(in crate::mining) struct Tool {
    anchor: Option<Anchor>,
    pub(super) material: Material,
    pub(super) mode: Mode,
    pub(super) beam: bool,
    pub(super) layers: i32,
    pub(super) ghost: Option<Bounds>,
    pub(super) error: Option<&'static str>,
    prepared: Option<Prepared>,
    clipboard: Option<Stamp>,
    stamp_origin: Option<Cell>,
    slot: u8,
    notice: Option<(Instant, String)>,
    pub(super) projection: display::StampCache,
}

impl Default for Tool {
    fn default() -> Self {
        Self {
            anchor: None,
            material: Material::Stone,
            mode: Mode::Fill,
            beam: false,
            layers: 1,
            ghost: None,
            error: None,
            prepared: None,
            clipboard: None,
            stamp_origin: None,
            slot: 1,
            notice: None,
            projection: Default::default(),
        }
    }
}

impl Tool {
    // Never resume a one-press stamp or a partial cut on focus regain.
    // Move only the oriented asset and selected slot. Drop the cached
    // preview, world cursor, sight lines and last camera projection.
    pub(super) fn stow(&mut self) {
        *self = Self {
            clipboard: self.clipboard.take(),
            slot: self.slot,
            ..Self::default()
        };
    }

    pub(super) fn has_blueprint(&self) -> bool {
        self.clipboard.is_some()
    }

    pub(super) fn first(&self) -> Option<Cell> {
        self.anchor.map(|a| {
            if self.mode == Mode::Fill {
                a.first
            } else {
                a.support
            }
        })
    }

    pub(super) fn stamp_parts(&self) -> impl Iterator<Item = (Bounds, Material, u8)> + '_ {
        self.stamp_origin
            .zip(self.clipboard.as_ref())
            .into_iter()
            .flat_map(|(origin, stamp)| Placement { origin, stamp }.parts())
    }

    pub(super) fn rotation(&self) -> u16 {
        match self.clipboard.as_ref().map(|s| s.turn).unwrap_or_default() {
            QuarterTurn::Zero => 0,
            QuarterTurn::One => 90,
            QuarterTurn::Two => 180,
            QuarterTurn::Three => 270,
        }
    }

    pub(super) fn affected(&self) -> Option<usize> {
        let p = self.prepared.as_ref()?;
        if self.ghost != Some(p.bounds) || self.error.is_some() {
            return None;
        }
        Some(match p.draft.as_ref().ok()? {
            Draft::Edit(edit) => edit.changes().len(),
            Draft::Copy(asset) => asset.voxels().len(),
        })
    }

    fn reset(&mut self) {
        self.anchor = None;
        self.ghost = None;
        self.error = None;
        self.prepared = None;
        self.stamp_origin = None;
        self.projection = Default::default();
    }

    pub(super) fn bore_result(&mut self, result: Result<usize, &'static str>) {
        self.reset();
        let message = match result {
            Ok(count) => format!("Bored {count} cells"),
            Err(error) => error.to_owned(),
        };
        self.notice = Some((Instant::now(), message));
    }

    pub(super) fn feedback(&self) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(at, _)| at.elapsed().as_secs() < 4)
            .map(|(_, s)| s.as_str())
    }

    pub(super) fn adjust(&mut self, key: KeyCode, state: ElementState, repeat: bool) -> bool {
        let pressed = state == ElementState::Pressed;
        match key {
            KeyCode::Backspace => {
                if pressed && !repeat {
                    self.reset();
                    if self.mode == Mode::Stamp {
                        self.mode = Mode::Fill;
                    }
                }
            }
            KeyCode::KeyC => {
                if pressed && !repeat {
                    self.reset();
                    self.mode = match self.mode {
                        Mode::Stamp => Mode::Copy,
                        _ if self.clipboard.is_some() => Mode::Stamp,
                        Mode::Copy => Mode::Fill,
                        _ => Mode::Copy,
                    };
                }
            }
            KeyCode::Comma | KeyCode::Period if self.mode == Mode::Stamp => {
                if pressed && !repeat {
                    self.reset();
                    self.clipboard.as_mut().unwrap().rotate(key == KeyCode::Period);
                }
            }
            KeyCode::Digit8 => {
                if pressed && !repeat {
                    // A switch to excavation always needs a fresh first press.
                    self.reset();
                    self.mode = if self.mode == Mode::Cut {
                        Mode::Fill
                    } else {
                        Mode::Cut
                    };
                }
            }
            KeyCode::Digit9 if matches!(self.mode, Mode::Fill | Mode::Cut) => {
                if pressed && !repeat {
                    self.beam = !self.beam;
                }
            }
            KeyCode::Minus | KeyCode::Equal if self.mode != Mode::Stamp => {
                if pressed {
                    let delta = if key == KeyCode::Minus { -1 } else { 1 };
                    let max = (REACH / voxel_size()).ceil().clamp(1., CELL_LIMIT as f64) as i32;
                    self.layers = (self.layers + delta).clamp(1, max);
                }
            }
            _ => {
                let Some(slot) = crate::Viewer::material_slot(key) else {
                    return false;
                };
                if pressed && !repeat {
                    if self.mode != Mode::Fill {
                        self.reset();
                        self.mode = Mode::Fill;
                    }
                    let mut palette = frontier_world::edit::Inventory::default();
                    palette.select_slot(slot);
                    self.material = palette.selected;
                }
            }
        }
        true
    }

    fn plan(
        &mut self,
        scene: &Scene<'_>,
        available: impl Fn(Cell) -> bool,
    ) -> Result<Anchor, &'static str> {
        let world = scene.world;
        let (eye, direction) = crate::camera::pick_ray(world, scene.camera);
        let dir = direction.as_dvec3();
        let (anchor, mut last, mut target) = match self.anchor {
            Some(anchor) => {
                let (last, point) = anchor.project(world, eye, dir)?;
                (anchor, last, point)
            }
            None => {
                let anchor = Anchor::pick(world, eye, dir)?;
                (anchor, anchor.support, anchor.contact)
            }
        };
        if self.mode == Mode::Copy && !world.is_constructed_solid(anchor.support) {
            return Err("Aim at a placed solid to copy");
        }
        if self.beam && matches!(self.mode, Mode::Fill | Mode::Cut) {
            let snapped = anchor.beam_end(last);
            if snapped != last {
                last = snapped;
                target = center(last) + anchor.normal.as_dvec3() * (voxel_size() * 0.5);
                let delta = target - eye;
                let before = (delta.length() - voxel_size() * 1e-5).max(0.);
                if delta.length() > REACH
                    || frontier_world::raycast_solid(world, eye.to_array(), delta.to_array(), before)
                        .is_some()
                {
                    return Err("Beam end out of sight or reach");
                }
            }
        }
        let stamp = (self.mode == Mode::Stamp).then(|| self.clipboard.as_ref().unwrap().place(anchor));
        let bounds = match stamp {
            Some(p) => p.bounds(),
            None if self.mode == Mode::Fill => {
                Bounds::between(anchor.first, offset(last, anchor.normal * self.layers))
            }
            None => Bounds::between(anchor.support, offset(last, anchor.normal * (1 - self.layers))),
        };
        self.stamp_origin = stamp.map(|p| p.origin);
        self.ghost = Some(bounds);
        if bounds.count() > CELL_LIMIT {
            return Err("Box exceeds 16,384 cells");
        }
        // The maximum distance to a cell in an axis-aligned box occurs
        // at a corner. Two reachable diagonal endpoints aren't sufficient.
        let selection = Selection {
            eye,
            targets: [anchor.contact, target],
            bounds: Some(bounds),
            stamp,
        };
        let in_reach = |b: Bounds| {
            b.corners()
                .iter()
                .all(|&c| player_edit::reachable(c, scene.camera, REACH))
        };
        if !in_reach(bounds) && (stamp.is_none() || !selection.parts().all(in_reach)) {
            return Err("Keep the whole box within 8 m");
        }
        selection.clear(scene)?;
        let in_bounds = if scene.unreserved_earth {
            available(bounds.min) && available(bounds.max)
        } else {
            selection.parts().flat_map(Bounds::cells).all(&available)
        };
        if !available(anchor.support) || !in_bounds {
            return Err("Unloaded cell or reserved channel endpoint");
        }
        if !scene.reach.is_empty()
            && selection.parts().any(|b| {
                if b.min == b.max {
                    scene.reach.overlaps(b.min)
                } else {
                    scene.reach.overlaps_box(b.center(), b.size())
                }
            })
        {
            return Err("Vehicle overlaps the box");
        }

        // The terrain verdict (including wet and occupied failures) may
        // survive a frame. Actor clearance and edit residency never do.
        if !self.prepared.as_ref().is_some_and(|p| {
            p.bounds == bounds
                && p.mode == self.mode
                && p.material == self.material
                && p.revision == world.revision()
                && world.matches_edit_source(&p.source)
        }) {
            let draft = match self.mode {
                Mode::Copy => Stamp::capture(world, bounds, anchor.support).map(Draft::Copy),
                Mode::Fill => {
                    Blueprint::preview_box(world, bounds.min, bounds.max, self.material).map(Draft::Edit)
                }
                Mode::Cut => Blueprint::preview_cut(world, bounds.min, bounds.max).map(Draft::Edit),
                Mode::Stamp => {
                    let p = stamp.unwrap();
                    p.stamp
                        .blueprint
                        .preview_place(world, p.origin, p.stamp.turn)
                        .map(Draft::Edit)
                }
            };
            self.prepared = Some(Prepared {
                bounds,
                mode: self.mode,
                material: self.material,
                source: world.edit_cursor(),
                revision: world.revision(),
                draft,
            });
        }
        self.prepared
            .as_ref()
            .unwrap()
            .draft
            .as_ref()
            .map_err(|e| match e {
                ConstructionError::Occupied(_) => "Choose dry, empty cells",
                ConstructionError::Empty => "No occupied cells selected",
                _ => "Outside the construction grid",
            })?;
        Ok(anchor)
    }

    // Preview and confirmation share this path. The final corner or
    // a stamp press hands the validated edit to the owning thread.
    pub(super) fn step(
        &mut self,
        scene: &Scene<'_>,
        confirm: bool,
        available: impl Fn(Cell) -> bool,
    ) -> Option<EditPreview> {
        self.ghost = None;
        self.stamp_origin = None;
        self.error = None;
        match self.plan(scene, available) {
            Err(error) => self.error = Some(error),
            Ok(anchor) if confirm => {
                if self.anchor.is_some() || self.mode == Mode::Stamp {
                    let draft = self.prepared.take()?.draft.ok()?;
                    self.reset();
                    match draft {
                        Draft::Edit(edit) => return Some(edit),
                        Draft::Copy(asset) => {
                            self.clipboard = Some(Stamp::new(asset));
                            self.mode = Mode::Stamp;
                        }
                    }
                } else {
                    self.anchor = Some(anchor);
                }
            }
            Ok(_) => {}
        }
        None
    }
}

#[cfg(test)]
#[path = "mining_box_tests.rs"]
mod tests;
