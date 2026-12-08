use super::regional::{Settings, Simulation, Surface, SPACING, SIZE};
use frontier_world::{FbmParams,FbmTerrain,FbmRecipe};
use glam::{DVec3,Vec3};
use std::io::{BufWriter,Write};
use std::fs::File;
fn run_io()->std::io::Result<()> {
 let seed=1601932663;
 let terrain=FbmTerrain::new(seed,FbmParams{recipe:FbmRecipe::Eroded,..Default::default()}).unwrap().with_native_detail();
 for (x,z) in [(37121.,39342.),(-37984.,23824.),(-40079.,-20934.)] {let f=terrain.sample_fields(x,z);eprintln!("site {x} {z} {:?}; ground {}",f.biome,f.ground_height_m);}
 let a:Vec<String>=std::env::args().collect();
 let cx=a[1].parse::<f64>().unwrap();let cz=a[2].parse::<f64>().unwrap();
 let center=DVec3::new(cx,0.,cz);
 let initial=(183.*24.+9.)*3600.;
 let settings=Settings{seed,latitude_deg:43.,wind_offset:Vec3::ZERO,initial_time:initial,center};
 let terrain_img=std::cell::RefCell::new(BufWriter::new(File::create("/workspace/weatherfilm/surface.bin")?));
 let mut sim=Simulation::new(settings,|x,z|{
   let [ground,warmth,moisture]=terrain.sample_climate_surface(x,z);
   let water=(0.5-ground/180.).clamp(0.,1.);
   for f in [ground,warmth,moisture]{terrain_img.borrow_mut().write_all(&(f as f32).to_le_bytes()).unwrap();}
   Surface{ground:ground.max(0.) as f32,warmth:warmth as f32,moisture:moisture as f32,water:water as f32,roughness:(0.25+moisture*0.42-water*0.21) as f32}
 });
 terrain_img.borrow_mut().flush()?;
 let mut out=BufWriter::new(File::create("/workspace/weatherfilm/region.bin")?);
 let mut sec=BufWriter::new(File::create("/workspace/weatherfilm/section.bin")?);
 // Snapshot every four minutes. Regional integration still runs at its native 20-second step.
 for t in 0..=90{
   let age=20.*60.+t as f64*240.;
   sim.update_to(initial+age);
   let s=&sim.frame().previous;
   let mut peak=0.0_f32;let mut maxwind=0.0_f32;
   for (i,c) in s.columns().iter().enumerate(){
     let x=i%SIZE[0];let z=i/SIZE[0];
     let pos=s.origin+DVec3::new((x as f64+0.5)*SPACING as f64,10000.,(z as f64+0.5)*SPACING as f64);
     let w=s.sample(pos).unwrap().wind;
     for f in [c.pressure_hpa,c.cloud_water,c.rain_mm_h,w.x,w.z]{out.write_all(&f.to_le_bytes())?;}
     peak=peak.max(c.rain_mm_h);maxwind=maxwind.max(w.x.hypot(w.z));
   }
   for y in 0..12{for x in 0..128{
       let pos=DVec3::new(s.origin.x+(x as f64+0.5)*SPACING as f64,(y as f64+0.5)*1500.,center.z);
       let a=s.sample(pos).unwrap();
       for f in [a.cloud,a.rain,a.wind.x.hypot(a.wind.z)]{sec.write_all(&f.to_le_bytes())?;}
   }}
   out.flush()?;sec.flush()?;
   if t%10==0{eprintln!("field #{t}/90  age {age} s  max rain {peak:.2} mm/h and wind {maxwind:.1} m/s");}
 }
 Ok(())
}
pub fn run(){run_io().unwrap();}
