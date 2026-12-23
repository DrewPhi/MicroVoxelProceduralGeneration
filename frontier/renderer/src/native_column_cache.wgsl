// Exact local native columns. Refresh wet tiles before tracing so each
// displaced height is computed once. Edits and falls use the general path.
override LOCAL_SPARSE:bool=true;
override LOCAL_STAY:bool=true;
override LOCAL_WET:bool=true;


// Wet slots are republished every frame. A local datum keeps the 11-bit
// signed surface height lossless in high rivers too. Deep ocean columns
// keep their absolute datum so flying over the sea never shrinks its range.
fn local_river_datum()->i32 {
    return max(0,i32(floor(lattice_view.eye.y*16.))-512);
}

fn local_water_head(word:u32,bits:u32)->i32 {
    let shift=32u-bits;
    return ((i32(word)<<shift)>>shift)+select(0,local_river_datum(),bits==11u);
}
@group(0) @binding(50) var<storage,read> local_columns:array<u32>;
@group(0) @binding(51) var<storage,read_write> build_columns:array<u32>;
override LOCAL_SIDE:i32=1024;
override LOCAL_HIERARCHY:bool=false;
const LOCAL_UNKNOWN=2147483647;
var<workgroup> local_roof:atomic<i32>;
var<workgroup> gap_low:atomic<i32>;
var<workgroup> gap_high:atomic<i32>;
// In karst mode the second half of the allocation mirrors the column and
// roof indices. Leaves hold exact cavity intervals. Parents intersect
// guaranteed air intervals, so even a single obstruction closes a skip.
fn gap_encode(r:vec2i)->u32 {
    if r.x>=r.y || r.x< -524288 || r.x>524287 {return 0u;}
    return (u32(r.x)&0xfffffu)|(u32(min(4095,r.y-r.x))<<20u);
}
fn gap_decode(word:u32)->vec2i {
    let low=(i32(word)<<12u)>>12u;
    return vec2i(low,low+i32(word>>20u));
}
fn gap_init() {
    atomicStore(&gap_low,-524288);
    atomicStore(&gap_high,524287);
}
fn gap_reduce(r:vec2i) {
    atomicMax(&gap_low,r.x);
    atomicMin(&gap_high,r.y);
}
fn gap_result()->u32 {
    return gap_encode(vec2i(atomicLoad(&gap_low),atomicLoad(&gap_high)));
}
fn local_origin()->vec2i {return (lattice_view.eye_cell.xy & vec2i(-128))-LOCAL_SIDE/2;}
fn local_index(cell:vec2i)->i32 {let slot=(local_origin()+cell)&vec2i(LOCAL_SIDE-1);return slot.x+LOCAL_SIDE*slot.y;}
fn local_roof_index(block:vec2i)->i32 {let slot=((local_origin()>>vec2u(3))+block)&vec2i(LOCAL_SIDE/8-1);return LOCAL_SIDE*LOCAL_SIDE+slot.x+LOCAL_SIDE/8*slot.y;}

// Toroidal indices match for retained tiles at every hierarchy level.
// The window moves in whole tiles. Never reuse a ray or a previous pixel.
fn local_retained(tile:vec2u)->bool {
    let block=local_origin()+vec2i(tile)*128;
    let previous=lattice_view.eye_cell.zw;
    let changed=lattice_view.dirty_local;
    let t=block>>vec2u(7);
    let k=tile.x+16u*tile.y;
    let wet=(lattice_view.wet_tiles[k>>7u][(k>>5u)&3u] & (1u<<(k&31u)))!=0u;
    let dirty=wet || (all(t>=changed.xy) && all(t<changed.zw));
    return !dirty && all(block>=previous) && all(block<previous+LOCAL_SIDE);
}

@compute @workgroup_size(8,8)
fn local_build(@builtin(global_invocation_id) id:vec3u,@builtin(local_invocation_index) lane:u32,
               @builtin(workgroup_id) group:vec3u) {
    if local_retained(group.xy>>vec2u(4)) {return;}
    if lane==0u {atomicStore(&local_roof,-2147483647); if KARST {gap_init();}}
    workgroupBarrier();
    let cell=vec2i(id.xy);
    let position=local_origin()+cell;
    let tile=position>>vec2u(7);
    let side=i32(lattice_view.config.x);
    var height=LOCAL_UNKNOWN;
    var attrs=0u;
    var water_word=0xffffffffu;
    if all(tile>=vec2i(0)) && all(tile<vec2i(side)) {
        let i=tile.x+(side+1)*tile.y;
        let a=lattice_controls[i];
        let b=lattice_controls[i+1];
        let c=lattice_controls[i+side+1];
        let d=lattice_controls[i+side+2];
        let tags=vec4i(a.y,b.y,c.y,d.y);
        let roof=lattice_roofs[(side*side-1)/3+tile.x+side*tile.y];
        let wet=((tags.x|tags.y|tags.z|tags.w)&(1<<30))!=0;
        let q=position&vec2i(127);
        var edited=(roof&(1<<30))!=0;
        if LOCAL_SPARSE && edited {
            // Keep the original run solver for every explicitly owned column,
            // including empty overrides. Its neighbours still use their exact
            // generated heights, materials and blades.
            let section=lattice_find_edit(tile.x+tile.y*side,1,lattice_edits[0].x);
            edited=section.y==0 || lattice_edit_column(section,q.x+q.y*128).y>0;
        }
        if !edited && (!wet || LOCAL_WET) {
            let world=position+lattice_view.origin.xy;
            let materials=vec4u((tags>>vec4u(22))&vec4i(15));
            let corner=lattice_material_corner(q,world,materials);
            let mat=materials[corner];
            let sample=lattice_detail_node(u32(a.x)>>24u,q,0u);
            let heights=lattice_control_heights(vec4i(a.x,b.x,c.x,d.x));
            let carrier=lattice_interpolate(heights,q);
            height=carrier;
            if a.y<0 {height+=lattice_relief_scale((i32(sample)<<24u)>>24u,lattice_small(lattice_relief_weights(tags),q));}
            let below=u32((tags[corner]>>26u)&15);
            if wet {
                let heads=lattice_heads(tags,heights);
                let head=lattice_interpolate(heads,q);
                if head>carrier {height=min(height,head-1);}
                var depth=0;
                // Flowing water remains a separate native intersection.
                // Match the full solver at open waterfall columns.
                if !lattice_fall_open(lattice_fall_slot(tile,roof),position,head) {
                    depth=water_top(position,height,head,q,heads,tags)-height;
                }
                if depth>0 {
                    // The dry material field doubles as the water tag. Use
                    // the low 19 bits for signed head and positive depth.
                    height+=depth;
                    let pigments=(7u<<19u)|(mat<<23u)|(below<<27u);
                    let relative=height-local_river_datum();
                    if depth<=255 && relative>=-1024 && relative<1024 {
                        water_word=(u32(relative)&2047u)|(u32(depth)<<11u)|pigments;
                    } else if depth<=4095 && height>=-64 && height<64 {
                        // Deep ocean needs more depth bits and little head
                        // range. Bit 31 selects a second lossless layout.
                        water_word=(u32(height)&127u)|(u32(depth)<<7u)|pigments|0x80000000u;
                    } else {height=LOCAL_UNKNOWN;}
                }
            }
            var blade=0u;
            if water_word==0xffffffffu && height!=LOCAL_UNKNOWN && flora_active() && (mat==1u || mat==2u) {
                // Wet controls store water depth in the dry ecology bits.
                let wet_controls=(tags&vec4i(1<<30))!=vec4i(0);
                let ecology=select(tags,vec4i(0),wet_controls);
                let heath=lattice_small((ecology>>vec4u(15))&vec4i(127),q)>=HEATH_COLD;
                if mat==1u || heath {
                    let sheltered=heath || lattice_small(ecology&vec4i(255),q)>=WOODLAND_LITTER;
                    blade=select(sample>>24u,(sample>>16u)&255u,sheltered);
                    let n=blade&15u;
                    if heath {blade=min(4u,(n+1u)>>1u);}
                    else if !sheltered && n>2u &&
                        (!wet || lattice_small(select(vec4i(0),vec4i(255),wet_controls),q)<FLORA_WET_MARGIN) &&
                        flora_community(world,u32(lattice_view.origin.z))<=32 {
                        blade=min(2u,(n+1u)>>2u);
                    }
                }
            }
            height+=i32(blade&15u);
            attrs=mat|(below<<4u)|(blade<<8u);
        }
    }
    // The dry column stores its signed integer top in 19 bits and its
    // exact material and cover bytes in 13. Extreme heights use the
    // general solver just like edits.
    var word=water_word;
    if word==0xffffffffu {
        if height>=-262144 && height<=262143 && (attrs&15u)!=7u {
            word=(bitcast<u32>(height)&0x7ffffu)|(attrs<<19u);
        } else {
            height=LOCAL_UNKNOWN;
        }
    }
    let slot=local_index(cell);
    build_columns[slot]=word;
    if KARST {
        let offset=i32(arrayLength(&build_columns)/2u);
        var r=vec2i(0);
        var air=vec2i(height,524287);
        if height!=LOCAL_UNKNOWN && water_word==0xffffffffu {
            let ground=height-i32((attrs>>8u)&15u);
            r=gallery(position+lattice_view.origin.xy);
            if r.y>r.x && ground>r.x {
                if r.x< -524288 || r.x>524287 || r.y-r.x>4095 {
                    build_columns[slot]=0xffffffffu;
                    height=LOCAL_UNKNOWN;
                    air=vec2i(0);
                } else {
                    air=vec2i(r.x,select(r.y,524287,r.y>=ground));
                }
            }
        }
        build_columns[offset+slot]=gap_encode(r);
        gap_reduce(air);
    }
    atomicMax(&local_roof,height);
    workgroupBarrier();
    if lane==0u {
        let index=local_roof_index(cell>>vec2u(3));
        build_columns[index]=bitcast<u32>(atomicLoad(&local_roof));
        if KARST {build_columns[i32(arrayLength(&build_columns)/2u)+index]=gap_result();}
    }
}

fn local_parent_index(block:vec2i,mip:u32)->i32 {
    let side=LOCAL_SIDE>>mip;
    let slot=((local_origin()>>vec2u(mip))+block)&vec2i(side-1);
    let lower=LOCAL_SIDE*LOCAL_SIDE+(LOCAL_SIDE/8)*(LOCAL_SIDE/8);
    let offset=select(lower,lower+(LOCAL_SIDE/32)*(LOCAL_SIDE/32),mip==7u);
    return offset+slot.x+side*slot.y;
}

@compute @workgroup_size(4,4)
fn local_reduce_roofs(@builtin(global_invocation_id) id:vec3u,
    @builtin(local_invocation_index) lane:u32,@builtin(workgroup_id) group:vec3u) {
    if local_retained(group.xy) {return;}
    // One invocation reduces the exact 8×8 roofs within a 32×32 parent.
    let parent=vec2i(id.xy);
    let first=parent*4;
    var height=-2147483647;
    var gap=vec2i(-524288,524287);
    let offset=i32(arrayLength(&build_columns)/2u);
    for (var y=0i;y<4;y++) {
        for (var x=0i;x<4;x++) {
            let index=local_roof_index(first+vec2i(x,y));
            height=max(height,bitcast<i32>(build_columns[index]));
            if KARST {
                let child=gap_decode(build_columns[offset+index]);
                gap=vec2i(max(gap.x,child.x),min(gap.y,child.y));
            }
        }
    }
    let index=local_parent_index(parent,5u);
    build_columns[index]=bitcast<u32>(height);
    if KARST {build_columns[index+offset]=gap_encode(gap);}
    if lane==0u {atomicStore(&local_roof,-2147483647); if KARST {gap_init();}}
    workgroupBarrier();
    atomicMax(&local_roof,height);
    if KARST {gap_reduce(gap);}
    workgroupBarrier();
    if lane==0u {
        let root=local_parent_index(vec2i(group.xy),7u);
        build_columns[root]=bitcast<u32>(atomicLoad(&local_roof));
        if KARST {build_columns[root+offset]=gap_result();}
    }
}

fn local_trace(dir:vec3f,start:f32,far:f32)->LatticeHit {
    let eye=lattice_view.eye_cell.xy-local_origin();
    let sign=select(vec2i(-1),vec2i(1),dir.xz>=vec2f(0));
    let speed=abs(dir.xz)*16.;
    let ray=LatticeRay(vec2f(sign)*lattice_view.eye_fraction.xy,select(vec2i(LOCAL_SIDE)-eye,eye,sign>vec2i(0)),
        speed,select(1./speed,vec2f(INF),speed==vec2f(0)),sign,LOCAL_SIDE);
    var t=max(.025,start);
    var cell=lattice_cell_at(ray,t);
    var face=0u;
    var mip=3u;
    if LOCAL_HIERARCHY {mip=7u;}
    for(var i=0;i<2*LOCAL_SIDE+2;i++) {
        if any(cell<vec2i(0)) || any(cell>=vec2i(LOCAL_SIDE)) || t>=far {break;}
        let q=lattice_real_cell(ray,cell);
        // Zero means a column step inside the same 8x8 block whose roof
        // we just tested. Always test the exact native column in this case.
        if !LOCAL_STAY || mip!=0u {
            let block_edge=((cell>>vec2u(mip))+1)<<vec2u(mip);
            let block_sides=lattice_crossings(ray,block_edge);
            let end=min(far,min(block_sides.x,block_sides.y));
            var index=local_roof_index(q>>vec2u(3));
            if LOCAL_HIERARCHY && mip>3u {index=local_parent_index(q>>vec2u(mip),mip);}
            let max_y=bitcast<i32>(local_columns[index]);
            let lower=fma(select(t,end,dir.y<0.),dir.y,lattice_view.eye.y);
            var clear=lower>f32(max_y)*.0625+.003;
            if KARST && !clear {
                let gap=vec2f(gap_decode(local_columns[i32(arrayLength(&local_columns)/2u)+index]))*.0625;
                let upper=fma(select(end,t,dir.y<0.),dir.y,lattice_view.eye.y);
                clear=lower>gap.x+.003 && upper<gap.y-.003;
            }
            if clear {
                t=end;
                let next=lattice_advance(ray,block_edge,block_sides,t);
                if LOCAL_HIERARCHY {
                    let changed=u32((next.x^cell.x)|(next.y^cell.y));
                    mip=select(select(3u,5u,changed>=32u),7u,changed>=128u);
                }
                cell=next;
                face=lattice_face_at(ray,block_sides);
                continue;
            }
            if LOCAL_HIERARCHY && mip>3u {
                mip-=2u;
                continue;
            }
        }
        let col=local_columns[local_index(q)];
        if col==0xffffffffu {break;}
        var h=(i32(col)<<13u)>>13u;
        var attrs=col>>19u;
        let sides=lattice_crossings(ray,cell+1);
        let stop=min(far,min(sides.x,sides.y));
        let y=fma(t,dir.y,lattice_view.eye.y);
        var depth=0;
        if LOCAL_WET && (attrs&15u)==7u {
            let deep=(col&0x80000000u)!=0u;
            let bits=select(11u,7u,deep);
            h=local_water_head(col,bits);
            depth=i32((col&0x7ffffu)>>bits);
            attrs=(attrs>>4u)&255u;
        }
        let height=f32(h)*.0625;
        let top=(height-lattice_view.eye.y)/dir.y;
        if stop>t && ((dir.y<0. && top<stop) || (dir.y>=0. && y<height)) {
            let top_hit=dir.y<0. && top>=t;
            let side=select(face,0u,top_hit);
            let blade=attrs>>8u;
            let ground=height-f32(i32(blade&15u)+depth)*.0625;
            var bed=attrs&15u;
            if depth>0 {
                bed=lattice_bed_surface(local_origin()+q+lattice_view.origin.xy,bed,(attrs>>4u)&15u,true);
                if side==0u || y>=ground {
                    return LatticeHit(select(t,top,top_hit),side,7u,bed,select(y,height,side==0u)-ground);
                }
            }
            var mat=bed;
            if blade!=0u && (side==0u || y>=ground) {
                mat=select(5u,6u,(blade&16u)!=0u && (side==0u || y>=height-.0625));
            } else if side!=0u {
                if y<ground-.75 {mat=3u;}
                else if y<ground-.0625 {mat=(attrs>>4u)&15u;}
            }
            let base_hit=LatticeHit(select(t,top,top_hit),side,mat,bed,0.);
            if !KARST || depth>0 {return base_hit;}
            let interval=gap_decode(local_columns[i32(arrayLength(&local_columns)/2u)+local_index(q)]);
            let carved=gallery_interval(interval,ground,t,stop,dir.y,base_hit);
            if carved.t>=0. {return carved;}
        }
        let next=lattice_increment(cell,sides,stop);
        if LOCAL_HIERARCHY {
            let changed=u32((next.x^cell.x)|(next.y^cell.y));
            mip=select(select(3u,5u,changed>=32u),7u,changed>=128u);
        }
        if LOCAL_STAY {
            let same=all((next>>vec2u(3))==(cell>>vec2u(3)));
            mip=select(max(3u,mip),0u,same);
        }
        cell=next;
        face=lattice_face_at(ray,sides);
        t=stop;
    }
    return LatticeHit(-1.,0u,0u,0u,t);
}


// A screen group's rays share a conservative empty prefix. No pixel inherits
// another pixel's hit. Each lane proves a different interval, in camera depth
// metres, from the actual maximum occupied height in the local column cache.
var<workgroup> local_first_unclear: atomic<u32>;

fn local_roof_at(cell: vec2i, level: u32) -> i32 {
    let block = cell >> vec2u(level);
    if level == 3u { return bitcast<i32>(local_columns[local_roof_index(block)]); }
    return bitcast<i32>(local_columns[local_parent_index(block, level)]);
}

fn local_clear_interval(dmin: vec3f, dmax: vec3f, start: f32, end: f32) -> bool {
    let eye = vec2f(lattice_view.eye_cell.xy - local_origin()) + lattice_view.eye_fraction.xy;
    let lo = vec2i(floor(eye + 16. * min(dmin.xz * start, dmin.xz * end) - .0625));
    let hi = vec2i(floor(eye + 16. * max(dmax.xz * start, dmax.xz * end) + .0625));
    if any(lo < vec2i(0)) || any(hi >= vec2i(LOCAL_SIDE)) { return false; }
    let span = max(hi.x - lo.x, hi.y - lo.y);
    if span > 128 { return false; }
    // At this width the swept rectangle covers at most two bins per axis.
    let level = select(select(3u, 5u, span > 8), 7u, span > 32);
    let roof = max(max(local_roof_at(lo, level), local_roof_at(hi, level)),
                   max(local_roof_at(vec2i(lo.x, hi.y), level), local_roof_at(vec2i(hi.x, lo.y), level)));
    let lowest = lattice_view.eye.y + min(start * dmin.y, end * dmin.y);
    return roof != LOCAL_UNKNOWN && lowest > f32(roof) * .0625 + .06;
}

fn local_interval_edge(n: u32) -> f32 {
    return f32(n * (n + 1u)) * .03125;
}

fn local_group_prefix(group: vec2u, lane: u32) -> f32 {
    let size = vec2f(view.size.xy);
    let shape = vec2u(LATTICE_DETAIL_TILE_X, LATTICE_GROUP_THREADS / LATTICE_DETAIL_TILE_X);
    let lo = vec2f(group * shape + lattice_view.visibility_rect.xy);
    let hi = min(lo + vec2f(shape), size);
    let center = lattice_screen_corner((lo + hi) * .5);
    let spread = abs(view.right.xyz) * ((hi.x - lo.x) / size.x)
        + abs(view.up.xyz) * ((hi.y - lo.y) / size.y) + vec3f(.00001);

    if lane == 0u { atomicStore(&local_first_unclear, LATTICE_GROUP_THREADS); }
    workgroupBarrier();
    if !local_clear_interval(center - spread, center + spread, local_interval_edge(lane), local_interval_edge(lane + 1u)) {
        atomicMin(&local_first_unclear, lane);
    }
    workgroupBarrier();
    // Leave a lead-in even at a certified interval boundary. Local DDA still
    // computes the original per-pixel first face, material and hit distance.
    return max(0., local_interval_edge(atomicLoad(&local_first_unclear)) - .05);
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn local_visibility(@builtin(global_invocation_id) invocation:vec3u, @builtin(workgroup_id) group:vec3u,
                    @builtin(local_invocation_index) lane:u32) {
    var near_prefix = NEAR;
    if LOCAL_HIERARCHY && !LATTICE_AIRFRAME {
        near_prefix = max(near_prefix, local_group_prefix(group.xy, lane));
    }
    let id=vec3u(invocation.xy + lattice_view.visibility_rect.xy, invocation.z);
    if any(id.xy>=lattice_view.visibility_rect.zw) {return;}
    let ray=screen_ray(id.xy);
    let scale=length(ray);
    var start=near_prefix;
    var beam=0.;
    if LATTICE_BEAMS && all(view.size.xy<=vec2u(LATTICE_BEAM_MAX_EXTENT)) {
        beam=lattice_prefix(id.xy);
        start=max(start,beam);
    }
    let dir=ray/scale;
    let limit=lattice_trace_limit(id.xy,scale);
    if !LATTICE_AIRFRAME && lattice_wave_reuse(id.xy) {
        let low=lattice_view.visibility_water_min.xyz;
        let high=lattice_view.visibility_water_max.xyz;
        let parallel=abs(dir)<vec3f(1e-10);
        if any(select(vec3<bool>(false),parallel,low>vec3f(0.))) ||
           any(select(vec3<bool>(false),parallel,high<vec3f(0.))) {return;}
        let inverse=1./select(dir,vec3f(1.),parallel);
        let a=low*inverse;
        let b=high*inverse;
        let entry_axis=select(min(a,b),vec3f(-INF),parallel);
        let exit_axis=select(max(a,b),vec3f(INF),parallel);
        let entry=max(max(entry_axis.x,entry_axis.y),entry_axis.z);
        let exit=min(min(exit_axis.x,exit_axis.y),exit_axis.z);
        if entry>exit || exit<NEAR*scale || entry>limit {return;}
        let previous=bitcast<f32>(lattice_write_hits[id.y*view.size.x+id.x].x);
        if previous>=0. && previous<entry {return;}
        // The last exact first hit certifies the unchanged interval before
        // the swept ripple bounds. Keep the regular solver for uncertain rays.
        if previous>=0. || previous== -1. {
            if !LOCAL_WET {
                lattice_store_primary(id.xy,lattice_trace(dir,max(start*scale,entry-.004),limit,LATTICE_SPLIT),limit);
                return;
            }
            start=max(start,(entry-.004)/scale);
        }
    }
    let hit=local_trace(dir,start*scale,limit);
    if hit.t>=0. {
        lattice_store_primary(id.xy,hit,limit);
    } else {
        // Local misses return the first unverified distance. Never bridge
        // a gap from an edited or unsupported near column to the far proof.
        var resume=max(start*scale,hit.water_depth-.004);
        if beam<0. && resume>=LATTICE_TAIL_START*scale+.004 {
            resume=max(resume,-beam*scale-.025);
        }
        lattice_store_primary(id.xy,lattice_trace(dir,resume,limit,LATTICE_SPLIT),limit);
    }
}
