@group(0) @binding(41) var<storage,read> flora_atlas:array<u32>;

struct FloraInstance {
    x:i32,
    y:i32,
    z:i32,
    flags:i32,
    lower:u32,
    upper:u32,
}
struct FloraDraw {
    vertices:u32,
    instances:atomic<u32>,
    first_vertex:u32,
    first_instance:u32,
}
@group(0) @binding(42) var<storage,read_write> flora_write:array<FloraInstance>;
@group(0) @binding(43) var<storage,read> flora_read:array<FloraInstance>;
@group(0) @binding(44) var<storage,read_write> flora_indirect:FloraDraw;
@group(0) @binding(45) var<storage,read> flora_edits:array<vec4i>;

struct FloraShadowView {
    projection:mat4x4f,
    inverse:mat4x4f,
    towards_sun:vec4f,
}
@group(0) @binding(46) var<uniform> flora_shadow:FloraShadowView;

override FLORA_SHADOW:bool = false;
const FLORA_SHADOW_SITE_RADIUS:i32 = 15;

override FLORA_SUBBRICKS: bool = true;
override FLORA_PROFILE_WORK: bool = false;
var<private> flora_work_sample:bool;
var<private> flora_work:vec3u;
override FLORA_EMPTY_BOXES:bool=false;
override FLORA_POINTER_CACHE:u32 = 0u;
override FLORA_MSAA:bool = false;
override FLORA_TERRAIN_DEPTH:bool = false;

fn flora_rotate(p:vec2f,r:u32) -> vec2f {
    switch r&3u {
        case 1u: {return vec2f(-p.y,p.x);}
        case 2u: {return -p;}
        case 3u: {return vec2f(p.y,-p.x);}
        default: {return p;}
    }
}

fn flora_vertex_bounds(kind:u32,upper:bool) -> vec3i {
    let i=16u*kind+select(8u,12u,upper);
    return vec3i(i32(flora_atlas[i]),i32(flora_atlas[i+1u]),i32(flora_atlas[i+2u]));
}

fn flora_eye_delta(root:vec3i) -> vec3f {
    let eye_y=floor(lattice_view.eye.y*16.);
    return vec3f(
        f32(root.x-lattice_view.origin.x-lattice_view.eye_cell.x)-lattice_view.eye_fraction.x,
        f32(root.y-i32(eye_y))-(lattice_view.eye.y*16.-eye_y),
        f32(root.z-lattice_view.origin.y-lattice_view.eye_cell.y)-lattice_view.eye_fraction.y,
    );
}

fn flora_bounds(root:vec3i,kind:u32,rotation:u32) -> mat2x3f {
    let lower=vec3f(flora_vertex_bounds(kind,false));
    let upper=vec3f(flora_vertex_bounds(kind,true));
    let a=flora_rotate(lower.xz-.5,rotation)+.5;
    let b=flora_rotate(upper.xz-.5,rotation)+.5;
    let delta=flora_eye_delta(root);
    let lo=(delta+vec3f(min(a.x,b.x),lower.y,min(a.y,b.y)))*.0625;
    let hi=(delta+vec3f(max(a.x,b.x),upper.y,max(a.y,b.y)))*.0625;
    return mat2x3f(lo,hi);
}

// A box crossing the near plane can cover the entire screen under interval
// projection even when all its occupied voxels are off-screen. Project the
// forward corners and the intersections of its edges with a padded near plane.
fn flora_project_clipped(bounds:mat2x3f)->vec4f {
    let centre=(bounds[0]+bounds[1])*.5;
    let half=(bounds[1]-bounds[0])*.5;
    let right=view.right.xyz/dot(view.right.xyz,view.right.xyz);
    let up=view.up.xyz/dot(view.up.xyz,view.up.xyz);
    let f=view.forward.xyz;
    let eye_space=mat3x3f(
        vec3f(right.x,up.x,f.x),
        vec3f(right.y,up.y,f.y),
        vec3f(right.z,up.z,f.z));
    let center=eye_space*centre;
    let nearest=center.z-dot(abs(f),half);
    let clip=NEAR-.002;
    var low=vec2f(INF);
    var high=vec2f(-INF);
    for(var index=0u;index<8u;index++) {
        let off=select(-half,half,(vec3u(index)&vec3u(1u,2u,4u))!=vec3u(0u));
        let point=center+eye_space*off;
        if point.z>=clip {
            let p=point.xy/point.z;
            low=min(low,p);
            high=max(high,p);
        }
        if nearest<clip {
            for(var axis=0u;axis<3u;axis++) {
                if (index&(1u<<axis))!=0u {continue;}
                let other=point+eye_space[axis]*(2.*half[axis]);
                if (point.z<clip)!=(other.z<clip) {
                    let t=(clip-point.z)/(other.z-point.z);
                    let p=mix(point.xy,other.xy,t)/clip;
                    low=min(low,p);
                    high=max(high,p);
                }
            }
        }
    }
    // Clipping slightly in front of the actual near plane plus a signed
    // precision allowance keeps model faces inside the projected band.
    let guard=vec2f(.5)/vec2f(view.size.xy)+vec2f(.00002*length(abs(centre)+half)/max(clip,nearest));
    return clamp(vec4f(low-guard,high+guard),vec4f(-1.),vec4f(1.));
}

fn flora_project(bounds:mat2x3f) -> vec4f {
    let lo=bounds[0];
    let hi=bounds[1];
    let center=(lo+hi)*.5;
    let half=(hi-lo)*.5;
    let right=view.right.xyz/dot(view.right.xyz,view.right.xyz);
    let up=view.up.xyz/dot(view.up.xyz,view.up.xyz);
    let ahead=dot(center,view.forward.xyz);
    let spread=dot(half,abs(view.forward.xyz));
    let upper_depth=ahead+spread;
    if upper_depth<.025 || length(max(abs(center)-half,vec3f(0.)))>view.eye.w+.001 {
        return vec4f(2.,2.,-2.,-2.);
    }
    let x=dot(center,right);
    let y=dot(center,up);
    let xr=dot(half,abs(right));
    let yr=dot(half,abs(up));
    if abs(x)-xr>upper_depth || abs(y)-yr>upper_depth {return vec4f(2.,2.,-2.,-2.);}
    if ahead-spread<.35 {return flora_project_clipped(bounds);}
    // Interval projection is conservative even when the AABB spans an axis.
    // Its box is evaluated once per site, not per raster corner.
    let z=ahead-spread;
    let xlo=x-xr;
    let ylo=y-yr;
    let xhi=x+xr;
    let yhi=y+yr;
    let lo_ndc=vec2f(xlo/select(z,upper_depth,xlo>0.),ylo/select(z,upper_depth,ylo>0.));
    let hi_ndc=vec2f(xhi/select(z,upper_depth,xhi<0.),yhi/select(z,upper_depth,yhi<0.));
    // Leave an eighth of a pixel for subpixel raster rounding.
    let pad=vec2f(.25)/vec2f(view.size.xy);
    return clamp(vec4f(lo_ndc-pad,hi_ndc+pad),vec4f(-1.),vec4f(1.));
}

fn flora_shadow_rect(bounds:mat2x3f) -> vec4f {
    let center=(bounds[0]+bounds[1])*.5;
    let extent=(bounds[1]-bounds[0])*.5;
    let transform=flora_shadow.projection;
    let p=(transform*vec4f(center,1.)).xyz;
    let half=abs(transform[0].xyz)*extent.x+abs(transform[1].xyz)*extent.y
        +abs(transform[2].xyz)*extent.z;
    if p.z-half.z>=1. || p.z+half.z<=0. {return vec4f(2.,2.,-2.,-2.);}
    return clamp(vec4f(p.xy-half.xy,p.xy+half.xy),vec4f(-1.),vec4f(1.));
}

// Farthest opaque terrain hit in each 8x8 screen tile from this exact frame.
// A sky, water, or fading pixel leaves its tile open to vegetation behind it.
@group(0) @binding(52) var<storage,read_write> flora_build_depth:array<u32>;
@group(0) @binding(53) var<storage,read> flora_depth_tiles:array<u32>;
var<workgroup> flora_group_far:atomic<u32>;
override FLORA_TILE_CULL:bool=false;
override FLORA_SITE_PADDING:f32=0.;
override FLORA_CACHE:bool=false;
override FLORA_SITE_CLIP:bool=false;
override FLORA_SITE_EMPTY:bool=false;
@group(0) @binding(56) var<storage,read_write> flora_site_cache:array<vec2u>;


@compute @workgroup_size(8,8)
fn flora_reduce_depth(@builtin(global_invocation_id) id:vec3u,
                     @builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    if all(id.xy<view.size.xy) {
        let hit=lattice_read_hits[id.y*view.size.x+id.x];
        let t=bitcast<f32>(hit.x);
        let opaque=flora_ground_blocks(t,(hit.y>>4u)&15u,view.eye.w);
        atomicMax(&flora_group_far,select(bitcast<u32>(select(view.eye.w,t,opaque)),hit.y,t== -4.));
    }
    workgroupBarrier();
    if lane==0u {flora_build_depth[group.y*((view.size.x+7u)/8u)+group.x]=atomicLoad(&flora_group_far);}
}

override FLORA_DEPTH_PARENTS:bool=false;
override FLORA_DEPTH_TILE_CAPACITY:u32=65536u;
var<workgroup> flora_large_roof:atomic<u32>;

@compute @workgroup_size(4,4)
fn flora_reduce_parents(@builtin(global_invocation_id) id:vec3u,
    @builtin(local_invocation_index) lane:u32, @builtin(workgroup_id) group:vec3u) {
    let leaves=(view.size.xy+7u)/8u;
    let parents=(leaves+3u)/4u;
    let roots=(parents+3u)/4u;
    let parent_offset=leaves.x*leaves.y;
    let root_offset=parent_offset+parents.x*parents.y;
    if lane==0u {atomicStore(&flora_large_roof,0u);}
    workgroupBarrier();
    if all(id.xy<parents) {
        var roof=0u;
        for(var y=0u;y<4u;y++) {
            for(var x=0u;x<4u;x++) {
                let leaf=min(id.xy*4u+vec2u(x,y),leaves-1u);
                roof=max(roof,flora_build_depth[leaf.y*leaves.x+leaf.x]);
            }
        }
        flora_build_depth[parent_offset+id.y*parents.x+id.x]=roof;
        atomicMax(&flora_large_roof,roof);
    }
    workgroupBarrier();
    if lane==0u {
        flora_build_depth[root_offset+group.y*roots.x+group.x]=atomicLoad(&flora_large_roof);
    }
}

// The foliage tile and hit storage retain their fixed screen capacity.
fn flora_depth_fits() -> bool {
    return view.size.x*view.size.y<=2097152u;
}

fn flora_hidden(rect:vec4f,nearest:f32)->bool {
    let tiles=(view.size.xy+7u)/8u;
    if !flora_depth_fits() || tiles.x*tiles.y>FLORA_DEPTH_TILE_CAPACITY {return false;}
    // Include raster rounding and the padding applied to the packed rectangle.
    let size=vec2f(view.size.xy);
    var lo=vec2u(clamp(floor((vec2f(rect.x,-rect.w)*.5+.5)*size)-1.,vec2f(0),size-1.))/8u;
    var hi=vec2u(clamp(ceil((vec2f(rect.z,-rect.y)*.5+.5)*size)+1.,vec2f(0),size-1.))/8u;
    var width=tiles.x;
    var offset=0u;
    // Coarser tiles use the maximum across every underlying pixel. A leaf
    // left open by sky, water, or fading terrain also leaves its parents open.
    if FLORA_DEPTH_PARENTS && any(hi-lo>vec2u(1)) {
        let parent=(tiles+3u)/4u;
        lo=lo/4u;
        hi=hi/4u;
        width=parent.x;
        offset=tiles.x*tiles.y;
        if any(hi-lo>vec2u(1)) {
            offset+=parent.x*parent.y;
            width=(parent.x+3u)/4u;
            lo=lo/4u;
            hi=hi/4u;
        }
    }
    if any(hi-lo>vec2u(1)) {return false;}
    let top=offset+lo.y*width;
    let bottom=offset+hi.y*width;
    let upper=max(max(flora_depth_tiles[top+lo.x],flora_depth_tiles[top+hi.x]),
                  max(flora_depth_tiles[bottom+lo.x],flora_depth_tiles[bottom+hi.x]));
    return nearest>bitcast<f32>(upper)+.02;
}

fn flora_emit(xz:vec2i,height:i32,kind:u32,rotation:u32) {
    let root=vec3i(xz.x,height,xz.y);
    let bounds=flora_bounds(root,kind,rotation);
    var rect:vec4f;
    if FLORA_SHADOW {rect=flora_shadow_rect(bounds);}
    else {rect=flora_project(bounds);}
    if any(rect.xy>=rect.zw) {return;}
    let nearest=length(max(max(bounds[0],-bounds[1]),vec3f(0)));
    if !FLORA_SHADOW && FLORA_TILE_CULL && flora_hidden(rect,nearest) {return;}
    let min_cells=u32(max(0.,nearest-.02)*16.);
    let index=atomicAdd(&flora_indirect.instances,1u);
    // Expand before quantization so the compact projection cannot crop a ray.
    let pad=vec2f(1./32767.);
    flora_write[index]=FloraInstance(root.x,root.y,root.z,i32(kind|(rotation<<5u)|(min_cells<<7u)),
        pack2x16snorm(rect.xy-pad),pack2x16snorm(rect.zw+pad));
}

fn flora_field_kind(h:vec4i,key:u32,community_value:i32)->u32 {
    let ground=h.y;
    let cold=(h.w>>7u)&127;
    let arid=h.w&127;
    let wet_margin=(h.w>>14u)>=FLORA_WET_MARGIN;
    let roll=(key>>17u)&15u;
    let alternate=((key>>24u)&1u)!=0u;
    if (ground==1 || ground==2) && cold>=HEATH_COLD {
        if wet_margin {
            if roll<=9u {return select(20u,25u,alternate);}
            if roll<=13u {return 17u;}
            return select(16u,24u,alternate);
        }
        if community_value>9+(cold-HEATH_COLD)/3 {
            if roll<=10u {return select(16u,24u,alternate);}
            if roll<=13u {return 17u;}
            return select(18u,26u,alternate);
        }
        if roll<4u {return select(18u,26u,alternate);}
        return select(0u,17u,roll<7u);
    }
    if (ground==1 || ground==2) && h.z>=158 && cold<46 && arid<40
        && i32((key>>8u)&255u)<clamp(2*(h.z-158)+2*community_value,0,218) {
        if wet_margin {return select(9u,10u,alternate);}
        if cold>=28 {return select(2u,3u,alternate);}
        return select(29u,31u,alternate);
    }
    if (ground==1 || ground==2) && h.z>108 {
        if community_value< -16 {
            if roll<=2u && wet_margin {return 21u;}
            if roll<=3u {return 14u;}
            if roll<=5u && h.z>=WOODLAND_LITTER {return 15u;}
            return select(0u,18u,roll==6u);
        }
        if roll<=3u {return select(14u,21u,h.z<178 || wet_margin);}
        if roll<=6u {return select(28u,11u,h.z<178 || community_value>=24);}
        if roll<=10u {return 14u;}
        if roll<=12u && h.z>=WOODLAND_LITTER {return 15u;}
        if roll>=14u && h.z>=180 && cold<28 && arid<38 && community_value>6 {return select(29u,31u,alternate);}
        return select(0u,18u,roll==13u);
    }
    if ground==1 {
        if SCALE_CUE_FLORA && roll<5u && community_value>18 {return select(18u,26u,alternate);}
        if roll<3u {return select(18u,22u,community_value<=13 || (SCALE_CUE_FLORA && roll!=0u));}
        return select(0u,22u,roll<14u && (community_value>8 || wet_margin));
    }
    if ground==3 && roll<11u {
        return select(select(18u,26u,alternate),select(19u,27u,alternate),arid>=30);
    }
    if ground==8 && arid>=30 && roll==0u && community_value>17 {return 23u;}
    if ground==2 && arid>=30 && (wet_margin || community_value>5) && roll<9u {
        return select(23u,select(19u,27u,alternate),roll<5u);
    }
    return 0u;
}

fn flora_log_supported(xz:vec2i,height:i32,rotation:u32)->bool {
    let delta=select(vec2i(35,0),vec2i(0,35),(rotation&1u)!=0u);
    let a=lattice_woody_root(xz-delta);
    let b=lattice_woody_root(xz+delta);
    return a.y!=0 && b.y!=0 && max(abs(a.x-height),abs(b.x-height))<=9;
}

// This immutable bit is set only where a natural cave removed the native
// substrate. A subsequent mining cut uses the separate component masks.
fn flora_has_ground(xz:vec2i)->bool {
    let rel=xz-lattice_view.origin.xy;
    let tile=rel>>vec2u(7u);
    let side=i32(lattice_view.config.x);
    if any(tile<vec2i(0)) || any(tile>=vec2i(side)) {return false;}
    let key=tile.y*side+tile.x;
    if (lattice_roofs[(side*side-1)/3+key]&(1i<<30u))==0 {return true;}
    let section=lattice_find_edit(key,1,lattice_edits[0].x);
    let local=rel&vec2i(127);
    return lattice_edit_column(section,local.x+128*local.y).w>=0;
}

// World-space root generation is independent of the camera and light.
fn flora_site_plan(site:vec2i,seed:u32,hash:u32,root:vec2i,key:u32,xz:vec2i)->vec4i {
    var result=vec4i(0,-1,0,-1);
    if lattice_woody_candidate(site,hash,seed) {
        let h=lattice_woody_root(root);
        if lattice_woodland_soil(h) && (flora_hash(root,seed^0x3226a851u)&255u)<u32(h.z) {
            let kind=lattice_woodland_kind((hash>>16u)&15u,h);
            let rotation=(hash>>20u)&3u;
            if (kind!=15u || flora_log_supported(root,h.x,rotation)) && flora_has_ground(root) {
                result=vec4i(h.x-select(0,4,lattice_mature_tree(kind)),i32(kind|(rotation<<5u)),0,-1);
            }
        }
    }

    let h=lattice_woody_root(xz);
    if h.y==0 {return result;}
    let kind=flora_field_kind(h,key,flora_community(xz,seed));
    if kind==0u || !flora_has_ground(xz) {return result;}
    let rock=kind==18u || kind==19u || kind==26u || kind==27u;
    if rock {
        let sides=array<vec2i,4>(vec2i(-11,0),vec2i(11,0),vec2i(0,-11),vec2i(0,11));
        for(var i=0u;i<4u;i+=1u) {
            let edge=lattice_woody_root(xz+sides[i]);
            if edge.y==0 || abs(edge.x-h.x)>8 {return result;}
        }
    }
    let rotation=(key>>21u)&3u;
    if kind==15u && !flora_log_supported(xz,h.x,rotation) {return result;}
    let embed=select(select(select(0,2,kind==22u),4,lattice_mature_tree(kind)),6,rock);
    return vec4i(result.xy,h.x-embed,i32(kind|(rotation<<5u)));
}

fn flora_pack_root(height:i32,attributes:i32)->u32 {
    return select(0xff000000u,(u32(height)&0xffffffu)|(u32(attributes)<<24u),attributes>=0);
}

fn flora_unpack_roots(words:vec2u)->vec4i {
    return vec4i((i32(words.x)<<8)>>8,select(i32(words.x>>24),-1,(words.x>>24)==255u),
        (i32(words.y)<<8)>>8,select(i32(words.y>>24),-1,(words.y>>24)==255u));
}

fn flora_site_address(site:vec2i)->i32 {
    let origin=lattice_woody_site(lattice_view.origin.xy);
    let width=i32((128u*lattice_view.config.x+191u)/192u+1u);
    let cell=site-origin;
    return select(-1,cell.x+width*cell.y,all(cell>=vec2i(0)) && all(cell<vec2i(width)));
}

fn flora_plan_cached(address:i32,site:vec2i,seed:u32,hash:u32,root:vec2i,key:u32,xz:vec2i)->vec4i {
    if FLORA_CACHE && address>=0 {
        let words=flora_site_cache[address];
        if any(words!=vec2u(0)) {return flora_unpack_roots(words);}
        let plan=flora_site_plan(site,seed,hash,root,key,xz);
        if all(plan.xz>=vec2i(-8388608)) && all(plan.xz<=vec2i(8388607)) {
            flora_site_cache[address]=vec2u(flora_pack_root(plan.x,plan.y),flora_pack_root(plan.z,plan.w));
        }
        return plan;
    }
    return flora_site_plan(site,seed,hash,root,key,xz);
}

@compute @workgroup_size(8,8)
fn flora_place(@builtin(global_invocation_id) id:vec3u,@builtin(num_workgroups) groups:vec3u) {
    if lattice_view.config.z==0u {return;}
    let radius=select(i32(ceil((view.eye.w+FLORA_SITE_PADDING)/12.))+1,FLORA_SHADOW_SITE_RADIUS,FLORA_SHADOW);
    var relative=vec2i(id.xy)-radius;
    if FLORA_SITE_CLIP && !FLORA_SHADOW {
        let full=u32(2*radius+8)/8u;
        let a=lattice_view.plant_planes.xy;
        let b=lattice_view.plant_planes.zw;
        let direction=a*abs(b.yx)+b*abs(a.yx);
        let pad=i32(ceil(8.*FLORA_SITE_PADDING/12.))+2;
        relative=select(relative,vec2i(id.xy)-pad,(groups.xy<vec2u(full)) & (direction>vec2f(0)));
    }
    if any(relative>vec2i(radius)) {return;}
    let eye=lattice_view.origin.xy+lattice_view.eye_cell.xy;
    let center=lattice_woody_site(eye);
    let site=center+relative;
    let offset=vec2f(site*192+96-eye)*.0625;
    if !FLORA_SHADOW && dot(offset,offset)>(view.eye.w+FLORA_SITE_PADDING)*(view.eye.w+FLORA_SITE_PADDING) {return;}
    // Include site jitter, the largest rotated model corner, and the fractional eye cell.
    if !FLORA_SHADOW && min(dot(offset,lattice_view.plant_planes.xy),dot(offset,lattice_view.plant_planes.zw)) < -FLORA_SITE_PADDING {return;}
    let address=flora_site_address(site);
    if FLORA_SITE_EMPTY && FLORA_CACHE && address>=0 {
        if all(flora_site_cache[address]==vec2u(0xff000000u)) {return;}
    }
    let seed=u32(lattice_view.origin.z);
    let hash=flora_hash(site,seed^0x7e013e59u);
    let root=lattice_woody_position(site,hash);
    let key=flora_hash(site,seed^0xa32e09bfu);
    let xz=site*192+vec2i(26)+vec2i(i32(((key&255u)*140u)>>8u),
        i32((((key>>8u)&255u)*140u)>>8u));
    let plan=flora_plan_cached(address,site,seed,hash,root,key,xz);
    if plan.y>=0 {flora_emit(root,plan.x,u32(plan.y)&31u,u32(plan.y)>>5u);}
    if plan.w>=0 {flora_emit(xz,plan.z,u32(plan.w)&31u,u32(plan.w)>>5u);}
}

struct FloraVertex {
    @builtin(position) position:vec4f,
    @location(0) @interpolate(flat) root:vec4i,
    @location(1) @interpolate(linear,sample) screen:vec2f,
    @location(2) @interpolate(flat) instance_index:u32,
}

@vertex
fn flora_vertex(@builtin(vertex_index) index:u32,@builtin(instance_index) instance:u32) -> FloraVertex {
    return flora_instance_vertex(index,instance);
}

fn flora_instance_vertex(index:u32,instance:u32) -> FloraVertex {
    let tree=flora_read[instance];
    let corner=array<vec2<bool>,6>(
        vec2<bool>(false,false),vec2<bool>(true,false),vec2<bool>(false,true),
        vec2<bool>(false,true),vec2<bool>(true,false),vec2<bool>(true,true)
    )[index];
    let p=select(unpack2x16snorm(tree.lower),unpack2x16snorm(tree.upper),corner);
    return FloraVertex(vec4f(p,0.,1.),vec4i(tree.x,tree.y,tree.z,tree.flags),p,instance);
}

fn flora_address(p:vec3u,dims:vec3u) -> u32 {
    return p.x+dims.x*(p.z+dims.z*p.y);
}

fn flora_before(a:vec3i,b:vec3i) -> bool {
    return a.x<b.x || (a.x==b.x && (a.y<b.y || (a.y==b.y && a.z<b.z)));
}

fn flora_run_at(p:vec3i,start:i32,count:i32) -> bool {
    var lo=start;
    var hi=lo+count;
    while lo<hi {
        let mid=(lo+hi)>>1u;
        let run=flora_edits[mid];
        if flora_before(run.xyw,p) {lo=mid+1;}
        else if flora_before(p,run.xyz) {hi=mid;}
        else {return true;}
    }
    return false;
}

fn flora_edit_at(p:vec3i) -> bool {
    let header=flora_edits[0];
    if header.w==0 || any(p<header.xyz) || any(p>flora_edits[1].xyz) {return false;}
    if header.w<0 {return flora_run_at(p,2,-1-header.w);}
    let dir=flora_edits[2].x;
    var lo=0i;
    var hi=header.w;
    while lo<hi {
        let mid=(lo+hi)>>1u;
        if flora_before(flora_edits[dir+2*mid].xyz,p) {lo=mid+1;} else {hi=mid;}
    }
    if lo==header.w {return false;}
    let leaf=flora_edits[dir+2*lo];
    let first=flora_edits[dir+2*lo+1];
    if flora_before(p,first.xyz) {return false;}
    return flora_run_at(p,leaf.w,first.w);
}

// Return (cut height, exception word offset, exception count). Root lookup is
// shared by every occupied cell visited by this ray and every render path.
fn flora_tree_mask(root:vec4i) -> vec3i {
    var hi=flora_edits[1].w;
    if hi==0 {return vec3i(2147483647,0,0);}
    let count=flora_edits[0].w;
    let table=select(flora_edits[2].y,1-count,count<0);
    var lo=0;
    let key=vec4i(root.xyz,root.w&127);
    while lo<hi {
        let mid=(lo+hi)>>1u;
        let q=flora_edits[table+2*mid];
        if all(q==key) {
            let mask=flora_edits[table+2*mid+1].xyz;
            return vec3i(mask.x,table+mask.y,mask.z);
        }
        if q.x<key.x || (q.x==key.x && (q.y<key.y || (q.y==key.y && (q.z<key.z ||
            (q.z==key.z && q.w<key.w))))) {lo=mid+1;} else {hi=mid;}
    }
    return vec3i(2147483647,0,0);
}
fn flora_detached(mask:vec3i,cell:vec3i) -> bool {
    let above=cell.y>=mask.x;
    if mask.z==0 {return above;}
    let packed=cell+512;
    let key=(packed.x<<20u)|(packed.y<<10u)|packed.z;
    var lo=0;
    var hi=mask.z;
    while lo<hi {
        let mid=(lo+hi)>>1u;
        let q=flora_edits[mask.y+mid/4][u32(mid)&3u];
        if q==key {return !above;}
        if q<key {lo=mid+1;} else {hi=mid;}
    }
    return above;
}

fn flora_enter_cell(origin:vec3f,dir:vec3f,inv:vec3f,t:f32) -> vec3i {
    let guess=floor(fma(dir,vec3f(t),origin));
    let a=(guess-origin)*inv;
    let b=(guess+1.-origin)*inv;
    let inc=select(b>vec3f(t),b<=vec3f(t),dir>vec3f(0.)) & (dir!=vec3f(0.));
    let dec=select(a<=vec3f(t),a>vec3f(t),dir>vec3f(0.)) & (dir!=vec3f(0.));
    return vec3i(guess)+vec3i(inc)-vec3i(dec);
}

struct FloraHit {
    t:f32,
    material:u32,
    normal:vec3f,
    cell:vec3i,
    world:vec3i,
}

fn flora_unpack_xz(value:u32)->vec2f {
    return vec2f(vec2i((i32(value)<<16u)>>16u,i32(value)>>16u));
}

// Fine rays still visit the original occupancy hierarchy. For shallow rays,
// the occupied envelope of each 32-cell height band rules out empty space
// beneath a wide canopy and around the base of its trunk.
fn flora_clip_slabs(pointer:u32,base:i32,top:i32,origin:vec3f,dir:vec3f,inv:vec3f,stationary:vec3<bool>,start:f32,stop:f32)->vec2f {
    let ay=fma(start,dir.y,origin.y)-f32(base);
    let by=fma(stop,dir.y,origin.y)-f32(base);
    let maximum=(top-base-1)>>5u;
    let first=clamp(i32(floor((min(ay,by)-.08)/32.)),0,maximum);
    let last=clamp(i32(floor((max(ay,by)+.08)/32.)),0,maximum);
    if last-first>3 {return vec2f(start,stop);}
    var nearest=INF;
    var farthest=-INF;
    for(var slab=first;slab<=last;slab++) {
        let index=pointer+u32(slab)*2u;
        let packed=flora_atlas[index];
        if packed==0x7fff7fffu {continue;}
        let a=flora_unpack_xz(packed);
        let b=flora_unpack_xz(flora_atlas[index+1u]);
        let y=base+32*slab;
        // Pad both the slab selection and its bound for far-ray rounding.
        let lo=vec3f(a.x,f32(y),a.y)-.08;
        let hi=vec3f(b.x,f32(y+32),b.y)+.08;
        if any(stationary & ((origin<lo)|(origin>hi))) {continue;}
        let u=(lo-origin)*inv;
        let v=(hi-origin)*inv;
        let enter=select(min(u,v),vec3f(-INF),stationary);
        let exit=select(max(u,v),vec3f(INF),stationary);
        let near=max(start,max(enter.x,max(enter.y,enter.z)));
        let far=min(stop,min(exit.x,min(exit.y,exit.z)));
        if near<far {
            nearest=min(nearest,near);
            farthest=max(farthest,far);
        }
    }
    return vec2f(nearest,farthest);
}

fn flora_trace(root:vec4i,view_origin:vec3f,ray:vec3f,near:f32,far:f32) -> FloraHit {
    return flora_trace_masked(root,view_origin,ray,near,far,flora_tree_mask(root));
}

fn flora_trace_masked(root:vec4i,view_origin:vec3f,ray:vec3f,near:f32,far:f32,tree_mask:vec3i) -> FloraHit {
    if FLORA_PROFILE_WORK && flora_work_sample {flora_work.x++;}
    let kind=u32(root.w)&31u;
    let rot=(u32(root.w)>>5u)&3u;
    let local_rotation=(4u-rot)&3u;
    let delta=flora_eye_delta(root.xyz)-view_origin*16.;
    let offset=flora_rotate(-delta.xz-.5,local_rotation)+.5;
    let origin=vec3f(offset.x,-delta.y,offset.y);
    let horizontal=flora_rotate(ray.xz,local_rotation);
    let dir=vec3f(horizontal.x,ray.y,horizontal.y)*16.;
    let stationary=dir==vec3f(0.);
    let inv=1./select(dir,vec3f(1.),stationary);
    let lower=flora_vertex_bounds(kind,false);
    var upper=flora_vertex_bounds(kind,true);
    if tree_mask.z==0 {upper.y=min(upper.y,tree_mask.x);}
    let lo=vec3f(lower);
    let hi=vec3f(upper);
    let miss=FloraHit(-1.,0u,vec3f(0.),vec3i(0),vec3i(0));
    if upper.y<=lower.y || any(stationary & ((origin<lo)|(origin>=hi))) {return miss;}
    let a=(lo-origin)*inv;
    let b=(hi-origin)*inv;
    let enter=select(min(a,b),vec3f(-INF),stationary);
    let exit=select(max(a,b),vec3f(INF),stationary);
    var t=max(near,max(enter.x,max(enter.y,enter.z)));
    var stop=min(far,min(exit.x,min(exit.y,exit.z)));
    if t>=stop {return miss;}
    let p=16u*kind;
    let base=vec3i(i32(flora_atlas[p]),i32(flora_atlas[p+1u]),i32(flora_atlas[p+2u]));
    if FLORA_SUBBRICKS && max(upper.x-lower.x,upper.z-lower.z)>=72 && abs(ray.y)<.55 {
        let interval=flora_clip_slabs(flora_atlas[p+7u],base.y,upper.y,origin,dir,inv,stationary,t,stop);
        if interval.x>=interval.y {return miss;}
        t=interval.x;
        stop=interval.y;
    }
    let dims=vec3u(flora_atlas[p+4u],flora_atlas[p+5u],flora_atlas[p+6u]);
    let positive=dir>=vec3f(0.);
    let step=select(vec3i(-1),vec3i(1),positive);
    var cell=clamp(flora_enter_cell(origin,dir,inv,t),lower,upper-1);
    var axis=select(select(2u,1u,enter.y>=enter.z),0u,enter.x>=max(enter.y,enter.z));
    let tile_base=flora_atlas[p+3u];
    var last_tile=0xffffffffu;
    var last_brick=0xffffffffu;
    var tile=0u;
    var brick=0u;
    for (var i=0u;i<1024u;i++) {
        if FLORA_PROFILE_WORK && flora_work_sample {flora_work.y++;}
        let local=vec3u(cell-base);
        let tile_slot=tile_base+flora_address(local>>vec3u(4u),dims);
        if (FLORA_POINTER_CACHE&1u)==0u || last_tile!=tile_slot {
            tile=flora_atlas[tile_slot];
            last_tile=tile_slot;
        }
        var bits=4u;
        var mask=0u;
        if select(tile!=0u,(tile>>24u)!=0u,FLORA_EMPTY_BOXES) {
            // The upper bits mark which 8³ octants contain any occupied voxel.
            let octant=flora_address((local>>vec3u(3u))&vec3u(1u),vec3u(2u));
            if (tile&(1u<<(24u+octant)))==0u {
                bits=3u;
            } else {
                let offset=tile&0xffffffu;
                let brick_slot=offset+flora_address((local>>vec3u(2u))&vec3u(3u),vec3u(4u));
                if (FLORA_POINTER_CACHE&2u)==0u || last_brick!=brick_slot {
                    brick=flora_atlas[brick_slot];
                    last_brick=brick_slot;
                }
                bits=2u;
                if brick!=0u {
                    let octant=flora_address((local>>vec3u(1u))&vec3u(1u),vec3u(2u));
                    if FLORA_SUBBRICKS && (brick&(1u<<(24u+octant)))==0u {
                        bits=1u;
                    } else {
                        bits=0u;
                        if FLORA_PROFILE_WORK && flora_work_sample {flora_work.z++;}
                        let index=flora_address(local&vec3u(3u),vec3u(4u));
                        mask=(flora_atlas[(brick&0xffffffu)+index/16u]>>(2u*(index&15u)))&3u;
                    }
                }
            }
        }
        var extent=vec3i(1i<<bits);
        var block=base+vec3i((local>>vec3u(bits))<<vec3u(bits));
        if FLORA_EMPTY_BOXES && bits==4u && tile!=0u {
            let shifts=vec3u(0,4,8);
            let before=vec3i((vec3u(tile)>>shifts)&vec3u(15))<<vec3u(4);
            let after=vec3i((vec3u(tile)>>(shifts+12u))&vec3u(15))<<vec3u(4);
            block-=before;
            extent+=before+after;
        }
        var edges=block+select(vec3i(0),extent,positive);
        var cross=select((vec3f(edges)-origin)*inv,vec3f(INF),stationary);
        var end=min(cross.x,min(cross.y,cross.z));
        // A rounded zero-length exit must use the original one-voxel step.
        if bits==1u && end<=t {
            bits=0u;
            extent=vec3i(1);
            block=cell;
            edges=cell+select(vec3i(0),vec3i(1),positive);
            cross=select((vec3f(edges)-origin)*inv,vec3f(INF),stationary);
            end=min(cross.x,min(cross.y,cross.z));
        }
        if mask!=0u && end>t {
            // Rotate voxel addresses around the root-cell center. The CPU
            // uses the same integer quarter-turn for collision and picking.
            let hx=vec2i(flora_rotate(vec2f(cell.xz),rot));
            let world=root.xyz+vec3i(hx.x,cell.y,hx.y);
            if !flora_detached(tree_mask,cell) && !flora_edit_at(world) {
                var surface=vec3f(0.);
                // An exit from an empty 2³ brick can coincide with another
                // axis crossing its interior plane. Resolve the original x/y/z
                // face priority only on the first occupied voxel.
                var face=axis&3u;
                let entry=cell.xy+select(vec2i(1),vec2i(0),positive.xy);
                let same=(((vec2f(entry)-origin.xy)*inv.xy)==vec2f(t)) & !stationary.xy;
                face=select(face,1u,axis>=4u && face==2u && same.y);
                face=select(face,0u,axis>=4u && same.x);
                surface[face]=-f32(step[face]);
                let normal=flora_rotate(surface.xz,rot);
                return FloraHit(t,mask,vec3f(normal.x,surface.y,normal.y),cell,world);
            }
        }
        if end>=stop {return miss;}
        let moved=cross<=vec3f(end);
        if bits==0u {
            // The crossed faces already determine the exact neighboring voxel.
            cell+=select(vec3i(0),step,moved);
        } else {
            let estimate=flora_enter_cell(origin,dir,inv,end);
            cell=select(clamp(estimate,block,block+extent-1),
                edges-select(vec3i(1),vec3i(0),positive),moved);
        }
        if any(cell<lower)||any(cell>=upper) {return miss;}
        axis=select(select(2u,1u,moved.y),0u,moved.x) | select(0u,4u,bits==1u);
        t=max(t,end);
    }
    return miss;
}

@fragment
fn flora_shadow_fragment(input:FloraVertex) -> @builtin(frag_depth) f32 {
    let origin=(flora_shadow.inverse*vec4f(input.screen,0.,1.)).xyz;
    let ray=-flora_shadow.towards_sun.xyz;
    let hit=flora_trace(input.root,origin,ray,0.,flora_shadow.towards_sun.w);
    if hit.t<0. {discard;}
    return (flora_shadow.projection*vec4f(origin+hit.t*ray,1.)).z;
}

fn flora_sample_position(pixel:vec2f)->vec2f {
    return (2.*pixel-vec2f(view.size.xy))/vec2f(view.size.xy)*vec2f(1.,-1.);
}

// A distance capture measures the first occupied surface at every range.
fn flora_ground_blocks(distance:f32, material:u32, far:f32)->bool {
    return distance>0. && (CAPTURE_DISTANCE || (material!=7u && (view.forward.w<.5 || distance<.73*far)));
}

fn flora_terrain_limit(pixel:vec2u)->f32 {
    var far=view.eye.w;
    if FLORA_TERRAIN_DEPTH && flora_depth_fits() {
        let ground=lattice_read_hits[pixel.y*view.size.x+pixel.x];
        let distance=bitcast<f32>(ground.x);
        if distance== -4. {far=min(far,bitcast<f32>(ground.y));}
        let material=(ground.y>>4u)&15u;
        if flora_ground_blocks(distance,material,far) {
            far=min(far,distance+.004);
        }
    }
    return far;
}

fn flora_fragment_color(input:FloraVertex, prior_distance:f32, prior_instance:u32) -> RollingFragment {
    if prior_distance>0. && input.instance_index==prior_instance {discard;}
    let xy=vec2u(input.position.xy);
    let ndc=flora_sample_position(input.position.xy);
    let screen=select(ndc,input.screen,FLORA_MSAA);
    let direction=view.forward.xyz+view.right.xyz*screen.x+view.up.xyz*screen.y;
    let scale=length(direction);
    let ray=direction/scale;
    let prior_depth=select(1.,projected_depth(prior_distance/scale,view.eye.w),prior_distance>0.);
    let nearest=f32(u32(input.root.w)>>7u)*.0625;
    if prior_depth<1. && projected_depth(nearest/scale,view.eye.w)>prior_depth {discard;}
    var far=view.eye.w;
    if prior_depth<1. {
        let padded=min(1.,bitcast<f32>(bitcast<u32>(prior_depth)+8u));
        let tie_limit=NEAR*far/max(NEAR,far-padded*(far-NEAR));
        far=min(far,tie_limit*scale+.01);
    }
    var terrain_depth_limit=1.;
    if FLORA_TERRAIN_DEPTH && !flora_depth_fits()
        && view.size.x*view.size.y<=u32(lattice_view.eye_fraction.z) {
        let ground=lattice_read_hits[xy.y*view.size.x+xy.x];
        let distance=bitcast<f32>(ground.x);
        let material=(ground.y>>4u)&15u;
        if flora_ground_blocks(distance,material,far) {
            let ground_scale=length(screen_ray(xy));
            let ground_depth=projected_depth(distance/ground_scale,far);
            // Terrain draws after foliage. Preserve its equal-depth ties and
            // allow the four-ULP adjustment near an exact volume owner.
            terrain_depth_limit=min(1.,bitcast<f32>(bitcast<u32>(ground_depth)+5u));
            let nearest=f32(u32(input.root.w)>>7u)*.0625;
            if projected_depth(nearest/scale,far)>terrain_depth_limit {discard;}
        }
    }
    if FLORA_TERRAIN_DEPTH && flora_depth_fits() {
        let ground=lattice_read_hits[xy.y*view.size.x+xy.x];
        let distance=bitcast<f32>(ground.x);
        if distance== -4. {
            far=min(far,bitcast<f32>(ground.y));
            if far<f32(u32(input.root.w)>>7u)*.0625 {discard;}
        }
        let material=(ground.y>>4u)&15u;
        if flora_ground_blocks(distance,material,far) {
            far=min(far,distance+.004);
            if far<f32(u32(input.root.w)>>7u)*.0625 {discard;}
        }
    }
    let hit=flora_trace(input.root,vec3f(0.),ray,NEAR*scale,far);
    if hit.t<0. {discard;}
    let depth=projected_depth(hit.t/scale,view.eye.w);
    if depth>terrain_depth_limit || depth>prior_depth
        || (depth==prior_depth && input.instance_index>=prior_instance) {discard;}
    return flora_color(input.root,hit,ray,scale);
}

@fragment
fn flora_fragment(input:FloraVertex) -> RollingFragment {
    return flora_fragment_color(input,0.,0xffffffffu);
}

fn flora_color(root:vec4i,hit:FloraHit,ray:vec3f,scale:f32)->RollingFragment {
    let depth=projected_depth(hit.t/scale,view.eye.w);
    if CAPTURE_DISTANCE {return RollingFragment(vec4f(vec3f(hit.t),1.),depth);}
    let kind=u32(root.w)&31u;
    let seed=u32(lattice_view.origin.z);
    let species_tint=flora_hash(root.xz,seed);
    let variance=.80+.35*f32(species_tint&255u)/255.;
    let warmth=f32((species_tint>>8u)&255u)/255.;
    var leaves=select(vec3f(.052,.124,.037),vec3f(.123,.231,.049),kind>=6u);
    var bark=select(vec3f(.157,.087,.047),vec3f(.47,.425,.335),kind>=6u && kind<=8u);
    let rock=kind==18u || kind==19u || kind==26u || kind==27u;
    if kind==16u || kind==24u {
        leaves=mix(vec3f(.37,.056,.018),vec3f(.49,.20,.042),warmth);
    }
    if kind==17u || kind==14u {leaves=vec3f(.16,.206,.061);}
    if kind==20u || kind==23u || kind==25u {leaves=vec3f(.283,.226,.082);}
    if kind==21u || kind==12u || kind==28u {leaves=vec3f(.121,.233,.052);}
    if kind==22u {leaves=vec3f(.173,.251,.057);}
    if kind==29u || kind==31u {leaves=vec3f(.079,.158,.042); bark=vec3f(.255,.216,.152);}
    if kind==30u {leaves=vec3f(.066,.107,.054); bark=vec3f(.221,.156,.098);}
    if rock {bark=select(vec3f(.26,.274,.255),vec3f(.36,.204,.118),kind==19u || kind==27u);}
    let palette=array<vec3f,3>(bark,leaves,vec3f(.52,.105,.038));
    let position=hit.t*ray;
    let facing=dot(hit.normal,native_view.sun.xyz);
    var sun_visibility=woodland_sun_visibility(position+hit.normal*.20);
    var openness=select(.80,.95,hit.normal.y>.5);
    if CANOPY_LIGHT {
        // The same tree and live removal mask supply local canopy shadows.
        // Ground contact is strongest on the first layers of the trunk.
        if facing>0. && sun_visibility>0. {
            let shade=flora_trace(root,position+.002*hit.normal,native_view.sun.xyz,.001,3.);
            if shade.t>=0. {sun_visibility*=select(.36,.65,shade.material==2u);}
        }
        if !rock && hit.material==1u {
            openness*=mix(.66,1.,smoothstep(-1.,9.,f32(hit.cell.y)));
        }
    }
    var light=lattice_daylight(hit.normal,sun_visibility,openness)+torch_irradiance(position,hit.normal);
    if hit.material==2u && native_view.sun.w>.5 {
        let scattered=max(-facing,0.)*mix(.25,1.,sun_visibility);
        light+=vec3f(.12,.145,.047)*scattered*(1.-.72*native_view.sky.x);
    }
    let fade=select(1.,1.-smoothstep(.73,.996,hit.t/view.eye.w),view.forward.w>.5);
    let bark_cell=vec2i(hit.cell.x,hit.cell.z);
    let cluster=hit.cell>>vec3u(3u);
    let hash=flora_hash(cluster.xz,u32(cluster.y)*0x9e3779b9u+seed);
    let grain=flora_hash(bark_cell,seed^0x2c915a27u);
    let group=f32(select(hash,grain,hit.material==1u)&255u)/255.-.5;
    let footprint=max(NEAR,hit.t/scale)*view.up.w;
    let cluster_detail=1.-smoothstep(.18,.75,footprint);
    let cell_detail=1.-smoothstep(.06,.17,footprint);
    var variation=1.+.34*group*select(1.,cluster_detail,filter_group(5u));
    if cell_detail>0. {
        let micro=flora_hash(hit.cell.xz,u32(hit.cell.y)*0x141fa329u+seed);
        let fine=f32(micro&255u)/255.-.5;
        variation+=.13*fine*cell_detail;
    }
    var albedo=palette[hit.material-1u];
    if kind==22u && hit.material==3u {
        let head=f32(hash&255u)/255.;
        albedo=mix(vec3f(.81,.53,.075),vec3f(.88,.87,.68),smoothstep(.13,.38,head));
    }
    if rock {
        let strata=f32((hit.cell.y>>2u)&3)*.047;
        let lichen=smoothstep(.56,.86,f32(hash&255u)/255.)*select(.27,.56,hit.normal.y>.5);
        albedo=mix(albedo*(.85+strata),vec3f(.276,.305,.15),lichen);
    } else if hit.material==2u {
        let pigment=vec3f(1.18,.981,.81);
        albedo*=mix(vec3f(1.),pigment,warmth*.62+(group+.5)*cluster_detail*.38);
    } else if hit.material==1u {
        // Bark darkens in the long furrows, with small mineral and pigment
        // shifts at the scale of a voxel to outline the visible ridges.
        let furrow=f32(grain&31u)/31.;
        albedo*=mix(vec3f(.61,.61,.64),vec3f(1.19,1.12,1.),furrow*cluster_detail+(.5-.5*cluster_detail));
    }
    return RollingFragment(vec4f(variance*variation*albedo*light,fade),depth);
}
