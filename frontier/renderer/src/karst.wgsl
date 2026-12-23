// Mirror world/src/karst.rs. The generator can only remove rock, so every
// existing upper-bound traversal remains conservative.
const KARST=false;
fn karst_fold(t:i32)->i32 {return abs((t&255)-128)-64;}
fn karst_bed(i:i32)->i32 {return (lattice_controls[i].x<<8u)>>8u;}
fn gallery(p:vec2i)->vec2i {
    let h=flora_hash(p>>vec2u(11),u32(lattice_view.origin.z)^0x4b415253u);
    let anchor=vec2i(896)+128*vec2i(i32(h&3u),i32((h>>2u)&3u));
    let delta=(p&vec2i(2047))-anchor;
    if any(abs(delta)>vec2i(736)) {return vec2i(0);}
    let c=(p-delta-lattice_view.origin.xy)>>vec2u(7);
    let pitch=i32(lattice_view.config.x)+1;
    if any(c<vec2i(3)) || any(c>=vec2i(pitch-3)) {return vec2i(0);}
    let i=c.x+pitch*c.y;
    let datum=karst_bed(i);
    if datum<512 {return vec2i(0);}
    let sx=abs(karst_bed(i+3)-karst_bed(i-3));
    let sz=abs(karst_bed(i+3*pitch)-karst_bed(i-3*pitch));
    if max(sx,sz)<176 {return vec2i(0);}
    let u=select(delta.y,delta.x,sx>sz);
    let v=select(delta.x,delta.y,sx>sz);
    let phase=i32(h>>16u);
    let a=u*256/(512+64*i32((h>>4u)&3u));
    let lateral=v-((u*(i32((h>>8u)&3u)-2))>>3u)-karst_fold((u>>1u)+phase)-(karst_fold(u*2+phase)>>2u);
    let b=lateral*256/(128+32*i32((h>>6u)&3u));
    let core=65536-a*a-b*b;
    if core<=0 {return vec2i(0);}
    let broad=lattice_relief_band(p,7u,h);
    let joint=lattice_relief_band(p,5u,h^0x957ad631u);
    let axis=datum-80-16*i32((h>>10u)&3u)+(u>>4u)+(broad>>3u);
    let low=axis-((core*(44+8*i32((h>>12u)&3u)+(joint>>4u)))>>16u);
    let high=axis+((core*(112+24*i32((h>>14u)&3u)+(broad>>2u)+(joint>>3u)))>>16u);
    return vec2i(low,high);
}

// A cell entered from above either hits an intact cap or passes the
// removed surface. Rays starting inside a gallery may also hit its ceiling.
fn gallery_hit(p:vec2i,ground:f32,t:f32,stop:f32,slope:f32,ordinary:LatticeHit)->LatticeHit {
    return gallery_interval(gallery(p),ground,t,stop,slope,ordinary);
}

fn gallery_interval(cells:vec2i,ground:f32,t:f32,stop:f32,slope:f32,ordinary:LatticeHit)->LatticeHit {
    let span=vec2f(cells)*.0625;
    let y=fma(t,slope,lattice_view.eye.y);
    if span.y<=span.x || ground<=span.x || y<span.x || (ground>span.y && y>=span.y) {
        if y<ground-.75 {
            return LatticeHit(ordinary.t,ordinary.face|8u,ordinary.material,ordinary.bed,0.);
        }
        return ordinary;
    }
    if slope<0. {
        let crossing=(span.x-lattice_view.eye.y)/slope;
        if crossing<stop {return LatticeHit(max(t,crossing),8u,3u,3u,0.);}
    } else if slope>0. && span.y<ground {
        let crossing=(span.y-lattice_view.eye.y)/slope;
        if crossing<stop {return LatticeHit(max(t,crossing),13u,3u,3u,0.);}
    }
    return lattice_miss(-1.);
}
