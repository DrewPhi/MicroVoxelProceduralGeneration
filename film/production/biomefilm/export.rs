use frontier_world::{FbmTerrain,FbmParams,FbmRecipe,Cell,module_flora};
use std::{fs::File,io::{Write,BufWriter},collections::HashSet};
fn main(){
 let a:Vec<_>=std::env::args().collect();let name=&a[1];let seed=a[2].parse().unwrap();let ox=a[3].parse::<i64>().unwrap()*16;let oz=a[4].parse::<i64>().unwrap()*16;let n:i64=a[5].parse().unwrap();
 let t=FbmTerrain::new(seed,FbmParams{recipe:FbmRecipe::Eroded,..Default::default()}).unwrap().with_native_detail();
 let f=t.sample_fields(ox as f64/16.,oz as f64/16.);
 let mut out=BufWriter::new(File::create(format!("{name}.ground")).unwrap());
 let base=t.column_cells(ox,oz).ground_top;
 let mut low=i64::MAX;
 for dz in 0..n{for dx in 0..n{let x=ox+dx-n/2;let z=oz+dz-n/2;
  let c=t.column_cells(x,z);let(g,fl)=module_flora::grass(&t,x,z,c);
  let row=[(c.ground_top-base) as i16,(c.visible_top-base) as i16,c.ground_surface as i16,c.ground_subsurface as i16,c.cover_depth as i16,g as i16,fl as i16];
  low=low.min(c.ground_top-base);
  for v in row {out.write_all(&v.to_le_bytes()).unwrap();}
 }}
 let models=module_flora::templates();let mut seen=HashSet::new();
 let mut b=BufWriter::new(File::create(format!("{name}.plants")).unwrap());let mut occupied=0;let mut types=std::collections::BTreeMap::new();
 for z in (oz-n/2-128..oz+n/2+128).step_by(112){for x in (ox-n/2-128..ox+n/2+128).step_by(112){
 for (kind,rec) in module_flora::nearby_plants(&t,Cell{x,y:0,z}){if !seen.insert((kind,rec.root)){continue;}let mut inside=false;
 for v in &models[kind].voxels{let p=rec.world_cell(v.cell);let xx=p.x-ox+n/2;let zz=p.z-oz+n/2;
  if xx<0||xx>=n||zz<0||zz>=n {continue;}inside=true;occupied+=1;
  for val in [xx,p.y-base,zz]{b.write_all(&(val as i16).to_le_bytes()).unwrap();}
  let rgb=v.color.map(|p|((1.055*p.max(0.).powf(1./2.4)-0.055).clamp(0.,1.)*255.).round() as u8);
  b.write_all(&rgb).unwrap();b.write_all(&[v.material as u8]).unwrap();
 }
 if inside{*types.entry(kind).or_insert(0)+=1;}
 }}}
 println!("{name} {seed} ({},{}) {:?} {:.2}m, {} plant cells, {:?}, native side {} cells",ox/16,oz/16,f.biome,base as f64/16.,occupied,types,n);
}
