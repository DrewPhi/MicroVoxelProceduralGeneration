//! Held tools, bare-hand strikes, and persistent loose pieces in the live world.
use crate::{
    destruction::{self, Fragment},
    pickaxe::{
        self, Lattice, Motion, Pose, Rgb, Voxel, DEFAULT_HANDLE_VOXELS, EDGE, IMPACT_DURATION,
        PICK_POINT_Z, VOXEL_MASS,
    },
    Camera,
};
use frontier_world::{voxel_size, Cell, Material, RayHit, World};
use glam::{DVec3, IVec3, Mat3, Quat, Vec3};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};

#[path = "mining_debris.rs"]
mod debris;
#[path = "grove_trial.rs"]
mod grove_trial;
#[path = "mining_drive.rs"]
mod drive;
#[path = "mining_pry.rs"]
mod pry;
#[path = "mining_bore.rs"]
mod bore;
#[path = "mining_build.rs"]
mod construction;
pub(crate) use construction::BuildStudy;
#[path = "rotor_trial.rs"]
mod rotor_trial;
#[path = "creature_trial.rs"]
mod creature_trial;
pub(crate) use creature_trial::{conure_enabled, expedition_enabled, expedition_view, wildlife_slot, has_walkers, koi_enabled, report_species, validate_creatures, WildlifeLens};
#[path = "mining_foot.rs"]
mod foot;
#[path = "quarry_saw.rs"]
mod quarry_saw;
#[path = "mining_hangar.rs"]
mod hangar;
#[path = "mining_demolition.rs"]
pub(crate) mod demolition;
#[path = "mining_bomb.rs"]
mod bomb;
pub(crate) use bomb::{bombs_enabled, configure_bomb_strength, retain_boundary};

/// Borrow the live flight owners only for this scene step. In chase view
/// the pilot's camera and the aircraft body have different poses.
pub(crate) struct FlightScene<'a> {
    pub parked: Option<&'a mut (crate::aircraft::Aircraft, Camera)>,
    pub pilot: Option<(&'a mut crate::aircraft::Aircraft, Camera)>,
    pub wreckage: &'a mut destruction::Scene,
}
#[path = "mining_salvage.rs"]
mod salvage;
#[path = "mining_session.rs"]
pub(crate) mod session;
#[path = "mining_transfer.rs"]
mod transfer;
#[path = "mining_work.rs"]
mod work;

const CHARGE_SECONDS: f32 = 0.55;
const RECOVERY_SECONDS: f32 = 0.18;
const PICK_REACH: f64 = 2.5;
const HAND_REACH: f64 = 1.85;
const STROKE_LIMIT: f32 = 0.62;
const GRIP_TRAVEL_PER_RADIAN: f32 = 0.25;
const PICK_PATCH: i32 = 3;
const HAND_PATCH: i32 = 2;
const DIRECTIONS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

fn offset(c: Cell, v: IVec3) -> Cell {
    Cell {
        x: c.x + i64::from(v.x),
        y: c.y + i64::from(v.y),
        z: c.z + i64::from(v.z),
    }
}

fn center(cell: Cell) -> DVec3 {
    DVec3::from_array(cell.center_m())
}

fn pigment(world: &World, cell: Cell, material: Material) -> Rgb {
    // The terrain's base pigment is linear. Use the same sRGB palette space as
    // the authored tool, including the authored tint of wood when available.
    linear_rgb(native_pigment(world, cell, material))
}

pub(crate) fn native_pigment(world: &World, cell: Cell, material: Material) -> [f32; 3] {
    if material == Material::Wood
        && world.column(cell.x, cell.z).material_without_fluid(cell.y) == Material::Air
    {
        world
            .vegetation_voxel(cell)
            .map_or_else(|| material.color(), |p| p.color)
    } else {
        material.color()
    }
}

pub(crate) fn linear_rgb(base: [f32; 3]) -> Rgb {
    Rgb(base.map(|channel| {
        let srgb = if channel < 0.0031308 {
            12.92 * channel
        } else {
            1.055 * channel.powf(1. / 2.4) - 0.055
        };
        (srgb.clamp(0., 1.) * 255.).round() as u8
    }))
}

#[derive(Clone, Copy)]
struct Aim {
    hit: RayHit,
    body: Option<u64>,
    point: DVec3,
}

#[derive(Default)]
pub struct Overlay {
    pub visible: bool,
    creature: Option<creature_trial::Marker>,
    pub outline: Option<[[f32; 2]; 4]>,
    pub charge: Option<f32>,
    pulse: Option<[f32; 2]>,
    bomb_label: Option<String>,
    save_notice: Option<&'static str>,
    pub(crate) range: Option<demolition::RangeInfo>,
    cracked: bool,
    bag_litres: Option<f64>,
    build: construction::BuildOverlay,
}

impl Overlay {
    pub fn draw(&self, ctx: &egui::Context) {
        use egui::{Color32, Shape, Stroke, Vec2};
        if let Some(marker) = &self.creature {
            marker.draw(ctx);
        }
        if !self.visible && self.save_notice.is_none() {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("mining aim"),
        ));
        let rect = ctx.screen_rect();
        let cursor = rect.center();
        if let Some(notice) = self.save_notice {
            painter.text(cursor + Vec2::new(0., -72.), egui::Align2::CENTER_BOTTOM,
                notice, egui::FontId::proportional(16.), Color32::from_rgb(255, 217, 110));
        }
        if !self.visible {
            return;
        }
        if let Some(label) = &self.bomb_label {
            painter.text(cursor + Vec2::new(0., -48.), egui::Align2::CENTER_BOTTOM,
                label, egui::FontId::proportional(15.), Color32::from_rgb(255, 217, 110));
        }
        if let Some([x, y]) = self.pulse {
            // Tool feedback only. The target is the original ray hit.
            let end = cursor + Vec2::new(x * rect.width(), -y * rect.height()) * 0.5;
            let line = [rect.right_bottom() - Vec2::new(rect.width() * 0.15, 0.), end];
            painter.line_segment(line, Stroke::new(3., Color32::from_rgb(253, 37, 15)));
            painter.line_segment(line, Stroke::new(1., Color32::from_rgb(255, 228, 192)));
        }
        let bright = Color32::from_rgb(244, 245, 237);
        self.build.draw(&painter, rect);
        if let Some(litres) = self.bag_litres {
            painter.text(
                cursor + Vec2::new(0., 32.),
                egui::Align2::CENTER_TOP,
                format!("Fragments {litres:.2} / 12 L"),
                egui::FontId::proportional(14.),
                bright,
            );
        }
        let shade = Color32::from_rgba_premultiplied(0, 0, 0, 185);
        let target = Color32::from_rgb(255, 213, 134);
        if let Some(outline) = self.outline {
            let points = outline.map(|p| {
                egui::pos2(
                    rect.left() + (p[0] + 1.) * 0.5 * rect.width(),
                    rect.top() + (1. - p[1]) * 0.5 * rect.height(),
                )
            });
            painter.add(Shape::closed_line(
                points.to_vec(),
                Stroke::new(3.5_f32, shade),
            ));
            painter.add(Shape::closed_line(
                points.to_vec(),
                Stroke::new(1.5_f32, target),
            ));
            if self.cracked {
                let a = points[0].lerp(points[1], 0.36);
                let b = points[0].lerp(points[3], 0.43);
                let c = points[1].lerp(points[2], 0.54);
                let d = points[2].lerp(points[3], 0.33);
                let crack = vec![a, b.lerp(c, 0.44), b.lerp(c, 0.29).lerp(d, 0.42), d];
                painter.add(Shape::line(crack.clone(), Stroke::new(2.5_f32, shade)));
                painter.add(Shape::line(crack, Stroke::new(1.0_f32, target)));
            }
        }
        for axis in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
            let segment = [cursor + axis * 3.5, cursor + axis * 7.];
            painter.line_segment(segment, Stroke::new(3.0_f32, shade));
            painter.line_segment(segment, Stroke::new(1.25_f32, bright));
        }
        if let Some(charge) = self.charge {
            painter.circle_stroke(cursor, 14., Stroke::new(3.5_f32, shade));
            painter.circle_stroke(
                cursor,
                14.,
                Stroke::new(1.0_f32, bright.gamma_multiply(0.42)),
            );
            let points = (0..=32)
                .map(|i| {
                    let angle = std::f32::consts::TAU * charge * i as f32 / 32.;
                    cursor + Vec2::new(angle.sin(), -angle.cos()) * 14.
                })
                .collect();
            painter.add(Shape::line(
                points,
                Stroke::new(2.5_f32, if charge >= 1. { bright } else { target }),
            ));
        }
    }
}

struct Pick {
    lattice: Lattice,
    inertia: Mat3,
    mass: f32,
    center_of_mass: Vec3,
}

impl Pick {
    fn reinforced() -> Self {
        let mut voxels: Vec<_> = (0..DEFAULT_HANDLE_VOXELS)
            .map(|y| Voxel {
                cell: IVec3::new(0, y, 0),
                pinned: y == 0,
                color: Rgb::RED,
            })
            .collect();
        voxels.extend(pickaxe::pick_head(DEFAULT_HANDLE_VOXELS, Rgb::RED));
        // A second collar row spreads shear from the head into the handle.
        for direction in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
            voxels.push(Voxel {
                cell: IVec3::Y * (DEFAULT_HANDLE_VOXELS - 2) + direction,
                pinned: false,
                color: Rgb::RED,
            });
        }
        let mut pick = Self {
            lattice: Lattice::new(voxels),
            inertia: Mat3::ZERO,
            mass: 0.,
            center_of_mass: Vec3::ZERO,
        };
        pick.refresh_inertia();
        pick
    }

    fn strike_point(&self) -> Vec3 {
        self.lattice.voxels.iter().flatten()
            .max_by_key(|voxel| (voxel.cell.z, -voxel.cell.x.abs(), voxel.cell.y))
            .copied().map_or(Vec3::ZERO, Voxel::center)
    }

    fn refresh_inertia(&mut self) {
        let centers = || {
            self.lattice
                .voxels
                .iter()
                .flatten()
                .copied()
                .map(Voxel::center)
        };
        self.inertia = pickaxe::inertia(centers()).inverse();
        let count = centers().count() as f32;
        self.center_of_mass = centers().sum::<Vec3>() / count.max(1.);
        self.mass = count * VOXEL_MASS;
    }
}

struct Stroke {
    anchor: Cell,
    basis: Quat,
    swing_axis: Vec3,
    grip_travel: Vec3,
    forward_travel: Vec3,
    shoulder: Vec3,
    angle: f32,
    motion: Motion,
    power: f32,
    elapsed: f32,
    follow: Option<f32>,
    grip_released: bool,
    // A stroke revisits the same small set of cells across fixed ticks.
    solid: HashMap<IVec3, bool>,
    cursor: Option<frontier_world::EditCursor>,
    revision: u64,
}

impl Stroke {
    // Draw back beside the head. The shoulder finishes its sweep before
    // impact, leaving the wrist and rotating tool to carry the final blow.
    fn draw(angle: f32) -> f32 {
        let t = ((-angle - 0.54) / 0.54).clamp(0., 1.);
        t * t * (3. - 2. * t)
    }

    fn new(camera: Camera, aim: Option<Aim>, charge: f32, revision: u64, tip: Vec3) -> Self {
        // Bring the beak down from the player's right shoulder. Rotate
        // around the viewing axis so the point still crosses the aim ray.
        let basis = grip_basis(camera) * Quat::from_rotation_z(0.5);
        let aim_point = aim.map_or(
            camera.position + camera.direction().as_dvec3() * 1.35,
            |a| a.point + camera.direction().as_dvec3() * 0.025,
        );
        // At contact the long beak points along the view and the grip stays
        // well clear of the face. The tip has forward momentum into the cut.
        let start_angle = -0.42 - 0.95 * charge;
        let grip_travel = camera.direction() * GRIP_TRAVEL_PER_RADIAN;
        let shoulder = grip_basis(camera) * Vec3::new(-0.32, 0.10, 0.21);
        let position = aim_point + (start_angle * grip_travel - basis * tip
            + shoulder * Self::draw(start_angle)).as_dvec3();
        let anchor = Cell::from_meters(position.to_array());
        let motion = Motion {
            start: Pose {
                position: (position - center(anchor)).as_vec3(),
                rotation: basis * Quat::from_rotation_x(start_angle),
            },
            linear: Vec3::ZERO,
            angular: Vec3::ZERO,
        };
        Self {
            anchor,
            basis,
            swing_axis: basis * Vec3::X,
            grip_travel,
            forward_travel: grip_travel,
            shoulder,
            angle: start_angle,
            motion,
            power: 0.85 + 2.15 * charge,
            elapsed: 0.,
            follow: None,
            grip_released: false,
            solid: HashMap::new(),
            cursor: None,
            revision,
        }
    }

    fn advance_to(&mut self, time: f32) {
        self.angle += self.motion.angular.dot(self.swing_axis) * time;
        self.motion.start = self.motion.at(time);
    }

    fn relative_pose(&self, camera: Camera) -> Pose {
        Pose {
            position: (center(self.anchor) - camera.position).as_vec3() + self.motion.start.position,
            rotation: self.motion.start.rotation,
        }
    }

    fn grip_velocity(&self, spin: Vec3) -> Vec3 {
        self.grip_travel * spin.dot(self.swing_axis)
    }

    fn inertia(&self, pick: &Pick) -> Mat3 {
        let rotation = self.motion.start.rotation;
        let axes = Mat3::from_quat(rotation);
        let cross = (rotation * pick.center_of_mass).cross(self.grip_travel);
        let outer = |a: Vec3, b: Vec3| Mat3::from_cols(a * b.x, a * b.y, a * b.z);
        // Kinetic energy includes rotation about the grip, translation of the
        // grip, and their cross term through the tool's center of mass.
        axes * pick.inertia * axes.transpose()
            + pick.mass
                * (outer(cross, self.swing_axis)
                    + outer(self.swing_axis, cross)
                    + self.grip_travel.length_squared() * outer(self.swing_axis, self.swing_axis))
    }

    fn collide(&mut self, tool: &Pick, world: &World, dt: f32) -> Option<Contact> {
        self.collide_except(tool, world, dt, None)
    }

    fn collide_except(
        &mut self,
        tool: &Pick,
        world: &World,
        dt: f32,
        seated: Option<(usize, Cell)>,
    ) -> Option<Contact> {
        if self.revision != world.revision()
            || self.cursor.as_ref().is_none_or(|c| !world.matches_edit_source(c))
        {
            if let Some(changed) = self.cursor.as_ref().and_then(|c| world.edit_candidates(c)) {
                for p in changed {
                    let anchor = self.anchor;
                    if let (Ok(x), Ok(y), Ok(z)) = (
                        i32::try_from(p.x.wrapping_sub(anchor.x)),
                        i32::try_from(p.y.wrapping_sub(anchor.y)),
                        i32::try_from(p.z.wrapping_sub(anchor.z)),
                    ) {
                        self.solid.remove(&IVec3::new(x,y,z));
                    }
                }
            } else {
                self.solid.clear();
            }
            self.cursor = Some(world.edit_cursor());
            self.revision = world.revision();
        }
        let edge = voxel_size() as f32;
        let motion = self.motion;
        let mut limit = dt;
        let mut nearest = None;
        let mut columns = HashMap::new();
        let half = Mat3::from_quat(motion.start.rotation).abs() * Vec3::splat(0.5 * EDGE)
            + Vec3::splat(edge * 0.5);
        for (moving, local) in tool.lattice.surface_cells() {
            let origin = motion.start.transform(local);
            let extent = half + Vec3::splat(motion.speed_bound(local) * limit + 0.0003);
            let lo = ((origin - extent) / edge).ceil().as_ivec3();
            let hi = ((origin + extent) / edge).floor().as_ivec3();
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    let at = IVec3::new(x, 0, z);
                    let col = offset(self.anchor, at);
                    for y in lo.y..=hi.y {
                        let at = IVec3::new(x, y, z);
                        let cell = offset(self.anchor, at);
                        if seated == Some((moving, cell)) {
                            continue;
                        }
                        if !*self.solid.entry(at).or_insert_with(|| {
                            if world.is_highlands() {
                                return world.blocking_hit(cell).is_some();
                            }
                            columns
                                .entry((col.x, col.z))
                                .or_insert_with(|| world.column(col.x, col.z))
                                .canonical_material_without_fluid(cell.y)
                                .is_blocking()
                        }) {
                            continue;
                        }
                        if let Some((time, normal, point)) = pickaxe::sweep_cube_scaled(
                            motion,
                            local,
                            at.as_vec3() * edge,
                            Quat::IDENTITY,
                            limit,
                            edge,
                        ) {
                            limit = time;
                            nearest = Some(Contact {
                                time,
                                normal,
                                point,
                                moving,
                                cell,
                                body: None,
                            });
                        }
                    }
                }
            }
        }
        nearest
    }
}

struct Contact {
    time: f32,
    normal: Vec3,
    point: Vec3,
    moving: usize,
    cell: Cell,
    body: Option<u64>,
}

struct Loose {
    voxels: Vec<Voxel>,
    // Tool fragments and pre-material checkpoints keep their authored mass.
    materials: Option<Box<[Material]>>,
    body: Fragment,
    local_center: Vec3,
    edge: f32,
    quiet: f32,
    support_cell: Option<Cell>,
    previous: destruction::Pose,
    exchange: destruction::Exchange,
}

impl Loose {
    fn buoyant(&self) -> bool {
        crate::physics::enabled() && self.body.shape.mass <
            crate::physics::WATER * self.voxels.len() as f32 * self.edge.powi(3)
    }

    fn lifted(&self, water: crate::medium::Water<'_>) -> bool {
        self.body.shape.wet.floats_at(self.body.pose, water, self.body.shape.mass)
    }

    fn new(
        voxels: Vec<Voxel>,
        origin: DVec3,
        rotation: Quat,
        velocity: Vec3,
        angular: Vec3,
        edge: f32,
    ) -> Self {
        Self::from_cells(voxels, None, origin, rotation, velocity, angular, edge)
    }

    fn from_cells(
        voxels: Vec<Voxel>,
        materials: Option<Box<[Material]>>,
        origin: DVec3,
        rotation: Quat,
        velocity: Vec3,
        angular: Vec3,
        edge: f32,
    ) -> Self {
        let (local_center, mass, inverse) = if let Some(media) = &materials {
            debug_assert_eq!(media.len(), voxels.len());
            let size = DVec3::splat(f64::from(edge));
            let properties = voxels.iter().zip(media.iter()).map(|(v, &material)| {
                crate::physics::Mass::block(
                    frontier_world::mechanics::density(material), v.cell.as_dvec3() * size, size,
                )
            }).reduce(crate::physics::Mass::join).expect("empty terrain chip");
            (properties.center.as_vec3(), properties.kg as f32, properties.inertia.inverse().as_mat3())
        } else {
            let center = voxels.iter().map(|v| v.cell.as_vec3() * edge).sum::<Vec3>()
                / voxels.len() as f32;
            let voxel_mass = VOXEL_MASS * (edge / EDGE).powi(3);
            let inverse = pickaxe::inertia_scaled(
                voxels.iter().map(|v| v.cell.as_vec3() * edge - center), edge, voxel_mass,
            );
            (center, voxel_mass * voxels.len() as f32, inverse)
        };
        let (probes, min, max) = debris::chip_probes(&voxels, local_center, edge);
        let arm = rotation * local_center;
        let body = Fragment {
            runtime_id: crate::falling_body::next_body_id(),
            shape: Arc::new(destruction::Shape {
                collision_points: Box::default(),
                wet: destruction::Samples::chip(voxels.len(),edge,|i|voxels[i].cell.as_vec3()*edge-local_center),
                vertices: Vec::new(),
                probe_radius: destruction::probe_radius(probes.iter().copied()),
                probes,
                center: Vec3::ZERO,
                size: max - min + edge,
                mass,
                inverse_inertia: inverse,
                pressure_centers: if !crate::physics::enabled(){[Vec3::ZERO;6]}else{std::array::from_fn(|i| {
                    let mut p = (min+max)*0.5;
                    let axis=i/2;
                    p[axis] = if i%2==0 {max[axis]+edge*0.5} else {min[axis]-edge*0.5};
                    p
                })},
            }),
            pose: destruction::Pose {
                center: origin + arm.as_dvec3(),
                orientation: rotation,
            },
            velocity: velocity + angular.cross(arm),
            angular,
            source: None,
            sleep: 0.,
            clock: 0.,
        };
        Self {
            voxels,
            materials,
            body,
            local_center,
            edge,
            quiet: 0.,
            support_cell: None,
            exchange: Default::default(),
            previous: destruction::Pose{center:origin+arm.as_dvec3(),orientation:rotation},
        }
    }

    fn tick(
        &mut self,
        world: &World,
        dt: f32,
        clearance: &mut destruction::Clearance,
        cells: &mut destruction::CollisionCells,
        surface: Option<&crate::voxel_waves::Surface>,
        air: Option<crate::aircraft::Air<'_>>,
    ) {
        if self.quiet >= 0.4 {
            return;
        }
        self.body.liquid_step(world,surface,dt,&mut self.exchange);
        let before = self.body.pose.center;
        let collision = self
            .body
            .advance_sampled(world, dt, &|_| Vec3::ZERO, air, surface, clearance, |c| {
                cells.blocking(world, c)
            });
        if let Some(hit) = collision {
            let quiet = self.body.pose.center.distance(before) < f64::from(dt * 0.71)
                && self.body.velocity.length_squared() < 0.75 * 0.75
                && hit.energy < self.body.shape.mass * 0.25;
            if quiet && hit.contact.normal.y > 0.45 {
                self.quiet += dt;
                self.support_cell = Some(hit.contact.hit.cell);
            } else if !quiet {
                self.quiet = 0.;
                self.support_cell = None;
            }
        } else if self.body.velocity.length_squared() > 0.75 * 0.75
            || self.support_cell.is_some_and(|cell| {
                self.body
                    .pose
                    .center
                    .distance(DVec3::from_array(cell.center_m()))
                    > f64::from(self.body.shape.size.length()) + frontier_world::voxel_size()
            })
        {
            self.quiet = 0.;
            self.support_cell = None;
        }
    }
}

#[path = "mining_worker.rs"]
mod worker;
#[path = "body_labels.rs"]
mod body_labels;
#[derive(Default)]
pub struct Mining {
    quarry: quarry_saw::Trial,
    bomb: bomb::State,
    last_blast: bomb::ejecta::Report,
    demolition: Option<demolition::Trial>,
    hangar: Option<hangar::Trial>,
    save_notice: Option<(Instant, &'static str)>,
    bomb_water: Option<crate::play_water::WaterSweep<'static>>,
    grove: grove_trial::Trial,
    build: construction::Build,
    stowed_build: Option<Box<construction::BuildTool>>,
    bore: Option<crate::falling_body::fracture::Carve>,
    rotor: rotor_trial::Trial,
    companion: creature_trial::Trial,
    labels: body_labels::Labels,
    pick: Option<Pick>,
    held: Option<Instant>,
    repeat_charge: Option<f32>,
    recovery: Option<(Pose, f32)>,
    stroke: Option<Stroke>,
    aim: Option<Aim>,
    aim_signature: Option<((DVec3, Vec3, u64, u64, usize), frontier_world::SolidSnapshot)>,
    fractures: Vec<Loose>,
    pub(crate) detached: Vec<crate::falling_body::FallingBody>,
    pub(crate) contacts: crate::falling_body::contacts::SettledBodies,
    track_wreckage: bool,
    pub(crate) interactive_contacts: bool,
    worker: worker::Pending,
    body_fractures: crate::falling_body::fracture::Fractures,
    fracture_clearance: destruction::Clearance,
    fracture_cells: destruction::CollisionCells,
    debris: debris::Debris,
    foot: foot::Foot,
    bag: salvage::Bag,
    broken_faces: HashMap<[Cell; 2], [Material; 2]>,
    physics_time: f32,
    pub mined: usize,
    pub impacts: u64,
    ledger: work::StrikeLedger,
    pub(crate) support: crate::edit_cache::Support,
    pub(crate) accepts_input: bool,
}

impl Mining {
    pub(crate) fn assign_project_labels(&mut self) -> crate::Result<()> {
        self.labels.assign_all(&self.detached)
    }

    pub(crate) fn project_label(&self, id: u64) -> Option<u64> {
        self.labels.lookup(id)
    }


    pub fn new(red_pickaxe: bool) -> Self {
        Self {
            pick: red_pickaxe.then(Pick::reinforced),
            accepts_input: true,
            ..Default::default()
        }
    }

    pub(crate) fn track_wreckage(&mut self, active: bool) {
        self.track_wreckage = active;
    }

    pub(crate) fn settled_material(&self, cell: Cell) -> Option<Material> {
        self.contacts.walking_material(&self.detached, cell)
    }

    pub(crate) fn ingest_prepared(&mut self, pieces: Vec<crate::falling_body::FallingBody>) {
        let start = self.detached.len();
        self.detached.extend(pieces);
        self.transfer_faces(start);
    }

    pub(crate) fn ingest_detached(
        &mut self,
        pieces: Vec<frontier_world::tree_felling::DetachedVoxelBody>,
        impulse: Vec3,
        world_seed: u64,
    ) {
        let previous = self.detached.len();
        self.detached.extend(
            pieces
                .into_iter()
                .map(|piece| crate::falling_body::FallingBody::new(piece, impulse, world_seed)),
        );
        self.transfer_faces(previous);
    }

    pub(crate) fn profile_physics() -> Option<std::time::Instant> {
        static PROFILE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        PROFILE.get_or_init(|| crate::flags::enabled("FRONTIER_PHYSICS_TIMING", false))
            .then(std::time::Instant::now)
    }

    pub(crate) fn pending(&self) -> bool {
        self.bore.is_some() || self.support.active() || self.body_fractures.active()
    }

    pub(crate) fn finish_pending(&mut self, world: &mut World) -> crate::Result<()> {
        let start = Self::profile_physics();
        let previous = self.detached.len();
        let drained = self.support.finish(world, &mut self.detached);
        // Earlier jobs may have published even if a later worker failed.
        self.transfer_faces(previous);
        drained?;
        let support = Self::profile_physics();
        self.body_fractures.finish(&mut self.detached);
        self.poll_bore(true);
        let split = Self::profile_physics();
        self.contacts.advance(&mut self.detached, world, 0.);
        if let (Some(t), Some(a), Some(b)) = (start, support, split) {
            eprintln!("physics_drain bodies={} support_us={} fracture_us={} refresh_us={}",
                self.detached.len(), (a-t).as_micros(), (b-a).as_micros(), b.elapsed().as_micros());
        }
        self.aim_signature = None;
        Ok(())
    }

    pub(crate) fn report(&self) -> String {
        if Self::profile_physics().is_some() {
            let structural = &self.body_fractures.ledger;
            eprintln!(
                "strike ledger {:?}, structural {structural:?}, unallocated_j={}",
                self.ledger,
                structural.unallocated_j()
            );
        }
        let sleeping = self.detached.iter().filter(|b| b.sleeping()).count();
        let mut cpu_words = 0;
        let mut gpu_words = 0;
        for b in &self.detached {
            cpu_words += b.grids.cells.len();
            gpu_words += b.upload.as_deref().unwrap_or(&b.grids).cells.len();
        }
        format!(
            concat!(
                "{{\"impacts\":{},\"detached_voxels\":{},\"loose_pieces\":{},",
                "\"active_loose_pieces\":{},\"terrain_cracks\":{},",
                "\"rigid_bodies\":{},\"sleeping_bodies\":{},",
                "\"contact_worker\":{},\"split_timber\":{},",
                "\"body_words\":{},\"body_upload_words\":{},\"last_blast\":{},\"demolition\":{},\"hangar\":{},\"session_work\":{}}}"
            ),
            self.impacts,
            self.mined,
            self.fractures.len(),
            self.debris.active.len(),
            self.broken_faces.len(),
            self.detached.len(),
            sleeping,
            self.worker.report(),
            self.contacts.split_timber,
            cpu_words,
            gpu_words,
            self.last_blast.json(),
            self.demolition.as_ref().map_or(serde_json::Value::Null, demolition::Trial::report),
            self.hangar.as_ref().map_or(serde_json::Value::Null, hangar::Trial::report),
            self.ledger.report(&self.body_fractures.ledger)
        )
    }

    pub(crate) fn has_detached(&self) -> bool {
        !self.detached.is_empty()
    }

    pub fn cancel(&mut self) {
        self.stow_build();
        self.repeat_charge = None;
        self.recovery = None;
        self.held = None;
        self.stroke = None;
        self.physics_time = 0.;
        self.aim_signature = None;
        self.aim = None;
    }

    pub fn press(&mut self, now: Instant) {
        if self.held.is_none() && self.stroke.is_none() && self.repeat_charge.is_none() {
            self.held = Some(now);
        }
    }

    /// Hold the middle button for a sequence of ordinary, fully charged swings.
    /// A release cancels the next windup, never a blow already in flight.
    pub(crate) fn repeat(&mut self, down: bool) {
        if !down {
            self.repeat_charge = None;
        } else if self.pick.is_some() && self.held.is_none() {
            self.repeat_charge.get_or_insert(0.);
        }
    }

    fn charge(&self, now: Instant) -> Option<f32> {
        if self.stroke.is_none() {
            if let Some(seconds) = self.repeat_charge {
                return Some((seconds / CHARGE_SECONDS).min(1.));
            }
        }
        self.held.map(|start| {
            (now.saturating_duration_since(start).as_secs_f32() / CHARGE_SECONDS).min(1.)
        })
    }

    pub(crate) fn chip_nodes(&self) -> impl Iterator<Item=crate::physics::contact::graph::Node> + '_ {
        self.fractures.iter().map(|piece|piece.body.node())
    }

    pub(crate) fn inspect_target(&mut self, world: &World, camera: Camera) {
        self.aim_at(world, camera);
        let target = self
            .aim
            .and_then(|a| a.body)
            .and_then(|id| self.detached.iter().find(|b| b.id == id));
        match target {
            Some(b) => {
                if let Some(n) = self.labels.inspect(b.id, &self.detached) {
                    eprintln!("Saved object #{n}  {}", b.inspect());
                }
            }
            None => eprintln!("Aim at a detached body within mining reach"),
        }
    }

    fn nearest_solid(&self, world: &World, eye: DVec3, direction: Vec3, reach: f64) -> Option<Aim> {
        let axis = direction.as_dvec3().normalize();
        let mut aim = frontier_world::raycast_solid(
            world,
            eye.to_array(),
            direction.as_dvec3().to_array(),
            reach,
        )
        .map(|hit| Aim {
            point: eye + axis * hit.distance,
            body: None,
            hit,
        });
        for index in self
            .contacts
            .near(&self.detached, eye, reach as f32)
        {
            let body = &self.detached[index];
            let limit = aim.map_or(reach, |aim| aim.hit.distance);
            if let Some(hit) = body.ray(eye, direction, limit) {
                if hit.distance == limit && aim.is_some() { continue; }
                aim = Some(Aim {
                    hit,
                    point: eye + axis * hit.distance,
                    body: Some(body.id),
                });
            }
        }
        // Interior starts have no exposed face, but still occlude any
        // exposed face behind them. Keep them until nearest-hit selection.
        aim.filter(|aim| aim.hit.normal != [0; 3])
    }

    fn aim_at(&mut self, world: &World, camera: Camera) {
        let (eye, direction) = crate::camera::pick_ray(world, camera);
        let key = (
            eye,
            direction,
            world.revision(),
            self.contacts.motion_revision,
            self.detached.len(),
        );
        // Revisions can coincide after a world replacement. Aiming at an
        // unchanged pose must still see the replacement's own edit map.
        if !self.aim_signature.as_ref().is_some_and(|(last, source)| {
            *last == key && world.matches_solid_snapshot(source)
        }) {
            let reach = if self.pick.is_some() { PICK_REACH } else { HAND_REACH };
            self.aim = self.nearest_solid(world, eye, direction, reach);
            self.aim_signature = Some((key, world.solid_snapshot()));
        }
    }

    pub(crate) fn has_target(&self) -> bool {
        self.aim.is_some() || self.has_creatures()
    }

    // Vehicle motion is independent of the terrain and detached-body
    // revisions in aim_signature. Filter the cached result on each use.
    fn visible_aim(
        &self, world: &World, camera: Camera, reach: &crate::shared_world::Reach<'_>,
    ) -> Option<Aim> {
        let aim = self.current_aim(world, camera)?;
        if reach.is_empty() { return Some(aim); }
        let (eye, dir) = crate::camera::pick_ray(world, camera);
        (!reach.blocked(eye, dir, aim.hit.distance)).then_some(aim)
    }

    fn swing(
        &self, world: &World, camera: Camera, charge: f32, reach: &crate::shared_world::Reach<'_>,
    ) -> Option<Stroke> {
        let pick = self.pick.as_ref()?;
        let (eye, dir) = crate::camera::pick_ray(world, camera);
        // The moving pick already strikes the vessel in step_stroke.
        let target = self.current_aim(world, camera);
        let distance = target.map_or(PICK_REACH, |aim| aim.hit.distance);
        (!reach.parked_blocks(eye, dir, distance)).then(|| {
            Stroke::new(camera, target, charge, world.revision(), pick.strike_point())
        })
    }

    #[cfg(test)]
    pub fn release(&mut self, world: &mut World, camera: Camera, now: Instant) {
        self.release_near(world, camera, now, &Default::default())
    }

    pub(crate) fn release_near(
        &mut self, world: &mut World, camera: Camera, now: Instant,
        reach: &crate::shared_world::Reach<'_>,
    ) {
        if self.held.is_none() { return; }
        let Some(charge) = self.charge(now) else {
            return;
        };
        self.held = None;
        self.physics_time = 0.;
        self.aim_at(world, camera);
        if self.pick.is_some() {
            self.stroke = self.swing(world, camera, charge, reach);
        } else if let Some(aim) = self.visible_aim(world, camera, reach) {
            // Represent the hand by its effective striking mass and the
            // straight path from the aim ray. Keep the ordinary fracture solver.
            let mass = 2.2;
            let speed = 2. + 5. * charge;
            let direction = camera.direction();
            if self.hand_contacts_creature(aim, direction * speed, mass) {return;}
            let local_normal = IVec3::from_array(aim.hit.normal).as_vec3();
            let body = aim
                .body
                .and_then(|id| self.detached.iter().find(|b| b.id == id));
            let normal = body.map_or(local_normal, |b| b.face_pose(aim.hit.cell).1 * local_normal);
            let relative =
                direction * speed - body.map_or(Vec3::ZERO, |b| b.world_velocity(aim.point));
            let closing = (-relative.dot(normal)).max(0.);
            let impulse = -normal * (mass * closing);
            let mut work = crate::physics::stopping_work(closing, mass * closing);
            let budget = work;
            let point = (aim.point - center(aim.hit.cell)).as_vec3();
            self.impacts += 1;
            if let Some(id) = aim.body {
                self.strike_body(id, aim.hit.cell, aim.point, impulse, &mut work);
            } else {
                self.break_terrain(world, aim.hit.cell, point, impulse, normal, &mut work);
            }
            self.ledger.finish(budget, budget, work);
        }
    }

    fn strike_body(&mut self, id: u64, cell: Cell, point: DVec3, impulse: Vec3, work: &mut f32) {
        let Some(index) = self.detached.iter().position(|b| b.id == id) else {
            return;
        };
        self.worker.invalidate();
        let body = &mut self.detached[index];
        let was_resting = body.sleeping();
        let pick = self.pick.is_some();
        let radius = if pick { PICK_PATCH } else { HAND_PATCH };
        let budget = *work;
        let (changed, faces, after_bonds) =
            body.strike(cell, point, impulse, work, radius, IMPACT_DURATION, pick);
        self.ledger.target_faces += faces as u64;
        self.ledger.target_bonds_j += f64::from(budget) - f64::from(after_bonds);
        self.ledger.body_motion_j += f64::from(after_bonds) - f64::from(*work);
        if was_resting && !body.sleeping() {
            self.contacts.wake(index, body);
        }
        if changed && self.body_fractures.request(id, &mut self.detached) {
            self.contacts.edited();
        }
        self.aim_signature = None;
    }

    fn snapshot(world: &World, root: Cell, radius: i32) -> Vec<(Voxel, Material)> {
        let mut voxels = Vec::new();
        for x in -radius..=radius {
            for z in -radius..=radius {
                let base = offset(root, IVec3::new(x, 0, z));
                let column = world.column(base.x, base.z);
                for y in -radius..=radius {
                    let at = IVec3::new(x, y, z);
                    let c = offset(root, at);
                    let material = if world.is_highlands() {
                        world.blocking_material(c)
                    } else {
                        column.canonical_material_without_fluid(c.y)
                    };
                    if !material.is_blocking() {
                        continue;
                    }
                    let pinned = at.abs().max_element() == radius
                        && DIRECTIONS.iter().any(|&direction| {
                            (at + direction).abs().max_element() > radius
                                && world.blocking_material(offset(c, direction)).is_blocking()
                        });
                    voxels.push((
                        Voxel {
                            cell: at,
                            color: pigment(world, c, material),
                            pinned,
                        },
                        material,
                    ));
                }
            }
        }
        voxels
    }

    fn remove_terrain(&mut self, world: &mut World, removed: Vec<Cell>, impulse: Vec3) {
        self.mined += removed.len();
        self.startle_near_edit(&removed);
        world.set_batch(removed.iter().map(|&c| (c, Material::Air)));
        self.terrain_changed(world, removed, impulse);
    }

    fn break_terrain(
        &mut self,
        world: &mut World,
        root: Cell,
        point: Vec3,
        impulse: Vec3,
        normal: Vec3,
        work: &mut f32,
    ) {
        if *work < 0.05 || impulse.length_squared() < 1e-5 {
            return;
        }
        let pick = self.pick.is_some();
        let radius = if pick { PICK_PATCH } else { HAND_PATCH };
        let mut records = Self::snapshot(world, root, radius);
        // Scope the fracture to the body the hit was applied to. An unrelated
        // ledge or leaf cluster in the same sampling box cannot be released.
        let occupied: HashSet<_> = records.iter().map(|(voxel, _)| voxel.cell).collect();
        let mut connected = HashSet::from([IVec3::ZERO]);
        let mut pending = vec![IVec3::ZERO];
        while let Some(cell) = pending.pop() {
            for direction in DIRECTIONS {
                let next = cell + direction;
                if occupied.contains(&next) && connected.insert(next) {
                    pending.push(next);
                }
            }
        }
        records.retain(|(voxel, _)| connected.contains(&voxel.cell));
        let mut lattice = Lattice::new(records.iter().map(|(v, _)| *v).collect());
        let Some(index) = lattice.index(IVec3::ZERO) else {
            return;
        };
        let key = |ends: [IVec3; 2]| ends.map(|at| offset(root, at));
        lattice.apply_cracks(|ends| {
            self.broken_faces.get(&key(ends)).is_some_and(|colors| {
                ends.map(|at| world.material_without_fluid(offset(root, at))) == *colors
            })
        });
        let edge = voxel_size() as f32;
        let budget = *work;
        let force = impulse / IMPACT_DURATION;
        // The hit cell exists and the sample includes all six neighbours.
        // A singleton is already loose. No bond can register a fracture,
        // but an impact still transfers that cell to a moving chip.
        let isolated = records.len() == 1;
        let outcome = if isolated {
            pickaxe::Fracture {
                loose: vec![vec![records[0].0]],
                ..Default::default()
            }
        } else if pick {
            lattice.fracture_pick(index, point, force, work, edge)
        } else {
            lattice.fracture_scaled(index, point, force, work, edge)
        };
        self.ledger.target_faces += u64::from(outcome.faces);
        self.ledger.target_bonds_j += f64::from(budget) - f64::from(*work);
        if outcome.faces == 0 && outcome.loose.is_empty() {
            return;
        }

        self.broken_faces
            .extend(lattice.surviving_cracks().map(|ends| {
                let cells = key(ends);
                (cells, cells.map(|c| world.material_without_fluid(c)))
            }));
        if outcome.loose.is_empty() {
            return;
        }
        let removed: Vec<_> = outcome
            .loose
            .iter()
            .flatten()
            .map(|v| offset(root, v.cell))
            .collect();
        // Capture the native material before deleting terrain. Use the
        // actual detached mass for both launch work and subsequent motion.
        let chips: Vec<_> = outcome.loose.into_iter().map(|voxels| {
            let media = crate::physics::enabled().then(|| {
                voxels.iter().map(|v| {
                    // snapshot walks X, Z, Y. Filtering preserves that order
                    // even after detached indices leave the fracture lattice.
                    let key = |p: IVec3| (p.x, p.z, p.y);
                    let i = records.binary_search_by_key(&key(v.cell), |(v, _)| key(v.cell))
                        .expect("detached cell in original sample");
                    records[i].1
                }).collect::<Box<[_]>>()
            });
            Loose::from_cells(voxels, media, center(root), Quat::IDENTITY,
                Vec3::ZERO, Vec3::ZERO, edge)
        }).collect();
        let mass = if crate::physics::enabled() {
            chips.iter().map(|chip| chip.body.shape.mass).sum::<f32>()
        } else {
            removed.len() as f32 * VOXEL_MASS * (edge / EDGE).powi(3)
        };
        self.ledger.terrain_cells += removed.len() as u64;
        self.remove_terrain(world, removed, impulse);
        // Reaction from the backing sends the broken flake out of the face.
        // Retain tangential motion and pay for it from the remaining work.
        let outgoing = if pick && !isolated {
            let inward = impulse.dot(normal).min(0.);
            normal * (-inward) + (impulse - normal * inward) * 0.35
        } else {
            impulse
        };
        let momentum = (outgoing * 0.24).clamp_length_max((2. * mass * *work * 0.25).sqrt());
        let velocity = momentum / mass;
        let ejection = 0.5 * mass * velocity.length_squared();
        self.ledger.ejection_j += f64::from(ejection);
        *work = (*work - ejection).max(0.);
        self.fractures.extend(chips.into_iter().map(|mut chip| {
            chip.body.velocity = velocity;
            chip
        }));
    }

    fn step_stroke(&mut self, world: &mut World, stroke: &mut Stroke,
        vessel: Option<&mut (crate::rowboat::Boat, Mining)>) -> bool {
        let Some(pick) = self.pick.as_ref() else {
            return false;
        };
        let dt = pickaxe::STEP;
        stroke.elapsed += dt;
        if stroke.elapsed > STROKE_LIMIT
            || stroke
                .follow
                .is_some_and(|after| stroke.elapsed - after > 0.14)
        {
            return false;
        }
        // The player drives the shoulder translation separately from the
        // wrist torque. Clear the previous sweep tangent before evaluating
        // that torque so side travel cannot twist the point off the aim ray.
        stroke.grip_travel = stroke.forward_travel;
        let acceleration = if stroke.follow.is_some() {
            -stroke.motion.angular * 3.
        } else {
            let inverse = stroke.inertia(pick).inverse();
            let desired = stroke.basis * Quat::from_rotation_x(1.25);
            let error = (desired * stroke.motion.start.rotation.conjugate()).to_scaled_axis();
            inverse
                * (error * (31. * stroke.power) - stroke.motion.angular * 0.35)
                    .clamp_length_max(38. * stroke.power)
        };
        stroke.motion.angular = (stroke.motion.angular + dt * acceleration).clamp_length_max(36.);
        if stroke.follow.is_some() && stroke.power >= 2.95 && drive::enabled() {
            let (spin, work) = drive::drive(
                stroke.motion.angular, stroke.swing_axis, stroke.inertia(pick), stroke.angle, dt,
            );
            stroke.motion.angular = spin;
            self.ledger.follow_drive_j += f64::from(work);
        }
        // Use the same swept trajectory for geometry, velocity and impulse
        // response, including a collision that interrupts the backswing.
        let travel = stroke.motion.angular.dot(stroke.swing_axis) * dt;
        if stroke.follow.is_none() && travel.abs() > 1e-6 {
            let change = Stroke::draw(stroke.angle + travel) - Stroke::draw(stroke.angle);
            stroke.grip_travel += stroke.shoulder * (change / travel);
        }
        stroke.motion.linear = stroke.grip_velocity(stroke.motion.angular);
        let mut hit = stroke.collide(pick, world, dt);
        let origin = center(stroke.anchor);
        let grip = origin + stroke.motion.start.position.as_dvec3();
        for index in self.contacts.near(&self.detached, grip, 1.6) {
            let body = &self.detached[index];
            let limit = hit.as_ref().map_or(dt, |h| h.time);
            if let Some((moving, cell, time, normal, point)) =
                body.sweep_pick(stroke.motion, origin, &pick.lattice, limit)
            {
                if hit.as_ref().is_none_or(|old| time < old.time) {
                    hit = Some(Contact {
                        body: Some(body.id),
                        moving,
                        cell,
                        time,
                        normal,
                        point,
                    });
                }
            }
        }
        self.sweep_creature(stroke, &pick.lattice, origin, &mut hit);
        // The immersed hull owns its mass and motion. Its model supplies
        // native geometry only, never a second detached-body mass.
        let on_land = vessel
            .as_ref()
            .is_none_or(|(boat, _)| boat.position().distance_squared(grip) >= 36.);
        let mut hull = None;
        if let Some((boat, models)) = vessel.filter(|(boat,_)| !boat.aboard()
            && boat.position().distance_squared(grip) < 36.) {
            if let Some(model) = models.detached.first() {
                let limit = hit.as_ref().map_or(dt, |h| h.time);
                if let Some((moving, cell, time, normal, point)) =
                    model.sweep_pick(stroke.motion, origin, &pick.lattice, limit)
                {
                    if hit.as_ref().is_none_or(|old| time < old.time) {
                        hit = Some(Contact {body: Some(model.id), moving, cell, time, normal, point});
                        hull = Some(boat);
                    }
                }
            }
        }
        let Some(hit) = hit else {
            stroke.advance_to(dt);
            return true;
        };
        // Only the admitted part of the swing uses shoulder travel and
        // the powered follow-through arc. Collision can truncate a tick.
        stroke.advance_to(hit.time);
        let arm = hit.point - stroke.motion.start.position;
        let inertia = stroke.inertia(pick);
        let inverse = inertia.inverse();
        let angular_before = stroke.motion.angular;
        // The wrist advances with the swing. Use the same motion for contact
        // velocity and the impulse returned through the grip.
        let contact_velocity = |spin: Vec3| spin.cross(arm) + stroke.grip_velocity(spin);
        let impulse_to_spin =
            |j: Vec3| inverse * (arm.cross(j) + stroke.swing_axis * stroke.grip_travel.dot(j));
        let point_world = origin + hit.point.as_dvec3();
        if let Some(boat) = hull {
            let site = boat.contact_site(point_world);
            let velocity = contact_velocity(angular_before) - site.velocity.as_vec3();
            let j = pickaxe::coupled_contact_impulse(velocity, hit.normal, |j|
                contact_velocity(impulse_to_spin(j)) + site.response(j.as_dvec3()).as_vec3(), 0.);
            let after = angular_before + impulse_to_spin(j);
            stroke.motion.angular = after;
            boat.contact_reaction(site, -j.as_dvec3());
            if -velocity.dot(hit.normal) >= 0.055 {
                self.impacts += 1;
                let grip = 0.5 * (angular_before.dot(inertia * angular_before) - after.dot(inertia * after));
                let reaction = -j.as_dvec3();
                let transferred = reaction.dot(site.velocity + 0.5 * site.response(reaction));
                self.ledger.body_motion_j += transferred;
                self.ledger.finish(grip, transferred as f32, 0.);
                // No destructive hull refit from a pick strike. End this
                // swing at the solid face, leaving underlying terrain alone.
                return false;
            }
            return true;
        }
        if let Some(site) = self.creature_site(hit.body, point_world) {
            let velocity = contact_velocity(angular_before) - site.velocity;
            let j = pickaxe::coupled_contact_impulse(velocity, hit.normal, |j|
                contact_velocity(impulse_to_spin(j)) + site.response(j), 0.);
            let after = angular_before + impulse_to_spin(j);
            stroke.motion.angular = after;
            if j.length_squared() > 0. {
                let loss = 0.5 * (angular_before.dot(inertia * angular_before) - after.dot(inertia * after));
                self.transfer_to_creature(site, -j, loss);
            }
            // This contact ends the swing. A false return alone only
            // interrupts the current batch of fixed instrument ticks.
            stroke.grip_released = true;
            return false;
        }
        let body = hit.body.and_then(|id| self.detached.iter().find(|b| b.id == id));
        let target_velocity = body.map_or(Vec3::ZERO, |b| b.world_velocity(point_world));
        let velocity = contact_velocity(angular_before) - target_velocity;
        let impulse = pickaxe::coupled_contact_impulse(
            velocity,
            hit.normal,
            |j| contact_velocity(impulse_to_spin(j))
                + body.map_or(Vec3::ZERO, |b| b.pick_response(point_world, j)),
            0.,
        );
        let delta = impulse_to_spin(impulse);
        if -velocity.dot(hit.normal) < 0.055 {
            stroke.motion.angular += delta;
            return true;
        }
        self.impacts += 1;
        stroke.follow.get_or_insert(stroke.elapsed);
        let energy = |spin: Vec3| 0.5 * spin.dot(inertia * spin);
        let before = energy(angular_before);
        let available = (before - energy(angular_before + delta)).max(0.);
        let mut work = available;
        let local_point = hit.point - ((center(hit.cell) - center(stroke.anchor)).as_vec3());
        if let Some(id) = hit.body {
            self.strike_body(id, hit.cell, point_world, -impulse, &mut work);
        } else {
            self.break_terrain(world, hit.cell, local_point, -impulse, hit.normal, &mut work);
        }

        // A contact that gives way transfers only the impulse associated with
        // its fracture work and debris motion. A blocked strike takes the full
        // reaction needed to stop the striking face.
        let target_held = if let Some(id) = hit.body {
            self.detached.iter().any(|b| b.id == id)
        } else {
            world.blocking_material(hit.cell).is_blocking()
        };
        let fraction = |spent: f32| 1. - (1. - spent / available.max(0.001)).clamp(0., 1.).sqrt();
        let reaction = if target_held {
            1.
        } else {
            fraction(available - work)
        };
        let pick = self.pick.as_mut().unwrap();
        let rotation = stroke.motion.start.rotation;
        let tool_budget = work;
        let outcome = pick.lattice.fracture_tool(
            hit.moving,
            rotation.conjugate() * arm,
            rotation.conjugate() * (impulse * reaction / IMPACT_DURATION),
            &mut work,
        );
        self.ledger.tool_faces += u64::from(outcome.faces);
        self.ledger.tool_bonds_j += f64::from(tool_budget) - f64::from(work);
        self.ledger.tool_cells += outcome.loose.iter().map(|v| v.len() as u64).sum::<u64>();
        let through = !target_held || pick.lattice.voxels[hit.moving].is_none();
        let spent = available - work;
        if through {
            let next = angular_before + delta * fraction(spent);
            stroke.motion.angular = next
                * ((before - spent).max(0.) / energy(next).max(0.001))
                    .min(1.)
                    .sqrt();
        } else {
            stroke.motion.angular += delta;
        }
        self.ledger
            .finish(before - energy(stroke.motion.angular), available, work);
        if !outcome.loose.is_empty() {
            let origin = center(stroke.anchor) + stroke.motion.start.position.as_dvec3();
            let grip_velocity = stroke.grip_velocity(stroke.motion.angular);
            self.fractures
                .extend(outcome.loose.into_iter().map(|voxels| {
                    Loose::new(
                        voxels,
                        origin,
                        rotation,
                        grip_velocity,
                        stroke.motion.angular,
                        EDGE,
                    )
                }));
            pick.refresh_inertia();
        }
        // The first tip contact often releases a flake completely. Its normal
        // follow-through can seat the point on a second, genuine stone contact.
        !(on_land && pry::enabled() && self.try_pry(world, stroke, &hit, velocity))
    }

    pub fn advance(&mut self, world: &mut World, camera: Camera, active: bool, dt: f32) {
        self.advance_with_surface(world, camera, active, dt, None);
    }

    pub(crate) fn advance_with_surface(
        &mut self,
        world: &mut World,
        camera: Camera,
        active: bool,
        dt: f32,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        self.advance_in_scene(world, camera, active, dt, surface, None, None, None)
    }

    pub(crate) fn advance_in_scene(
        &mut self,
        world: &mut World,
        camera: Camera,
        active: bool,
        dt: f32,
        surface: Option<&crate::voxel_waves::Surface>,
        mut vessel: Option<&mut (crate::rowboat::Boat, Mining)>,
        air: Option<crate::aircraft::Air<'_>>,
        mut flight: Option<FlightScene<'_>>,
    ) {
        self.quarry_trial(world, camera, dt);
        // Use the same completed pose sweep as other coupled actors.
        // Keep existing blast batches ahead of the support publication.
        let moving_bomb = self.bomb.tracks_motion(world);
        if !moving_bomb {
            self.advance_bomb_in(world, dt, surface, flight.as_mut(), vessel.as_deref_mut());
        }
        if !active {
            self.cancel();
        }
        if let Some((_, elapsed)) = &mut self.recovery {
            *elapsed += dt;
            if *elapsed >= RECOVERY_SECONDS {
                self.recovery = None;
            }
        }
        let mut stroke_dt = dt;
        if self.stroke.is_none() && self.repeat_charge.is_some() {
            let seconds = self.repeat_charge.unwrap() + dt;
            if seconds >= CHARGE_SECONDS {
                self.aim_at(world, camera);
                let parked = flight.as_ref().and_then(|f| f.parked.as_deref());
                let reach = crate::shared_world::Reach::near(camera.position, None, parked);
                self.stroke = self.swing(world, camera, 1., &reach);
                self.repeat_charge = Some(0.);
                // Only the remainder after windup belongs to this swing.
                // Subtracting dt and adding it back can leave a negative
                // accumulator at the exact threshold, breaking save reload.
                self.physics_time = 0.;
                stroke_dt = seconds - CHARGE_SECONDS;
            } else {
                self.repeat_charge = Some(seconds);
            }
        }
        if let Some(mut stroke) = self.stroke.take() {
            self.physics_time += stroke_dt;
            while self.physics_time >= pickaxe::STEP {
                self.physics_time -= pickaxe::STEP;
                if !self.step_stroke(world, &mut stroke, vessel.as_deref_mut()) {
                    self.physics_time = 0.;
                    break;
                }
            }
            if !stroke.grip_released
                && stroke.elapsed <= STROKE_LIMIT
                && !stroke.follow.is_some_and(|t| stroke.elapsed - t > 0.14)
            {
                self.stroke = Some(stroke);
            } else {
                let end = stroke.relative_pose(camera);
                let inverse = grip_basis(camera).conjugate();
                self.recovery = Some((Pose {
                    position: inverse * end.position,
                    rotation: inverse * end.rotation,
                }, 0.));
            }
        }
        let previous = self.detached.len();
        self.support.poll(world, &mut self.detached);
        self.transfer_faces(previous);
        if self.body_fractures.drive(&mut self.detached, false) {
            self.contacts.edited();
            self.aim_signature = None;
        }
        let start = Self::profile_physics();
        self.poll_bore(false);
        let wrecks = std::mem::take(&mut self.track_wreckage);
        let projectile = moving_bomb && !self.detached.is_empty();
        let coupled = vessel.is_some() || wrecks;
        self.contacts.track_actors(projectile || (coupled && crate::physics::enabled()));
        self.step_contacts(world, camera.position, dt, surface, air, coupled || projectile);
        if moving_bomb {
            self.advance_bomb_in(world, dt, surface, flight.as_mut(), vessel.as_deref_mut());
        }
        let contact = Self::profile_physics();
        let count = self.contacts.impacts.len();
        let mut ejecta = Vec::new();
        let retain = count != 0 && destruction::retain_ejecta(world);
        let cuts = crate::falling_body::impact::apply_into(
            &mut self.contacts.impacts,
            world,
            &mut self.detached,
            &mut self.body_fractures,
            retain.then_some(&mut ejecta),
        );
        // Keep the current sweep indices stable. Appended bodies are
        // indexed on the next rigid tick, like newly unsupported terrain.
        self.receive_ejecta(&mut ejecta);
        if let (Some(t), Some(a)) = (start, contact) {
            eprintln!("physics_tick bodies={} contacts_us={} impacts={} damage_us={} cuts={}",
                self.detached.len(), (a-t).as_micros(), count, a.elapsed().as_micros(), cuts.len());
        }
        if !cuts.is_empty() {
            self.startle_near_edit(&cuts);
            self.terrain_changed(world, cuts, Vec3::ZERO);
        }
        self.debris.advance_with_surface(&mut self.fractures, world, dt, &mut self.fracture_clearance, &mut self.fracture_cells, surface, air);
        if active {
            self.aim_at(world, camera);
        }
    }

    pub(crate) fn water_impacts<'a>(&'a self, dt: f32) -> impl Iterator<Item = crate::play_water::WaterSweep<'a>> {
        let bomb: Option<crate::play_water::WaterSweep<'a>> = self.bomb_water;
        self.contacts.water_impacts(&self.detached).chain(self.debris.stepped.iter().filter_map(move |&i| {
            let chip = &self.fractures[i];
            let after = chip.body.pose;
            let before = chip.previous;
            (before.center != after.center || before.orientation != after.orientation).then_some(
                crate::play_water::WaterSweep {
                    reaction: chip.exchange.impulse,
                    contact: chip.exchange.contact(),
                    before, after, seconds: dt, step: 0, mass: chip.body.shape.mass,
                    radius: chip.body.shape.size.length(), probes: &chip.body.shape.probes,
                }
            )
        })).chain(bomb)
    }

    #[cfg(test)]
    pub fn overlay(
        &self,
        world: &World,
        camera: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
    ) -> Overlay {
        self.overlay_near(world, camera, aspect, active, now, &Default::default())
    }

    pub(crate) fn overlay_near(
        &self, world: &World, camera: Camera, aspect: f32, active: bool, now: Instant,
        reach: &crate::shared_world::Reach<'_>,
    ) -> Overlay {
        let pulse = self.quarry.pulse(camera, aspect);
        let range = demolition::RangeInfo::new(self, world, active);
        let save_notice = self.save_notice
            .filter(|(at, _)| now.saturating_duration_since(*at).as_secs() < 3)
            .map(|(_, text)| text);
        if !active {
            return Overlay { visible: pulse.is_some(), pulse, save_notice, range, ..Default::default() };
        }
        let visible = self.visible_aim(world, camera, reach);
        let outline = visible.and_then(|aim| {
            let (center, rotation) = match aim.body {
                Some(id) => self
                    .detached
                    .iter()
                    .chain(self.creature_models())
                    .find(|b| b.id == id)?
                    .face_pose(aim.hit.cell),
                None => (center(aim.hit.cell), Quat::IDENTITY),
            };
            face_outline(camera, aspect, aim.hit, center, rotation)
        });
        let cracked = visible.is_some_and(|aim| {
            let cell = aim.hit.cell;
            if let Some(id) = aim.body {
                return self
                    .detached
                    .iter()
                    .find(|b| b.id == id)
                    .is_some_and(|b| b.cracked(cell));
            }
            [IVec3::X, IVec3::Y, IVec3::Z].into_iter().any(|axis| {
                [[cell, offset(cell, axis)], [offset(cell, -axis), cell]]
                    .into_iter()
                    .any(|ends| {
                        self.broken_faces.get(&ends).is_some_and(|&materials| {
                            ends.map(|at| world.material_without_fluid(at)) == materials
                        })
                    })
            })
        });
        Overlay {
            pulse,
            creature: self.creature_overlay(camera, aspect),
            bomb_label: bombs_enabled().then(|| {
                let label = self.bomb.label();
                if self.bomb.ready() && (self.demolition.is_some() || demolition::requested()) {
                    if self.hangar.is_some() { format!("{label}    F4   Roof charge 125×") }
                    else { format!("{label}    F4   Base charge") }
                } else { label }
            }),
            save_notice,
            range,
            build: self.build.overlay(camera, aspect),
            visible: true,
            outline,
            charge: self.charge(now),
            bag_litres: (!self.bag.pieces.is_empty() || self.bag.cooldown > 0.)
                .then(|| self.bag.volume() * 1000.),
            cracked,
        }
    }

    pub fn has_models(&self, active: bool) -> bool {
        (active && (self.pick.is_some() || bombs_enabled()))
            || !self.bomb.ready()
            || !self.fractures.is_empty()
            || self.has_detached()
            || !self.rotor_models().is_empty()
            || self.has_creatures()
    }

    pub fn append_grids(
        &self,
        camera: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
        grids: &mut crate::pickaxe_demo::Grids,
    ) {
        if bombs_enabled() {
            self.bomb.draw(camera, active, grids);
        }
        if let Some(pick) = self.pick.as_ref().filter(|_| active) {
            let pose = if let Some(stroke) = &self.stroke {
                stroke.relative_pose(camera)
            } else {
                let basis = grip_basis(camera);
                let rest = Pose {
                    position: basis * Vec3::new(-0.44, -0.78, 0.70),
                    rotation: basis * Quat::from_rotation_x(0.27),
                };
                let ease = |u: f32| u * u * (3. - 2. * u);
                let rest = if let Some((end, elapsed)) = self.recovery {
                    let t = ease((elapsed / RECOVERY_SECONDS).clamp(0., 1.));
                    // Keep the follow-through in the player's moving frame.
                    let basis = grip_basis(camera);
                    Pose {
                        position: (basis * end.position).lerp(rest.position, t),
                        rotation: (basis * end.rotation).slerp(rest.rotation, t),
                    }
                } else {
                    rest
                };
                if let Some(draw_back) = self.charge(now) {
                    let stroke = Stroke::new(camera, self.aim, draw_back, 0, pick.strike_point());
                    let ready = (center(stroke.anchor) - camera.position).as_vec3()
                        + stroke.motion.start.position;
                    let blend = ease((draw_back * 2.4).clamp(0., 1.));
                    Pose {
                        position: rest.position.lerp(ready, blend),
                        rotation: rest.rotation.slerp(stroke.motion.start.rotation, blend),
                    }
                } else {
                    rest
                }
            };
            grids.push(pose, EDGE, pick.lattice.voxels.iter().flatten().copied());
        }
        let view = debris::Frustum::new(camera, aspect);
        for chunk in &self.fractures {
            let relative = chunk.body.pose.center - camera.position;
            let orientation = chunk.body.pose.orientation;
            let size = chunk.body.shape.size.length();
            if relative.length_squared() > f64::from((camera.far + size).powi(2))
                || !view.intersects(relative, size)
            {
                continue;
            }
            let position = relative.as_vec3() - orientation * chunk.local_center;
            grids.push(
                Pose {
                    position,
                    rotation: orientation,
                },
                chunk.edge,
                chunk.voxels.iter().copied(),
            );
        }
    }
}

fn grip_basis(camera: Camera) -> Quat {
    let forward = camera.direction();
    let right = camera.view_up().cross(forward).normalize();
    let up = forward.cross(right);
    Quat::from_mat3(&Mat3::from_cols(right, up, forward))
}

fn face_outline(
    camera: Camera,
    aspect: f32,
    hit: RayHit,
    center: DVec3,
    rotation: Quat,
) -> Option<[[f32; 2]; 4]> {
    let normal = IVec3::from_array(hit.normal).as_vec3();
    let axis = hit.normal.iter().position(|&value| value != 0)?;
    let u = DIRECTIONS[((axis + 1) % 3) * 2].as_vec3();
    let v = DIRECTIONS[((axis + 2) % 3) * 2].as_vec3();
    let matrix = camera.matrix(camera.position, aspect);
    let edge = voxel_size() as f32;
    let origin = (center - camera.position).as_vec3() + rotation * normal * (0.5 * edge + 0.00035);
    let mut outline = [[0.; 2]; 4];
    for (point, uv) in outline.iter_mut().zip([-u - v, u - v, u + v, -u + v]) {
        let clip = matrix * (origin + rotation * uv * edge * 0.5).extend(1.);
        if clip.w <= 0.025 {
            return None;
        }
        *point = [clip.x / clip.w, clip.y / clip.w];
    }
    Some(outline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn highlands_camera_placement_and_picking_follow_detached_voxels() {
        let cell = Cell { x: -8001, y: 64000, z: -127 };
        let p = center(cell);
        let edge = voxel_size();
        let eye = p - DVec3::Z * (4. * edge);
        let mut mine = Mining::new(false);
        mine.ingest_detached(vec![frontier_world::tree_felling::DetachedVoxelBody {
            pivot: cell,
            module: None,
            voxels: vec![frontier_world::vegetation::PlantVoxel {
                cell, material: Material::Stone, color: Material::Stone.color(),
            }],
        }], Vec3::ZERO, 71);
        let blocked = |m: &Mining, place| m.blocks_edit(eye, Vec3::Z, 5. * edge, place, &[]);
        assert!(blocked(&mine, None));
        assert!(!mine.blocks_edit(eye, Vec3::Z, 3. * edge, None, &[]));
        // Face contact permits placement. After a 45° turn the corner
        // penetrates but the centre ray still misses.
        let adjacent = p + DVec3::X * edge;
        mine.detached[0].set_model_pose(adjacent, Quat::IDENTITY);
        assert!(!blocked(&mine, Some(cell)));
        mine.detached[0].set_model_pose(adjacent, Quat::from_rotation_z(std::f32::consts::FRAC_PI_4));
        assert!(!blocked(&mine, None));
        assert!(blocked(&mine, Some(cell)));

        let mut world = World::empty(71);
        let camera = Camera { position: eye, yaw: 0., pitch: 0., roll: 0., ..Camera::fixture() };
        let behind = offset(cell, IVec3::Z * 4);
        world.set(behind, Material::Wood);
        mine.detached[0].set_model_pose(eye, Quat::IDENTITY);
        mine.aim_at(&world, camera);
        assert!(mine.aim.is_none(), "inside a body cannot reach the world");
        mine.detached[0].set_model_pose(p, Quat::IDENTITY);
        let start = Cell::from_meters(eye.to_array());
        world.set(start, Material::Stone);
        mine.aim_at(&world, camera);
        assert!(mine.aim.is_none(), "inside the world cannot reach a body");
        world.set(start, Material::Air);
        mine.aim_at(&world, camera);
        assert_eq!(mine.aim.unwrap().body, Some(mine.detached[0].id));
    }

    #[test]
    fn isolated_native_cell_changes_owner_once_and_survives_reload() {
        // Reuse a two-cell model across two 64 m borders, high above
        // generated ground. The adjacent leaf has no structural bond.
        #[derive(Debug)]
        struct Repeat(Material);
        const ROOT: Cell = Cell { x: -1, y: 65536, z: -1025 };
        impl frontier_world::highlands::HighlandsFlora for Repeat {
            fn voxel(&self, cell: Cell) -> Option<frontier_world::vegetation::PlantVoxel> {
                if cell.y != ROOT.y || cell.z != ROOT.z {
                    return None;
                }
                let material = match cell.x {
                    -1 | 1023 => self.0,
                    0 | 1024 => Material::Leaf,
                    _ => return None,
                };
                Some(frontier_world::vegetation::PlantVoxel { cell, material, color: material.color() })
            }
        }

        let leaf = offset(ROOT, IVec3::X);
        let other = offset(ROOT, IVec3::X * 1024);
        for (pick, material) in [(true, Material::Stone), (false, Material::Wood)] {
            let fresh = || World::highlands(19).with_highlands_flora(Arc::new(Repeat(material)));
            let mut world = fresh();
            let mut mining = Mining::new(pick);
            assert_eq!(world.material(ROOT), material);
            let mut work = 4.;
            for _ in 0..2 {
                mining.break_terrain(&mut world, ROOT, Vec3::ZERO, Vec3::Z, Vec3::NEG_Z, &mut work);
            }
            mining.finish_pending(&mut world).unwrap();
            assert_eq!(world.cell_overrides(ROOT).0, Some(Material::Air));
            assert_eq!(world.material(ROOT), Material::Air);
            assert_eq!(world.material(leaf), Material::Leaf);
            assert_eq!(mining.mined, 1);
            assert_eq!(mining.ledger.terrain_cells, 1);
            assert_eq!(mining.ledger.target_faces, 0);
            assert_eq!(mining.ledger.target_bonds_j, 0.);
            assert!((0.0..4.0).contains(&work));
            assert_eq!(mining.fractures.len(), 1);
            assert_eq!(mining.fractures[0].voxels.len(), 1);
            assert!(mining.fractures[0].body.velocity.z > 0.);

            // The second edit touches a separate packed page. Rebuild the
            // overlay from a fresh procedural source after the round trip.
            world.set(leaf, Material::Air);
            let bytes = session::encode(&world, &mining, &mut Default::default()).unwrap();
            let (loaded, saved, _) = session::load(fresh(), pick, vec![], Some(&bytes)).unwrap();
            assert_eq!(loaded.material(ROOT), Material::Air);
            assert_eq!(loaded.material(leaf), Material::Air);
            assert_eq!(loaded.material(other), material);
            assert_eq!(loaded.material(offset(other, IVec3::X)), Material::Leaf);
            assert!(loaded.terrain_edits().eq(world.terrain_edits()));
            assert_eq!(crate::highland_edits::pack(&loaded), crate::highland_edits::pack(&world));
            assert_eq!(saved.mined, 1);
            assert_eq!(saved.fractures.len(), 1);
            assert_eq!(saved.fractures[0].voxels.len(), 1);
        }
    }

    #[test]
    fn damaged_pick_aims_its_remaining_frontmost_voxel() {
        let mut pick = Pick::reinforced();
        let expected = Vec3::new(0., (DEFAULT_HANDLE_VOXELS - 1) as f32, PICK_POINT_Z as f32) * EDGE;
        assert_eq!(pick.strike_point(), expected);
        for voxel in &mut pick.lattice.voxels {
            if voxel.is_some_and(|v| v.cell.z == PICK_POINT_Z) {
                *voxel = None;
            }
        }
        let aim = pick.strike_point();
        assert!(aim.z < expected.z);
        assert!(pick.lattice.voxels.iter().flatten().any(|voxel| voxel.center() == aim));
    }

    #[test]
    fn swing_clock_spends_only_admitted_contact_travel() {
        let mut stroke = Stroke::new(Camera::fixture(), None, 1., 0, Vec3::Y * EDGE);
        stroke.motion.angular = stroke.swing_axis * 8.;
        stroke.motion.linear = Vec3::Z * 2.;
        let angle = stroke.angle;
        let pose = stroke.motion.start;
        stroke.advance_to(0.);
        assert_eq!(stroke.angle, angle);
        assert_eq!(stroke.motion.start.position, pose.position);

        let full_tick = pickaxe::STEP;
        let time_of_impact = full_tick * 0.25;
        let expected = stroke.motion.at(time_of_impact);
        stroke.advance_to(time_of_impact);
        assert!((stroke.angle - (angle + 8. * time_of_impact)).abs() < 1e-6);
        assert_eq!(stroke.motion.start.position, expected.position);
        assert!(stroke.motion.start.rotation.dot(expected.rotation) > 1. - 1e-6);
    }

    #[test]
    fn highlands_camera_pick_stroke_refreshes_equal_revision_occupancy() {
        let camera = Camera { position: DVec3::Y * 5000., ..Camera::fixture() };
        let mut first = World::highlands(7);
        first.set(Cell { x: 1000, y: 80000, z: 0 }, Material::Stone);
        let tool = Pick::reinforced();
        let mut stroke = Stroke::new(camera, None, 1., first.revision(), tool.strike_point());
        assert!(stroke.collide(&tool, &first, pickaxe::STEP).is_none());
        let p = *stroke.solid.keys().min_by_key(|p| (p.x, p.y, p.z)).unwrap();
        assert!(!stroke.solid[&p]);
        let mut second = World::highlands(93);
        second.set(offset(stroke.anchor, p), Material::Stone);
        assert_eq!(first.revision(), second.revision());
        let _ = stroke.collide(&tool, &second, pickaxe::STEP);
        assert!(stroke.solid[&p]);
    }

    #[test]
    fn highlands_camera_pick_matches_plane_ownership_and_replaced_world() {
        let camera = Camera {
            position: DVec3::new(-2., 5000.03125, 0.),
            yaw: std::f32::consts::PI,
            pitch: 0.,
            ..Camera::fixture()
        };
        let mut mining = Mining::default();
        let mut revision = None;
        for (mut world, z) in [
            (World::highlands(93), -3),
            (World::highlands(554), -6),
            (World::empty(554), -9),
        ] {
            let target = Cell { x: -32, y: 80000, z };
            let wrong = Cell { x: -33, z: -2, ..target };
            world.set(wrong, Material::Wood);
            world.set(target, Material::Stone);
            assert_eq!(*revision.get_or_insert(world.revision()), world.revision());
            mining.aim_at(&world, camera);
            let hit = mining.aim.unwrap().hit;
            assert_eq!(hit.cell, target);
            assert_eq!(hit.normal, [0, 0, 1]);
            assert_eq!(hit.distance, (-z - 1) as f64 / 16.);
            if world.is_empty_source() {
                let near = Camera {
                    position: camera.position + DVec3::Z * 1e-10,
                    ..camera
                };
                mining.aim_at(&world, near);
                assert_eq!(mining.aim.unwrap().hit.distance, hit.distance + 1. / 8388608.);
                world.set(target, Material::Air);
                mining.aim_at(&world, near);
                assert!(mining.aim.is_none());
            }
        }
    }

    fn supported_voxel(material: Material) -> (World, Cell, Camera) {
        let mut world = World::new(7);
        let root = Cell { x: 0, y: 640, z: 0 };
        // A backed target is supported all the way down to native ground.
        // A floating bar is now a legitimate detached body after a cut.
        let footing = offset(root, IVec3::Z * 5);
        let ground = world.column(footing.x, footing.z).ground_height_cells();
        world.set_batch((ground - 1..root.y).map(|y| (Cell { y, ..footing }, Material::Stone)));
        world.set_batch((0..=5).map(|z| {
            let cell = offset(root, IVec3::Z * z);
            (cell, if z == 0 { material } else { Material::Stone })
        }));
        let camera = Camera {
            position: center(root) - DVec3::Z * 1.2,
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            fov_y: 60.,
            far: 100.,
        };
        (world, root, camera)
    }

    #[test]
    fn pick_and_throw_stop_at_the_native_gunwale() {
        if !crate::physics::enabled() {return;}
        use frontier_world::{FbmTerrain,FbmRecipe,FbmParams};
        let mut world=World::from_fbm_terrain(FbmTerrain::new(19,FbmParams {
            recipe:FbmRecipe::Eroded,..Default::default()
        }).unwrap().with_native_detail());
        let mut vessel=crate::rowboat::Boat::river_trial(&world);
        let (boat,models)=&mut vessel;
        boat.advance_in(&Default::default(),Vec3::ZERO,1./60.,[0.;2],Some(&world));
        boat.disembark(boat.exit_eye(1.)).unwrap();
        for (model,(p,r)) in models.detached.iter_mut().zip(boat.poses()) {
            model.set_model_pose(p,r);
        }
        let pivot=boat.poses()[0].0;
        let target=pivot+DVec3::Y*0.25;
        let mut camera=Camera::fixture();
        camera.set_explicit_pose(Some((target+DVec3::X*1.55).to_array()),Some(target.to_array()));
        let reach=crate::shared_world::Reach::near(camera.position,Some(&vessel),None);
        assert!(reach.blocked(camera.position,camera.direction(),1.55));
        assert!(!reach.blocked(camera.position,-camera.direction(),1.55));
        let initial=vessel.0.contact_site(target).velocity;
        let revision=world.revision();
        let mut mining=Mining::new(true);
        let now=Instant::now();
        mining.press(now);
        mining.release(&mut world,camera,now+Duration::from_millis(700));
        for _ in 0..90 {
            mining.advance_in_scene(&mut world,camera,true,1./120.,None,Some(&mut vessel),None,None);
        }
        assert!(mining.impacts>0);
        assert_eq!(world.revision(),revision);
        assert!(vessel.0.contact_site(target).velocity.distance(initial)>1e-6);
        assert!(mining.ledger.peak_excess_j<1e-3);
    }

    fn full_swing(mining: &mut Mining, world: &mut World, camera: Camera) {
        let now = Instant::now();
        mining.press(now);
        mining.release(world, camera, now + Duration::from_millis(700));
        for _ in 0..90 {
            mining.advance(world, camera, true, 1. / 120.);
        }
    }

    #[test]
    #[ignore = "native mountain mining and loose-body frame timing"]
    fn repeated_swings_on_uncut_mountain_measure_frame_and_support_work() {
        measure_mining(96);
    }

    #[test]
    #[ignore = "432000 frames of mining in one continuous world"]
    fn two_hours_of_mountain_mining() {
        measure_mining(9000);
    }

    fn measure_mining(swings: i64) {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(terrain)
            .with_vegetation()
            .with_module_flora(true);
        let root = Cell {
            x: 30000,
            z: -4000,
            y: world.column(30000, -4000).ground_height_cells() - 1,
        };
        assert!(root.center_m()[1] > 1000.);
        assert_eq!(world.material(root), Material::Stone);
        assert_eq!(world.terrain_edits().len(), 0);
        // The normal renderer builds its static module atlas before enabling input.
        frontier_world::module_flora::templates();
        let mut mining = Mining::new(true);
        let mut frames = Vec::new();
        let mut striking = Vec::new();
        let mut max_awake = 0;
        let eye_offset = DVec3::new(-0.22, 1.15, -0.72);
        let look = -eye_offset.normalize();
        let (width, depth) = if swings == 96 { (8, 4) } else { (90, 100) };
        let start_time = Instant::now();
        for swing in 0..swings {
            if swing % 300 == 0 && swings > 96 {
                eprintln!(
                    "swing {swing}, elapsed {:?}, {} pieces, {} awake, {} edits, {} bodies, {:?}",
                    start_time.elapsed(),
                    mining.fractures.len(),
                    mining.debris.active.len(),
                    world.terrain_edits().len(),
                    mining.detached.len(),
                    std::fs::read_to_string("/proc/self/status")
                        .unwrap_or_default()
                        .lines()
                        .find(|l| l.starts_with("VmHWM"))
                );
            }
            let x = root.x + 2 * (swing % width);
            let z = root.z + 2 * ((swing / width) % depth);
            let target = Cell {
                x,
                z,
                y: world.column(x, z).ground_height_cells() - 1,
            };
            let camera = Camera {
                position: center(target) + eye_offset,
                yaw: look.x.atan2(look.z) as f32,
                pitch: look.y.asin() as f32,
                ..Camera::fixture()
            };
            let now = Instant::now();
            mining.press(now);
            mining.release(&mut world, camera, now + Duration::from_millis(700));
            for _ in 0..48 {
                let mined = mining.mined;
                let start = Instant::now();
                mining.advance(&mut world, camera, true, 1. / 60.);
                let ms = start.elapsed().as_secs_f64() * 1000.;
                frames.push(ms);
                if mining.mined != mined {
                    striking.push(ms);
                }
                max_awake = max_awake.max(mining.debris.active.len());
            }
        }
        mining.finish_pending(&mut world).unwrap();
        let tool = &mining.pick.as_ref().unwrap().lattice.voxels;
        assert!(tool.iter().all(Option::is_some), "reinforced pick lost cells during sustained excavation");
        assert!(mining.mined > 100 && striking.len() > 15);
        if swings == 96 {
            assert!(mining.detached.is_empty());
        } else {
            assert!(striking.len() > 3000, "insufficient sustained excavation");
            let mut water = crate::play_water::Interactions::default();
            let save = session::encode(&world, &mining, &mut water).unwrap();
            let (reloaded, restored, mut water) =
                session::load(world.clone(), true, vec![], Some(&save)).unwrap();
            assert_eq!(
                session::encode(&reloaded, &restored, &mut water).unwrap(),
                save
            );
            eprintln!(
                "{} bytes including {} persistent cracks",
                save.len(),
                mining.broken_faces.len()
            );
        }
        eprintln!(
            "{} frames in {:?}, {} awake, {} edits, {:?}",
            frames.len(),
            start_time.elapsed(),
            mining.debris.active.len(),
            world.terrain_edits().len(),
            std::fs::read_to_string("/proc/self/status")
                .unwrap_or_default()
                .lines()
                .find(|l| l.starts_with("VmHWM"))
        );
        let quantiles = |samples: &mut Vec<f64>| {
            samples.sort_by(f64::total_cmp);
            [
                samples[samples.len() / 2],
                samples[(samples.len() - 1) * 95 / 100],
                samples[(samples.len() - 1) * 99 / 100],
                *samples.last().unwrap(),
            ]
        };
        eprintln!("{swings} swings into untouched stone at {:?}: {} voxels, {} frames changed cells, {} loose pieces ({} peak awake), {} structural bodies; frame median/p95/p99/max ms {:?}, excavating frames {:?}, worker support/preparation total ms {:?}",
            root.center_m(), mining.mined, striking.len(), mining.fractures.len(), max_awake,
            mining.detached.len(), quantiles(&mut frames), quantiles(&mut striking), mining.support.times_ms);
    }

    #[test]
    fn base_palette_separates_loose_ground_rock_and_reinforced_red() {
        let world = World::new(7);
        let cell = Cell { x: 0, y: 0, z: 0 };
        let load = |material| pigment(&world, cell, material).strength();
        let rock = load(Material::Stone);
        assert!(load(Material::Snow) < load(Material::Sand));
        assert!(load(Material::Sand) < load(Material::Soil));
        assert!(load(Material::Soil) < rock * 0.35);
        assert!(rock < Rgb::RED.strength() * 0.3);
        assert!(Rgb([191, 55, 31]).strength() < Rgb::RED.strength() * 0.5);
    }

    #[test]
    fn bare_hand_charge_is_capped_and_only_visible_during_the_press() {
        let (mut world, root, camera) = supported_voxel(Material::Snow);
        let mut mining = Mining::new(false);
        let now = Instant::now();
        mining.advance(&mut world, camera, true, 0.);
        assert!(mining
            .overlay(&world, camera, 1., true, now)
            .outline
            .is_some());
        assert_eq!(mining.overlay(&world, camera, 1., true, now).charge, None);
        mining.press(now);
        let deadline = now + Duration::from_secs(1);
        assert_eq!(
            mining.overlay(&world, camera, 1., true, deadline).charge,
            Some(1.)
        );
        mining.release(&mut world, camera, deadline);
        assert_eq!(
            mining.overlay(&world, camera, 1., true, deadline).charge,
            None
        );
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(
            mining
                .fractures
                .iter()
                .map(|piece| piece.voxels.len())
                .sum::<usize>(),
            1
        );
        mining.ledger.check(&mining);
        if crate::physics::enabled() {
            let chip = &mining.fractures[0];
            assert_eq!(chip.materials.as_deref().unwrap(), &[Material::Snow]);
            let kg = frontier_world::mechanics::density(Material::Snow) * voxel_size().powi(3);
            assert!((f64::from(chip.body.shape.mass) - kg).abs() < 1e-6);
            let launch = 0.5 * kg * f64::from(chip.body.velocity.length_squared());
            assert!((launch - mining.ledger.ejection_j).abs() < 1e-5);
        }
        assert_eq!(world.material(offset(root, IVec3::Z)), Material::Stone);
    }

    #[test]
    fn native_pick_swings_into_canonical_terrain_and_keeps_debris_separate() {
        let (mut world, root, camera) = supported_voxel(Material::Snow);
        let mut mining = Mining::new(true);
        let now = Instant::now();
        mining.press(now);
        mining.release(&mut world, camera, now + Duration::from_secs(1));
        assert_eq!(world.material(root), Material::Snow);
        for _ in 0..90 {
            mining.advance(&mut world, camera, true, 1. / 120.);
        }
        assert!(mining.impacts > 0);
        assert_eq!(world.material(root), Material::Air);
        assert!(mining.fractures.iter().any(|chunk| chunk
            .voxels
            .iter()
            .any(|v| v.color == pigment(&world, root, Material::Snow))));
    }

    #[test]
    fn reinforced_pick_excavates_a_solid_bank_with_repeated_swings() {
        let (mut world, root, mut camera) = supported_voxel(Material::Soil);
        // The single post in supported_voxel sits under the cutting face.
        // Once mined it used to drop the entire fixture, counting air where
        // the wall should have been. Anchor a deeper bank at its outer edges.
        for x in [-12, 12] {
            for z in [1, 30] {
                let base = offset(root, IVec3::new(x, 0, z));
                let ground = world.column(base.x, base.z).ground_height_cells();
                world.set_batch((ground-1..root.y-13).map(|y| (Cell { y, ..base }, Material::Stone)));
            }
        }
        world.set_batch((-13..=13).flat_map(|x| {
            (-13..=13).flat_map(move |y| {
                (0..=32).map(move |z| {
                    let material = if z < 2 {
                        Material::Soil
                    } else {
                        Material::Stone
                    };
                    (offset(root, IVec3::new(x, y, z)), material)
                })
            })
        }));
        let mut mining = Mining::new(true);
        let original_pick = mining.pick.as_ref().unwrap().lattice.voxels.len();
        let mut swings = 0;
        for _ in 0..4 {
            for y in [-5, -3, -1, 1, 3, 5] {
                for x in [-5, -3, -1, 1, 3, 5] {
                    camera.position = center(offset(root, IVec3::new(x, y, 0))) - DVec3::Z * 1.2;
                    full_swing(&mut mining, &mut world, camera);
                    swings += 1;
                    if swings == 1 {
                        assert_eq!(world.material(offset(root, IVec3::Z * 12)), Material::Stone);
                    }
                }
            }
        }
        mining.ledger.check(&mining);
        let depth = |x, y| {
            (0..33)
                .take_while(|&z| {
                    !world
                        .blocking_material(offset(root, IVec3::new(x, y, z)))
                        .is_blocking()
                })
                .count()
        };
        let opening = (-4..=4)
            .flat_map(|x| (-4..=4).map(move |y| (x, y)))
            .map(|(x, y)| depth(x, y))
            .min()
            .unwrap();
        let peak = (-5..=5)
            .flat_map(|x| (-5..=5).map(move |y| (x, y)))
            .map(|(x, y)| depth(x, y))
            .max()
            .unwrap();
        let tool_remaining = mining
            .pick
            .as_ref()
            .unwrap()
            .lattice
            .voxels
            .iter()
            .flatten()
            .count();
        eprintln!("bank: {} detached in {swings} swings, 9×9 opening {opening} cells deep, deepest {peak} cells, tool {tool_remaining}/{original_pick}", mining.mined);
        assert!(opening >= 4);
        assert!(peak >= 8);
        assert!(mining.mined >= 1200);
        assert_eq!(tool_remaining, original_pick);
        // Outside even a full reach plus one fracture patch.
        assert_eq!(world.material(offset(root, IVec3::Z * 30)), Material::Stone);
    }

    #[test]
    fn reinforced_pick_digs_down_through_seeded_ground() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};

        let terrain = FbmTerrain::new(
            1601932663,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..FbmParams::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let mut world = World::from_fbm_terrain(terrain);
        let origin = Cell::from_meters([37121., 0., 39342.]);
        let original = world.clone();
        let top = |x, z| original.column(x, z).ground_height_cells() - 1;
        let mut mining = Mining::new(true);
        let mut camera = Camera {
            position: DVec3::ZERO,
            yaw: 0.,
            // Look down the excavation so the beak continues reaching its floor.
            pitch: -1.5,
            roll: 0.,
            fov_y: 60.,
            far: 100.,
        };
        let original_pick = mining.pick.as_ref().unwrap().lattice.voxels.len();
        let mut swings = 0;
        for pass in 0..4 {
            camera.yaw = pass as f32 * std::f32::consts::FRAC_PI_2;
            for dx in [-5, -3, -1, 1, 3, 5] {
                for dz in [-5, -3, -1, 1, 3, 5] {
                    let x = origin.x + dx;
                    let z = origin.z + dz;
                    let target = center(Cell { x, y: top(x, z), z });
                    camera.position = target - camera.direction().as_dvec3() * 1.7;
                    full_swing(&mut mining, &mut world, camera);
                    swings += 1;
                }
            }
        }
        let depth = |dx, dz| {
            let x = origin.x + dx;
            let z = origin.z + dz;
            let initial_y = top(x, z);
            (0..=16)
                .take_while(|&depth| {
                    !world
                        .blocking_material(Cell {
                            x,
                            y: initial_y - depth,
                            z,
                        })
                        .is_blocking()
                })
                .count()
        };
        let opening = (-4..=4)
            .flat_map(|x| (-4..=4).map(move |z| (x, z)))
            .map(|(x, z)| depth(x, z))
            .min()
            .unwrap();
        let peak = (-6..=6)
            .flat_map(|x| (-6..=6).map(move |z| (x, z)))
            .map(|(x, z)| depth(x, z))
            .max()
            .unwrap();
        let remaining = mining
            .pick
            .as_ref()
            .unwrap()
            .lattice
            .voxels
            .iter()
            .flatten()
            .count();
        eprintln!("seeded ground: {} detached in {swings} swings, 9×9 opening {opening} cells deep, deepest {peak} cells, tool {remaining}/{original_pick}", mining.mined);
        assert!(mining.mined >= 600);
        assert!(opening >= 2);
        assert!(peak >= 6);
        assert_eq!(remaining, original_pick);
    }
}

#[cfg(test)]
#[path = "mining_tunnel.rs"]
mod tunnel;

#[cfg(test)]
#[path = "mining_slope.rs"]
mod slope;
