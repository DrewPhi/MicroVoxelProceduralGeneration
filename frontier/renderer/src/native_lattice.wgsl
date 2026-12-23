const FILTER_GROUP=0u;
const GEOLOGY=false;
const CUT_LIGHT=false;
const CANOPY_LIGHT=false;
fn filter_group(group:u32)->bool {
    return (FILTER_GROUP==0u && NATIVE_SHADING_FILTER) || FILTER_GROUP==group;
}
// Exact first hits against the fixed world-space voxel-column source.
// The maximum hierarchy only rejects ray intervals. Leaf intersections use
// canonical integer heights and the native column faces.
const LATTICE_WIDTH = 128i;

struct FlowView {
    bounds:vec4i,
    address:vec4u,
}

struct LatticeView {
    eye:vec4f,
    origin:vec4i,
    config:vec4u,
    eye_cell:vec4i,
    eye_fraction:vec4f,
    plant_planes:vec4f,
    waves:vec4f,
    wave_grade:vec4f,
    water_bounds:vec4i,
    water_origin:vec4i,
    dirty_local:vec4i,
    wet_tiles:array<vec4u,2>,
    visibility_rect:vec4u,
    visibility_edits:vec4u,
    visibility_water_min:vec4f,
    visibility_water_max:vec4f,
    flowing_water:array<FlowView,16>,
    ocean_grid:vec4i,
    ocean_phase:array<vec4i,2>,
    ocean_dx:array<vec4i,2>,
    ocean_dz:array<vec4i,2>,
    ocean_amp:array<vec4i,256>,
    boat_rows:array<vec4f,3>,
    boat_sections:array<vec4u,14>,
    hold_origin:vec4i,
    hold_extent:vec4u,
    hold_bits:array<vec4u,96>,
    hull_cells:array<vec4u,352>,
    other_wakes:array<vec4i,3>,
}
@group(0) @binding(32) var<uniform> lattice_view:LatticeView;
@group(0) @binding(59) var<uniform> water_surface_cells: array<vec4u,4096>;

fn wake_box(lo:vec2i,hi:vec2i,origin:vec2i) -> bool {
    return all(lo<origin+128) & all(hi>origin);
}

fn voxel_water_overlap(lo:vec2i,hi:vec2i) -> bool {
    let b=lattice_view.water_bounds;
    let inside=(b.x<b.z) & all(lo<b.zw) & all(hi>b.xy);
    // Empty and single-region frames need only the tight occupied bounds.
    let second=lattice_view.other_wakes[0];
    if second.z==0 {return inside;}
    if !inside {return false;}
    // Constant uniform offsets keep the four tests out of dynamic loops
    // in the terrain traversal. Slots are packed in priority order.
    let third=lattice_view.other_wakes[1];
    let fourth=lattice_view.other_wakes[2];
    return wake_box(lo,hi,lattice_view.water_origin.xy) |
           wake_box(lo,hi,second.xy) |
           ((third.z!=0) & (wake_box(lo,hi,third.xy) |
                            ((fourth.z!=0) & wake_box(lo,hi,fourth.xy))));
}

fn wake_inside(xy:vec2i) -> bool {
    // Either negative coordinate also sets a bit above the low seven.
    return u32(xy.x | xy.y)<128u;
}

// Common slot lookup for native occupancy and the reflected-light slope.
fn wake_location(cell:vec2i) -> vec3i {
    let first=cell-lattice_view.water_origin.xy;
    if wake_inside(first) {return vec3i(first,0);}
    let second=lattice_view.other_wakes[0];
    if second.z==0 {return vec3i(-1);}
    let third=lattice_view.other_wakes[1];
    let fourth=lattice_view.other_wakes[2];
    let b=cell-second.xy;
    let c=cell-third.xy;
    let d=cell-fourth.xy;
    let last=select(vec3i(-1),vec3i(d,3),(third.z!=0) & (fourth.z!=0) & wake_inside(d));
    let tail=select(last,vec3i(c,2),(third.z!=0) & wake_inside(c));
    return select(tail,vec3i(b,1),wake_inside(b));
}

fn water_sample(cell:vec2i) -> i32 {
    let loc=wake_location(cell);
    if loc.z<0 {return 0;}
    let addr=u32(loc.x+128*loc.y+16384*loc.z);
    return wake_word(addr);
}

fn wake_word(addr:u32) -> i32 {
    let leaf=water_surface_cells[addr>>4u][(addr>>2u)&3u];
    let shift=(addr&3u)*8u;
    return (i32(leaf<<(24u-shift)))>>24u;
}

// The lower five bits alone control ray traversal and occupancy.
fn voxel_water_delta(cell:vec2i) -> i32 {
    // water_sample already rejects cells between the active patches.
    let b=lattice_view.water_bounds;
    if !(all(cell>=b.xy) & all(cell<b.zw)) {return 0;}
    return (water_sample(cell)<<27u)>>27u;
}

fn wake_height(cell:vec2i) -> f32 {
    return wake_word_height(water_sample(cell));
}

fn wake_word_height(word:i32) -> f32 {
    return f32((word<<27u)>>27u)+.125*f32(word>>5u);
}

// Matching fixed-point sampler in ocean.rs. The unwrapped phase is only
// used modulo 65536, including across negative world coordinates.
fn ocean_mix(a:vec4i,b:vec4i,t:i32)->vec4i {
    return a+(((b-a)*t)>>vec4u(14u));
}
fn ocean_band(cell:vec2i,band:u32)->vec4i {
    let p=cell.x*lattice_view.ocean_dx[band]+cell.y*lattice_view.ocean_dz[band]+lattice_view.ocean_phase[band];
    let s=((p&vec4i(65535))>>vec4u(4u))-vec4i(2048);
    return (s*(vec4i(2048)-abs(s)))>>vec4u(8u);
}
fn ocean_amplitude(world:vec2i)->vec4i {
    let grid=lattice_view.ocean_grid;
    let uv=clamp(world-grid.xy,vec2i(0),vec2i(245759));
    let j=(uv.x>>14u)+16*(uv.y>>14u);
    let u=uv.x&16383;
    let a=ocean_mix(lattice_view.ocean_amp[j],lattice_view.ocean_amp[j+1],u);
    let b=ocean_mix(lattice_view.ocean_amp[j+16],lattice_view.ocean_amp[j+17],u);
    return ocean_mix(a,b,uv.y&16383);
}
fn ocean_fixed(world:vec2i)->i32 {
    let amp=ocean_amplitude(world);
    let h=amp*(ocean_band(world,0u)+(ocean_band(world,1u)>>vec4u(2u)));
    return h.x+h.y+h.z+h.w;
}
fn ocean_delta(world:vec2i,depth:i32)->i32 {
    let cap=min((depth-1)/3,lattice_view.ocean_grid.z);
    return clamp((ocean_fixed(world)+524288)>>20u,-cap,cap);
}
fn ocean_extent()->f32 {return f32(lattice_view.ocean_grid.z)*.0625;}
// Preview map 0 owns shallow columns. Its lower bound is the open ocean.
fn surf_overlap(lo:vec2i,hi:vec2i)->bool {
    if lattice_view.visibility_water_max.w!=1. {return false;}
    let m=lattice_view.flowing_water[0];
    return all(hi>m.bounds.xy) && all(lo<m.bounds.xy+vec2i(m.address.xy));
}
fn surf_owns(cell:vec2i,bed:i32)->bool {
    return surf_overlap(cell,cell+1) && bed>lattice_view.flowing_water[0].bounds.z;
}
fn coastal()->bool {return lattice_view.visibility_water_max.w==2.;}

// The limiting height and the extra half-excursion have the same sign.
// Match Field::coast_head including ties on a negative trough.
fn shoal_level(raw:i32,cap:i32,support:i32)->i32 {
    let offshore=clamp(raw,-cap,cap);
    let height=(raw-offshore)*support;
    return offshore+(height+sign(height)*256)/512;
}

// One displacement sample per column, shared by primary hits, near-cache
// publication and transmitted rays. The caller excludes open fall columns.
fn water_top(cell:vec2i,bed:i32,head:i32,local:vec2i,heads:vec4i,tags:vec4i)->i32 {
    let limit=lattice_view.ocean_grid.z;
    if head!=0 || limit==0 {
        if head<=bed || (head==0 && surf_owns(cell,bed)) {return bed;}
        return max(bed+1,head+voxel_water_delta(cell));
    }
    if bed>=limit || surf_owns(cell,bed) {return bed;}
    let swash=coastal() && bed>=-3*limit;
    if bed>=0 && !swash {return bed;}
    let raw=(ocean_fixed(cell+lattice_view.origin.xy)+524288)>>20u;
    let cap=max(0,(-bed-1)/3);
    let ripple=voxel_water_delta(cell);
    if swash {
        let sea=((tags&vec4i(1<<30))!=vec4i(0)) & (heads==vec4i(0));
        let support=min(256,4*lattice_small(select(vec4i(0),vec4i(256),sea),local));
        if support>0 {
            return max(bed,shoal_level(raw,cap,support)+select(0,ripple,bed<0));
        }
    }
    if bed>=0 {return bed;}
    return max(bed+1,clamp(raw,-cap,cap)+ripple);
}
fn voxel_water_roof(old:f32,lo:vec2i,hi:vec2i) -> f32 {
    let water=f32(lattice_view.water_origin.w)*.0625;
    var upper=old;
    if old>=0. {upper=max(old,ocean_extent());}
    if water>old && voxel_water_overlap(lo,hi) {upper=max(upper,water+ocean_extent());}
    return upper;
}

@group(0) @binding(33) var<storage,read> lattice_controls:array<vec2i>;
@group(0) @binding(34) var<storage,read> lattice_roofs:array<i32>;
@group(0) @binding(35) var<storage,read> lattice_edits:array<vec4i>;
@group(0) @binding(36) var<storage,read> lattice_read_prefix:array<f32>;
@group(0) @binding(37) var<storage,read_write> lattice_write_prefix:array<f32>;
const LATTICE_BEAM_MAX_EXTENT=4096u;
override LATTICE_COMPUTE:bool = false;
override LATTICE_COMPUTE_ONLY:bool = false;
override LATTICE_AIRFRAME:bool = false;
override LATTICE_BEAMS:bool = false;
override LATTICE_BEAM_TAIL:bool = false;
const LATTICE_TAIL_START=16.;
override LATTICE_BEAM_WIDTH:u32 = 8u;
override LATTICE_LOCAL_LEAP:bool = false;
override LATTICE_EDIT_CLEARANCE:bool = true;
override LATTICE_EDIT_BLOCK_SHIFT:u32 = 3u;
override LATTICE_RELIEF_BOUNDS:bool = false;
override LATTICE_DETAIL:bool = false;
override LATTICE_FLORA:bool = false;
override LATTICE_TIGHT_COVER:bool = false;
override LATTICE_HABITAT_ROOFS:bool = false;
override LATTICE_DETAIL_STEP:u32 = 1u;
override LATTICE_DETAIL_TILE_X:u32 = 8u;
override LATTICE_GROUP_THREADS:u32 = 64u;
override LATTICE_SPLIT:bool = false;
@group(0) @binding(40) var lattice_detail:texture_2d_array<u32>;
@group(0) @binding(38) var<storage,read> lattice_read_hits:array<vec2u>;
@group(0) @binding(39) var<storage,read_write> lattice_write_hits:array<vec2u>;

override LATTICE_DRY_TUNING:u32 = 0u;
const DRY_REUSE_ENDPOINT:u32 = 1u;
const DRY_SIGNED_RELIEF:u32 = 2u;
const DRY_REJECT_COLUMN:u32 = 4u;
const DRY_PACKED_CLASS:u32 = 8u;
const DRY_SHELTERED_COVER:u32 = 32u;
const DRY_HOMOGENEOUS:i32 = 1 << 28;
const DRY_UNIFORM_HABITAT:i32 = 1 << 29;
const WET_ROOF:i32 = -2147483648;
const FALL_ROOF:i32 = 1<<28;

fn lattice_fall_slot(tile:vec2i, roof:i32) -> i32 {
    if (roof&(WET_ROOF|FALL_ROOF))!=(WET_ROOF|FALL_ROOF) {return 0;}
    let side=i32(lattice_view.config.x);
    let directory=(4*side*side-1)/3;
    let key=tile.x+side*tile.y;
    var lo=0;
    var hi=lattice_roofs[directory];
    while lo<hi {
        let mid=(lo+hi)/2;
        let row=directory+1+2*mid;
        let entry=lattice_roofs[row];
        if entry==key {return lattice_roofs[row+1];}
        if entry<key {lo=mid+1;} else {hi=mid;}
    }
    return 0;
}

fn lattice_fall_open(slot:i32, cell:vec2i, head:i32) -> bool {
    if slot==0 {return false;}
    let count=lattice_roofs[slot];
    for(var i=0;i<count;i+=1) {
        let at=slot+1+9*i;
        if head<=lattice_roofs[at+7] || head>=lattice_roofs[at+8] {continue;}
        let p=cell-vec2i(lattice_roofs[at],lattice_roofs[at+1]);
        let axis=vec2i(lattice_roofs[at+2],lattice_roofs[at+3]);
        let along=p.x*axis.x+p.y*axis.y;
        let across=abs(p.x*axis.y-p.y*axis.x);
        if along>=lattice_roofs[at+4] && along<lattice_roofs[at+5] && across<lattice_roofs[at+6] {return true;}
    }
    return false;
}

override LATTICE_QUEUE_BUDGET:u32 = 0u;
override LATTICE_RESUME:bool = false;
const LATTICE_PENDING:f32 = -5.;

struct LatticeContinuation {
    pixel:u32,
    far:f32,
    tile_start:f32,
    block_start:f32,
    tile:vec2i,
    cell:vec2i,
    outer_iteration:u32,
    block_iteration:u32,
    tile_face:u32,
    block_face:u32,
}
var<private> lattice_continuation:LatticeContinuation;
var<private> lattice_work:u32;
var<private> lattice_resume_patch:bool;

struct LatticeRay {
    origin: vec2f,
    base: vec2i,
    velocity: vec2f,
    inverse: vec2f,
    sign: vec2i,
    limit: i32,
}

fn lattice_crossings(ray: LatticeRay, edge: vec2i) -> vec2f {
    return select((vec2f(edge-ray.base)-ray.origin)*ray.inverse,vec2f(INF),ray.velocity==vec2f(0.));
}

fn lattice_cell_at(ray: LatticeRay, t: f32) -> vec2i {
    let estimate = ray.base+vec2i(floor(fma(vec2f(t),ray.velocity,ray.origin)));
    let before = (lattice_crossings(ray, estimate) > vec2f(t)) & (ray.velocity > vec2f(0.));
    let after = lattice_crossings(ray, estimate + 1) <= vec2f(t);
    return estimate + select(vec2i(0),vec2i(1),after) - select(vec2i(0),vec2i(1),before);
}

fn lattice_advance(ray: LatticeRay, edge: vec2i, exits: vec2f, t: f32) -> vec2i {
    return select(min(lattice_cell_at(ray,t),edge-1),edge,exits<=vec2f(t));
}

fn lattice_increment(cell:vec2i, exits:vec2f, t:f32) -> vec2i {
    return cell+select(vec2i(0),vec2i(1),exits<=vec2f(t));
}

fn lattice_face_at(ray: LatticeRay, exits: vec2f) -> u32 {
    if exits.x <= exits.y {
        return select(2u, 1u, ray.sign.x > 0);
    }
    return select(4u, 3u, ray.sign.y > 0);
}

fn lattice_real_cell(ray: LatticeRay, cell: vec2i) -> vec2i {
    return select(vec2i(ray.limit-1)-cell,cell,ray.sign>vec2i(0));
}

fn lattice_hash(x: i32, z: i32, seed: u32) -> i32 {
    var v = u32(x) * 0x9e3779b9u ^ u32(z) * 0x85ebca6bu ^ seed;
    v = (v ^ (v >> 16u)) * 0x7feb352du;
    v = (v ^ (v >> 15u)) * 0x846ca68bu;
    return i32((v ^ (v >> 16u)) & 255u) - 128;
}

fn flora_hash(pos:vec2i,seed:u32) -> u32 {
    var v=u32(pos.x)*0x9e3779b9u ^ u32(pos.y)*0x85ebca6bu ^ seed;
    v=(v^(v>>16u))*0x7feb352du;
    v=(v^(v>>15u))*0x846ca68bu;
    return v^(v>>16u);
}

fn flora_active() -> bool {return LATTICE_FLORA && lattice_view.config.z!=0u;}
const HEATH_COLD = 49;
const WOODLAND_LITTER = 137;
const FLORA_WET_MARGIN = 42;

fn lattice_relief_band(cell: vec2i, power: u32, seed: u32) -> i32 {
    let base = cell >> vec2u(power);
    let width = 1i << power;
    let uv = cell & vec2i(width-1);
    let a = lattice_hash(base.x,base.y,seed) * (width-uv.x) + lattice_hash(base.x+1,base.y,seed)*uv.x;
    let b = lattice_hash(base.x,base.y+1,seed) * (width-uv.x) + lattice_hash(base.x+1,base.y+1,seed)*uv.x;
    return (a*(width-uv.y)+b*uv.y) >> (2u*power);
}

fn flora_community(cell:vec2i,seed:u32) -> i32 {
    return lattice_relief_band(cell,9u,seed^0xc893a76du);
}

fn lattice_interpolate(corners: vec4i, local: vec2i) -> i32 {
    // Split the signed numerator so world-height units never need i64.
    let p = 2*local+1;
    let a = corners.x*(256-p.x)+corners.y*p.x;
    let b = corners.z*(256-p.x)+corners.w*p.x;
    let integral = (a>>8u)*(256-p.y)+(b>>8u)*p.y;
    let residual = ((a&255)*(256-p.y)+(b&255)*p.y)>>8u;
    return (integral+residual)>>8u;
}

// Bilinear interpolation of bounded climate, cover or relief weights.
fn lattice_small(c:vec4i,local:vec2i)->i32 {
    let p=2*local+1;
    let x=c.x*(256-p.x)+c.y*p.x;
    let z=c.z*(256-p.x)+c.w*p.x;
    return (x*(256-p.y)+z*p.y)>>16u;
}

fn lattice_control_heights(packed:vec4i) -> vec4i {
    return (packed<<vec4u(8u))>>vec4u(8u);
}

fn lattice_detail_node(tile:u32,local:vec2i,level:u32) -> u32 {
    return textureLoad(lattice_detail,local>>vec2u(level),i32(tile),i32(level)).x;
}

fn lattice_detail_top(tile:u32,local:vec2i,level:u32)->i32 {
    return (i32(lattice_detail_node(tile,local,level))<<24u)>>24u;
}

fn lattice_heads(tags:vec4i, heights:vec4i)->vec4i {
    let wet=(tags&vec4i(1<<30))!=vec4i(0);
    let stage=heights+((tags<<vec4u(10u))>>vec4u(10u));
    let west_east=stage.yxwz;
    let north_south=stage.zwxy;
    let opposite=stage.wzyx;
    let extrapolated=clamp(west_east+north_south-opposite,min(west_east,north_south),max(west_east,north_south));
    let between=select((west_east+north_south)>>vec4u(1u),extrapolated,wet.wzyx);
    let neighbor=select(select(opposite,north_south,wet.zwxy),west_east,wet.yxwz);
    let extended=select(neighbor,between,wet.yxwz & wet.zwxy);
    let lower=select(neighbor,min(west_east,north_south),wet.yxwz & wet.zwxy);
    let unsupported=max(lower-heights-16,vec4i(0));
    return select(min(heights-1-unsupported,extended),stage,wet);
}

fn lattice_material_corner(local:vec2i,world:vec2i,materials:vec4u)->u32 {
    var paint=local;
    if LATTICE_DETAIL && any(materials!=vec4u(materials.x)) {
        let seed=u32(lattice_view.origin.z);
        // The shifted noise is between -16 and 15. Only these cells can
        // cross the quadrant boundary at 64 and change the material.
        if local.x>=49 && local.x<80 {
            paint.x+=lattice_relief_band(world,5u,seed^0x6a719b3du)>>3u;
        }
        if local.y>=49 && local.y<80 {
            paint.y+=lattice_relief_band(world,5u,seed^0xb43983f1u)>>3u;
        }
    }
    return u32(paint.x>=64)+2u*u32(paint.y>=64);
}

fn lattice_bed_surface(world:vec2i,surface:u32,below:u32,wet:bool)->u32 {
    if !wet {return surface;}
    if surface==1u || surface>=9u {return below;}
    if surface==8u && below==3u {
        let seed=u32(lattice_view.origin.z);
        let cobbles=2*lattice_relief_band(world,2u,seed^0xa71f92d3u)
            +lattice_hash(world.x,world.y,seed^0x17f341a9u);
        if cobbles>20 {return 3u;}
    }
    return surface;
}

fn lattice_cover_depths(tags:vec4i,materials:vec4u)->vec4i {
    return select(vec4i(0),tags&vec4i(2047),(materials>=vec4u(9u)) & ((tags&vec4i(1<<30))==vec4i(0)));
}

fn lattice_relief_weights(tags:vec4i)->vec4i {
    let material=(tags>>vec4u(22u))&vec4i(15);
    var weight=select(vec4i(0),vec4i(12),(material==vec4i(1)) | (material==vec4i(9)));
    weight=select(weight,vec4i(18),material==vec4i(2));
    weight=select(weight,vec4i(64),material==vec4i(3));
    weight=select(weight,vec4i(5),material==vec4i(8));
    weight=select(weight,vec4i(8),material==vec4i(10));
    return select(weight,vec4i(0),(tags&vec4i(1<<30))!=vec4i(0));
}

fn lattice_relief_scale(height:i32,weight:i32)->i32 {
    return (height*weight+32)>>6u;
}

fn lattice_detail_upper(node:u32,cover_cap:i32,weight:i32)->i32 {
    let roof=max(0,(i32(node)<<24u)>>24u);
    let max_blade=select(cover_cap,min(cover_cap,i32((node>>24u)&15u)),LATTICE_TIGHT_COVER);
    return lattice_relief_scale(roof,weight)+max_blade;
}


fn lattice_woody_site(cell:vec2i)->vec2i {
    return (cell-select(vec2i(0),vec2i(191),cell<vec2i(0)))/192;
}

fn lattice_woody_position(site:vec2i,hash:u32)->vec2i {
    return site*192+vec2i(36)+vec2i(i32(((hash&255u)*120u)>>8u),
        i32((((hash>>8u)&255u)*120u)>>8u));
}

fn lattice_woody_candidate(site:vec2i,hash:u32,seed:u32)->bool {
    let p=site>>vec2u(4u);
    let f=site&vec2i(15);
    let salt=seed^0xf7baa127u;
    let a=i32(flora_hash(p,salt)&255u);
    let b=i32(flora_hash(p+vec2i(1,0),salt)&255u);
    let c=i32(flora_hash(p+vec2i(0,1),salt)&255u);
    let d=i32(flora_hash(p+1,salt)&255u);
    let grove=((a*(16-f.x)+b*f.x)*(16-f.y)+(c*(16-f.x)+d*f.x)*f.y)>>8;
    let threshold=clamp(44+((grove*176)>>8)+max(0,grove-156)+(grove-128)/2,0,256);
    return (hash>>24u)<u32(select(threshold,clamp(2*threshold-132,0,256),SCALE_CUE_FLORA));
}

fn lattice_mature_tree(kind:u32)->bool {return kind<11u || (kind>=29u && kind<=31u);}
fn lattice_woodland_soil(habitat:vec4i)->bool {
    return habitat.y==1 || (habitat.y==2 && habitat.z>=WOODLAND_LITTER);
}

fn lattice_woodland_kind(roll:u32,habitat:vec4i)->u32 {
    let arid=habitat.w&127;
    let cold=(habitat.w>>7)&127;
    let wet=(habitat.w>>14)&255;
    if cold>=47 {return select(12u,30u,roll<12u);}
    if wet>=42 && cold<39 {return 9u+(roll&1u);}
    if cold>=28 {return array<u32,8>(1u,2u,3u,3u,1u,2u,3u,11u)[roll&7u];}
    if arid>=38 {return select(12u,4u,roll<10u)+(roll&1u);}
    if habitat.z>=180 && (roll&3u)==0u {return 31u;}
    if habitat.z>=WOODLAND_LITTER {return array<u32,8>(29u,3u,29u,5u,8u,29u,10u,2u)[roll&7u];}
    return roll;
}

// Exact root height and dry/grass admission from the same controls used for
// the terrain ray solver. This function never uses an interpolated display LOD.
fn lattice_woody_root(root:vec2i) -> vec4i {
    let rel=root-lattice_view.origin.xy;
    let tile=rel>>vec2u(7u);
    let width=i32(lattice_view.config.x);
    if any(tile<vec2i(0)) || any(tile>=vec2i(width)) {return vec4i(0);}
    let pitch=width+1;
    let idx=tile.y*pitch+tile.x;
    let a=lattice_controls[idx];
    let b=lattice_controls[idx+1];
    let c=lattice_controls[idx+pitch];
    let d=lattice_controls[idx+pitch+1];
    let local=rel&vec2i(127);
    let tags=vec4i(a.y,b.y,c.y,d.y);
    let materials=vec4u((tags>>vec4u(22u))&vec4i(15));
    let corner=lattice_material_corner(local,root,materials);
    let dry=(tags&vec4i(1<<30))==vec4i(0);
    let ecology=select(vec4i(0),tags,dry & (materials<vec4u(9u)));
    let suitability=lattice_small(ecology&vec4i(255),local);
    let arid=lattice_small((ecology>>vec4u(8u))&vec4i(127),local);
    let cold=lattice_small((select(vec4i(0),tags,dry)>>vec4u(15u))&vec4i(127),local);

    let heights=lattice_control_heights(vec4i(a.x,b.x,c.x,d.x));
    let carrier=lattice_interpolate(heights,local);
    var ground=carrier;
    if a.y<0 {
        ground+=lattice_relief_scale(lattice_detail_top(u32(a.x)>>24u,local,0u),
            lattice_small(lattice_relief_weights(tags),local));
    }
    if ((a.y|b.y|c.y|d.y)&(1i<<30u))!=0 {
        let head=lattice_interpolate(lattice_heads(tags,heights),local);
        if head>carrier || head>ground {return vec4i(0);}
    }
    if KARST {
        let span=gallery(root);
        if ground>span.x && ground<=span.y {return vec4i(0);}
    }
    let wet_margin=lattice_small(select(vec4i(255),vec4i(0),dry),local);
    return vec4i(ground,i32(materials[corner]),suitability,arid|(cold<<7u)|(wet_margin<<14u));
}


// The four adjacent site centers cover the entire support, including when
// a crown crosses a site boundary. Each term fades to zero in world space.
fn lattice_canopy_cover(location:vec2f,softness:f32)->f32 {
    let local=fma(location,vec2f(16.),lattice_view.eye_fraction.xy);
    let world=lattice_view.origin.xy+lattice_view.eye_cell.xy;
    let site=lattice_woody_site(world+vec2i(floor(local))-vec2i(96));
    let seed=u32(lattice_view.origin.z);
    var cover=0.;
    for(var i=0i;i<4;i+=1) {
        let cell=site+vec2i(i&1,i>>1u);
        let key=flora_hash(cell,seed^0x7e013e59u);
        let roll=(key>>16u)&15u;
        let root=lattice_woody_position(cell,key);
        let delta=(local-vec2f(root-world)-.5)*.0625;
        let radius=length(delta);
        if radius>6.7 || !lattice_woody_candidate(cell,key,seed) {continue;}
        let column=lattice_woody_root(root);
        if !lattice_woodland_soil(column) || (flora_hash(root,seed^0x3226a851u)&255u)>=u32(column.z) {continue;}
        let kind=lattice_woodland_kind(roll,column);
        if !lattice_mature_tree(kind) {continue;}
        let scale=select(4.3,6.7,kind==3u || kind==5u || kind==8u || kind==10u || kind==29u || kind==31u);
        let inside=scale*softness;
        let crown=(1.-smoothstep(inside,scale,radius));
        cover=1.-(1.-cover)*(1.-crown);
    }
    return cover;
}

fn lattice_forest_floor(relative:vec3f,span:f32,woodland:f32)->vec2f {
    if !flora_active() || woodland<.08 {return vec2f(0.);}
    let base=smoothstep(.29,.66,woodland);
    let details=1.-smoothstep(.36,1.3,span);
    if details<=0. {return vec2f(.80,.43*(1.-woodland_shadow_coverage(relative)))*base;}
    let sun=native_view.sun.xyz;
    let penumbra_shift=sun.xz*(6.2/max(.24,sun.y+.13));
    let litter=lattice_canopy_cover(relative.xz,.12);
    let map=woodland_shadow_coverage(relative);
    var shade=0.;
    if map<.999 {shade=lattice_canopy_cover(relative.xz+penumbra_shift,.50);}
    // Strong litter near tree roots and clearings with enough light to grow
    // ground cover can coexist inside one woodland control cell.
    let floor=mix(.48*base,.85+.15*base,litter*details);
    return vec2f(floor,max(.43*base,shade*details)*(1.-map));
}

// The chord of a quadratic deviates from it by at most c*(b-a)^2/4
// on the interval. This lower bound avoids a reciprocal per visited node.
fn lattice_interval_min(polynomial:vec3f,lo:f32,hi:f32)->f32 {
    let a=fma(fma(polynomial.z,lo,polynomial.y),lo,polynomial.x);
    let b=fma(fma(polynomial.z,hi,polynomial.y),hi,polynomial.x);
    let width=hi-lo;
    return min(a,b)-.25*max(0.,polynomial.z)*width*width;
}

fn lattice_exact_height(corners:vec4i, local:vec2i, world:vec2i, entry_y:f32, minimum_y:f32, relief:bool) -> f32 {
    let value = lattice_interpolate(corners,local);
    if !relief {return f32(value)*.0625;}
    let low=f32(value-4)*.0625;
    let high=f32(value+3)*.0625;
    // These limits can certify an entry-side hit or a miss without hashing.
    if entry_y<=low {return low;}
    if minimum_y>high {return high;}
    let seed=u32(lattice_view.origin.z);
    let coarse=3*lattice_relief_band(world,4u,seed);
    let partial_low=f32(value+((coarse-128)>>7u))*.0625;
    let partial_high=f32(value+((coarse+127)>>7u))*.0625;
    if entry_y<=partial_low {return partial_low;}
    if minimum_y>partial_high {return partial_high;}
    if partial_low==partial_high {return partial_low;}
    return f32(value+((coarse+lattice_relief_band(world,2u,seed^0x2d1189a1u))>>7u))*.0625;
}

fn lattice_root_hit(curve:vec3f, y:f32, slope:f32, length:f32) -> f32 {
    let c = y-curve.x;
    if c<=0. {return 0.;}
    let b = slope*length-curve.y;
    let a = -curve.z;
    if a<=0. && c+b+a>0. {return -1.;}
    if a>=0. && b>=0. {return -1.;}
    if abs(a)<1e-7 {
        if b<0. && (c+b)<=0. {return clamp(-c/b,0.,1.);}
        return -1.;
    }
    let determinant = fma(b,b,-4.*a*c);
    if determinant<0. {return -1.;}
    let q = -.5*(b+select(-1.,1.,b>=0.)*sqrt(determinant));
    if q==0. {return -1.;}
    let roots=vec2f(q/a,c/q);
    let first=min(
        select(INF,roots.x,roots.x>=0.&&roots.x<=1.),
        select(INF,roots.y,roots.y>=0.&&roots.y<=1.)
    );
    return select(-1.,first,first<INF);
}


struct LatticeHit {
    t:f32,
    face:u32,
    material:u32,
    bed:u32,
    water_depth:f32,
}

fn lattice_miss(t:f32) -> LatticeHit {
    return LatticeHit(t,0u,0u,0u,0.);
}

fn lattice_curve(h:vec4f,uv:vec2f,dh:vec2f) -> vec3f {
    let dx=h.y-h.x;
    let dz=h.z-h.x;
    let mixed=h.w-h.z-dx;
    return vec3f(h.x+dx*uv.x+dz*uv.y+mixed*uv.x*uv.y,
        dot(vec2f(dx+mixed*uv.y,dz+mixed*uv.x),dh),mixed*dh.x*dh.y);
}

fn lattice_margin(h:vec4f) -> f32 {
    let slope=max(abs(h.y-h.x),abs(h.w-h.z))+max(abs(h.z-h.x),abs(h.w-h.y));
    let magnitude=max(max(abs(h.x),abs(h.y)),max(abs(h.z),abs(h.w)));
    return slope*(.5/f32(LATTICE_WIDTH))+max(.012,magnitude*1e-6);
}

fn lattice_relief_cap(world:vec2i) -> f32 {
    let knot=world>>vec2u(4u);
    let seed=u32(lattice_view.origin.z);
    let high=max(max(lattice_hash(knot.x,knot.y,seed),lattice_hash(knot.x+1,knot.y,seed)),
                 max(lattice_hash(knot.x,knot.y+1,seed),lattice_hash(knot.x+1,knot.y+1,seed)));
    return f32((3*high+127)>>7u)*.0625;
}

fn lattice_find_edit(key:i32, first:i32, count:i32) -> vec4i {
    var l=first;
    var r=first+count;
    while l<r {
        let m=(l+r)>>1u;
        let row=lattice_edits[m];
        if row.x==key {return row;}
        if row.x<key {l=m+1;} else {r=m;}
    }
    return vec4i(0);
}

fn lattice_edit_column(section:vec4i,key:i32) -> vec4i {
    if section.w==0 { return lattice_find_edit(key,section.y,section.z); }
    let word=u32(lattice_edits[section.w+(key>>3u)][(key>>1u)&3]);
    let header=(word>>u32(16*(key&1)))&65535u;
    if header==0u { return vec4i(0); }
    return lattice_edits[section.y+i32(header)-1];
}

fn lattice_edit_hit(edit:vec4i,y:f32,end_y:f32,t:f32,end:f32,slope:f32,face:u32) -> LatticeHit {
    var hit=lattice_miss(-1.);
    var prev=vec3i(0);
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
        if lo>max(y,end_y) {break;}
        let hi=f32(run.y)*.0625;
        var distance=-1.;
        var side=face;
        if y>=lo && y<hi {
            distance=t;
        } else if slope<0. && y>=hi && end_y<=hi {
            distance=clamp((hi-lattice_view.eye.y)/slope,t,end);
            side=0u;
        } else if slope>0. && y<lo && end_y>=lo {
            distance=clamp((lo-lattice_view.eye.y)/slope,t,end);
            side=5u;
        }
        if distance>=0. && (hit.t<0. || distance<hit.t) {
            let mat=u32(run.z);
            let bed=select(mat,u32(prev.z),i>0 && prev.y==run.x);
            hit=LatticeHit(distance,side|8u,mat,bed,hi-lo);
            if distance==t || slope>=0. {return hit;}
        }
        prev=run;
    }
    return hit;
}

// Exact 4-by-4 roof skips for patches with one material and one grass habitat.
fn lattice_dry_upper(node:u32,cover_cap:i32,weight:i32,sheltered:bool,heath:bool) -> i32 {
    let signed_height=(i32(node)<<24u)>>24u;
    // The dry patch has one nonnegative relief weight. Thus the signed
    // maximum stays conservative even if all columns have negative relief.
    let height=select(max(0,signed_height),signed_height,(LATTICE_DRY_TUNING&DRY_SIGNED_RELIEF)!=0u);
    var blade=i32((node>>24u)&15u);
    if (LATTICE_DRY_TUNING&DRY_SHELTERED_COVER)!=0u && sheltered {
        blade=i32(node>>28u);
        if heath {
            blade=min(4,(blade+1)>>1u);
        }
    }
    return lattice_relief_scale(height,weight)+select(cover_cap,min(cover_cap,blade),LATTICE_TIGHT_COVER);
}

fn lattice_dry_patch(direction:vec3f,broad:LatticeRay,tile_cell:vec2i,lo:f32,hi:f32,entry:u32,patch_flags:i32) -> LatticeHit {
    let side=i32(lattice_view.config.x)+1;
    let p=lattice_real_cell(broad,tile_cell);
    let vertex_index=p.x+side*p.y;
    let a=lattice_controls[vertex_index];
    let b=lattice_controls[vertex_index+1];
    let c=lattice_controls[vertex_index+side];
    let d=lattice_controls[vertex_index+side+1];
    let heights=lattice_control_heights(vec4i(a.x,b.x,c.x,d.x));
    let tile=u32(a.x)>>24u;
    let tags=vec4i(a.y,b.y,c.y,d.y);
    let materials=vec4u((tags>>vec4u(22u))&vec4i(15));

    let relief=a.y<0;
    let pure=materials.x;
    let single_weight=lattice_relief_weights(tags).x;
    let cold_bits=(tags>>vec4u(15))&vec4i(127);
    let heath=all(cold_bits>=vec4i(HEATH_COLD));
    let sheltered=heath || all((tags&vec4i(255))>=vec4i(WOODLAND_LITTER));
    let plant=flora_active() && (pure==1u || (pure==2u && heath));
    let cap=select(10,(patch_flags>>24u)&15,LATTICE_HABITAT_ROOFS);

    // The grid origin differs by an integer multiple of a patch width.
    // Keep the fine traversal and its integer crossings in patch coordinates.
    let native=LatticeRay(broad.origin*128.,(broad.base-tile_cell)*128,broad.velocity*128.,broad.inverse/128.,broad.sign,128);
    let first=vec2i(0);
    let last=vec2i(127);
    let base=p*128;
    let h=vec4f(heights)*.0625;
    let org=broad.origin+vec2f(broad.base-tile_cell);
    let mirrored=clamp(fma(vec2f(lo),broad.velocity,org),vec2f(0),vec2f(1));
    let uv=select(1.-mirrored,mirrored,broad.sign>vec2i(0));
    let duration=hi-lo;
    let coeff=vec3i(heights.y-heights.x,heights.z-heights.x,heights.w-heights.z-heights.y+heights.x);
    let safe=all(abs(heights-heights.x)<vec4i(32768));
    let curve=lattice_curve(h,uv,vec2f(broad.sign)*broad.velocity*duration);
    let margin=lattice_margin(h);
    let y0=fma(lo,direction.y,lattice_view.eye.y);
    let cover_cap=select(0,cap,plant);
    let weight=select(0,single_weight,relief);
    let upper=lattice_dry_upper(lattice_detail_node(tile,vec2i(0),7u),cover_cap,weight,sheltered,heath);
    let crossing=lattice_root_hit(curve+vec3f(margin+f32(upper)*.0625,0.,0.),y0,direction.y,duration);
    if crossing<0. {return lattice_miss(-1.);}
    if LATTICE_SCAN_PROOF {
        // The broad scan needs only a conservative rejection. Native
        // columns are still visited by the ordinary authoritative solver.
        return LatticeHit(crossing,0u,0u,0u,0.);
    }
    var t=max(lo,fma(crossing,duration,lo)-.003);
    var face=select(entry,0u,t>lo);
    var cell=clamp(lattice_cell_at(native,t),first,last);
    let diff=vec3f(y0,direction.y*duration,0.)-curve;
    let inv=1./duration;
    var initial_iteration=0u;
    if LATTICE_RESUME && lattice_resume_patch {
        initial_iteration=lattice_continuation.block_iteration;
        t=lattice_continuation.block_start;
        face=lattice_continuation.block_face;
        cell=lattice_continuation.cell-tile_cell*128;
    }
    var last_u=0.;
    var last_difference=0.;
    if (LATTICE_DRY_TUNING&DRY_REUSE_ENDPOINT)!=0u {
        last_u=clamp((t-lo)*inv,0.,1.);
        last_difference=fma(fma(diff.z,last_u,diff.y),last_u,diff.x);
    }
    for(var it=initial_iteration;it<258u;it++) {
        if LATTICE_QUEUE_BUDGET!=0u {
            if lattice_work==LATTICE_QUEUE_BUDGET {
                lattice_continuation.block_iteration=it;
                lattice_continuation.block_start=t;
                lattice_continuation.block_face=face;
                lattice_continuation.cell=cell+tile_cell*128;
                return lattice_miss(LATTICE_PENDING);
            }
            lattice_work+=1u;
        }
        let local=lattice_real_cell(native,cell);
        let edge=((cell>>vec2u(2u))+1)<<vec2u(2u);
        let exits=lattice_crossings(native,edge);
        let end=max(t,min(hi,min(exits.x,exits.y)));
        let node=lattice_detail_node(tile,local,2u);
        let roof=lattice_dry_upper(node,cover_cap,weight,sheltered,heath);
        let u=clamp((end-lo)*inv,0.,1.);
        var lowest=0.;
        if (LATTICE_DRY_TUNING&DRY_REUSE_ENDPOINT)!=0u {
            let difference=fma(fma(diff.z,u,diff.y),u,diff.x);
            let width=u-last_u;
            lowest=min(last_difference,difference)-.25*max(0.,diff.z)*width*width;
            last_u=u;
            last_difference=difference;
        } else {
            lowest=lattice_interval_min(diff,clamp((t-lo)*inv,0.,1.),u);
        }
        if lowest<=margin+f32(roof)*.0625 {
            for(var j=0u;j<10u;j++) {
                let q=lattice_real_cell(native,cell);
                let sides=lattice_crossings(native,cell+1);
                let stop=max(t,min(end,min(sides.x,sides.y)));
                if stop>t {
                    let world=base+q+lattice_view.origin.xy;
                    let code=lattice_detail_node(tile,q,0u);
                    let sample_q=2*q+1;
                    var bed=heights.x+(((coeff.x*sample_q.x+coeff.y*sample_q.y)*256+coeff.z*sample_q.x*sample_q.y)>>16u);
                    if !safe {bed=lattice_interpolate(heights,q);}
                    if relief {bed+=lattice_relief_scale((i32(code)<<24u)>>24u,single_weight);}
                    let ground=f32(bed)*.0625;
                    var blade=0u;
                    if plant {
                        blade=select(code>>24u,(code>>16u)&255u,sheltered);
                    }
                    var may_hit=true;
                    if (LATTICE_DRY_TUNING&DRY_REJECT_COLUMN)!=0u && direction.y<0. {
                        // Clumps and heath can only shorten the raw blade.
                        let potential=ground+f32(blade&15u)*.0625;
                        let y_end=fma(stop,direction.y,lattice_view.eye.y);
                        // Bound rounding in the original subtract/divide test.
                        let guard=max(.00001,(abs(lattice_view.eye.y)+abs(stop*direction.y)+abs(potential))*1e-6);
                        may_hit=potential>=y_end-guard;
                    }
                    if may_hit {
                        if plant {
                            let n=blade&15u;
                            if heath {blade=min(4u,(n+1u)>>1u);}
                            else if !sheltered && n>2u && flora_community(world,u32(lattice_view.origin.z))<=32 {blade=min(2u,(n+1u)>>2u);}
                        }
                        let height=ground+f32(blade&15u)*.0625;
                        let y=fma(t,direction.y,lattice_view.eye.y);
                        let top=(height-lattice_view.eye.y)/direction.y;
                        if (direction.y<0. && top<stop) || (direction.y>=0. && y<height) {
                            let top_hit=direction.y<0. && top>=t;
                            let hit_face=select(face,0u,top_hit);
                            var material=pure;
                            if blade!=0u && (hit_face==0u || y>=ground) {
                                material=select(5u,6u,(blade&16u)!=0u && (hit_face==0u || y>=height-.0625));
                            } else if hit_face!=0u {
                                if y<ground-.75 {material=3u;}
                                else if y<ground-.0625 {material=u32((tags[lattice_material_corner(q,world,materials)]>>26u)&15);}
                            }
                            let base_hit=LatticeHit(select(t,top,top_hit),hit_face,material,pure,0.);
                            if !KARST {return base_hit;}
                            let carved=gallery_hit(world,ground,t,stop,direction.y,base_hit);
                            if carved.t>=0. {return carved;}
                        }
                    }
                }
                if stop>=end {break;}
                cell=lattice_increment(cell,sides,stop);
                face=lattice_face_at(native,sides);
                t=stop;
            }
        }
        if end>=hi {return lattice_miss(-1.);}
        cell=lattice_advance(native,edge,exits,end);
        if any(cell>last) {return lattice_miss(-1.);}
        face=lattice_face_at(native,exits);
        t=end;
    }
    return lattice_miss(-2.);
}
// The bilinear numerator of the height difference fits a signed word
// when every corner differs from the first by less than 32768 cells.
fn lattice_patch_bed(heights: vec4i, coefficients: vec3i, local: vec2i, fits: bool) -> i32 {
    if !fits { return lattice_interpolate(heights, local); }
    let p = 2 * local + 1;
    let linear = (coefficients.x * p.x + coefficients.y * p.y) * 256;
    return heights.x + ((linear + coefficients.z * p.x * p.y) >> 16u);
}
// All four controls are sea. Bound shoal clipping by the highest bed.
// March in native cells, bounding every skipped column with the
// maximum wave slope. Resolve the bed and its pigment once, at first hit.
fn ocean_patch(ray:LatticeRay,base:vec2i,start:f32,stop:f32,entry:u32,dy:f32,
    heights:vec4i,materials:vec4u,subsurface:vec4u,local_wave:bool)->LatticeHit {
    var t=start;
    var face=entry;
    var cell=clamp(lattice_cell_at(ray,t),vec2i(0),vec2i(127));
    let slope=f32(lattice_view.ocean_grid.w)/65536.;
    let closing=max(0.,-dy)*16.+slope*max(ray.velocity.x,ray.velocity.y);
    let min_depth=-max(max(heights.x,heights.y),max(heights.z,heights.w));
    let min_cap=(min_depth-1)/3;
    // The local solver can change abruptly between adjacent columns.
    // Add its full maximum crest to the analytical skip bound.
    let extra=select(0.,lattice_view.wave_grade.z*16.,local_wave);
    for(var i=0;i<260;i++) {
        let local=lattice_real_cell(ray,cell);
        let world=base+local+lattice_view.origin.xy;
        let h=ocean_fixed(world);
        let y=fma(t,dy,lattice_view.eye.y);
        var level=(h+524288)>>20u;
        if abs(level)>min_cap {
            let cap=(-lattice_interpolate(heights,local)-1)/3;
            level=select(clamp(level,-cap,cap),shoal_level(level,cap,256),coastal());
        }
        if local_wave {level+=voxel_water_delta(base+local);}
        let height=f32(level)*.0625;
        let exits=lattice_crossings(ray,cell+1);
        let end=min(stop,min(exits.x,exits.y));
        if end>t && min(y,fma(end,dy,lattice_view.eye.y))<=height+.002 {
            let cross_t=(height-lattice_view.eye.y)/min(dy,-1e-16);
            if (dy<0. && cross_t<end) || (dy>=0. && y<height) {
                let top=dy<0. && cross_t>=t;
                let corner=lattice_material_corner(local,world,materials);
                let bed=lattice_bed_surface(world,materials[corner],subsurface[corner],true);
                let floor_y=f32(lattice_interpolate(heights,local))*.0625;
                return LatticeHit(select(t,cross_t,top),select(face,0u,top),7u,bed,max(0.,select(y,height,top)-floor_y));
            }
        }
        if end>=stop {break;}
        // Account for one cell of horizontal phase uncertainty, half a
        // cell of vertical rounding, and the fixed-point sampler error.
        let gap=y*16.-max(f32(h)*(1./1048576.),-f32(min_cap))-.85-slope-extra;
        if gap>closing*(end-t+.002) {
            let safe=t+gap/max(closing,1e-8)-.001;
            if safe>=stop {break;}
            if safe>end {
                cell=clamp(lattice_cell_at(ray,safe),cell,vec2i(127));
                t=safe;
                face=0u;
                continue;
            }
        }
        cell=lattice_increment(cell,exits,end);
        if any(cell>vec2i(127)) {break;}
        face=lattice_face_at(ray,exits);
        t=end;
    }
    return lattice_miss(-1.);
}
fn lattice_patch_hit(direction:vec3f,broad:LatticeRay,tile_cell:vec2i,lo:f32,hi:f32,entry:u32,patch_flags:i32,dry_only:bool) -> LatticeHit {
    if (LATTICE_DRY_TUNING&DRY_PACKED_CLASS)!=0u && dry_only {
        if (patch_flags&(WET_ROOF|(1<<30u)))!=0 {
            return LatticeHit(-3.,0u,0u,0u,lo);
        }
        if LATTICE_DETAIL && (patch_flags&select(DRY_HOMOGENEOUS,DRY_UNIFORM_HABITAT,flora_active()))!=0 {
            return lattice_dry_patch(direction,broad,tile_cell,lo,hi,entry,patch_flags);
        }
    }
    let side=i32(lattice_view.config.x)+1;
    let p=lattice_real_cell(broad,tile_cell);
    let vertex_index=p.x+side*p.y;
    let a=lattice_controls[vertex_index];
    let b=lattice_controls[vertex_index+1];
    let c=lattice_controls[vertex_index+side];
    let d=lattice_controls[vertex_index+side+1];
    let heights=lattice_control_heights(vec4i(a.x,b.x,c.x,d.x));
    let tile=u32(a.x)>>24u;
    let tags=vec4i(a.y,b.y,c.y,d.y);
    let materials=vec4u((tags>>vec4u(22u))&vec4i(15));
    let relief_weights=lattice_relief_weights(tags);
    let max_weight=max(max(relief_weights.x,relief_weights.y),max(relief_weights.z,relief_weights.w));
    let subsurface=vec4u((tags>>vec4u(26u))&vec4i(15));
    let source_wet=((a.y|b.y|c.y|d.y)&(1i<<30u))!=0;
    let source_edited=(patch_flags&(1i<<30u))!=0;
    if (LATTICE_DRY_TUNING&DRY_PACKED_CLASS)==0u && dry_only && (source_wet || source_edited) {
        // Earlier intervals have already been proved empty. Preserve enough
        // lead-in for the general traversal to recover the entry face.
        return LatticeHit(-3.,0u,0u,0u,lo);
    }
    let cbits=(tags>>vec4u(15))&vec4i(127);
    let wbits=tags&vec4i(255);
    let all_cold=all(cbits>=vec4i(HEATH_COLD));
    let all_warm=all(cbits<vec4i(HEATH_COLD));
    let single_habitat=all_cold || (all_warm && (all(wbits>=vec4i(WOODLAND_LITTER)) || all(wbits<vec4i(WOODLAND_LITTER))));
    if (LATTICE_DRY_TUNING&DRY_PACKED_CLASS)==0u && dry_only && LATTICE_DETAIL && all(materials==vec4u(materials.x)) &&
       (!flora_active() || (materials.x!=1u && materials.x!=2u) || single_habitat) {return lattice_dry_patch(direction,broad,tile_cell,lo,hi,entry,patch_flags);}
    let wet=!dry_only && source_wet;
    let fall=lattice_fall_slot(p,patch_flags);
    let local_wave=wet && voxel_water_overlap(p*LATTICE_WIDTH,(p+1)*LATTICE_WIDTH);
    let edited=!dry_only && source_edited;
    let relief=a.y<0;
    let heads=lattice_heads(tags,heights);
    let sea=wet && lattice_view.ocean_grid.z>0 && any(heads<=vec4i(0)) && any(heads>=vec4i(0));
    let wave_patch=local_wave || sea;
    let h=vec4f(heights)*.0625;
    let relative_origin=broad.origin+vec2f(broad.base-tile_cell);
    let mirror=clamp(fma(vec2f(lo),broad.velocity,relative_origin),vec2f(0.),vec2f(1.));
    let uv=select(1.-mirror,mirror,broad.sign>vec2i(0));
    let duration=hi-lo;
    let y=fma(lo,direction.y,lattice_view.eye.y);
    let line=vec3f(y,direction.y*duration,0.);
    let dh=vec2f(broad.sign)*broad.velocity*duration;
    let delta=heights-heights.x;
    let fast_bed=all(abs(delta)<vec4i(32768));
    let coef=vec3i(delta.y,delta.z,delta.w-delta.z-delta.y);
    let carrier=lattice_curve(h,uv,dh);
    let carrier_margin=lattice_margin(h);
    let head_heights=vec4f(heads)*.0625;
    var head=vec3f(0.);
    var head_margin=0.;
    if wet {
        head=lattice_curve(head_heights,uv,dh);
        head_margin=lattice_margin(head_heights)+select(0.,lattice_view.wave_grade.z,local_wave)+select(0.,ocean_extent(),sea);
    }
    let detailed=LATTICE_DETAIL && relief;
    let wet_controls=(tags&vec4i(1<<30))!=vec4i(0);
    let ecology=select(tags,vec4i(0),wet_controls);
    let cold_controls=(ecology>>vec4u(15u))&vec4i(127);
    let woodland_controls=ecology&vec4i(255);
    let cold_tile=any(cold_controls>=vec4i(HEATH_COLD));
    let cover=flora_active() && (any(materials==vec4u(1u)) ||
        (cold_tile && any(materials==vec4u(2u))));
    let cover_cap=select(0,select(10,(patch_flags>>24u)&15,LATTICE_HABITAT_ROOFS),cover);

    var t=lo;
    var face=entry;
    var edits=vec4i(0);
    if edited {
        edits=lattice_find_edit(p.x+p.y*(side-1),1,lattice_edits[0].x);
    } else {
        var margin=carrier_margin+select(0.,.1875,relief)+f32(cover_cap)*.0625;
        if detailed {
            margin=carrier_margin+f32(lattice_detail_upper(lattice_detail_node(tile,vec2i(0),7u),cover_cap,max_weight))*.0625;
        }
        var crossing=lattice_root_hit(carrier+vec3f(margin,0.,0.),y,direction.y,duration);
        if wet {
            let water=lattice_root_hit(head+vec3f(head_margin,0.,0.),y,direction.y,duration);
            if water>=0. && (crossing<0. || water<crossing) {crossing=water;}
        }
        if crossing<0. {return lattice_miss(-1.);}
        if LATTICE_SCAN_PROOF {return LatticeHit(crossing,0u,0u,0u,0.);}
        t=max(lo,fma(crossing,duration,lo)-.003);
        if t>lo {face=0u;}
    }
    let native=LatticeRay(broad.origin*f32(LATTICE_WIDTH),(broad.base-tile_cell)*LATTICE_WIDTH,broad.velocity*f32(LATTICE_WIDTH),
                   broad.inverse/f32(LATTICE_WIDTH),broad.sign,LATTICE_WIDTH);
    let first=vec2i(0);
    let last=vec2i(LATTICE_WIDTH-1);
    let base=p*LATTICE_WIDTH;
    let extra_depth=select(0.,lattice_view.wave_grade.w,local_wave);
    if sea && !surf_overlap(base,base+128) && !edited && fall==0 && LATTICE_DETAIL && max_weight==0
        && all(heads==vec4i(0)) && all(heights<vec4i(0))
        && (!local_wave || all(vec4f(heights)*.0625 < vec4f(-3.*ocean_extent()-extra_depth-.0625)))
        && all(vec4f(heights)*.0625<vec4f(min(y,max(fma(hi,direction.y,lattice_view.eye.y),-ocean_extent()-extra_depth))-.005)) {
        return ocean_patch(native,base,t,hi,face,direction.y,heights,materials,subsurface,local_wave);
    }
    var cell=clamp(lattice_cell_at(native,t),first,last);
    var last_block=vec2i(-1);
    // Try the flat exact DDA for very short candidate intervals. Its
    // answers are identical and it avoids loading any child bounds.
    let horizontal_work=(hi-t)*(native.velocity.x+native.velocity.y);
    let hierarchy=detailed && !edited && LATTICE_DETAIL_STEP>0u && horizontal_work>5.;
    let difference=line-carrier;
    let inverse_duration=1./duration;
    let water_difference=line-head;
    let step=max(1u,LATTICE_DETAIL_STEP);
    let highest=6u;
    var level=select(0u,highest,hierarchy);
    for (var i=0u;i<2048u;i+=1u) {
        // The one-metre relief band is bilinear between these knots. Bound
        // it once over the block, then add the maximum of the finer band.
        // The quadratic carrier bound can skip the entire block or narrow
        // its entry before the same exact native DDA.
        if LATTICE_EDIT_CLEARANCE && edits.w>0 && horizontal_work>5. {
            let shift=vec2u(LATTICE_EDIT_BLOCK_SHIFT);
            let block=cell>>shift;
            if any(block!=last_block) {
                last_block=block;
                let canonical=lattice_real_cell(native,cell)>>shift;
                let stride=LATTICE_WIDTH>>LATTICE_EDIT_BLOCK_SHIFT;
                let bounds=lattice_edits[edits.w+2048+canonical.x+stride*canonical.y];
                let edge=(block+1)<<shift;
                let outgoing=lattice_crossings(native,edge);
                let end=min(hi,min(outgoing.x,outgoing.y));
                let y0=fma(t,direction.y,lattice_view.eye.y);
                let y1=fma(end,direction.y,lattice_view.eye.y);
                let low=min(y0,y1)-.002;
                let high=max(y0,y1)+.002;
                let clear=low>f32(bounds.x)*.0625 || (low>f32(bounds.y)*.0625 && high<f32(bounds.z)*.0625);
                // A moved wave only invalidates a clearance proof where this
                // ray segment can cross a changed native water cell.
                if clear && (!wave_patch || !voxel_water_slab(
                    base+(canonical<<shift),base+((canonical+1)<<shift),y0,y1)) {
                    if end>=hi {return lattice_miss(-1.);}
                    cell=lattice_advance(native,edge,outgoing,end);
                    if any(cell<first)||any(cell>last) {return lattice_miss(-1.);}
                    // The non-exiting block axis may cross a *native* face
                    // at the very same instant. Native DDA gives X that tie.
                    let enter_x=lattice_crossings(native,cell).x==end;
                    face=select(select(4u,3u,native.sign.y>0),select(2u,1u,native.sign.x>0),enter_x);
                    t=end;
                    continue;
                }
            }
        }
        if LATTICE_RELIEF_BOUNDS && !LATTICE_DETAIL && relief && !wet && !edited {
            let block=cell>>vec2u(4u);
            if any(block!=last_block) {
                last_block=block;
                let edge=(block+1)<<vec2u(4u);
                let block_out=lattice_crossings(native,edge);
                let block_end=min(hi,min(block_out.x,block_out.y));
                let span=block_end-t;
                if span>.24 {
                    let s=clamp(fma(vec2f(t),broad.velocity,relative_origin),vec2f(0.),vec2f(1.));
                    let q=select(1.-s,s,broad.sign>vec2i(0));
                    let dir=vec2f(broad.sign)*broad.velocity;
                    let roof=lattice_relief_cap(base+lattice_real_cell(native,cell)+lattice_view.origin.xy);
                    let curve=lattice_curve(h,q,dir*span);
                    let height=fma(t,direction.y,lattice_view.eye.y);
                    let crossing=lattice_root_hit(curve+vec3f(lattice_margin(h)+roof,0.,0.),height,direction.y,span);
                    if crossing<0. {
                        if block_end>=hi {return lattice_miss(-1.);}
                        cell=lattice_advance(native,edge,block_out,block_end);
                        if any(cell<first)||any(cell>last) {return lattice_miss(-1.);}
                        face=lattice_face_at(native,block_out);
                        t=block_end;
                        continue;
                    }
                    let later=max(t,fma(crossing,span,t)-.003);
                    if later>t {
                        cell=clamp(lattice_cell_at(native,later),cell,edge-1);
                        face=0u;
                        t=later;
                    }
                }
            }
        }
        let local=lattice_real_cell(native,cell);
        let edge=((cell>>vec2u(level))+1)<<vec2u(level);
        let outgoing=lattice_crossings(native,edge);
        let end=max(t,min(hi,min(outgoing.x,outgoing.y)));
        if end>t && level>0u {
            let a=clamp((t-lo)*inverse_duration,0.,1.);
            let b=clamp((end-lo)*inverse_duration,a,1.);
            let node=lattice_detail_node(tile,local,level);
            let upper=carrier_margin+f32(lattice_detail_upper(node,cover_cap,max_weight))*.0625;
            let ground_possible=lattice_interval_min(difference,a,b)<=upper;
            var water_possible=false;
            if wet {
                water_possible=lattice_interval_min(water_difference,a,b)<=head_margin;
            }
            if ground_possible || water_possible {
                if LATTICE_LOCAL_LEAP && !wet && direction.y < .25 {
                    let at_entry=fma(fma(difference.z,a,difference.y),a,difference.x);
                    // The quadratic's fastest descent on this subinterval
                    // bounds how far the ray can move before reaching its roof.
                    let gap=at_entry-upper;
                    let drift=-min(fma(2.*difference.z,a,difference.y),fma(2.*difference.z,b,difference.y));
                    if gap>.002 && drift>.00001 {
                        let step_m=(gap-.002)/drift*duration;
                        let later=min(end-.003,t+step_m);
                        if later-t>.125 {
                            cell=clamp(lattice_cell_at(native,later),cell,edge-1);
                            face=0u;
                            t=later;
                        }
                    }
                }
                level-=min(step,level);
                continue;
            }
        }
        if end>t && level==0u {
            let y=fma(t,direction.y,lattice_view.eye.y);
            let end_y=fma(end,direction.y,lattice_view.eye.y);
            var edit=vec4i(0);
            if edited {
                let key=local.x+local.y*LATTICE_WIDTH;
                edit=lattice_edit_column(edits,key);
            }
            if edit.y>0 {
                let hit=lattice_edit_hit(edit,y,end_y,t,end,direction.y,face);
                if hit.t>=0. {return hit;}
            } else if edit.y==0 {
                let column_cell=base+local;
                let world=column_cell+lattice_view.origin.xy;
                var known_base=0;
                var known_bed=0;
                var known_sample=0u;
                var possible=true;
                if LATTICE_DETAIL && dry_only {
                    known_base=lattice_patch_bed(heights,coef,local,fast_bed);
                    known_bed=known_base;
                    if relief || cover {
                        known_sample=lattice_detail_node(tile,local,0u);
                        if relief {known_bed+=lattice_relief_scale((i32(known_sample)<<24u)>>24u,lattice_small(relief_weights,local));}
                    }
                    // Material, habitat and community can only shorten the
                    // taller of the two raw cover heights. Test that ceiling
                    // with the same endpoint convention as the final hit.
                    let max_blade=select(0u,max((known_sample>>16u)&15u,known_sample>>24u&15u),cover);
                    let roof=f32(known_bed)*.0625+f32(max_blade)*.0625;
                    if direction.y<0. {possible=((roof-lattice_view.eye.y)/direction.y)<end;}
                    else {possible=y<roof;}
                }
                if possible {
                    let corner=lattice_material_corner(local,world,materials);
                    let heath=cover && cold_tile && lattice_small(cold_controls,local)>=HEATH_COLD;
                    let grass_here=cover && (materials[corner]==1u || (heath && materials[corner]==2u));
                    var ground=0.;
                    var height=0.;
                    var water=0.;
                    var grass_code=0u;
                    var rest_head=0;
                    var open_fall=false;
                    if LATTICE_DETAIL {
                        var bed_carrier=known_base;
                        if !dry_only {bed_carrier=lattice_patch_bed(heights,coef,local,fast_bed);}
                        var bed=bed_carrier;
                        if relief || grass_here {
                            var sample=known_sample;
                            if !dry_only {sample=lattice_detail_node(tile,local,0u);}
                            if dry_only {bed=known_bed;}
                            else if relief {bed+=lattice_relief_scale((i32(sample)<<24u)>>24u,lattice_small(relief_weights,local));}
                            if grass_here {
                                let sheltered=heath || (any(woodland_controls>=vec4i(WOODLAND_LITTER)) &&
                                    lattice_small(woodland_controls,local)>=WOODLAND_LITTER);
                                grass_code=select(sample>>24u,(sample>>16u)&255u,sheltered);
                                let blade_height=grass_code&15u;
                                if heath {
                                    grass_code=min(4u,(blade_height+1u)>>1u);
                                } else if !sheltered && blade_height>2u
                                    && min(y,end_y)<=f32(bed+i32(blade_height))*.0625 {
                                    var wet_margin=0;
                                    if wet {
                                        wet_margin=lattice_small(select(vec4i(0),vec4i(255),wet_controls),local);
                                    }
                                    if wet_margin<FLORA_WET_MARGIN && flora_community(world,u32(lattice_view.origin.z))<=32 {
                                        grass_code=min(2u,(blade_height+1u)>>2u);
                                    }
                                }
                            }
                        }
                        if wet {
                            let head=lattice_interpolate(heads,local);
                            if head>bed_carrier {bed=min(bed,head-1);}
                            rest_head=head;
                            open_fall=lattice_fall_open(fall,column_cell,head);
                        }
                        ground=f32(bed)*.0625;
                        height=ground;
                    } else {
                        ground=lattice_exact_height(heights,local,world,y,min(y,end_y),relief);
                        height=ground;
                        if wet {
                            ground=lattice_exact_height(heights,local,world,INF,-INF,relief);
                            rest_head=lattice_interpolate(heads,local);
                            open_fall=lattice_fall_open(fall,column_cell,rest_head);
                        }
                    }
                    if wet && !open_fall {
                        var top=max(i32(ground*16.),rest_head);
                        if wave_patch || (rest_head==0 && surf_owns(column_cell,i32(ground*16.))) {
                            top=water_top(column_cell,i32(ground*16.),rest_head,local,heads,tags);
                        }
                        height=f32(top)*.0625;
                        water=height-ground;
                    }
                    if water>0. {grass_code=0u;}
                    height+=f32(grass_code&15u)*.0625;
                    var distance=-1.;
                    var hit_face=face;
                    if direction.y<0. {
                        let crossing=(height-lattice_view.eye.y)/direction.y;
                        if crossing<end {
                            distance=max(t,crossing);
                            hit_face=select(0u,face,crossing<t);
                        }
                    } else if y<height {
                        distance=t;
                    }
                    if distance>=0. {
                        let bed=lattice_bed_surface(world,materials[corner],subsurface[corner],water>0.);
                        var material=bed;
                        if grass_code!=0u && (hit_face==0u || y>=ground) {
                            let bloom=(grass_code&16u)!=0u && (hit_face==0u || y>=height-.0625);
                            material=select(5u,6u,bloom);
                        } else if water>0. && (hit_face==0u || y>=height-water) {
                            material=7u;
                        } else if hit_face!=0u {
                            var actual=ground;
                            if !LATTICE_DETAIL && !wet {actual=lattice_exact_height(heights,local,world,INF,-INF,relief);}
                            if y<actual-.75 {material=3u;}
                            else if y<actual-.0625 {material=subsurface[corner];}
                        }
                        let depth=select(water,max(0.,y-(height-water)),hit_face!=0u);
                        let base_hit=LatticeHit(distance,hit_face,material,bed,depth);
                        if !KARST || water>0. || (wet && !open_fall && rest_head>i32(ground*16.)) {return base_hit;}
                        let carved=gallery_hit(world,ground,t,end,direction.y,base_hit);
                        if carved.t>=0. {return carved;}
                    }
                }
            }
        }
        if end>=hi {return lattice_miss(-1.);}
        var next=lattice_increment(cell,outgoing,end);
        if level>0u {next=lattice_advance(native,edge,outgoing,end);}
        if any(next<first)||any(next>last) {return lattice_miss(-1.);}
        if hierarchy {
            let changed=u32((next.x^cell.x)|(next.y^cell.y));
            if changed==0u {return lattice_miss(-2.);}
            let sibling=firstLeadingBit(changed);
            // The next dry cell may restart below its common ancestor.
            // Its global DDA coordinates still visit every crossed native cell.
            let rounding = select(step - 1u, 0u, dry_only);
            level = min(highest, ((sibling + rounding) / step) * step);
        }
        face=lattice_face_at(native,outgoing);
        t=end;
        cell=next;
    }
    return lattice_miss(-2.);
}

override LATTICE_BROAD_ONLY:bool=false;
override LATTICE_BROAD_RESUME:bool=false;
// The scan and refinement use the same hit buffer, so no additional
// full-resolution allocation is needed. A positive intermediate word stores
// the exact entry distance and a packed native-window address and face.
var<private> lattice_broad_state:vec2u;

override LATTICE_SCAN_PATCHES:bool=false;
override LATTICE_SCAN_PROOF:bool=false;
override LATTICE_LONG_SCAN_RESUME:bool=false;
override LATTICE_CONTINUE_PATCHES:bool=false;
var<private> lattice_patch_records:array<vec2u,2>;
var<private> lattice_patch_count:u32;
const LATTICE_PATCH_MARKER=0x80000000u;
// The original visibility distances fit inside this consecutive span of
// float bit patterns. Its offset takes 28 bits, leaving one extra counter
// bit and a reserved tag. There is no distance rounding.
const LATTICE_LONG_TAG=0xe0000000u;
const LATTICE_DISTANCE_BASE=0x3c000000u;
const LATTICE_DISTANCE_MASK=0x0fffffffu;
// Keep the tagged word finite and negative for the candidate pass.
const LATTICE_DISTANCE_LIMIT=0x0f800000u;
var<private> lattice_long_scan_record:vec2u;
var<private> lattice_long_resume:bool;
var<private> lattice_resume_iteration_high:u32;

fn lattice_broad_ray(direction:vec3f)->LatticeRay {
    let side=i32(lattice_view.config.x);
    let sign=select(vec2i(-1),vec2i(1),direction.xz>=vec2f(0.));
    let speed=abs(direction.xz)*(16./f32(LATTICE_WIDTH));
    // Subtract integer grid addresses before converting to f32. A window
    // can span 262,144 native cells, which would otherwise lose enough phase
    // to skip a genuine first hit near a grazing edge or a corner.
    let tile=lattice_view.eye_cell.xy/LATTICE_WIDTH;
    let fraction=(vec2f(lattice_view.eye_cell.xy%LATTICE_WIDTH)+lattice_view.eye_fraction.xy)/f32(LATTICE_WIDTH);
    let base=select(vec2i(side)-tile,tile,sign>vec2i(0));
    let origin=vec2f(sign)*fraction;
    return LatticeRay(origin,base,speed,select(1./speed,vec2f(INF),speed==vec2f(0.)),sign,side);
}

fn lattice_trace(direction:vec3f,start:f32,far:f32,dry_only:bool)->LatticeHit {
    let ray=lattice_broad_ray(direction);
    let sign=ray.sign;
    let side=ray.limit;
    let root=lattice_view.config.y;
    var t=max(.025,start);
    if t>=far {return lattice_miss(-1.);}
    var leaf=clamp(lattice_cell_at(ray,t),vec2i(0),vec2i(side-1));
    var mip=4u;
    var entry=0u;
    let descending=direction.y<0.;
    var initial_iteration=0u;
    if LATTICE_BROAD_RESUME && bitcast<f32>(lattice_broad_state.x)>=0. {
        let packed=lattice_broad_state.y;
        t=bitcast<f32>(lattice_broad_state.x);
        leaf=vec2i(i32(packed&2047u),i32((packed>>11u)&2047u));
        mip=0u;
        entry=(packed>>22u)&7u;
        initial_iteration=(packed>>25u)|lattice_resume_iteration_high;
    }
    if LATTICE_RESUME {
        initial_iteration=lattice_continuation.outer_iteration;
        t=lattice_continuation.tile_start;
        leaf=lattice_continuation.tile;
        mip=0u;
        entry=lattice_continuation.tile_face;
        lattice_resume_patch=true;
    }
    let skip_tested_patch=LATTICE_CONTINUE_PATCHES && !lattice_long_resume
        && bitcast<f32>(lattice_broad_state.x)>=0.;
    for (var i=initial_iteration;i<8192u;i+=1u) {
        let edge=((leaf>>vec2u(mip))+1)<<vec2u(mip);
        let outgoing=lattice_crossings(ray,edge);
        let end=max(t,min(far,min(outgoing.x,outgoing.y)));
        let n=side>>mip;
        let index=select(vec2i(n-1)-(leaf>>vec2u(mip)),leaf>>vec2u(mip),sign>vec2i(0));
        let offset=(4*n*n-1)/3-n*n;
        let packed=lattice_roofs[offset+index.y*n+index.x];
        let world_tile=index*(LATTICE_WIDTH<<mip);
        let roof=voxel_water_roof(f32(select(packed,(packed<<8u)>>8u,mip==0u))*.0625,
            world_tile,world_tile+(LATTICE_WIDTH<<mip))+.003;
        if end>t && fma(select(t,end,descending),direction.y,lattice_view.eye.y)<=roof {
            if mip==0u {
                if LATTICE_BROAD_ONLY {
                    // Longer sweeps retain the original iteration budget by
                    // restarting from the original prefix in the second pass.
                    if i>=128u {return lattice_miss(-5.);}
                    return LatticeHit(t,entry,u32(leaf.x),u32(leaf.y),f32(i));
                }
                if LATTICE_SCAN_PATCHES {
                    // Save the same grid state and iteration counter that
                    // the complete traversal would have used at this leaf.
                    // The same root test used by the native solver can
                    // discard an empty patch before it consumes a candidate.
                    // Water and edited columns keep their usual repair path.
                    let empty=LATTICE_SCAN_PROOF && (packed&(WET_ROOF|(1<<30u)))==0 &&
                        lattice_patch_hit(direction,ray,leaf,t,end,entry,packed,dry_only).t== -1.;
                    if !empty {
                        let state=u32(leaf.x)|(u32(leaf.y)<<11u)|(entry<<22u)|(i<<25u);
                        if i>=64u {
                            let offset=bitcast<u32>(t)-LATTICE_DISTANCE_BASE;
                            if LATTICE_SCAN_PROOF && lattice_patch_count==0u && i<256u && offset<LATTICE_DISTANCE_LIMIT {
                                // Everything before this patch was proved clear.
                                // Preserve its exact distance and full counter.
                                lattice_long_scan_record=vec2u(LATTICE_LONG_TAG|((i>>7u)<<28u)|offset,state);
                            }
                            return lattice_miss(-5.);
                        }
                        lattice_patch_records[lattice_patch_count]=vec2u(bitcast<u32>(t),state);
                        lattice_patch_count+=1u;
                        if lattice_patch_count==2u {return lattice_miss(-1.);}
                    }
                } else if !skip_tested_patch || i!=initial_iteration {
                    let hit=lattice_patch_hit(direction,ray,leaf,t,end,entry,packed,dry_only);
                    if LATTICE_RESUME {
                        lattice_resume_patch=false;
                    }
                    if LATTICE_QUEUE_BUDGET!=0u && hit.t==LATTICE_PENDING {
                        lattice_continuation.outer_iteration=i;
                        lattice_continuation.tile_start=t;
                        lattice_continuation.tile=leaf;
                        lattice_continuation.tile_face=entry;
                    }
                    if hit.t!=-1. {return hit;}
                }
            } else {
                let low=edge-(1i<<mip);
                mip-=min(mip,2u);
                if descending {
                    let later=clamp((roof-lattice_view.eye.y)/direction.y,t,end);
                    if later>t && later<end {
                        leaf=clamp(lattice_cell_at(ray,later),low,edge-1);
                        t=later;
                        entry=0u;
                    }
                }
                continue;
            }
        }
        if end>=far {return lattice_miss(-1.);}
        var next=lattice_increment(leaf,outgoing,end);
        if mip>0u {next=lattice_advance(ray,edge,outgoing,end);}
        if any(next>=vec2i(side)) {return lattice_miss(-2.);}
        let changed=u32((next.x^leaf.x)|(next.y^leaf.y));
        if changed==0u {return lattice_miss(-2.);}
        // Each newly entered sibling can be queried directly.
        mip=min(root,(firstLeadingBit(changed)+1u)&0xfffffffeu);
        t=end;
        leaf=next;
        entry=lattice_face_at(ray,outgoing);
    }
    return lattice_miss(-2.);
}


fn lattice_wave_reuse(pixel:vec2u) -> bool {
    let rect=lattice_view.visibility_edits;
    return lattice_view.visibility_water_min.w>.5 && (any(pixel<rect.xy) || any(pixel>=rect.zw));
}

fn lattice_prefix(pixel:vec2u) -> f32 {
    let tiles=(view.size.xy+LATTICE_BEAM_WIDTH-1u)/LATTICE_BEAM_WIDTH;
    let tile=pixel/LATTICE_BEAM_WIDTH;
    return lattice_read_prefix[tile.y*tiles.x+tile.x];
}

fn lattice_compute_fits() -> bool {
    return view.size.x*view.size.y<=u32(lattice_view.eye_fraction.z);
}

// For a moving cockpit, the opaque airframe is rasterized before traversal.
@group(0) @binding(54) var airframe_depth:texture_depth_2d;

@compute @workgroup_size(8,8)
fn lattice_copy_airframe(@builtin(global_invocation_id) id:vec3u) {
    let size=textureDimensions(airframe_depth);
    if all(id.xy<size) {
        lattice_write_hits[id.y*size.x+id.x]=vec2u(bitcast<u32>(textureLoad(airframe_depth,vec2i(id.xy),0)),0u);
    }
}

fn lattice_trace_limit(pixel:vec2u,scale:f32)->f32 {
    if !LATTICE_AIRFRAME {return view.eye.w;}
    let prior=bitcast<f32>(lattice_write_hits[pixel.y*view.size.x+pixel.x].x);
    if prior>=1. {return view.eye.w;}
    let padded=min(1.,bitcast<f32>(bitcast<u32>(prior)+8u));
    let metres=NEAR*view.eye.w/max(NEAR,view.eye.w-padded*(view.eye.w-NEAR));
    return min(view.eye.w,(metres*1.0001+.01)*scale);
}

fn lattice_store_primary(pixel:vec2u,hit:LatticeHit,limit:f32) {
    var result=lattice_encode_hit(hit);
    if LATTICE_AIRFRAME && hit.t== -1. && limit<view.eye.w {
        // Negative terrain distance. Plants can still use the opaque blocker.
        result=vec2u(bitcast<u32>(-4.),bitcast<u32>(limit));
    }
    lattice_write_hits[pixel.y*view.size.x+pixel.x]=result;
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn lattice_visibility(@builtin(global_invocation_id) invocation:vec3u) {
    let id=vec3u(invocation.xy+lattice_view.visibility_rect.xy,invocation.z);
    if any(id.xy>=lattice_view.visibility_rect.zw) {return;}
    let idx=id.y*view.size.x+id.x;
    if LATTICE_BROAD_RESUME {
        lattice_broad_state=lattice_write_hits[idx];
        let previous=bitcast<f32>(lattice_broad_state.x);
        if LATTICE_CONTINUE_PATCHES {
            if previous>=0. {return;}
            if LATTICE_LONG_SCAN_RESUME && (lattice_broad_state.x&LATTICE_LONG_TAG)==LATTICE_LONG_TAG {
                lattice_long_resume=true;
                lattice_resume_iteration_high=((lattice_broad_state.x>>28u)&1u)<<7u;
                lattice_broad_state.x=LATTICE_DISTANCE_BASE+(lattice_broad_state.x&LATTICE_DISTANCE_MASK);
            } else if (lattice_broad_state.y&LATTICE_PATCH_MARKER)!=0u {
                lattice_broad_state &= vec2u(~LATTICE_PATCH_MARKER);
            } else if previous!= -5. {
                // This pixel has a complete result, including the pending
                // wet/edit marker consumed by the normal repair pass.
                return;
            }
        } else if previous== -1. || previous== -2. {return;}
    }
    let ray=screen_ray(id.xy);
    let scale=length(ray);
    var start=NEAR;
    if LATTICE_BEAMS && all(view.size.xy<=vec2u(LATTICE_BEAM_MAX_EXTENT)) {
        start=max(start,lattice_prefix(id.xy));
    }
    let limit=lattice_trace_limit(id.xy,scale);
    // Above the local cache the same conservative test applies. A ray
    // cannot change if the whole eye-to-hit segment lies to one side of
    // the union of the old and new displaced-water volumes.
    if !LATTICE_AIRFRAME && lattice_wave_reuse(id.xy) {
        let previous=bitcast<f32>(lattice_write_hits[idx].x);
        let end=(ray/scale)*select(limit,previous,previous>=0.);
        if any(max(end,vec3f(0.))<lattice_view.visibility_water_min.xyz) ||
           any(min(end,vec3f(0.))>lattice_view.visibility_water_max.xyz) {return;}
    }
    let hit=lattice_trace(ray/scale,start*scale,limit,LATTICE_SPLIT);
    if LATTICE_BROAD_ONLY && hit.t>=0. {
        let packed=hit.material | (hit.bed<<11u) | (hit.face<<22u) | (u32(hit.water_depth)<<25u);
        lattice_write_hits[idx]=vec2u(bitcast<u32>(hit.t),packed);
    } else {
        lattice_store_primary(id.xy,hit,limit);
    }
}

fn lattice_encode_hit(hit:LatticeHit)->vec2u {
    if hit.t == -3. {return vec2u(bitcast<u32>(hit.t),bitcast<u32>(hit.water_depth));}
    let wet_depth=u32(clamp(round(hit.water_depth*256.),0.,1048575.));
    let attributes=hit.face | (hit.material<<4u) | (hit.bed<<8u) | (wet_depth<<12u);
    return vec2u(bitcast<u32>(hit.t),attributes);
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn lattice_resolve(@builtin(global_invocation_id) invocation:vec3u) {
    let id=vec3u(invocation.xy+lattice_view.visibility_rect.xy,invocation.z);
    if any(id.xy>=lattice_view.visibility_rect.zw) {return;}
    let pixel=id.y*view.size.x+id.x;
    let prior=lattice_write_hits[pixel];
    if bitcast<f32>(prior.x)!=-3. {return;}
    let start=bitcast<f32>(prior.y)-.004;
    let direction=screen_ray(id.xy);
    let hit=lattice_trace(direction/length(direction),start,view.eye.w,false);
    lattice_write_hits[pixel]=lattice_encode_hit(hit);
}

// Use the area of the projected pixel. A grazing view stretches one
// axis of the footprint, so its longest axis is a poor filter width.
fn lattice_pixel_span(direction:vec3f, depth:f32, normal:vec3f) -> f32 {
    let inverse_length=inverseSqrt(max(1e-8,dot(direction,direction)));
    let incidence=max(.11,abs(dot(normal,direction))*inverse_length);
    return depth*view.up.w/incidence;
}

fn lattice_lighting_gradient(column:vec2i,uv:vec2f,h:vec4f,width:i32) -> vec2f {
    let index=column.x+width*column.y;
    var gradient=vec2f(mix(h.y-h.x,h.w-h.z,uv.y),mix(h.z-h.x,h.w-h.y,uv.x));
    // Bilinear heights join at control edges, but their derivatives do
    // not. Blend the one-sided derivatives to the same edge tangent.
    let right=uv.x>.5;
    let south=uv.y>.5;
    if abs(uv.x-.5)>.25 && select(column.x>0,column.x<width-2,right) {
        let neighbor=index+select(-1,2,right);
        let side=vec2f(lattice_control_heights(vec4i(
            lattice_controls[neighbor].x,lattice_controls[neighbor+width].x,0,0)).xy)*.0625;
        let border=select(h.xz,h.yw,right);
        let adjoining=select(border-side,side-border,right);
        gradient.x=mix(.5*(gradient.x+mix(adjoining.x,adjoining.y,uv.y)),gradient.x,
            smoothstep(0.,.25,min(uv.x,1.-uv.x)));
    }
    if abs(uv.y-.5)>.25 && select(column.y>0,column.y<width-2,south) {
        let neighbor=index+select(-width,2*width,south);
        let side=vec2f(lattice_control_heights(vec4i(
            lattice_controls[neighbor].x,lattice_controls[neighbor+1].x,0,0)).xy)*.0625;
        let border=select(h.xy,h.zw,south);
        let adjoining=select(border-side,side-border,south);
        gradient.y=mix(.5*(gradient.y+mix(adjoining.x,adjoining.y,uv.x)),gradient.y,
            smoothstep(0.,.25,min(uv.y,1.-uv.y)));
    }
    return gradient*.125;
}

fn lattice_detail_average(sample:vec2i, level:u32, owner:vec2i, control:vec2i) -> f32 {
    let side=LATTICE_WIDTH>>level;
    let last=i32(lattice_view.config.x)*side-1;
    let clamped=clamp(sample,vec2i(0),vec2i(last));
    let tile=clamped/side;
    var sample_control=control;
    if any(tile!=owner) {
        let width=i32(lattice_view.config.x)+1;
        sample_control=lattice_controls[tile.y*width+tile.x];
    }
    if sample_control.y>=0 {return 0.;}
    let node=lattice_detail_node(u32(sample_control.x)>>24u,(clamped%side)<<vec2u(level),level);
    return f32((i32(node)<<16u)>>24u);
}

fn lattice_detail_normal_gradient(position:vec2f,level:u32,owner:vec2i,control:vec2i) -> vec2f {
    let stride=f32(1u<<level);
    let q=position*(16./stride)-.5;
    let i=vec2i(floor(q));
    let uv=fract(q);
    let dx=vec2i(1,0);
    let dz=vec2i(0,1);
    let a=lattice_detail_average(i,level,owner,control);
    let b=lattice_detail_average(i+dx,level,owner,control);
    let c=lattice_detail_average(i+dz,level,owner,control);
    let d=lattice_detail_average(i+1,level,owner,control);
    var gradient=vec2f(mix(b-a,d-c,uv.y),mix(c-a,d-b,uv.x));
    if abs(uv.x-.5)>.25 {
        let right=uv.x>.5;
        let base=i+dx*select(-1,2,right);
        let side=vec2f(lattice_detail_average(base,level,owner,control),
                       lattice_detail_average(base+dz,level,owner,control));
        let border=select(vec2f(a,c),vec2f(b,d),right);
        let adjoining=select(border-side,side-border,right);
        gradient.x=mix(.5*(gradient.x+mix(adjoining.x,adjoining.y,uv.y)),gradient.x,
            smoothstep(0.,.25,min(uv.x,1.-uv.x)));
    }
    if abs(uv.y-.5)>.25 {
        let south=uv.y>.5;
        let base=i+dz*select(-1,2,south);
        let side=vec2f(lattice_detail_average(base,level,owner,control),
                       lattice_detail_average(base+dx,level,owner,control));
        let border=select(vec2f(a,b),vec2f(c,d),south);
        let adjoining=select(border-side,side-border,south);
        gradient.y=mix(.5*(gradient.y+mix(adjoining.x,adjoining.y,uv.x)),gradient.y,
            smoothstep(0.,.25,min(uv.y,1.-uv.y)));
    }
    return gradient/stride;
}

fn lattice_daylight(normal:vec3f,visibility:f32,openness:f32) -> vec3f {
    if native_view.sun.w<.5 {return rolling_light_irradiance(normal,visibility,openness);}
    return native_outdoor_light(normal,native_view.sun.xyz,native_view.sky.x,visibility,openness,native_view.tints.xy);
}

fn lattice_detail_light(slope:vec3f,face:vec3f,footprint:f32,visibility:f32,openness:f32) -> vec3f {
    let base=lattice_daylight(slope,visibility,openness);
    let face_light=lattice_daylight(face,visibility,openness);
    // Retain the same face cues at every camera position. Pixel coverage
    // contributes only a small extra contrast when a face is legible.
    let contrast=clamp((face_light-base)/max(base,vec3f(.001)),vec3f(-1.),vec3f(1.));
    let strength=.27*(1.-smoothstep(.042,.185,footprint));
    return base*(1.+contrast*strength);
}

// Texture is attached to the integer voxel, including on its side faces.
// Convert the horizontal offset before adding the window's world origin.

fn lattice_tundra_color(voxel:vec2i,vegetated:bool,low_grain:f32,relief_grain:f32,bank:f32)->vec3f {
    let community=.5+f32(flora_community(voxel,u32(lattice_view.origin.z)))/255.;
    let plant_patch=community+.19*low_grain+.08*relief_grain;
    let peat=vec3f(.145,.081,.048);
    let rust=vec3f(.364,.106,.041);
    let sedge=vec3f(.348,.245,.102);
    let lichen=vec3f(.289,.306,.189);
    let heath=mix(mix(peat,rust,smoothstep(.31,.51,plant_patch)),sedge,smoothstep(.56,.75,plant_patch));
    let mineral=mix(peat,lichen,smoothstep(.33,.64,plant_patch));
    let dry_cover=mix(mineral,heath,select(.31,.88,vegetated));
    let wet_cover=mix(vec3f(.104,.070,.043),vec3f(.335,.293,.103),
        smoothstep(.36,.64,plant_patch));
    let mat=mix(dry_cover,wet_cover,smoothstep(.025,.29,bank));
    return mat*(.91+.23*relief_grain+.25*low_grain);
}

fn lattice_material_cell(relative:vec3f,face:vec3f) -> vec3i {
    let offset=fma(relative.xz,vec2f(16.),lattice_view.eye_fraction.xy)-face.xz*.016;
    let xz=lattice_view.origin.xy+lattice_view.eye_cell.xy+vec2i(floor(offset));
    let y=i32(floor(fma(relative.y,16.,lattice_view.eye.y*16.)-face.y*.016));
    return vec3i(xz.x,y,xz.y);
}

// For cut faces use the same native interval lookup as the primary ray.
// Unedited columns contribute no extra occlusion. No filtered normal or
// distance-dependent weight participates in these local lighting probes.
fn cut_blocker(cell:vec3i) -> f32 {
    let local=cell.xz-lattice_view.origin.xy;
    let side=i32(lattice_view.config.x);
    if any(local<vec2i(0)) || any(local>=vec2i(side*LATTICE_WIDTH)) {return 0.;}
    let tile=local/LATTICE_WIDTH;
    let section=lattice_find_edit(tile.x+side*tile.y,1,lattice_edits[0].x);
    if section.z==0 {return 0.;}
    let p=local&vec2i(127);
    let column=lattice_edit_column(section,p.x+p.y*LATTICE_WIDTH);
    if column.y<=0 {return 0.;}
    let level=(f32(cell.y)+.5)*.0625;
    let hit=lattice_edit_hit(column,level,level,0.,0.,0.,0u);
    return select(0.,1.,hit.t>=0. && hit.material!=7u);
}

fn cut_exposure(voxel:vec3i,face:vec3f) -> vec2f {
    let n=vec3i(face);
    let open_cell=voxel+n;
    let a=vec3i(abs(n.yzx));
    let b=vec3i(abs(n.zxy));
    let edges=cut_blocker(open_cell+a)+cut_blocker(open_cell-a)
        +cut_blocker(open_cell+b)+cut_blocker(open_cell-b);
    let sky=max(cut_blocker(open_cell+vec3i(0,2,0)),cut_blocker(open_cell+vec3i(0,6,0)));
    return vec2f(1.-.11*edges,1.-.72*sky);
}

// Exclude the displaced ocean inside the hull. The voxel body pass draws
// the floor and benches behind it. See rowboat::HullMask for the packing.
fn dry_interior(relative:vec3f)->bool {
    let size=lattice_view.hold_extent;
    if size.x==0u && lattice_view.boat_sections[0].x==0u {return false;}
    let p=vec4f(relative,1.);
    let local=vec3f(dot(p,lattice_view.boat_rows[0]),
        dot(p,lattice_view.boat_rows[1]),dot(p,lattice_view.boat_rows[2]));
    let c=vec3i(floor(local+.5));
    if size.x!=0u {
        let d=vec3u(c-lattice_view.hold_origin.xyz);
        if any(d>=size.xyz) || local.y<=bitcast<f32>(size.w) {return false;}
        let j=d.x+size.x*(d.y+size.y*d.z);
        return (lattice_view.hold_bits[j/128u][(j/32u)%4u] & (1u<<(j%32u)))!=0u;
    }
    if abs(c.z)>=26 || abs(c.x)>10 || c.y<1 || c.y>9 {return false;}
    let i=u32(c.z+26);
    let word=lattice_view.boat_sections[i/4u][i%4u];
    let h=c.y-i32(word&15u);
    if h<=i32(word>>24u) || h>7 {return false;}
    let width=i32((word>>(4u+4u*min(u32(h),4u)))&15u);
    return abs(c.x)<width;
}

fn lattice_fragment(direction:vec3f,near:f32,far:f32,pixel:vec2u,center_sample:bool) -> vec4f {
    let scale=length(direction);
    let ray=direction/scale;
    if !CAPTURE_DISTANCE && (native_view.source.w&5u)==0u && hull_camera_wet() {
        return native_underwater(ray,scale,far);
    }
    var hit=lattice_miss(-1.);
    if LATTICE_COMPUTE_ONLY || (center_sample && LATTICE_COMPUTE && lattice_compute_fits()) {
        let stored=lattice_read_hits[pixel.y*view.size.x+pixel.x];
        let t=bitcast<f32>(stored.x);
        hit=LatticeHit(t,stored.y&15u,(stored.y>>4u)&15u,(stored.y>>8u)&15u,f32(stored.y>>12u)/256.);
    } else {
        var start=near;
        if LATTICE_BEAMS && all(view.size.xy<=vec2u(LATTICE_BEAM_MAX_EXTENT)) {
            start=max(start,lattice_prefix(pixel));
        }
        hit=lattice_trace(ray,start*scale,far*scale,false);
    }
    if hit.t>far*scale {hit=lattice_miss(-1.);}
    let liquid=trace_supported_flow(ray,near*scale,select(far*scale,hit.t,hit.t>=0.));
    if liquid.t>=0. {hit=liquid;}
    var carried=false;
    var carried_normal=vec3f(0.);
    // A dry vessel cannot introduce liquid in front of land or sky.
    // Solid pigment and depth are owned by the separate model pass.
    let hull_mode=lattice_view.hold_origin.w;
    if (hull_mode==1 || (hull_mode==2 && hit.material==7u)) && !CAPTURE_DISTANCE && (native_view.source.w&5u)==0u {
        let outer=WaterSegment(select(far*scale,hit.t,hit.t>=0.),vec3f(0.),select(15u,hit.material,hit.t>=0.));
        let cell_hit=hull_optical(vec3f(0.),ray,far*scale,false,outer);
        if cell_hit.material==7u && dot(cell_hit.normal,cell_hit.normal)>.5 {
            carried=true;
            carried_normal=cell_hit.normal;
            hit=LatticeHit(max(near*scale,cell_hit.distance),6u,7u,4u,.18);
        } else if hit.material==7u && cell_hit.material!=7u {
            // The opaque model pass owns the hull pigment and depth.
            return vec4f(0.,0.,0.,-1.);
        }
    }
    if hit.t<0. {return vec4f(0.,0.,0.,hit.t);}
    let distance=hit.t/scale;
    if CAPTURE_DISTANCE || (native_view.source.w&1u)!=0u {
        return vec4f(0.,0.,0.,distance);
    }
    let relative=ray*hit.t;
    if hit.material==7u && !carried && dry_interior(relative) {return vec4f(0.,0.,0.,-1.);}
    let p=view.eye.xyz+relative;
    let face=select(rolling_normal(i32(hit.face&7u)),carried_normal,carried);
    let voxel=lattice_material_cell(relative,face);
    let material_center=(vec3f(voxel)+.5)*.0625;
    let local_cell=voxel.xz-lattice_view.origin.xy;
    let material_relative=(vec2f(local_cell-lattice_view.eye_cell.xy)+.5-lattice_view.eye_fraction.xy)*.0625;
    let center=vec3f(material_relative.x,material_center.y-lattice_view.eye.y,material_relative.y);
    let center_depth=max(NEAR,dot(center,view.forward.xyz));
    if hit.material==7u && (native_view.source.w&4u)==0u {
        return vec4f(native_water_color(ray,relative,center,face,hit,local_cell),distance);
    }
    var slope=face;
    var detail_footprint=select(0.,.0625,NATIVE_SHADING_FILTER || (FILTER_GROUP>0u && FILTER_GROUP<5u));
    var pigment=native_view.palette[hit.material].rgb;
    var climate=vec2f(0.);
    var woodland=0.;
    var bank=0.;
    var snow_cover=0.;
    var border=0.;
    var rock_cover=-1.;
    let edited=(hit.face&8u)!=0u;
    if !edited {
        let position_m=(vec2f(local_cell)+.5)*.0625;
        let tile=position_m*.125;
        let side=i32(lattice_view.config.x)+1;
        let column=clamp(vec2i(floor(tile)),vec2i(0),vec2i(side-2));
        let position=clamp(tile-vec2f(column),vec2f(0.),vec2f(1.));
        let index=column.x+column.y*side;
        let a=lattice_controls[index];
        let b=lattice_controls[index+1];
        let c=lattice_controls[index+side];
        let d=lattice_controls[index+side+1];
        let heights=lattice_control_heights(vec4i(a.x,b.x,c.x,d.x));
        let h=vec4f(heights)*.0625;
        let tags=vec4i(a.y,b.y,c.y,d.y);
        let materials=vec4u((tags>>vec4u(22u))&vec4i(15));
        if hit.bed>=9u && hit.material!=7u && hit.face!=0u {
            // The tracer only needs the upper surface. Resolve the buried
            // boundary against the exact cell after the first hit is known.
            let local=local_cell&vec2i(127);
            var top=lattice_interpolate(heights,local);
            if a.y<0 {
                if LATTICE_DETAIL {
                    let delta=lattice_detail_top(u32(a.x)>>24u,local,0u);
                    top+=lattice_relief_scale(delta,lattice_small(lattice_relief_weights(tags),local));
                } else {
                    top=i32(lattice_exact_height(heights,local,voxel.xz,INF,-INF,true)*16.);
                }
            }
            let depth=max(1,lattice_small(lattice_cover_depths(tags,materials),local));
            let corner=lattice_material_corner(local,voxel.xz,materials);
            let substrate=u32((tags[corner]>>26u)&15);
            let base=top-depth;
            hit.material=select(select(substrate,hit.bed,voxel.y>=base),3u,voxel.y<base-12);
        }
        var gradient=lattice_lighting_gradient(column,position,h,side);
        if LATTICE_DETAIL {
            let carrier=normalize(vec3f(-gradient.x,1.,-gradient.y));
            if NATIVE_SHADING_FILTER || (FILTER_GROUP>0u && FILTER_GROUP<5u) {
                detail_footprint=lattice_pixel_span(center,center_depth,carrier)
                    *select(.5,1.,center_sample);
            }
            let passband=1.-smoothstep(.24,1.45,select(0.,detail_footprint,filter_group(1u)));
            if passband>0. {
                let cell=clamp(vec2i(position*128.),vec2i(0),vec2i(127));
                let weight=f32(lattice_small(lattice_relief_weights(tags),cell))/64.;
                gradient+=weight*passband*lattice_detail_normal_gradient(position_m,3u,column,a);
            }
        }
        slope=normalize(vec3f(-gradient.x,1.,-gradient.y));
        pigment=mix(mix(native_view.palette[materials.x].rgb,native_view.palette[materials.y].rgb,position.x),
                    mix(native_view.palette[materials.z].rgb,native_view.palette[materials.w].rgb,position.x),position.y);
        if LATTICE_DETAIL {
            let dry=(tags&vec4i(1<<30))==vec4i(0);
            let warmth=f32(1.)/127.;
            let ordinary=dry & (materials<vec4u(9u));
            let arid=vec4f(select(vec4i(0),(tags>>vec4u(8u))&vec4i(127),ordinary));
            let cold=vec4f(select(vec4i(0),(tags>>vec4u(15u))&vec4i(127),dry));
            let weights=vec4f((1.-position.x)*(1.-position.y),position.x*(1.-position.y),
                (1.-position.x)*position.y,position.x*position.y);
            // Wet controls store water data in the climate bits. Renormalize
            // over the dry samples so a pond does not tint its bank green.
            let land_weight=dot(vec4f(select(vec4i(0),vec4i(1),dry)),weights);
            climate=vec2f(dot(arid,weights),dot(cold,weights))*warmth/max(.20,land_weight);
            woodland=dot(vec4f(select(vec4i(0),tags&vec4i(255),ordinary)),weights)/255.;
            bank=1.-land_weight;
            snow_cover=dot(vec4f(select(vec4i(0),vec4i(1),materials==vec4u(9u))),weights);
            // Physical column IDs are discrete. Use the four native surface
            // controls for visible weathering so their quadrants cannot
            // paint an abrupt turf/bedrock border across a cold hillside.
            let exposed=(materials==vec4u(3u)) & dry;
            let earth=((materials==vec4u(1u)) | (materials==vec4u(2u))) & dry;
            let surface=dot(h,weights);
            // A physical ID comes from one control. Its weathering must not
            // switch recipes abruptly halfway between two controls. Keep
            // exposed substrate, edits and authored plants independent.
            if any(materials!=vec4u(materials.x)) && surface-material_center.y<.8
                && (hit.material<=3u || hit.material>=8u) {
                let share=dot(weights,vec4f(select(vec4i(0),vec4i(1),materials==vec4u(hit.material))));
                if share>0. {
                    border=1.-smoothstep(.63,.97,share);
                }
            }
            if any(exposed) && any(earth) && surface-material_center.y<.8 {
                rock_cover=dot(vec4f(select(vec4u(0u),vec4u(1u),exposed)),weights);
            }

        }
    }
    let light_span=select(0.,detail_footprint,filter_group(2u));
    let ground_span=select(0.,detail_footprint,filter_group(4u));
    detail_footprint=select(0.,detail_footprint,filter_group(3u));
    var resolved=1.;
    var blend_normal=face;
    if !LATTICE_DETAIL {
        resolved=select(rolling_voxel_resolution(relative,ray,slope),1.,edited);
        blend_normal=normalize(mix(slope,face,resolved));
    }
    if (native_view.source.w&4u)!=0u {
        if LATTICE_DETAIL {
            return vec4f(vec3f(.38)*lattice_detail_light(slope,face,light_span,1.,1.),distance);
        }
        return vec4f(vec3f(.38)*rolling_light_visible(blend_normal,1.),distance);
    }
    let irradiance=broad_irradiance(p);
    let visibility=irradiance.x*aircraft_sun_visibility(relative)*formation_sun_visibility(relative)
        *woodland_sun_visibility(relative+face*.04)*canopy_ground_light(relative);
    let cover=pigment_noise(material_center.xz/120.,0xb5297a4du);
    let grain=pigment_noise(material_center.xz/24.,0x68e31da4u)-.5;
    if LATTICE_DETAIL {
        let material=native_view.palette[hit.material].rgb;
        if edited {
            // Subterranean walls and excavated floors lose incident sky and
            // direct light as the surface above them rises.
            let cell=(vec2f(local_cell)+.5)/128.;
            let side=i32(lattice_view.config.x)+1;
            let column=clamp(vec2i(floor(cell)),vec2i(0),vec2i(side-2));
            let k=column.x+side*column.y;
            let h=vec4f(lattice_control_heights(vec4i(lattice_controls[k].x,
                lattice_controls[k+1].x,lattice_controls[k+side].x,lattice_controls[k+side+1].x)))*.0625;
            let frac=fract(cell);
            let surface=mix(mix(h.x,h.y,frac.x),mix(h.z,h.w,frac.x),frac.y);
            let burial=smoothstep(.16,3.3,surface-material_center.y);
            let strata=sin((material_center.y+.028*material_center.x-.017*material_center.z)*1.23);
            var bed=select(1.,.97+.12*strata,hit.material==3u);
            if GEOLOGY && hit.material==3u {
                // World-locked joints continue across exposed cut faces.
                let cleavage=abs(fract(dot(material_center,vec3f(.086,.73,-.043))+.11*grain)-.5);
                bed*=1.05-.31*(1.-smoothstep(.01,.065,cleavage));
            }
            if KARST && hit.material==3u {
                // Skylight attenuation uses real column burial in metres.
                // Keep torch and emissive terms independent of outside light.
                let thickness=max(0.,surface-material_center.y);
                let sky=exp2(-thickness*.17);
                let daylight=lattice_daylight(face,visibility*sky,irradiance.y*sky);
                let bounce=cached_ground_bounce(relative,face,irradiance.y*sky);
                let ambient=mix(.22,1.,sky);
                let light=(daylight+bounce)*ambient+torch_irradiance(relative,face);
                return vec4f(bed*material*light+torch_emission(center,hit.material),distance);
            }
            if CUT_LIGHT {
                let contact=cut_exposure(voxel,face);
                let ambient=irradiance.y*contact.x*contact.y;
                let source=lattice_daylight(face,visibility*(1.-.93*burial)*contact.y,ambient);
                let scattered=source*contact.x*(1.-.76*burial)+cached_ground_bounce(relative,face,ambient*(1.-burial));
                let light=scattered+torch_irradiance(relative,face);
                let fresh=select(vec3f(1.),vec3f(1.09,1.065,1.04),hit.material==3u);
                return vec4f(fresh*bed*material*light+torch_emission(center,hit.material),distance);
            }
            let shaded=lattice_daylight(face,visibility*(1.-.93*burial),irradiance.y)*(1.-.65*burial);
            return vec4f(bed*material*(shaded+cached_ground_bounce(relative,face,irradiance.y*(1.-burial))+torch_irradiance(relative,face))+torch_emission(center,hit.material),distance);
        }
        // A pigment keyed to one cell has no coherent contrast once several
        // cells fit across the pixel. Preserve the authored larger bands.
        let pixel_width=center_depth*view.up.w*select(.5,1.,center_sample);
        let fine_weight=1.-smoothstep(.06,.17,max(detail_footprint,select(pixel_width,0.,FILTER_GROUP==6u)));
        var low_grain=0.;
        if detail_footprint<4.0 {
            low_grain=(pigment_noise(material_center.xz/3.2,0x20a90ab4u)-.5)
                *(1.-smoothstep(1.1,4.0,detail_footprint));
        }
        var relief_grain=0.;
        if detail_footprint<.67 {
            relief_grain=(pigment_noise(material_center.xz/.52+vec2f(.28,-.39)*material_center.y,0x36b2848du)-.5)
                *(1.-smoothstep(.21,.67,detail_footprint));
        }
        let ground_tint=pigment*(.88+.18*cover+.22*grain+.32*low_grain+.30*relief_grain);
        var albedo=mix(ground_tint,material,.18);
        if flora_active() && (hit.material==5u || hit.material==6u) {
            let flora_patch=clamp(.58*cover+.42*(low_grain+.5),0.,1.);
            let blade=mix(vec3f(.109,.195,.047),vec3f(.295,.412,.082),flora_patch);
            var flower=vec3f(.80,.77,.58);
            if hit.material==6u {
                let petals=pigment_noise(material_center.xz*1.2,0xe1b574c9u);
                let yellow=mix(vec3f(.69,.44,.061),flower,smoothstep(.34,.56,petals));
                flower=mix(vec3f(.36,.171,.42),yellow,smoothstep(.22,.41,petals));
            }
            albedo=mix(ground_tint,select(blade,flower,hit.material==6u),
                select(.55,.82,hit.material==6u));
        }
        var micro=vec2f(0.);
        if fine_weight>0. {
            let pigment_seed=flora_hash(voxel.xz,u32(voxel.y)*0x1b873593u+0xd57f13d1u);
            micro=vec2f(f32(pigment_seed&255u),f32((pigment_seed>>8u)&255u))/255.-.5;
        }
        let rock=hit.material==3u;
        let snow_tint=mix(vec3f(.54,.61,.69),vec3f(.69,.70,.67),cover);
        let arid=smoothstep(.13,.60,climate.x);
        let tundra=smoothstep(.28,.46,climate.y);
        let turf=hit.material==1u || hit.material==2u || hit.material==5u;
        let transition=tundra>0. && rock_cover>=0. && (rock || turf);
        var bedrock=vec3f(0.);
        if rock || transition {
            // Bedding changes with the position in the rock, and follows
            // the same strata continuously across voxel and tile boundaries.
            let bedding=material_center.y+.011*material_center.x-.006*material_center.z+16.0*(cover-.5);
            let seam=fract(bedding/117.);
            let cap=smoothstep(.37,.44,seam)*(1.-smoothstep(.83,.91,seam));
            let oxide=smoothstep(.10,.14,seam)*(1.-smoothstep(.29,.41,seam));
            let lamina=fract(bedding*.061+cover*.31);
            let ledge_edge=smoothstep(.42,.52,lamina)*(1.-smoothstep(.60,.71,lamina));
            let lamina_coverage=1.-smoothstep(1.7,8.2,detail_footprint);
            let ledges=mix(mix(vec3f(.41,.210,.099),vec3f(.443,.123,.052),oxide),
                vec3f(.54,.36,.182),cap)
                *mix(vec3f(1.),vec3f(1.19,1.22,1.26),ledge_edge*lamina_coverage);
            let rock_noise=pigment_noise(material_center.xz/33.+vec2f(.061,-.034)*material_center.y,0x2d915db8u);
            let cool_rock=mix(vec3f(.184,.194,.201),vec3f(.341,.321,.278),rock_noise);
            let headwall=mix(cool_rock,ledges,arid)*(.91+.29*low_grain+.16*grain+.31*relief_grain);
            let lichen=smoothstep(.12,.39,low_grain+.18*cover+.53*relief_grain)*tundra;
            bedrock=mix(headwall,vec3f(.42,.405,.225),.67*lichen);
            bedrock=mix(bedrock,snow_tint,.55*snow_cover*(1.-arid));
            let fracture=abs(sin(dot(material_center,vec3f(.57,.17,.41))+grain*2.));
            bedrock*=1.-.14*(1.-smoothstep(.03,.22,fracture))*(1.-smoothstep(.45,1.5,detail_footprint));
        }
        if rock {
            albedo=bedrock;
            if GEOLOGY {
                let joint=abs(fract(dot(material_center,vec3f(.086,.73,-.043))+.11*grain)-.5);
                let seam=1.-smoothstep(.01,.065,joint);
                let moisture=smoothstep(.04,.52,bank)*clamp(1.-snow_cover,0.,1.);
                let stain=smoothstep(.03,.4,low_grain-.33*relief_grain)*seam;
                albedo=mix(albedo,albedo*vec3f(1.14,.78,.56),stain);
                albedo*=mix(vec3f(1.),vec3f(.54,.62,.69),moisture)*(1.-.19*seam);
            }
        } else if hit.material==8u {
            let sand=mix(vec3f(.47,.36,.224),vec3f(.49,.275,.135),arid);
            // Sand ripples are bands of different-colored cubes.
            let strike=select(-.6,.6,lattice_view.origin.w==0);
            let ripple_axis=vec3f(-strike,0.,.8);
            let phase=17.*dot(material_center,ripple_axis)+8.*grain;
            // Only the .37 m pigment bands need this footprint. The dune's
            // larger coloration and its native faces follow the same path.
            // Project the pixel onto the slope and measure across the bands.
            let incidence=dot(ray,slope);
            let projection=dot(ray,ripple_axis)/select(min(incidence,-.008),max(incidence,.008),incidence>=0.);
            let gradient=ripple_axis-slope*projection;
            let axes=vec2f(dot(gradient,view.right.xyz),dot(gradient,view.up.xyz));
            let sand_span=length(axes/vec2f(view.size.xy))*center_depth*select(1.,2.,center_sample);
            let ripple=cos(phase)*(1.-smoothstep(.115,.29,sand_span));
            albedo=sand*(.91+.14*cover+.17*grain+.056*ripple);
        } else if hit.material==9u {
            let snow_depth=smoothstep(.08,.79,snow_cover)*(.92+.17*low_grain);
            albedo=mix(pigment,snow_tint,clamp(snow_depth,0.,1.));
        } else if hit.material==10u {
            let seam=abs(fract(material_center.y*.117+low_grain*.36)-.5);
            let split=smoothstep(.31,.49,seam)*(.48+.52*max(grain,0.));
            let firn=vec3f(.65,.69,.72)*(.89+.17*low_grain);
            let exposed=vec3f(.34,.45,.52)*(.90+.16*grain);
            let rockfall=smoothstep(.44,.73,relief_grain+.45*low_grain);
            let fissure=max(split,smoothstep(.42,.78,1.-slope.y)*.62);
            albedo=mix(mix(firn,exposed,fissure),vec3f(.32,.33,.32),rockfall*.70);
        } else {
            if tundra>0. && !transition {
                let ground=lattice_tundra_color(voxel.xz,hit.material!=2u,low_grain,relief_grain,bank);
                albedo=mix(albedo,ground*select(1.,.86,hit.material==5u),.95*tundra);
            }
            albedo*=mix(vec3f(1.),vec3f(1.15,.87,.62),arid*.62);
            if hit.material==2u && arid>.05 {
                let debris=.63+.46*low_grain+.40*relief_grain;
                let oxidized=mix(vec3f(.248,.108,.052),vec3f(.55,.294,.125),debris);
                albedo=mix(albedo,oxidized,.68*arid);
            }
            let grass=hit.material==1u || hit.material==5u;
            let alpine=max(smoothstep(.09,.28,climate.y),.65*smoothstep(430.,980.,material_center.y));
            let temperate=select(0.,(1.-tundra)*(1.-arid),grass);
            // Cold exposed turf is darker and less saturated than sheltered meadow.
            albedo*=mix(vec3f(1.),mix(vec3f(1.08,1.16,.98),vec3f(.86,.83,.72),alpine),
                temperate);
        }
        if transition {
            let rockiness=rock_cover+.42*rock_cover*(1.-rock_cover)*(low_grain+.5*relief_grain);
            let cover_fraction=smoothstep(.16,.83,rockiness);
            let organic=lattice_tundra_color(voxel.xz,hit.material!=2u && !rock,low_grain,relief_grain,bank);
            let soft=mix(ground_tint,organic,.95*tundra);
            albedo=mix(albedo,mix(soft,bedrock,cover_fraction),smoothstep(0.,.48,tundra));
        }
        // Modulate the continuous surface pigment with the same world-space
        // grains on either side. Keep the exact hit, material and face light.
        if border>0. {
            let weathered=ground_tint*mix(1.,.78,snow_cover);
            albedo=mix(albedo,weathered,border);
        }
        let pigment_grain=vec3f(.23*micro.x+.12*micro.y,.20*micro.x,.22*micro.x-.10*micro.y);
        albedo*=vec3f(1.)+pigment_grain*fine_weight;
        let floor=lattice_forest_floor(center,ground_span,woodland);
        let moss=smoothstep(.12,.34,low_grain+.32*relief_grain+.22*bank);
        let humus=mix(vec3f(.107,.061,.034),vec3f(.229,.135,.069),.52+relief_grain);
        let humus_grain=mix(humus,vec3f(.285,.151,.063),
            .36*smoothstep(.19,.48,micro.y)*fine_weight);
        let litter=mix(humus_grain,vec3f(.182,.251,.063),moss);
        let ground_cover=hit.material==1u || hit.material==2u;
        albedo=mix(albedo,litter,floor.x*select(.45,.98,ground_cover));
        let dapple=.75+.45*(.5+low_grain);
        let sun_visibility=visibility*(1.-.86*floor.y*dapple);
        let sky=irradiance.y*(1.-.30*floor.x);
        let bounce_normal=mix(slope,face,.54);
        let bounce=cached_ground_bounce(relative,bounce_normal,sky);
        let diffuse=lattice_detail_light(slope,face,light_span,sun_visibility,sky)+bounce;
        return vec4f(albedo*(diffuse+torch_irradiance(relative,face)),distance);
    }
    let footprint=2.*native_view.voxel.w*center_depth/f32(view.size.y)
        /max(.04,-dot(normalize(center),slope));
    let grain_weight=1.-smoothstep(6.,35.,footprint);
    var albedo=pigment*(.92+.16*cover+.19*grain*grain_weight);
    if native_view.owner_max.w>.5 && hit.t>570. {
        let canopy=filtered_pigment(material_center.xz,outer_grid()).grove;
        let reach=smoothstep(570.,1050.,hit.t);
        albedo*=mix(vec3f(1.),vec3f(.53,.71,.66),canopy*reach);
    }
    albedo=mix(albedo,native_view.palette[hit.material].rgb,resolved);
    let light=rolling_light_irradiance(blend_normal,visibility,irradiance.y);
    return vec4f(albedo*(light+cached_ground_bounce(relative,blend_normal,irradiance.y)+torch_irradiance(relative,face))+torch_emission(center,hit.material),distance);
}

fn lattice_screen_corner(pixel:vec2f) -> vec3f {
    let uv=pixel*2./vec2f(view.size.xy)-1.;
    return view.forward.xyz+uv.x*view.right.xyz-uv.y*view.up.xyz;
}

fn lattice_ceiling(cell:vec2i, level:u32) -> f32 {
    let n=i32(lattice_view.config.x)>>level;
    let tile=cell>>vec2u(level);
    let packed=lattice_roofs[(n*n-1)/3+tile.y*n+tile.x];
    let origin=tile*(LATTICE_WIDTH<<level);
    return voxel_water_roof(f32(select(packed,(packed<<8u)>>8u,level==0u))*.0625,
        origin,origin+(LATTICE_WIDTH<<level));
}

fn lattice_interval_clear(dmin:vec3f, dmax:vec3f, start:f32, end:f32) -> bool {
    let origin=lattice_view.eye.xz*(16./f32(LATTICE_WIDTH));
    // Depth is nonnegative. The same directional extrema bound both
    // interval ends, so no need to reproject four corners on every step.
    let a=vec2f(start*(16./f32(LATTICE_WIDTH)));
    let b=vec2f(end*(16./f32(LATTICE_WIDTH)));
    let lo=min(fma(a,dmin.xz,origin),fma(b,dmin.xz,origin));
    let hi=max(fma(a,dmax.xz,origin),fma(b,dmax.xz,origin));
    let bottom=min(fma(start,dmin.y,lattice_view.eye.y),fma(end,dmin.y,lattice_view.eye.y));
    let lower_cell=vec2i(floor(lo-.002));
    let upper_cell=vec2i(floor(hi+.002));
    if any(lower_cell<vec2i(0)) || any(upper_cell>=vec2i(i32(lattice_view.config.x))) {return false;}
    let span=u32(max(upper_cell.x-lower_cell.x,upper_cell.y-lower_cell.y));
    // With index difference <= block width there are at most two
    // touched blocks per axis, including equality at a power of two.
    let level=select(0u,firstLeadingBit(max(span,2u)-1u)+1u,span>1u);
    let roof=max(
        max(lattice_ceiling(lower_cell,level),lattice_ceiling(vec2i(lower_cell.x,upper_cell.y),level)),
        max(lattice_ceiling(vec2i(upper_cell.x,lower_cell.y),level),lattice_ceiling(upper_cell,level))
    );
    return bottom>roof+.025;
}

// All pixel-center rays in a rectangular tile lie in the convex hull of its
// corner rays at equal camera-forward distance. Test that swept prism against
// exact column-block air certificates. No depth interpolation or hit reuse.
@compute @workgroup_size(8,8)
fn lattice_find_prefix(@builtin(global_invocation_id) id:vec3u) {
    let pixels=(view.size.xy+LATTICE_BEAM_WIDTH-1u)/LATTICE_BEAM_WIDTH;
    if any(id.xy>=pixels) {return;}
    let lo=vec2f(id.xy*LATTICE_BEAM_WIDTH);
    let hi=vec2f(min((id.xy+1u)*LATTICE_BEAM_WIDTH,view.size.xy));
    let directions=array(lattice_screen_corner(lo),lattice_screen_corner(vec2f(lo.x,hi.y)),
        lattice_screen_corner(vec2f(hi.x,lo.y)),lattice_screen_corner(hi));
    let dmin=min(min(directions[0],directions[1]),min(directions[2],directions[3]));
    let dmax=max(max(directions[0],directions[1]),max(directions[2],directions[3]));
    var t=0.;
    var step=256.;
    for(var i=0u;i<24u;i+=1u) {
        let end=min(t+step,view.eye.w);
        if lattice_interval_clear(dmin,dmax,t,end) {
            t=end;
            if end>=view.eye.w {break;}
            step*=2.;
        } else {
            step*=.5;
            if step<4.*f32(LATTICE_BEAM_WIDTH) {break;}
        }
    }
    // On foot the first 8 m terrain patch often has a higher roof than
    // the eye. Prove a later interval independently of that obstruction.
    // A negative word is ignored by ordinary prefix consumers. Only a
    // ray with its own clear path to TAIL_START can use this interval.
    if LATTICE_BEAM_TAIL && t==0. && lattice_view.config.w>1u && view.eye.w>LATTICE_TAIL_START {
        var tail=LATTICE_TAIL_START;
        var stride=8.;
        for(var i=0u;i<24u;i+=1u) {
            let end=min(tail+stride,view.eye.w);
            if lattice_interval_clear(dmin,dmax,tail,end) {
                tail=end;
                if tail>=view.eye.w {break;}
                stride*=2.;
            } else {
                stride*=.5;
                if stride<4. {break;}
            }
        }
        if tail>LATTICE_TAIL_START {t=-tail;}
    }
    lattice_write_prefix[id.y*pixels.x+id.x]=t;
}

struct LatticeSampleVertex {
    @builtin(position) position:vec4f,
    @location(0) @interpolate(linear, sample) ndc:vec2f,
}

@vertex
fn lattice_sample_triangle(@builtin(vertex_index) index:u32) -> LatticeSampleVertex {
    let clip=rolling_clip(index);
    return LatticeSampleVertex(clip,clip.xy);
}

@fragment
fn lattice_terrain_fragment(@builtin(position) pixel:vec4f) -> RollingFragment {
    let coordinate=vec2u(pixel.xy);
    return lattice_render(coordinate,screen_ray(coordinate),true);
}

@fragment
fn lattice_terrain_msaa(pixel:LatticeSampleVertex) -> RollingFragment {
    let direction=view.forward.xyz+pixel.ndc.x*view.right.xyz+pixel.ndc.y*view.up.xyz;
    return lattice_render(vec2u(pixel.position.xy),direction,false);
}

fn lattice_render(coordinate:vec2u,direction:vec3f,center_sample:bool) -> RollingFragment {
    if CAPTURE_DISTANCE && (lattice_view.config.w&1u)!=0u && center_sample && LATTICE_COMPUTE && lattice_compute_fits() {
        let hit=lattice_read_hits[coordinate.y*view.size.x+coordinate.x];
        let lo=hit.x&0x3fffffu;
        let mid=(hit.x>>22u)|((hit.y&0xfffu)<<10u);
        let hi=hit.y>>12u;
        return RollingFragment(vec4f(f32(lo),f32(mid),f32(hi),1.),.00001);
    }
    let far=view.eye.w;
    let scale=length(direction);
    let foreground=foreground_at(coordinate);
    var ray_limit=far/scale;
    if foreground<1. {
        let padded=min(1.,bitcast<f32>(bitcast<u32>(foreground)+8u));
        let occluder=NEAR*far/max(NEAR,far-padded*(far-NEAR));
        ray_limit=min(ray_limit,occluder*1.0001+.01);
    }
    let surface=lattice_fragment(direction,NEAR,ray_limit,coordinate,center_sample);
    let t=surface.w;
    if t<0. {
        if t == -2. {return RollingFragment(vec4f(1.,0.,1.,1.),.999999);}
        discard;
    }
    let p=fma(vec3f(t),direction,view.eye.xyz);
    let owned=native_view.owner_min.w>.5 && all(p>native_view.owner_min.xyz) && all(p<native_view.owner_max.xyz);
    let depth=projected_depth(t,far);
    // Give coincident NAADF samples priority, while preserving the exact
    // first hit if the volume has no sample for this ray.
    let candidate=min(bitcast<f32>(0x3f7fffffu),bitcast<f32>(bitcast<u32>(depth)+select(0u,4u,owned)));
    if foreground<1. && candidate>=foreground {discard;}
    if CAPTURE_DISTANCE {
        return RollingFragment(vec4f(vec3f(t*scale),1.),candidate);
    }
    let fade=select(1.,1.-smoothstep(.73,.996,t*scale/far),view.forward.w>.5);
    let color=select(surface.rgb,vec3f(0.,1.,0.),(native_view.source.w&1u)!=0u);
    let alpha=select(fade,water_reflection_tag,fade==1. && water_reflection_tag<0.);
    return RollingFragment(vec4f(color,alpha),candidate);
}


// The broad scan writes the first possible patch into the existing output
// slot. Only the second patch (or the subsequent exact miss) needs storage.
const LATTICE_SECOND_NO_HIT = 0xffffffffu;
const LATTICE_SECOND_OUTSIDE = 0xfffffffeu;
const LATTICE_SECOND_UNREPRESENTABLE = 0xfffffffdu;
@group(0) @binding(70) var<storage,read_write> lattice_second_patch:array<u32>;

fn lattice_second_distance(ray: LatticeRay, state: u32) -> f32 {
    let cell=vec2i(i32(state&2047u),i32((state>>11u)&2047u));
    let entry=(state>>22u)&7u;
    let crossing=lattice_crossings(ray,cell);
    return select(crossing.y,crossing.x,entry<=2u);
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn lattice_scan_patches(@builtin(global_invocation_id) invocation:vec3u) {
    let id=vec3u(invocation.xy+lattice_view.visibility_rect.xy,invocation.z);
    if any(id.xy>=lattice_view.visibility_rect.zw) {return;}
    let pixel=id.xy;
    let index=pixel.y*view.size.x+pixel.x;
    let ray=screen_ray(pixel);
    let scale=length(ray);
    var start=NEAR;
    if LATTICE_BEAMS && all(view.size.xy<=vec2u(LATTICE_BEAM_MAX_EXTENT)) {
        start=max(start,lattice_prefix(pixel));
    }
    let direction=ray/scale;
    let terminal=lattice_trace(direction,start*scale,view.eye.w,LATTICE_SPLIT);
    if lattice_long_scan_record.x!=0u {
        lattice_write_hits[index]=lattice_long_scan_record;
        return;
    }
    if terminal.t== -5. || lattice_patch_count==0u {
        lattice_write_hits[index]=lattice_encode_hit(terminal);
        return;
    }
    lattice_write_hits[index]=lattice_patch_records[0];
    var state=select(LATTICE_SECOND_NO_HIT,LATTICE_SECOND_OUTSIDE,terminal.t== -2.);
    if lattice_patch_count==2u {
        let next=lattice_patch_records[1];
        let entry=(next.y>>22u)&7u;
        // A ceiling can move entry inside a patch. If the interval does not
        // start on a recoverable grid edge, resume after the first test.
        state=LATTICE_SECOND_UNREPRESENTABLE;
        if entry!=0u && bitcast<u32>(lattice_second_distance(lattice_broad_ray(direction),next.y))==next.x {
            state=next.y;
        }
    }
    lattice_second_patch[index]=state;
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn lattice_test_patches(@builtin(global_invocation_id) invocation:vec3u) {
    let id=vec3u(invocation.xy+lattice_view.visibility_rect.xy,invocation.z);
    if any(id.xy>=lattice_view.visibility_rect.zw) {return;}
    let pixel=id.xy;
    let index=pixel.y*view.size.x+pixel.x;
    let first=lattice_write_hits[index];
    if bitcast<f32>(first.x)<0. {return;}
    let camera_ray=screen_ray(pixel);
    let direction=camera_ray/length(camera_ray);
    let ray=lattice_broad_ray(direction);
    let side=ray.limit;
    let offset=(side*side-1)/3;
    var second:vec2u;
    let state=lattice_second_patch[index];
    if state==LATTICE_SECOND_NO_HIT || state==LATTICE_SECOND_OUTSIDE {
        second=vec2u(bitcast<u32>(select(-1.,-2.,state==LATTICE_SECOND_OUTSIDE)),0u);
    } else if state==LATTICE_SECOND_UNREPRESENTABLE {
        // After the first test, continue from the first interval instead.
        second=first|vec2u(LATTICE_PATCH_MARKER);
    } else {
        second=vec2u(bitcast<u32>(lattice_second_distance(ray,state)),state);
    }
    for(var i=0u;i<2u;i++) {
        let record=select(first,second,i!=0u);
        let lo=bitcast<f32>(record.x);
        if lo<0. {
            lattice_write_hits[index]=record;
            return;
        }
        let leaf=vec2i(i32(record.y&2047u),i32((record.y>>11u)&2047u));
        let entry=(record.y>>22u)&7u;
        let outgoing=lattice_crossings(ray,leaf+1);
        let hi=max(lo,min(view.eye.w,min(outgoing.x,outgoing.y)));
        let cell=lattice_real_cell(ray,leaf);
        let packed=lattice_roofs[offset+cell.y*side+cell.x];
        let hit=lattice_patch_hit(direction,ray,leaf,lo,hi,entry,packed,LATTICE_SPLIT);
        if hit.t!= -1. {
            lattice_write_hits[index]=lattice_encode_hit(hit);
            return;
        }
    }
    // Both intervals were empty. Resume the hierarchy just after the
    // tested second interval, with its original entry state and budget.
    lattice_write_hits[index]=second | vec2u(LATTICE_PATCH_MARKER);
}
