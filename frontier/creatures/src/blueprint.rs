//! Data-only creature definitions. Distances are in model cells except
//! swing_seconds, which is in seconds. No paths, expressions or callbacks
//! inside the file. Parsing and generation are bounded independently.
use super::{
    anatomy::{mix, Paint, S},
    Block, Chain, ChainMotion, Limb, Morphology, Part, Rig, V,
};
use serde::Deserialize;
use std::collections::BTreeMap;

pub const MAX_BYTES: usize = 16 * 1024;
pub const BEETLE: &str = include_str!("../examples/beetle.json");
pub const ADDER: &str = include_str!("../examples/adder.json");
pub const NEWT: &str = include_str!("../examples/newt.json");
pub const KINGFISHER: &str = include_str!("../examples/kingfisher.json");
pub const TROUT: &str = include_str!("../examples/trout.json");

mod wildlife;
pub use wildlife::{Den, Diet, Habitat, Wildlife};

/// Selects a physical controller, independently of the model's name or colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Controller {
    #[default]
    Walk,
    Fly,
    Swim,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blueprint {
    version: u8,
    #[serde(default)]
    wildlife: Option<Wildlife>,
    #[serde(default)]
    controller: Controller,
    name: String,
    density: f64,
    clearance: f64,
    stride: f64,
    lift: f64,
    swing_seconds: f64,
    palette: BTreeMap<String, [String; 2]>,
    body: Vec<Shape>,
    legs: Vec<Leg>,
    #[serde(default)]
    chains: Vec<Appendage>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shape {
    center: [i16; 3],
    radii: [f64; 3],
    paint: String,
    #[serde(default)]
    growth: [f64; 3],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Leg {
    socket: [f64; 3],
    pole: [f64; 3],
    foot: [f64; 2],
    lengths: [u8; 2],
    group: u8,
    paint: [String; 3],
    #[serde(default)]
    density: Option<[f64; 3]>,
    #[serde(default)]
    upper: Vec<Shape>,
    #[serde(default)]
    lower: Vec<Shape>,
    #[serde(default)]
    boot: Vec<Shape>,
    #[serde(default)]
    pair: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Appendage {
    motion: Motion,
    socket: [f64; 3],
    stiffness: f64,
    links: Vec<Link>,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Motion {
    Look,
    Follow,
    Swing,
    Spine,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    offset: [f64; 3],
    #[serde(default)]
    density: Option<f64>,
    shapes: Vec<Shape>,
}
fn tint(s: &str) -> Result<u32, String> {
    let rgb = s
        .strip_prefix('#')
        .filter(|x| x.len() == 6 && x.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| format!("expected #RRGGBB, got {s}"))?;
    u32::from_str_radix(rgb, 16).map_err(|e| e.to_string())
}
struct Model<'a> {
    blueprint: &'a Blueprint,
    seed: u32,
    traits: Morphology,
    pitch: f64,
    budget: usize,
}
impl Model<'_> {
    fn color(&self, key: &str) -> Result<u32, String> {
        let [a, b] = self
            .blueprint
            .palette
            .get(key)
            .ok_or_else(|| format!("missing pigment {key}"))?;
        Ok(mix(tint(a)?, tint(b)?, self.traits.pigment))
    }
    fn part(&mut self, shapes: &[Shape], name: &str) -> Result<Part, String> {
        if shapes.is_empty() {
            return Err(format!("empty {name}"));
        }
        self.paint(shapes, name, Paint::default())
    }
    fn paint(&mut self, shapes: &[Shape], name: &str, mut paint: Paint) -> Result<Part, String> {
        for sh in shapes {
            let color = self.color(&sh.paint)?;
            let [cx, cy, cz] = sh.center.map(i32::from);
            if sh.center.iter().any(|x| x.unsigned_abs() > 48)
                || sh.growth.iter().any(|x| x.abs() > 4.)
                || sh
                    .radii
                    .iter()
                    .zip(sh.growth)
                    .any(|(r, g)| r - g.abs() * 0.5 < 0.25 || r + g.abs() * 0.5 > 12.)
            {
                return Err("shape outside supported cell dimensions".into());
            }
            let r = V::from_array(sh.radii) + V::from_array(sh.growth) * (self.traits.bulk - 0.5);
            let [rx, ry, rz] = r.floor().as_ivec3().to_array();
            let volume = ((2 * rx + 1) * (2 * ry + 1) * (2 * rz + 1)) as usize;
            self.budget = self
                .budget
                .checked_sub(volume)
                .ok_or("model generation budget exceeded")?;
            for x in -rx..=rx {
                for y in -ry..=ry {
                    for z in -rz..=rz {
                        if (V::new(x as f64, y as f64, z as f64) / r).length_squared() <= 1. {
                            paint.put(cx + x, cy + y, cz + z, color);
                        }
                    }
                }
            }
        }
        let mut p = paint.finish(name, self.seed, self.blueprint.density);
        for c in &mut p.cells {
            c.center *= self.pitch / S;
        }
        Ok(p)
    }
    fn rod(&self, name: &str, n: u8, paint: &str, foot: bool) -> Result<Part, String> {
        let rgb = self.color(paint)?;
        let tip = if foot { 0. } else { 0.5 };
        let cells = (0..n)
            .map(|i| Block {
                center: -V::Y * (f64::from(i) + tip) * self.pitch,
                rgb,
            })
            .collect();
        Ok(Part {
            name: name.into(),
            density: self.blueprint.density,
            cells,
        })
    }
    fn segment(&mut self, leg: &Leg, i: usize, mirror: V) -> Result<Part, String> {
        let (name, length, shapes) = [
            ("Upper leg", leg.lengths[0], &leg.upper),
            ("Lower leg", leg.lengths[1], &leg.lower),
            ("Foot", 1, &leg.boot),
        ][i];
        let mut part = if shapes.is_empty() {
            self.rod(name, length, &leg.paint[i], i == 2)?
        } else {
            // Seed the same paint map with the central rod. Crossing
            // ellipsoids recolour it and never introduce duplicate mass.
            let mut paint = Paint::default();
            let color = self.color(&leg.paint[i])?;
            for h in 0..i32::from(length) {
                paint.put(0, -h, 0, color);
            }
            let mut part = self.paint(shapes, name, paint)?;
            for b in &mut part.cells {
                b.center *= mirror;
                if i == 2 {
                    if b.center.y < 0. {
                        return Err("boot cells must be on or above the sole".into());
                    }
                } else {
                    b.center.y -= self.pitch * 0.5;
                }
            }
            part
        };
        if let Some(density) = leg.density {
            part.density = density[i];
        }
        Ok(part)
    }
}

impl Blueprint {
    /// Parse a user-supplied blueprint. All physical and geometric checks
    /// run again via build() for each concrete seeded individual.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("creature file exceeds 16 KiB".into());
        }
        let b: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if let Some(w) = b.wildlife {
            w.validate(b.controller)?;
        }
        if b.version != 1
            || b.name.trim().is_empty()
            || b.name.len() > 48
            || b.name.chars().any(char::is_control)
        {
            return Err("expected version 1 and a short printable name".into());
        }
        let min_density = if b.controller == Controller::Fly {
            1.
        } else {
            25.
        };
        let spines = b
            .chains
            .iter()
            .filter(|c| matches!(c.motion, Motion::Spine))
            .count();
        let crawler = b.legs.is_empty() && spines == 1 && b.chains.len() == 1;
        if crawler && b.wildlife.is_some_and(|w| w.den != Den::None) {
            return Err(
                "A shelter needs limbs to brace and carry or dig. Use no den for a crawler.".into(),
            );
        }
        if spines > 1 || (spines != 0 && b.controller != Controller::Walk) {
            return Err("only walkers support one articulated spine".into());
        }
        let min_clearance = if crawler { 0.5 } else { 1. };
        if !(min_density..=3000.).contains(&b.density)
            || !(min_clearance..=32.).contains(&b.clearance)
            || !(0.25..=20.).contains(&b.stride)
            || !(0.25..=12.).contains(&b.lift)
            || !(0.04..=2.).contains(&b.swing_seconds)
        {
            return Err("invalid density or gait".into());
        }
        let legs = b
            .legs
            .iter()
            .map(|l| if l.pair { 2 } else { 1 })
            .sum::<usize>();
        let lengths = || b.chains.iter().map(|c| c.links.len());
        match b.controller {
            Controller::Walk
                if (!crawler && !(2..=12).contains(&legs))
                    || (crawler && b.chains[0].links.len() < 5)
                    || lengths().sum::<usize>() > 24 =>
            {
                return Err("use 2 to 12 legs, or a 5+ segment spine without legs, and at most 24 total links".into());
            }
            Controller::Fly if legs != 2 || lengths().ne([1, 1, 2, 2]) => {
                return Err("flight needs two legs, a head, a tail and two two-link wings".into());
            }
            Controller::Swim if legs != 0 || lengths().ne([3, 1, 1]) => {
                return Err("swimming needs a three-link tail and two fins, without legs".into());
            }
            _ => {}
        }
        for [a, z] in b.palette.values() {
            tint(a)?;
            tint(z)?;
        }
        for l in &b.legs {
            if l.density
                .is_some_and(|d| d.iter().any(|v| !(1.0..=3000.).contains(v)))
            {
                return Err("invalid upper, lower or foot density".into());
            }
            if !l.boot.is_empty() && (b.controller != Controller::Walk || legs != 2) {
                return Err("multi-cell boots need a two-legged walker".into());
            }
            if l.lengths.iter().any(|n| !(1..=24).contains(n))
                || l.group > 15
                || l.socket
                    .iter()
                    .chain(&l.foot)
                    .chain(&l.pole)
                    .any(|v| v.abs() > 48.)
            {
                return Err("invalid limb dimensions or group".into());
            }
        }
        for chain in &b.chains {
            if !(0.0..=100.).contains(&chain.stiffness)
                || chain.links.is_empty()
                || chain
                    .links
                    .iter()
                    .any(|l| l.density.is_some_and(|d| !(1.0..=3000.).contains(&d)))
                || chain
                    .socket
                    .iter()
                    .chain(chain.links.iter().flat_map(|l| l.offset.iter()))
                    .any(|v| v.abs() > 48.)
            {
                return Err("invalid chain dimensions".into());
            }
        }
        Ok(b)
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn controller(&self) -> Controller {
        self.controller
    }
    pub fn wildlife(&self) -> Option<Wildlife> {
        self.wildlife
    }
    pub(super) fn generate(&self, seed: u32, pitch: f64) -> Result<Rig, String> {
        if !(0.002..=0.5).contains(&pitch) {
            return Err("invalid model cell size".into());
        }
        let traits = Morphology::from_seed(seed);
        let mut model = Model {
            blueprint: self,
            seed,
            traits,
            pitch,
            budget: 8192,
        };
        let trunk = model.part(&self.body, self.name())?;
        let mut limbs = vec![];
        for leg in &self.legs {
            for sign in 0..if leg.pair { 2 } else { 1 } {
                let mirror = V::new(1., 1., if sign == 0 { 1. } else { -1. });
                limbs.push(Limb {
                    socket: V::from_array(leg.socket) * mirror * pitch,
                    reach: leg.lengths.map(|n| f64::from(n) * pitch),
                    pole: V::from_array(leg.pole) * mirror,
                    rest: V::new(leg.foot[0], 0.5 - self.clearance, leg.foot[1]) * mirror * pitch,
                    flexion: [0., 157_f64.to_radians()],
                    group: leg.group as usize ^ sign,
                    force_limit: 0.,
                    pieces: [
                        model.segment(leg, 0, mirror)?,
                        model.segment(leg, 1, mirror)?,
                        model.segment(leg, 2, mirror)?,
                    ],
                });
            }
        }
        let mut chains = vec![];
        for a in &self.chains {
            let mut links = vec![];
            for link in &a.links {
                let mut part = model.part(&link.shapes, "Link")?;
                if let Some(density) = link.density {
                    part.density = density;
                }
                links.push((part, V::from_array(link.offset) * pitch));
            }
            chains.push(Chain {
                socket: V::from_array(a.socket) * pitch,
                links,
                stiffness: a.stiffness,
                motion: match a.motion {
                    Motion::Look => ChainMotion::Gaze,
                    Motion::Follow => ChainMotion::Follow,
                    Motion::Swing => ChainMotion::ArmSwing,
                    Motion::Spine => ChainMotion::Spine,
                },
            });
        }
        let mut rig = Rig {
            trunk,
            limbs,
            chains,
            pitch,
            clearance: self.clearance * pitch,
            stride: self.stride * pitch,
            lift: self.lift * pitch,
            swing_seconds: self.swing_seconds,
        };
        if rig.parts().map(|p| p.cells.len()).sum::<usize>() > 2048 {
            return Err("too many occupied model cells".into());
        }
        if !rig.limbs.is_empty() {
            let load = rig.parts().map(|p| p.mass(pitch)).sum::<f64>()
                * (frontier_physics::GRAVITY as f64)
                / rig.limbs.len() as f64;
            for leg in &mut rig.limbs {
                leg.force_limit = load * 4.;
            }
            rig = traits.condition(rig);
        }
        rig.validate()?;
        Ok(rig)
    }
    pub fn build(&self, seed: u32, pitch: f64) -> Result<Rig, String> {
        let rig = self.generate(seed, pitch)?;
        // Also verify the assumptions made by the selected motor model.
        match self.controller {
            Controller::Fly => {
                crate::conure::Bird::from_blueprint(rig.clone(), V::ZERO)?;
            }
            Controller::Swim => {
                crate::swim::Swimmer::from_blueprint(rig.clone(), V::ZERO)?;
            }
            Controller::Walk => {}
        }
        Ok(rig)
    }
}

#[cfg(test)]
mod fin_tests;
#[cfg(test)]
mod wing_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Animal, Cell, Drive, Material, Terrain, VoxelGrid};
    struct Floor;
    impl Terrain for Floor {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 {
                Material::Stone
            } else {
                Material::Air
            }
        }
    }
    #[test]
    fn beetle_walks_and_varies_without_species_code() {
        let blueprint = Blueprint::parse(BEETLE).unwrap();
        let mut counts = std::collections::BTreeSet::new();
        for seed in 0..32 {
            let r = blueprint.build(seed, S).unwrap();
            assert_eq!(r.limbs.len(), 6);
            counts.insert(r.trunk.cells.len());
            let a = blueprint.build(seed, S).unwrap();
            assert!(r.parts().zip(a.parts()).all(|(p, q)| p
                .cells
                .iter()
                .map(|c| (c.center, c.rgb))
                .eq(q.cells.iter().map(|c| (c.center, c.rgb)))));
            if ![0, 1, 2, 3, 4, 5].contains(&seed) {
                continue;
            }
            let h = r.clearance;
            let mut a = Animal::new(r, V::Y * h).unwrap();
            for _ in 0..960 {
                a.step(
                    &Floor,
                    Drive {
                        velocity: V::X * 0.5,
                        ..Drive::default()
                    },
                );
            }
            let at = a.body().at;
            assert!(
                at.x > 1.2 && at.z.abs() < 0.6 && at.y > h * 0.68,
                "seed {seed} at {at:?}"
            );
            assert!(a.feet().iter().all(|f| f.landings > 4));
        }
        assert!(counts.len() > 3);
    }
    #[test]
    fn shaped_legs_mirror_local_geometry_and_count_each_sole_cell_once() {
        let text = r##"{
            "version":1, "name":"Boot test", "density":420,
            "clearance":5.9, "stride":2.5, "lift":1.45, "swing_seconds":0.17,
            "palette":{"brown":["#67421e","#995542"]},
            "body":[{"center":[0,1,0],"radii":[1.8,3.1,2.4],"paint":"brown"}],
            "legs":[{"pair":true,"socket":[0,0,1.6],"foot":[0,1.65],
                "pole":[1,0,0],"lengths":[3,3],"group":0,"paint":["brown","brown","brown"],
                "density":[430,850,1250],
                "upper":[{"center":[0,-1,1],"radii":[0.5,0.5,0.5],"paint":"brown"}],
                "boot":[{"center":[0,0,0],"radii":[1.5,0.5,0.5],"paint":"brown"}]}]
        }"##;
        let rig = Blueprint::parse(text).unwrap().build(7, S).unwrap();
        for (side, l) in [1., -1.].into_iter().zip(&rig.limbs) {
            let [upper, lower, boot] = &l.pieces;
            assert_eq!(upper.cells.len(), 4);
            assert!(upper
                .cells
                .iter()
                .any(|c| c.center == V::new(0., -1.5, side) * S));
            assert_eq!(lower.density, 850.);
            assert_eq!(boot.mass(S), 3. * 1250. * S.powi(3));
        }
        for invalid in [
            text.replace("430,850,1250", "430,0,1250"),
            text.replace("430,850,1250", "430,850"),
            text.replace("[1.5,0.5,0.5]", "[1.5,1.5,0.5]"),
        ] {
            assert!(Blueprint::parse(&invalid)
                .and_then(|b| b.build(7, S))
                .is_err());
        }
    }
    #[test]
    fn refuses_invalid_and_excessive_models() {
        for invalid in [
            BEETLE.replace("275", "0"),
            BEETLE.replace("1.65", "-1.0"),
            BEETLE.replace("\"group\":1", "\"group\":50"),
            BEETLE.replace("4.1,2.0,2.6", "4.1,2.0,2000"),
            BEETLE.replace("#136f8a", "red"),
            BEETLE.replace("\"paint\":\"edge\"", "\"paint\":\"missing\""),
            BEETLE.replace("swing_seconds", "swing_sec"),
            BEETLE.replace("6,6", "21,21"),
            BEETLE.replace("4.1,2.0,2.6", "11,11,11"),
            " ".repeat(MAX_BYTES + 1),
        ] {
            assert!(Blueprint::parse(&invalid)
                .and_then(|b| b.build(68, S))
                .is_err());
        }
    }
}
