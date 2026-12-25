//! Measure planted cells above the actual 3D field or audit a captured hit stream.
use frontier_habitat as habitat;
use frontier_world::{highlands, volume_fbm as field, Cell, Material};
use glam::IVec3;
use std::io::BufRead;

struct Plot {
    seed: u64,
    origin: IVec3,
    climate: Vec<u32>,
    sampler: field::Sampler,
}
impl Plot {
    fn new(seed: u64, p: IVec3) -> Self {
        let origin = (p >> 10u32) - IVec3::splat(112);
        let mut climate = Vec::new();
        habitat::climate(origin, &mut climate, seed as u32);
        Self {
            seed,
            origin,
            climate,
            sampler: field::Sampler::new(highlands::recipe(seed)),
        }
    }
    fn sample(&mut self, p: IVec3) -> Option<frontier_world::vegetation::PlantVoxel> {
        let v = (p >> 10u32) - self.origin;
        if !(4..218).contains(&v.x) || !(4..218).contains(&v.z) {
            *self = Self::new(self.seed, p);
        }
        let a = habitat::Audit {
            atlas: &[],
            recipe: highlands::recipe(self.seed),
            climate: &self.climate,
            origin: self.origin,
        };
        habitat::shoot(
            &a,
            &mut self.sampler,
            p,
            Cell {
                x: p.x as i64,
                y: (p.y + highlands::DATUM) as i64,
                z: p.z as i64,
            },
            None,
        )
    }
}
// Count rooted trees and actual occupied horizontal columns. Bounds of
// the atlas alone overestimate cover, especially for conifers.
fn forest(folder: Option<&str>) {
    use std::io::Write;
    let side = if folder.is_some() { 128 } else { 48 };
    let mut footprints = std::collections::HashMap::new();
    if let Some(folder) = folder {
        std::fs::create_dir_all(folder).unwrap();
    }
    let atlas = habitat::models(true);
    println!("region,hectares,trees,trees_ha,cover_pct,mean_height_m");
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut fields = line.split_whitespace();
        let seed = fields.next().unwrap().parse::<u64>().unwrap();
        let mut read = || (fields.next().unwrap().parse::<f64>().unwrap() / 8.).floor() as i32;
        let (x, z) = (read(), read());
        let name = fields.next().unwrap_or("sample");
        let mut plot = Plot::new(seed, IVec3::new(x * 128, 0, z * 128));
        let audit = habitat::Audit {
            recipe: highlands::recipe(seed),
            origin: plot.origin,
            climate: &plot.climate,
            atlas: &atlas,
        };
        let mut trees = 0;
        let mut columns = 0;
        let mut height = 0.;
        // Every output pixel accumulates 8 x 8 native columns (0.5 m).
        // The cover statistic counts the exact union before display.
        let width = (side * 16) as usize;
        let mut map = vec![0u8; if folder.is_some() { width * width } else { 0 }];
        // Keep historic map centres. Include the neighbouring sites
        // whose crowns can now cross the nominal 64 m plot boundary.
        let align = |v: i32| if folder.is_some() { (v + 4) & !7 } else { v };
        let x0 = align(x - side / 2);
        let z0 = align(z - side / 2);
        let inside = |x: i32, z: i32| (0..128 * side).contains(&x) && (0..128 * side).contains(&z);
        for i in x0 - 1..=x0 + side {
            for j in z0 - 1..=z0 + side {
                for y in (-5..127).rev() {
                    let Some(tree) = audit.site(IVec3::new(i, y, j), &mut plot.sampler) else {
                        continue;
                    };
                    if tree.is_tree() {
                        let x = tree.root.x - 128 * x0;
                        let z = tree.root.z - 128 * z0;
                        if inside(x, z) {
                            trees += 1;
                            height += tree.height_m(&atlas);
                        }
                        let stamps =
                            footprints.entry(tree.orientation_key()).or_insert_with(|| {
                                let mut used = vec![false; 112 * 112];
                                let mut points = Vec::new();
                                tree.visit_occupied(&atlas, |p| {
                                    let slot = &mut used[((p.z + 56) * 112 + p.x + 56) as usize];
                                    if !*slot {
                                        points.push((p.x as i8, p.z as i8));
                                        *slot = true;
                                    }
                                });
                                points
                            });
                        if folder.is_none() && inside(x - 55, z - 55) && inside(x + 55, z + 55) {
                            columns += stamps.len();
                            break;
                        }
                        for &(dx, dz) in stamps.iter() {
                            let (a, b) = (x + i32::from(dx), z + i32::from(dz));
                            if inside(a, b) {
                                columns += 1;
                                if folder.is_some() {
                                    map[(b as usize / 8) * width + a as usize / 8] += 1;
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
        if let Some(folder) = folder {
            assert!(name
                .chars()
                .all(|v| v.is_ascii_alphanumeric() || v == '-' || v == '_'));
            let path = std::path::Path::new(folder).join(format!("{name}.pgm"));
            let mut file = std::fs::File::create(path).unwrap();
            write!(file, "P5\n{width} {width}\n64\n").unwrap();
            file.write_all(&map).unwrap();
        }
        let area = f64::from((side * 8).pow(2));
        println!(
            "{name},{},{trees},{:.1},{:.2},{:.2}",
            area / 10000.,
            trees as f64 * 10000. / area,
            columns as f64 * 100. / (area * 256.),
            height / f64::from(trees.max(1))
        );
    }
}
fn main() {
    assert!(field::earth::enabled(), "set FRONTIER_EARTH=1");
    let args = std::env::args().collect::<Vec<_>>();
    if args.get(1).is_some_and(|v| v == "forest") {
        return forest(args.get(2).map(String::as_str));
    }
    if args.len() == 4 && args[1] == "hits" {
        let bytes = std::fs::read(&args[3]).unwrap();
        assert_eq!(bytes.len() % 24, 0);
        let mut plot = Plot::new(args[2].parse().unwrap(), IVec3::ZERO);
        let mut count = 0;
        let mut atlas_hits = 0;
        let atlas = habitat::models(true);
        let mut sites = std::collections::HashMap::new();
        let mut errors = 0;
        let mut flowers = 0;
        for raw in bytes.chunks_exact(24) {
            let r = [0, 4, 8, 12, 16, 20]
                .map(|j| i32::from_le_bytes(raw[j..j + 4].try_into().unwrap()));
            if r[5] != 1 || r[3] <= 0 {
                continue;
            }
            let p = IVec3::from_slice(&r);
            let v = (p >> 10u32) - plot.origin;
            if !(4..218).contains(&v.x) || !(4..218).contains(&v.z) {
                plot = Plot::new(plot.seed, p);
            }
            let a = habitat::Audit {
                atlas: &atlas,
                recipe: highlands::recipe(plot.seed),
                climate: &plot.climate,
                origin: plot.origin,
            };
            let key = a.site_key(p);
            let pair = sites.entry(key).or_insert_with(|| {
                [key, key - IVec3::Y].map(|cell| a.site(cell, &mut plot.sampler))
            });
            let pigment = pair
                .iter()
                .flatten()
                .find_map(|site| site.pigment(p, &atlas));
            if r[3] & (1 << 29) == 0 || pigment.is_some() {
                atlas_hits += 1;
                if pigment != Some(r[3] as u32) {
                    if errors < 5 {
                        eprintln!("atlas {p:?} CPU={pigment:?} GPU={}", r[3]);
                    }
                    errors += 1;
                }
                continue;
            }
            count += 1;
            let p = IVec3::from_slice(&r);
            let c = plot.sample(p).map(|voxel| {
                let [x, y, z] = voxel.color.map(|v| (v * 255.).round() as i32);
                let kind = if voxel.material == Material::Flower {
                    flowers += 1;
                    62
                } else {
                    63
                };
                x | (y << 8) | (z << 16) | (kind << 24)
            });
            if c != Some(r[3]) {
                if errors < 5 {
                    eprintln!("{p:?} cpu={c:?} gpu={}", r[3]);
                }
                errors += 1;
            }
        }
        println!(
            "pixels={} shoots={count} flowers={flowers} atlas={atlas_hits} mismatches={errors}",
            bytes.len() / 24
        );
        assert_eq!(errors, 0);
        return;
    }
    let n = args.get(1).map_or(32, |s| s.parse::<i32>().unwrap());
    assert!((1..=1024).contains(&n));
    println!("seed,x,z,y,columns,stems,flowers,voxels,max_height,relief");
    let mut plot = None;
    for line in std::io::stdin().lock().lines() {
        let s = line.unwrap();
        let mut args = s.split_whitespace();
        let seed = args.next().unwrap().parse().unwrap();
        let mut coord = || (args.next().unwrap().parse::<f64>().unwrap() * 16.).floor() as i32;
        let (x, z) = (coord(), coord());
        let base = IVec3::new(x, 0, z);
        let h = |p: IVec3| highlands::column(seed, p.x as i64, p.z as i64).ground_top as i32;
        let top = h(base);
        let mut lo = top;
        let mut hi = top;
        let mut stems = 0;
        let mut flowers = 0;
        let mut voxels = 0;
        let mut tallest = 0;
        let p = plot.get_or_insert_with(|| Plot::new(seed, base));
        if p.seed != seed {
            *p = Plot::new(seed, base);
        }
        for j in 0..n {
            for i in 0..n {
                let mut q = base + IVec3::new(i - n / 2, 0, j - n / 2);
                let y = h(q);
                lo = lo.min(y);
                hi = hi.max(y);
                q.y = y - highlands::DATUM;
                let mut flower = false;
                for rise in 1..=18 {
                    let Some(shoot) = p.sample(q) else { break };
                    flower |= shoot.material == Material::Flower;
                    stems += i32::from(rise == 1);
                    voxels += 1;
                    tallest = tallest.max(rise);
                    q.y += 1;
                }
                flowers += i32::from(flower);
            }
        }
        println!(
            "{seed},{},{},{},{},{stems},{flowers},{voxels},{tallest},{}",
            x as f64 / 16.,
            z as f64 / 16.,
            top as f64 / 16.,
            n * n,
            (hi - lo) as f64 / 16.
        );
    }
}
