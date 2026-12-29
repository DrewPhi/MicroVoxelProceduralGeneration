//! A blueprint scoped to an expedition. Rehydration reads only the embedded
//! source, never a local path or an updated copy of the user's file.
use super::*;
use frontier_creatures::{
    blueprint::{Blueprint, Habitat as Biome, Wildlife, MAX_BYTES},
    checkpoint::take,
    flock::{self, Flock, School},
    swim::Swimmer,
    territory::Habitat,
};
use std::{io::Read, sync::Arc};

pub(super) struct Definition {
    pub text: String,
    pub model: Blueprint,
    pub spec: Wildlife,
}
impl Definition {
    pub fn parse(text: String) -> Result<Self, String> {
        let model = Blueprint::parse(&text)?;
        let spec = model
            .wildlife()
            .ok_or("Give this model a wildlife section before launching an expedition")?;
        Ok(Self { text, model, spec })
    }
    pub fn read(src: &mut &[u8]) -> crate::Result<Self> {
        let n: usize = take(src)?;
        if n > MAX_BYTES {
            return Err("oversize wildlife definition".into());
        }
        let (bytes, rest) = src
            .split_at_checked(n)
            .ok_or("truncated wildlife definition")?;
        let d = Self::parse(std::str::from_utf8(bytes)?.to_owned())?;
        *src = rest;
        Ok(d)
    }
    pub fn habitat(&self) -> Habitat {
        match self.spec.habitat {
            Biome::Air => Habitat::Flock,
            Biome::Water => Habitat::School,
            _ => Habitat::Herd,
        }
    }
    pub fn accepts(&self, soil: Material, green: bool) -> bool {
        match self.spec.habitat {
            Biome::Land => true,
            Biome::Grass => green,
            Biome::Snow => soil == Material::Snow,
            Biome::Sand => soil == Material::Sand,
            _ => false,
        }
    }
    pub fn flight(&self, seed: u64, at: DVec3, heading: f64) -> crate::Result<Flock> {
        if self.habitat() != Habitat::Flock {
            return Err("not a flight model".into());
        }
        let mut members = Vec::with_capacity(self.spec.group);
        for i in 0..self.spec.group {
            let p = flock::spawn(seed, i, at, heading, false);
            let rig = self
                .model
                .build(individual_seed(seed, i as u64), voxel_size())?;
            let mut b = Bird::from_rig(rig, p)?.facing(heading);
            b.push(
                (DVec3::new(heading.cos(), 0., -heading.sin()) * 3.4 + DVec3::Y * 0.8) * b.mass(),
            );
            members.push(b);
        }
        Ok(Flock::from_members(seed, members, at, heading))
    }
    pub fn school(
        &self,
        seed: u64,
        at: DVec3,
        heading: f64,
        spacing: f64,
    ) -> crate::Result<School> {
        if self.habitat() != Habitat::School {
            return Err("not a swimming model".into());
        }
        let mut members = Vec::with_capacity(self.spec.group);
        for i in 0..self.spec.group {
            let base = flock::spawn(seed, i, at, heading, true);
            let p = base + (base - at).with_y(0.) * (spacing - 1.);
            let rig = self
                .model
                .build(individual_seed(seed, i as u64), voxel_size())?;
            members.push(Swimmer::new(rig, p)?.facing(heading));
        }
        Ok(School::from_members(seed, members, at, heading))
    }
}

type Selection = Result<Option<Arc<Definition>>, String>;

pub(super) fn configured() -> Selection {
    static CONFIG: OnceLock<Selection> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            if !expedition_enabled() {
                return Ok(None);
            }
            let text = if let Some(path) = std::env::var_os("FRONTIER_WILDLIFE_FILE") {
                let path = std::path::Path::new(&path);
                if !path.is_file() {
                    return Err(format!("No wildlife definition at {}", path.display()));
                }
                let mut s = String::new();
                std::fs::File::open(path)
                    .map_err(|e| e.to_string())?
                    .take(MAX_BYTES as u64 + 1)
                    .read_to_string(&mut s)
                    .map_err(|e| e.to_string())?;
                s
            } else if std::env::var("FRONTIER_DESKTOP").as_deref() == Ok("1") {
                let Ok(s) = std::env::var("FRONTIER_DESKTOP_CREATURE") else {
                    return Ok(None);
                };
                s
            } else {
                return Ok(None);
            };
            Ok(Some(Arc::new(Definition::parse(text)?)))
        })
        .clone()
}

// Keep custom and stock worlds with the same geography in separate slots.
pub(crate) fn wildlife_slot() -> String {
    let Ok(Some(d)) = configured() else {
        return String::new();
    };
    let hash = d.text.bytes().fold(0xcbf29ce484222325u64, |h, c| {
        (h ^ u64::from(c)).wrapping_mul(0x100000001b3)
    });
    format!("-{hash:016x}")
}
