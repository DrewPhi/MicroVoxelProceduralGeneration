//! Experiment C. Native Earth conifers vs whole-model caching vs reusable
//! branch modules, using the same compact stand clearance and 16 cells/m.
//! Only the laboratory fixture depends on the new plant recipe.
use super::super::{source, stamp_model, stands, Site, PAGES};
use super::{IVec3, Material, Plant, PlantVoxel};
use frontier_world::Cell;
use std::{
    hint::black_box,
    mem::{size_of, size_of_val},
    time::Instant,
};

const BARK: [f32; 3] = [0.167, 0.077, 0.036];
const NEEDLE: [f32; 3] = [0.052, 0.14, 0.065];
const ANGLES: usize = 32;
const LIMBS: usize = ANGLES * 7 * 2;

// 1/64 unit circle, exact quarter turns. No platform-dependent trigonometry
// or random draw order affects the occupied cells.
fn direction(angle: usize) -> (i32, i32) {
    let (x, z) = [
        (64, 0),
        (63, 12),
        (59, 24),
        (53, 36),
        (45, 45),
        (36, 53),
        (24, 59),
        (12, 63),
    ][angle % 8];
    match angle / 8 % 4 {
        0 => (x, z),
        1 => (-z, x),
        2 => (-x, -z),
        _ => (z, -x),
    }
}

fn branch(index: usize) -> Plant {
    let mut out = Plant::default();
    let (x, z) = direction(index);
    let length = 4 * (1 + (index / ANGLES % 7) as i32);
    let sag = if index < LIMBS / 2 { 6 } else { 12 };
    // h(t) = L (7t^3 - sag*t) / 20. A deep hanging branch with an
    // upturned tip, or the more upright form near the top of the tree.
    let point = |r: i32, s: i32| {
        IVec3::new(
            (x * r - z * s) / 64,
            (7 * r * r * r / (length * length) - sag * r) / 20,
            (z * r + x * s) / 64,
        )
    };
    for r in (2..=length).step_by(2) {
        let a = point(r - 2, 0);
        let b = point(r, 0);
        out.stroke(a, b, 0, Material::Wood, BARK);
        for sign in [-1, 1] {
            let tip = point((r + 2).min(length), sign * (1 + (length - r) / 4));
            let tail = tip - IVec3::Y * (1 + (length - r) * sag / 42);
            out.stroke(b, tip, i32::from(r < length), Material::Leaf, NEEDLE);
            out.stroke(tip, tail, 0, Material::Leaf, NEEDLE);
            let twig = point(r, sign * (2 + (length - r) / 5));
            out.stroke(tip, twig, 0, Material::Leaf, NEEDLE);
            out.stroke(
                twig,
                twig - IVec3::Y * (length - r) / 6,
                0,
                Material::Leaf,
                NEEDLE,
            );
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Sample {
    xyz: [i8; 3],
    wood: bool,
}

impl Sample {
    fn position(self) -> IVec3 {
        IVec3::from_array(self.xyz.map(i32::from))
    }
}

// Orthographic views onto x,y and x,z and a sloping view onto x,y+z.
// A unit cube projects to two adjacent strips in y+z coordinates.
// Both pixel axes use the integer lattice. A sloped strip has physical
// height pitch/sqrt(2). Masks encode coverage, not depth or shading.
const VIEWS: usize = 3;
fn rows(p: IVec3) -> [i32; VIEWS] {
    [p.y, p.z, p.y + p.z]
}

struct Strips {
    first: i8,
    bits: Box<[u64]>,
}

struct Module {
    cells: Box<[Sample]>,
    low: IVec3,
    high: IVec3,
    strips: [Strips; VIEWS],
}

impl Module {
    fn from_plant(plant: Plant) -> Self {
        let mut low = IVec3::ZERO;
        let mut high = IVec3::ZERO;
        let mut cells = plant
            .0
            .into_iter()
            .map(|v| {
                let p = pos(&v);
                low = low.min(p);
                high = high.max(p);
                Sample {
                    xyz: p.to_array().map(|i| i8::try_from(i).unwrap()),
                    wood: v.material == Material::Wood,
                }
            })
            .collect::<Vec<_>>();
        // Wood takes precedence over any intersecting needle.
        cells.sort_unstable_by_key(|s| (s.xyz, !s.wood));
        cells.dedup_by_key(|s| s.xyz);
        assert!(low.x >= -32 && high.x < 32);
        let strips = std::array::from_fn(|axis| {
            let first = rows(low)[axis];
            let last = rows(high)[axis] + i32::from(axis == 2);
            let mut bits = vec![0; (last - first + 1) as usize];
            for sample in &cells {
                let p = sample.position();
                let bit = 1u64 << (p.x + 32);
                let v = (rows(p)[axis] - first) as usize;
                bits[v] |= bit;
                if axis == 2 {
                    bits[v + 1] |= bit;
                }
            }
            Strips {
                first: first.try_into().unwrap(),
                bits: bits.into_boxed_slice(),
            }
        });
        Self {
            cells: cells.into_boxed_slice(),
            low,
            high,
            strips,
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.cells)
            + self
                .strips
                .iter()
                .map(|s| size_of_val(&*s.bits))
                .sum::<usize>()
    }
}

fn library() -> Vec<Module> {
    let mut modules = (0..LIMBS)
        .map(|i| Module::from_plant(branch(i)))
        .collect::<Vec<_>>();
    // The bole uses repeated tapered sections including the lattice bend
    // at each step. The stroke brush is the existing face-connected brush.
    for radius in 1..=4 {
        for dx in -1..=1 {
            let mut stem = Plant::default();
            stem.stroke(
                IVec3::ZERO,
                IVec3::new(dx, 1, 0),
                radius,
                Material::Wood,
                BARK,
            );
            modules.push(Module::from_plant(stem));
        }
    }
    let mut leader = Plant::default();
    leader.stroke(IVec3::ZERO, IVec3::Y * 5, 1, Material::Leaf, NEEDLE);
    leader.stroke(IVec3::Y * 5, IVec3::Y * 8, 0, Material::Leaf, NEEDLE);
    modules.push(Module::from_plant(leader));
    modules
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Joint {
    x: i8,
    y: u8,
    module: u16,
    tint: u8,
    hue: u8,
}

impl Joint {
    fn root(&self) -> IVec3 {
        IVec3::new(self.x.into(), self.y.into(), 0)
    }

    fn color(self, wood: bool) -> [f32; 3] {
        let base = if wood {
            BARK
        } else {
            match self.hue {
                0 => [0.079, 0.162, 0.058],
                1 => [0.034, 0.117, 0.072],
                2 => [0.058, 0.161, 0.105],
                _ => NEEDLE,
            }
        };
        base.map(|c| c * f32::from(self.tint) / 128.)
    }
}

// Fixed ecological inputs for this controlled fixture. The generator has no
// knowledge of the order in which neighboring stands are instantiated.
fn skeleton(seed: u32, site: IVec3) -> Vec<Joint> {
    let recipe = frontier_world::highlands::recipe(u64::from(seed));
    let key = recipe.site_hash(site.to_array(), 550);
    let draw = |ring: i32, limb: i32| recipe.site_hash([key as i32, ring, limb], 551);
    let height = 145 + (key % 67) as i32;
    let hue = (key >> 30) as u8;
    let lean = ((key >> 6) % 13) as i32 - 6;
    let stem = |y: i32| lean * y * y / (height * height);
    let skirt = 24 + (key >> 10) % 35;
    let levels = 17 + (key >> 16) % 8;
    let mut result = Vec::with_capacity(384);
    for y in 0..height {
        let radius = if y < 6 { 4 } else { 3 - y * 3 / height };
        let module = LIMBS + ((radius - 1) * 3 + 1 + stem(y + 1) - stem(y)) as usize;
        result.push(Joint {
            x: stem(y) as i8,
            y: y as u8,
            module: module as u16,
            tint: (85 + draw(-1, y) % 69) as u8,
            hue,
        });
    }
    for ring in 0..levels {
        let h = draw(ring as i32, -1);
        let phase = (h & 31) as usize;
        let n = 7 + ((h >> 8) % 4) as usize;
        let start = skirt + (height as u32 - skirt - 4) * ring / levels;
        for k in 0..n {
            let id = draw(ring as i32, k as i32);
            let angle = (phase + (ANGLES * k / n) + ((id >> 10) & 1) as usize) % ANGLES;
            let y = (start + id % 5) as i32;
            let remaining = levels - ring;
            let width = match hue {
                0 => (49 * remaining / levels).isqrt(),
                1 => (7 * remaining).div_ceil(levels),
                2 => (49 * remaining).div_ceil(levels).isqrt() + 1,
                _ => (49 * remaining).div_ceil(levels).isqrt(),
            }
            .min(7);
            let length = (width.saturating_sub((id >> 4) % 2)).max(1);
            let sag = usize::from(hue != 0 && (id >> 12) % levels >= ring);
            let module = angle + ANGLES * (length as usize - 1 + 7 * sag);
            result.push(Joint {
                x: stem(y) as i8,
                y: y as u8,
                module: module as u16,
                tint: (96 + (id >> 24) % 56 + ring) as u8,
                hue,
            });
        }
    }
    result.push(Joint {
        x: stem(height - 4) as i8,
        y: (height - 4) as u8,
        module: (LIMBS + 12) as u16,
        tint: 160,
        hue,
    });
    result
}

fn pos(v: &PlantVoxel) -> IVec3 {
    IVec3::new(v.cell.x as i32, v.cell.y as i32, v.cell.z as i32)
}

fn expand(modules: &[Module], joints: &[Joint]) -> Vec<PlantVoxel> {
    let mut model = Vec::new();
    for wood in [false, true] {
        for joint in joints {
            for s in &modules[joint.module as usize].cells {
                if s.wood != wood {
                    continue;
                }
                let p = joint.root() + s.position();
                model.push(PlantVoxel {
                    cell: Cell {
                        x: p.x.into(),
                        y: p.y.into(),
                        z: p.z.into(),
                    },
                    material: if wood { Material::Wood } else { Material::Leaf },
                    color: joint.color(wood),
                });
            }
        }
    }
    model
}

#[derive(Clone, Copy)]
struct Cut {
    centre: IVec3,
    radius: i32,
}

impl Cut {
    fn removes(self, p: IVec3) -> bool {
        p.distance_squared(self.centre) <= self.radius * self.radius
    }
    fn touches(self, root: IVec3, m: &Module) -> bool {
        self.removes(self.centre.clamp(root + m.low, root + m.high))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Mask([u128; 336]);

impl Mask {
    fn empty() -> Self {
        Self([0; 336])
    }
    fn add(&mut self, p: IVec3, axis: usize) {
        let x = 1u128 << (56 + p.x);
        let y = (rows(p)[axis] + 56) as usize;
        self.0[y] |= x;
        if axis == 2 {
            self.0[y + 1] |= x;
        }
    }
    fn area(&self) -> u32 {
        self.0.iter().map(|row| row.count_ones()).sum()
    }
}

fn project(modules: &[Module], joints: &[Joint], axis: usize, cut: Option<Cut>) -> Mask {
    let mut out = Mask::empty();
    for joint in joints {
        let m = &modules[joint.module as usize];
        let p = joint.root();
        if let Some(c) = cut.filter(|c| c.touches(p, m)) {
            // Expand only the affected modules. Re-union the rest, since a
            // hole in this layer often uncovers a second branch behind it.
            for s in &m.cells {
                let q = p + s.position();
                if !c.removes(q) {
                    out.add(q, axis);
                }
            }
        } else {
            let strips = &m.strips[axis];
            let start = (56 + rows(p)[axis] + i32::from(strips.first)) as usize;
            let shift = 24 + p.x;
            for (a, b) in out.0[start..start + strips.bits.len()]
                .iter_mut()
                .zip(&strips.bits)
            {
                *a |= u128::from(*b) << shift;
            }
        }
    }
    out
}

// Independent reference over expanded native cells. Front and top are
// ordinary orthographic cameras, diagonal is an exact 45 degree shear.
fn reference(model: &[PlantVoxel], axis: usize, cut: Option<Cut>) -> Mask {
    let mut mask = Mask::empty();
    for v in model {
        let p = pos(v);
        if cut.is_some_and(|c| c.removes(p)) {
            continue;
        }
        let bit = 1u128 << (p.x + 56);
        match axis {
            0 => mask.0[(p.y + 56) as usize] |= bit,
            1 => mask.0[(p.z + 56) as usize] |= bit,
            2 => {
                let y = (p.y + p.z + 56) as usize;
                mask.0[y] |= bit;
                mask.0[y + 1] |= bit;
            }
            _ => unreachable!(),
        }
    }
    mask
}

fn check_connected(model: &[PlantVoxel]) {
    const PLANE: usize = 112 * 112;
    let mut wood = vec![false; 226 * PLANE];
    let mut n = 0;
    for v in model {
        let p = pos(v);
        assert!((0..224).contains(&p.y) && p.x * p.x + p.z * p.z <= stands::COMPACT.pow(2));
        if v.material == Material::Wood {
            let i = (p.x + 56) as usize + 112 * (p.z + 56) as usize + PLANE * (p.y + 1) as usize;
            if !wood[i] {
                wood[i] = true;
                n += 1;
            }
        }
    }
    let base = 56 + 112 * 56 + PLANE;
    assert!(wood[base]);
    wood[base] = false;
    let mut queue = vec![base];
    while let Some(i) = queue.pop() {
        n -= 1;
        for j in [i - 1, i + 1, i - 112, i + 112, i - PLANE, i + PLANE] {
            if wood[j] {
                queue.push(j);
                wood[j] = false;
            }
        }
    }
    assert_eq!(n, 0, "unattached wood");
}

// Current Earth native word layout, excluding shadows, support and transient
// CPU copies. stamp_model stores one page directory and all nonempty pages.
fn pack(model: &[PlantVoxel]) -> Vec<u32> {
    let mut atlas = vec![0; PAGES];
    stamp_model(&mut atlas, 0, true, &[], model, &mut vec![0u128; 112 * 224]);
    // Same occupancy flags as the live atlas. Clearance distances do not
    // affect the material returned by Site::pigment.
    for (i, word) in atlas.iter_mut().enumerate() {
        if (i < PAGES) == (*word != 0) {
            *word |= 1 << 31;
        }
    }
    atlas
}

// Experimental point-query index. Each four-voxel layer lists just the
// joints reaching that layer. Traverse back to front in generation order
// to respect last-writer pigment, with wood taking priority over leaves.
struct Bands {
    offsets: [usize; 57],
    joints: Vec<u16>,
}

impl Bands {
    fn new(modules: &[Module], form: &[Joint]) -> Self {
        let mut bins: [Vec<u16>; 56] = std::array::from_fn(|_| Vec::new());
        for (i, j) in form.iter().enumerate() {
            let m = &modules[j.module as usize];
            let low = (j.root().y + m.low.y) as usize / 4;
            let high = (j.root().y + m.high.y) as usize / 4;
            for bin in &mut bins[low..=high] {
                bin.push(i.try_into().unwrap());
            }
        }
        let mut result = Self {
            offsets: [0; 57],
            joints: Vec::new(),
        };
        for (i, bin) in bins.into_iter().enumerate() {
            result.joints.extend(bin);
            result.offsets[i + 1] = result.joints.len();
        }
        result
    }

    fn pigment(&self, modules: &[Module], form: &[Joint], p: IVec3) -> Option<u32> {
        if !(0..224).contains(&p.y) {
            return None;
        }
        let row = p.y as usize / 4;
        let mut result = None;
        for &id in self.joints[self.offsets[row]..self.offsets[row + 1]]
            .iter()
            .rev()
        {
            let j = form[id as usize];
            let m = &modules[j.module as usize];
            let q = p - j.root();
            if q.cmplt(m.low).any() || q.cmpgt(m.high).any() {
                continue;
            }
            let key = q.to_array().map(|x| x as i8);
            if let Ok(i) = m.cells.binary_search_by_key(&key, |s| s.xyz) {
                let wood = m.cells[i].wood;
                let color = j.color(wood);
                let [r, g, b] = color.map(|c| (c * 255.).round() as u32);
                let word = r | (g << 8) | (b << 16);
                if wood {
                    return Some(word);
                }
                result.get_or_insert(word | (1 << 24));
            }
        }
        result
    }
}

const WIDTH: usize = 112;
const HEIGHT: usize = 224;
const COUNT: usize = 64;

struct Specimen {
    front: Mask,
    bytes: usize,
    image: Vec<[u8; 3]>,
}

// Optional near cache, local to the fixture. The branch library reaches
// at most 29 cells from its attachment. Lean adds six cells along X.
// A 72-bit row therefore fits both extremes. A set bit's rank indexes
// a contiguous byte stream of canonical pigment IDs, including wood.
struct Rows {
    lookup: Vec<u16>,
    low: Vec<u64>,
    high_offset: Vec<u32>,
    ids: Vec<u8>,
    palette: [u32; 256],
}

impl Rows {
    fn build(modules: &[Module], form: &[Joint]) -> Self {
        let mut rows = vec![[0u8; 72]; 224 * 64];
        let mut occupied = vec![0u128; rows.len()];
        let mut palette = [0; 256];
        for &j in form {
            assert!((64..191).contains(&j.tint));
            let id = j.tint - 63;
            for wood in [false, true] {
                let [r, g, b] = j.color(wood).map(|c| (c * 255.).round() as u32);
                let word = r | (g << 8) | (b << 16) | (u32::from(!wood) << 24);
                let key = (id | ((wood as u8) << 7)) as usize;
                assert!(palette[key] == 0 || palette[key] == word);
                palette[key] = word;
            }
            for s in &modules[j.module as usize].cells {
                let p = j.root() + s.position();
                let r = (p.y * 64 + p.z + 32) as usize;
                let x = (p.x + 36) as usize;
                occupied[r] |= 1u128 << x;
                let slot = &mut rows[r][x];
                if *slot < 128 || s.wood {
                    *slot = id | ((s.wood as u8) << 7);
                }
            }
        }
        let n = occupied.iter().filter(|&&m| m != 0).count();
        let cells = occupied.iter().map(|m| m.count_ones() as usize).sum();
        let mut out = Self {
            lookup: vec![0; rows.len()],
            low: Vec::with_capacity(n),
            high_offset: Vec::with_capacity(n),
            ids: Vec::with_capacity(cells),
            palette,
        };
        for (i, &mask) in occupied.iter().enumerate() {
            if mask == 0 {
                continue;
            }
            out.low.push(mask as u64);
            out.high_offset
                .push(out.ids.len() as u32 | (((mask >> 64) as u32) << 24));
            out.lookup[i] = out.low.len().try_into().unwrap();
            let mut live = mask;
            while live != 0 {
                out.ids.push(rows[i][live.trailing_zeros() as usize]);
                live &= live - 1;
            }
        }
        out
    }

    fn bytes(&self) -> usize {
        self.lookup.capacity() * 2
            + self.low.capacity() * 8
            + self.high_offset.capacity() * 4
            + self.ids.capacity()
            + size_of::<Self>()
    }

    fn pigment(&self, p: IVec3) -> Option<u32> {
        let x = (p.x + 36) as u32;
        let z = (p.z + 32) as usize;
        if x >= 72 || z >= 64 || p.y as u32 >= 224 {
            return None;
        }
        let key = self.lookup[p.y as usize * 64 + z];
        if key == 0 {
            return None;
        }
        let i = key as usize - 1;
        let high = self.high_offset[i];
        let bits = u128::from(self.low[i]) | (u128::from(high >> 24) << 64);
        let bit = 1u128 << x;
        if bits & bit == 0 {
            return None;
        }
        let slot = (high & 0xffffff) + (bits & (bit - 1)).count_ones();
        Some(self.palette[self.ids[slot as usize] as usize])
    }
}

impl Specimen {
    fn new(model: &[PlantVoxel], bytes: usize) -> Self {
        let front = reference(model, 0, None);
        let image = render(model, None);
        Self {
            front,
            bytes,
            image,
        }
    }
}

// Orthographic, 1 pixel per native cell, camera at -Z. Sun from (0,1,-1)
// gives an integral y+z shear. A front face occupies the first of the two
// projected strips of its voxel. Only a smaller z can block that face.
fn render(model: &[PlantVoxel], cut: Option<Cut>) -> Vec<[u8; 3]> {
    let mut image = vec![[245, 247, 249]; WIDTH * HEIGHT];
    let mut depth = vec![64; image.len()];
    let mut sun = vec![64; 336 * WIDTH];
    let visible = model
        .iter()
        .map(|v| (pos(v), v.color))
        .filter(|(p, _)| !cut.is_some_and(|c| c.removes(*p)));
    let strip = |p: IVec3| (p.y + p.z + 56) as usize * WIDTH + (p.x + 56) as usize;
    for (p, _) in visible.clone() {
        let j = strip(p);
        sun[j] = sun[j].min(p.z);
        sun[j + WIDTH] = sun[j + WIDTH].min(p.z);
    }
    for (p, color) in visible {
        let i = (HEIGHT - 1 - p.y as usize) * WIDTH + (55 - p.x) as usize;
        if p.z <= depth[i] {
            depth[i] = p.z;
            let light = if p.z == sun[strip(p)] { 1.48 } else { 0.41 };
            image[i] = color.map(|c| (255. * (c * light).sqrt()).round() as u8);
        }
    }
    image
}

fn sheet(rows: [Vec<&[[u8; 3]]>; 4]) {
    const N: usize = 10;
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../output/engine/eval/conifers");
    std::fs::create_dir_all(&path).unwrap();
    let file = std::fs::File::create(path.join("comparison.png")).unwrap();
    let mut encoder = png::Encoder::new(file, (WIDTH * N) as u32, (HEIGHT * rows.len()) as u32);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let mut image = Vec::new();
    for row in rows {
        for y in 0..HEIGHT {
            for tile in &row[..N] {
                image.extend_from_slice(tile[y * WIDTH..(y + 1) * WIDTH].as_flattened());
            }
        }
    }
    writer.write_image_data(&image).unwrap();
}

// Nearest other front silhouette distance using symmetric difference over
// union. Same orientation across all trees to isolate shape from rotation.
fn summarize(name: &str, models: &[Specimen], bytes: usize) {
    let nearest = models
        .iter()
        .enumerate()
        .map(|(i, a)| {
            models
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, b)| {
                    let mut union = 0;
                    let mut xor = 0;
                    for (&x, &y) in a.front.0.iter().zip(&b.front.0) {
                        union += (x | y).count_ones();
                        xor += (x ^ y).count_ones();
                    }
                    f64::from(xor) / f64::from(union)
                })
                .fold(1., f64::min)
        })
        .sum::<f64>()
        / models.len() as f64;
    let area = models.iter().map(|m| m.front.area()).sum::<u32>() as usize / models.len();
    let distinct = models
        .iter()
        .enumerate()
        .filter(|(i, a)| models[..*i].iter().all(|b| a.front != b.front))
        .count();
    println!("C {name}: {bytes} bytes, {distinct} canonical fronts, nearest difference {nearest:.3}, mean covered cells {area}");
}

#[test]
#[ignore = "requires FRONTIER_EARTH=1"]
fn earth_conifer_native_modules_and_projections() {
    assert!(crate::field::earth::enabled());
    const CAP: usize = 8 * 1024 * 1024;
    let baseline = (39..=41)
        .map(|id| {
            let model = source(id);
            Specimen::new(&model, pack(&model).len() * 4)
        })
        .collect::<Vec<_>>();
    let start = Instant::now();
    let modules = library();
    let setup = start.elapsed();
    let shared = modules.iter().map(Module::bytes).sum::<usize>();
    let plant = |i: usize| skeleton(41862810, IVec3::new(i as i32 * 128 - 4096, 0, -128));
    let start = Instant::now();
    let joints = (0..COUNT).map(plant).collect::<Vec<_>>();
    let grow = start.elapsed();
    let joint_bytes = joints.iter().map(|j| size_of_val(&**j)).sum::<usize>();
    assert!(joint_bytes + shared <= CAP);

    let mut unique = Vec::new();
    let mut damaged = Vec::new();
    let blast = Cut {
        centre: IVec3::new(8, 94, 13),
        radius: 19,
    };
    let mut expand_time = std::time::Duration::ZERO;
    let mut cut_loss = 0;
    let mut native_cells = 0;
    let mut cleared_shadow = 0;
    let mut shadow = 0;
    let mut full_projection = std::time::Duration::ZERO;
    let mut lookup_bytes = 0;
    let mut native_time = std::time::Duration::ZERO;
    let mut index_time = std::time::Duration::ZERO;
    let mut rows_time = std::time::Duration::ZERO;
    let mut build_time = std::time::Duration::ZERO;
    let mut row_bytes = 0;
    let mut row_count = 0;
    let mut row_budget = shared;
    let mut checked_cells = 0;
    let site = Site {
        kind: 0,
        root: IVec3::ZERO,
        h: 0,
    };
    let mut probes = 0;
    for (i, form) in joints.iter().enumerate() {
        assert_eq!(*form, plant(i));
        let start = Instant::now();
        let model = expand(&modules, form);
        expand_time += start.elapsed();
        check_connected(&model);
        let atlas = pack(&model);
        let sample = Specimen::new(&model, atlas.len() * 4);
        let index = Bands::new(&modules, form);
        lookup_bytes += size_of::<Bands>() + size_of_val(&*index.joints);
        let start = Instant::now();
        let rows = Rows::build(&modules, form);
        build_time += start.elapsed();
        row_bytes += rows.bytes();
        if row_budget + rows.bytes() + size_of_val(&**form) <= CAP && i == row_count {
            row_budget += rows.bytes() + size_of_val(&**form);
            row_count += 1;
        }
        let queries = model
            .iter()
            .step_by(29)
            .flat_map(|v| {
                let p = pos(v);
                [p, p + IVec3::new(-3, 2, 5)]
            })
            .collect::<Vec<_>>();
        let mut expected = Vec::with_capacity(queries.len());
        let mut actual = Vec::with_capacity(queries.len());
        let mut cached = Vec::with_capacity(queries.len());
        let start = Instant::now();
        for &p in &queries {
            expected.push(site.pigment(p, &atlas).map(|v| v & 0x1ffffff));
        }
        native_time += start.elapsed();
        let start = Instant::now();
        for &p in &queries {
            actual.push(index.pigment(&modules, form, p));
        }
        index_time += start.elapsed();
        let start = Instant::now();
        for &p in &queries {
            cached.push(rows.pigment(p));
        }
        rows_time += start.elapsed();
        probes += queries.len();
        assert!(actual == expected, "native query disagreement at site {i}");
        assert!(cached == expected, "row cache disagreement at site {i}");
        let mut occupied = 0;
        site.visit_pigments(&atlas, |p, v| {
            assert_eq!(rows.pigment(p), Some(v & 0x1ffffff));
            occupied += 1;
        });
        assert_eq!(occupied, rows.ids.len(), "cache introduced occupied cells");
        checked_cells += occupied;
        damaged.push(render(&model, Some(blast)));
        let start = Instant::now();
        for axis in 0..VIEWS {
            black_box(reference(&model, axis, None));
        }
        full_projection += start.elapsed();
        for axis in 0..VIEWS {
            for cut in [None, Some(blast)] {
                assert!(
                    project(&modules, form, axis, cut) == reference(&model, axis, cut),
                    "model {i}, axis {axis}"
                );
            }
        }
        native_cells += sample.front.area();
        cut_loss += sample.front.area() - project(&modules, form, 0, Some(blast)).area();
        let ground_shadow = project(&modules, form, 2, None);
        let after = project(&modules, form, 2, Some(blast));
        shadow += ground_shadow.area();
        cleared_shadow += ground_shadow.area() - after.area();
        unique.push(sample);
    }
    // Evict and reconstruct, in reverse order. A hole through a foreground
    // branch must preserve whatever remained behind the cut.
    assert!(cut_loss > 0 && cut_loss < native_cells);
    assert!(cleared_shadow > 0 && cleared_shadow < shadow);
    let reload = library();
    for i in (0..COUNT).rev() {
        let model = expand(&reload, &plant(i));
        assert_eq!(render(&model, Some(blast)), damaged[i]);
        assert_eq!(render(&model, None), unique[i].image);
    }
    let mut atlas_bytes = 0;
    let larger = unique
        .iter()
        .take_while(|s| {
            if atlas_bytes + s.bytes > CAP {
                return false;
            }
            atlas_bytes += s.bytes;
            true
        })
        .count();
    assert!(larger > baseline.len() && larger < COUNT);
    summarize("current", &baseline, baseline.iter().map(|s| s.bytes).sum());
    summarize("expanded atlas", &unique[..larger], atlas_bytes);
    assert!(shared + joint_bytes + lookup_bytes <= CAP);
    summarize("modular", &unique, shared + joint_bytes + lookup_bytes);
    println!("C {probes} material probes, {lookup_bytes} B band indices, atlas {native_time:?}, bands {index_time:?}");
    println!("C rows {row_count} cached of {COUNT} under cap using {row_budget} B, all rows payload {row_bytes} B excluding modules, {checked_cells} certified occupied cells, build {build_time:?}, lookup {rows_time:?}");
    // Two runs of five, separated by the expanded cache's repeat period.
    let sites = (0..5).chain(larger..larger + 5);
    fn images(models: &[Specimen], sites: impl Iterator<Item = usize>) -> Vec<&[[u8; 3]]> {
        sites
            .map(|i| models[i % models.len()].image.as_slice())
            .collect()
    }
    sheet([
        images(&baseline, sites.clone()),
        images(&unique[..larger], sites.clone()),
        images(&unique, sites.clone()),
        sites.map(|i| damaged[i].as_slice()).collect(),
    ]);

    // CPU component diagnostics only. No graphics timing or frame-rate claim.
    println!("C {} forms, shared {shared} B, joint payload {joint_bytes} B, library {setup:?}, skeletons {grow:?}, expand {expand_time:?}, cut loss {cut_loss}/{native_cells}",COUNT);
    println!("C 45-degree ground shadow cleared {cleared_shadow}/{shadow}, expanded cell scan {} ns/view",full_projection.as_nanos()/(COUNT*VIEWS) as u128);
    for cut in [None, Some(blast)] {
        let timer = Instant::now();
        for _ in 0..8 {
            for form in &joints {
                for axis in 0..VIEWS {
                    black_box(project(&modules, form, axis, cut));
                }
            }
        }
        println!(
            "C mask recomposition cut {}: {} ns/view",
            cut.is_some(),
            timer.elapsed().as_nanos() / (8 * COUNT * VIEWS) as u128
        );
    }
}
