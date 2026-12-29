//! Open-ocean rowing trial. Metres, kilograms and seconds. Local +Z is the bow.
use crate::ocean::Field;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material};
use glam::{DVec3, IVec3, Quat, Vec3};
use std::f32::consts::TAU;

#[path = "boat_air.rs"]
mod boat_air;
#[path = "boat_bank.rs"]
mod boat_bank;
#[path = "boat_boarding.rs"]
mod boat_boarding;
#[path = "boat_contact.rs"]
mod boat_contact;
#[path = "boat_river.rs"]
mod boat_river;
#[path = "boat_save.rs"]
mod boat_save;
#[path = "boat_shell.rs"]
mod boat_shell;
use std::sync::Arc;
#[path = "interior_mask.rs"]
mod interior_mask;
#[path = "oar_hinge.rs"]
mod oar_hinge;
use interior_mask::Interior;
const E: f32 = 1. / 16.;
use crate::physics::{self, ROUNDED_GRAVITY as G, WATER as RHO};
const START: DVec3 = DVec3::new(0., 0., -5500.);
const DT: f32 = physics::seconds(physics::VEHICLE);

fn wood(p: IVec3, color: [f32; 3]) -> PlantVoxel {
    PlantVoxel {
        cell: Cell {
            x: p.x as i64,
            y: p.y as i64,
            z: p.z as i64,
        },
        material: Material::Wood,
        color,
    }
}

struct Sample {
    arm: Vec3,
    solid: bool,
    rim: bool,
    receivers: [u16; 4],
}
// One packed word per longitudinal slice: floor height, five half widths,
// then the waterline inside the hull. Width is constant above layer four.
type Sections = [[u32; 4]; 14];
// Immutable native material nibbles. Zero is outside, 7 identifies
// hold cells whose current wetness comes from the existing dry mask.
type Optical = [[[u32; 4]; 32]; 11];
fn optical_cells(voxels: &[PlantVoxel], holds: &[physics::Hold]) -> Optical {
    let mut packed = Optical::default();
    let mut put = |p: IVec3, m: u32| {
        debug_assert!(p.x.abs() <= 10 && (0..10).contains(&p.y) && p.z.abs() <= 26);
        let j = (p.x + 10 + 21 * (p.y + 10 * (p.z + 26))) as usize;
        packed[j / 1024][j / 32 % 32][j / 8 % 4] |= m << (4 * (j % 8));
    };
    if !holds.is_empty() {
        for v in voxels {
            put(
                IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32),
                v.material as u32,
            );
        }
        for h in holds {
            for &p in h.native_cells() {
                put(p, Material::Water as u32);
            }
        }
    }
    packed
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct HullMask {
    rows: [[f32; 4]; 3],
    sections: Sections,
    interior: Interior,
    optical: Optical,
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(crate) struct Layout {
    // -1 and +1 carry the same shipment on opposite sides.
    pub cargo: i32,
    pub breach: bool,
}

struct Hull {
    dry: physics::Mass,
    holds: Vec<physics::Hold>,
    air: Vec<Option<boat_air::Air>>,
    ingress: Vec<f32>,
    sections: Sections,
    interior: Interior,
    optical: Optical,
    air_volume: f32,
    samples: Vec<Sample>,
    solid_arms: Vec<Vec3>,
    mass: f32,
    com: Vec3,
    inertia: Vec3,
    rigid: physics::Rotation,
}

fn hull(layout: Layout, trial: bool) -> (Hull, Vec<PlantVoxel>) {
    let mut sections = Sections::default();
    let mut voxels = Vec::new();
    let mut points = Vec::new();
    let mut openings = Vec::new();
    let mut lids = Vec::new();
    let mut center = Vec3::ZERO;
    let mut mass = 0.;
    let plank = E.powi(3) * physics::PLANK_DENSITY;
    for z in -26i32..=26 {
        let t = z as f32 / 26.;
        let rise = (t * t * 2.).round() as i32;
        let half = |y: i32| {
            let side = 6. + (y - rise).min(4) as f32;
            (side * (1. - t * t * if t > 0. { 0.92 } else { 0.5 })).round() as i32
        };
        let index = (z + 26) as usize;
        let word = &mut sections[index / 4][index % 4];
        *word = rise as u32;
        for i in 0..=4 {
            *word |= (half(rise + i) as u32) << (4 + 4 * i);
        }
        if trial {
            // Cap the opening one cell above the gunwale during discovery.
            // The caps follow the stepped sheer and contribute no mass.
            let width = half(7 + rise);
            lids.extend((-width..=width).map(|x| IVec3::new(x, 8 + rise, z)));
        }
        for y in rise..=7 + rise {
            let w = half(y);
            for x in -w..=w {
                let rim = y == 7 + rise && (x.abs() == w || z.abs() == 26);
                let shell = y == rise || x.abs() == w || z.abs() == 26;
                let bench = y == 5 && matches!(z,-18..=-14|-2..=2|15..=19);
                let missing =
                    layout.breach && y == rise && (-1..=1).contains(&x) && (-9..=-7).contains(&z);
                let cargo = layout.cargo != 0
                    && (1..=4).contains(&(x * layout.cargo))
                    && (1..=3).contains(&y)
                    && (4..=9).contains(&z)
                    && !shell;
                let solid = (shell && !missing) || bench || cargo;
                let p = IVec3::new(x, y, z);
                let v = p.as_vec3() * E;
                if missing {
                    openings.push(p);
                }
                if solid {
                    let grain =
                        0.88 + 0.035 * ((z.div_euclid(4) + y * 7 + x * 13).rem_euclid(7) as f32);
                    let color = if rim {
                        [0.72, 0.43, 0.16]
                    } else if bench {
                        [0.47, 0.21, 0.062]
                    } else if y == 6 + rise {
                        [0.85, 0.76, 0.51]
                    } else if shell && y >= rise + 2 {
                        [0.018, 0.17, 0.21]
                    } else {
                        [0.19, 0.068, 0.025]
                    };
                    let mut voxel = wood(p, color.map(|a| a * grain));
                    if cargo {
                        voxel.material = Material::Stone;
                        voxel.color = Material::Stone.color();
                    }
                    voxels.push(voxel);
                    mass += plank;
                    center += v * plank;
                }
                if solid || !trial {
                    points.push((v, solid, rim));
                }
            }
        }
    }
    Geometry {
        sections,
        voxels,
        points,
        openings,
        lids,
        center,
        mass,
    }
    .finish(trial)
    .expect("stock boat has one valid compartment")
}

// Input geometry from either source feeds exactly the same native model.
#[derive(Default)]
struct Geometry {
    sections: Sections,
    voxels: Vec<PlantVoxel>,
    points: Vec<(Vec3, bool, bool)>,
    openings: Vec<IVec3>,
    lids: Vec<IVec3>,
    // Legacy single-precision sums are unused in the editable trial.
    center: Vec3,
    mass: f32,
}

impl Geometry {
    fn finish(self, trial: bool) -> Option<(Hull, Vec<PlantVoxel>)> {
        let Self {
            sections,
            voxels,
            mut points,
            openings,
            lids,
            center,
            mut mass,
        } = self;
        let plank = E.powi(3) * physics::PLANK_DENSITY;
        // A seated load with its centre above the middle thwart.
        let passenger = boat_boarding::passenger();
        let load = passenger.kg as f32;
        let seat = passenger.center.as_vec3();
        mass += load;
        let mut com = (center + seat * load) / mass;
        let exact = (physics::enabled() || trial).then(|| {
            voxels
                .iter()
                .map(|v| {
                    let density = if v.material == Material::Wood {
                        f64::from(physics::PLANK_DENSITY)
                    } else {
                        frontier_world::mechanics::density(v.material)
                    };
                    let p = DVec3::new(v.cell.x as f64, v.cell.y as f64, v.cell.z as f64);
                    physics::Mass::block(density, p * f64::from(E), DVec3::splat(f64::from(E)))
                })
                .fold(passenger, physics::Mass::join)
        });
        if let Some(m) = exact {
            mass = m.kg as f32;
            com = m.center.as_vec3();
        }
        let moment = |r: Vec3| Vec3::splat(r.length_squared() + E * E / 6.) - r * r;
        let mut inertia = load * (moment(seat - com) + Vec3::new(0.08, 0.045, 0.06));
        let mut rooms = std::collections::HashMap::new();
        let (holds, interior) = if trial {
            let solids = voxels
                .iter()
                .map(|v| IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32));
            let holds = physics::Hold::discover(
                solids,
                lids.iter().copied(),
                openings,
                f64::from(E),
                f64::from(RHO),
            )?;
            for (i, h) in holds.iter().enumerate() {
                for &p in h.native_cells() {
                    rooms.insert(p, i);
                    points.push((p.as_vec3() * E, false, false));
                }
            }
            let grid = Interior::build(rooms.keys().copied())?;
            points.sort_unstable_by_key(|(p, _, _)| {
                let cell = (*p / E).as_ivec3();
                (cell.z, cell.y, cell.x)
            });
            (holds, grid)
        } else {
            (Vec::new(), Interior::default())
        };
        let mut vented = vec![false; holds.len()];
        for p in lids {
            if let Some(&i) = rooms.get(&(p - IVec3::Y)) {
                vented[i] = true;
            }
        }
        let air = holds
            .iter()
            .zip(vented.iter().copied())
            .map(|(h, v)| (!v).then(|| boat_air::Air::ambient(h)))
            .collect();
        let air_volume = (points.len() - voxels.len()) as f32 * E.powi(3);
        let mut solid_arms = Vec::with_capacity(voxels.len());
        let samples = points
            .into_iter()
            .map(|(v, solid, rim)| {
                let arm = v - com;
                if solid {
                    solid_arms.push(arm);
                    inertia += moment(arm) * plank;
                }
                let mut receivers = [u16::MAX; 4];
                if rim && trial {
                    if holds.len() == 1 {
                        receivers[0] = 0;
                    } else {
                        let p = (v / E).as_ivec3();
                        for d in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                            if let Some(&i) = rooms.get(&(p + d)) {
                                if vented[i] && !receivers.contains(&(i as u16)) {
                                    *receivers.iter_mut().find(|n| **n == u16::MAX).unwrap() =
                                        i as u16;
                                }
                            }
                        }
                    }
                }
                Sample {
                    arm,
                    solid,
                    rim,
                    receivers,
                }
            })
            .collect();
        let tensor = exact.map_or_else(
            || glam::DMat3::from_diagonal(inertia.as_dvec3()),
            |m| m.inertia,
        );
        inertia = Vec3::new(
            tensor.x_axis.x as f32,
            tensor.y_axis.y as f32,
            tensor.z_axis.z as f32,
        );
        Some((
            Hull {
                optical: optical_cells(&voxels, &holds),
                ingress: vec![0.; holds.len()],
                holds,
                air,
                dry: exact.unwrap_or(physics::Mass {
                    kg: f64::from(mass),
                    center: com.as_dvec3(),
                    inertia: tensor,
                }),
                sections,
                interior,
                air_volume,
                samples,
                solid_arms,
                mass,
                com,
                inertia,
                rigid: physics::Rotation::new(tensor),
            },
            voxels,
        ))
    }
}

fn oar(side: i32) -> Vec<PlantVoxel> {
    let mut cells = vec![];
    for i in -8..=24 {
        let width = if i >= 17 && i < 24 { 1 } else { 0 };
        for y in -width..=width {
            let color = match i {
                -8..=-6 | 0 => [0.12, 0.055, 0.022],
                17..=21 => [0.86, 0.39, 0.052],
                22.. => [0.88, 0.80, 0.55],
                _ => [0.57, 0.30, 0.09],
            };
            cells.push(wood(IVec3::new(i * side, y, 0), color));
        }
    }
    cells
}

fn model(voxels: Vec<PlantVoxel>) -> DetachedVoxelBody {
    DetachedVoxelBody {
        pivot: Cell::default(),
        module: None,
        voxels,
    }
}
fn level(field: &Field, p: DVec3) -> f32 {
    let c = Cell::from_meters(p.to_array());
    field.delta(c.x, c.z, 1000) as f32 * E
}

// A transient snapshot of the same native mask sent to the display.
// The hull's own displacement still queries the undisturbed exterior.
pub(crate) struct DryHull {
    pivot: DVec3,
    inverse: Quat,
    interior: Interior,
}

// Binding 6 in the Earth renderer. Keep the native compartment bits
// in hull space. Only the transform changes while a dry boat moves.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct WaterMask {
    anchor: [i32; 4],
    rows: [[f32; 4]; 3],
    interior: Interior,
}

impl DryHull {
    pub(crate) fn water_mask(&self) -> WaterMask {
        // Subtract the integer anchor before rounding to f32, including
        // at negative coordinates far from the original trial launch.
        let pivot = self.pivot / f64::from(E);
        let cell = pivot.floor();
        let anchor = cell.as_ivec3() - IVec3::Y * frontier_world::highlands::DATUM;
        let offset = (cell + DVec3::splat(0.5) - pivot).as_vec3();
        let rows = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| {
            let row = self.inverse.conjugate() * axis;
            row.extend(row.dot(offset)).to_array()
        });
        WaterMask { anchor: anchor.extend(1).to_array(), rows, interior: self.interior }
    }

    pub(crate) fn contains(&self, point: DVec3) -> bool {
        let d = point - self.pivot;
        // A supported custom hull spans [-10,10] × [0,9] × [-26,26].
        if d.length_squared() > 4. {
            return false;
        }
        self.interior.dry((self.inverse * d.as_vec3()) / E)
    }
}
impl Boat {
    pub(crate) fn dry_hull(&self) -> Option<DryHull> {
        if !self.initialized || !self.trial() || self.flood >= 1. {
            return None;
        }
        let (pivot, rot) = self.poses()[0];
        Some(DryHull {
            pivot,
            inverse: rot.conjugate(),
            interior: self.interior_mask(),
        })
    }
}

pub(crate) struct Boat {
    runtime_id: u64,
    shell: Option<Arc<boat_shell::Shell>>,
    hull: Hull,
    ashore_spin: Option<DVec3>,
    carried_kg: f64,
    pub layout: Layout,
    pub bail: bool,
    pub moored: bool,
    center: DVec3,
    rot: Quat,
    vel: Vec3,
    omega: Vec3,
    phase: f32,
    stroke: [f32; 2],
    oars: Option<[oar_hinge::Oar; 2]>,
    flood: f32,
    // Cumulative cubic metres returned to the prescribed exterior during edits.
    refit_overflow: f64,
    timeline: physics::Clock,
    clock: f32,
    pub elapsed: f32,
    pub peak_roll: f32,
    pub peak_pitch: f32,
    pub peak_tilt: f32,
    pub capsize: Option<f32>,
    // Integrated reaction impulses for the hull and both blades.
    pub wake: [(DVec3, Vec3); 7],
    start_rot: Quat,
    start: DVec3,
    bank: boat_bank::Bank,
    channel: boat_river::Channel,
    initialized: bool,
}

impl Boat {
    pub fn new(broadside: bool) -> (Self, Vec<DetachedVoxelBody>) {
        let (mut boat, pieces) = Self::configured(
            broadside,
            physics::enabled()
                && crate::woodland_volume::render_option("FRONTIER_HULL_TRIAL", false),
        );
        boat.oars = oar_hinge::enabled().then(oar_hinge::pair);
        (boat, pieces)
    }
    pub(crate) fn configured(broadside: bool, trial: bool) -> (Self, Vec<DetachedVoxelBody>) {
        Self::configured_shell(broadside, trial, None)
    }
    fn configured_shell(
        broadside: bool,
        trial: bool,
        shell: Option<Arc<boat_shell::Shell>>,
    ) -> (Self, Vec<DetachedVoxelBody>) {
        let (hull, wood) = shell.as_ref().map_or_else(
            || hull(Layout::default(), trial),
            |s| s.build(Layout::default()).expect("validated launch layout"),
        );
        // Oppose the principal swell, or turn the identical boat a quarter turn.
        let rot = Quat::from_rotation_y(24f32.atan2(-84.) + if broadside { TAU / 4. } else { 0. });
        (
            Self {
                runtime_id: crate::falling_body::next_body_id(),
                hull,
                shell,
                ashore_spin: None,
                carried_kg: 0.,
                layout: Layout::default(),
                bail: false,
                moored: false,
                center: START,
                rot,
                vel: Vec3::ZERO,
                omega: Vec3::ZERO,
                phase: 0.,
                stroke: [0.; 2],
                oars: None,
                flood: 0.,
                refit_overflow: 0.,
                timeline: physics::Clock::default(),
                clock: 0.,
                elapsed: 0.,
                peak_roll: 0.,
                peak_pitch: 0.,
                peak_tilt: 0.,
                capsize: None,
                wake: [(START, Vec3::ZERO); 7],
                start_rot: rot,
                start: START,
                bank: Default::default(),
                channel: Default::default(),
                initialized: false,
            },
            vec![model(wood), model(oar(-1)), model(oar(1))],
        )
    }
    fn blade(&self, i: usize) -> (Vec3, Quat) {
        let side = if i == 0 { -1. } else { 1. };
        let pin = Vec3::new(side * 10., 8., -2.) * E - self.hull.com;
        let s = self.stroke[i];
        let sweep = 0.56 * self.phase.cos() * s;
        let yaw = self
            .oars
            .as_ref()
            .map_or(-side * sweep, |oars| oars[i].angle as f32);
        let dip = 0.09 + (0.17 + 0.32 * self.phase.sin()) * s.abs();
        (
            pin,
            Quat::from_rotation_y(yaw) * Quat::from_rotation_z(-side * dip),
        )
    }
    pub fn position(&self) -> DVec3 {
        self.center
    }
    pub(crate) fn launch_at_sea(&mut self, point: DVec3) {
        self.set_launch(point, self.start_rot);
        self.wake.fill((point, Vec3::ZERO));
    }
    pub fn trial(&self) -> bool {
        !self.hull.holds.is_empty()
    }

    pub fn reset(&mut self, models: &mut crate::mining::Mining) {
        let side = (self.start_rot * Vec3::Z).x.abs() > 0.5;
        let (mut boat, pieces) = Self::configured_shell(side, self.trial(), self.shell.clone());
        boat.oars = self.oars.is_some().then(oar_hinge::pair);
        boat.set_launch(self.start, self.start_rot);
        boat.set_carried_kg(self.carried_kg);
        *self = boat;
        models.detached.clear();
        models.ingest_detached(pieces, Vec3::ZERO, if self.stage() > 0. { 19 } else { 7 });
    }

    // Rebuild geometry only after a physical edit. Preserve the pivot
    // and the velocity of that point when the centre of mass moves.
    pub fn refit(&mut self, layout: Layout, models: &mut crate::mining::Mining) {
        if !self.trial() || !self.aboard() || self.layout == layout {
            return;
        }
        if !(-1..=1).contains(&layout.cargo) {
            return;
        }
        let (mut next, wood) = self.shell.as_ref().map_or_else(
            || hull(layout, true),
            |s| s.build(layout).expect("validated refit layout"),
        );
        // Refits may change native ordering when an end port is opened.
        // Match by permanent interior cells, never by position in the list.
        let mapping = self.shell.as_ref().map_or_else(
            || vec![0],
            |shell| {
                shell
                    .match_rooms(&self.hull, &next)
                    .expect("validated compartment topology")
            },
        );
        for (i, j) in mapping.into_iter().enumerate() {
            let old = &self.hull.holds[i];
            let new = &mut next.holds[j];
            let stored = old.fluid.water();
            let patch = if self.hull.air[i].is_some() && self.layout.breach && !layout.breach {
                boat_air::Air::patch_displacement(old)
            } else {
                0.
            };
            let retained = new.fluid.exchange((stored - patch).max(0.));
            self.refit_overflow += stored - retained;
            if retained > 0. && new.fluid.fraction() < 1. {
                new.restore_motion(old.motion());
            }
            if let Some(gas) = &mut next.air[j] {
                // Accessing ballast vents only the rooms actually opened.
                // Other tanks retain their gas even during a combined patch.
                let accessed = self.layout.cargo != layout.cargo
                    && self.shell.as_ref().is_some_and(|shell| {
                        shell.cargo_in(old, layout.cargo) || shell.cargo_in(new, self.layout.cargo)
                    });
                if accessed {
                    *gas = boat_air::Air::ambient(new);
                } else {
                    gas.reference = self.hull.air[i].as_ref().unwrap().reference;
                }
            }
        }
        self.layout = layout;
        let old = self.hull.com;
        self.hull = next;
        self.update_payload(old);
        models.detached[0] = crate::falling_body::FallingBody::new(
            model(wood),
            Vec3::ZERO,
            if self.stage() > 0. { 19 } else { 7 },
        );
    }

    fn update_payload(&mut self, old: Vec3) {
        let payload = self
            .hull
            .holds
            .iter()
            .map(|h| h.payload().0)
            .reduce(physics::Mass::join)
            .unwrap();
        // Sample arms and terrain probes stay relative to the original
        // seated dry frame, even as water enters the unattended hull.
        let dry = if self.aboard() {
            self.hull.dry.join(self.pack())
        } else {
            self.hull
                .dry
                .without(boat_boarding::passenger())
                .expect("trial must retain the hull")
        };
        let mass = dry.join(payload);
        let com = mass.center.as_vec3();
        let shift = com - old;
        self.center += (self.rot * shift).as_dvec3();
        self.vel += self.rot * self.omega.cross(shift);
        self.hull.com = com;
        self.hull.mass = mass.kg as f32;
        self.hull.rigid = physics::Rotation::new(mass.inertia);
        self.hull.inertia = Vec3::new(
            mass.inertia.x_axis.x as f32,
            mass.inertia.y_axis.y as f32,
            mass.inertia.z_axis.z as f32,
        );
        let cells: usize = self.hull.holds.iter().map(|h| h.native_cells().len()).sum();
        self.flood = (self.carried_water() / (cells as f64 * f64::from(E).powi(3))) as f32;
    }
    fn interior_mask(&self) -> Interior {
        let Some(hold) = self.hull.holds.first() else {
            return Interior::default();
        };
        if self.flood >= 1. {
            return Interior::default();
        }
        if self.flood > 0. && (self.hull.holds.len() > 1 || hold.motion() != [0.; 4]) {
            let dry = self.hull.holds.iter().flat_map(|h| {
                let level = h.waterline();
                h.native_cells().iter().copied().filter(move |p| {
                    let q = p.as_dvec3() * f64::from(E);
                    q.y > level + h.rise(q)
                })
            });
            return Interior::build(dry)
                .unwrap_or_default()
                .flooded_to(f32::MIN);
        }
        self.hull.interior.flooded_to(if hold.fluid.water() == 0. {
            f32::MIN
        } else {
            hold.waterline() as f32 / E
        })
    }
    pub fn mask(&self, eye: DVec3) -> HullMask {
        if !self.trial() && self.flood >= 1. {
            return HullMask::default();
        }
        let offset = (eye - self.poses()[0].0).as_vec3();
        let rows = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| {
            let d = (self.rot * axis) / E;
            d.extend(d.dot(offset)).to_array()
        });
        if self.trial() {
            return HullMask {
                rows,
                sections: Sections::default(),
                interior: self.interior_mask().with_optics(self.hull.holds.iter().all(|h| h.fluid.water() == 0.)),
                optical: self.hull.optical,
            };
        }
        let mut sections = self.hull.sections;
        for word in sections.iter_mut().flatten() {
            *word |= ((self.flood * 7.).round() as u32) << 24;
        }
        HullMask {
            rows,
            sections,
            ..HullMask::default()
        }
    }
    pub fn poses(&self) -> [(DVec3, Quat); 3] {
        std::array::from_fn(|i| {
            let (p, r) = if i == 0 {
                (-self.hull.com, Quat::IDENTITY)
            } else {
                self.blade(i - 1)
            };
            (self.center + (self.rot * p).as_dvec3(), self.rot * r)
        })
    }
    pub fn advance(&mut self, field: &Field, wind: Vec3, dt: f32, drive: [f32; 2]) {
        self.advance_in(field, wind, dt, drive, None);
    }
    pub fn advance_in(
        &mut self,
        field: &Field,
        wind: Vec3,
        dt: f32,
        drive: [f32; 2],
        world: Option<&frontier_world::World>,
    ) {
        self.advance_medium(field, wind, dt, drive, world, None);
    }

    pub(crate) fn advance_on(
        &mut self,
        world: &frontier_world::World,
        surface: &crate::voxel_waves::Surface,
        wind: Vec3,
        dt: f32,
        drive: [f32; 2],
    ) {
        // The legacy open-water trial has no bank. Highlands always
        // clips the hull and its displacement probes against real terrain.
        let coast = (self.trial() || world.is_highlands()).then_some(world);
        self.advance_medium(&surface.ocean.field, wind, dt, drive, coast, Some(surface));
    }

    fn advance_medium(
        &mut self,
        field: &Field,
        wind: Vec3,
        dt: f32,
        drive: [f32; 2],
        world: Option<&frontier_world::World>,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        if !self.initialized {
            let wave = if self.stage() > 0. {
                0.
            } else {
                level(field, self.start)
            };
            self.center.y = self.stage() + (wave + self.hull.com.y - 0.12) as f64;
            self.initialized = true;
        }
        self.wake.fill((self.center, Vec3::ZERO));
        let steps = crate::physics::steps(
            &mut self.timeline,
            dt,
            physics::VEHICLE,
            &mut self.clock,
            0.1,
        );
        if steps == 0 {
            return;
        }
        // The ocean field is immutable across these substeps. Cache exact
        // native column samples once, including for overlapping hull layers.
        let origin = Cell::from_meters(self.center.to_array());
        let stage = self.stage();
        let river = world.filter(|_| stage > 0.);
        if let Some(w) = world {
            let limit = if river.is_some() { 0 } else { field.limit() };
            self.channel.observe(w, (stage / f64::from(E)).round() as i64, limit);
        }
        let current = river.map_or(Vec3::ZERO, |w| {
            self.channel.current(w, self.center, stage)
        });
        // Read the incident wake before publishing any hull or blade
        // reactions. Use only horizontal velocities in dissipative loads.
        // The free surface for lift stays independent of our own splash.
        let flow = |point| current + surface.map_or(Vec3::ZERO, |s| s.wake_current(point, stage));
        let mut channel = std::mem::take(&mut self.channel);
        let mut heights = [None; 64 * 64];
        let highlands = world.filter(|w| w.is_highlands());
        let height = |channel: &mut boat_river::Channel, c: Cell| {
            if let Some(w) = world {
                // Cache the undisturbed head, never the wake we just emitted.
                // Edited columns resolve individual water runs per probe.
                return channel.head(w, field, c);
            }
            boat_river::Head::Stage(field.delta(c.x, c.z, 1000) as i16)
        };
        // Scaling by the native binary edge is exact even at negative faces.
        // Keep decimal grids canonical.
        let native = frontier_world::voxel_size() == f64::from(E);
        // This integration batch shares one immutable world. A Y-sensitive
        // cache keeps stacked runs distinct, even for a capsized hull.
        let mut edited = std::collections::HashMap::new();
        let mut sample = |p: DVec3| {
            let c = if native {
                Cell {
                    x: (p.x / f64::from(E)).floor() as i64,
                    y: 0,
                    z: (p.z / f64::from(E)).floor() as i64,
                }
            } else {
                Cell::from_meters(p.to_array())
            };
            let x = (c.x - origin.x + 32) as usize;
            let z = (c.z - origin.z + 32) as usize;
            let h = if x >= 64 || z >= 64 {
                height(&mut channel, c)
            } else {
                *heights[x + 64 * z].get_or_insert_with(|| height(&mut channel, c))
            };
            if let (Some(w), boat_river::Head::Stage(top)) = (highlands, h) {
                let y = (p.y / f64::from(E)).floor() as i64;
                channel.highlands_sample(w, Cell { y, ..c }, top)
            } else if matches!(h, boat_river::Head::Edited) {
                let key = Cell::from_meters(p.to_array());
                let level = edited.entry(key).or_insert_with(|| h.sample(world, key, p.y));
                (*level, false)
            } else {
                (h.sample(world, c, p.y), true)
            }
        };
        for remaining in (0..steps).rev() {
            if physics::enabled() {
                let tick = self.timeline.tick - remaining * physics::VEHICLE;
                self.elapsed = physics::seconds(tick);
            } else {
                self.elapsed += DT;
            }
            let before = crate::destruction::Pose {
                center: self.center,
                orientation: self.rot,
            };
            self.step(field, wind, drive, &flow, stage > 0., &mut sample);
            if let Some(w) = world {
                self.bank_contact(w, before);
            }
        }
        self.channel = channel;
    }
    fn step(
        &mut self,
        field: &Field,
        wind: Vec3,
        drive: [f32; 2],
        incident: &impl Fn(DVec3) -> Vec3,
        inland: bool,
        sample: &mut impl FnMut(DVec3) -> (f32, bool),
    ) {
        let inv = self.rot.conjugate();
        let up = inv * Vec3::Y;
        let velocity = inv * (self.vel - incident(self.center));
        let mut loads = physics::Load {
            force: -up * G * self.hull.mass,
            moment: Vec3::ZERO,
        };
        let mut wave_volume = 0.;
        let mut volume = 0.;
        let mut first = Vec3::ZERO;
        let mut ingress = 0.;
        self.hull.ingress.fill(0.);
        let shift = self.hull.dry.center.as_vec3() - self.hull.com;
        let carried = self.trial();
        for s in &self.hull.samples {
            let arm = s.arm + shift;
            let p = self.center + (self.rot * arm).as_dvec3();
            let (level, generated) = sample(p);
            let head = level - p.y as f32;
            if s.rim && head > 0. {
                let flow = E * head * (2. * G * head).sqrt() * 0.58;
                if carried {
                    let count = s.receivers.iter().take_while(|i| **i != u16::MAX).count();
                    for &i in &s.receivers[..count] {
                        self.hull.ingress[i as usize] += flow / count as f32;
                    }
                } else {
                    ingress += flow;
                }
            }
            let share = (head / E + 0.5).clamp(0., 1.)
                * if s.solid || carried {
                    1.
                } else {
                    1. - self.flood
                };
            if generated {
                wave_volume += share;
            }
            volume += share;
            first += arm * share;
        }
        if !carried {
            self.flood = (self.flood + DT * ingress / self.hull.air_volume).min(1.);
        }
        if volume > 0. {
            let cb = first / volume;
            let displaced = volume * E.powi(3) * RHO;
            let slope = |a: Vec3| {
                let r = (self.rot * a).as_dvec3();
                (level(field, self.center + r) - level(field, self.center - r)) / (2. * a.length())
            };
            let pressure = up * G * displaced;
            let gradient = if inland || wave_volume == 0. {
                Vec3::ZERO
            } else {
                Vec3::new(slope(Vec3::X * 0.55), 0., slope(Vec3::Z * 1.25))
            };
            let flow = velocity + self.omega.cross(cb);
            let drag = -flow
                * (Vec3::new(1.7, 2.3, 0.17) + flow.abs() * Vec3::new(1.8, 1.3, 0.13))
                * displaced;
            // Put the drag reaction on the leading wetted end. The
            // hydrostatic force itself must not drive a stationary wake.
            let (lead_x, lead_z, span_x, span_z, length, offset) =
                self.shell
                    .as_ref()
                    .map_or((0.48, 1.12, 0.43, 1.15, 2.6, Vec3::ZERO), |s| {
                        let r = s.half_extent;
                        let origin = (s.mid - self.hull.com).with_y(0.);
                        (
                            r.x * 0.85,
                            r.z * 0.85,
                            r.x * 0.8,
                            r.z * 0.9,
                            2. * r.z,
                            origin,
                        )
                    });
            let lead = Vec3::new(flow.x * lead_x, 0., flow.z * lead_z);
            let lead = lead / flow.length().max(0.1);
            self.wake[0].0 = self.center + (self.rot * (cb + lead)).as_dvec3();
            self.wake[0].1 -= self.rot * drag * DT;
            // The wetted cross section sweeps mass at rho*A*speed.
            // Split the flow around the hull and let it converge astern.
            // Paired transverse impulses have zero net momentum.
            let speed = flow.z.abs().min(3.);
            let flux = displaced / length * speed;
            for (j, side) in [-1., 1.].into_iter().enumerate() {
                let impulse = self.rot * Vec3::X * (side * 0.5 * flux * speed * DT);
                for (k, end) in [1., -1.].into_iter().enumerate() {
                    let arm =
                        offset + Vec3::new(side * span_x, cb.y, end * flow.z.signum() * span_z);
                    let wake = &mut self.wake[3 + 2 * j + k];
                    wake.0 = self.center + (self.rot * arm).as_dvec3();
                    wake.1 += impulse * end;
                }
            }
            let water = pressure + drag - gradient * G * displaced * (0.5 * wave_volume / volume);
            loads.apply(water, cb);
            loads.moment -= self.omega
                * Vec3::new(1.5, 1.2, 0.85)
                * self.hull.inertia
                * (displaced / self.hull.mass).min(2.);
        }
        let air = inv * (wind - self.vel);
        let gust = 0.5 * 1.225 * air * air.abs() * Vec3::new(1.05, 0.1, 0.38);
        loads.apply(gust, Vec3::Y * 0.61 - self.hull.com);
        // The same articulated oar transform drives the blade velocity and display.
        let previous = [self.blade(0), self.blade(1)];
        self.phase = (self.phase + DT * TAU * 0.59) % TAU;
        for i in 0..2 {
            let input = if !self.aboard() || self.capsize.is_some() {
                0.
            } else {
                drive[i]
            };
            self.stroke[i] += (input - self.stroke[i]).clamp(-3. * DT, 3. * DT);
            let (pin, r) = self.blade(i);
            let (tip, area) = if let Some(oars) = &self.oars {
                oars[i].immersed(|q| {
                    let p = self.center + (self.rot * (pin + r * q)).as_dvec3();
                    (sample(p).0 - p.y as f32) / E + 0.5
                })
            } else {
                (Vec3::X * if i == 0 { -21. * E } else { 21. * E }, 0.)
            };
            let arm = pin + r * tip;
            let p = self.center + (self.rot * arm).as_dvec3();
            let velocity = inv * (self.vel - incident(p));

            if let Some(oars) = &mut self.oars {
                let desired = if self.capsize.is_some() {
                    0.
                } else {
                    let side = if i == 0 { -1. } else { 1. };
                    -side * 0.56 * self.phase.cos() * self.stroke[i]
                };
                let j = oars[i].step(
                    &self.hull,
                    pin,
                    r,
                    tip,
                    velocity + self.omega.cross(arm),
                    area,
                    desired,
                    &mut loads,
                );
                self.wake[i + 1].0 = p;
                self.wake[i + 1].1 -= self.rot * j;
                continue;
            }
            let wet = ((sample(p).0 - p.y as f32) / (3. * E) + 0.5).clamp(0., 1.);
            let speed = velocity + self.omega.cross(arm) + (r * tip - previous[i].1 * tip) / DT;
            let normal = r * Vec3::Z;
            let vn = speed.dot(normal);
            let thrust =
                -normal * (0.5 * RHO * 1.15 * 0.08 * wet * vn * vn.abs()).clamp(-200., 200.);
            self.wake[i + 1].0 = p;
            self.wake[i + 1].1 -= self.rot * thrust * DT;
            loads.apply(thrust, arm);
        }
        self.vel += self.rot * loads.force * (DT / self.hull.mass);
        if self.moored {
            self.mooring_step();
        }
        self.center += (self.vel * DT).as_dvec3();
        if physics::enabled() {
            (self.rot, self.omega) = self
                .hull
                .rigid
                .driven(self.rot, self.omega, loads.moment, DT);
        } else {
            let inertia = self.hull.inertia;
            self.omega += (loads.moment - self.omega.cross(inertia * self.omega)) * DT / inertia;
            self.rot = (self.rot * Quat::from_scaled_axis(self.omega * DT)).normalize();
        }
        // Exchange at the tick boundary. A filled hold adds carried mass.
        // The alternative lost-buoyancy model above is disabled in this case.
        let mut changed = false;
        let mut bail = if self.bail && self.ashore_spin.is_none() {
            0.018 * f64::from(DT)
        } else {
            0.
        };
        let down = (-up * G - loads.force / self.hull.mass).as_dvec3();
        for (i, hold) in self.hull.holds.iter_mut().enumerate() {
            let previous = hold.fluid.water();
            hold.fluid.exchange(f64::from(self.hull.ingress[i] * DT));
            if !hold.ports().is_empty() {
                let head = |hole: DVec3| {
                    let p = self.center + (self.rot * (hole.as_vec3() - self.hull.com)).as_dvec3();
                    f64::from(sample(p).0) - p.y
                };
                if let Some(air) = &mut self.hull.air[i] {
                    air.exchange(hold, f64::from(DT), head);
                } else {
                    hold.exchange_ports(f64::from(DT), head);
                }
            }
            if bail > 0. {
                bail += hold.fluid.exchange(-bail);
            }
            changed |= hold.advance_surface(down, f64::from(DT)) || hold.fluid.water() != previous;
        }
        if changed {
            self.update_payload(self.hull.com);
        }
        self.peak_roll = self.peak_roll.max(up.x.atan2(up.y).abs().to_degrees());
        self.peak_pitch = self
            .peak_pitch
            .max(up.z.clamp(-1., 1.).asin().abs().to_degrees());
        self.peak_tilt = self.peak_tilt.max(up.y.clamp(-1., 1.).acos().to_degrees());
        if up.y < 0. && self.capsize.is_none() {
            self.capsize = Some(self.elapsed);
        }
    }
    // Unilateral 4 m painter from the bow to a fixed launch buoy. Apply
    // tension only when the predicted extension is positive. A small
    // position bias recovers accumulated error without snapping to anchor.
    fn mooring_step(&mut self) {
        use physics::contact::{constrain, Site};
        let arm = self
            .shell
            .as_ref()
            .map_or(Vec3::new(0., 7. * E, 25. * E), |s| s.bow)
            - self.hull.com;
        let r = glam::DMat3::from_quat(self.rot.as_dquat());
        let world_arm = r * arm.as_dvec3();
        let delta = self.start - (self.center + world_arm);
        let n = delta.normalize_or_zero();
        let point = Site {
            arm: world_arm,
            velocity: self.vel.as_dvec3() + r * self.omega.cross(arm).as_dvec3(),
            inverse_mass: 1. / f64::from(self.hull.mass),
            inverse_inertia: r * self.hull.rigid.inverse * r.transpose(),
        };
        let extension = delta.length() - 4.;
        let goal = if extension > 0. {
            (extension * 12.).min(2.)
        } else {
            extension / f64::from(DT)
        };
        if point.velocity.dot(n) >= goal {
            return;
        }
        let impulse = constrain(point, Site::FIXED, n, goal, 2600. * f64::from(DT));
        self.vel += (impulse * point.inverse_mass).as_vec3();
        self.omega +=
            (self.hull.rigid.inverse * arm.as_dvec3().cross(r.transpose() * impulse)).as_vec3();
    }
    pub fn toggle_mooring(&mut self) {
        if self.moored || self.position().distance(self.start) <= 3. {
            self.moored = !self.moored;
        }
    }
    pub fn carried_water(&self) -> f64 {
        self.hull.holds.iter().map(|h| h.fluid.water()).sum()
    }

    pub fn summary(&self) -> String {
        let distance = (self.center - self.start)
            .as_vec3()
            .dot(self.start_rot * Vec3::Z);
        let mut summary = format!("Rowboat: {:.2}s, {:.2}m along starting course, peak roll {:.1} deg, peak pitch {:.1} deg, flooded {:.1}%, capsize {}",self.elapsed,distance,self.peak_roll,self.peak_pitch,100.*self.flood,self.capsize.map_or_else(||"none".to_owned(),|t|format!("{t:.2}s")));
        if let Some(oars) = &self.oars {
            let joules = oars.iter().map(|o| o.state()[2]).sum::<f64>();
            summary.push_str(&format!(", oar input {joules:.2} J"));
        }
        if self.refit_overflow > 0. {
            summary.push_str(&format!(
                ", refit overflow {:.3} L",
                self.refit_overflow * 1000.
            ));
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocean::Ocean;
    use glam::Vec2;

    #[test]
    fn elapsed_at_half_hour_matches_deadline() {
        if !physics::enabled() {
            return;
        }
        let mut boat = Boat::configured(false, true).0;
        boat.timeline.tick = 1800 * physics::HZ - 4 * physics::VEHICLE;
        boat.advance(&Field::default(), Vec3::ZERO, 1. / 30., [0.; 2]);
        assert_eq!(boat.elapsed, 1800.);
    }

    #[test]
    fn full_hold_refit_returns_overflow_once_across_reload() {
        let (mut boat, pieces) = Boat::configured(false, true);
        let mut models = crate::mining::Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, 7);
        let mut ocean = Ocean::default();
        ocean.advance(START, 7, 1. / 30., |_| Vec2::ZERO);
        boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        let old = boat.encode(&ocean).unwrap();
        assert!(old.starts_with(b"FVHULL03"));
        assert_eq!(Boat::decode(&old).unwrap().0.refit_overflow, 0.);
        boat.refit(
            Layout {
                cargo: 0,
                breach: true,
            },
            &mut models,
        );
        boat.hull.holds.first_mut().unwrap().fluid.exchange(10.);
        boat.update_payload(boat.hull.com);
        let full = boat.carried_water();
        let edge3 = f64::from(E).powi(3);
        boat.refit(
            Layout {
                cargo: 1,
                breach: true,
            },
            &mut models,
        );
        assert_eq!(boat.refit_overflow, 72. * edge3);
        assert_eq!(boat.carried_water() + boat.refit_overflow, full);
        let saved = boat.encode(&ocean).unwrap();
        assert!(saved.starts_with(b"FVHULL05"));
        let (mut boat, mut models, sea) = Boat::decode(&saved).unwrap();
        assert_eq!(boat.encode(&sea).unwrap(), saved);
        boat.refit(
            Layout {
                cargo: -1,
                breach: true,
            },
            &mut models,
        );
        assert_eq!(boat.refit_overflow, 72. * edge3);
        boat.refit(
            Layout {
                cargo: -1,
                breach: false,
            },
            &mut models,
        );
        assert_eq!(boat.refit_overflow, 81. * edge3);
        boat.refit(Layout::default(), &mut models);
        assert_eq!(boat.refit_overflow, 81. * edge3);
        assert_eq!(boat.carried_water() + boat.refit_overflow, full);
        assert!(boat.flood < 1.);
    }

    #[test]
    fn incident_wake_drifts_a_passive_hull_and_receives_drag() {
        if !physics::enabled() {
            return;
        }
        use crate::voxel_waves::Surface;
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain, World};
        let world = World::from_fbm_terrain(
            FbmTerrain::new(
                7,
                FbmParams {
                    recipe: FbmRecipe::Eroded,
                    ..Default::default()
                },
            )
            .unwrap()
            .with_native_detail(),
        );
        let mut water = Surface::default();
        let mut boat = Boat::configured(false, false).0;
        let mut still = Boat::configured(false, false).0;
        still.advance_on(&world, &water, Vec3::ZERO, DT * 2., [0.; 2]);
        water.push(&world, START, 0., Vec3::X * 64., 0.35);
        water.finish_replay_patch(&world);
        water.advance(DT);
        assert!(water.wake_current(START, 0.).x > 0.);
        boat.advance_on(&world, &water, Vec3::ZERO, DT * 2., [0.; 2]);
        assert!(boat.vel.x > still.vel.x);
        assert!(boat.wake[0].1.x < still.wake[0].1.x);
    }

    #[test]
    fn trial_ballast_breach_resume_and_bail() {
        if !physics::enabled() {
            return;
        }
        let (mut boat, pieces) = Boat::configured(false, true);
        let mut models = crate::mining::Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, 7);
        let mut ocean = Ocean::default();
        let advance = |b: &mut Boat, sea: &mut Ocean, frames: usize| {
            for _ in 0..frames {
                sea.advance(START, 7, 1. / 30., |_| Vec2::new(-1., 2.));
                b.advance(&sea.field, Vec3::ZERO, 1. / 30., [0.; 2]);
                assert!(b.center.is_finite() && b.rot.is_normalized());
            }
        };
        advance(&mut boat, &mut ocean, 60);
        let origin = boat.poses()[0].0;
        let cells = models.detached[0].native_cells();
        let dry = boat.hull.mass;
        boat.refit(
            Layout {
                cargo: 1,
                breach: false,
            },
            &mut models,
        );
        assert!(boat.poses()[0].0.distance(origin) < 1e-6);
        assert!(boat.hull.mass > dry && boat.hull.com.x > 0.);
        assert_eq!(models.detached[0].native_cells(), cells + 72);
        boat.refit(
            Layout {
                cargo: 1,
                breach: true,
            },
            &mut models,
        );
        assert_eq!(models.detached[0].native_cells(), cells + 72 - 9);
        let empty = boat.hull.mass;
        advance(&mut boat, &mut ocean, 45);
        assert!(boat.hull.mass > empty && boat.flood > 0. && boat.flood < 1.);
        let mut saved = boat.encode(&ocean).unwrap();
        let (mut copy, other, mut sea) = Boat::decode(&saved).unwrap();
        assert_eq!(
            models.detached[0].native_cells(),
            other.detached[0].native_cells()
        );
        assert!(ocean.field == sea.field);
        assert!(copy.encode(&sea).unwrap() == saved);
        saved[14] ^= 4;
        assert!(Boat::decode(&saved).is_err());
        assert!(Boat::decode(&saved[..18]).is_err());
        advance(&mut boat, &mut ocean, 30);
        advance(&mut copy, &mut sea, 30);
        assert!(copy.encode(&sea).unwrap() == boat.encode(&ocean).unwrap());
        boat.refit(Layout::default(), &mut models);
        assert!(boat.flood > 0.);
        boat.bail = true;
        advance(&mut boat, &mut ocean, 400);
        assert_eq!(boat.flood, 0.);
        assert_eq!(boat.hull.mass, dry);
        assert_eq!(models.detached[0].native_cells(), cells);
    }
    fn trial(broadside: bool, wave_wind: f32, air: Vec3, input: [f32; 2]) -> Boat {
        trial_at(broadside, wave_wind, air, input, 0.)
    }
    fn trial_at(broadside: bool, wave_wind: f32, air: Vec3, input: [f32; 2], phase: f32) -> Boat {
        let (mut boat, _) = Boat::new(broadside);
        let mut ocean = Ocean::default();
        let wind = Vec2::new(-24., 84.).normalize() * wave_wind;
        ocean.advance(START, 7, phase, |_| wind);
        for _ in 0..240 {
            ocean.advance(START, 7, 1. / 30., |_| wind);
            boat.advance(&ocean.field, air, 1. / 30., input);
            assert!(boat.center.is_finite() && boat.rot.is_normalized());
            assert!(boat.center.y.abs() < 4.);
        }
        boat
    }

    #[test]
    #[ignore = "36 eight-second open-ocean trials"]
    fn heading_sweep() {
        let air = Vec3::new(-5., 0., 17.);
        let [head, beam, control] = [(false, 19.), (true, 19.), (true, 0.)].map(|(side, speed)| {
            let mut rolls = vec![];
            let mut flips = 0;
            for i in 0..12 {
                let boat = trial_at(side, speed, air, [1.; 2], 1.7 * i as f32);
                flips += boat.capsize.is_some() as usize;
                rolls.push(boat.peak_roll.round() as i32);
            }
            println!("wave wind {speed} beam={side} capsizes {flips}/12, peak rolls {rolls:?}");
            flips
        });
        assert!(beam > head && beam > control);
    }

    #[test]
    fn beam_sea_can_invert_while_head_sea_stays_upright() {
        let wind = Vec3::new(-5., 0., 17.);
        let head = trial(false, 19., wind, [1.; 2]);
        let beam = trial(true, 19., wind, [1.; 2]);
        let flat = trial(true, 0., wind, [1.; 2]);
        assert!(
            head.capsize.is_none() && head.peak_roll < 45.,
            "{}",
            head.summary()
        );
        assert!(
            beam.capsize.is_some() && beam.flood > 0.9,
            "{}",
            beam.summary()
        );
        assert!(flat.capsize.is_none(), "{}", flat.summary());
    }

    #[test]
    fn wet_blades_propel_the_boat_and_reversing_reverses_thrust() {
        let forward = trial(false, 0., Vec3::ZERO, [1.; 2]);
        let reverse = trial(false, 0., Vec3::ZERO, [-1.; 2]);
        let course = forward.start_rot * Vec3::Z;
        assert!((forward.center - START).as_vec3().dot(course) > 2.);
        assert!((reverse.center - START).as_vec3().dot(course) < -2.);
        assert_eq!(forward.flood, 0.);
    }

    #[test]
    fn opposite_oar_commands_steer_in_opposite_directions() {
        let mut yaw = vec![];
        for sign in [1., -1.] {
            let (mut b, _) = Boat::new(false);
            for _ in 0..36 {
                b.advance(&Field::default(), Vec3::ZERO, 1. / 30., [sign, -sign]);
            }
            yaw.push((b.start_rot.conjugate() * b.rot * Vec3::Z).x);
        }
        assert!(yaw[0] > 0.1 && yaw[1] < -0.1, "{yaw:?}");
    }
}

#[cfg(test)]
pub(crate) fn mask_probe(
    eye: DVec3,
    samples: &mut Vec<[f32; 4]>,
    expected: &mut Vec<(u32, f64)>,
) -> HullMask {
    let (mut boat, _) = Boat::configured(false, true);
    let (hull, _) = hull(
        Layout {
            cargo: -1,
            breach: true,
        },
        true,
    );
    boat.hull = hull;
    boat.center = eye + DVec3::new(3., -2., 1.);
    boat.rot = Quat::from_rotation_x(0.22) * Quat::from_rotation_z(-0.41);
    let hold = boat.hull.holds.first_mut().unwrap();
    hold.fluid.exchange(0.31);
    let level = hold.payload().1 as f32;
    let origin = (boat.poses()[0].0 - eye).as_vec3();
    let dry = boat.hull.dry.center.as_vec3();
    let mut count = 0;
    for s in &boat.hull.samples {
        let p = s.arm + dry;
        for delta in [-0.33, 0.33] {
            let local = p + Vec3::Y * (delta * E);
            let air = !s.solid && local.y > level;
            count += usize::from(air);
            samples.push((origin + boat.rot * local).extend(-2.).to_array());
            samples.push([0.; 4]);
            expected.push((if air { 0 } else { 7 }, 0.));
        }
    }
    assert!(count > 1000);
    // Independently known interfaces in the rotated stock trial. The
    // centre thwart is solid, the next bay has a horizontal liquid plane.
    for (z, y, dir, medium, material, distance) in [
        (0., 7.2, -1., -4., 4u32, 1.7 * E),
        (4., 7.2, -1., -4., 7u32, 7.2 * E - level),
        (4., 1., 1., -5., 0u32, level - E),
        (4., 1., -1., -5., 4u32, 0.5 * E),
    ] {
        let start = Vec3::new(0., y, z) * E;
        samples.push((origin + boat.rot * start).extend(medium).to_array());
        samples.push((boat.rot * Vec3::Y * dir).extend(1.).to_array());
        expected.push((material, f64::from(distance)));
    }
    boat.mask(eye)
}
