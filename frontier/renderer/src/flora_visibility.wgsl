// Sort conservative plant projections per screen tile and trace the original voxel modules.
override FLORA_BIN_EDGE:u32=32u;
fn flora_counters()->u32 {
    return select(4096u,select(16384u,32768u,FLORA_BIN_EDGE==8u),FLORA_BIN_EDGE<32u);
}
const FLORA_BIN_SMALL=224u;
const FLORA_BIN_LARGE=32u;
const FLORA_BIN_MAX=256u;
override FLORA_OVERDRAW_GATE:u32=0u;
override FLORA_BIN_MASKS:bool=false;
override FLORA_HIT_BOUND:bool=false;
override FLORA_TILE_ENTRY:bool=false;
override FLORA_TILE_SLABS:bool=false;
const FLORA_UNCUT=1u<<22u;
override FLORA_PROFILE_BINS:bool=false;
override FLORA_SPILL_LOCAL:bool=false;
override FLORA_CLOSEST_CLIP:bool=false;
fn flora_masks()->u32 {return flora_bin_base()+FLORA_REF_CAPACITY;}
// A modulo bitset admits collisions as extra fallback work. One bit is enough
// to certify that a plant fit every bin it touched and needs no second draw.
const FLORA_REF_CAPACITY=4096u*FLORA_BIN_MAX;
override FLORA_POOL_LIMIT:u32=1048576u;
fn flora_offsets()->u32 {return flora_counters()*1u+2112u;}
fn flora_cursors()->u32 {return flora_counters()*2u+2112u;}
fn flora_active_list()->u32 {return flora_counters()*3u+2112u;}
fn flora_bin_base()->u32 {return flora_counters()*4u+2116u;}
override FLORA_POOLED:bool=false;
override FLORA_DEPTH_BANDS:bool=false;
const FLORA_BANDS=48u;

// A bin owns a contiguous list in a shared pool. Ordering by the distance
// to the bounding box lets a first hit stop work across the whole list.
// Band edges schedule original full-resolution voxel queries.
fn flora_band(cells:u32)->u32 {
    if cells<128u {return 0u;}
    let bit=firstLeadingBit(cells);
    return 1u+(bit-7u)*4u+((cells>>(bit-2u))&3u);
}
fn flora_band_near(band:u32)->f32 {
    if band==0u {return 0.;}
    let index=band-1u;
    return .0625*f32((4u+(index&3u))<<(5u+(index>>2u)));
}
fn flora_band_index(bin:u32,band:u32)->u32 {
    return flora_masks()+select(0u,FLORA_REF_CAPACITY,FLORA_BIN_MASKS)+bin*FLORA_BANDS+band;
}
override FLORA_STABLE_HITS:bool=false;
override FLORA_FALLBACK_BITS:bool=false;
fn flora_spilled(instance:u32) {
    atomicStore(&flora_bins[(flora_counters()+35u)],1u);
    if FLORA_FALLBACK_BITS {
        atomicAdd(&flora_bins[flora_counters()+38u],1u);
        atomicOr(&flora_bins[(flora_counters()+64u)+((instance>>5u)&2047u)],1u<<(instance&31u));
    }
}
const FLORA_BIN_INVALID=0xffffffffu;
const FLORA_CAN_OVERFLOW=0x80000000u;
@group(0) @binding(64) var<storage,read_write> flora_bins:array<atomic<u32>>;
@group(0) @binding(65) var<storage,read> flora_published_bins:array<u32>;
struct FloraTileHit { distance:u32, instance_and_face:u32, cell:u32 }
const FLORA_TILE_INSTANCE_MASK=0x3fffffu;
@group(0) @binding(66) var<storage,read_write> flora_hits:array<FloraTileHit>;
@group(0) @binding(67) var<storage,read> flora_published_hits:array<FloraTileHit>;
@group(0) @binding(68) var<storage,read_write> flora_dispatch:array<u32>;
@group(0) @binding(69) var<storage,read_write> flora_fallback:array<u32>;
@group(0) @binding(70) var<storage,read_write> flora_work_profile:array<atomic<u32>>;

fn flora_bin_dimensions()->vec2u {
    return (view.size.xy+FLORA_BIN_EDGE-1u)/FLORA_BIN_EDGE;
}
fn flora_pixel_cover(instance:FloraInstance)->vec4u {
    let a=unpack2x16snorm(instance.lower);
    let b=unpack2x16snorm(instance.upper);
    let size=vec2f(view.size.xy);
    let lo=clamp(floor((vec2f(a.x,-b.y)*.5+.5)*size)-1.,vec2f(0),size-1.);
    let hi=clamp(ceil((vec2f(b.x,-a.y)*.5+.5)*size)+1.,vec2f(0),size-1.);
    return vec4u(vec2u(lo),vec2u(hi));
}

fn flora_bin_cover(instance:FloraInstance)->vec4u {
    return flora_pixel_cover(instance)/FLORA_BIN_EDGE;
}

@compute @workgroup_size(1)
fn flora_bin_dispatch() {
    flora_dispatch[0]=(atomicLoad(&flora_indirect.instances)+63u)/64u;
    flora_dispatch[1]=1u;
    flora_dispatch[2]=1u;
}

var<workgroup> flora_cost:atomic<u32>;

@compute @workgroup_size(64)
fn flora_estimate(@builtin(global_invocation_id) id:vec3u,@builtin(local_invocation_index) lane:u32) {
    if lane==0u {atomicStore(&flora_cost,0u);}
    workgroupBarrier();
    if id.x<atomicLoad(&flora_indirect.instances) {
        let plant=flora_read[id.x];
        let low=unpack2x16snorm(plant.lower);
        let high=unpack2x16snorm(plant.upper);
        let span=max(vec2f(0.),(high-low)*.5*vec2f(view.size.xy));
        let units=u32(ceil(span.x*span.y/16.));
        atomicAdd(&flora_cost,units);
    }
    workgroupBarrier();
    if lane==0u {
        let work=atomicLoad(&flora_cost);
        // The count only chooses an exact execution strategy. Once enough
        // work is observed, preserve that decision even if the sum wraps.
        let previous=atomicAdd(&flora_bins[(flora_counters()+36u)],work);
        let limit=(view.size.x*view.size.y/16u)*FLORA_OVERDRAW_GATE/100u;
        if previous>=limit || work>=limit-previous {
            atomicStore(&flora_bins[(flora_counters()+37u)],1u);
        }
    }
}

@compute @workgroup_size(1)
fn flora_bin_choose() {
    if FLORA_OVERDRAW_GATE==0u {atomicStore(&flora_bins[(flora_counters()+37u)],1u);}
    let choose=atomicLoad(&flora_bins[(flora_counters()+37u)])!=0u;
    flora_dispatch[3]=select(0u,flora_dispatch[0],choose);
    flora_dispatch[4]=1u;
    flora_dispatch[5]=1u;
    let tiles=flora_bin_dimensions();
    flora_dispatch[6]=select(0u,tiles.x,choose);
    flora_dispatch[7]=tiles.y;
    flora_dispatch[8]=1u;
    let vis=(view.size.xy+7u)/8u;
    flora_dispatch[9]=select(0u,vis.x,choose);
    flora_dispatch[10]=vis.y;
    flora_dispatch[11]=1u;
}

// Count first so a forested horizon can borrow the unused space in sky
// tiles. All references still name the original, full-resolution plant.
@compute @workgroup_size(64)
fn flora_pool_count(@builtin(global_invocation_id) id:vec3u) {
    if id.x>=atomicLoad(&flora_indirect.instances) {return;}
    let plant=flora_read[id.x];
    let cover=flora_bin_cover(plant);
    let width=flora_bin_dimensions().x;
    let band=flora_band(flora_instance_minimum(plant));
    for(var y=cover.y;y<=cover.w;y++) {
        for(var x=cover.x;x<=cover.z;x++) {
            let bin=x+y*width;
            atomicAdd(&flora_bins[select(bin,flora_band_index(bin,band),FLORA_DEPTH_BANDS)],1u);
        }
    }
}

@compute @workgroup_size(1)
fn flora_pool_reserve(@builtin(workgroup_id) group:vec3u) {
    let bin=group.x+group.y*flora_bin_dimensions().x;
    var count=atomicLoad(&flora_bins[bin]);
    if FLORA_DEPTH_BANDS {
        for(var band=0u;band<FLORA_BANDS;band++) {
            count+=atomicLoad(&flora_bins[flora_band_index(bin,band)]);
        }
    }
    if count==0u {return;}
    let base=atomicAdd(&flora_bins[(flora_counters()+41u)],count);
    if FLORA_DEPTH_BANDS {
        var cursor=base;
        for(var band=0u;band<FLORA_BANDS;band++) {
            let address=flora_band_index(bin,band);
            let size=atomicLoad(&flora_bins[address]);
            atomicStore(&flora_bins[address],cursor);
            cursor+=size;
        }
        let stored=min(count,FLORA_POOL_LIMIT-min(base,FLORA_POOL_LIMIT));
        atomicStore(&flora_bins[bin],stored|select(0u,FLORA_CAN_OVERFLOW,stored<count));
        if FLORA_PROFILE_BINS {
            atomicAdd(&flora_bins[flora_counters()+39u],count-stored);
            atomicMax(&flora_bins[flora_counters()+40u],count);
        }
    }
    atomicStore(&flora_bins[flora_offsets()+bin],base);
    let active_index=atomicAdd(&flora_bins[(flora_counters()+42u)],1u);
    atomicStore(&flora_bins[flora_active_list()+active_index],bin);
}

@compute @workgroup_size(64)
fn flora_bin_scatter(@builtin(global_invocation_id) id:vec3u) {
    if id.x>=atomicLoad(&flora_indirect.instances) {return;}
    let instance=flora_read[id.x];
    let cover=flora_bin_cover(instance);
    let count=(cover.z-cover.x+1u)*(cover.w-cover.y+1u);
    if !FLORA_POOLED && count>48u {
        let slot=atomicAdd(&flora_bins[flora_counters()],1u);
        if slot<FLORA_BIN_LARGE {
            atomicStore(&flora_bins[flora_counters()+1u+slot],id.x);
            return;
        }
        if !FLORA_SPILL_LOCAL {
            flora_spilled(id.x);
            return;
        }
        // A full shared list can spill into its actual screen bins. Only bins
        // that exhaust their own capacity need the exact fallback draw.
    }
    let width=flora_bin_dimensions().x;
    var spilled=false;
    for(var y=cover.y;y<=cover.w;y++) {
        for(var x=cover.x;x<=cover.z;x++) {
            let bin=x+y*width;
            var address=FLORA_REF_CAPACITY;
            if FLORA_DEPTH_BANDS {
                address=atomicAdd(&flora_bins[flora_band_index(bin,flora_band(flora_instance_minimum(flora_read[id.x])))],1u);
            } else if FLORA_POOLED {
                address=atomicLoad(&flora_bins[flora_offsets()+bin])+atomicAdd(&flora_bins[flora_cursors()+bin],1u);
            } else {
                let slot=atomicAdd(&flora_bins[bin],1u);
                if slot<FLORA_BIN_SMALL {address=bin*FLORA_BIN_MAX+slot;}
            }
            if address<select(FLORA_REF_CAPACITY,FLORA_POOL_LIMIT,FLORA_POOLED) {
                atomicStore(&flora_bins[flora_bin_base()+address],id.x);
            } else {
                spilled=true;
            }
        }
    }
    if spilled {flora_spilled(id.x);}
}

var<workgroup> flora_wg_counts:vec3u;
var<workgroup> flora_wg_ids:array<u32,256>;
var<workgroup> flora_wg_depths:array<u32,256>;
var<workgroup> flora_subtile_roofs:array<f32,16>;

fn flora_candidate_mask(instance:FloraInstance, bin:vec2u)->u32 {
    let cover=flora_pixel_cover(instance)/8u;
    let origin=bin*4u;
    let low=max(cover.xy,origin);
    let high=min(cover.zw,origin+3u);
    let nearest=f32(flora_instance_minimum(instance))*.0625;
    var bits=0u;
    for (var y=low.y;y<=high.y;y++) {
        for (var x=low.x;x<=high.x;x++) {
            let offset=(y-origin.y)*4u+x-origin.x;
            // A depth tile containing water, sky or a fading hit stays open.
            // Retain more lead-in than flora_terrain_limit uses at each pixel.
            if nearest<=flora_subtile_roofs[offset]+.02 {
                bits|=1u<<offset;
            }
        }
    }
    return bits;
}

fn flora_instance_minimum(tree:FloraInstance)->u32 {
    return (u32(tree.flags)>>7u)&0x1ffffu;
}

// Every unnormalized ray in a screen tile is affine in pixel coordinates.
// Bound each direction component over the entire rectangle, then intersect
// those intervals with the true rotated template box. The resulting key is
// a lower bound in camera-forward metres shared by all 1024 pixels.
fn flora_tile_entry(bin:vec2u,instance:FloraInstance)->u32 {
    let pixel=vec2f(bin*FLORA_BIN_EDGE);
    let a=flora_sample_position(pixel);
    let b=flora_sample_position(pixel+vec2f(f32(FLORA_BIN_EDGE)));
    let mid=(a+b)*.5;
    let half=abs(a-b)*.5;
    let direction=view.forward.xyz+mid.x*view.right.xyz+mid.y*view.up.xyz;
    let spread=half.x*abs(view.right.xyz)+half.y*abs(view.up.xyz)+.00002;
    let low=direction-spread;
    let high=direction+spread;
    let flags=u32(instance.flags);
    let bounds=flora_bounds(vec3i(instance.x,instance.y,instance.z),flags&31u,(flags>>5u)&3u);
    let padding=vec3f(.015)+.00002*max(abs(bounds[0]),abs(bounds[1]));
    let lo=bounds[0]-padding;
    let hi=bounds[1]+padding;
    if any((lo>vec3f(0.))&(high<=vec3f(0.))) || any((hi<vec3f(0.))&(low>=vec3f(0.))) {
        return FLORA_BIN_INVALID;
    }
    let before=max(max(lo/max(vec3f(1e-12),high),hi/min(vec3f(-1e-12),low)),vec3f(0.));
    let entry=max(before.x,max(before.y,before.z));
    let after=min(select(vec3f(INF),hi/low,low>vec3f(0.)),select(vec3f(INF),lo/high,high<vec3f(0.)));
    if entry>min(after.x,min(after.y,after.z)) {return FLORA_BIN_INVALID;}
    // Truncating positive IEEE words rounds only toward the camera. This
    // compact key controls traversal order and can never replace a hit.
    return u32(clamp(i32(bitcast<u32>(entry)>>18u)-3584,0,1023));
}

// Test an entire scheduling tile against the occupied native 32-cell
// bands used by flora_trace. Evaluate in the same root-local frame, with
// unnormalized ray directions. A positive scalar absorbs normalization.
// Reject only if every band misses the entire angular interval.
fn flora_tile_occupied(bin:vec2u,root:vec4i,mask:vec3i)->bool {
    let kind=u32(root.w)&31u;
    let lower=flora_vertex_bounds(kind,false);
    let upper=flora_vertex_bounds(kind,true);
    // Exceptions can leave individual cells above a severed trunk.
    let top=select(upper.y,min(upper.y,mask.x),mask.z==0);
    if top<=lower.y {return false;}
    if max(upper.x-lower.x,upper.z-lower.z)<72 && top==upper.y {return true;}
    let rot=(4u-((u32(root.w)>>5u)&3u))&3u;
    let delta=flora_eye_delta(root.xyz);
    let offset=flora_rotate(-delta.xz-.5,rot)+.5;
    let origin=vec3f(offset.x,-delta.y,offset.y);
    let edge=f32(FLORA_BIN_EDGE);
    let center=flora_sample_position((vec2f(bin)+.5)*edge);
    let d=view.forward.xyz+center.x*view.right.xyz+center.y*view.up.xyz;
    let radius=vec2f(edge)/vec2f(view.size.xy);
    let spread=radius.x*abs(view.right.xyz)+radius.y*abs(view.up.xyz)+.00002;
    let mid=flora_rotate(d.xz,rot);
    let half=abs(flora_rotate(spread.xz,rot));
    let low=vec3f(mid.x-half.x,d.y-spread.y,mid.y-half.y);
    let high=vec3f(mid.x+half.x,d.y+spread.y,mid.y+half.y);
    let pos=1./max(high,vec3f(1e-12));
    let neg=1./min(low,vec3f(-1e-12));
    let leave_pos=1./select(vec3f(1.),low,low>vec3f(0.));
    let leave_neg=1./select(vec3f(-1.),high,high<vec3f(0.));
    let pad=.25+.00002*max(abs(origin.x),max(abs(origin.y),abs(origin.z)));
    let base=i32(flora_atlas[kind*16u+1u]);
    let slabs=flora_atlas[kind*16u+7u];
    for(var y=base;y<top;y+=32) {
        let index=slabs+2u*u32((y-base)>>5u);
        let packed=flora_atlas[index];
        if packed==0x7fff7fffu {continue;}
        let a=flora_unpack_xz(packed);
        let b=flora_unpack_xz(flora_atlas[index+1u]);
        let lo=vec3f(a.x,f32(y),a.y)-origin-pad;
        let hi=vec3f(b.x,f32(min(y+32,top)),b.y)-origin+pad;
        if any((lo>vec3f(0.))&(high<=vec3f(0.))) ||
           any((hi<vec3f(0.))&(low>=vec3f(0.))) {continue;}
        let before=max(lo*pos,hi*neg);
        let after=min(select(vec3f(INF),hi*leave_pos,low>vec3f(0.)),
                      select(vec3f(INF),lo*leave_neg,high<vec3f(0.)));
        if max(before.x,max(before.y,before.z))<=min(after.x,min(after.y,after.z)) {return true;}
    }
    return false;
}

@compute @workgroup_size(64)
fn flora_bin_sort(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    let bin=group.x+group.y*flora_bin_dimensions().x;
    if lane==0u {
        flora_wg_counts=vec3u(atomicLoad(&flora_bins[bin]),atomicLoad(&flora_bins[flora_counters()]),
            atomicLoad(&flora_bins[flora_offsets()+bin]));
    }
    let counts=workgroupUniformLoad(&flora_wg_counts);
    let address=select(bin*FLORA_BIN_MAX,min(counts.z,FLORA_REF_CAPACITY),FLORA_POOLED);
    let small=min(counts.x,select(FLORA_BIN_SMALL,FLORA_POOL_LIMIT-min(address,FLORA_POOL_LIMIT),FLORA_POOLED));
    let large=min(counts.y,FLORA_BIN_LARGE);
    let overflow=counts.x>small || (!FLORA_SPILL_LOCAL && counts.y>large);
    let total=small+large;
    if FLORA_PROFILE_BINS && lane==0u {
        atomicAdd(&flora_bins[flora_counters()+39u],counts.x-small);
        atomicMax(&flora_bins[flora_counters()+40u],counts.x);
    }
    if lane==0u {atomicStore(&flora_bins[bin],total|select(0u,FLORA_CAN_OVERFLOW,overflow));}
    if total==0u {return;}
    for(var batch=0u;batch<total;batch+=FLORA_BIN_MAX) {
    let max_count=min(FLORA_BIN_MAX,total-batch);
    let count=1u<<u32(firstLeadingBit(max_count-1u)+1u);
    for (var offset=0u; offset<count; offset+=64u) {
        let slot=lane+offset;
        if slot>=count {continue;}
        var index=FLORA_BIN_INVALID;
        if slot<max_count && batch+slot<small {
            index=atomicLoad(&flora_bins[flora_bin_base()+address+batch+slot]);
        } else if slot<max_count {
            let model=atomicLoad(&flora_bins[flora_counters()+1u+slot-small]);
            let cover=flora_bin_cover(flora_read[model]);
            if all(group.xy>=cover.xy) && all(group.xy<=cover.zw) {index=model;}
        }
        flora_wg_ids[slot]=index;
        var key=FLORA_BIN_INVALID;
        if index!=FLORA_BIN_INVALID {
            let instance=flora_read[index];
            key=flora_instance_minimum(instance);
            if FLORA_TILE_SLABS {
                let root=vec4i(instance.x,instance.y,instance.z,instance.flags);
                let mask=flora_tree_mask(root);
                if !flora_tile_occupied(group.xy,root,mask) {
                    key=FLORA_BIN_INVALID;
                    flora_wg_ids[slot]=FLORA_BIN_INVALID;
                } else if mask.x==2147483647 && mask.z==0 {
                    flora_wg_ids[slot]=index|FLORA_UNCUT;
                }
            }
            if FLORA_TILE_ENTRY {
                key=flora_tile_entry(group.xy,instance);
                if key==FLORA_BIN_INVALID {flora_wg_ids[slot]=FLORA_BIN_INVALID;}
            }
        }
        flora_wg_depths[slot]=key;
    }
    workgroupBarrier();

    for(var length=2u;length<=count;length<<=1u) {
        for(var step=length>>1u;step>0u;step>>=1u) {
            for (var i=lane;i<count;i+=64u) {
                let pair=i^step;
                if pair<=i {continue;}
                let id=flora_wg_ids[i];
                let other=flora_wg_ids[pair];
                let depth=flora_wg_depths[i];
                let far=flora_wg_depths[pair];
                // Cached mask metadata must never change the order of ties.
                let more=depth>far || (depth==far &&
                    (id&FLORA_TILE_INSTANCE_MASK)>(other&FLORA_TILE_INSTANCE_MASK));
                let increasing=(i&length)==0u;
                if more==increasing {
                    flora_wg_ids[i]=other;
                    flora_wg_ids[pair]=id;
                    flora_wg_depths[i]=far;
                    flora_wg_depths[pair]=depth;
                }
            }
            workgroupBarrier();
        }
    }
    if FLORA_BIN_MASKS {
        if lane<16u {
            let tiles=(view.size.xy+7u)/8u;
            let tile=group.xy*4u+vec2u(lane%4u,lane/4u);
            var roof=view.eye.w;
            if all(tile<tiles) {
                roof=bitcast<f32>(flora_depth_tiles[tile.x+tile.y*tiles.x]);
            }
            flora_subtile_roofs[lane]=roof;
        }
        workgroupBarrier();
    }

    for (var i=lane;i<max_count;i+=64u) {
        let index=flora_wg_ids[i];
        let slot=address+batch+i;
        var packed=index;
        if FLORA_TILE_ENTRY && index!=FLORA_BIN_INVALID {
            packed=index|(flora_wg_depths[i]<<22u);
        }
        atomicStore(&flora_bins[flora_bin_base()+slot],packed);
        if FLORA_BIN_MASKS && index!=FLORA_BIN_INVALID {
            atomicStore(&flora_bins[flora_masks()+slot],flora_candidate_mask(flora_read[index],group.xy));
        }
    }
    workgroupBarrier();
    }
}

@compute @workgroup_size(1)
fn flora_bin_fallback_args() {
    let tiled=atomicLoad(&flora_bins[(flora_counters()+37u)])!=0u;
    let overflow=atomicLoad(&flora_bins[(flora_counters()+35u)])!=0u;
    let count=atomicLoad(&flora_indirect.instances);
    if FLORA_POOLED {
        flora_dispatch[9]=FLORA_BIN_EDGE/8u;
        flora_dispatch[10]=FLORA_BIN_EDGE/8u;
        flora_dispatch[11]=atomicLoad(&flora_bins[(flora_counters()+42u)]);
    }
    // Three draws: ordinary quads, overflow-tile quads, and resolved hits.
    flora_fallback[0]=6u;
    flora_fallback[1]=select(count,0u,tiled);
    flora_fallback[2]=0u;
    flora_fallback[3]=0u;
    flora_fallback[4]=6u;
    flora_fallback[5]=select(0u,count,tiled && overflow && !FLORA_POOLED);
    flora_fallback[6]=0u;
    flora_fallback[7]=0u;
    flora_fallback[8]=3u;
    flora_fallback[9]=u32(tiled);
    flora_fallback[10]=0u;
    flora_fallback[11]=0u;
}

fn flora_bin_fallback_pixel(pixel:vec2u)->bool {
    let cell=pixel/FLORA_BIN_EDGE;
    let bin=cell.x+cell.y*flora_bin_dimensions().x;
    return (flora_published_bins[bin]&FLORA_CAN_OVERFLOW)!=0u;
}

// Depth32Float can give canopies 100 m apart the same stored depth at a
// 6 km horizon. For exactly coincident native faces, use world ownership
// (blocking wood first, then canonical site/slot order).
fn flora_precedes(a:FloraInstance,am:u32,b:FloraInstance,bm:u32)->bool {
    if (am==1u)!=(bm==1u) {return am==1u;}
    let sa=lattice_woody_site(vec2i(a.x,a.z));
    let sb=lattice_woody_site(vec2i(b.x,b.z));
    if sa.x!=sb.x {return sa.x<sb.x;}
    if sa.y!=sb.y {return sa.y<sb.y;}
    let root=lattice_woody_position(sa,flora_hash(sa,u32(lattice_view.origin.z)^0x7e013e59u));
    let first=all(root==vec2i(a.x,a.z));
    let other=all(root==vec2i(b.x,b.z));
    if first!=other {return first;}
    if a.x!=b.x {return a.x<b.x;}
    if a.z!=b.z {return a.z<b.z;}
    return (a.flags&127)<(b.flags&127);
}

@compute @workgroup_size(8,8)
fn flora_bin_trace(@builtin(global_invocation_id) invocation:vec3u, @builtin(workgroup_id) group:vec3u) {
    var id=invocation;
    var p=group.xy/(FLORA_BIN_EDGE/8u);
    if FLORA_POOLED {
        let tile=flora_published_bins[flora_active_list()+group.z];
        let width=flora_bin_dimensions().x;
        p=vec2u(tile%width,tile/width);
        id=vec3u(p*FLORA_BIN_EDGE+invocation.xy,0u);
    }
    if any(id.xy>=view.size.xy) {return;}
    let pixel=id.y*view.size.x+id.x;
    // Each 8×8 workgroup lies wholly inside a 32×32 instance bin. Using
    // the uniform group ID lets all lanes share the bin address and count.
    let bin=p.x+p.y*flora_bin_dimensions().x;
    let bin_word=flora_published_bins[bin];
    // A saturated pool still resolves every original candidate. This rare
    // path scans the camera's compact projection list for this tile.
    let full_scan=FLORA_POOLED && (bin_word&FLORA_CAN_OVERFLOW)!=0u;
    var count=bin_word&~FLORA_CAN_OVERFLOW;
    if full_scan {count=atomicLoad(&flora_indirect.instances);}
    let address=select(bin*FLORA_BIN_MAX,flora_published_bins[flora_offsets()+bin],FLORA_POOLED);
    var record=FloraTileHit(0u,FLORA_TILE_INSTANCE_MASK,0u);
    let screen=flora_sample_position(vec2f(id.xy)+.5);
    let direction=view.forward.xyz+view.right.xyz*screen.x+view.up.xyz*screen.y;
    let scale=length(direction);
    let ray=direction/scale;
    let far=flora_terrain_limit(id.xy);
    var best=1.;
    var nearest_hit=INF;
    var stop=far;
    var visits=0u;
    if FLORA_PROFILE_WORK {flora_work_sample=all((id.xy&vec2u(15u))==vec2u(7u));}
    var band=0u;
    var band_end=0u;
    for(var i=0u;i<count;i++) {
        if FLORA_DEPTH_BANDS && !full_scan && i>=band_end {
            while band<FLORA_BANDS && i>=band_end {
                let end=flora_published_bins[flora_band_index(bin,band)];
                band_end=end-address;
                band++;
            }
            if flora_band_near(band-1u)>stop {break;}
        }
        if FLORA_PROFILE_WORK && flora_work_sample {visits++;}
        let slot=address+i;
        var word=i;
        if !full_scan {word=flora_published_bins[flora_bin_base()+slot];}
        if word==FLORA_BIN_INVALID {
            if FLORA_POOLED {i|=255u;continue;}
            break;
        }
        let instance=word&FLORA_TILE_INSTANCE_MASK;
        if FLORA_TILE_ENTRY && !full_scan {
            let key=word>>22u;
            let entry=select(bitcast<f32>((key+3584u)<<18u),0.,key==0u);
            if entry*scale>far || projected_depth(entry,view.eye.w)>best {
                if FLORA_POOLED {i|=255u;continue;}
                break;
            }
        }
        if FLORA_BIN_MASKS && !full_scan {
            let bit=(group.y&3u)*4u+(group.x&3u);
            if (flora_published_bins[flora_masks()+slot]&(1u<<bit))==0u {continue;}
        }
        let model=flora_read[instance];
        let nearest=f32(flora_instance_minimum(model))*.0625;
        // With stable hits, stop already includes the tie margin. The
        // sorted key rounds the nearest box distance down to whole cells.
        if nearest>select(far,stop,FLORA_HIT_BOUND) || projected_depth(nearest/scale,view.eye.w)>best {
            if full_scan || FLORA_TILE_ENTRY || FLORA_DEPTH_BANDS {continue;}
            if FLORA_POOLED {i|=255u;continue;}
            break;
        }
        if any(screen<unpack2x16snorm(model.lower)) || any(screen>unpack2x16snorm(model.upper)) {continue;}
        let root=vec4i(model.x,model.y,model.z,model.flags);
        var tree_mask=vec3i(2147483647,0,0);
        if !FLORA_TILE_SLABS || full_scan || (word&FLORA_UNCUT)==0u {
            tree_mask=flora_tree_mask(root);
        }
        let hit=flora_trace_masked(root,vec3f(0.),ray,NEAR*scale,stop,tree_mask);
        if hit.t<0. {continue;}
        let depth=projected_depth(hit.t/scale,view.eye.w);
        if FLORA_STABLE_HITS {
            if hit.t>nearest_hit {continue;}
            if hit.t==nearest_hit {
                let prior=flora_read[record.instance_and_face&FLORA_TILE_INSTANCE_MASK];
                let material=(record.instance_and_face>>22u)&3u;
                if !flora_precedes(model,hit.material,prior,material) {continue;}
            }
            nearest_hit=hit.t;
            stop=min(far,hit.t+.004);
        } else if depth>best || (depth==best && instance>=(record.instance_and_face&FLORA_TILE_INSTANCE_MASK)) {continue;}
        best=depth;
        if FLORA_CLOSEST_CLIP {
            // Include the whole quantized depth tie interval, since the stable
            // instance ordering can pick a slightly more distant native face.
            let ceiling=min(1.,bitcast<f32>(bitcast<u32>(depth)+8u));
            let f=view.eye.w;
            let furthest=NEAR*f/max(NEAR,f-ceiling*(f-NEAR))*scale;
            stop=min(stop,max(hit.t,furthest)+.01);
        }
        let local=vec3u(hit.cell&vec3i(1023));
        let axis=select(select(2u,1u,hit.normal.y!=0.),0u,hit.normal.x!=0.);
        let face=axis*2u+u32(hit.normal[axis]>0.);
        record=FloraTileHit(bitcast<u32>(hit.t),instance|(hit.material<<22u)|(face<<24u),
            local.x|(local.y<<10u)|(local.z<<20u));
    }
    flora_hits[pixel]=record;
    if FLORA_PROFILE_WORK && flora_work_sample {
        atomicAdd(&flora_work_profile[0],1u);
        atomicAdd(&flora_work_profile[1],visits);
        atomicAdd(&flora_work_profile[2],flora_work.x);
        atomicAdd(&flora_work_profile[3],flora_work.y);
        atomicAdd(&flora_work_profile[4],flora_work.z);
        atomicAdd(&flora_work_profile[5],u32(record.instance_and_face!=FLORA_TILE_INSTANCE_MASK));
        atomicMax(&flora_work_profile[6],flora_work.y);
    }
}

@fragment
fn flora_scene_tile_result(@builtin(position) position:vec4f)->RollingFragment {
    let xy=vec2u(position.xy);
    if FLORA_POOLED {
        let tile=xy/FLORA_BIN_EDGE;
        if flora_published_bins[tile.x+tile.y*flora_bin_dimensions().x]==0u {discard;}
    }
    let data=flora_published_hits[xy.y*view.size.x+xy.x];
    let index=data.instance_and_face&FLORA_TILE_INSTANCE_MASK;
    if index==FLORA_TILE_INSTANCE_MASK {discard;}
    let instance=flora_read[index];
    let cell=vec3i((i32(data.cell)<<22u)>>22u,(i32(data.cell)<<12u)>>22u,(i32(data.cell)<<2u)>>22u);
    let face=data.instance_and_face>>24u;
    let axis=face>>1u;
    var normal=vec3f(0.);
    normal[axis]=select(-1.,1.,(face&1u)!=0u);
    let hx=vec2i(flora_rotate(vec2f(cell.xz),(u32(instance.flags)>>5u)&3u));
    let world=vec3i(instance.x,instance.y,instance.z)+vec3i(hx.x,cell.y,hx.y);
    let root=vec4i(instance.x,instance.y,instance.z,instance.flags);
    let hold=FloraHit(bitcast<f32>(data.distance),(data.instance_and_face>>22u)&3u,normal,cell,world);
    let screen=flora_sample_position(position.xy);
    let direction=view.forward.xyz+view.right.xyz*screen.x+view.up.xyz*screen.y;
    let scale=length(direction);
    return flora_color(root,hold,direction/scale,scale);
}

@fragment
fn flora_scene_tile_fallback(input:FloraVertex)->RollingFragment {
    let pixel=vec2u(input.position.xy);
    if !flora_bin_fallback_pixel(pixel) {discard;}
    let prior=flora_published_hits[pixel.y*view.size.x+pixel.x];
    let instance=prior.instance_and_face&FLORA_TILE_INSTANCE_MASK;
    // These are real hits from the entries that fit. The original instances
    // still resolve every overflow. Use the partial hit to reject exact
    // losers, with the same instance-order tie break as the resolved path.
    return flora_fragment_color(input,bitcast<f32>(prior.distance),instance);
}

@vertex
fn flora_fallback_vertex(@builtin(vertex_index) corner:u32,@builtin(instance_index) instance:u32) -> FloraVertex {
    let bits=flora_published_bins[(flora_counters()+64u)+((instance>>5u)&2047u)];
    if (bits&(1u<<(instance&31u)))==0u {
        return FloraVertex(vec4f(2.,2.,0.,1.),vec4i(0),vec2f(0.),instance);
    }
    return flora_instance_vertex(corner,instance);
}
