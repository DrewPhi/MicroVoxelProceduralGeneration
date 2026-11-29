// Secondary optical rays address the same integer columns as primary terrain.
// A ray stops when water absorbs the bed signal or when it exits the medium.
@group(0) @binding(59) var<uniform> water_displacement: array<vec4f,1024>;
const WATER_PATH:f32 = 9.;
const WATER_CLEAR:u32 = 0u;
const WATER_LIMIT:u32 = 15u;

struct WaterPatch {
    h:vec4i,
    tags:vec4i,
    heads:vec4i,
    weights:vec4i,
    edit:vec4i,
    detail:u32,
    relief:bool,
    wet:bool,
}

fn water_patch(tile:vec2i) -> WaterPatch {
    let side=i32(lattice_view.config.x)+1;
    let i=tile.x+tile.y*side;
    let a=lattice_controls[i];
    let b=lattice_controls[i+1];
    let c=lattice_controls[i+side];
    let d=lattice_controls[i+side+1];
    let h=lattice_control_heights(vec4i(a.x,b.x,c.x,d.x));
    let tags=vec4i(a.y,b.y,c.y,d.y);
    let roof=lattice_roofs[((side-1)*(side-1)-1)/3+tile.x+tile.y*(side-1)];
    var edit=vec4i(0);
    if (roof&(1<<30u))!=0 {
        edit=lattice_find_edit(tile.x+tile.y*(side-1),1,lattice_edits[0].x);
    }
    return WaterPatch(h,tags,lattice_heads(tags,h),lattice_relief_weights(tags),edit,u32(a.x)>>24u,a.y<0,
        ((a.y|b.y|c.y|d.y)&(1<<30u))!=0);
}

struct WaterSegment {
    distance:f32,
    normal:vec3f,
    material:u32,
}

fn water_segment(lo:f32,hi:f32,mat:u32,y:f32,dy:f32,t:f32,end:f32,side:vec3f) -> WaterSegment {
    if y>=lo && y<hi {return WaterSegment(t,side,mat);}
    let boundary=select(lo,hi,dy<0.);
    let delta=(boundary-y)/dy;
    if dy!=0. && delta>=0. && t+delta<end {
        return WaterSegment(t+delta,vec3f(0.,select(-1.,1.,dy<0.),0.),mat);
    }
    return WaterSegment(end,side,WATER_LIMIT);
}

// Handle edited beds, overhangs and displaced water using their exact spans.
fn water_edited(edit:vec4i,y:f32,dy:f32,t:f32,end:f32,side:vec3f,wet:bool) -> WaterSegment {
    var hit=WaterSegment(end,side,WATER_LIMIT);
    var occupied=false;
    var exit=end;
    for (var i=0;i<edit.z;i+=1) {
        var run=vec3i(0);
        if edit.w!=0 {
            let row=lattice_edits[edit.y+(i>>1u)];
            let words=select(row.xy,row.zw,(i&1)!=0);
            run=vec3i(words.x,(words.y<<8u)>>8u,i32(u32(words.y)>>24u));
        } else {
            run=lattice_edits[edit.y+i].xyz;
        }
        let lo=f32(run.x)*.0625;
        let hi=f32(run.y)*.0625;
        let mat=u32(run.z);
        if mat==7u {
            if y>=lo && y<hi {
                occupied=true;
                let face=select(lo,hi,dy>0.);
                if dy!=0. {exit=min(end,t+(face-y)/dy);}
            }
        } else if mat!=5u && mat!=6u {
            let candidate=water_segment(lo,hi,mat,y,dy,t,hit.distance,side);
            if candidate.material!=WATER_LIMIT {hit=candidate;}
        }
    }
    if wet && !occupied && hit.distance>t {return WaterSegment(t,-side,WATER_CLEAR);}
    if wet && exit<hit.distance {
        return WaterSegment(exit,vec3f(0.,select(-1.,1.,dy>0.),0.),WATER_CLEAR);
    }
    return hit;
}

fn water_column(p:WaterPatch,local:vec2i,world:vec2i,y:f32,dy:f32,t:f32,end:f32,face:vec3f,wet:bool) -> WaterSegment {
    if p.edit.z>0 {
        let edit=lattice_find_edit(local.x+local.y*LATTICE_WIDTH,p.edit.y,p.edit.z);
        // A fully cleared edited column still has a table entry.
        if edit.y>0 {return water_edited(edit,y,dy,t,end,face,wet);}
    }
    let base=lattice_interpolate(p.h,local);
    var bed=base;
    if p.relief {
        if LATTICE_DETAIL {
            let weight=lattice_small(p.weights,local);
            if weight!=0 {bed+=lattice_relief_scale(lattice_detail_top(p.detail,local,0u),weight);}
        } else {
            bed=i32(round(16.*lattice_exact_height(p.h,local,world,INF,-INF,true)));
        }
    }
    var head=bed;
    if p.wet {
        head=lattice_interpolate(p.heads,local);
        if head>base {bed=min(bed,head-1);}
        head=max(head,bed);
    }
    let ground=f32(bed)*.0625;
    let surface=f32(head)*.0625;
    if wet && y>=ground && y>=surface {return WaterSegment(t,-face,WATER_CLEAR);}
    if wet && dy>0. && y>=ground {
        let exit=t+(surface-y)/dy;
        if exit<end {return WaterSegment(max(t,exit),vec3f(0.,1.,0.),WATER_CLEAR);}
    }
    if y<ground || (dy<0. && y+dy*(end-t)<ground) {
        let materials=vec4u((p.tags>>vec4u(22u))&vec4i(15));
        let corner=lattice_material_corner(local,world,materials);
        var pigment=materials[corner];
        if y<ground-.75 {pigment=3u;}
        else if y<ground-.0625 || (p.wet && pigment>=9u) {
            pigment=u32((p.tags[corner]>>26u)&15);
        }
        if y<ground {return WaterSegment(t,face,pigment);}
        return WaterSegment(max(t,t+(ground-y)/dy),vec3f(0.,1.,0.),pigment);
    }
    return WaterSegment(end,face,WATER_LIMIT);
}

fn water_block_clear(section:WaterPatch, local:vec2i, low:f32, high:f32, wet:bool) -> bool {
    if section.edit.z!=0 || (wet && !section.wet) {return false;}
    let a=local;
    let b=a+vec2i(7,0);
    let c=a+vec2i(0,7);
    let d=a+vec2i(7);
    var roof=max(max(lattice_interpolate(section.h,a),lattice_interpolate(section.h,b)),
        max(lattice_interpolate(section.h,c),lattice_interpolate(section.h,d)));
    if section.relief {
        if LATTICE_DETAIL {
            let w=section.weights;
            let weight=max(max(w.x,w.y),max(w.z,w.w));
            if weight>0 {
                roof+=lattice_relief_scale(max(0,lattice_detail_top(section.detail,local,3u)),weight);
            }
        } else {roof+=3;}
    }
    if low<f32(roof)*.0625+.002 {return false;}
    if !wet {return true;}
    let floor_=min(min(lattice_interpolate(section.heads,a),lattice_interpolate(section.heads,b)),
        min(lattice_interpolate(section.heads,c),lattice_interpolate(section.heads,d)));
    return high<f32(floor_)*.0625-.002;
}

fn water_interval_start(section:WaterPatch, uv:vec2f, delta:vec2f, y:f32, dy:f32, span:f32, wet:bool) -> f32 {
    if section.edit.z!=0 || span<.22 {return 0.;}
    let head=section.heads;
    let lowest=f32(min(min(head.x,head.y),min(head.z,head.w)))*.0625;
    var duration=span;
    if wet {
        if !section.wet || y>=lowest-.0008 {return 0.;}
        if dy>0. {duration=min(span,(lowest-.0008-y)/dy);}
    }
    let h=vec4f(section.h)*.0625;
    var relief=0.;
    if section.relief {
        if LATTICE_DETAIL {
            let w=section.weights;
            let weight=max(max(w.x,w.y),max(w.z,w.w));
            if weight>0 {
                relief=f32(lattice_relief_scale(max(0,lattice_detail_top(section.detail,vec2i(0),7u)),weight))*.0625;
            }
        } else {relief=.1875;}
    }
    let curve=lattice_curve(h,uv,delta*(duration/span));
    let crossing=lattice_root_hit(curve+vec3f(lattice_margin(h)+relief,0.,0.),y,dy,duration);
    return select(max(0.,crossing*duration-.002),duration,crossing<0.);
}

fn trace_water_segment(origin:vec3f,d:vec3f,end:f32,wet:bool) -> WaterSegment {
    let local=fma(origin.xz,vec2f(16.),lattice_view.eye_fraction.xy);
    let base=lattice_view.eye_cell.xy+vec2i(floor(local));
    let fraction=fract(local);
    let positive=d.xz>=vec2f(0.);
    let step=select(vec2i(-1),vec2i(1),positive);
    let stride=select(.0625/abs(d.xz),vec2f(INF),d.xz==vec2f(0.));
    var crossing=select(fraction,1.-fraction,positive)*stride;
    crossing=select(crossing,vec2f(INF),d.xz==vec2f(0.));
    var cell=base;
    var last=vec2i(-1);
    var checked=vec2i(-8);
    var section:WaterPatch;
    var side=vec3f(0.,select(-1.,1.,d.y<0.),0.);
    var t=0.;
    let origin_y=lattice_view.eye.y+origin.y;
    let extent=i32(lattice_view.config.x)*LATTICE_WIDTH;
    for (var i=0u;i<220u;i+=1u) {
        if any(cell<vec2i(0)) || any(cell>=vec2i(extent)) {break;}
        let tile=cell>>vec2u(7);
        if any(tile!=last) {
            section=water_patch(tile);
            last=tile;
            let tile_start=tile<<vec2u(7);
            let outer=select(tile_start,tile_start+127,positive);
            let span=vec2f(abs(outer-cell))*stride;
            let edges=crossing+select(span,vec2f(0.),d.xz==vec2f(0.));
            let unresolved=min(end,min(edges.x,edges.y));
            let dur=unresolved-t;
            let uv=clamp(fma(vec2f(t),d.xz*16.,vec2f(base-tile_start)+fraction)/128.,vec2f(0.),vec2f(1.));
            let advance=water_interval_start(section,uv,d.xz*(dur/8.),fma(t,d.y,origin_y),d.y,dur,wet);
            if advance>.19 {
                let stop=min(unresolved,t+advance);
                if stop>=end {break;}
                let moved=edges<=vec2f(stop);
                let at=base+vec2i(floor(fma(vec2f(stop),d.xz*16.,fraction)));
                let next=select(clamp(at,tile_start,tile_start+127),outer+step,moved);
                let shift=vec2f(abs(next-cell))*stride;
                crossing+=select(shift,vec2f(0.),d.xz==vec2f(0.));
                if any(moved) {
                    side=select(vec3f(0.,0.,-f32(step.y)),vec3f(-f32(step.x),0.,0.),moved.x);
                }
                cell=next;
                t=stop;
                continue;
            }
        }
        let block=cell&vec2i(~7);
        if any(block!=checked) {
            checked=block;
            let outer=select(block,block+7,positive);
            let span=vec2f(abs(outer-cell))*stride;
            let edges=crossing+select(span,vec2f(0.),d.xz==vec2f(0.));
            let stop=min(end,min(edges.x,edges.y));
            let y0=fma(t,d.y,origin_y);
            let y1=fma(stop,d.y,origin_y);
            if stop-t>.22 && water_block_clear(section,block&vec2i(127),min(y0,y1),max(y0,y1),wet) {
                if stop>=end {break;}
                let moved=edges<=vec2f(stop);
                let at=base+vec2i(floor(fma(vec2f(stop),d.xz*16.,fraction)));
                let next=select(clamp(at,block,block+7),outer+step,moved);
                let shift=vec2f(abs(next-cell))*stride;
                crossing+=select(shift,vec2f(0.),d.xz==vec2f(0.));
                side=select(vec3f(0.,0.,-f32(step.y)),vec3f(-f32(step.x),0.,0.),moved.x);
                cell=next;
                t=stop;
                continue;
            }
        }
        let outgoing=min(end,min(crossing.x,crossing.y));
        if outgoing>t {
            let hit=water_column(section,cell&vec2i(127),cell+lattice_view.origin.xy,
                fma(t,d.y,origin_y),d.y,t,outgoing,side,wet);
            if hit.material!=WATER_LIMIT {return hit;}
        }
        if outgoing>=end {break;}
        let x=crossing.x<=crossing.y;
        let z=crossing.y<=crossing.x;
        cell+=select(vec2i(0),step,vec2(x,z));
        crossing+=select(vec2f(0.),stride,vec2(x,z));
        side=select(vec3f(0.,0.,-f32(step.y)),vec3f(-f32(step.x),0.,0.),x);
        t=outgoing;
    }
    return WaterSegment(end,side,WATER_LIMIT);
}

fn water_displacement_at(cell:vec2i) -> f32 {
    return water_displacement[cell.y*16+(cell.x>>2u)][cell.x&3];
}

fn native_wave(relative:vec3f) -> vec3f {
    let section=lattice_view.waves;
    if section.w==0. || abs(relative.y+lattice_view.eye.y-section.z)>.21 {return vec3f(0.);}
    let cell=vec2i(floor((relative.xz-section.xy)*8.));
    if any(cell<vec2i(1)) || any(cell>vec2i(62)) {return vec3f(0.);}
    let center=water_displacement_at(cell);
    let east=water_displacement_at(cell+vec2i(1,0));
    let west=water_displacement_at(cell-vec2i(1,0));
    let north=water_displacement_at(cell+vec2i(0,1));
    let south=water_displacement_at(cell-vec2i(0,1));
    return vec3f((west-east)*4.,clamp(center,-.026,.026),(south-north)*4.);
}

fn water_bed_shade(hit:WaterSegment,relative:vec3f,ray:vec3f,dist:f32) -> vec3f {
    let pigment=native_view.palette[water_bed_material(hit.material)].rgb;
    let voxel=vec3f(lattice_material_cell(relative,hit.normal))*.0625+vec3f(.03125);
    let footprint=rolling_water_footprint(ray,hit.normal,dist);
    let pattern=water_bed_pattern(voxel.xz,native_view.water.z,footprint,hit.distance);
    let normal_light=rolling_light_visible(hit.normal,.58);
    let bounce=rolling_light_visible(vec3f(0.,1.,0.),.58);
    return pigment*mix(normal_light,bounce,.23)*pattern;
}

fn native_water_medium(color:vec3f,path:f32) -> vec3f {
    // Let a few metres of clean water show the bed before scattering wins.
    // Fade the remaining signal out before the bounded optical ray ends.
    return mix(water_medium(color,.68*path),water_deep(),smoothstep(6.5,WATER_PATH,path));
}

fn native_water_color(ray:vec3f,position:vec3f,center:vec3f,face:vec3f,hit:LatticeHit) -> vec3f {
    let surface=vec3f(0.,1.,0.);
    let wave=native_wave(center);
    let ambient=rolling_water_normal(center,surface,ray,hit.t);
    let ripple=mix(surface,ambient,.56+.27*native_view.sky.x);
    let normal=normalize(ripple+vec3f(wave.x,0.,wave.z));
    var below=water_deep();
    let path=refract(ray,normal,1./1.333);
    if dot(path,path)>.5 {
        // Enter the wet side of the exact interface before casting.
        // Move the optical entry laterally with the displaced surface. The
        // visible silhouette and collision stay on the occupied voxel faces.
        let shift=select(vec2f(0.),ray.xz*wave.y/min(-.15,ray.y),face.y>.5);
        let origin=position+vec3f(shift.x,0.,shift.y)-face*.003+path*.001;
        let bed=trace_water_segment(origin,path,WATER_PATH,true);
        if bed.material>0u && bed.material<WATER_LIMIT {
            let point=origin+path*bed.distance;
            below=native_water_medium(water_bed_shade(bed,point,path,hit.t+bed.distance),bed.distance);
        } else if bed.material==WATER_CLEAR {
            // Tiny stepped interfaces near a bank can refract directly
            // back out of the wet column. Preserve their nearby substrate.
            let fallback=native_view.palette[water_bed_material(hit.bed)].rgb;
            below=rolling_bed_transmission(ray,normal,fallback,hit.water_depth,center,hit.t);
        }
    }
    // The transmitted direction is already available. Use both interface
    // angles for the two Fresnel polarizations instead of the grazing fit.
    let incident=max(0.,-dot(ray,normal));
    let transmitted=max(0.,-dot(path,normal));
    let s=(incident-1.333*transmitted)/max(.001,incident+1.333*transmitted);
    let p=(1.333*incident-transmitted)/max(.001,1.333*incident+transmitted);
    let reflection=select(1.,.5*(s*s+p*p),dot(path,path)>.5);
    let sky=water_sky(reflect(ray,normal),native_view.sun.xyz,native_view.sky.x);
    return mix(below,sky,reflection)
        + water_glint(ray,normal,native_view.sun.xyz,native_view.sky.x)*min(1.,3.*reflection);
}

fn native_underwater(ray:vec3f,scale:f32,far:f32) -> vec4f {
    let limit=min(WATER_PATH,far*scale);
    let hit=trace_water_segment(vec3f(0.),ray,limit,true);
    let point=ray*hit.distance;
    var light=water_deep();
    if hit.material>0u && hit.material<WATER_LIMIT {
        light=water_bed_shade(hit,point,ray,hit.distance);
    } else if hit.material==WATER_CLEAR {
        let wave=native_wave(point);
        // A small voxel riser on a connected surface should not behave like
        // a separate vertical prism. Preserve its intersection for depth.
        let boundary=select(hit.normal,vec3f(0.,1.,0.),ray.y>.0 && hit.normal.y>=0.);
        let swell=rolling_water_normal(point,-boundary,ray,hit.distance);
        let outward=normalize(-swell+vec3f(wave.x,0.,wave.z));
        let transmitted=refract(ray,-outward,1.333);
        if dot(transmitted,transmitted)>.5 {
            light=water_sky(transmitted,native_view.sun.xyz,native_view.sky.x);
            if transmitted.y<.35 {
                let entry=point+hit.normal*.002;
                let shore=trace_water_segment(entry,transmitted,6.,false);
                if shore.material>0u && shore.material<WATER_LIMIT {
                    light=water_bed_shade(shore,entry+transmitted*shore.distance,transmitted,hit.distance+shore.distance);
                }
            }
        } else {
            let reflected=reflect(ray,-outward);
            let bounce=point-hit.normal*.002;
            let bed=trace_water_segment(bounce,reflected,max(.01,limit-hit.distance),true);
            if bed.material>0u && bed.material<WATER_LIMIT {
                light=native_water_medium(water_bed_shade(bed,bounce+reflected*bed.distance,reflected,hit.distance+bed.distance),bed.distance);
            }
        }
    }
    return vec4f(native_water_medium(light,hit.distance),max(NEAR,hit.distance/scale));
}
