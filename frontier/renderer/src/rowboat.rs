//! Open-ocean rowing trial. Metres, kilograms and seconds. Local +Z is the bow.
use crate::ocean::Field;
use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material};
use glam::{DVec3, IVec3, Quat, Vec3};
use std::f32::consts::TAU;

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
}
// One packed word per longitudinal slice: floor height, five half widths,
// then the waterline inside the hull. Width is constant above layer four.
type Sections = [[u32; 4]; 14];

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct HullMask {
    rows: [[f32; 4]; 3],
    sections: Sections,
}

struct Hull {
    sections: Sections,
    air_volume: f32,
    samples: Vec<Sample>,
    mass: f32,
    com: Vec3,
    inertia: Vec3,
}

fn hull() -> (Hull, Vec<PlantVoxel>) {
    let mut sections = Sections::default();
    let mut voxels = Vec::new();
    let mut points = Vec::new();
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
        for y in rise..=7 + rise {
            let w = half(y);
            for x in -w..=w {
                let rim = y == 7 + rise && (x.abs() == w || z.abs() == 26);
                let shell = y == rise || x.abs() == w || z.abs() == 26;
                let bench = y == 5 && matches!(z,-18..=-14|-2..=2|15..=19);
                let solid = shell || bench;
                let p = IVec3::new(x, y, z);
                let v = p.as_vec3() * E;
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
                    voxels.push(wood(p, color.map(|a| a * grain)));
                    mass += plank;
                    center += v * plank;
                }
                points.push((v, solid, rim));
            }
        }
    }
    // A seated load with its centre above the middle thwart.
    let load = 85.;
    let seat = Vec3::Y * 0.69;
    mass += load;
    let com = (center + seat * load) / mass;
    let moment = |r: Vec3| Vec3::splat(r.length_squared() + E * E / 6.) - r * r;
    let mut inertia = load * (moment(seat - com) + Vec3::new(0.08, 0.045, 0.06));
    let air_volume = (points.len() - voxels.len()) as f32 * E.powi(3);
    let samples = points
        .into_iter()
        .map(|(v, solid, rim)| {
            let arm = v - com;
            if solid {
                inertia += moment(arm) * plank;
            }
            Sample { arm, solid, rim }
        })
        .collect();
    (
        Hull {
            sections,
            air_volume,
            samples,
            mass,
            com,
            inertia,
        },
        voxels,
    )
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

pub(crate) struct Boat {
    hull: Hull,
    center: DVec3,
    rot: Quat,
    vel: Vec3,
    omega: Vec3,
    phase: f32,
    stroke: [f32; 2],
    flood: f32,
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
    initialized: bool,
}

impl Boat {
    pub fn new(broadside: bool) -> (Self, Vec<DetachedVoxelBody>) {
        let (hull, wood) = hull();
        // Oppose the principal swell, or turn the identical boat a quarter turn.
        let rot = Quat::from_rotation_y(24f32.atan2(-84.) + if broadside { TAU / 4. } else { 0. });
        (
            Self {
                hull,
                center: START,
                rot,
                vel: Vec3::ZERO,
                omega: Vec3::ZERO,
                phase: 0.,
                stroke: [0.; 2],
                flood: 0.,
                timeline: physics::Clock::default(),
                clock: 0.,
                elapsed: 0.,
                peak_roll: 0.,
                peak_pitch: 0.,
                peak_tilt: 0.,
                capsize: None,
                wake: [(START, Vec3::ZERO); 7],
                start_rot: rot,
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
        let dip = 0.09 + (0.17 + 0.32 * self.phase.sin()) * s.abs();
        (
            pin,
            Quat::from_rotation_y(-side * sweep) * Quat::from_rotation_z(-side * dip),
        )
    }
    pub fn position(&self) -> DVec3 {
        self.center
    }
    pub fn reset(&mut self) {
        *self = Self::new((self.start_rot * Vec3::Z).x.abs() > 0.5).0;
    }
    pub fn mask(&self, eye: DVec3) -> HullMask {
        if self.flood >= 1. {
            return HullMask::default();
        }
        let offset = (eye - self.poses()[0].0).as_vec3();
        let rows = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| {
            let d = (self.rot * axis) / E;
            d.extend(d.dot(offset)).to_array()
        });
        let mut sections = self.hull.sections;
        for word in sections.iter_mut().flatten() {
            *word |= ((self.flood * 7.).round() as u32) << 24;
        }
        HullMask { rows, sections }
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
        if !self.initialized {
            self.center.y = (level(field, START) + self.hull.com.y - 0.12) as f64;
            self.initialized = true;
        }
        self.wake.fill((self.center, Vec3::ZERO));
        let steps = self.timeline.steps(dt, physics::VEHICLE, &mut self.clock, 0.1);
        if steps == 0 { return; }
        // The ocean field is immutable across these substeps. Cache exact
        // native column samples once, including for overlapping hull layers.
        let origin = Cell::from_meters(self.center.to_array());
        let mut heights = [i16::MIN; 64 * 64];
        let mut sample = |p: DVec3| {
            let c = Cell::from_meters(p.to_array());
            let x = (c.x - origin.x + 32) as usize;
            let z = (c.z - origin.z + 32) as usize;
            if x >= 64 || z >= 64 {
                return level(field, p);
            }
            let h = &mut heights[x + 64 * z];
            if *h == i16::MIN {
                *h = field.delta(c.x, c.z, 1000) as i16;
            }
            *h as f32 * E
        };
        for _ in 0..steps {
            self.step(field, wind, drive, &mut sample);
        }
    }
    fn step(
        &mut self,
        field: &Field,
        wind: Vec3,
        drive: [f32; 2],
        sample: &mut impl FnMut(DVec3) -> f32,
    ) {
        let inv = self.rot.conjugate();
        let up = inv * Vec3::Y;
        let velocity = inv * self.vel;
        let mut force = -up * G * self.hull.mass;
        let mut torque = Vec3::ZERO;
        let mut volume = 0.;
        let mut first = Vec3::ZERO;
        let mut ingress = 0.;
        for s in &self.hull.samples {
            let p = self.center + (self.rot * s.arm).as_dvec3();
            let head = sample(p) - p.y as f32;
            if s.rim && head > 0. {
                ingress += E * head * (2. * G * head).sqrt() * 0.58;
            }
            let share = (head / E + 0.5).clamp(0., 1.) * if s.solid { 1. } else { 1. - self.flood };
            volume += share;
            first += s.arm * share;
        }
        // A submerged gunwale admits water. Only trapped air loses displacement.
        self.flood = (self.flood + DT * ingress / self.hull.air_volume).min(1.);
        if volume > 0. {
            let cb = first / volume;
            let displaced = volume * E.powi(3) * RHO;
            let slope = |a: Vec3| {
                let r = (self.rot * a).as_dvec3();
                (level(field, self.center + r) - level(field, self.center - r)) / (2. * a.length())
            };
            let pressure = up * G * displaced;
            let gradient = Vec3::new(slope(Vec3::X * 0.55), 0., slope(Vec3::Z * 1.25));
            let flow = velocity + self.omega.cross(cb);
            let drag = -flow
                * (Vec3::new(1.7, 2.3, 0.17) + flow.abs() * Vec3::new(1.8, 1.3, 0.13))
                * displaced;
            // Put the drag reaction on the leading wetted end. The
            // hydrostatic force itself must not drive a stationary wake.
            let lead = Vec3::new(flow.x * 0.48, 0., flow.z * 1.12);
            let lead = lead / flow.length().max(0.1);
            self.wake[0].0 = self.center + (self.rot * (cb + lead)).as_dvec3();
            self.wake[0].1 -= self.rot * drag * DT;
            // The wetted cross section sweeps mass at rho*A*speed.
            // Split the flow around the hull and let it converge astern.
            // Paired transverse impulses have zero net momentum.
            let speed = flow.z.abs().min(3.);
            let flux = displaced / 2.6 * speed;
            for (j, side) in [-1., 1.].into_iter().enumerate() {
                let impulse = self.rot * Vec3::X * (side * 0.5 * flux * speed * DT);
                for (k, end) in [1., -1.].into_iter().enumerate() {
                    let arm = Vec3::new(side * 0.43, cb.y, end * flow.z.signum() * 1.15);
                    let wake = &mut self.wake[3 + 2 * j + k];
                    wake.0 = self.center + (self.rot * arm).as_dvec3();
                    wake.1 += impulse * end;
                }
            }
            let water = pressure + drag - gradient * G * displaced * 0.5;
            force += water;
            torque += cb.cross(water);
            torque -= self.omega
                * Vec3::new(1.5, 1.2, 0.85)
                * self.hull.inertia
                * (displaced / self.hull.mass).min(2.);
        }
        let air = inv * (wind - self.vel);
        let gust = 0.5 * 1.225 * air * air.abs() * Vec3::new(1.05, 0.1, 0.38);
        force += gust;
        torque += (Vec3::Y * 0.61 - self.hull.com).cross(gust);
        // The same articulated oar transform drives the blade velocity and display.
        let previous = [self.blade(0), self.blade(1)];
        self.phase = (self.phase + DT * TAU * 0.59) % TAU;
        for i in 0..2 {
            let input = if self.capsize.is_some() { 0. } else { drive[i] };
            self.stroke[i] += (input - self.stroke[i]).clamp(-3. * DT, 3. * DT);
            let (pin, r) = self.blade(i);
            let tip = Vec3::X * if i == 0 { -21. * E } else { 21. * E };
            let arm = pin + r * tip;
            let p = self.center + (self.rot * arm).as_dvec3();
            let wet = ((level(field, p) - p.y as f32) / (3. * E) + 0.5).clamp(0., 1.);
            let speed = velocity + self.omega.cross(arm) + (r * tip - previous[i].1 * tip) / DT;
            let normal = r * Vec3::Z;
            let vn = speed.dot(normal);
            let thrust =
                -normal * (0.5 * RHO * 1.15 * 0.08 * wet * vn * vn.abs()).clamp(-200., 200.);
            self.wake[i + 1].0 = p;
            self.wake[i + 1].1 -= self.rot * thrust * DT;
            force += thrust;
            torque += arm.cross(thrust);
        }
        self.vel += self.rot * force * (DT / self.hull.mass);
        self.center += (self.vel * DT).as_dvec3();
        let inertia = self.hull.inertia;
        self.omega += (torque - self.omega.cross(inertia * self.omega)) * DT / inertia;
        self.rot = (self.rot * Quat::from_scaled_axis(self.omega * DT)).normalize();
        self.elapsed += DT;
        self.peak_roll = self.peak_roll.max(up.x.atan2(up.y).abs().to_degrees());
        self.peak_pitch = self
            .peak_pitch
            .max(up.z.clamp(-1., 1.).asin().abs().to_degrees());
        self.peak_tilt = self.peak_tilt.max(up.y.clamp(-1., 1.).acos().to_degrees());
        if up.y < 0. && self.capsize.is_none() {
            self.capsize = Some(self.elapsed);
        }
    }
    pub fn summary(&self) -> String {
        let distance = (self.center - START)
            .as_vec3()
            .dot(self.start_rot * Vec3::Z);
        format!("Rowboat: {:.2}s, {:.2}m along starting course, peak roll {:.1} deg, peak pitch {:.1} deg, flooded {:.1}%, capsize {}",self.elapsed,distance,self.peak_roll,self.peak_pitch,100.*self.flood,self.capsize.map_or_else(||"none".to_owned(),|t|format!("{t:.2}s")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocean::Ocean;
    use glam::Vec2;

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
