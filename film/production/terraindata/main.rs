use frontier_world::{Cell, FbmTerrain, FbmParams, FbmRecipe, voxel_size};
use std::{io::{Write,BufWriter},fs::File};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let dest=&args[1];
    let recipe = match args[2].as_str() { "alpine" => FbmRecipe::Alpine, "eroded" | "exact" => FbmRecipe::Eroded, "seeded" => FbmRecipe::SeededWorld, _=>panic!() };
    let seed = args[3].parse().unwrap();
    let n: usize = args[4].parse().unwrap();
    let dx: f64 = args[5].parse().unwrap();
    let x0=args[6].parse::<f64>().unwrap() - dx * (n/2) as f64;
    let z0=args[7].parse::<f64>().unwrap() - dx * (n/2) as f64;
    let mut terrain=FbmTerrain::new(seed,FbmParams {recipe,..Default::default()}).unwrap();
    if args[2]=="exact" {terrain = terrain.with_native_detail();}
    let mut out=BufWriter::new(File::create(format!("{dest}.tmp")).unwrap());
    let mut coverfile=BufWriter::new(File::create(format!("{dest}.cover")).unwrap());
    out.write_all(b"FDEM").unwrap();
    out.write_all(&(n as u32).to_le_bytes()).unwrap();
    for x in [x0,z0,dx] {out.write_all(&x.to_le_bytes()).unwrap();}
    let mut counts=[0usize;11];
    let mut hmin=f32::INFINITY;
    let mut hmax=f32::NEG_INFINITY;
    for iz in 0..n {
        for ix in 0..n {
            let cell=Cell::from_meters([x0+dx*ix as f64,0.,z0+dx*iz as f64]);
            let (s,cover)=terrain.column_with_tree_cover(cell.x,cell.z);
            let g=s.ground_top as f32 * voxel_size() as f32;
            let h=s.visible_top as f32 * voxel_size() as f32;
            let m=s.top_material();
            let rgb=m.color().map(|v| ((1.055*v.powf(1./2.4)-0.055).max(0.)*255.).round() as u8);
            for f in [g,h] {out.write_all(&f.to_le_bytes()).unwrap();}
            out.write_all(&[rgb[0],rgb[1],rgb[2],m as u8]).unwrap();
            coverfile.write_all(&[(255.*cover.clamp(0.,1.)) as u8]).unwrap();
            counts[m as usize]+=1;
            hmin=hmin.min(h);hmax=hmax.max(h);
        }
    }
    out.flush().unwrap();
    coverfile.flush().unwrap();
    std::fs::rename(format!("{dest}.tmp"), dest).unwrap();
    println!("{dest} {n}x{n} at ({x0},{z0}), {dx} m/sample. Range: [{hmin},{hmax}], material counts {counts:?}");
}
