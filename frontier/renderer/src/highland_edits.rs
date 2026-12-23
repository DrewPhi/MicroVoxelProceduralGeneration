//! Sparse overrides for the Highlands game pass. The diagnostic report binding
//! is free in game mode. Use its 32-byte stride for a stackless bounding tree
//! over 8³ native pages, with one material/occupancy byte per edited cell.
//! A pure cut never needs an extra ray search; it only changes a terrain hit.
use frontier_world::{Cell, Material, World};
use std::collections::HashMap;

const CUT: u8 = 16;
const PLACED: u8 = 32;
const WET: u8 = 64;
const DRY: u8 = 128;
const LEAF: u32 = 256;
const ALL_CUT: u32 = 512;
const RUNWAY: u32 = 1024;
const WORDS: usize = 8;

type Point = [i32; 3];

struct Page {
    lo: Point,
    hi: Point,
    cells: [u8; 512],
}

fn put(pages: &mut HashMap<Point, Box<Page>>, c: Cell, update: impl FnOnce(u8) -> u8) {
    // Camera positions are limited to ±500 km. Keep a wide safety margin
    // for 6 km rays and reject more distant journal entries before narrowing.
    let [x, y, z] = [c.x, c.y, c.z];
    if [x, y, z].iter().any(|v| v.unsigned_abs() > (1 << 24)) {
        return;
    }
    let p = [
        x as i32,
        y as i32 - frontier_world::highlands::DATUM,
        z as i32,
    ];
    let key = p.map(|v| v >> 3);
    let page = pages.entry(key).or_insert_with(|| {
        Box::new(Page {
            lo: p,
            hi: p,
            cells: [0; 512],
        })
    });
    for (i, v) in p.into_iter().enumerate() {
        page.lo[i] = page.lo[i].min(v);
        page.hi[i] = page.hi[i].max(v);
    }
    let [x, y, z] = p.map(|v| (v & 7) as usize);
    let cell = &mut page.cells[x + 8 * (y + 8 * z)];
    *cell = update(*cell);
}

fn emit(out: &mut Vec<u32>, pages: &mut [Box<Page>]) -> u32 {
    let start = out.len();
    let mut lo = pages[0].lo;
    let mut hi = pages[0].hi;
    for page in pages.iter().skip(1) {
        for i in 0..3 {
            lo[i] = lo[i].min(page.lo[i]);
            hi[i] = hi[i].max(page.hi[i]);
        }
    }
    out.extend(lo.map(|v| v as u32));
    out.push(0);
    out.extend(hi.map(|v| v as u32));
    out.push(0);
    let flags = if pages.len() == 1 {
        let page = &pages[0];
        let mut mask = 0;
        let mut common = !0u32;
        for bytes in page.cells.chunks_exact(4) {
            let word = u32::from_le_bytes(bytes.try_into().unwrap());
            mask |= word;
            common &= word;
            out.push(word);
        }
        mask |= mask >> 16;
        mask |= mask >> 8;
        // Carve traversal can skip the entire leaf only if every byte has CUT.
        let cut = u32::from(CUT) * 0x01010101;
        let full = if common & cut == cut { ALL_CUT } else { 0 };
        LEAF | full | (mask & 0xf0)
    } else {
        let axis = (0..3).max_by_key(|&i| hi[i] - lo[i]).unwrap();
        let mid = pages.len() / 2;
        pages.select_nth_unstable_by_key(mid, |p| (p.lo[axis], p.lo));
        let (left, right) = pages.split_at_mut(mid);
        (emit(out, left) | emit(out, right)) & 0xf0
    };
    out[start + 3] = flags;
    out[start + 7] = (out.len() / WORDS) as u32;
    flags
}

pub fn pack(world: &World) -> Vec<u32> {
    let mut pages = HashMap::new();
    for (c, m) in world.terrain_edits() {
        let code = match m {
            Material::Air => CUT | DRY,
            Material::Water => CUT | WET,
            _ => PLACED | m as u8,
        };
        put(&mut pages, c, |_| code);
    }
    for (c, wet) in world.fluid_edits() {
        put(&mut pages, c, |old| {
            if old & PLACED != 0 {
                old
            } else {
                (old & CUT) | if wet { WET } else { DRY }
            }
        });
    }
    let mut out = Vec::with_capacity(3 * WORDS + pages.len() * 18 * WORDS);
    out.resize(2 * WORDS, 0);
    for m in Material::ALL {
        let [r, g, b] = m.color().map(|v| (v * 255.).round() as u32);
        out[m as usize] = r | (g << 8) | (b << 16);
    }
    if let Some(strip) = world.fbm_terrain().and_then(|t| t.dirt_runway()) {
        // One analytic leaf instead of 3.2 million cells for every layer.
        // Its skip link is the end of the entire stream. The subsequent
        // ordinary BVH takes precedence wherever a player changed the strip.
        let ([x0, z0], [x1, z1]) = strip.native_bounds();
        let top = strip.top_cells() as i32 - frontier_world::highlands::DATUM;
        out.extend([x0 as u32, (-24064i32) as u32, z0 as u32, 0,
            (x1 - 1) as u32, (top - 1) as u32, (z1 - 1) as u32, 0]);
        let mut flags = RUNWAY | LEAF | u32::from(PLACED | CUT);
        if !pages.is_empty() {
            flags |= emit(&mut out, &mut pages.into_values().collect::<Vec<_>>()) & 0xf0;
        }
        out[19] = flags;
        out[23] = (out.len() / WORDS) as u32;
    } else if pages.is_empty() {
        out.resize(3 * WORDS, 0);
        out[3 * WORDS - 1] = 3;
    } else {
        emit(&mut out, &mut pages.into_values().collect::<Vec<_>>());
    }
    out
}

#[test]
fn highlands_edits_preserve_ownership_and_full_cut_proofs() {
    let mut world = World::highlands(19);
    assert_eq!(pack(&world)[19], 0);
    let cell = |i: i64| Cell {
        x: (i & 7) - 8,
        y: (i >> 3) & 7,
        z: i >> 6,
    };
    world.replay_terrain_edits((0..512).map(|i| (cell(i), Material::Air)));
    let page = pack(&world);
    assert_ne!(page[19] & ALL_CUT, 0);
    assert_eq!(page[16] as i32, -8);
    assert_eq!(page[17] as i32, -frontier_world::highlands::DATUM);
    assert_eq!(page[23] as usize * WORDS, page.len());
    world.set_fluid_occupancy([(cell(0), true), (cell(1), true)]);
    world.replay_terrain_edits([(cell(1), Material::Wood)]);
    let page = pack(&world);
    assert_eq!(page[19] & ALL_CUT, 0);
    assert_eq!(
        page[24].to_le_bytes(),
        [
            CUT | WET,
            PLACED | Material::Wood as u8,
            CUT | DRY,
            CUT | DRY
        ]
    );
    world.replay_terrain_edits([(Cell { x: 120, ..cell(1) }, Material::Water)]);
    let tree = pack(&world);
    assert_eq!(tree[19], u32::from(CUT | PLACED | WET | DRY));
    assert_eq!(tree[23] as usize * WORDS, tree.len());
    assert_eq!(tree[31], 20);
}
