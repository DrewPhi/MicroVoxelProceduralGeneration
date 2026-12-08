use frontier_world::{FbmTerrain,FbmParams,FbmRecipe,Cell,Material,module_flora};
use std::collections::HashSet;
fn main(){
 let seed=1601932663;
 let t=FbmTerrain::new(seed,FbmParams{recipe:FbmRecipe::Eroded,..Default::default()}).unwrap().with_native_detail();
 let h=|x:f64,z:f64|{let c=Cell::from_meters([x,0.,z]);t.column_cells(c.x,c.z).visible_top as f64/16.};
 let mut seen=HashSet::new();let mut found=HashSet::new();
 for (cx,cz) in [(37121,39342),(-37984,23824),(35968,-40704),(22144,46208),(38178,39210),(5800,2200)]{
  for rad in 0i32..28{
   for j in -rad..=rad{for i in -rad..=rad{if i.abs().max(j.abs())!=rad{continue;}
    let c=Cell::from_meters([(cx+i*8)as f64,0.,(cz+j*8)as f64]);
    for (kind,r) in module_flora::nearby_plants(&t,c) {
     if !matches!(kind,16|24|21|22|28|12)||found.contains(&kind)||!seen.insert((kind,r.root)){continue;}
     let model=&module_flora::templates()[kind];
     let mut top=model.voxels.iter().filter(|v|kind!=22||v.material==Material::Flower).collect::<Vec<_>>();
     top.sort_by_key(|v|std::cmp::Reverse(v.cell.y));
     let mut tgt=[0.;3];for v in top.iter().take(8){let pos=r.world_cell(v.cell).center_m();for a in 0..3{tgt[a]+=pos[a]/8.;}}
     let mut best=(-1e5,[0.;3]);
     for a in 0..16{
      let ang=a as f64*std::f64::consts::TAU/16.;let (dx,dz)=(ang.sin(),ang.cos());
      let dist=if kind==22 {0.98}else{1.17};let x=tgt[0]-dx*dist;let z=tgt[2]-dz*dist;
      let y=(tgt[1]+0.02).max(h(x,z)+0.31);
      if y-tgt[1]>0.55{continue;}
      let e=[x,y,z];let mut score=0.;
      for side in [-0.13,0.,0.13]{for k in 0..=12{
       let u=k as f64/16.;let off=side*(1.-u);
       let p=[x+(tgt[0]-x)*u+dz*off,y+(tgt[1]-y)*u,z+(tgt[2]-z)*u-dx*off];
       let cell=Cell::from_meters(p);
       if p[1]<=h(p[0],p[2]) ||module_flora::voxel(&t,cell,false).is_some(){score-=if side==0.{1.35}else{0.25};}
      }}
      let horizon=[2.,5.,12.,25.,70.].map(|d|(h(x+dx*d,z+dz*d)-y)/d).into_iter().fold(-2.,f64::max);
      score-=0.5*horizon.max(-0.3);score-=0.5*(y-tgt[1]).abs();if score>best.0{best=(score,e);}
     }
     if best.0 < -0.7 {continue;}
     println!("kind={kind} seed={seed} root={:?} n={} score={:.3} --eye {:.3},{:.3},{:.3} --target {:.3},{:.3},{:.3}",r.root,model.voxels.len(),best.0,best.1[0],best.1[1],best.1[2],tgt[0],tgt[1],tgt[2]);
     found.insert(kind);
    }
   }}
  }
 }
}
