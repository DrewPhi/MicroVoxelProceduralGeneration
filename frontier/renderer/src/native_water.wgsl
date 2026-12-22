// Secondary optical rays address the same integer columns as primary terrain.
// A ray stops when water absorbs the bed signal or when it exits the medium.
const WATER_PATH:f32 = 9.;
// At 23.5 m even the least absorbed channel transmits less than 1/500.
const CLEAR_WATER_PATH:f32 = 23.5;
fn long_water_transmission()->bool {
    if WATER_FIXED_FLAGS>=0 {return (WATER_FIXED_FLAGS&1)!=0;}
    return (native_view.source.w&64u)!=0u;
}
fn water_intervals()->bool {
    if WATER_FIXED_FLAGS>=0 {return (WATER_FIXED_FLAGS&2)!=0;}
    return (native_view.source.w&128u)!=0u;
}
fn optical_limit()->f32 {return select(WATER_PATH,CLEAR_WATER_PATH,long_water_transmission());}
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
    fall:i32,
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
        ((a.y|b.y|c.y|d.y)&(1<<30u))!=0,lattice_fall_slot(tile,roof));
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
fn water_edited(edit:vec4i,flow:vec2i,y:f32,dy:f32,t:f32,end:f32,side:vec3f,wet:bool) -> WaterSegment {
    var hit=WaterSegment(end,side,WATER_LIMIT);
    var occupied=false;
    var exit=end;
    if flow.y>flow.x {
        let bounds=vec2f(flow)*.0625;
        if !wet && long_water_transmission() {
            hit=water_segment(bounds.x,bounds.y,7u,y,dy,t,end,side);
        }
        if y>=bounds.x && y<bounds.y {
            occupied=true;
            if dy!=0. {exit=min(end,t+(select(bounds.x,bounds.y,dy>0.)-y)/dy);}
        }
    }
    var packed_row=vec4i(0);
    for (var i=0;i<edit.z;i+=1) {
        var run=vec3i(0);
        if (edit.w&1)!=0 {
            if (i&1)==0 {packed_row=lattice_edits[edit.y+(i>>1u)];}
            let words=select(packed_row.xy,packed_row.zw,(i&1)!=0);
            run=vec3i(words.x,(words.y<<8u)>>8u,i32(u32(words.y)>>24u));
        } else {
            run=lattice_edits[edit.y+i].xyz;
        }
        let lo=f32(run.x)*.0625;
        let hi=f32(run.y)*.0625;
        let mat=u32(run.z);
        if mat==7u {
            if !wet && long_water_transmission() {
                let surface=water_segment(lo,hi,mat,y,dy,t,hit.distance,side);
                if surface.material!=WATER_LIMIT {hit=surface;}
            }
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
    let flow=flow_column(world-lattice_view.origin.xy);
    if wet && flow.y>flow.x {
        let span=vec2f(flow)*.0625;
        let y_end=fma(end-t,dy,y);
        // A packed span is occupied all the way to its actual bed. An
        // interior optical segment needs neither a terrain sample nor a
        // material lookup. A bed hit still uses the native solid solver.
        if y>=span.x && y<span.y && y_end>=span.x {
            if y_end<span.y {return WaterSegment(end,face,WATER_LIMIT);}
            if dy>0. {return WaterSegment(t+(span.y-y)/dy,vec3f(0.,1.,0.),WATER_CLEAR);}
        }
    }
    // The primary cache has already resolved the displaced bed and head
    // for this frame. Only a tagged wet column proves a liquid span.
    // A bed contact still needs the ordinary material and face calculation.
    let cache_side=i32(lattice_view.config.w>>1u);
    if wet && cache_side>0 && flow.x==flow.y {
        let at=world-lattice_view.origin.xy;
        let origin=(lattice_view.eye_cell.xy & vec2i(-128))-cache_side/2;
        if all(at>=origin) && all(at<origin+cache_side) {
            let slot=at & vec2i(cache_side-1);
            let word=local_columns[slot.x+slot.y*cache_side];
            if ((word>>19u)&15u)==7u {
                let bits=select(11u,7u,(word&0x80000000u)!=0u);
                let shift=32u-bits;
                let top=(i32(word)<<shift)>>shift;
                let bed=top-i32((word&0x7ffffu)>>bits);
                let stop=fma(end-t,dy,y);
                if min(y,stop)>=f32(bed)*.0625 && max(y,stop)<f32(top)*.0625 {
                    return WaterSegment(end,face,WATER_LIMIT);
                }
            }
        }
    }
    if p.edit.z>0 {
        let edit=lattice_edit_column(p.edit,local.x+local.y*LATTICE_WIDTH);
        // A fully cleared edited column still has a table entry.
        if edit.y>0 {return water_edited(edit,flow,y,dy,t,end,face,wet);}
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
        let cell=world-lattice_view.origin.xy;
        if lattice_fall_open(p.fall,cell,head) || (head==0 && surf_owns(cell,bed)) {
            head=bed;
        } else {
            // Below the lowest possible trough the upper interface cannot
            // affect a descending ray. Keep checking the actual bed.
            let lower=f32(head)*.0625-ocean_extent()-lattice_view.wave_grade.w;
            if !wet || dy>0. || y>=lower-.002 {
                head=water_top(cell,bed,head,local,p.heads,p.tags);
            } else {head=max(bed,head);}
        }
    }
    if flow.y>flow.x {head=max(head,flow.y);}
    let ground=f32(bed)*.0625;
    let surface=f32(head)*.0625;
    if !wet && long_water_transmission() && head>bed && y>=ground {
        let water_face=water_segment(ground,surface,7u,y,dy,t,end,face);
        if water_face.material!=WATER_LIMIT {return water_face;}
    }
    if wet && y>=ground && y>=surface {return WaterSegment(t,-face,WATER_CLEAR);}
    if wet && dy>0. && y>=ground {
        let exit=t+(surface-y)/dy;
        if exit<end {return WaterSegment(max(t,exit),vec3f(0.,1.,0.),WATER_CLEAR);}
    }
    if y<ground || (dy<0. && y+dy*(end-t)<ground) {
        let materials=vec4u((p.tags>>vec4u(22u))&vec4i(15));
        let corner=lattice_material_corner(local,world,materials);
        let below=u32((p.tags[corner]>>26u)&15);
        var pigment=lattice_bed_surface(world,materials[corner],below,head>bed);
        if y<ground-.75 {pigment=3u;}
        else if y<ground-.0625 {pigment=below;}
        if y<ground {return WaterSegment(t,face,pigment);}
        return WaterSegment(max(t,t+(ground-y)/dy),vec3f(0.,1.,0.),pigment);
    }
    return WaterSegment(end,face,WATER_LIMIT);
}

fn water_block_clear(section:WaterPatch, local:vec2i, low:f32, high:f32, wet:bool, moved:bool) -> bool {
    if wet && section.fall!=0 {return false;}
    let margin=select(0.,select(lattice_view.wave_grade.z,lattice_view.wave_grade.w,wet)+ocean_extent(),moved);
    if section.edit.z!=0 {
        if !water_intervals() || section.edit.w<=0 || LATTICE_EDIT_BLOCK_SHIFT<3u {return false;}
        let block=local>>vec2u(LATTICE_EDIT_BLOCK_SHIFT);
        let stride=LATTICE_WIDTH>>LATTICE_EDIT_BLOCK_SHIFT;
        let proof=lattice_edits[section.edit.w+2048+block.x+block.y*stride];
        if wet {
            let packed=u32(proof.w);
            if packed==0u {return false;}
            let bottom=proof.x-i32(packed>>16u);
            let top=proof.x-i32(packed&65535u);
            return low>f32(bottom)*.0625+.003 && high<f32(top)*.0625-.003-margin;
        }
        return low>f32(proof.x)*.0625+.003+margin
            || (!moved && low>f32(proof.y)*.0625+.003 && high<f32(proof.z)*.0625-.003);
    }
    if wet && !section.wet {return false;}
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
    if !wet {
        if !long_water_transmission() || !section.wet {return true;}
        let top=max(max(section.heads.x,section.heads.y),max(section.heads.z,section.heads.w));
        return low>f32(top)*.0625+.002+margin;
    }
    let floor_=min(min(lattice_interpolate(section.heads,a),lattice_interpolate(section.heads,b)),
        min(lattice_interpolate(section.heads,c),lattice_interpolate(section.heads,d)));
    return high<f32(floor_)*.0625-.002-margin;
}

fn water_interval_start(section:WaterPatch, uv:vec2f, delta:vec2f, y:f32, dy:f32, span:f32, wet:bool, moved:bool) -> f32 {
    if wet && section.fall!=0 {return 0.;}
    let displacement=select(0.,select(lattice_view.wave_grade.z,lattice_view.wave_grade.w,wet)+ocean_extent(),moved);
    if section.edit.z!=0 || span<.22 {return 0.;}
    if !water_intervals() && !wet && long_water_transmission() && section.wet {return 0.;}
    let head=section.heads;
    let lowest=f32(min(min(head.x,head.y),min(head.z,head.w)))*.0625-displacement;
    var duration=span;
    if wet && !section.wet {return 0.;}
    if !water_intervals() && wet {
        if y>=lowest-.0008 {return 0.;}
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
    var crossing=lattice_root_hit(curve+vec3f(lattice_margin(h)+relief,0.,0.),y,dy,duration);
    if water_intervals() && section.wet && (wet || long_water_transmission()) {
        // A ray travelling through liquid must stay below the lower bound
        // of the native surface. A dry ray must stay above its upper bound.
        let heads=vec4f(section.heads)*.0625;
        let sign_=select(1.,-1.,wet);
        let margin=lattice_margin(heads)+select(0.,.0625,wet)+displacement;
        let plane=lattice_curve(heads,uv,delta)*sign_+vec3f(margin,0.,0.);
        let next=lattice_root_hit(plane,y*sign_,dy*sign_,span);
        if next>=0. && (crossing<0. || next<crossing) {crossing=next;}
    }
    return select(max(0.,crossing*duration-.002),duration,crossing<0.);
}

fn voxel_water_slab(lo:vec2i,hi:vec2i,y0:f32,y1:f32) -> bool {
    let r=ocean_extent();
    if r>0. && min(y0,y1)<r+.004 && max(y0,y1)>-r-.004 {return true;}
    let levels=vec2f(lattice_view.water_origin.zw)*.0625+vec2f(-r,r);
    return min(y0,y1)<levels.y+.004 && max(y0,y1)>levels.x-.004 && voxel_water_overlap(lo,hi);
}

fn hull_at(cell:vec3i)->u32 {
    let j=u32(cell.x+21*(cell.y+10*cell.z));
    let word=lattice_view.hull_cells[j/32u][(j/8u)%4u];
    return (word>>((j%8u)*4u))&15u;
}

// The canonical sea and the carried liquid may be at different levels.
fn hull_camera_wet()->bool {
    let exterior=lattice_view.eye_fraction.w>.5;
    if lattice_view.hold_origin.w==0 {return exterior;}
    let p=vec3f(lattice_view.boat_rows[0].w,lattice_view.boat_rows[1].w,lattice_view.boat_rows[2].w);
    let cell=vec3i(floor(p+vec3f(10.5,.5,26.5)));
    if any(vec3u(cell)>=vec3u(21u,10u,53u)) || hull_at(cell)!=7u {return exterior;}
    return !dry_interior(vec3f(0.));
}

// Intersect the actual moving solid cells and trapped liquid. The
// canonical terrain traversal stays independent of the vessel. A
// chamber suppresses the exterior interface only while inside it.
fn hull_optical(origin:vec3f,d:vec3f,end:f32,wet:bool,outer:WaterSegment)->WaterSegment {
    if lattice_view.hold_origin.w==0 {return outer;}
    let a=lattice_view.boat_rows[0];
    let b=lattice_view.boat_rows[1];
    let c=lattice_view.boat_rows[2];
    let point=vec4f(origin,1.);
    let offset=vec3f(dot(a,point),dot(b,point),dot(c,point))+vec3f(10.5,.5,26.5);
    let dir=vec3f(dot(a.xyz,d),dot(b.xyz,d),dot(c.xyz,d));
    let extent=vec3f(21.,10.,53.);
    // A ray outside any slab must travel toward it. Reject outward
    // rays here as well as parallel ones before computing reciprocals.
    // Use the same parallel threshold as the full interval test.
    if any(((offset<vec3f(0.)) & (dir<vec3f(1e-9))) |
           ((offset>=extent) & (dir>vec3f(-1e-9)))) {return outer;}
    let parallel=abs(dir)<vec3f(1e-9);
    let inv=1./select(dir,vec3f(1.),parallel);
    let t0=-offset*inv;
    let t1=(extent-offset)*inv;
    let near=select(min(t0,t1),vec3f(-INF),parallel);
    let far=select(max(t0,t1),vec3f(INF),parallel);
    var t=max(0.,max(max(near.x,near.y),near.z));
    let stop=min(end,min(min(far.x,far.y),far.z));
    if t>=stop || t>outer.distance {return outer;}
    let positive=dir>vec3f(0.);
    let sign_=select(vec3f(.0625),vec3f(-.0625),positive);
    let step=select(vec3i(-1),vec3i(1),positive);
    var cell=clamp(vec3i(floor(fma(dir,vec3f(t),offset))),vec3i(0),vec3i(20,9,52));
    let edge=vec3f(cell+select(vec3i(0),vec3i(1),positive));
    var times=select((edge-offset)*inv,vec3f(INF),parallel);
    var n=-d;
    var masked=false;
    // At most 21+10+53 distinct grid crossings, including tangencies.
    for(var i=0u;i<85u;i+=1u){
        if any(vec3u(cell)>=vec3u(21u,10u,53u)) || t>=stop {break;}
        let next=min(stop,min(times.x,min(times.y,times.z)));
        if next>t {
            let m=hull_at(cell);
            if m==0u {
                if masked {return WaterSegment(t,select(n,-n,wet),outer.material);}
                if outer.distance<next {return outer;}
            } else if m!=7u {
                return WaterSegment(t,n,m);
            } else {
                let local_y=fma(dir.y,t,offset.y)-.5;
                let level=bitcast<f32>(lattice_view.hold_extent.w);
                let at=min((next-t)*.5,.00001);
                let dry=dry_interior(origin+d*(t+at));
                if dry==wet {return WaterSegment(t,select(n,-n,wet),select(7u,WATER_CLEAR,wet));}
                // A single level hold retains its fractional water plane.
                // Multiple tilted holds store their native dry membership.
                if dir.y!=0. && ((dir.y>0.)==wet) && level> -100. {
                    let plane=t+(level-local_y)/dir.y;
                    if plane>t+at && plane<next && dry_interior(origin+d*((plane+next)*.5))==wet {
                        return WaterSegment(plane,b.xyz*.0625,select(7u,WATER_CLEAR,wet));
                    }
                }
                if outer.distance<next && (outer.material==7u || outer.material==WATER_CLEAR) {masked=true;}
                if outer.distance<next && !masked {return outer;}
            }
        }
        let crossed=times<=vec3f(next);
        // Keep x then y precedence on ties without dynamic indexing of
        // a per-fragment matrix inside the DDA.
        n=select(select(c.xyz*sign_.z,b.xyz*sign_.y,crossed.y),a.xyz*sign_.x,crossed.x);
        cell+=select(vec3i(0),step,crossed);
        times+=select(vec3f(0.),abs(inv),crossed);
        t=next;
    }
    if masked {return WaterSegment(stop,select(n,-n,wet),select(outer.material,WATER_LIMIT,stop>=end));}
    return outer;
}

fn trace_water_segment(origin:vec3f,d:vec3f,end:f32,wet:bool)->WaterSegment {
    let outer=trace_exterior_water(origin,d,end,wet);
    return hull_optical(origin,d,end,wet,outer);
}

fn trace_exterior_water(origin:vec3f,d:vec3f,end:f32,wet:bool) -> WaterSegment {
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
    // A long dry refracted ray uses the published conservative roofs to
    // cross open air. The wet ray has a finite bound from extinction.
    let wide=long_water_transmission();
    let flow_relevant=wet || wide;
    let max_steps=select(220u,u32(ceil(end*22.628))+16u,wide);
    for (var i=0u;i<max_steps;i+=1u) {
        if any(cell<vec2i(0)) || any(cell>=vec2i(extent)) {break;}
        let tile=cell>>vec2u(7);
        if any(tile!=last) {
            if wide && !wet && end>CLEAR_WATER_PATH {
                var skipped=false;
                for(var level=6i;level>=0;level-=3) {
                    let width=128i<<u32(level);
                    let low_cell=cell&vec2i(-width);
                    let outer=select(low_cell,low_cell+width-1,positive);
                    let span=vec2f(abs(outer-cell))*stride;
                    let edges=crossing+select(span,vec2f(0.),d.xz==vec2f(0.));
                    let stop=min(end,min(edges.x,edges.y));
                    let side_tiles=i32(lattice_view.config.x)>>u32(level);
                    if side_tiles==0 {continue;}
                    let index=tile>>vec2u(u32(level));
                    let word=lattice_roofs[(side_tiles*side_tiles-1)/3+index.x+side_tiles*index.y];
                    let roof=voxel_water_roof(f32(select(word,(word<<8u)>>8u,level==0))*.0625,low_cell,low_cell+width);
                    let y=fma(t,d.y,origin_y);
                    let y_end=fma(stop,d.y,origin_y);
                    if min(y,y_end)<=roof+.004 || flow_overlap(low_cell,low_cell+width,y,y_end) {continue;}
                    if stop>=end {return WaterSegment(end,side,WATER_LIMIT);}
                    let moved=edges<=vec2f(stop);
                    let at=base+vec2i(floor(fma(vec2f(stop),d.xz*16.,fraction)));
                    let next=select(clamp(at,low_cell,low_cell+width-1),outer+step,moved);
                    crossing+=select(vec2f(abs(next-cell))*stride,vec2f(0.),d.xz==vec2f(0.));
                    side=select(vec3f(0.,0.,-f32(step.y)),vec3f(-f32(step.x),0.,0.),moved.x);
                    cell=next;
                    t=stop;
                    skipped=true;
                    break;
                }
                if skipped {continue;}
            }
            section=water_patch(tile);
            last=tile;
            let tile_start=tile<<vec2u(7);
            let outer=select(tile_start,tile_start+127,positive);
            let span=vec2f(abs(outer-cell))*stride;
            let edges=crossing+select(span,vec2f(0.),d.xz==vec2f(0.));
            let unresolved=min(end,min(edges.x,edges.y));
            let dur=unresolved-t;
            let uv=clamp(fma(vec2f(t),d.xz*16.,vec2f(base-tile_start)+fraction)/128.,vec2f(0.),vec2f(1.));
            let y0=fma(t,d.y,origin_y);
            let y1=fma(unresolved,d.y,origin_y);
            let moved=voxel_water_slab(tile_start,tile_start+128,y0,y1);
            var advance=0.;
            if !surf_overlap(tile_start,tile_start+128) && (!flow_relevant || !flow_overlap(tile_start,tile_start+128,y0,y1)) {
                // Deep refracted rays quickly descend faster than the
                // steepest allowed wave. Check native sides until the
                // entire remaining tile is provably submerged.
                let slope=f32(lattice_view.ocean_grid.w)/65536.;
                let wake=voxel_water_overlap(tile_start,tile_start+128);
                let extra_depth=select(0.,lattice_view.wave_grade.w,wake);
                let deep=wet && LATTICE_DETAIL && lattice_view.ocean_grid.z>0
                    && -d.y>slope*max(abs(d.x),abs(d.z))
                    && section.wet && section.fall==0 && section.edit.z==0
                    && all(section.heads==vec4i(0)) && all(section.weights==vec4i(0))
                    && all(section.h<vec4i(-3*lattice_view.ocean_grid.z))
                    && all(vec4f(section.h)*.0625<vec4f(y1-.005))
                    && (!wake || all(vec4f(section.h)*.0625 < vec4f(-3.*ocean_extent()-extra_depth-.0625)));
                if deep {
                    var next=cell;
                    var at=t;
                    var exits=crossing;
                    var normal=side;
                    for(var probe=0;probe<6;probe++) {
                        let y=fma(at,d.y,origin_y);
                        if y < -ocean_extent()-extra_depth-.002 {advance=dur;break;}
                        let h=ocean_fixed(next+lattice_view.origin.xy);
                        var top=(h+524288)>>20u;
                        if wake {top+=voxel_water_delta(next);}
                        if y>=f32(top)*.0625 {
                            return WaterSegment(at,-normal,WATER_CLEAR);
                        }
                        let stop=min(exits.x,exits.y);
                        if stop>=unresolved || (y+extra_depth)*16.<f32(h)*(1./1048576.)-.85-slope {
                            advance=dur;
                            break;
                        }
                        let crossed=exits<=vec2f(stop);
                        next+=select(vec2i(0),step,crossed);
                        exits+=select(vec2f(0.),stride,crossed);
                        normal=select(vec3f(0.,0.,-f32(step.y)),vec3f(-f32(step.x),0.,0.),crossed.x);
                        at=stop;
                    }
                }
                if advance==0. {
                    advance=water_interval_start(section,uv,d.xz*(dur/8.),y0,d.y,dur,wet,moved);
                }
            }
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
            var clear=false;
            if stop-t>.22 {
                var flow_class=0u;
                if flow_relevant {flow_class=flow_block_class(block,y0,y1);}
                clear=(flow_class==2u && wet) || (flow_class==0u
                    && !surf_overlap(block,block+8) && water_block_clear(section,block&vec2i(127),min(y0,y1),max(y0,y1),wet,voxel_water_slab(block,block+8,y0,y1)));
            }
            if clear {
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
    return bitcast<f32>(water_surface_cells[cell.y*16+(cell.x>>2u)][cell.x&3]);
}

fn native_wave(relative:vec3f) -> vec3f {
    let section=lattice_view.waves;
    if section.w==0. {return vec3f(0.);}
    let stage=section.z-dot(relative.xz-section.xy,lattice_view.wave_grade.xy);
    if abs(relative.y+lattice_view.eye.y-stage)>.21 {return vec3f(0.);}
    let cell=vec2i(floor((relative.xz-section.xy)*8.));
    if any(cell<vec2i(1)) || any(cell>vec2i(62)) {return vec3f(0.);}
    let center=water_displacement_at(cell);
    let east=water_displacement_at(cell+vec2i(1,0));
    let west=water_displacement_at(cell-vec2i(1,0));
    let north=water_displacement_at(cell+vec2i(0,1));
    let south=water_displacement_at(cell-vec2i(0,1));
    return vec3f((west-east)*4.,clamp(center,-.026,.026),(south-north)*4.);
}

// Sunlight transmitted to the bed and scattered by foam enters through the
// water surface. Query its outdoor light field once and share that sample.
fn water_incident_light(relative:vec3f) -> vec2f {
    let exposure=broad_irradiance(view.eye.xyz+relative);
    let direct=exposure.x*woodland_sun_visibility(relative)
        *aircraft_sun_visibility(relative)*formation_sun_visibility(relative)*canopy_ground_light(relative);
    return vec2f(direct,exposure.y);
}

// Shade the actual refracted bed cell, not the surface entry tile. Wet
// controls use substrate in place of dry grass, snow and ice. Keep edits,
// solid walls and individual cobbles on their own native material.
fn bed_pigment(cell:vec2i,material:u32)->vec3f {
    let base=native_view.palette[water_bed_material(material)].rgb;
    if !LATTICE_DETAIL || (material!=2u && material!=3u && material!=8u) {return base;}
    let tile=cell>>vec2u(7u);
    if any(vec2u(tile)>=vec2u(lattice_view.config.x)) {return base;}
    let p=water_patch(tile);
    let local=cell&vec2i(127);
    if p.edit.z>0 && lattice_edit_column(p.edit,local.x+local.y*128).y>0 {return base;}
    let top=vec4u((p.tags>>vec4u(22u))&vec4i(15));
    let below=vec4u((p.tags>>vec4u(26u))&vec4i(15));
    let bed=select(top,below,(top==vec4u(1u)) | (top>=vec4u(9u)));
    if all(bed==vec4u(bed.x)) || all(bed!=vec4u(material)) {return base;}
    let uv=(vec2f(local)+.5)/128.;
    let tint=mix(mix(native_view.palette[bed.x].rgb,native_view.palette[bed.y].rgb,uv.x),
                 mix(native_view.palette[bed.z].rgb,native_view.palette[bed.w].rgb,uv.x),uv.y);
    let world=vec2f(cell+lattice_view.origin.xy)*.0625;
    let grain=pigment_noise(world/1.7,0x20a90ab4u)-.5;
    let same=vec4f(select(vec4i(0),vec4i(1),bed==vec4u(material)));
    let share=mix(mix(same.x,same.y,uv.x),mix(same.z,same.w,uv.x),uv.y);
    return mix(tint*(1.+.24*grain),base,smoothstep(.63,.97,share));
}

fn water_bed_shade(hit:WaterSegment,relative:vec3f,ray:vec3f,dist:f32,light:vec2f) -> vec3f {
    let cell=lattice_material_cell(relative,hit.normal);
    let voxel=vec3f(cell)*.0625+vec3f(.03125);
    var pigment=native_view.palette[water_bed_material(hit.material)].rgb;
    if hit.normal.y>.5 {
        pigment=bed_pigment(cell.xz-lattice_view.origin.xy,hit.material);
    }
    let footprint=rolling_water_footprint(ray,hit.normal,dist);
    var pattern=1.;
    if !physical_water_surface() {pattern=water_bed_pattern(voxel.xz,native_view.water.z,footprint,hit.distance);}
    let normal_light=rolling_light_irradiance(hit.normal,light.x*.75,light.y);
    let bounce=rolling_light_irradiance(vec3f(0.,1.,0.),light.x*.75,light.y);
    return pigment*(mix(normal_light,bounce,.23)+torch_irradiance(relative,hit.normal))*pattern;
}

fn native_water_medium(color:vec3f,path:f32) -> vec3f {
    // Let a few metres of clean water show the bed before scattering wins.
    // Fade the remaining signal out before the bounded optical ray ends.
    if long_water_transmission() {return water_medium(color,.68*path);}
    return mix(water_medium(color,.68*path),water_deep(),smoothstep(6.5,WATER_PATH,path));
}

// Follow light after it leaves the liquid. A sloping fall can expose a
// distant opposite bank or a second water surface in the downstream pool.
fn transmitted_outdoors(start:vec3f,path:vec3f,traveled:f32,legacy_limit:f32)->vec3f {
    let bank=trace_water_segment(start,path,select(legacy_limit,view.eye.w,long_water_transmission()),false);
    let sky=water_sky(path,native_view.sun.xyz,native_view.sky.x);
    if bank.material==WATER_LIMIT || bank.material==WATER_CLEAR {return sky;}
    let point=start+path*bank.distance;
    let light=water_incident_light(point);
    if bank.material==7u {
        let normal=bank.normal;
        let through=refract(path,normal,1./1.333);
        var below=water_deep();
        if dot(through,through)>.5 {
            let entry=point-normal*.003;
            let bed=trace_water_segment(entry,through,optical_limit(),true);
            if bed.material>0u && bed.material<WATER_LIMIT {
                let hit=entry+bed.distance*through;
                below=native_water_medium(water_bed_shade(bed,hit,through,traveled+bank.distance+bed.distance,light),bed.distance);
            }
        }
        return water_interface(path,normal,below,water_sky(reflect(path,normal),native_view.sun.xyz,native_view.sky.x),native_view.sun.xyz,native_view.sky.x);
    }
    let direct=native_view.palette[bank.material].rgb*(rolling_light_irradiance(bank.normal,light.x,light.y)+torch_irradiance(point,bank.normal));
    let haze=1.-exp(-bank.distance*.00021);
    return mix(direct,sky,haze);
}

// Measure the slope only between wet control points. All patches sharing
// a corner use the same derivative there, including at a pool or dry bank.
const DRY_HEAD:i32 = -2147483647;
fn wet_head(index:i32) -> i32 {
    let data=lattice_controls[index];
    let bed=(data.x<<8u)>>8u;
    let depth=(data.y<<10u)>>10u;
    return select(DRY_HEAD,bed+depth,(data.y&(1<<30))!=0);
}
fn head_slope(left:i32,mid:i32,right:i32) -> f32 {
    if mid==DRY_HEAD {return 0.;}
    let l=left!=DRY_HEAD;
    let r=right!=DRY_HEAD;
    // A one-sided derivative is meaningful at a hydraulic boundary too.
    let delta=f32(select(mid,left,l)-select(mid,right,r));
    return delta*select(1./128.,1./256.,l&&r);
}
fn channel_corner(w:i32,e:i32,n:i32,s:i32,mid:i32)->vec3f {
    if mid==DRY_HEAD {return vec3f(0.);}
    let gradient=vec2f(head_slope(w,mid,e),head_slope(n,mid,s));
    // A decelerating chute feeds the pool below it. Require opposed wet
    // neighbours so that a dry bank cannot masquerade as a plunge pool.
    let x_curve=select(0.,f32(select(mid,w,w!=DRY_HEAD)-mid)+f32(select(mid,e,e!=DRY_HEAD)-mid),w!=DRY_HEAD && e!=DRY_HEAD);
    let z_curve=select(0.,f32(select(mid,n,n!=DRY_HEAD)-mid)+f32(select(mid,s,s!=DRY_HEAD)-mid),n!=DRY_HEAD && s!=DRY_HEAD);
    return vec3f(gradient,max(0.,(x_curve+z_curve)/128.));
}

fn channel_gradient(cell:vec2i)->vec3f {
    let side=i32(lattice_view.config.x)+1;
    let tile=clamp(cell>>vec2u(7),vec2i(0),vec2i(side-2));
    let i=tile.x+side*tile.y;
    let west=max(0,tile.x-1)-tile.x;
    let east=min(side-1,tile.x+2)-tile.x;
    let north=(max(0,tile.y-1)-tile.y)*side;
    let south=(min(side-1,tile.y+2)-tile.y)*side;
    let a=wet_head(i); let b=wet_head(i+1);
    let c=wet_head(i+side); let d=wet_head(i+side+1);
    let ga=channel_corner(wet_head(i+west),b,wet_head(i+north),c,a);
    let gb=channel_corner(a,wet_head(i+east),wet_head(i+north+1),d,b);
    let gc=channel_corner(wet_head(i+side+west),d,a,wet_head(i+south),c);
    let gd=channel_corner(c,wet_head(i+side+east),b,wet_head(i+south+1),d);
    let uv=(vec2f(cell&vec2i(127))+.5)/128.;
    return mix(mix(ga,gb,uv.x),mix(gc,gd,uv.x),uv.y);
}

// Each lattice returns a continuous sheet of descending foam filaments.
fn chute_noise(point:vec2f,seed:u32)->f32 {
    let base=vec2i(floor(point));
    let f=fract(point);
    let u=f*f*(3.-2.*f);
    let k=vec2i(65535);
    let values=vec4f(f32(flora_hash(base&k,seed)&65535u),
        f32(flora_hash((base+vec2i(1,0))&k,seed)&65535u),
        f32(flora_hash((base+vec2i(0,1))&k,seed)&65535u),
        f32(flora_hash((base+1)&k,seed)&65535u))/65535.;
    return mix(mix(values.x,values.y,u.x),mix(values.z,values.w,u.x),u.y);
}

// HDR scene alpha carries the interface normal to the existing atmosphere pass.
// Finite, normal FP16 patterns round-trip exactly through the color attachment.
var<private> water_reflection_tag:f32;
fn record_water_interface(n:vec3f,transmission:f32) {
    if (native_view.source.w&32u)==0u || n.y<=0. {return;}
    let oct=n.xz/(abs(n.x)+n.y+abs(n.z));
    // Spend most codes around the near-horizontal normals of open water.
    // Flat calm has an exact central code and a gentle ripple spans several.
    let xy=vec2u(round(sign(oct)*sqrt(abs(oct))*31.)+31.);
    let w=u32(round(clamp(transmission,0.,1.)*6.));
    if w!=0u {
        water_reflection_tag=unpack2x16float(0x8400u+xy.x+(xy.y<<6u)+(w<<12u)).x;
    }
}

// Directional derivative of the same parabolic bands used for occupancy.
// Light catches the travelling slopes on top faces. The silhouettes,
// vertical walls, entry points and transmission rays remain voxel exact.
fn ocean_slope(world:vec2i,band:u32,amp:vec4f)->vec2f {
    let dx=lattice_view.ocean_dx[band];
    let dz=lattice_view.ocean_dz[band];
    let p=world.x*dx+world.y*dz+lattice_view.ocean_phase[band];
    let s=vec4f((p&vec4i(65535))-vec4i(32768))*(1./32768.);
    let gradient=amp*(vec4f(1.)-2.*abs(s))*(1./(256.*8192.));
    return vec2f(dot(gradient,vec4f(dx)),dot(gradient,vec4f(dz)));
}

fn native_water_color(ray:vec3f,position:vec3f,center:vec3f,face:vec3f,hit:LatticeHit,cell:vec2i) -> vec3f {
    let channel=channel_gradient(cell);
    let flow=channel.xy;
    let grade=length(flow);
    let sheet=normalize(vec3f(flow.x,1.,flow.y));
    // A falling curtain can be seen from the dry space under its lip.
    // Both sides use the same macroscopic interface for optical angles.
    let backside=face.y<-.5 || (face.y==0. && grade>.14 && dot(ray,sheet)>0.);
    let surface=select(sheet,-sheet,backside);

    let geometric=physical_water_surface();
    let time=native_view.water.z;
    let footprint=rolling_water_footprint(ray,surface,hit.t);
    var wave=vec3f(0.);
    var normal=face;
    let resolved=1.-smoothstep(.24,1.3,footprint);
    if geometric {
        // Let the actual stepped surface catch the light. Average the
        // optical normal only as the pixel footprint spans several faces.
        let optical=normalize(mix(face,surface,smoothstep(.0625,.29,footprint)*.80));
        normal=select(face,optical,dot(ray,optical)<-.001);
    } else {
        wave=native_wave(center);
        let ambient=rolling_water_normal(center,surface,ray,hit.t);
        let ripple=mix(surface,ambient,.56+.27*native_view.sky.x);
        let phase=(center.xz+native_view.water.xy)*(.049087385*128.);
        let current=clamp(flow*8.,vec2f(-1.),vec2f(1.));
        var wavelet:vec2f;
        if wave_packets_enabled() {
            // Cross-stream ripples narrow and trail into the current.
            let p=(center.xz+native_view.water.xy)*.049087385;
            let group=sin(dot(p,vec2f(7.,10.))+.3*time);
            let a=fract(time*.34);
            let b=fract(a+.5);
            let k=vec2f(83.,-57.);
            let j=vec2f(49.,98.);
            let base=vec2f(dot(p,k)+group,dot(p,j)-1.3*group);
            let drift=vec2f(dot(current,k),dot(current,j))*.19;
            let crest=mix(sin(base-drift*a),sin(base-drift*b),abs(2.*a-1.));
            wavelet=(normalize(k)*crest.x+normalize(j)*crest.y)*min(1.,length(current))*.66*resolved;
        } else {
            wavelet=sin(phase-sign(current)*time*3.2)*abs(current)*resolved;
        }
        let perturbed=normalize(ripple+select(1.,-1.,backside)*vec3f(wave.x+.085*wavelet.x,0.,wave.z+.085*wavelet.y));
        normal=select(face,perturbed,dot(ray,perturbed)<-.001);
    }
    let incident_light=water_incident_light(center);
    var below=water_deep();
    let path=refract(ray,normal,1./1.333);
    if dot(path,path)>.5 {
        // Enter the wet side of the exact interface before casting.
        // Move the optical entry laterally with the displaced surface. The
        // visible silhouette and collision stay on the occupied voxel faces.
        let shift=select(vec2f(0.),ray.xz*wave.y/min(-.15,ray.y),face.y>.5);
        let origin=position+vec3f(shift.x,0.,shift.y)-face*.003+path*.001;
        let bed=trace_water_segment(origin,path,optical_limit(),true);
        if bed.material>0u && bed.material<WATER_LIMIT {
            let point=origin+path*bed.distance;
            below=native_water_medium(water_bed_shade(bed,point,path,hit.t+bed.distance,incident_light),bed.distance);
        } else if bed.material==WATER_CLEAR {
            if grade>.14 || backside {
                // Trace both interfaces of a free sheet. A dry opening behind
                // the water transmits outdoor light or the actual nearby bank.
                let exit=origin+path*bed.distance;
                let outward=select(bed.normal,-normal,dot(path,-normal)>.05);
                let through=refract(path,-outward,1.333);
                var incident=water_deep();
                if dot(through,through)>.5 {
                    incident=water_sky(through,native_view.sun.xyz,native_view.sky.x);
                    let start=exit+bed.normal*.003;
                    if long_water_transmission() {
                        incident=transmitted_outdoors(start,through,hit.t+bed.distance,WATER_PATH);
                    } else {
                    let bank=trace_water_segment(start,through,WATER_PATH,false);
                    if bank.material>0u && bank.material<WATER_LIMIT {
                        let rock=start+through*bank.distance;
                        incident=native_view.palette[bank.material].rgb*rolling_light_irradiance(
                            bank.normal,water_incident_light(rock).x,incident_light.y)+torch_irradiance(rock,bank.normal);
                    }
                    }
                }
                below=native_water_medium(incident,bed.distance);
            } else {
                let fallback=bed_pigment(cell,hit.bed);
                below=rolling_bed_transmission(ray,normal,fallback,hit.water_depth,center,hit.t);
            }
        }
    }
    // The transmitted direction is already available. Use both interface
    // angles for the two Fresnel polarizations instead of the grazing fit.
    var light_normal=normal;
    if geometric && face.y>.5 && lattice_view.ocean_grid.z>0 &&
        abs(position.y+lattice_view.eye.y)<=ocean_extent()+.003 {
        let world=cell+lattice_view.origin.xy;
        let amp=vec4f(ocean_amplitude(world));
        let slope=ocean_slope(world,0u,amp)+.25*ocean_slope(world,1u,amp);
        let depth_weight=clamp(hit.water_depth/(3.*ocean_extent()),0.,1.);
        light_normal=normalize(normal-vec3f(slope.x,0.,slope.y)*depth_weight);
    }
    // Tilt reflected light with the pressure wave even while it is
    // smaller than one cell. Geometry and refraction retain the voxel face.
    // Share the address between foam and lighting. The primary patch
    // takes priority everywhere in its interior, so its four neighbours
    // can be read directly. Keep full lookup at seams and in satellites.
    var disturbed=0.;
    let bounds=lattice_view.water_bounds;
    if geometric && all(cell>=bounds.xy) && all(cell<bounds.zw) {
        let loc=wake_location(cell);
        if loc.z>=0 {
            let addr=u32(loc.x+128*loc.y+16384*loc.z);
            disturbed=f32(abs((wake_word(addr)<<27u)>>27u));
            if face.y>.5 {
                let edge=min(loc.xy,127-loc.xy);
                let margin=min(edge.x,edge.y);
                var slope:vec2f;
                if loc.z==0 && margin>0 {
                    slope=.5*vec2f(wake_word_height(wake_word(addr+1u))-wake_word_height(wake_word(addr-1u)),
                                   wake_word_height(wake_word(addr+128u))-wake_word_height(wake_word(addr-128u)));
                } else {
                    let x=vec2i(1,0);
                    let z=vec2i(0,1);
                    slope=.5*vec2f(wake_height(cell+x)-wake_height(cell-x),
                                   wake_height(cell+z)-wake_height(cell-z));
                }
                let weight=smoothstep(0.,10.,f32(margin));
                light_normal=normalize(light_normal-vec3f(slope.x,0.,slope.y)*weight);
            }
        }
    }
    let incident=max(0.,-dot(ray,light_normal));
    let transmitted=max(0.,-dot(path,normal));
    let s=(incident-1.333*transmitted)/max(.001,incident+1.333*transmitted);
    let p=(1.333*incident-transmitted)/max(.001,1.333*incident+transmitted);
    let reflection=select(1.,.5*(s*s+p*p),dot(path,path)>.5);
    let sky=water_sky(reflect(ray,light_normal),native_view.sun.xyz,native_view.sky.x);
    let lit=mix(below,sky,reflection)
        + water_glint(ray,light_normal,native_view.sun.xyz,native_view.sky.x)*min(1.,3.*reflection)*incident_light.x;
    let cascade=smoothstep(.14,.88,grade);
    let pool=smoothstep(.22,1.2,channel.z)*(1.-smoothstep(.16,.62,grade));
    if geometric {
        // Supported water aerates under steep flow. Receiving water lights
        // up where an impact actually displaced its native surface. Use the
        // signed field's magnitude so peaks and troughs both scatter light.
        let core=smoothstep(.08,.55,hit.water_depth);
        let impact=max(pool*smoothstep(.5,3.0,disturbed),smoothstep(.2,2.6,disturbed));
        let air=max(cascade*(.09+.27*core),.46*impact);
        if air<=.001 {record_water_interface(normal,1.);return lit;}
        let light=.49*incident_light.y+.16+.35*incident_light.x*max(dot(normal,native_view.sun.xyz),0.);
        record_water_interface(normal,1.-air);
        return mix(lit,vec3f(.65,.76,.77)*light,air);
    }
    if max(cascade,pool)<=0. {record_water_interface(normal,1.);return lit;}
    // Project streaks into two vertical planes in world space. The
    // downhill direction mixes the two projections without rotating the
    // noise coordinates at a hydraulic control boundary.
    let world=vec3f(lattice_material_cell(position,face))*.0625;
    let falling=(world.y+time*4.6)*1.12;
    let bend=chute_noise(vec2f(world.x+world.z,falling)*.39,0x4894e731u);
    let along_x=chute_noise(vec2f(world.x*2.4+bend,falling),0x381caf12u);
    let along_z=chute_noise(vec2f(world.z*2.4-bend,falling),0x381caf12u);
    let streak=mix(along_x,along_z,flow.x*flow.x/max(.0001,dot(flow,flow)));
    let bubble=mix(.5,streak,resolved);
    let fleck=chute_noise(vec2f((world.x+world.z)*3.2,falling*2.1),0xc46735c1u);
    let froth=smoothstep(.15,.82,bubble*.72+mix(.5,fleck,resolved)*.28);
    var apron=0.;
    if pool>0. {
        // Cross-fade short, downstream advections so neighboring velocities
        // do not stretch a pattern indefinitely as the game clock advances.
        let phase_a=fract(time*.2);
        let phase_b=fract(phase_a+.5);
        let velocity=flow/max(.22,grade)*1.7;
        let a=chute_noise(world.xz*.81-velocity*(phase_a*5.),0x3271d48fu);
        let b=chute_noise(world.xz*.81-velocity*(phase_b*5.),0x3271d48fu);
        let cells=mix(a,b,abs(2.*phase_a-1.));
        apron=pool*(.13+.52*smoothstep(.34,.63,mix(.5,cells,resolved)));
    }
    // Translucent threads alternate with aerated streaks. Strongly aerated
    // cells still scatter nearly all of their incident light.
    let aeration=smoothstep(.27,.85,froth);
    let opacity=max(apron,cascade*(.18+.74*aeration));
    let skylight=.48*incident_light.y+.13+.34*incident_light.x*max(dot(sheet,native_view.sun.xyz),0.);
    let scattered=mix(vec3f(.32,.49,.49),vec3f(.87,.93,.89),froth)*skylight;
    record_water_interface(normal,1.-opacity);
    return mix(lit,scattered,opacity);
}

fn native_underwater(ray:vec3f,scale:f32,far:f32) -> vec4f {
    let limit=min(optical_limit(),far*scale);
    let hit=trace_water_segment(vec3f(0.),ray,limit,true);
    let point=ray*hit.distance;
    var light=water_deep();
    if hit.material>0u && hit.material<WATER_LIMIT {
        light=water_bed_shade(hit,point,ray,hit.distance,water_incident_light(point));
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
                if long_water_transmission() {
                    light=transmitted_outdoors(entry,transmitted,hit.distance,6.);
                } else {
                let shore=trace_water_segment(entry,transmitted,6.,false);
                if shore.material>0u && shore.material<WATER_LIMIT {
                    let land=entry+transmitted*shore.distance;
                    light=water_bed_shade(shore,land,transmitted,hit.distance+shore.distance,water_incident_light(land));
                }
                }
            }
        } else {
            let reflected=reflect(ray,-outward);
            let bounce=point-hit.normal*.002;
            let bed=trace_water_segment(bounce,reflected,max(.01,limit-hit.distance),true);
            if bed.material>0u && bed.material<WATER_LIMIT {
                light=native_water_medium(water_bed_shade(bed,bounce+reflected*bed.distance,reflected,hit.distance+bed.distance,water_incident_light(point)),bed.distance);
            }
        }
    }
    return vec4f(native_water_medium(light,hit.distance),max(NEAR,hit.distance/scale));
}
