use frontier_world::{FbmTerrain,FbmParams,FbmRecipe};
use std::{io::Write,fs::File,time::Instant};
fn main(){
    let n=std::env::args().nth(1).map(|x|x.parse().unwrap()).unwrap_or(1024usize);
    let file=std::env::args().nth(2).unwrap_or("habitat.bin".into());
    let scale=131072./n as f64;
    let x0=-65536.;let z0=-65536.;
    let t=FbmTerrain::new(1601932663,FbmParams{recipe:FbmRecipe::Eroded,..Default::default()}).unwrap();
    let mut out=vec![0u8;n*n*8];
    let mut count=[0u32;15];
    let tile=32;
    let now=Instant::now();
    for tz in (0..n).step_by(tile) {
      for tx in (0..n).step_by(tile){
       for z in tz..(tz+tile).min(n){
        for x in tx..(tx+tile).min(n){
          let f=t.sample_fields(x as f64*scale+x0,z as f64*scale+z0);
          let i=(z*n+x)*8;let k=f.biome as usize;count[k]+=1;
          out[i]=k as u8;out[i+1]=(f.moisture.clamp(0.,1.)*255.).round() as u8;
          out[i+2]=(f.temperature.clamp(0.,1.)*255.).round() as u8;
          out[i+3]=if f.water_height_m.is_some(){255}else{0};
          out[i+4..i+8].copy_from_slice(&(f.ground_height_m as f32).to_le_bytes());
        }
       }
      }
      if tz%128==0 {println!("{tz}/{n} after {:.2}s",now.elapsed().as_secs_f32());}
    }
    let mut w=File::create(format!("{file}.tmp")).unwrap();
    w.write_all(b"FHAB").unwrap();w.write_all(&(n as u32).to_le_bytes()).unwrap();
    for v in [x0,z0,scale]{w.write_all(&v.to_le_bytes()).unwrap();}
    w.write_all(&out).unwrap();w.flush().unwrap();std::fs::rename(format!("{file}.tmp"),file).unwrap();
    println!("counts={count:?} time={:.2}s",now.elapsed().as_secs_f32());
}
