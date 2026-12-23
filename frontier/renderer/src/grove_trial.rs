//! Opt-in live stress scene. Script cuts and optional walking inputs. Support discovery,
//! publication, flight, damage, contact and rendering use the play session.
use super::*;
use frontier_world::module_flora;
#[derive(Default)]
pub(super) struct Trial {
    start: Option<Instant>,
    cut: Option<Instant>,
    last: usize,
    initial_yaw: Option<f32>,
    recuts: usize,
    highland_cut: Option<Vec<Cell>>,
    moving: HashSet<u64>,
    motion_roots: HashSet<(i64, i64)>,
}

impl Mining {
    pub(crate) fn grove_motion() -> bool {
        static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ACTIVE.get_or_init(|| {
            std::env::var_os("FRONTIER_GROVE_TRIAL").is_some()
                && std::env::var("FRONTIER_GROVE_MOTION").is_ok_and(|v| v == "1")
                && std::env::var_os("FRONTIER_WORLD_SAVE").is_none()
        })
    }

    /// A short lateral out-and-back with a slow approach. Feed velocity to
    /// the ordinary swept walker. Camera yaw tracks the trees during the turn.
    pub(crate) fn grove_walk(&mut self, camera: &mut Camera) -> Option<Vec3> {
        if !Self::grove_motion() {
            return None;
        }
        let t = self
            .grove
            .start
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_secs_f32();
        let yaw = *self.grove.initial_yaw.get_or_insert(camera.yaw);
        let forward = Vec3::new(yaw.sin(), 0., yaw.cos());
        let right = forward.cross(Vec3::Y);
        let phase = t * std::f32::consts::TAU / 8.;
        camera.yaw = yaw + 0.14 * phase.sin();
        Some(right * (1.8 * phase.cos()) + forward * (0.55 * (phase * 0.5).cos()))
    }

    pub(crate) fn grove_trial(&mut self, world: &mut World) {
        if world.is_highlands() {
            static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if !*ENABLED
                .get_or_init(|| std::env::var("FRONTIER_HIGHLANDS_GROVE").as_deref() == Ok("1"))
                || world.seed() != 19
                || std::env::var_os("FRONTIER_WORLD_SAVE").is_some()
            {
                return;
            }
            if let Some(cut) = self.grove.cut {
                let tick = (cut.elapsed().as_secs_f64() * 5.) as usize;
                if tick > self.grove.last {
                    self.grove.last = tick;
                    let tilt: Vec<_> = self
                        .detached
                        .iter()
                        .filter(|b| b.grids.cells.len() > 500)
                        .map(|b| {
                            (
                                b.id,
                                ((b.world_pose().1 * Vec3::Y)
                                    .y
                                    .clamp(-1., 1.)
                                    .acos()
                                    .to_degrees()
                                    * 10.)
                                    .round() as i32,
                                b.sleeping(),
                            )
                        })
                        .collect();
                    eprintln!(
                        "Highlands grove t={:.3} bodies={} tilt_tenths={tilt:?}",
                        cut.elapsed().as_secs_f64(),
                        self.detached.len()
                    );
                }
                return;
            }
            if self.grove.highland_cut.is_none() {
                let trunks = crate::highlands::forest_slices(world);
                eprintln!("Highlands grove trunks={}", trunks.len());
                self.grove.highland_cut = Some(trunks.concat());
                self.grove.start = Some(Instant::now());
            }
            if self.grove.start.unwrap().elapsed().as_secs_f64() >= 2. {
                let cuts = self.grove.highland_cut.take().unwrap();
                eprintln!("Highlands grove cut cells={}", cuts.len());
                self.grove.cut = Some(Instant::now());
                self.remove_terrain(world, cuts, Vec3::X);
            }
            return;
        }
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
            if Self::grove_motion() {
                // Sample before the diagnostic downsample. A loose twig cannot
                // satisfy this check, and two pieces of one trunk only count once.
                for b in &self.detached {
                    if b.grids.cells.len() <= 20_000 || self.grove.moving.contains(&b.id) {
                        continue;
                    }
                    let (p, q) = b.world_pose();
                    let tilt = (q * Vec3::Y).y.clamp(-1., 1.).acos().to_degrees();
                    if tilt < 1. {
                        continue;
                    }
                    self.grove.moving.insert(b.id);
                    let distance = |&(x, z): &(i64, i64)| {
                        (p.x - (x as f64 + 0.5) * voxel_size()).powi(2)
                            + (p.z - (z as f64 + 0.5) * voxel_size()).powi(2)
                    };
                    if let Some(&root) = roots
                        .iter()
                        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                    {
                        if self.grove.motion_roots.insert(root) {
                            eprintln!("grove_motion root={},{} body={} latency_ms={:.2} tilt_deg={tilt:.2}",root.0,root.1,b.id,seconds*1000.);
                        }
                    }
                }
                if self.grove.recuts < 3
                    && seconds >= 0.4 * (self.grove.recuts + 1) as f64
                    && std::env::var("FRONTIER_GROVE_RECUT").is_ok_and(|v| v == "1")
                {
                    self.grove.recuts += 1;
                    let y = 38 - self.grove.recuts as i64 * 5;
                    let cuts = Self::grove_slice(world, roots, y);
                    eprintln!("grove_recut t={seconds:.3} layer={y} cells={}", cuts.len());
                    self.remove_terrain(world, cuts, Vec3::X);
                }
            }
            let sample = (seconds * 10.) as usize;
            if sample > self.grove.last && (sample <= 200 || sample / 10 > self.grove.last / 10) {
                self.grove.last = sample;
                if Self::grove_motion() {
                    let state: Vec<_> = self
                        .detached
                        .iter()
                        .filter(|b| b.grids.cells.len() > 20000)
                        .map(|b| {
                            let (p, q) = b.world_pose();
                            let tilt = (q * Vec3::Y).y.clamp(-1., 1.).acos().to_degrees();
                            (
                                b.id,
                                (p.y * 100.).round() as i64,
                                (tilt * 10.).round() as i32,
                                u8::from(b.sleeping()),
                            )
                        })
                        .collect();
                    eprintln!("grove_state t={seconds:.3} large={state:?}");
                }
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
        if std::env::var("FRONTIER_GROVE_BLAST").as_deref() == Ok("1") {
            self.grove.cut = Some(Instant::now());
            self.blast_trunks(world, roots);
            return;
        }
        let cuts = Self::grove_slice(world, roots, 38);
        eprintln!("grove cut trees={} cells={}", roots.len(), cuts.len());
        self.grove.cut = Some(Instant::now());
        self.remove_terrain(world, cuts, Vec3::X);
    }

    // Synthetic internal pressure pulses, one per trunk. The trial supplies
    // the fracture field and initial impulses only. Ordinary support discovery,
    // contact, secondary fracture and rendering take over from there.
    fn blast_trunks(&mut self, world: &mut World, roots: &[(i64, i64)]) {
        use crate::falling_body::FallingBody;
        use frontier_world::{mechanics, tree_felling::DetachedVoxelBody, vegetation::PlantVoxel};

        let started = Instant::now();
        let mut cuts = Vec::new();
        let mut pieces = Vec::new();
        let mut fracture_j = 0.;
        let mut ejected = 0usize;
        let mut pulses = 0usize;
        let mut launch_j = 0.;
        let mut recoil = DVec3::ZERO;
        let mut seen = HashSet::new();
        let volume = voxel_size().powi(3);
        let mass = mechanics::density(Material::Wood) * volume;
        let crush = f64::from(mechanics::toughness(Material::Wood)) * volume;
        for &root in roots {
            let layer = Self::grove_slice(world, &[root], 38);
            // Place the charge toward one side of the trunk. The cut support
            // receives the opposite of the net momentum carried by ejecta.
            let origin = layer.iter().copied().map(center).sum::<DVec3>() / layer.len() as f64
                + 0.18 * DVec3::X;
            let (x, z) = root;
            let terrain = world.fbm_terrain().unwrap();
            let (kind, r) = module_flora::nearby_plants(terrain, Cell { x, y: 0, z })
                .find(|(k, r)| module_flora::is_mature_tree(*k) && r.root.x == x && r.root.z == z)
                .expect("missing blast tree");
            let mut pending = HashMap::new();
            let first = cuts.len();
            for v in &module_flora::templates()[kind].voxels {
                if v.material != Material::Wood || v.cell.y.abs_diff(38) > 16 {
                    continue;
                }
                let cell = r.world_cell(v.cell);
                let delta = center(cell) - origin;
                // A finite core and inverse-square work density. Spend the
                // crushing work before coupling 2% of the excess to motion.
                let available = 2.4e6 * volume / (0.40 + delta.length_squared());
                // Templates include cells removed by earlier edits.
                if available <= crush
                    || !seen.insert(cell)
                    || world.material_without_fluid(cell) != Material::Wood
                {
                    continue;
                }
                let impulse =
                    delta.normalize_or_zero() * (2. * mass * 0.02 * (available - crush)).sqrt();
                // Split along four radial sectors, then flood each connected
                // piece. Disconnected splinters never share a rigid body.
                let sector = (delta.x >= 0., delta.z >= 0.);
                pending.insert(cell, (PlantVoxel { cell, ..*v }, sector, impulse));
                cuts.push(cell);
                fracture_j += crush;
            }
            pulses += usize::from(cuts.len() > first);
            for &pivot in &cuts[first..] {
                let Some((v, sector, mut impulse)) = pending.remove(&pivot) else {
                    continue;
                };
                let mut voxels = vec![v];
                let mut cursor = 0;
                while cursor < voxels.len() {
                    let c = voxels[cursor].cell;
                    cursor += 1;
                    for dir in DIRECTIONS {
                        let neighbor = offset(c, dir);
                        if pending.get(&neighbor).is_some_and(|p| p.1 == sector) {
                            let (v, _, force) = pending.remove(&neighbor).unwrap();
                            voxels.push(v);
                            impulse += force;
                        }
                    }
                }
                ejected += voxels.len();
                recoil -= impulse;
                let mut body = FallingBody::new(
                    DetachedVoxelBody {
                        pivot,
                        voxels,
                        module: None,
                    },
                    Vec3::ZERO,
                    world.seed(),
                );
                let node = body.node();
                // Every radial impulse passes through the same point.
                let velocity = impulse * node.inverse_mass;
                let angular = (origin - node.center).cross(impulse);
                let spin = node.inverse_inertia * angular;
                launch_j += 0.5 * (impulse.dot(velocity) + angular.dot(spin));
                body.launch(
                    node.center,
                    Quat::IDENTITY,
                    velocity.as_vec3(),
                    spin.as_vec3(),
                );
                pieces.push(body);
            }
        }
        let cells = cuts.len();
        let count = pieces.len();
        assert!(cells > 0 && cells == ejected);
        self.ingest_prepared(pieces);
        // The support solver accepts a representative impact for this batch.
        self.remove_terrain(world, cuts, (recoil / pulses as f64).as_vec3());
        eprintln!("grove_blast pulses={pulses} cells={cells} pieces={count} ejected_kg={:.3} crush_j={fracture_j:.2} launch_j={launch_j:.2} submit_ms={:.2}",
            mass * ejected as f64, started.elapsed().as_secs_f64()*1000.);
    }

    fn grove_slice(world: &World, roots: &[(i64, i64)], y: i64) -> Vec<Cell> {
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
                    .filter(|v| v.cell.y == y && v.material == Material::Wood)
                    .map(|v| r.world_cell(v.cell)),
            );
        }
        cuts
    }
}
