//! A bounded native construction file. The renderer, collision probes,
//! displacement, inertia and interior mask all consume the same cell set.
//! See examples/punt.hull. Parsing happens only at launch or restore.
use super::*;
use crate::Result;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
    sync::Arc,
};

const MAX_BYTES: usize = 64 * 1024;
const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

#[derive(Default)]
pub(super) struct Shell {
    pub(super) source: String,
    solids: HashMap<IVec3, (Material, bool)>,
    lids: HashSet<IVec3>,
    ports: HashSet<IVec3>,
    cargo: HashSet<IVec3>,
    pub(super) bow: Vec3,
    pub(super) mid: Vec3,
    pub(super) half_extent: Vec3,
    pub(super) radius: f32,
}

impl Shell {
    pub(super) fn read(path: &Path) -> Result<Arc<Self>> {
        let mut source = String::new();
        std::fs::File::open(path)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut source)?;
        Self::parse(&source)
    }

    pub(super) fn parse(source: &str) -> Result<Arc<Self>> {
        if source.len() > MAX_BYTES {
            return Err("Hull file exceeds 64 KiB".into());
        }
        let mut shell = Self::default();
        for (i, line) in source.lines().enumerate() {
            let mut words = line.split('#').next().unwrap().split_whitespace();
            let Some(kind) = words.next() else { continue };
            let mut coords = [0; 6];
            for v in &mut coords {
                *v = words
                    .next()
                    .and_then(|s| s.parse::<i32>().ok())
                    .ok_or_else(|| {
                        format!("Expected six integer hull coordinates at line {}", i + 1)
                    })?;
            }
            let [x0, y0, z0, x1, y1, z1] = coords;
            if words.next().is_some()
                || x0 < -10
                || x1 > 10
                || x0 > x1
                || y0 < 0
                || y1 > 9
                || y0 > y1
                || z0 < -26
                || z1 > 26
                || z0 > z1
            {
                return Err(format!("Invalid box at hull line {}", i + 1).into());
            }
            for z in z0..=z1 {
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let p = IVec3::new(x, y, z);
                        let unique = match kind {
                            "lid" => shell.lids.insert(p),
                            "port" => shell.ports.insert(p),
                            "cargo" if x > 0 => shell.cargo.insert(p),
                            _ => {
                                let m = match kind {
                                    "wood" | "teal" => Material::Wood,
                                    "stone" => Material::Stone,
                                    "soil" => Material::Soil,
                                    "grass" => Material::Grass,
                                    "sand" => Material::Sand,
                                    "snow" => Material::Snow,
                                    "ice" => Material::Ice,
                                    _ => {
                                        return Err(format!(
                                        "Unknown material or invalid cargo side at hull line {}",
                                        i + 1
                                    )
                                        .into())
                                    }
                                };
                                shell.solids.insert(p, (m, kind == "teal")).is_none()
                            }
                        };
                        if !unique {
                            return Err(format!("Overlapping hull boxes at line {}", i + 1).into());
                        }
                    }
                }
            }
        }
        if !shell.ports.iter().all(|p| shell.solids.contains_key(p)) {
            return Err("Hull ports must mark existing exterior solids".into());
        }
        let bow = shell
            .solids
            .keys()
            .filter(|&p| !shell.ports.contains(p))
            .max_by_key(|p| (p.z, -p.x.abs(), p.y, p.x))
            .ok_or("Missing hull solids")?;
        shell.bow = bow.as_vec3() * E;
        // A carried mass can move the pivot. Bound any arm by the full
        // diagonal including the passenger, cargo and any retained liquid.
        let mut lo = shell.bow;
        let mut hi = lo;
        for p in shell.solids.keys() {
            lo = lo.min(p.as_vec3() * E);
            hi = hi.max(p.as_vec3() * E);
        }
        shell.mid = (lo + hi) * 0.5;
        shell.half_extent = (hi - lo + Vec3::splat(E)) * 0.5;
        let seat = boat_boarding::passenger().center.as_vec3();
        shell.radius = (hi.max(seat) - lo.min(seat)).length();

        // Check every reachable edit up front. A refit must never discover
        // an invalid layout after transferring water or replacing the model.
        let empty = shell.build(Layout::default())?.0;
        let void: HashSet<_> = empty
            .holds
            .iter()
            .flat_map(|h| h.native_cells().iter().copied())
            .collect();
        for &p in &shell.lids {
            if !void.contains(&(p - IVec3::Y))
                || (p.y..=9).any(|y| shell.solids.contains_key(&IVec3::new(p.x, y, p.z)))
                || SIDES.iter().any(|&d| void.contains(&(p + d)))
            {
                return Err("A lid must close an upward opening directly over the hold".into());
            }
        }
        for &p in &shell.cargo {
            if !void.contains(&p) || !void.contains(&IVec3::new(-p.x, p.y, p.z)) {
                return Err("Cargo must fit inside the hold on both sides".into());
            }
        }
        for cargo in [-1, 0, 1] {
            for breach in [false, true] {
                if (cargo == 0 && !breach)
                    || (cargo != 0 && shell.cargo.is_empty())
                    || (breach && shell.ports.is_empty())
                {
                    continue;
                }
                let other = shell.build(Layout { cargo, breach })?.0;
                shell
                    .match_rooms(&empty, &other)
                    .ok_or("Refit changes compartment connectivity")?;
            }
        }
        shell.source = source.to_owned();
        Ok(Arc::new(shell))
    }

    // Test the void before inserting cargo or after removing it. In the
    // loaded geometry the same cells are solid, so no hold owns them.
    pub(super) fn cargo_in(&self, hold: &physics::Hold, side: i32) -> bool {
        side != 0
            && hold
                .native_cells()
                .iter()
                .any(|p| self.cargo.contains(&IVec3::new(p.x * side, p.y, p.z)))
    }

    // Every room must retain at least one immutable cell across all edits.
    pub(super) fn match_rooms(&self, old: &Hull, new: &Hull) -> Option<Vec<usize>> {
        if old.holds.len() != new.holds.len() {
            return None;
        }
        let fixed = |p: &IVec3| {
            !self.ports.contains(p)
                && !self.cargo.contains(p)
                && !self.cargo.contains(&IVec3::new(-p.x, p.y, p.z))
        };
        let mut owners = HashMap::new();
        for (i, h) in new.holds.iter().enumerate() {
            for p in h.native_cells() {
                if fixed(p) {
                    owners.insert(p, i);
                }
            }
        }
        let mut used = HashSet::new();
        let mut result = Vec::new();
        for (i, h) in old.holds.iter().enumerate() {
            let mut target = None;
            for p in h.native_cells() {
                if fixed(p) {
                    let j = *owners.get(p)?;
                    if target.replace(j).is_some_and(|k| k != j) {
                        return None;
                    }
                }
            }
            let j = target?;
            if !used.insert(j) || old.air[i].is_some() != new.air[j].is_some() {
                return None;
            }
            result.push(j);
        }
        Some(result)
    }

    pub(super) fn build(&self, layout: Layout) -> Result<(Hull, Vec<PlantVoxel>)> {
        let mut cells = self.solids.clone();
        let mut parts = Geometry::default();
        if layout.breach {
            for p in &self.ports {
                cells.remove(p);
                parts.openings.push(*p);
            }
        }
        if layout.cargo != 0 {
            for p in &self.cargo {
                cells.insert(
                    IVec3::new(p.x * layout.cargo, p.y, p.z),
                    (Material::Stone, false),
                );
            }
        }
        let seat = IVec3::new(0, 5, 0);
        check_seat(|p| cells.get(&p).map_or(Material::Air, |c| c.0))?;
        let mut connected = HashSet::from([seat]);
        let mut stack = vec![seat];
        while let Some(p) = stack.pop() {
            for d in SIDES.into_iter().chain([IVec3::Y, IVec3::NEG_Y]) {
                let q = p + d;
                if cells.contains_key(&q) && connected.insert(q) {
                    stack.push(q);
                }
            }
        }
        if connected.len() != cells.len() {
            return Err(format!("Disconnected hull or cargo for {layout:?}").into());
        }
        parts.lids.extend(self.lids.iter().copied());
        // Stable material and mass order independent of box order and hash seed.
        let mut order = cells.keys().copied().collect::<Vec<_>>();
        order.sort_unstable_by_key(|p| (p.z, p.y, p.x));
        for p in order {
            let (m, paint) = cells[&p];
            let rim = SIDES
                .iter()
                .any(|&d| self.lids.contains(&(p + d + IVec3::Y)));
            let color = match m {
                Material::Wood if paint => [0.018, 0.17, 0.21],
                Material::Wood if rim => [0.72, 0.43, 0.16],
                Material::Wood => [0.47, 0.21, 0.062],
                _ => m.color(),
            };
            let mut v = wood(p, color);
            v.material = m;
            parts.voxels.push(v);
            parts.points.push((p.as_vec3() * E, true, rim));
        }
        let result = parts.finish(true).ok_or_else(|| {
            format!("Expected enclosed holds with valid exterior ports for {layout:?}")
        })?;
        let void: HashSet<_> = result
            .0
            .holds
            .iter()
            .flat_map(|h| h.native_cells().iter().copied())
            .collect();
        if self.lids.iter().any(|p| !void.contains(&(*p - IVec3::Y))) {
            return Err(format!("Blocked deck opening for {layout:?}").into());
        }
        for (h, air) in result.0.holds.iter().zip(&result.0.air) {
            self.check_air(h, layout, air.is_some())?;
        }
        Ok(result)
    }

    // Each compartment has one gas pressure. An overhang that
    // traps a second isolated bubble would need its own air inventory.
    // Walk down and sideways from the open deck (or tank ceiling).
    fn check_air(&self, hold: &physics::Hold, layout: Layout, sealed: bool) -> Result<()> {
        let mut unseen: HashSet<_> = hold.native_cells().iter().copied().collect();
        for p in hold.ports() {
            unseen.remove(p);
        }
        let mut stack = Vec::new();
        if sealed {
            let top = *unseen
                .iter()
                .max_by_key(|p| p.y)
                .ok_or("Missing tank interior")?;
            unseen.remove(&top);
            stack.push(top);
        } else {
            for p in &self.lids {
                let under = *p - IVec3::Y;
                if unseen.remove(&under) {
                    stack.push(under);
                }
            }
        }
        while let Some(p) = stack.pop() {
            for d in SIDES.into_iter().chain([IVec3::NEG_Y]) {
                if unseen.remove(&(p + d)) {
                    stack.push(p + d);
                }
            }
        }
        if !unseen.is_empty() {
            return Err(format!("Additional trapped air pocket for {layout:?}").into());
        }
        Ok(())
    }
}

// The standard thwart is five rows deep. Require a continuous 43.75 cm
// seat and the ordinary player footprint above it. Convert hull cell
// centres into the corner-origin grid used by the walking controller.
fn check_seat(material: impl Fn(IVec3) -> Material) -> Result<()> {
    if !(-2..=2).all(|z| (-3..=3).all(|x| material(IVec3::new(x, 5, z)).is_blocking())) {
        return Err("The seat requires solid X -3..3, Y 5, Z -2..2".into());
    }
    let edge = f64::from(E);
    let eye = [
        edge * 0.5,
        6. * edge + crate::walking::EYE_HEIGHT,
        edge * 0.5,
    ];
    if crate::walking::aabb_blocked(eye, |c| {
        material(IVec3::new(c.x as i32, c.y as i32, c.z as i32))
    }) {
        return Err("The hull or ballast blocks the rower above the seat".into());
    }
    Ok(())
}

impl Boat {
    pub(crate) fn from_launch(broadside: bool) -> Result<(Self, Vec<DetachedVoxelBody>)> {
        let Some(path) = std::env::var_os("FRONTIER_HULL_FILE") else {
            return Ok(Self::new(broadside));
        };
        if !physics::enabled()
            || !crate::woodland_volume::render_option("FRONTIER_HULL_TRIAL", false)
        {
            return Err("Use FRONTIER_HULL_FILE with tools/hull_64.sh".into());
        }
        let path = Path::new(&path);
        let shell = Shell::read(path)
            .map_err(|e| format!("Hull {} failed to load. {e}", path.display()))?;
        let (mut boat, pieces) = Self::configured_shell(broadside, true, Some(shell));
        boat.oars = oar_hinge::enabled().then(oar_hinge::pair);
        Ok((boat, pieces))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mining::Mining, ocean::Ocean};
    use glam::Vec2;

    const PUNT: &str = include_str!("../../examples/punt.hull");

    #[test]
    fn equal_mass_different_shape_and_material() {
        let shell = Shell::parse(PUNT).unwrap();
        let (wide, wood) = shell.build(Layout::default()).unwrap();
        let (stock, original) = hull(Layout::default(), true);
        assert_eq!(original.len(), wood.len());
        assert_eq!(stock.dry.kg, wide.dry.kg);
        assert!(wide.inertia.x < stock.inertia.x);
        assert!(wide.inertia.z > stock.inertia.z);
        assert_ne!(wide.samples.len(), stock.samples.len());
        let reversed = PUNT.lines().rev().collect::<Vec<_>>().join("\n");
        let (again, cells) = Shell::parse(&reversed)
            .unwrap()
            .build(Layout::default())
            .unwrap();
        assert_eq!(wood, cells);
        assert_eq!(wide.dry.inertia, again.dry.inertia);
        let stone = Shell::parse(&PUNT.replace("wood ", "stone ").replace("teal ", "stone "))
            .unwrap()
            .build(Layout::default())
            .unwrap()
            .0;
        assert_eq!(wide.samples.len(), stone.samples.len());
        let displaced = RHO * E.powi(3) * wide.samples.len() as f32;
        // A thin stone shell can float while dry. Compare the mass at
        // first overtopping (seven full layers plus half the rim layer)
        // as well as the absolute displacement of all 4,876 samples.
        let rim_capacity = RHO * E.powi(3) * (21. * 29. * 7.5);
        assert_eq!(wide.samples.len(), 21 * 29 * 8 + 4);
        assert!(wide.mass < stone.mass && stone.mass < rim_capacity && rim_capacity < displaced);
    }

    #[test]
    fn flooded_stone_punt_sinks_while_timber_surfaces() {
        let stone = PUNT.replace("wood ", "stone ").replace("teal ", "stone ");
        for (source, sinks) in [(PUNT, false), (stone.as_str(), true)] {
            let mut boat =
                Boat::configured_shell(false, true, Some(Shell::parse(source).unwrap())).0;
            let mut ocean = Ocean::default();
            let displaced = RHO * E.powi(3) * boat.hull.samples.len() as f32;
            let dry = boat.hull.mass;
            // Submerge both at rest with all interior air replaced by
            // carried water. No leaks, bailing or prescribed acceleration.
            boat.hull.holds.first_mut().unwrap().fluid.exchange(10.);
            boat.update_payload(boat.hull.com);
            assert_eq!(boat.flood, 1.);
            assert_eq!(boat.hull.mass > displaced, sinks);
            boat.initialized = true;
            boat.center.y = -1.;
            for _ in 0..120 {
                ocean.advance(boat.center, 7, 1. / 30., |_| Vec2::ZERO);
                boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
            }
            eprintln!("Punt dry {dry:.2} kg, flooded {:.2} kg, max displacement {displaced:.2} kg, height {:.2} m at 4 s",boat.hull.mass,boat.center.y);
            if sinks {
                assert!(boat.center.y < -2. && boat.vel.y < 0.);
            } else {
                assert!(boat.center.y > -0.5);
            }
        }
    }

    #[test]
    fn stock_and_punt_leave_boarding_clearance_in_every_layout() {
        let shell = Shell::parse(PUNT).unwrap();
        for cargo in [-1, 0, 1] {
            for breach in [false, true] {
                let layout = Layout { cargo, breach };
                for (_, cells) in [hull(layout, true), shell.build(layout).unwrap()] {
                    let solids: HashMap<_, _> = cells
                        .iter()
                        .map(|c| {
                            (
                                IVec3::new(c.cell.x as i32, c.cell.y as i32, c.cell.z as i32),
                                c.material,
                            )
                        })
                        .collect();
                    check_seat(|p| solids.get(&p).copied().unwrap_or(Material::Air)).unwrap();
                }
            }
        }
        let (mut boat, _) = Boat::configured_shell(false, true, Some(shell));
        boat.initialized = true;
        let eye = boat.exit_eye(1.);
        let velocity = boat.disembark(eye).unwrap();
        assert!(boat.reboard(eye, velocity));
    }

    #[test]
    fn reject_missing_support_obstructions_and_hidden_pockets() {
        for (bad, expected) in [
            (
                PUNT.replace("wood -9 5 -2 9 5 2", "wood -9 5 0 9 5 0"),
                "seat requires",
            ),
            (format!("{PUNT}wood 0 6 0 0 6 0"), "blocks the rower"),
            (format!("{PUNT}cargo 4 6 0 4 6 0"), "blocks the rower"),
            (format!("{PUNT}cargo 9 7 3 9 7 3"), "Blocked deck opening"),
            (
                format!("{PUNT}wood -9 4 -3 9 4 -3\nwood -9 4 3 9 4 3"),
                "trapped air pocket",
            ),
        ] {
            let err = Shell::parse(&bad)
                .err()
                .expect("invalid layout")
                .to_string();
            assert!(err.contains(expected), "{err}");
        }
    }

    #[test]
    fn reject_bad_layout_before_launch() {
        for bad in [
            PUNT.replace("port -1 0 -9 1 0 -7", "port 0 5 0 0 5 0"),
            PUNT.replace("cargo 1 1 4 4 3 9", "cargo 1 5 0 4 5 1"),
            PUNT.replace("lid -9", "lid -8"),
            format!("{PUNT}stone 0 0 0 0 0 0"),
            format!("{PUNT}wood 1 8 26 1 8 26"),
            format!("{PUNT}wood 1 8 26 1 8 2147483647"),
            format!("{PUNT}{}", " ".repeat(MAX_BYTES)),
        ] {
            assert!(Shell::parse(&bad).is_err());
        }
    }

    #[test]
    fn punt_meets_bank_at_its_own_bow() {
        let mut world = frontier_world::World::new(7);
        world.set_batch(
            (-14..=14)
                .flat_map(|x| (1584..=1616).map(move |y| (Cell { x, y, z: 32 }, Material::Stone))),
        );
        let mut boat = Boat::configured_shell(false, true, Some(Shell::parse(PUNT).unwrap())).0;
        let before = crate::destruction::Pose {
            center: DVec3::Y * 100.,
            orientation: Quat::IDENTITY,
        };
        boat.center = before.center + DVec3::Z * 3.;
        boat.rot = Quat::IDENTITY;
        boat.vel = Vec3::Z * 4.;
        boat.bank_contact(&world, before);
        assert_eq!(boat.bank.contacts, 1);
        // The 29-cell punt reaches the plane noticeably later than
        // the stock 53-cell hull in boat_bank's matching test.
        assert!((0.95..1.25).contains(&boat.center.z));
        assert!(boat.vel.z < 4.);
    }

    #[test]
    fn afloat_under_strokes() {
        let mut boat = Boat::configured_shell(false, true, Some(Shell::parse(PUNT).unwrap())).0;
        let mut ocean = Ocean::default();
        for _ in 0..240 {
            ocean.advance(boat.center, 7, 1. / 30., |_| Vec2::ZERO);
            boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [1.; 2]);
        }
        eprintln!("Punt {}", boat.summary());
        assert!(boat.capsize.is_none() && boat.flood < 0.1 && boat.center.y.abs() < 0.5);
        assert!(
            (boat.center - START)
                .as_vec3()
                .dot(boat.start_rot * Vec3::Z)
                > 0.5
        );
    }

    #[test]
    fn tilted_bulkhead_masks_only_the_unflooded_room_for_contacts() {
        let shell = Shell::parse(include_str!("../../examples/bulkhead.hull")).unwrap();
        let (mut b, _) = Boat::configured_shell(false, true, Some(shell));
        b.hull.holds[0].fluid.exchange(4.);
        b.update_payload(b.hull.com);
        b.center = DVec3::new(341., 125., -5200.);
        b.rot = Quat::from_rotation_z(0.31) * Quat::from_rotation_y(0.52);
        b.initialized = true;
        let (pivot, rot) = b.poses()[0];
        let point = |z: f32| pivot + (rot * (Vec3::new(0., 2., z) * E)).as_dvec3();
        let mut surface = crate::voxel_waves::Surface::default();
        surface.dry_hull = b.dry_hull();
        let mut world = frontier_world::World::new(17);
        let cells = [-9., 4., 20.].map(|z| Cell::from_meters(point(z).to_array()));
        world.set_fluid_occupancy(cells.map(|c| (c, true)));
        let water = crate::medium::Water {
            world: &world,
            surface: Some(&surface),
        };
        let mask = b.mask(pivot);
        for (i, z) in [-9., 4., 20.].into_iter().enumerate() {
            let p = point(z);
            let q = (p - pivot).as_vec3().extend(1.);
            let local = Vec3::from_array(mask.rows.map(|r| glam::Vec4::from_array(r).dot(q)));
            let dry = i == 1;
            assert_eq!(mask.interior.dry(local), dry);
            assert_eq!(water.liquid(p).is_none(), dry);
            assert_eq!(water.wet(cells[i]), !dry);
        }
    }

    #[test]
    fn bulkhead_retains_separate_flood_and_slosh_through_patch_and_restart() {
        let shell = Shell::parse(include_str!("../../examples/bulkhead.hull")).unwrap();
        let (mut boat, pieces) = Boat::configured_shell(false, true, Some(shell));
        let mut models = Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, 7);
        let mut ocean = Ocean::default();
        ocean.advance(START, 7, 1. / 30., |_| Vec2::ZERO);
        boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        boat.refit(
            Layout {
                cargo: 0,
                breach: true,
            },
            &mut models,
        );
        boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        assert_eq!(boat.hull.holds.len(), 2);
        let aft = boat.hull.holds[0].fluid.water();
        assert!(aft > 0.);
        assert_eq!(boat.hull.holds[1].fluid.water(), 0.);
        boat.refit(Layout::default(), &mut models);
        assert_eq!(boat.carried_water(), aft);
        let bow = &mut boat.hull.holds[1];
        bow.fluid.exchange(0.12);
        let old = bow.payload().0;
        for _ in 0..20 {
            bow.advance_surface(DVec3::new(3., -9., 0.), 1. / 120.);
        }
        let wet = bow.payload().0;
        assert!((wet.kg - old.kg).abs() < 1e-7 && wet.center.x > old.center.x);
        boat.update_payload(boat.hull.com);
        let saved = boat.encode(&ocean).unwrap();
        let (mut copy, _, other) = Boat::decode(&saved).unwrap();
        assert_eq!(copy.encode(&other).unwrap(), saved);
        for _ in 0..5 {
            boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
            copy.advance(&other.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        }
        assert_eq!(copy.encode(&other).unwrap(), boat.encode(&ocean).unwrap());
    }

    #[test]
    fn custom_model_refit_wake_and_embedded_restore() {
        let shell = Shell::parse(PUNT).unwrap();
        let (mut boat, pieces) = Boat::configured_shell(false, true, Some(shell));
        let mut models = Mining::default();
        models.ingest_detached(pieces, Vec3::ZERO, 7);
        let mut ocean = Ocean::default();
        ocean.advance(START, 7, 1. / 30., |_| Vec2::ZERO);
        let unloaded = boat.hull.dry.kg;
        boat.vel = boat.rot * Vec3::Z;
        boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        assert!(boat.wake[0].1.length() > 0.);
        assert!(boat.wake[3].1.length() > 0.);
        boat.refit(
            Layout {
                cargo: 1,
                breach: true,
            },
            &mut models,
        );
        assert!(boat.hull.com.x > 0.);
        assert_eq!(boat.hull.holds.first().unwrap().ports().len(), 9);
        assert_eq!(
            boat.hull.dry.kg - unloaded,
            (72. * 2650. - 9. * f64::from(physics::PLANK_DENSITY)) * f64::from(E).powi(3)
        );
        boat.advance(&ocean.field, Vec3::ZERO, 1. / 30., [0.; 2]);
        assert!(boat.carried_water() > 0.);
        let saved = boat.encode(&ocean).unwrap();
        assert!(saved.starts_with(b"FVHULL07"));
        let (mut loaded, mut models, sea) = Boat::decode(&saved).unwrap();
        assert_eq!(loaded.encode(&sea).unwrap(), saved);
        assert_eq!(loaded.shell.as_ref().unwrap().source, PUNT);
        loaded.refit(
            Layout {
                cargo: -1,
                breach: false,
            },
            &mut models,
        );
        assert!(loaded.hull.com.x < 0.);
        assert!(loaded.hull.holds.first().unwrap().ports().is_empty());
        loaded.reset(&mut models);
        assert_eq!(loaded.hull.dry.kg, unloaded);
        assert_eq!(loaded.shell.unwrap().source, PUNT);
    }
}
