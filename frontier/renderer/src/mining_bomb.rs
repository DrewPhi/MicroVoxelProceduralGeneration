//! Optional Earth sandbox tool. Only the resulting native edits belong to the world.
use super::*;

#[path = "mining_bomb_contact.rs"]
mod contact;
use contact::Mount;
#[path = "mining_blast_batch.rs"]
mod batch;
#[path = "mining_blast_debris.rs"]
pub(super) mod ejecta;
pub(crate) use contact::PulseReport;

pub(crate) fn bombs_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("FRONTIER_EARTH_BOMBS").as_deref() == Ok("1")
            && frontier_world::volume_fbm::earth::enabled()
    })
}

const FUSE: f64 = 3.;
const FLASH: f32 = 0.55;
const RADIUS: i32 = 20;

// The five-cell, 20 cm model has fixed mass independent of blast strength.
pub(super) const BODY_RADIUS: f64 = 0.10;
const MASS: f64 = 8.;
pub(super) const SEPARATION_SPEED: f64 = 20.;
fn pulse_budget_j(multiplier: u64) -> f64 {
    0.5 * MASS * SEPARATION_SPEED * SEPARATION_SPEED * multiplier as f64
}
const GRAVITY: DVec3 = DVec3::new(0., -9.81, 0.);
const AREA: f64 = std::f64::consts::PI * BODY_RADIUS * BODY_RADIUS;
const VOLUME: f64 = AREA * (4. * BODY_RADIUS / 3.);
const DRAG: f64 = 0.47;

// Seven equal-volume samples. The axial distance sqrt(7/10) R gives
// the sphere's mean squared coordinate R²/5 on each axis.
const ARM: f32 = (0.8366600265340756 * BODY_RADIUS) as f32;
const SAMPLES: &[Vec3] = &[
    Vec3::ZERO,
    Vec3::new(ARM, 0., 0.), Vec3::new(-ARM, 0., 0.),
    Vec3::new(0., ARM, 0.), Vec3::new(0., -ARM, 0.),
    Vec3::new(0., 0., ARM), Vec3::new(0., 0., -ARM),
];

struct Immersion {
    density: f64,
    current: DVec3,
    contact: DVec3,
}

impl Immersion {
    fn sample(water: crate::medium::Water<'_>, center: DVec3) -> Option<Self> {
        let mut density = 0.;
        let mut current = DVec3::ZERO;
        let mut contact = None;
        for &arm in SAMPLES {
            let p = center + arm.as_dvec3();
            if let Some(q) = water.liquid(p) {
                let rho = f64::from(q.density);
                density += rho;
                current += q.velocity.as_dvec3() * rho;
                contact.get_or_insert(p);
            }
        }
        Some(Self {
            contact: contact?,
            density: density / SAMPLES.len() as f64,
            current: current / density,
        })
    }

    fn velocity_change(&self, velocity: DVec3, dt: f64) -> DVec3 {
        let lift = -GRAVITY * (self.density * VOLUME / MASS);
        let relative = velocity + (GRAVITY + lift) * (0.5 * dt) - self.current;
        let k = 0.5 * self.density * AREA * DRAG / MASS;
        // Exact quadratic decay in a constant current. Even large steps
        // cannot reverse relative velocity through drag alone.
        let damped = relative / (1. + k * relative.length() * dt);
        damped - relative + lift * dt
    }
}

fn flight_interval(
    water: crate::medium::Water<'_>,
    point: DVec3,
    velocity: DVec3,
    limit: f64,
) -> (f64, Option<Immersion>) {
    if crate::physics::enabled() {
        // Resolve a one-cell sheet even when both endpoints are dry. Keep
        // the full ballistic chord and its wall hit when all probes are dry.
        let travel = (velocity.length() + 9.81 * limit) * limit;
        let count = (travel / (0.5 * voxel_size())).ceil().max(1.) as usize;
        let dt = limit / count as f64;
        for i in 0..count {
            let t = (i as f64 + 0.5) * dt;
            let p = point + (velocity + GRAVITY * (0.5 * t)) * t;
            if let Some(wet) = Immersion::sample(water, p) {
                // Advance the dry prefix first, then resample after every
                // wet interval since each one changes the trajectory.
                if i > 0 {
                    return (i as f64 * dt, None);
                }
                return (dt, Some(wet));
            }
        }
    }
    (limit, None)
}

static STRENGTH: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

pub(crate) fn configure_bomb_strength() -> crate::Result<()> {
    if bombs_enabled() {
        let value = match std::env::var_os("FRONTIER_BOMB_STRENGTH") {
            None => 1,
            Some(raw) => raw
                .to_str()
                .and_then(|s| s.parse::<std::num::NonZeroU64>().ok())
                .ok_or("Bomb strength must be a positive integer representable as a u64")?
                .get(),
        };
        STRENGTH.get_or_init(|| value);
    }
    Ok(())
}

pub(super) fn strength() -> u64 {
    STRENGTH.get().copied().unwrap_or(1)
}

// Traverse from the point of impact, avoiding empty corners of the enclosing box.
// Even at u64::MAX the radius fits i32 and the squared radius fits i64.
fn symmetric_at(n: i32) -> i32 {
    if n % 2 == 0 { n / 2 } else { -(n / 2 + 1) }
}

fn symmetric(bound: i32) -> impl Iterator<Item = i32> {
    (0..=2 * bound).map(symmetric_at)
}

fn squared_radius(multiplier: u64) -> i64 {
    let r = f64::from(RADIUS) * (multiplier as f64).cbrt();
    (r * r + 1e-9).floor() as i64
}

fn blast_columns(multiplier: u64) -> impl Iterator<Item = (i32, i32, i32)> {
    let squared = squared_radius(multiplier);
    // Terrain edit leaves are ordered by X. Advance in contiguous strips
    // on alternating sides of the origin to avoid revisiting every earlier
    // leaf of the crater when publishing the next batch.
    let r = squared.isqrt() as i32;
    (0..=r / 8).flat_map(move |i| {
        let lo = i * 8;
        let hi = (lo + 7).min(r);
        (lo..=hi).chain((lo.max(1)..=hi).map(|x| -x))
    }).flat_map(move |x| {
        let slice = squared - i64::from(x).pow(2);
        symmetric(slice.isqrt() as i32)
            .map(move |z| (x, z, (slice - i64::from(z).pow(2)).isqrt() as i32))
    })
}

fn offsets(multiplier: u64) -> impl Iterator<Item = IVec3> {
    blast_columns(multiplier).flat_map(|(x, z, h)| symmetric(h).map(move |y| IVec3::new(x, y, z)))
}

// A batch reads a frozen scene, but a later one sees all earlier cuts.
// Earth shoots disappear if a lower cell in the same column was removed.
// Only where a column crosses a publication boundary, visit it top down
// so even a column spanning many batches keeps its support until sampled.
fn planted_offsets(multiplier: u64) -> impl Iterator<Item = IVec3> {
    let mut used = 0;
    blast_columns(multiplier).flat_map(move |(x, z, h)| {
        used += 2 * h as usize + 1;
        let split = used > BATCH;
        used %= BATCH;
        (0..=2 * h).map(move |i| {
            let y = if split { h - i } else { symmetric_at(i) };
            IVec3::new(x, y, z)
        })
    })
}

// Bound temporary work per update, never the size of the requested sphere.
const BATCH: usize = 1 << 16;
type Remaining = std::iter::Peekable<Box<dyn Iterator<Item = IVec3> + Send + Sync>>;

// For a completed single-batch sphere, test actual hits in place. A face
// neighbor can survive iff the longest outward step can leave the sphere.
// We keep the original order, including ties, and never seed pre-existing air.
pub(crate) fn retain_boundary(cells: &mut Vec<Cell>, center: Cell, squared: i64) {
    cells.retain(|&p| on_boundary(p, center, squared));
}

fn on_boundary(p: Cell, center: Cell, squared: i64) -> bool {
    let x = (p.x - center.x).abs();
    let y = (p.y - center.y).abs();
    let z = (p.z - center.z).abs();
    x * x + y * y + z * z + 2 * x.max(y).max(z) + 1 > squared
}

// A surviving face can touch only a line endpoint of the finished cut.
// If any outward step leaves the sphere, the step along the coordinate of
// greatest absolute value does too (it adds 2*abs(p)+1). Resolve ties Y,X,Z.
fn boundary((x, z, h): (i32, i32, i32)) -> impl Iterator<Item = IVec3> {
    let (a, b) = (x.abs(), z.abs());
    [h, -h].into_iter().flat_map(move |p| {
        [
            (h >= a && h >= b).then_some(IVec3::new(x, p, z)),
            (h > a && h >= b).then_some(IVec3::new(p, x, z)),
            (h > a && h > b).then_some(IVec3::new(x, z, p)),
        ].into_iter().flatten()
    })
}

pub(super) struct Frontier {
    before: World,
    pending: Option<batch::Pending>,
    // Above the exact shell cache limit, other writers could create new
    // air tombstones. Continue the support flood, but never pay blast work
    // to a face that cannot be attributed to this event.
    last_solid: frontier_world::SolidSnapshot,
    uncontested: bool,
    // Keep actual exposed hits while the worst-case shell is small. For
    // arbitrary radii use the bounded six-per-column reconstruction below.
    shell: Option<Vec<Cell>>,
    columns: std::iter::Peekable<Box<dyn Iterator<Item = (i32, i32, i32)> + Send + Sync>>,
}

impl Frontier {
    fn for_large_blast(world: &World, multiplier: u64) -> Option<Box<Self>> {
        // The unit sphere contains exactly 33,401 candidate cells.
        let mut n = 0;
        if multiplier == 1 || !blast_columns(multiplier).any(|(_, _, h)| {
            n += 2 * h as usize + 1;
            n > BATCH
        }) {
            return None;
        }
        let columns: Box<dyn Iterator<Item = _> + Send + Sync> = Box::new(blast_columns(multiplier));
        Some(Box::new(Self {
            before: world.clone(), pending: None,
            last_solid: world.solid_snapshot(), uncontested: true,
            shell: (squared_radius(multiplier) <= 128 * 128).then(Vec::new),
            columns: columns.peekable(),
        }))
    }

    fn next_seeds(&mut self, world: &World, root: Cell) -> Vec<Cell> {
        // Limit columns before filtering even for an empty sphere. Reuse
        // the two persistent edit maps to distinguish old holes from cuts.
        // Intervening player and contact edits retain their own requests.
        self.columns.by_ref().take(BATCH / 6)
            .flat_map(boundary)
            .map(|d| offset(root, d))
            .filter(|&c| world.cell_overrides(c).0 == Some(Material::Air)
                && self.before.cell_overrides(c).0 != Some(Material::Air))
            .collect()
    }
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    Ready,
    Armed {
        point: DVec3,
        velocity: DVec3,
        left: f64,
        mount: Mount,
    },
    Burst {
        point: DVec3,
        squared: i64,
        age: f32,
        removed: usize,
        remaining: Remaining,
        frontier: Option<Box<Frontier>>,
    },
}

impl State {
    pub(super) fn tracks_motion(&self, world: &World) -> bool {
        match *self {
            Self::Armed { mount: Mount::Terrain(c), .. } => world.blocking_hit(c).is_none(),
            Self::Armed { .. } => true,
            _ => false,
        }
    }

    pub(super) fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Ready => format!("G   Throw bomb    {}×", strength()),
            Self::Armed { left, .. } => format!("G   Detonate    {left:.1} s"),
            Self::Burst { removed, .. } => format!("{removed} voxels removed"),
        }
    }

    pub(super) fn draw(
        &self,
        camera: Camera,
        active: bool,
        grids: &mut crate::pickaxe_demo::Grids,
    ) {
        let (position, rotation, hot) = match *self {
            Self::Ready if !active => return,
            Self::Ready => {
                let basis = grip_basis(camera);
                (basis * Vec3::new(-0.37, -0.26, 0.77), basis, false)
            }
            Self::Armed {
                point, left, mount, ..
            } => {
                let spin = if mount == Mount::Free { (FUSE - left) as f32 * 6. } else { 0. };
                (
                    (point - camera.position).as_vec3(),
                    Quat::from_rotation_x(spin),
                    (left * 10.) as i32 % 2 == 0,
                )
            }
            Self::Burst { age, .. } if age >= FLASH => return,
            Self::Burst { point, age, .. } => {
                // Short-lived visual sparks. No artificial solids in the edit journal.
                let t = age / FLASH;
                let scale = (strength() as f32).cbrt();
                for i in 0..18 {
                    let a = i as f32 * 2.399963;
                    let y = (i as f32 + 0.5) / 9. - 1.;
                    let r = (1. - y * y).sqrt();
                    let delta = Vec3::new(a.cos() * r, y, a.sin() * r) * (0.18 + t * (2.6 - t))
                        + Vec3::Y * t * (1.4 - t);
                    let color = Rgb([255, (224. - 170. * t) as u8, 30]);
                    grids.push(
                        Pose {
                            position: (point - camera.position).as_vec3() + delta * scale,
                            rotation: Quat::from_rotation_z(a + t * 4.),
                        },
                        (0.15 * (1. - t) + 0.015) * scale,
                        std::iter::once(Voxel {
                            cell: IVec3::ZERO,
                            pinned: false,
                            color,
                        }),
                    );
                }
                return;
            }
        };
        let model = (0..125).filter_map(|i| {
            let cell = IVec3::new(i % 5, i / 5 % 5, i / 25) - IVec3::splat(2);
            if cell.length_squared() > 6 {
                return None;
            }
            let color = if cell.y == 0 {
                if hot {
                    Rgb([255, 244, 135])
                } else {
                    Rgb([255, 75, 22])
                }
            } else if cell == IVec3::Y * 2 {
                Rgb([255, 205, 46])
            } else {
                Rgb([46, 52, 64])
            };
            Some(Voxel {
                cell,
                pinned: false,
                color,
            })
        });
        grids.push(Pose { position, rotation }, 0.04, model);
    }
}

impl Mining {
    // Check before rotating the previous F5 generation. Checkpoints store
    // committed cells, never a flying bomb or the remaining blast iterator.
    pub(crate) fn check_bomb_save(&mut self) -> crate::Result<()> {
        let notice = match &mut self.bomb {
            State::Ready => None,
            State::Armed { .. } => Some("F5 skipped. Wait for the bomb to detonate, then save again."),
            State::Burst { remaining, frontier, .. } =>
                (frontier.is_some() || remaining.peek().is_some())
                    .then_some("F5 skipped. Wait for the blast to finish, then save again."),
        };
        self.save_notice = notice.map(|text| (Instant::now(), text));
        if let Some(text) = notice {
            return Err(text.into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn throw_or_detonate(&mut self, world: &mut World, camera: Camera) {
        self.throw_or_detonate_in(world, camera, None, None);
    }

    pub(crate) fn throw_or_detonate_in(
        &mut self, world: &mut World, camera: Camera, flight: Option<&mut FlightScene<'_>>,
        vessel: Option<&mut (crate::rowboat::Boat, Mining)>,
    ) {
        match self.bomb {
            State::Ready => {
                let (point, dir) = crate::camera::pick_ray(world, camera);
                self.bomb = State::Armed {
                    point,
                    velocity: dir.as_dvec3().normalize() * 15. + DVec3::Y * 2.,
                    left: FUSE,
                    mount: Mount::Free,
                };
            }
            State::Armed { point, .. } => self.blast_at_strength_in(world, point, strength(), flight, vessel),
            State::Burst { .. } => {}
        }
    }

    #[cfg(test)]
    pub(super) fn advance_bomb(
        &mut self,
        world: &mut World,
        dt: f32,
        surface: Option<&crate::voxel_waves::Surface>,
    ) {
        self.advance_bomb_in(world, dt, surface, None, None);
    }

    pub(super) fn advance_bomb_in(
        &mut self, world: &mut World, dt: f32, surface: Option<&crate::voxel_waves::Surface>,
        flight: Option<&mut FlightScene<'_>>, vessel: Option<&mut (crate::rowboat::Boat, Mining)>,
    ) {
        self.bomb_water = None;
        if !dt.is_finite() || dt <= 0. {
            return;
        }
        if let State::Burst { age, remaining, frontier, .. } = &mut self.bomb {
            *age += dt;
            if remaining.peek().is_none() && frontier.is_none() {
                if *age >= FLASH {
                    self.bomb = State::Ready;
                }
            } else if self.support.cutting || !self.support.active() {
                self.advance_blast(world);
            }
            return;
        }
        let State::Armed {
            point,
            velocity,
            left,
            mount,
        } = &mut self.bomb
        else {
            return;
        };
        let water = crate::medium::Water { world, surface };
        let start = *point;
        let mut reaction = DVec3::ZERO;
        let mut contact = None;
        let mut strongest = 0.;
        let mut remaining = f64::from(dt);
        while remaining > 0. && *left > 0. {
            if mount.carry(world, &self.detached, point, velocity, (*left / remaining).min(1.)) {
                *left -= remaining;
                break;
            }
            let limit = remaining.min(*left).min(1. / 60.);
            let (step, wet) = flight_interval(water, *point, *velocity, limit);
            let mut delta = (*velocity + GRAVITY * (step * 0.5)) * step;
            let mut change = DVec3::ZERO;
            if let Some(q) = &wet {
                change = q.velocity_change(*velocity, step);
                delta += change * (0.5 * step);
            }
            let frame = f64::from(dt);
            let hit = contact::first(
                world, &self.detached, &self.contacts, *point, delta, frame - remaining, step, frame,
            );
            let travel = hit.as_ref().map_or(step, |h| step * h.fraction);
            remaining -= travel;
            *left -= travel;
            if let Some(hit) = &hit {
                *point = hit.point;
                *mount = hit.mount;
                *left = left.min(0.85);
                if let Some(q) = &wet {
                    change = q.velocity_change(*velocity, travel);
                }
            } else {
                *point += delta;
            }
            *velocity += GRAVITY * travel;
            if let Some(q) = wet {
                *velocity += change;
                reaction -= change * MASS;
                // A mean of contacts across separated pools can be dry.
                // Place the accumulated reaction at a sampled wet point.
                if change.length_squared() > strongest {
                    strongest = change.length_squared();
                    contact = Some(q.contact);
                }
            }
            if hit.is_some_and(|h| h.attach(&mut self.detached, &mut self.contacts, velocity)) {
                self.worker.invalidate();
                self.aim_signature = None;
            }
        }
        if reaction != DVec3::ZERO {
            let pose = |center| destruction::Pose { center, orientation: Quat::IDENTITY };
            self.bomb_water = Some(crate::play_water::WaterSweep {
                before: pose(start),
                after: pose(*point),
                seconds: dt,
                step: 0,
                reaction: reaction.as_vec3(),
                contact,
                mass: MASS as f32,
                radius: BODY_RADIUS as f32,
                probes: SAMPLES,
            });
        }
        if *left <= 0. {
            let location = *point;
            self.blast_at_strength_in(world, location, strength(), flight, vessel);
        }
    }

    pub(super) fn blast_at_strength(&mut self, world: &mut World, point: DVec3, multiplier: u64) {
        self.blast_at_strength_in(world, point, multiplier, None, None);
    }

    pub(super) fn blast_at_strength_in(
        &mut self, world: &mut World, point: DVec3, multiplier: u64,
        flight: Option<&mut FlightScene<'_>>, vessel: Option<&mut (crate::rowboat::Boat, Mining)>,
    ) {
        // Sample the intact scene once. Later terrain batches and their
        // newly released pieces cannot receive this pressure a second time.
        let pulse = self.strike_bomb_pieces_in(world, point, multiplier, flight, vessel);
        self.last_blast = ejecta::Report::new(pulse);
        self.last_blast.arm_release();
        self.blast_creature(world, point, (squared_radius(multiplier) as f64).sqrt() * voxel_size());
        let root = Cell::from_meters(point.to_array());
        let squared = squared_radius(multiplier);
        // Freeze moving-owner cuts in the exact frame of this impact.
        // Publication uses the fracture queue after contact indices retire.
        if world.is_highlands() && crate::flags::enabled("FRONTIER_BLAST_RUBBLE", true) {
            self.body_fractures.carve_ball(&self.detached, root, squared, &self.last_blast.rubble);
        }
        let placed = if multiplier > 1 && world.is_highlands() {
            let mut sample = ejecta::Selection::new(root, &self.last_blast, self.fractures.len());
            world.excavate_graded_ball(root, squared, |c,m| sample.observe(c,m,None))
                .map(|hits| batch::Cut {hits, mask:None, sample})
        } else { None };
        let cells: Box<dyn Iterator<Item = IVec3> + Send + Sync> = if placed.is_some() {
            Box::new(std::iter::empty())
        } else if world.has_highlands_flora() {
            Box::new(planted_offsets(multiplier))
        } else { Box::new(offsets(multiplier)) };
        let frontier = if placed.is_none() { Frontier::for_large_blast(world, multiplier) } else { None };
        self.support.cutting = frontier.is_some();
        self.bomb = State::Burst {
            point,
            squared: squared_radius(multiplier),
            age: 0.,
            removed: 0,
            remaining: cells.peekable(),
            frontier,
        };
        if let Some(cut) = placed {
            self.accept_cut(world,cut);
        } else {
            self.advance_blast(world);
        }
    }

    fn advance_blast(&mut self, world: &mut World) {
        let State::Burst {
            point,
            squared,
            remaining,
            frontier,
            ..
        } = &mut self.bomb
        else {
            return;
        };
        let root = Cell::from_meters(point.to_array());
        let cut = if let Some(work) = frontier {
            if !world.shares_terrain_source_lineage(&work.before) {
                self.support.cutting = false;
                self.bomb = State::Ready;
                return;
            }
            if work.shell.is_none() {
                work.uncontested &= world.matches_solid_snapshot(&work.last_solid);
            }
            if work.pending.is_none() && remaining.peek().is_none() {
                let mut load = self.last_blast.load(root, *squared);
                if !work.uncontested { load.reserve_j = 0.; }
                let cached = work.shell.is_some();
                let seeds = work.shell.take().unwrap_or_else(|| work.next_seeds(world, root));
                if cached || work.columns.peek().is_none() {
                    *frontier = None;
                }
                self.support.cutting = false;
                self.support.request_blast(world, seeds, load, false);
                return;
            }
            let Some(cut) = work.step(world, remaining, root, &self.last_blast,
                self.fractures.len(), self.interactive_contacts) else { return };
            if work.shell.is_none() {
                work.last_solid = world.solid_snapshot();
            }
            if let Some(shell) = &mut work.shell {
                shell.extend(cut.hits.iter().copied().filter(|&p| on_boundary(p, root, *squared)));
            }
            cut
        } else {
            let sample = ejecta::Selection::new(root, &self.last_blast, self.fractures.len());
            batch::Cut::apply(world, root, remaining.by_ref().take(BATCH), sample)
        };
        self.accept_cut(world,cut);
    }

    fn accept_cut(&mut self, world: &mut World, cut: batch::Cut) {
        let State::Burst { point, squared, removed, frontier, .. } = &mut self.bomb else { return; };
        let root = Cell::from_meters(point.to_array());
        let batch::Cut { hits: cells, mask, sample } = cut;
        if !cells.is_empty() {
            if *removed == 0 {
                self.impacts += 1;
            }
            *removed += cells.len();
            self.mined += cells.len();
            let squared = *squared;
            let multiple = frontier.is_some();
            sample.publish(&mut self.last_blast, &mut self.fractures, *point, &self.broken_faces);
            // Wake debris and discard stale bond damage throughout the cut.
            // Only the face-based Earth solver can discard interior seeds.
            self.invalidate_cut(&cells, mask.as_ref());
            if !multiple {
                self.support.request_blast(world, cells, self.last_blast.load(root, squared), true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thrown_sphere_crosses_one_water_cell_and_returns_momentum_once() {
        if !crate::physics::enabled() {
            return;
        }
        let cell = Cell { x: -8, y: 3, z: 4 };
        let start = center(cell) + DVec3::Y * 0.22;
        let initial = DVec3::new(0.75, -32., -0.25);
        let dt = 1. / 64.;
        let dry_v = initial + GRAVITY * f64::from(dt);
        let dry_p = start + (initial + GRAVITY * (0.5 * f64::from(dt))) * f64::from(dt);
        for source in ["dry", "native", "stream"] {
            let mut world = World::empty(7);
            let mut surface = crate::voxel_waves::Surface::default();
            if source == "native" {
                world.set(cell, Material::Water);
            } else if source == "stream" {
                surface.stream.cells = Arc::new(vec![cell]);
            }
            let mut mining = Mining::new(false);
            mining.bomb = State::Armed {
                point: start, velocity: initial, left: FUSE, mount: Mount::Free,
            };
            mining.advance_with_surface(&mut world, Camera::fixture(), false, dt, Some(&surface));
            let State::Armed { point, velocity, mount: Mount::Free, .. } = mining.bomb else {
                panic!("water must not stick or detonate the sphere");
            };
            if source == "dry" {
                assert_eq!((point, velocity), (dry_p, dry_v));
                assert!(mining.water_impacts(dt).next().is_none());
                continue;
            }
            assert!(point.y + BODY_RADIUS < center(cell).y - voxel_size() * 0.5);
            assert!(velocity.y > dry_v.y && velocity.y < 0.);
            assert!(velocity.x < dry_v.x && velocity.x > 0.);
            let events: Vec<_> = mining.water_impacts(dt).collect();
            assert_eq!(events.len(), 1);
            let event = events[0];
            assert_eq!(event.mass, 8.);
            assert_eq!(event.radius, 0.1);
            assert_eq!((event.before.center, event.after.center), (start, point));
            assert_eq!(Cell::from_meters(event.contact.unwrap().to_array()), cell);
            let balance = (velocity - dry_v) * MASS + event.reaction.as_dvec3();
            assert!(balance.length() < 1e-5, "{source}: {balance:?}");
            mining.advance_with_surface(&mut world, Camera::fixture(), false, dt, Some(&surface));
            assert!(mining.water_impacts(dt).next().is_none());
        }
    }

    #[test]
    fn submerged_sphere_sinks_and_drag_cannot_reverse_relative_motion() {
        let mut world = World::empty(7);
        world.set_batch((-2..=2).flat_map(|x| (-2..=2).flat_map(move |y| {
            (-2..=2).map(move |z| (Cell { x, y, z }, Material::Water))
        })));
        let wet = Immersion::sample(
            crate::medium::Water { world: &world, surface: None },
            center(Cell::default()),
        ).unwrap();
        assert_eq!(wet.density, f64::from(crate::physics::WATER));
        let dt = 1. / 120.;
        let change = wet.velocity_change(DVec3::ZERO, dt);
        assert!(change.y > 0. && change.y < -GRAVITY.y * dt);
        let current = DVec3::X * 3.;
        let flow = Immersion { current, ..wet };
        let v = DVec3::X * 20.;
        let next = v + flow.velocity_change(v, 1.);
        assert!(next.x > current.x && next.x < v.x);
    }

    #[test]
    fn strength_scales_native_volume() {
        let count = |n| blast_columns(n).map(|(_, _, h)| 2 * h + 1).sum::<i32>();
        let base = count(1);
        assert_eq!(base, 33401);
        let large = count(25);
        assert!((large - 25 * base).abs() < 25 * base / 100);
        let half_height = |n| {
            blast_columns(n)
                .find(|&(x, z, _)| x == 0 && z == 0)
                .unwrap()
                .2
        };
        assert_eq!(half_height(8), 40);
        assert_eq!(half_height(25), 58);
        assert_eq!(half_height(100), 92);
        assert_eq!(half_height(101), 93);
        assert_eq!(half_height(1000), 200);
        assert!(half_height(u64::MAX) > 50_000_000);
        assert_eq!(offsets(u64::MAX).next(), Some(IVec3::ZERO));
        let mut small: Vec<_> = offsets(1).map(|v| v.to_array()).collect();
        small.sort_unstable();
        small.dedup();
        assert_eq!(small.len(), base as usize);
    }

    #[test]
    fn f5_waits_for_detonation_and_remaining_cells_but_allows_the_flash() {
        let mut world = World::empty(24);
        let camera = Camera::fixture();
        let mut mining = Mining::new(false);
        mining.check_bomb_save().unwrap();
        mining.throw_or_detonate(&mut world, camera);
        let notice = mining.check_bomb_save().unwrap_err().to_string();
        assert!(notice.contains("detonate"));
        let now = Instant::now();
        let hud = |m: &Mining, at| m.overlay(&world, camera, 1., false, at).save_notice;
        assert_eq!(hud(&mining, now), Some(notice.as_str()));
        assert_eq!(hud(&mining, now + std::time::Duration::from_secs(4)), None);

        let root = Cell::from_meters([0.; 3]);
        let last: Box<dyn Iterator<Item = IVec3> + Send + Sync> = Box::new(std::iter::once(IVec3::ZERO));
        mining.bomb = State::Burst {
            point: center(root), squared: 0, age: 0., removed: 0, remaining: last.peekable(), frontier: None,
        };
        world.set(root, Material::Stone);
        for _ in 0..2 {
            assert!(mining.check_bomb_save().unwrap_err().to_string().contains("blast"));
        }
        mining.advance_blast(&mut world);
        assert_eq!(world.material(root), Material::Air);
        assert!(matches!(mining.bomb, State::Burst { .. }));
        mining.check_bomb_save().unwrap();
        assert!(mining.save_notice.is_none());
    }

    #[test]
    fn boundary_matches_six_neighbor_brute_force_without_duplicate_seeds() {
        for multiplier in [1, 2] {
            let all: HashSet<_> = offsets(multiplier).collect();
            let mut expected: HashSet<_> = all.iter().copied()
                .filter(|&p| DIRECTIONS.iter().any(|&d| !all.contains(&(p + d))))
                .collect();
            let origin = Cell { x: -300_000_000, y: 3, z: 100_000_000 };
            let mut retained: Vec<_> = all.iter().map(|&d| offset(origin, d)).collect();
            retain_boundary(&mut retained, origin, squared_radius(multiplier));
            assert_eq!(retained.len(), expected.len());
            assert_eq!(retained.into_iter().collect::<HashSet<_>>(),
                expected.iter().map(|&d| offset(origin, d)).collect::<HashSet<_>>());
            for p in blast_columns(multiplier).flat_map(boundary) {
                assert!(expected.remove(&p), "unexpected or repeated {p:?}");
            }
            assert!(expected.is_empty());
        }
    }

    #[test]
    fn multibatch_cuts_the_entire_rod_before_releasing_only_its_tip() {
        let root = Cell { x: -122, y: 10, z: -71 };
        let rod = |x: i32| offset(root, IVec3::X * x);
        let mut world = World::empty(7).with_anchors([root]).unwrap();
        world.set_batch((0..=102).map(|z| (rod(z), Material::Stone)));
        // An old tombstone on a different part of the sphere must not
        // wake an unrelated floating model just beyond it.
        let hole = offset(root, IVec3::Z * 100);
        let unrelated = offset(hole, IVec3::Z);
        world.replay_terrain_edits([(hole, Material::Air), (unrelated, Material::Wood)]);
        let mut mining = Mining::new(false);
        mining.broken_faces.insert([root, rod(1)], [Material::Stone; 2]);
        let before = world.revision();
        mining.blast_at_strength(&mut world, center(root), 125);
        assert!(world.revision() > before && mining.broken_faces.is_empty());
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(world.material(rod(50)), Material::Stone);
        // An edit while cutting must not cause early support publication.
        world.set(rod(50), Material::Wood);
        mining.terrain_changed(&world, vec![rod(50)], Vec3::ZERO);
        mining.finish_pending(&mut world).unwrap();
        assert!(mining.detached.is_empty());
        assert!(mining.check_bomb_save().is_err());
        for _ in 0..(4_200_000_usize.div_ceil(BATCH) + 2) {
            mining.advance_bomb(&mut world, 0.1, None);
            mining.finish_pending(&mut world).unwrap();
            if mining.check_bomb_save().is_ok() { break; }
        }
        mining.check_bomb_save().unwrap();
        assert_eq!((mining.impacts, mining.mined), (1, 101));
        assert_eq!(mining.detached.len(), 1);
        assert_eq!(mining.detached[0].native_cells(), 2);
        assert!((0..=102).all(|z| world.material(rod(z)) == Material::Air));
        assert_eq!(world.material(unrelated), Material::Wood);
        assert!(!mining.pending());
    }

    #[test]
    fn split_blast_column_counts_shoot_before_cutting_its_support() {
        use frontier_world::vegetation::PlantVoxel;

        #[derive(Debug)]
        struct Shoot(Cell);
        impl frontier_world::highlands::HighlandsFlora for Shoot {
            fn voxel(&self, c: Cell) -> Option<PlantVoxel> {
                (c == self.0).then_some(PlantVoxel {
                    cell: c, material: Material::Leaf, color: Material::Leaf.color(),
                })
            }
            fn voxel_in_world(&self, c: Cell, world: &World) -> Option<PlantVoxel> {
                let shoot = self.voxel(c)?;
                (world.cell_overrides(offset(c, -IVec3::Y)).0 == Some(Material::Stone))
                    .then_some(shoot)
            }
        }

        // In the ordinary centre-first order the first address of batch
        // two sits immediately above a cell in batch one.
        let root = Cell { x: -11, y: 1_000_000, z: 23 };
        let tip = offset(root, offsets(2).nth(BATCH).unwrap());
        let soil = offset(tip, -IVec3::Y);
        assert!(offsets(2).take(BATCH).any(|p| offset(root, p) == soil));
        let mut world = World::highlands(7).with_highlands_flora(std::sync::Arc::new(Shoot(tip)));
        world.set(soil, Material::Stone);
        assert_eq!(world.material(tip), Material::Leaf);
        let mut mining = Mining::new(false);
        mining.blast_at_strength(&mut world, center(root), 2);
        mining.advance_blast(&mut world);
        assert_eq!((mining.impacts, mining.mined), (1, 2));
        for c in [tip, soil] {
            assert_eq!(world.cell_overrides(c).0, Some(Material::Air));
        }
    }

    #[test]
    fn uncapped_blast_continues_across_batches() {
        let mut world = World::empty(24);
        let mut mining = Mining::new(false);
        let root = Cell::from_meters([0.; 3]);
        let late = offset(root, offsets(125).nth(BATCH).unwrap());
        world.set_batch([(root, Material::Wood), (late, Material::Stone)]);
        mining.blast_at_strength(&mut world, center(root), 125);
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(world.material(late), Material::Stone);
        mining
            .support
            .finish(&mut world, &mut mining.detached)
            .unwrap();
        mining.advance_bomb(&mut world, 1., None);
        assert_eq!(world.material(late), Material::Air);
        assert_eq!(mining.impacts, 1);
    }

    fn earth_blast_fixture() -> (World, Cell) {
        assert!(frontier_world::volume_fbm::earth::enabled());
        let seed = 3744885251;
        let (x, z) = (11150 * 16, 19104 * 16);
        let y = frontier_world::highlands::column(seed, x, z).ground_top - 1;
        let root = Cell { x, y, z };
        let mut base = frontier_habitat::world(seed);
        // A prior construction isolated from the crater. Rebuilding all
        // pages gets more expensive as the player edits elsewhere.
        base.replay_terrain_edits((0..131072).map(|i| {
            let cell = Cell { x: x + 128 + i % 128, y: y + i / 16384, z: z + i / 128 % 128 };
            (cell, Material::Stone)
        }));
        (base, root)
    }

    #[test]
    #[ignore = "release-only paired CPU edit timings, Earth source"]
    fn earth_blast_edit_cost() {
        use crate::highland_edits::Edits;
        use std::time::Instant;
        let (base, root) = earth_blast_fixture();
        let measure = |multiplier, optimized| {
            let mut world = base.clone();
            let mut pages = Edits::new(&world);
            let start = Instant::now();
            let area = offsets(multiplier).map(|d| offset(root, d));
            let hits = if optimized {
                let mut report = ejecta::Report::new(contact::PulseReport { budget_j: pulse_budget_j(multiplier), ..Default::default() });
                let mut sample = ejecta::Selection::new(root, &report, 0);
                let (hits, mask) = world.excavate_indexed(area, |c,m,t| sample.observe(c,m,t));
                std::hint::black_box(mask);
                let mut chips = Vec::new();
                sample.publish(&mut report, &mut chips, center(root), &HashMap::new());
                std::hint::black_box((chips, report));
                hits
            } else {
                world.excavate_batch(area)
            };
            let cpu = start.elapsed();
            let start = Instant::now();
            assert!(pages.update(&world));
            let packing = start.elapsed();
            std::hint::black_box(&pages);
            (hits, world, [cpu.as_secs_f64() * 1e3, packing.as_secs_f64() * 1e3])
        };
        for (strength, repeats) in [(1, 7), (25, 3)] {
            let mut times = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            for i in 0..=repeats {
                let mut pair = [measure(strength, i % 2 == 1), measure(strength, i % 2 == 0)];
                if i % 2 == 1 { pair.swap(0, 1); }
                let [(a, old, t), (b, new, u)] = pair;
                assert!(a == b && old.terrain_edits().eq(new.terrain_edits()));
                assert!(old.fluid_edits().eq(new.fluid_edits()));
                if i == 0 {
                    println!("Earth {strength}x, {} hits per pair, {repeats} measured pairs", a.len());
                    // Exercise the same worker inputs with and without interior
                    // cells. Check grouping, pivots, pigments and world ownership.
                    // Isolate the thread-local column and atlas caches. The worker
                    // creation cost is outside both elapsed samples.
                    let support = |mut scene: World, mut changed: Vec<Cell>, reduced: bool| std::thread::spawn(move || {
                        let timer = Instant::now();
                        if reduced {
                            retain_boundary(&mut changed, root, squared_radius(strength));
                        }
                        changed.sort_unstable();
                        changed.dedup();
                        let result = scene.excavate_loaded(&changed);
                        let ms = timer.elapsed().as_secs_f64() * 1e3;
                        (scene, result, changed.len(), ms)
                    }).join().unwrap();
                    let (source, (rocks, plants), count, full_ms) = support(old, a, false);
                    let (test, (r, p), reduced, face_ms) = support(new, b, true);
                    assert!(source.terrain_edits().eq(test.terrain_edits()));
                    assert!(source.fluid_edits().eq(test.fluid_edits()));
                    assert_eq!(rocks.len(), r.len());
                    assert_eq!(plants.len(), p.len());
                    for (before, after) in rocks.iter().zip(&r) {
                        assert_eq!(before.runs(), after.runs());
                    }
                    for (before, after) in plants.iter().zip(&p) {
                        assert_eq!(before.pivot, after.pivot);
                        assert_eq!(before.module, after.module);
                        assert_eq!(before.voxels, after.voxels);
                    }
                    println!("Earth {strength}x support seeds {count} -> {reduced}, fresh workers control-first \
                              ms {full_ms:.3} -> {face_ms:.3}, {} rocks and {} plants", r.len(), p.len());
                    continue;
                }
                for (series, sample) in times.iter_mut().zip([t[0], u[0], t[1], u[1]]) {
                    series.push(sample);
                }
            }
            let medians = times.map(|mut series| {
                series.sort_unstable_by(f64::total_cmp);
                series[series.len()/2]
            });
            println!("Earth {strength}x median ms [old cut, new cut, old pack, new pack] {medians:.3?}");
        }
    }

    #[test]
    #[ignore = "opt-in release Earth blast through structural transfer and landing"]
    fn earth_blast_releases_supported_deck() {
        assert!(crate::physics::enabled());
        let (mut world, root) = earth_blast_fixture();
        // At 125x the closed sphere has radius 100. The post goes in the
        // first batch and the marker in the last. The floor and deck are
        // one cell below and above the post, both outside the sphere.
        let post = offset(root, IVec3::Z * 100);
        let late = offset(root, IVec3::X * 100);
        let mut edits = vec![(late, Material::Stone)];
        let mut deck = Vec::new();
        for x in -1..=9 {
            for z in -5..=4 {
                for y in -1..=3 {
                    let c = offset(post, IVec3::new(z, y, x));
                    // Leave a one-cell air gap to the sides and roof.
                    // The rear wall connects the roof to the landing pad.
                    let m = if c == post || (x >= 0 && (y == -1 || y == 3 || x == 9)) {
                        Material::Stone
                    } else if y == 1 && (0..8).contains(&x) && (-4..4).contains(&z) {
                        deck.push(c);
                        Material::Wood
                    } else {
                        Material::Air
                    };
                    edits.push((c, m));
                }
            }
        }
        // Bridge any caves in the column under the pad to continuous rock.
        let bottom = (frontier_world::highlands::height_range()[0] / voxel_size()) as i64;
        edits.extend((bottom..post.y - 1)
            .map(|y| Cell { y, ..post })
            .filter(|&c| !frontier_world::highlands::material(world.seed(), c).is_blocking())
            .map(|c| (c, Material::Stone)));
        world.replay_terrain_edits(edits);
        let mut mining = Mining::new(false);
        let mut placed = deck.clone();
        placed.push(post);
        mining.terrain_changed(&world, placed, Vec3::ZERO);
        mining.finish_pending(&mut world).unwrap();
        assert!(!mining.pending() && mining.detached.is_empty());
        assert_eq!(deck.len(), 64);
        assert_eq!(world.material(post), Material::Stone);
        assert!(deck.iter().all(|&c| world.material(c) == Material::Wood));

        let dt = crate::physics::seconds(crate::physics::BODY);
        let mut pages = crate::highland_edits::Edits::new(&world);
        pages.take_queued_edit_bytes();
        mining.support.times_ms = [0.; 2];
        let mut phases = Vec::new();
        let mut queued = Vec::new();
        let intact = world.clone();
        let samples = blast_columns(125).map(|(_, _, h)| 2 * h as usize + 1).sum::<usize>();
        let batches = samples.div_ceil(BATCH);
        // One frontier pass after the direct batches. A support barrier
        // at each step detects early releases and prevents a moving pose
        // from obscuring the exact source address at transfer.
        for i in 0..=batches {
            let start = Instant::now();
            if i == 0 {
                mining.blast_at_strength(&mut world, center(root), 125);
            } else {
                mining.advance_bomb(&mut world, dt, None);
            }
            let cut = start.elapsed();
            let start = Instant::now();
            mining.finish_pending(&mut world).unwrap();
            let drain = start.elapsed();
            let start = Instant::now();
            pages.update(&world);
            queued.push(pages.take_queued_edit_bytes());
            phases.push([cut, drain, start.elapsed()].map(|t| t.as_secs_f64() * 1e3));
            let marker = if i + 1 < batches { Material::Stone } else { Material::Air };
            assert_eq!(world.material(post), Material::Air);
            assert_eq!(world.material(late), marker);
            pages.assert_terrain_edit(post, Material::Air);
            pages.assert_terrain_edit(late, marker);
            assert_eq!(mining.check_bomb_save().is_ok(), i == batches);
            assert_eq!(mining.support.cutting, i < batches);
            if i < batches {
                assert!(mining.detached.is_empty());
                for &c in &deck {
                    assert_eq!(world.material(c), Material::Wood);
                    pages.assert_terrain_edit(c, Material::Wood);
                }
            }
        }
        assert_eq!(mining.impacts, 1);
        assert!(!mining.pending());
        assert!(matches!(mining.bomb, State::Burst { frontier: None, .. }));
        assert!(queued.last().copied().unwrap() > 0);

        // Other parts of the crater can also release. Each deck cell must
        // have exactly one new owner and no remaining terrain copy.
        let mut owner = None;
        for &c in &deck {
            assert_eq!(world.cell_overrides(c).0, Some(Material::Air));
            pages.assert_terrain_edit(c, Material::Air);
            let mut copies = mining.detached.iter().filter_map(|b| {
                let (p, _, _) = b.terrain_columns();
                let local = Cell { x: c.x - p.x, y: c.y - p.y, z: c.z - p.z };
                b.local_material(local).map(|m| (b, m))
            });
            let (body, m) = copies.next().expect("missing deck cell");
            assert!(copies.next().is_none(), "duplicate owner at {c:?}");
            assert_eq!(m, Material::Wood);
            assert_eq!(body.native_cells(), deck.len());
            assert_eq!(*owner.get_or_insert(body.id), body.id);
        }
        let id = owner.unwrap();
        let deck_state = |m: &Mining| {
            let b = m.detached.iter().find(|b| b.id == id).expect("deck lost");
            assert_eq!(b.native_cells(), deck.len());
            (b.world_pose().0, b.sleeping())
        };
        let (release, sleeping) = deck_state(&mining);
        assert!(!sleeping);
        println!("Earth 125x, {} direct hits, {} released bodies, CPU ms per batch then frontier \
                  [advance, drain, pack + ranges] {phases:.3?}, worker [support, build] ms {:.3?}, \
                  planned edit bytes without GPU growth or lighting {queued:?}",
                 mining.mined, mining.detached.len(), mining.support.times_ms);

        let direct_hits = mining.mined;
        let camera = Camera { position: center(post) + DVec3::Y * 1.5, ..Camera::fixture() };
        let mut ticks = Vec::new();
        for _ in 0..180 {
            let start = Instant::now();
            mining.advance_in_scene(&mut world, camera, false, dt, None, None, None, None);
            if mining.pending() {
                mining.finish_pending(&mut world).unwrap();
            }
            ticks.push(start.elapsed().as_secs_f64() * 1e3);
            if mining.bomb.ready() && !mining.pending() && deck_state(&mining).1 {
                break;
            }
        }
        let (landed, sleeping) = deck_state(&mining);
        assert!(mining.bomb.ready() && !mining.pending() && sleeping);
        assert!(landed.distance(release - DVec3::Y * voxel_size()) < 0.003);
        assert_eq!(world.material(offset(post, -IVec3::Y)), Material::Stone);
        assert!(deck.iter().all(|&c| world.material(c) == Material::Air));
        assert_eq!(mining.settled_material(offset(post, IVec3::Z * 4)), Some(Material::Wood));
        println!("Earth landing and flash, {} synchronous scene steps including drains, \
                  total {:.3} ms, worst {:.3} ms", ticks.len(), ticks.iter().sum::<f64>(),
                 ticks.into_iter().fold(0., f64::max));

        // Keep the independent point-query oracle out of timed work.
        // It must see each shoot before any part of its stem was cut.
        let expected = offsets(125).filter(|&p| {
            !matches!(intact.material_without_fluid(offset(root, p)), Material::Air | Material::Water)
        }).count();
        assert_eq!(direct_hits, expected);
    }

    #[test]
    #[ignore = "requires Earth provider at startup"]
    fn earth_throw_changes_native_ground_and_render_edits() {
        let seed = 3744885251;
        assert!(frontier_world::volume_fbm::earth::enabled());
        let mut world = frontier_habitat::world(seed);
        let x = 11150 * 16;
        let z = 19104 * 16;
        let y = frontier_world::highlands::column(seed, x, z).ground_top;
        let ground = Cell { x, y: y - 1, z };
        let camera = Camera {
            position: center(ground) + DVec3::Y * 1.75,
            pitch: -std::f32::consts::FRAC_PI_2,
            yaw: 0.,
            ..Camera::fixture()
        };
        let mut mining = Mining::new(false);
        let before = crate::highland_edits::pack(&world);
        assert!(world.material(ground).is_blocking());
        let mut grids = crate::pickaxe_demo::Grids::default();
        mining.bomb.draw(camera, true, &mut grids);
        assert_eq!(grids.grid.len(), 1);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 1.3, None);
        assert!(mining.mined > 100);
        assert_eq!(world.material_without_fluid(ground), Material::Air);
        assert_ne!(crate::highland_edits::pack(&world), before);
        assert!(world
            .material_without_fluid(offset(ground, IVec3::NEG_Y * 25))
            .is_blocking());
        let small = mining.mined;
        mining.blast_at_strength(&mut world, center(ground), 25);
        assert!(mining.mined > small);
        assert_eq!(
            world.material_without_fluid(offset(ground, IVec3::NEG_Y * 25)),
            Material::Air
        );
        assert!(!crate::highland_edits::pack(&world).is_empty());
    }

    #[test]
    fn swept_throw_stops_on_single_cell_wall_then_auto_detonates() {
        let mut world = World::empty(7);
        let camera = Camera {
            position: DVec3::new(-1., 0., 0.),
            yaw: 0.,
            pitch: 0.,
            ..Camera::fixture()
        };
        let wall = Cell::from_meters([-1., 0., 3.]);
        world.set_batch((-5..=14).map(|y| (offset(wall, IVec3::Y * y), Material::Stone)));
        let mut mining = Mining::new(false);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 0.45, None);
        assert!(
            matches!(mining.bomb, State::Armed { point, mount: Mount::Terrain(_), .. } if point.z < 3. && point.z > 2.8)
        );
        assert_eq!(world.material(wall), Material::Stone);
        mining.advance_bomb(&mut world, 0.9, None);
        assert_eq!(world.material(wall), Material::Air);
        assert_eq!(mining.mined, 20);
        assert_eq!(mining.impacts, 1);
        mining.advance_bomb(&mut world, FLASH, None);
        assert!(mining.bomb.ready());
    }

    #[test]
    fn remote_blast_respects_native_radius_and_can_rearm() {
        let mut world = World::empty(42);
        let camera = Camera {
            position: DVec3::splat(-0.125),
            ..Camera::fixture()
        };
        let mut mining = Mining::new(false);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 0.3, None);
        let State::Armed { point, .. } = mining.bomb else {
            panic!()
        };
        let root = Cell::from_meters(point.to_array());
        let edge = offset(root, IVec3::X * RADIUS);
        let outside = offset(edge, IVec3::Y);
        world.set_batch([
            (root, Material::Wood),
            (edge, Material::Leaf),
            (outside, Material::Stone),
        ]);
        mining.throw_or_detonate(&mut world, camera);
        assert_eq!(world.material(root), Material::Air);
        assert_eq!(world.material(edge), Material::Air);
        assert_eq!(world.material(outside), Material::Stone);
        mining.advance_bomb(&mut world, 1., None);
        mining.throw_or_detonate(&mut world, camera);
        mining.advance_bomb(&mut world, 3.1, None);
        assert!(matches!(mining.bomb, State::Burst { .. }));
    }
}
