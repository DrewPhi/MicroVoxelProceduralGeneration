//! Authored installations in reserved native cell regions. Continuous shaft
//! and hydraulic state drives a differential publication of occupied cells.
use super::{offset, Result};
use crate::rotor::{Rotor, RotorControl};
use frontier_physics::{
    air,
    liquid::Compartment,
    machine::{geared_speed, Guide, Pump, Vessel},
};
use frontier_world::{
    construction::Blueprint, dam::Dam, mechanics::density, voxel_size, Cell, EditCursor, Material,
    World,
};
use glam::DVec3;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    #[serde(default)]
    wind_m_s: [f32; 3],
    #[serde(default)]
    tanks: Vec<TankSpec>,
    #[serde(default)]
    shafts: Vec<ShaftSpec>,
    #[serde(default)]
    gears: Vec<GearSpec>,
    #[serde(default)]
    pumps: Vec<PumpSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TankSpec {
    id: String,
    at: [i64; 3],
    size: [i64; 3],
    water_m3: f64,
    slider: Option<Slider>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slider {
    size: [i64; 3],
    material: String,
    bottom_m: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShaftSpec {
    id: String,
    at: [i64; 3],
    radius: i64,
    material: String,
    #[serde(default)]
    speed_rad_s: f64,
    #[serde(default)]
    torque_nm: f64,
    #[serde(default)]
    power_w: f64,
    #[serde(default)]
    pitch: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GearSpec {
    driver: String,
    follower: String,
    ratio: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PumpSpec {
    shaft: String,
    from: String,
    to: String,
    litres_per_turn: f64,
}

#[derive(Clone)]
struct Region {
    id: String,
    min: Cell,
    size: [i64; 3],
    pixels: Vec<Material>,
}
impl Region {
    fn new(id: String, min: Cell, size: [i64; 3], budget: &mut usize) -> Result<Self> {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || size.iter().any(|&n| !(1..=256).contains(&n))
        {
            return Err("invalid mechanism name or extent".into());
        }
        let count = size.iter().product::<i64>() as usize;
        *budget = budget
            .checked_sub(count)
            .ok_or("mechanisms exceed project cell budget")?;
        Ok(Self {
            id,
            min,
            size,
            pixels: vec![Material::Air; count],
        })
    }
    fn index(&self, c: Cell) -> Option<usize> {
        let [x, y, z] = [c.x - self.min.x, c.y - self.min.y, c.z - self.min.z];
        let [w, h, d] = self.size;
        if (0..w).contains(&x) && (0..h).contains(&y) && (0..d).contains(&z) {
            Some(((y * d + z) * w + x) as usize)
        } else {
            None
        }
    }
    fn cell(&self, index: usize) -> Cell {
        let i = index as i64;
        let [w, _, d] = self.size;
        Cell {
            x: self.min.x + i % w,
            y: self.min.y + i / (w * d),
            z: self.min.z + i / w % d,
        }
    }
    fn draw(
        &mut self,
        edits: &mut Vec<(Cell, Material)>,
        dirty_layer: impl Fn(i64) -> bool,
        material: impl Fn(i64, i64, i64) -> Material,
    ) {
        let [w, h, d] = self.size;
        for y in 0..h {
            if !dirty_layer(y) {
                continue;
            }
            for z in 0..d {
                let row = ((y * d + z) * w) as usize;
                for x in 0..w {
                    let i = row + x as usize;
                    let next = material(x, y, z);
                    if self.pixels[i] != next {
                        self.pixels[i] = next;
                        edits.push((self.cell(i), next));
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
struct Tank {
    region: Region,
    vessel: Vessel,
    slider: ([i64; 3], Material),
    published: Option<(i64, i64)>,
}
impl Tank {
    fn draw(&mut self, edits: &mut Vec<(Cell, Material)>) {
        let layers = (self.vessel.depth() / voxel_size()).round() as i64;
        let bottom = self
            .vessel
            .guide
            .map_or(0, |g| (g.bottom / voxel_size()).round() as i64);
        if self.published == Some((layers, bottom)) {
            return;
        }
        let previous = self.published.replace((layers, bottom));
        let ([a, b, c], m) = self.slider;
        let [w, _, d] = self.region.size;
        let (x0, z0) = ((w - a) / 2, (d - c) / 2);
        let dirty = |y| {
            previous.is_none_or(|(wet, base)| {
                (y < wet) != (y < layers)
                    || (base..base + b).contains(&y) != (bottom..bottom + b).contains(&y)
            })
        };
        self.region.draw(edits, dirty, |x, y, z| {
            if (x0..x0 + a).contains(&x)
                && (bottom..bottom + b).contains(&y)
                && (z0..z0 + c).contains(&z)
            {
                m
            } else if y < layers {
                Material::Water
            } else {
                Material::Air
            }
        });
    }
}

#[derive(Clone)]
struct Shaft {
    region: Region,
    rotor: Rotor,
    material: Material,
    control: RotorControl,
    pitch: bool,
    published: Option<f64>,
}

// Four vanes on a Z axle. Air loads, inertia and display use the same stencil.
fn blade(x: i64, y: i64, z: i64, r: i64, pitch: bool) -> bool {
    if x.abs() <= 1 && y.abs() <= 1 {
        return z.abs() <= 1;
    }
    let (radial, tangent) = if x.abs() > y.abs() {
        (x.abs(), y * x.signum())
    } else {
        (y.abs(), -x * y.signum())
    };
    radial <= r && tangent.abs() <= 1 && z == if pitch { -tangent } else { 0 }
}

impl Shaft {
    fn draw(&mut self, edits: &mut Vec<(Cell, Material)>) {
        let angle = self.rotor.angle();
        if self.published == Some(angle) {
            return;
        }
        self.published = Some(angle);
        let (s, c) = angle.sin_cos();
        let half = self.region.size[0] / 2;
        let (mat, pitch) = (self.material, self.pitch);
        self.region.draw(
            edits,
            |_| true,
            |x, y, z| {
                let (a, b) = ((x - half) as f64, (y - half) as f64);
                let (u, v) = (
                    (a * c + b * s).round() as i64,
                    (b * c - a * s).round() as i64,
                );
                if blade(u, v, z - 1, half - 1, pitch) {
                    mat
                } else {
                    Material::Air
                }
            },
        );
    }
}

#[derive(Clone)]
pub(super) struct Machines {
    air: air::Sample,
    shafts: Vec<Shaft>,
    tanks: Vec<Tank>,
    gears: Vec<(usize, usize, f64)>,
    pumps: Vec<(usize, usize, usize, Pump)>,
    cursor: Option<EditCursor>,
    stopped: bool,
}

fn solid(name: &str) -> Result<Material> {
    Material::ALL
        .into_iter()
        .find(|m| m.is_blocking() && format!("{m:?}").eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("invalid mechanism material {name}"))
}

fn drive(speed: f64, torque: f64, power: f64) -> Result<RotorControl> {
    if !(-100.0..=100.).contains(&speed)
        || !(0.0..=1e5).contains(&torque)
        || !(0.0..=1e6).contains(&power)
    {
        return Err("shaft target or drive limit out of range".into());
    }
    Ok(RotorControl {
        motor_speed: speed,
        motor_torque: torque,
        motor_power: power,
        ..Default::default()
    })
}

fn wind_vector(value: [f32; 3]) -> Result<glam::Vec3> {
    let wind = glam::Vec3::from_array(value);
    if !wind.is_finite() || wind.length() > 150. {
        return Err("mechanism wind exceeds 150 m/s".into());
    }
    Ok(wind)
}

impl super::Session {
    fn active_machines(&mut self) -> Result<&mut Machines> {
        self.mechanisms
            .as_mut()
            .filter(|m| !m.stopped)
            .ok_or_else(|| "project has no active mechanisms".into())
    }
    /// Change motor controls at the next tick boundary. Momentum is preserved.
    pub fn set_drive(
        &mut self,
        shaft: &str,
        speed_rad_s: f64,
        torque_nm: f64,
        power_w: f64,
    ) -> Result<()> {
        let s = self
            .active_machines()?
            .shafts
            .iter_mut()
            .find(|s| s.region.id == shaft)
            .ok_or("unknown shaft")?;
        s.control = drive(speed_rad_s, torque_nm, power_w)?;
        Ok(())
    }
    /// Change the shared air velocity for project mechanisms only.
    pub fn set_mechanism_wind(&mut self, wind_m_s: [f32; 3]) -> Result<()> {
        self.active_machines()?.air.wind = wind_vector(wind_m_s)?;
        Ok(())
    }
}

impl Spec {
    pub(super) fn mount(
        self,
        origin: Cell,
        world: &mut World,
        dam: Option<&Dam>,
        budget: &mut usize,
    ) -> Result<Machines> {
        let edge = voxel_size();
        let wind = wind_vector(self.wind_m_s)?;
        if self.shafts.len() + self.tanks.len() > 64
            || self.shafts.is_empty() && self.tanks.is_empty()
            || self.gears.len() > 32
            || self.pumps.len() > 64
        {
            return Err("invalid wind or number of mechanisms".into());
        }
        let mut m = Machines {
            air: air::Sample {
                wind,
                density: air::density(origin.center_m()[1]),
            },
            shafts: vec![],
            tanks: vec![],
            gears: vec![],
            pumps: vec![],
            cursor: None,
            stopped: false,
        };
        let mut shafts = BTreeMap::new();
        let mut tanks = BTreeMap::new();
        for s in self.shafts {
            if !(3..=24).contains(&s.radius)
                || shafts.insert(s.id.clone(), m.shafts.len()).is_some()
            {
                return Err("invalid or duplicate shaft".into());
            }
            let mat = solid(&s.material)?;
            let center = offset(origin, s.at)?;
            let r = s.radius;
            let mut cells = vec![];
            for x in -r..=r {
                for y in -r..=r {
                    for z in -1..=1 {
                        if blade(x, y, z, r, s.pitch) {
                            cells.push((Cell { x, y, z }, mat));
                        }
                    }
                }
            }
            let bp = Blueprint::new(cells).map_err(|e| e.to_string())?;
            let rotor = Rotor::with_air_normals(&bp, DVec3::ZERO, DVec3::Z, |p, n| {
                // Slope of the three staggered cells across each vane. The
                // central hub and edge faces retain their native normals.
                if !s.pitch || n.z == 0. || p.x.abs().max(p.y.abs()) <= edge {
                    return n;
                }
                let tangent = if p.x.abs() > p.y.abs() {
                    DVec3::Y * p.x.signum()
                } else {
                    -DVec3::X * p.y.signum()
                };
                n + n.z * tangent
            })
            .map_err(|e| e.to_string())?;
            let region = Region::new(
                s.id,
                offset(center, [-r - 1, -r - 1, -1])?,
                [2 * r + 3, 2 * r + 3, 3],
                budget,
            )?;
            let control = drive(s.speed_rad_s, s.torque_nm, s.power_w)?;
            m.shafts.push(Shaft {
                region,
                rotor,
                material: mat,
                control,
                pitch: s.pitch,
                published: None,
            });
        }
        for t in self.tanks {
            if shafts.contains_key(&t.id) || tanks.insert(t.id.clone(), m.tanks.len()).is_some() {
                return Err("duplicate mechanism ID".into());
            }
            let min = offset(origin, t.at)?;
            let region = Region::new(t.id, min, t.size, budget)?;
            let [w, h, d] = t.size;
            let area = (w * d) as f64 * edge * edge;
            let height = h as f64 * edge;
            let mut slider = ([0; 3], Material::Air);
            let guide = if let Some(s) = t.slider {
                let [a, b, c] = s.size;
                let material = solid(&s.material)?;
                if !(1..=w).contains(&a)
                    || !(1..h).contains(&b)
                    || !(1..=d).contains(&c)
                    || a * c == w * d
                    || !(0.0..=(h - b) as f64 * edge).contains(&s.bottom_m)
                {
                    return Err("invalid tank guide".into());
                }
                slider = (s.size, material);
                let area = (a * c) as f64 * edge * edge;
                let height = b as f64 * edge;
                Some(Guide {
                    area,
                    height,
                    mass: density(material) * area * height,
                    bottom: s.bottom_m,
                    velocity: 0.,
                    idle: 0,
                })
            } else {
                None
            };
            let capacity = area * height - guide.map_or(0., |g| g.area * g.height);
            let liquid =
                Compartment::new(capacity, t.water_m3).ok_or("invalid reservoir volume")?;
            let vessel = Vessel {
                area,
                height,
                datum: min.y as f64 * edge,
                liquid,
                guide,
            };
            m.tanks.push(Tank {
                region,
                vessel,
                slider,
                published: None,
            });
        }
        let mut engaged = BTreeSet::new();
        for gear in self.gears {
            let a = *shafts.get(&gear.driver).ok_or("missing driver shaft")?;
            let b = *shafts.get(&gear.follower).ok_or("missing follower shaft")?;
            if !(0.01..=100.).contains(&gear.ratio.abs())
                || !engaged.insert(a)
                || !engaged.insert(b)
            {
                return Err("invalid gear ratio or shared gear shaft".into());
            }
            m.gears.push((a, b, gear.ratio));
        }
        let mut coupled = BTreeSet::new();
        for p in self.pumps {
            let a = *tanks.get(&p.from).ok_or("missing supply tank")?;
            let b = *tanks.get(&p.to).ok_or("missing receiving tank")?;
            let i = *shafts.get(&p.shaft).ok_or("missing pump shaft")?;
            let drive = m
                .gears
                .iter()
                .find(|&&(x, y, _)| x == i || y == i)
                .map_or(i, |g| g.0);
            if !coupled.insert(drive) {
                return Err("use one pump per coupled shaft pair".into());
            }
            if a == b || !(0.0001..=1e4).contains(&p.litres_per_turn) {
                return Err("invalid pump".into());
            }
            m.pumps.push((
                i,
                a,
                b,
                Pump {
                    density: density(Material::Water),
                    displacement: p.litres_per_turn * 0.001 / std::f64::consts::TAU,
                },
            ));
        }
        let mut used = BTreeSet::new();
        for r in m.regions() {
            for i in 0..r.pixels.len() {
                let c = r.cell(i);
                if !used.insert(c)
                    || dam.is_some_and(|d| d.simulation().contains(c))
                    || world.material(c) != Material::Air
                {
                    return Err(format!("{} needs an empty reserved volume at {c:?}", r.id));
                }
            }
        }
        m.publish(world);
        Ok(m)
    }
}

impl Machines {
    fn regions(&self) -> impl Iterator<Item = &Region> {
        self.shafts
            .iter()
            .map(|s| &s.region)
            .chain(self.tanks.iter().map(|t| &t.region))
    }
    pub(super) fn owns_water(&self) -> bool {
        !self.stopped && !self.tanks.is_empty()
    }

    pub(super) fn reserved(&self, c: Cell) -> bool {
        !self.stopped && self.regions().any(|r| r.index(c).is_some())
    }
    pub(super) fn conflict(&self, world: &World) -> bool {
        if self.stopped {
            return false;
        }
        if let Some(changes) = self
            .cursor
            .as_ref()
            .and_then(|cursor| world.edit_candidates(cursor))
        {
            changes.into_iter().any(|c| {
                self.regions()
                    .any(|r| r.index(c).is_some_and(|i| r.pixels[i] != world.material(c)))
            })
        } else {
            self.regions().any(|r| {
                r.pixels
                    .iter()
                    .enumerate()
                    .any(|(i, &m)| world.material(r.cell(i)) != m)
            })
        }
    }
    fn draw(&mut self) -> Vec<(Cell, Material)> {
        let mut edits = vec![];
        for shaft in &mut self.shafts {
            shaft.draw(&mut edits);
        }
        for tank in &mut self.tanks {
            tank.draw(&mut edits);
        }
        edits
    }
    fn publish(&mut self, world: &mut World) {
        let edits = self.draw();
        if !edits.is_empty() {
            world.set_batch(edits);
        }
        self.cursor = Some(world.edit_cursor());
    }

    pub(super) fn step(&mut self, world: &mut World) -> Result<bool> {
        if self.stopped {
            return Ok(false);
        }
        if self.conflict(world) {
            // A player has modified a reserved volume. Relinquish the rig
            // rather than recreating mined cells or deleting replacements.
            self.stopped = true;
            return Ok(true);
        }
        let dt = 1. / 60.;
        let mut angle = [0.; 64];
        let mut speed = [0.; 64];
        let mut inertia = [0.; 64];
        for (i, s) in self.shafts.iter_mut().enumerate() {
            angle[i] = s.rotor.angle();
            inertia[i] = s.rotor.inertia();
            speed[i] = s
                .rotor
                .step(dt, s.control, |_| Some(self.air))
                .map_err(|e| e.to_string())?
                .speed;
        }
        for &(a, b, ratio) in &self.gears {
            let w = geared_speed((inertia[a], speed[a]), (inertia[b], speed[b]), ratio);
            speed[a] = w;
            speed[b] = w * ratio;
            inertia[a] += inertia[b] * ratio * ratio;
            inertia[b] = inertia[a] / (ratio * ratio);
        }
        for &(i, from, to, pump) in &self.pumps {
            let (left, right) = self.tanks.split_at_mut(from.max(to));
            let (a, b) = if from < to {
                (&mut left[from], &mut right[0])
            } else {
                (&mut right[0], &mut left[to])
            };
            let (remaining, _) = pump.drive(&mut a.vessel, &mut b.vessel, inertia[i], speed[i], dt);
            if speed[i] != remaining {
                speed[i] = remaining;
                for &(x, y, ratio) in &self.gears {
                    if x == i {
                        speed[y] = remaining * ratio;
                    }
                    if y == i {
                        speed[x] = remaining / ratio;
                    }
                }
            }
        }
        for (i, s) in self.shafts.iter_mut().enumerate() {
            s.rotor
                .restore(angle[i] + speed[i] * dt, speed[i])
                .map_err(|e| e.to_string())?;
        }
        for tank in &mut self.tanks {
            tank.vessel.step(dt, density(Material::Water));
        }
        self.publish(world);
        Ok(false)
    }

    pub(super) fn describe(&self) -> Value {
        let shafts=self.shafts.iter().map(|s|json!({
            "id":s.region.id,"angle_rad":s.rotor.angle(),"speed_rad_s":s.rotor.speed(),"inertia_kg_m2":s.rotor.inertia(),
            "drive":{"speed_rad_s":s.control.motor_speed,"torque_nm":s.control.motor_torque,"power_w":s.control.motor_power}
        })).collect::<Vec<_>>();
        let tanks=self.tanks.iter().map(|t|{
            let v=t.vessel;
            let slider=v.guide.map(|g|json!({"mass_kg":g.mass,"bottom_m":g.bottom,"speed_m_s":g.velocity,"sleeping":g.idle==60}));
            json!({"id":t.region.id,"water_m3":v.liquid.water(),"depth_m":v.depth(),"slider":slider})
        }).collect::<Vec<_>>();
        json!({"wind_m_s":self.air.wind.to_array(),"stopped":self.stopped,"shafts":shafts,"tanks":tanks})
    }

    pub(super) fn save(&self, out: &mut Vec<u8>) {
        // Old projects without machinery keep their exact checkpoint bytes.
        // An explicit marker distinguishes rigs saved before mutable controls.
        out.push(2);
        for v in self.air.wind.to_array() {
            out.extend(f64::from(v).to_le_bytes());
        }
        for s in &self.shafts {
            for x in [
                s.control.motor_speed,
                s.control.motor_torque,
                s.control.motor_power,
            ] {
                out.extend(x.to_le_bytes());
            }
        }
        out.push(self.stopped as u8);
        for s in &self.shafts {
            out.extend(s.rotor.angle().to_le_bytes());
            out.extend(s.rotor.speed().to_le_bytes());
        }
        for t in &self.tanks {
            out.extend(t.vessel.liquid.water().to_le_bytes());
            if let Some(g) = t.vessel.guide {
                out.extend(g.bottom.to_le_bytes());
                out.extend(g.velocity.to_le_bytes());
                out.push(g.idle);
            }
        }
    }
    pub(super) fn restore(&mut self, input: &mut &[u8], world: &World) -> Result<()> {
        fn scalar(input: &mut &[u8]) -> Result<f64> {
            let v = f64::from_le_bytes(super::checkpoint::take(input, 8)?.try_into().unwrap());
            if !v.is_finite() {
                return Err("non-finite mechanism state".into());
            }
            Ok(v)
        }
        if input.first() == Some(&2) {
            super::checkpoint::take(input, 1)?;
            self.air.wind = wind_vector([
                scalar(input)? as f32,
                scalar(input)? as f32,
                scalar(input)? as f32,
            ])?;
            for s in &mut self.shafts {
                s.control = drive(scalar(input)?, scalar(input)?, scalar(input)?)?;
            }
        }
        self.stopped = match super::checkpoint::take(input, 1)?[0] {
            0 => false,
            1 => true,
            _ => return Err("invalid mechanism status".into()),
        };
        for s in &mut self.shafts {
            let angle = scalar(input)?;
            let speed = scalar(input)?;
            if !(0.0..std::f64::consts::TAU).contains(&angle) || speed.abs() > 1e6 {
                return Err("invalid shaft state".into());
            }
            s.rotor.restore(angle, speed).map_err(|e| e.to_string())?;
        }
        let total = |tanks: &[Tank]| tanks.iter().map(|t| t.vessel.liquid.water()).sum::<f64>();
        let original = total(&self.tanks);
        for t in &mut self.tanks {
            let v = &mut t.vessel;
            v.liquid = Compartment::new(v.capacity(), scalar(input)?)
                .ok_or("invalid saved tank volume")?;
            if let Some(g) = &mut v.guide {
                g.bottom = scalar(input)?;
                g.velocity = scalar(input)?;
                g.idle = super::checkpoint::take(input, 1)?[0];
                if !(0.0..=v.height - g.height).contains(&g.bottom)
                    || g.velocity.abs() > 1e4
                    || g.idle > 60
                    || g.idle == 60 && g.velocity != 0.
                {
                    return Err("invalid guide state".into());
                }
            }
        }
        if (total(&self.tanks) - original).abs() > 1e-9 * original.max(1.) {
            return Err("saved tank balance differs".into());
        }
        self.draw();
        self.cursor = None;
        if self.conflict(world) {
            return Err("mechanisms disagree with world".into());
        }
        self.cursor = Some(world.edit_cursor());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    #[test]
    fn pitched_vanes_convert_axial_wind_to_torque() {
        let mut world = World::empty(1);
        let spec: Spec = serde_json::from_value(json!({
            "wind_m_s":[0,0,12],
            "shafts":[{"id":"fan","at":[0,0,0],"radius":6,"material":"wood","pitch":true}]
        }))
        .unwrap();
        let mut budget = 4096;
        let mut machines = spec
            .mount(Cell::default(), &mut world, None, &mut budget)
            .unwrap();
        machines.step(&mut world).unwrap();
        assert!(machines.shafts[0].rotor.speed() > 1e-4);
    }

    #[test]
    fn pumped_lift_conserves_water_resumes_and_yields_to_player_edits() {
        let fresh = || {
            let p =
                Project::read(include_bytes!("../../examples/mechanical.json").as_slice()).unwrap();
            let mut w = World::empty(p.seed);
            let s = p.mount(&mut w).unwrap();
            (s, w)
        };
        let (mut session, mut world) = fresh();
        for _ in 0..120 {
            session.step(&mut world).unwrap();
        }
        let state = session.describe();
        let m = &state["mechanisms"];
        assert_eq!(m["stopped"], false);
        let tanks = &m["tanks"];
        let water = |i: usize| tanks[i]["water_m3"].as_f64().unwrap();
        assert!((water(0) + water(1) - 1.95).abs() < 1e-10 && water(1) > 0.4);
        assert!(tanks[1]["slider"]["bottom_m"].as_f64().unwrap() > 0.);
        let shaft = |i: usize| m["shafts"][i]["speed_rad_s"].as_f64().unwrap();
        assert!(shaft(0) > 0. && (shaft(0) * 1.5 + shaft(1)).abs() < 1e-10);
        session.set_drive("impeller", -1., 350., 1000.).unwrap();
        session.set_mechanism_wind([0., 0., 35.]).unwrap();
        let bytes = session.checkpoint_for_world(&world).unwrap();
        let (mut restored, _) = fresh();
        let mut replay = world.clone();
        restored.restore(&bytes, &replay).unwrap();
        for _ in 0..15 {
            session.step(&mut world).unwrap();
            restored.step(&mut replay).unwrap();
        }
        assert_eq!(session.checkpoint(), restored.checkpoint());
        assert!(world.changed_override_cells(&replay).is_empty());
        let c = Cell {
            x: 12,
            y: 34,
            z: 15,
        };
        assert!(session.reserved_mechanism(c));
        world.set(c, Material::Stone);
        assert!(session.checkpoint_for_world(&world).is_err());
        assert_eq!(session.step(&mut world).unwrap().events.len(), 1);
        assert!(!session.reserved_mechanism(c));
        assert_eq!(world.material(c), Material::Stone);
    }
}
