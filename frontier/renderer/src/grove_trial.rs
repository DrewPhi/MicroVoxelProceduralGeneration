//! Opt-in live stress scene. Only the cut is scripted. Support discovery,
//! publication, flight, damage, contact and rendering use the play session.
use super::*;
use frontier_world::module_flora;
#[derive(Default)]
pub(super) struct Trial {
    start: Option<Instant>,
    cut: Option<Instant>,
    last: usize,
}

impl Mining {
    pub(crate) fn grove_trial(&mut self, world: &mut World) {
        static ROOTS: std::sync::OnceLock<Option<Vec<(i64, i64)>>> = std::sync::OnceLock::new();
        let Some(roots) = ROOTS.get_or_init(|| {
            let value = std::env::var("FRONTIER_GROVE_TRIAL").ok()?;
            assert!(
                std::env::var_os("FRONTIER_WORLD_SAVE").is_none(),
                "grove trials require an unsaved world"
            );
            Some(
                value
                    .split(';')
                    .map(|pair| {
                        let (x, z) = pair.split_once(',').expect("expected root x,z");
                        (x.parse().unwrap(), z.parse().unwrap())
                    })
                    .collect(),
            )
        }) else {
            return;
        };
        let t = self.grove.start.get_or_insert_with(Instant::now).elapsed();
        if let Some(cut) = self.grove.cut {
            let seconds = cut.elapsed().as_secs_f64();
            let sample = (seconds * 10.) as usize;
            if sample > self.grove.last && sample <= 200 {
                self.grove.last = sample;
                let angles: Vec<_> = self
                    .detached
                    .iter()
                    .filter(|b| b.grids.cells.len() > 20000)
                    .map(|b| {
                        let (p, q) = b.world_pose();
                        (
                            (p.y * 100.).round() / 100.,
                            (q * Vec3::Y).y.clamp(-1., 1.).acos().to_degrees().round(),
                        )
                    })
                    .collect();
                eprintln!(
                    "grove t={seconds:.3} bodies={} large_y_deg={angles:?}",
                    self.detached.len()
                );
            }
            return;
        }
        if t.as_secs_f32() < 2. {
            return;
        }
        let terrain = world.fbm_terrain().unwrap();
        let mut cuts = Vec::new();
        for &(x, z) in roots {
            let (kind, r) = module_flora::nearby_plants(terrain, Cell { x, y: 0, z })
                .find(|(k, r)| module_flora::is_mature_tree(*k) && r.root.x == x && r.root.z == z)
                .expect("missing trial tree");
            cuts.extend(
                module_flora::templates()[kind]
                    .voxels
                    .iter()
                    .filter(|v| v.cell.y == 38 && v.material == Material::Wood)
                    .map(|v| r.world_cell(v.cell)),
            );
        }
        eprintln!("grove cut trees={} cells={}", roots.len(), cuts.len());
        self.grove.cut = Some(Instant::now());
        self.remove_terrain(world, cuts, Vec3::X);
    }
}
