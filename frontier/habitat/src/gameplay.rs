//! Native vegetation in game coordinates.
use super::{field, habitat, highlands_shoots};
use frontier_world::{highlands, World};
use glam::IVec3;
use std::cell::RefCell;

/// Immutable native models shared by gameplay and the renderer. Shadow maps
/// are appended only to the renderer's own copy.
pub fn atlas() -> &'static [u32] {
    static ATLAS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    ATLAS.get_or_init(|| habitat::models(true))
}

// Cache the two vertical site candidates and climate for coherent probes.
struct LocalPlants {
    seed: u64,
    origin: IVec3,
    climate: Vec<u32>,
    ready: [u32; habitat::CLIMATE_SIDE],
    prepared: Option<[i32; 2]>,
    sampler: field::Sampler,
    cursor: habitat::Cursor,
}
impl LocalPlants {
    fn prepare_climate(&mut self, p: IVec3) {
        let tile = [p.x >> 7, p.z >> 7];
        if self.prepared == Some(tile) {
            return;
        }
        // Cover the query and its possible stand owners one 8 m site
        // away. A shifted stand can cross a 512 m climate boundary.
        // The union of their bilinear stencils needs at most nine knots.
        let base = self.origin >> 3u32;
        let range = |t: i32, origin: i32| {
            let first = ((t - 1) >> 6) - origin;
            let last = ((t + 1) >> 6) - origin + 1;
            first as usize..=last as usize
        };
        for j in range(tile[1], base.z) {
            for i in range(tile[0], base.x) {
                if self.ready[j] & (1 << i) == 0 {
                    self.climate[j * habitat::CLIMATE_SIDE + i] = habitat::climate::earth_knot(
                        self.seed as u32,
                        base.x + i as i32,
                        base.z + j as i32,
                        field::earth::climate_point,
                    );
                    self.ready[j] |= 1 << i;
                }
            }
        }
        self.prepared = Some(tile);
    }
}
thread_local! {
    static PLANTS:RefCell<Option<LocalPlants>>=const{ RefCell::new(None) };
}
#[derive(Debug)]
struct Flora(u64);

/// Construct a playable world with native trees, cave formations and ground cover.
pub fn world(seed: u64) -> World {
    planted(seed, None)
}

/// Construct the same world with an editable graded runway.
pub fn airfield(seed: u64, strip: frontier_world::DirtRunway) -> World {
    planted(seed, Some(strip))
}

fn planted(seed: u64, strip: Option<frontier_world::DirtRunway>) -> World {
    let base = World::highlands(seed);
    let world = match strip {
        Some(strip) => {
            let terrain = base.fbm_terrain().unwrap().clone().with_dirt_runway(strip);
            World::from_fbm_terrain(terrain)
        }
        None => base,
    };
    world.with_highlands_flora(std::sync::Arc::new(Flora(seed)))
}

impl Flora {
    fn altitude() -> std::ops::Range<i64> {
        -1536..if field::earth::enabled() { 32768 } else { 4096 }
    }

    fn lookup(&self, cell: frontier_world::Cell) -> Option<(habitat::Site, IVec3)> {
        self.at_site(cell, |site, p, _, _| Some((site?, p)))
    }
    fn plant(
        &self,
        cell: frontier_world::Cell,
        world: Option<&World>,
    ) -> Option<frontier_world::vegetation::PlantVoxel> {
        self.at_site(cell, |site, p, a, sampler| match site {
            Some(site) => Self::sample(site, p, cell),
            None => highlands_shoots::shoot(a, sampler, p, cell, world),
        })
    }
    fn at_site<T>(
        &self,
        cell: frontier_world::Cell,
        sample: impl FnOnce(Option<habitat::Site>, IVec3, &habitat::Audit<'_>, &mut field::Sampler) -> Option<T>,
    ) -> Option<T> {
        self.with_local(cell, |l, p| {
            let v = habitat::Audit {
                recipe: highlands::recipe(self.0),
                origin: l.origin,
                climate: &l.climate,
                atlas: atlas(),
            };
            let site = v.lookup(p, &mut l.sampler, &mut l.cursor).copied();
            sample(site, p, &v, &mut l.sampler)
        })
    }

    fn with_local<T>(
        &self,
        cell: frontier_world::Cell,
        query: impl FnOnce(&mut LocalPlants, IVec3) -> Option<T>,
    ) -> Option<T> {
        let y = cell.y.checked_sub(i64::from(highlands::DATUM))?;
        if !Self::altitude().contains(&y) {
            return None;
        }
        let p = IVec3::new(cell.x.try_into().ok()?, y as i32, cell.z.try_into().ok()?);
        PLANTS.with_borrow_mut(|slot| {
            let origin = ((p >> 10u32) - IVec3::splat(112)).with_y(-24);
            if slot
                .as_ref()
                .is_none_or(|v| v.seed != self.0 || (v.origin - origin).abs().max_element() > 64)
            {
                let mut climate = Vec::new();
                if field::earth::enabled() {
                    climate.resize(habitat::CLIMATE_SIDE.pow(2), 0);
                } else {
                    habitat::climate(origin, &mut climate, self.0 as u32);
                }
                *slot = Some(LocalPlants {
                    seed: self.0,
                    origin,
                    climate,
                    ready: [0; habitat::CLIMATE_SIDE],
                    prepared: None,
                    sampler: field::Sampler::new(highlands::recipe(self.0)),
                    cursor: Default::default(),
                });
            }
            let l = slot.as_mut().unwrap();
            if field::earth::enabled() {
                l.prepare_climate(p);
            }
            query(l, p)
        })
    }
    // For an 8-cell page, fill the exact blocker bits. A 32-cell query
    // requests no raster and stops at the first possible site overlap.
    fn blocking_sites(
        &self, origin: frontier_world::Cell, side: i32, mut raster: Option<&mut [u64; 8]>,
    ) -> Option<()> {
        let y = origin.y.checked_sub(i64::from(highlands::DATUM))?;
        if !Self::altitude().contains(&y) { return Some(()); }
        self.with_local(origin, |local, p| {
            let audit = habitat::Audit {
                recipe: highlands::recipe(self.0), origin: local.origin,
                climate: &local.climate, atlas: atlas(),
            };
            // One sector contains this whole page. The four candidate
            // disks never overlap, even at a 64 m terrain boundary.
            debug_assert!(matches!(side, 8 | 32) && (p.x | p.y | p.z) & (side-1) == 0);
            for key in audit.page_keys(p) {
                let sites = audit.sites_for_key(key, &mut local.sampler, &mut local.cursor);
                for &site in sites.iter().flatten() {
                    let root = site.root - p;
                    let (r, height) = site.extent(audit.atlas);
                    let lo = (root - IVec3::new(r, 0, r)).max(IVec3::ZERO);
                    let hi = (root + IVec3::new(r + 1, height, r + 1)).min(IVec3::splat(side));
                    if lo.cmpge(hi).any() { continue; }
                    let bits = raster.as_deref_mut()?;
                    for z in lo.z..hi.z {
                        for x in lo.x..hi.x {
                            let column = p + IVec3::new(x, 0, z);
                            for y in lo.y..hi.y {
                                let q = column + IVec3::Y * y;
                                if site.pigment(q, audit.atlas).is_some_and(|v| Self::material(site, v).is_blocking()) {
                                    bits[z as usize] |= 1 << (x + 8 * y);
                                }
                            }
                        }
                    }
                }
            }
            Some(())
        })
    }
    fn material(site: habitat::Site, pigment: u32) -> frontier_world::Material {
        use frontier_world::Material;
        if site.is_stone() {
            Material::Stone
        } else if pigment & (1 << 24) != 0 {
            Material::Leaf
        } else if site.is_flower() {
            Material::Flower
        } else {
            Material::Wood
        }
    }
    fn sample(
        site: habitat::Site,
        p: IVec3,
        cell: frontier_world::Cell,
    ) -> Option<frontier_world::vegetation::PlantVoxel> {
        let pigment = site.pigment(p, atlas())?;
        let material = Self::material(site, pigment);
        let color = [0, 8, 16].map(|n| ((pigment >> n) & 255u32) as f32 / 255.);
        Some(frontier_world::vegetation::PlantVoxel {
            cell,
            material,
            color,
        })
    }
}

#[test]
fn highlands_local_climate_matches_bulk_across_site_and_seed_changes() {
    use habitat::CLIMATE_SIDE;
    let mut bulk = Vec::new();
    let mut source = None;
    for seed in [93, u64::MAX, 93] {
        for (x, z) in [
            (-8193, -1),
            (-8192, 0),
            (-1, -8191),
            (1, 8191),
            (8192, 8192),
            (73729, -65537),
            (0, 0),
        ] {
            let cell = frontier_world::Cell { x, y: 100, z };
            Flora(seed)
                .with_local(cell, |a, p| {
                    if source != Some((seed, a.origin)) {
                        bulk.clear();
                        habitat::climate(a.origin, &mut bulk, seed as u32);
                        source = Some((seed, a.origin));
                    }
                    for dx in [-128, 0, 128] {
                        for dz in [-128, 0, 128] {
                            let c = ((p + IVec3::new(dx, 0, dz)) >> 13u32) - (a.origin >> 3u32);
                            let i = c.x as usize + CLIMATE_SIDE * c.z as usize;
                            for offset in [0, 1, CLIMATE_SIDE, CLIMATE_SIDE + 1] {
                                assert_eq!(a.climate[i + offset], bulk[i + offset]);
                            }
                        }
                    }
                    Some(())
                })
                .unwrap();
        }
    }
}

impl highlands::HighlandsFlora for Flora {
    fn may_intersect(&self, region: frontier_world::volume_summary::CellBounds) -> bool {
        let datum = i64::from(highlands::DATUM);
        region.max.y > datum + Self::altitude().start && region.min.y < datum + Self::altitude().end
    }
    fn blocking_material(
        &self,
        cell: frontier_world::Cell,
        _: &World,
    ) -> Option<frontier_world::Material> {
        // Understorey shoots are exclusively nonblocking leaves and flowers.
        let (site, p) = self.lookup(cell)?;
        let material = Self::material(site, site.pigment(p, atlas())?);
        material.is_blocking().then_some(material)
    }
    fn blocking_page(&self, origin: frontier_world::Cell) -> Option<[u64; 8]> {
        let mut bits = [0; 8];
        self.blocking_sites(origin, 8, Some(&mut bits))?;
        Some(bits)
    }
    fn clear_blocking_tile(&self, origin: frontier_world::Cell) -> bool {
        self.blocking_sites(origin, 32, None).is_some()
    }
    fn support_radius(&self) -> Option<[u32; 3]> {
        // Atlas sites lie within 56 horizontal cells of their anchor.
        // lookup only accepts the current or preceding 256-cell layer.
        // site requires a solid lower endpoint (upper for hanging stone).
        Some([56, 511, 56])
    }
    fn voxel(&self, cell: frontier_world::Cell) -> Option<frontier_world::vegetation::PlantVoxel> {
        self.plant(cell, None)
    }
    fn voxel_in_world(&self, cell: frontier_world::Cell, world: &World) -> Option<frontier_world::vegetation::PlantVoxel> {
        self.plant(cell, Some(world))
    }
    fn tree_root(&self, cell: frontier_world::Cell) -> Option<frontier_world::Cell> {
        let (site, _) = self.lookup(cell)?;
        site.is_tree().then(|| Self::root(site))
    }
    fn tree_model(
        &self,
        cell: frontier_world::Cell,
    ) -> Option<frontier_world::vegetation::PlantModel> {
        let (site, _) = self.lookup(cell)?;
        site.is_tree().then(|| Self::expand(site))
    }
    fn atlas_owner(
        &self,
        cell: frontier_world::Cell,
    ) -> Option<(frontier_world::Cell, frontier_world::Material)> {
        let (site, p) = self.lookup(cell)?;
        Some((Self::root(site), Self::sample(site, p, cell)?.material))
    }
    fn atlas_model(&self, cell: frontier_world::Cell) -> Option<frontier_world::vegetation::PlantModel> {
        Some(Self::expand(self.lookup(cell)?.0))
    }
}

impl Flora {
    fn root(site: habitat::Site) -> frontier_world::Cell {
        frontier_world::Cell {
            x: site.root.x.into(),
            y: (site.root.y + highlands::DATUM).into(),
            z: site.root.z.into(),
        }
    }
    fn expand(site: habitat::Site) -> frontier_world::vegetation::PlantModel {
        use frontier_world::{vegetation::PlantModel, Cell};
        let mut voxels = Vec::new();
        let mut min = Cell { x: 0, y: -1, z: 0 };
        let mut max = Cell { x: 1, y: 1, z: 1 };
        site.visit_occupied(atlas(), |p| {
            let local = Cell {
                x: p.x.into(),
                y: p.y.into(),
                z: p.z.into(),
            };
            let v = Self::sample(site, site.root + p, local).expect("occupied atlas page");
            min.x = min.x.min(local.x);
            min.z = min.z.min(local.z);
            max.x = max.x.max(local.x + 1);
            max.y = max.y.max(local.y + 1);
            max.z = max.z.max(local.z + 1);
            voxels.push(v);
        });
        // Keep the original X,Y,Z order for deterministic fracture and saves.
        voxels.sort_unstable_by_key(|v| v.cell);
        PlantModel { voxels, min, max }
    }
}

#[test]
fn highlands_clearance_generated_pages_match_native_plants_and_partial_runway_grades() {
    use frontier_world::{Cell, DirtRunway, Material};
    let verify = |world: &World, p: Cell| {
        let a = Cell { x: p.x & !7, y: p.y & !7, z: p.z & !7 };
        let words = highlands::generated_blocking_page(world, a).unwrap();
        let tile = Cell { x: p.x & !31, y: p.y & !31, z: p.z & !31 };
        if highlands::generated_tile_clear(world, tile) { assert_eq!(words, [0; 8]); }
        for z in 0..8 {
            for x in 0..8 {
                for y in 0..8 {
                    let c = Cell { x: a.x + x, y: a.y + y, z: a.z + z };
                    let set = (words[z as usize] >> (x + 8*y)) & 1 != 0;
                    assert_eq!(set, world.blocking_hit(c).is_some(), "{} {c:?}", world.seed());
                }
            }
        }
        words
    };
    let strip = DirtRunway::new([3, -5], 73, false);
    let [x0, z0] = strip.native_bounds().0;
    let [x1, z1] = strip.native_bounds().1;
    let runway = airfield(93, strip);
    for (x, z) in [(x0, z0), (x1, z1), (x0, -5), (3, z1), (3, -5)] {
        for y in [64, 72, 80] { verify(&runway, Cell { x, y, z }); }
    }
    for seed in [93, u64::MAX, 93] {
        let w = world(seed);
        for x in [-8193, -8192, -8, 0, 8191, 8192] {
            let z = -x - 1;
            let top = highlands::column(seed, x, z).ground_top;
            for y in [top - 1, top + 9, top + 101, -8, 0] {
                verify(&w, Cell { x, y, z });
            }
        }
    }
    // Locate an actual exposed stem, so a mask that silently drops all
    // foliage cannot pass a survey made mostly of air and stone.
    let (seed, x, z) = if field::earth::enabled() {
        (2715813613, -109264, -591344)
    } else { (19, -225 * 128, -385 * 128) };
    let mut w = world(seed);
    let y = highlands::column(seed, x, z).ground_top;
    let mut stem = None;
    'search: for dx in -8..=8 {
        for dz in -8..=8 {
            let p = Cell { x: x + dx * 128, y, z: z + dz * 128 };
            let tree = Flora(seed).with_local(p, |l, q| {
                let a = habitat::Audit { atlas: atlas(), climate: &l.climate,
                    origin: l.origin, recipe: highlands::recipe(seed) };
                [0, -1, 1, -2, 2].into_iter().find_map(|dy| {
                    a.site(a.site_key(q) + IVec3::Y * dy, &mut l.sampler).filter(|s| s.is_tree())
                })
            });
            let Some(tree) = tree else { continue };
            tree.visit_occupied(atlas(), |offset| {
                if offset.y != 24 || stem.is_some() { return; }
                let p = tree.root + offset;
                let c = Cell { x: p.x.into(), y: (p.y + highlands::DATUM).into(), z: p.z.into() };
                if w.blocking_hit(c) == Some(Material::Wood) { stem = Some(c); }
            });
            if stem.is_some() { break 'search; }
        }
    }
    let c = stem.expect("missing native stem near the forest survey");
    let before = verify(&w, c);
    let mut proved = false;
    for rise in (0..=1024).step_by(32) {
        let a = Cell { x: c.x & !31, y: (c.y & !31) + rise, z: c.z & !31 };
        let clear = highlands::generated_tile_clear(&w, a);
        if rise == 0 { assert!(!clear); }
        if !clear { continue; }
        for x in 0..4 {
            for y in 0..4 {
                for z in 0..4 {
                    let p = Cell { x: a.x + 8*x, y: a.y + 8*y, z: a.z + 8*z };
                    assert_eq!(highlands::generated_blocking_page(&w, p), Some([0; 8]));
                }
            }
        }
        proved = true;
        break;
    }
    assert!(proved, "expected an open tile above the tree");
    let a = Cell { x: c.x & !7, y: c.y & !7, z: c.z & !7 };
    w.set(c, Material::Air);
    assert_eq!(w.blocking_hit(c), None);
    assert_eq!(highlands::generated_blocking_page(&w, a), Some(before));
}

#[test]
fn highlands_clearance_and_solid_queries_agree_near_plants() {
    use frontier_world::Cell;
    for (seed, x, z) in [(93, -18160, 8736), (1718846597, -532544, -647680)] {
        let w = world(seed);
        for dx in [-128, -64, -1, 0, 1, 64, 128] {
            let x = x + dx;
            let ground = highlands::column(seed, x, z).ground_top;
            for dy in -2..=128 {
                let c = Cell { x, y: ground + dy, z };
                let m = w.material(c);
                assert_eq!(w.blocking_hit(c), m.is_blocking().then_some(m));
                if m.is_blocking() {
                    assert!(!highlands::clear_sweep(&w, c.center_m(), c.center_m(), 0.));
                }
            }
        }
    }
}

/// Surviving samples of a procedural instance, in its original orientation.
/// Height bounds traversal even for buried remnants. Span includes only
/// exposed samples that can still darken the ground.
pub struct EditedCrown {
    pub root: IVec3,
    /// Exclusive upper bound relative to the root.
    pub height: i32,
    /// Maximum absolute horizontal offset plus one, zero when no shadow remains.
    pub span: i32,
    cells: Vec<[u8; 3]>,
}

impl EditedCrown {
    fn new(root: IVec3) -> Self {
        Self {
            root,
            height: 0,
            span: 0,
            cells: Vec::new(),
        }
    }

    fn retain(&mut self, world: &World, v: IVec3, budget: &mut usize) -> bool {
        let p = self.root + v;
        let at = frontier_world::Cell {
            x: p.x.into(),
            y: (p.y + highlands::DATUM).into(),
            z: p.z.into(),
        };
        // Any override, even the same material, transfers ownership away
        // from the original instance. The placement owns its own shadow.
        if world.cell_overrides(at).0.is_some() || graded(world, at) {
            return true;
        }
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        self.height = self.height.max(v.y + 1);
        // Tree felling deliberately leaves buried template samples alone.
        // A buried remnant must not shadow the surface or grow a new stump.
        if !highlands::material(world.seed(), at).is_blocking() {
            self.span = self.span.max(1 + v.x.abs().max(v.z.abs()));
            self.cells
                .push([(v.x + 56) as u8, v.y as u8, (v.z + 56) as u8]);
        }
        true
    }

    /// Orthographic 128 × 256 depth bytes, same convention as shadow_maps.
    /// Supply a unit sun direction. The unedited atlas is never modified.
    pub fn shadow_depths(&self, sun: glam::Vec3) -> Vec<u8> {
        let projection = habitat::ShadowProjection::new(sun);
        let mut depths = vec![0u8; 128 * 256];
        for &[x, y, z] in &self.cells {
            let p = glam::Vec3::new(x as f32 - 56., y as f32 - 112., z as f32 - 56.);
            let (i, d) = projection.texel(p);
            depths[i] = depths[i].max(d);
        }
        depths
    }
}

fn graded(world: &World, c: frontier_world::Cell) -> bool {
    world
        .fbm_terrain()
        .and_then(|t| t.dirt_runway())
        .is_some_and(|r| {
            let ([x0, z0], [x1, z1]) = r.native_bounds();
            (x0..x1).contains(&c.x) && (z0..z1).contains(&c.z)
        })
}

/// Resolve edited instances from candidate cells in game coordinates.
/// Visit complete models in root order. Reaching either caller-supplied
/// budget declines unprocessed instances instead of publishing a partial
/// shadow. Cancellation discards the entire batch.
pub fn edited_crowns(
    world: &World,
    candidates: impl IntoIterator<Item = frontier_world::Cell>,
    max_instances: usize,
    mut sample_budget: usize,
    cancelled: impl Fn() -> bool,
) -> Option<Vec<EditedCrown>> {
    let flora = Flora(world.seed());
    let mut sites = std::collections::BTreeMap::new();
    for c in candidates {
        if cancelled() {
            return None;
        }
        if sites.len() >= max_instances {
            break;
        }
        if !graded(world, c) {
            if let Some((site, _)) = flora.lookup(c) {
                sites.insert(site.root.to_array(), site);
            }
        }
    }
    let mut crowns = Vec::with_capacity(sites.len());
    for site in sites.into_values() {
        let mut crown = EditedCrown::new(site.root);
        let mut complete = true;
        site.visit_occupied(atlas(), |v| {
            complete = complete && !cancelled() && crown.retain(world, v, &mut sample_budget);
        });
        if cancelled() {
            return None;
        }
        if complete {
            crowns.push(crown);
        }
    }
    Some(crowns)
}

#[test]
fn edited_crowns_project_only_surviving_owned_samples() {
    use frontier_world::{Cell, Material};
    use glam::Vec3;
    // Offsets are synthetic. Above the highest terrain and below the
    // world floor, the terrain owner is known without building an atlas.
    let mut w = World::highlands(8);
    let root = IVec3::new(-1, 40_000, -2);
    let at = |y: i64| Cell {
        x: -1,
        y: 40_000 + i64::from(highlands::DATUM) + y,
        z: -2,
    };
    let sample = |world: &World, root| {
        let mut owner = EditedCrown::new(root);
        let mut budget = 2;
        for y in [6, 11] {
            assert!(owner.retain(world, y * IVec3::Y, &mut budget));
        }
        owner
    };
    let depth = |owner: &EditedCrown| owner.shadow_depths(Vec3::Y)[128 * 128 + 64];
    let original = sample(&w, root);
    assert_eq!(depth(&original), 11 + 16);
    assert_eq!((original.height, original.span), (12, 1));
    let mut budget = 0;
    assert!(!EditedCrown::new(root).retain(&w, IVec3::ZERO, &mut budget));
    for m in [
        Material::Air,
        Material::Water,
        Material::Wood,
        Material::Leaf,
    ] {
        w.replay_terrain_edits([(at(11), m)]);
        let cut = sample(&w, root);
        assert_eq!((cut.height, cut.span, depth(&cut)), (7, 1, 6 + 16));
        assert_eq!(depth(&sample(&w, root + 128 * IVec3::X)), 11 + 16);
        assert_ne!(cut.shadow_depths(Vec3::X), original.shadow_depths(Vec3::X));
    }
    w.replay_terrain_edits([(at(6), Material::Air)]);
    let erased = sample(&w, root);
    assert_eq!((erased.height, erased.span, depth(&erased)), (0, 0, 0));
    let buried = sample(&w, root.with_y(-30_000));
    assert_eq!((buried.height, buried.span, depth(&buried)), (12, 0, 0));
}

/// Native trunk cuts shared by the seed 19 grove trial and destruction test.
pub fn forest_slices(w: &World) -> Vec<Vec<frontier_world::Cell>> {
    use frontier_world::{Cell, Material};
    let origin = IVec3::new(-140, -24, -160);
    let mut climate = Vec::new();
    habitat::climate(origin, &mut climate, 19);
    let recipe = highlands::recipe(19);
    let mut sampler = field::Sampler::new(recipe);
    let audit = habitat::Audit {
        atlas: atlas(),
        climate: &climate,
        origin,
        recipe,
    };
    // Search around the forest start and cut a full trunk cross-section.
    let mut trunks = Vec::new();
    let mut sites: Vec<_> = (-229i32..=-212)
        .flat_map(|x| (-390i32..=-373).map(move |z| (x, z)))
        .collect();
    sites.sort_by_key(|&(x, z)| (x + 225).pow(2) + (z + 385).pow(2));
    'survey: for (x, z) in sites {
        for y in 4..=8 {
            let Some(site) = audit.site(IVec3::new(x, y, z), &mut sampler) else {
                continue;
            };
            if !site.is_tree() || site.height_m(atlas()) < 4. {
                continue;
            }
            let mut cuts = Vec::new();
            for dx in -40..=40 {
                for dz in -40..=40 {
                    let p = site.root + IVec3::new(dx, 24, dz);
                    if !site.occupied(p, atlas()) {
                        continue;
                    }
                    let c = Cell {
                        x: p.x.into(),
                        y: (p.y + highlands::DATUM).into(),
                        z: p.z.into(),
                    };
                    if w.material(c) == Material::Wood {
                        cuts.push(c);
                    }
                }
            }
            if cuts.is_empty() {
                continue;
            }
            trunks.push(cuts);
            if trunks.len() == 6 {
                break 'survey;
            }
        }
    }
    trunks
}

#[test]
fn highlands_forest_cut_releases_six_native_crowns_once() {
    use frontier_world::{Cell, Material};
    let mut w = world(19);
    let trunks = forest_slices(&w);
    assert_eq!(trunks.len(), 6);
    let cuts: Vec<_> = trunks.concat();
    w.replay_terrain_edits(cuts.iter().map(|&c| (c, Material::Air)));
    let pieces = w.detach_cut_trees(&cuts);
    let crowns = edited_crowns(
        &w, w.terrain_edits().map(|(c, _)| c), usize::MAX, usize::MAX, || false,
    ).unwrap();
    assert!(crowns.iter().any(|c| c.height <= 24));
    for crown in crowns {
        let IVec3 { x, y, z } = crown.root;
        let root = Cell {
            x: x.into(),
            y: (y + highlands::DATUM).into(),
            z: z.into(),
        };
        let (site, _) = trunks
            .iter()
            .flatten()
            .filter_map(|c| Flora(19).lookup(*c))
            .find(|(site, _)| site.root == IVec3::new(x, y, z))
            .unwrap();
        site.visit_occupied(atlas(), |v| {
            if v.y >= crown.height {
                assert_eq!(
                    w.material(Cell {
                        x: root.x + i64::from(v.x),
                        y: root.y + i64::from(v.y),
                        z: root.z + i64::from(v.z)
                    }),
                    Material::Air
                );
            }
        });
    }
    let mut occupied = std::collections::HashSet::new();
    for v in pieces.iter().flat_map(|b| &b.voxels) {
        assert!(occupied.insert(v.cell));
        assert_eq!(w.material(v.cell), Material::Air);
    }
    for trunk in trunks {
        assert!(
            trunk
                .iter()
                .any(|c| occupied.contains(&Cell { y: c.y + 1, ..*c })),
            "no crown above cut {:?}",
            trunk[0]
        );
    }
    assert!(w.detach_cut_trees(&cuts).is_empty());
}
