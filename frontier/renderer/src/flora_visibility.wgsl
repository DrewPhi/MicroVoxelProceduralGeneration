// Sort conservative plant projections per screen tile and trace the original voxel modules.
const FLORA_BIN_EDGE=32u;
const FLORA_BIN_SMALL=224u;
const FLORA_BIN_LARGE=32u;
const FLORA_BIN_MAX=256u;
const FLORA_BIN_LARGE_COUNT=4096u;
const FLORA_BIN_OVERFLOW=4131u;
const FLORA_BIN_ACCUMULATED=4132u;
const FLORA_BIN_MODE=4133u;
override FLORA_OVERDRAW_GATE:u32=0u;
override FLORA_BIN_MASKS:bool=false;
const FLORA_MASK_BASE=4160u+4096u*FLORA_BIN_MAX;
const FLORA_BIN_BASE=4160u;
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
        let previous=atomicAdd(&flora_bins[FLORA_BIN_ACCUMULATED],work);
        let limit=(view.size.x*view.size.y/16u)*FLORA_OVERDRAW_GATE/100u;
        if previous>=limit || work>=limit-previous {
            atomicStore(&flora_bins[FLORA_BIN_MODE],1u);
        }
    }
}

@compute @workgroup_size(1)
fn flora_bin_choose() {
    if FLORA_OVERDRAW_GATE==0u {atomicStore(&flora_bins[FLORA_BIN_MODE],1u);}
    let choose=atomicLoad(&flora_bins[FLORA_BIN_MODE])!=0u;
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

@compute @workgroup_size(64)
fn flora_bin_scatter(@builtin(global_invocation_id) id:vec3u) {
    if id.x>=atomicLoad(&flora_indirect.instances) {return;}
    let instance=flora_read[id.x];
    let cover=flora_bin_cover(instance);
    let count=(cover.z-cover.x+1u)*(cover.w-cover.y+1u);
    if count>48u {
        let slot=atomicAdd(&flora_bins[FLORA_BIN_LARGE_COUNT],1u);
        if slot<FLORA_BIN_LARGE {
            atomicStore(&flora_bins[FLORA_BIN_LARGE_COUNT+1u+slot],id.x);
        } else {
            atomicStore(&flora_bins[FLORA_BIN_OVERFLOW],1u);
        }
        return;
    }
    let width=flora_bin_dimensions().x;
    for(var y=cover.y;y<=cover.w;y++) {
        for(var x=cover.x;x<=cover.z;x++) {
            let bin=x+y*width;
            let slot=atomicAdd(&flora_bins[bin],1u);
            if slot<FLORA_BIN_SMALL {
                atomicStore(&flora_bins[FLORA_BIN_BASE+bin*FLORA_BIN_MAX+slot],id.x);
            } else {
                atomicStore(&flora_bins[FLORA_BIN_OVERFLOW],1u);
            }
        }
    }
}

var<workgroup> flora_wg_counts:vec2u;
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

@compute @workgroup_size(64)
fn flora_bin_sort(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    let bin=group.x+group.y*flora_bin_dimensions().x;
    if lane==0u {
        flora_wg_counts=vec2u(atomicLoad(&flora_bins[bin]),atomicLoad(&flora_bins[FLORA_BIN_LARGE_COUNT]));
    }
    let counts=workgroupUniformLoad(&flora_wg_counts);
    let small=min(counts.x,FLORA_BIN_SMALL);
    let large=min(counts.y,FLORA_BIN_LARGE);
    let overflow=counts.x>small || counts.y>large;
    let max_count=small+large;
    if max_count==0u {return;}
    let count=1u<<u32(firstLeadingBit(max_count-1u)+1u);
    for (var offset=0u; offset<count; offset+=64u) {
        let slot=lane+offset;
        if slot>=count {continue;}
        var index=FLORA_BIN_INVALID;
        if slot<small {
            index=atomicLoad(&flora_bins[FLORA_BIN_BASE+bin*FLORA_BIN_MAX+slot]);
        } else if slot<max_count {
            let model=atomicLoad(&flora_bins[FLORA_BIN_LARGE_COUNT+1u+slot-small]);
            let cover=flora_bin_cover(flora_read[model]);
            if all(group.xy>=cover.xy) && all(group.xy<=cover.zw) {index=model;}
        }
        flora_wg_ids[slot]=index;
        var key=FLORA_BIN_INVALID;
        if index!=FLORA_BIN_INVALID {key=flora_instance_minimum(flora_read[index]);}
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
                let more=depth>far || (depth==far && id>other);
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
    if lane==0u {atomicStore(&flora_bins[bin],max_count|select(0u,FLORA_CAN_OVERFLOW,overflow));}
    for (var i=lane;i<max_count;i+=64u) {
        let index=flora_wg_ids[i];
        let slot=bin*FLORA_BIN_MAX+i;
        atomicStore(&flora_bins[FLORA_BIN_BASE+slot],index);
        if FLORA_BIN_MASKS && index!=FLORA_BIN_INVALID {
            atomicStore(&flora_bins[FLORA_MASK_BASE+slot],flora_candidate_mask(flora_read[index],group.xy));
        }
    }
}

@compute @workgroup_size(1)
fn flora_bin_fallback_args() {
    let tiled=atomicLoad(&flora_bins[FLORA_BIN_MODE])!=0u;
    let overflow=atomicLoad(&flora_bins[FLORA_BIN_OVERFLOW])!=0u;
    let count=atomicLoad(&flora_indirect.instances);
    // Three draws: ordinary quads, overflow-tile quads, and resolved hits.
    flora_fallback[0]=6u;
    flora_fallback[1]=select(count,0u,tiled);
    flora_fallback[2]=0u;
    flora_fallback[3]=0u;
    flora_fallback[4]=6u;
    flora_fallback[5]=select(0u,count,tiled && overflow);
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

@compute @workgroup_size(8,8)
fn flora_bin_trace(@builtin(global_invocation_id) id:vec3u, @builtin(workgroup_id) group:vec3u) {
    if any(id.xy>=view.size.xy) {return;}
    let pixel=id.y*view.size.x+id.x;
    // Each 8×8 workgroup lies wholly inside a 32×32 instance bin. Using
    // the uniform group ID lets all lanes share the bin address and count.
    let p=group.xy/(FLORA_BIN_EDGE/8u);
    let bin=p.x+p.y*flora_bin_dimensions().x;
    let count=flora_published_bins[bin]&~FLORA_CAN_OVERFLOW;
    var record=FloraTileHit(0u,FLORA_TILE_INSTANCE_MASK,0u);
    let screen=flora_sample_position(vec2f(id.xy)+.5);
    let direction=view.forward.xyz+view.right.xyz*screen.x+view.up.xyz*screen.y;
    let scale=length(direction);
    let ray=direction/scale;
    let far=flora_terrain_limit(id.xy);
    var best=1.;
    for(var i=0u;i<count;i++) {
        let slot=bin*FLORA_BIN_MAX+i;
        let instance=flora_published_bins[FLORA_BIN_BASE+slot];
        if instance==FLORA_BIN_INVALID {break;}
        if FLORA_BIN_MASKS {
            let bit=(group.y&3u)*4u+(group.x&3u);
            if (flora_published_bins[FLORA_MASK_BASE+slot]&(1u<<bit))==0u {continue;}
        }
        let model=flora_read[instance];
        let nearest=f32(flora_instance_minimum(model))*.0625;
        if nearest>far || projected_depth(nearest/scale,view.eye.w)>best {break;}
        if any(screen<unpack2x16snorm(model.lower)) || any(screen>unpack2x16snorm(model.upper)) {continue;}
        let root=vec4i(model.x,model.y,model.z,model.flags);
        let hit=flora_trace(root,vec3f(0.),ray,NEAR*scale,far);
        if hit.t<0. {continue;}
        let depth=projected_depth(hit.t/scale,view.eye.w);
        if depth>best || (depth==best && instance>=(record.instance_and_face&FLORA_TILE_INSTANCE_MASK)) {continue;}
        best=depth;
        let local=vec3u(hit.cell&vec3i(1023));
        let axis=select(select(2u,1u,hit.normal.y!=0.),0u,hit.normal.x!=0.);
        let face=axis*2u+u32(hit.normal[axis]>0.);
        record=FloraTileHit(bitcast<u32>(hit.t),instance|(hit.material<<22u)|(face<<24u),
            local.x|(local.y<<10u)|(local.z<<20u));
    }
    flora_hits[pixel]=record;
}

@fragment
fn flora_scene_tile_result(@builtin(position) position:vec4f)->RollingFragment {
    let xy=vec2u(position.xy);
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
