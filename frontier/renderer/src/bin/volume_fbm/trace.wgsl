override PAGED:bool=false;
// The display extension uses long-distance integer crossing arithmetic
// while retaining the local grid layout and local visibility buffers.
override LONG_EDIT_RAY:bool=false;
override SPHERICAL:bool=false;
override AUDIT_HITS:bool=false;
override SPATIAL_SAMPLES:u32=1u;
override DEFER_MATERIALS:bool=false;
override SHADE_HITS:bool=false;
const MATERIAL_PASS=true;
override EARTH:bool=false;
override HIGHLANDS:bool=false;
override CURVE:i32=0;
override WILD:bool=false;
struct View {
    eye:vec4f,forward:vec4f,right:vec4f,up:vec4f,
    size:vec4u,origin:vec4i,sunlight:vec4f,drift:vec4f,
    weather:vec4f,shadow:vec4f,crowns:array<vec4i,128>,
    cell:vec4i,phase:vec4i,previous_patch:vec4i,
    skyControls:vec4f,currentPatch:vec4i,
    solver:array<vec4f,3>,
}
override SPLIT:u32=0u;
override AUTO_SPLIT:bool=false;
override RESUME:bool=false;
override REQUEUE:bool=false;
override NEAR_VOLUME:bool=false;
const WALK_MASK=true;
const SKY_PREFIX=true;
// The clipped walking volume is compact enough to traverse without
// carrying the general density, edit and plant evaluation state. Resolving
// a hit consumes no continuation slot. Unresolved rays hand off the exact
// last crossing and their native pixel address to the full classifier.
override WALK_ONLY:bool=false;
var<private> walked:u32;
override LAST_WAVE:bool=false;
// Compact the sparse moving workload earlier. The final wave resumes
// at the exact crossing. Native and reference dispatches keep the
// original schedule. Zero disables the second reordering.
fn tailSteps()->u32 {
    return select(96u,24u,INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE);
}
override INTERLEAVED:bool=false;
override AA_MODE:u32=0u;
// These values mirror the sampling modes in highlands_sampling.rs.
const AA_STABLE=4u;
const AA_ADAPTIVE=6u;
const AA_CHECKER=7u;
const AA_FLIGHT=8u;
// Each resumed lane consumes a pair and may write a *different* pair
// in the same slot. Distinct scalar members prevent storage races.
// Paged mode stores linear RGB and rank in the same four words.
struct Work {@align(16) a:u32,b:u32,c:u32,pixel:u32}
struct Queue {count:atomic<u32>,demand:array<atomic<u32>,32>,jobs:array<Work>}
// One scalar per address so neighbouring instances have independent
// writers. The viewer uses the same storage for its vec4 history.
@group(0) @binding(6) var<storage,read_write> geometry:array<i32>;
override HULL_MASK:bool=false;
const HULL_BASE:i32=4*4100;
const OCEAN_BASE:i32=HULL_BASE+408;
fn instanceBase(slot:i32)->i32 {
    // Four wakes, the rowboat interior and the 512² ocean tile.
    return OCEAN_BASE+512*512+128*slot;
}
@group(0) @binding(7) var<storage,read_write> work:Queue;
// Low bit records a solid hit, the next bit a queue continuation.
// Higher bits hold the water crossing count for the native audit.
struct Report {cell:vec3i,hit:u32,ray:vec3i,steps:u32}
@group(0) @binding(0) var<uniform> view:View;
@group(0) @binding(1) var<storage,read> grid:array<u32>;
@group(0) @binding(2) var<storage,read_write> pixels:array<vec2u>;
@group(0) @binding(3) var<storage,read_write> reports:array<Report>;

fn hash(p:vec3i,k:u32)->u32 {
    var h=u32(p.x)*0x9e3779b9u ^ u32(p.y)*0x85ebca6bu ^ u32(p.z)*0xc2b2ae35u ^ view.size.z ^ (k*0x27d4eb2du);
    h=(h^(h>>16u))*0x7feb352du;
    h=(h^(h>>15u))*0x846ca68bu;
    return h^(h>>16u);
}
fn index3(p:vec3i)->i32 {
    let q=p-view.origin.xyz;
    return q.x+225*(q.z+225*q.y);
}
// Same integer bin centers as Recipe::detail. The displacement and
// the pigment normal must use the same corner draw.
fn detailValue(bits:vec4u,a:i32)->vec4i {
    if (a&(a-1))==0 {return (vec4i(bits)&vec4i(2*a-1))-a;}
    return ((vec4i(bits)*a+(a>>1u))>>vec4u(5))-a;
}
// A corner selects either q or q+1 on each axis. Compute each axis
// product once, then hash the four combinations with identical u32 wrapping.
fn simplexCorners(q:vec3i,k:u32,a:i32,u:vec3i,v:vec3i)->vec4i{
    if k==10u {
        let base=index3(q);
        let stride=vec3i(1,50625,225);
        return vec4i(vertex(base),vertex(base+dot(u,stride)),vertex(base+dot(v,stride)),vertex(base+50851));
    }
    let prime=vec3u(0x9e3779b9u,0x85ebca6bu,0xc2b2ae35u);
    // Independent axis phases and upper product bits, shared with detail_hash.
    // Keep the full mixer for climate, pigments, clouds and existing worlds.
    let detail=HIGHLANDS && a<=32;
    let l=vec3u(q)*prime+select(vec3u(0),vec3u(0x7f4a7c15u,0x38123da7u,0xb2f4ba3bu),detail);
    let h=l+prime;
    let b=select(l,h,u!=vec3i(0));
    let c=select(l,h,v!=vec3i(0));
    var r=vec4u(l.x^l.y^l.z,b.x^b.y^b.z,c.x^c.y^c.z,h.x^h.y^h.z)^vec4u(view.size.z^(k*0x27d4eb2du));
    if detail {
        let bits=((r^(r>>vec4u(15)))*0x846ca68bu)>>vec4u(26);
        return detailValue(bits,a);
    }
    r=(r^(r>>vec4u(16)))*0x7feb352du;
    r=(r^(r>>vec4u(15)))*0x846ca68bu;
    return (vec4i(r^(r>>vec4u(16)))&vec4i(2*a-1))-a;
}
// Sort fractional coordinates, then follow three edges of the simplex.
fn sample3(p:vec3i,k:u32,a:i32)->vec4i {
    let n=1i<<k;
    let q=p>>vec3u(k);
    let f=p&vec3i(n-1);
    let u=vec3i(vec3<bool>(f.x>=max(f.y,f.z),f.y>f.x && f.y>=f.z,f.z>max(f.x,f.y)));
    let v=vec3i(vec3<bool>(f.x>=min(f.y,f.z),f.y>f.x || f.y>=f.z,f.z>min(f.x,f.y)));
    let corners=simplexCorners(q,k,a,u,v);
    let c0=corners.x;let c1=corners.y;let c2=corners.z;let c3=corners.w;
    let grad=u*(c1-c0)+(v-u)*(c2-c1)+(1-v)*(c3-c2);
    let hi=max(f.x,max(f.y,f.z));
    let lo=min(f.x,min(f.y,f.z));
    let mid=f.x+f.y+f.z-hi-lo;
    return vec4i(grad,c0*n+(c1-c0)*hi+(c2-c1)*mid+(c3-c2)*lo);
}
// The gradient needs a consistent tie order. Density alone does not:
// if hi==mid or mid==lo the corresponding intermediate weight vanishes.
fn scalar(p:vec3i,k:u32,a:i32)->i32 {
    return scalarRelative(p,k,a,vec3i(0));
}
// Exact integer tails for each representation. See earth_remainder.
// 8/2/0.5 m in Earth, every dyadic scale in the classic source.
fn earthBands()->bool {return HIGHLANDS && EARTH;}
fn bandSlope()->i32 {return select(123,89,earthBands());}
fn bandLimit()->i32 {return select(3776,3008,earthBands());}
fn bandBias()->i32 {return select(248,168,earthBands());}
fn broadDetail(p:vec3i)->i32 {
    if earthBands() {return scalar(p,7u,18);}
    return scalar(p,7u,16)+scalar(p,6u,16);
}
fn shortDetail(p:vec3i)->i32 {
    if earthBands() {return scalar(p,5u,20)+scalar(p,3u,8);}
    return scalar(p,5u,16)+scalar(p,4u,8)+scalar(p,3u,8);
}
fn scalarRelative(p:vec3i,k:u32,a:i32,origin:vec3i)->i32 {
    let n=1i<<k;
    let q=(p>>vec3u(k))+origin;
    let f=p&vec3i(n-1);
    let hi=max(f.x,max(f.y,f.z));
    let lo=min(f.x,min(f.y,f.z));
    let mid=clamp(f.z,min(f.x,f.y),max(f.x,f.y));
    let u=vec3i(f==vec3i(hi));
    let v=vec3i(f>vec3i(lo));
    let corners=simplexCorners(q,k,a,u,v);
    let c0=corners.x;let c1=corners.y;let c2=corners.z;let c3=corners.w;
    return c0*n+(c1-c0)*hi+(c2-c1)*mid+(c3-c2)*lo;
}
fn upper(a:i32,b:i32,c:i32,d:i32,sg:i32)->i32 {
    let v=vec4i(a,b,c,d)*sg;
    return max(max(v.x,v.y),max(v.z,v.w));
}
const CROWN_AIR=32768u;
// Match long_range::compact. Streaming grids can reassign individual
// slots and keep the full mutable map.
fn slotHeader()->i32 {return select(COUNT,(COUNT+16383)/16384,PAGED);}
fn tileSlot(i:i32)->i32 {
    if !PAGED {return bricks[i];}
    let code=tileWord(i)>>16u;
    if code<=CROWN_AIR {return -1;}
    return bricks[i>>14u]+i32(code)-32769;
}
fn airTag(i:i32)->u32 {
    let code=tileWord(i)>>16u;
    return select(code,0u,PAGED && code>CROWN_AIR);
}
// Flight grids omit the 14 constant bedrock planes. Preserve the
// logical addresses used by the stencil and mixed-tile directory.
fn rockPrefix()->i32 {return select(0,14*50625,PAGED && EARTH);}
// One word of light limits follows the 225² landscape and 30² climate.
fn climateFirst()->i32 {
    if PAGED && EARTH {return i32(arrayLength(&grid))-50625-901;}
    return COUNT-rockPrefix();
}
fn tileWord(i:i32)->u32 {
    if PAGED && EARTH && i<14*50625 {return u32(192*(24-i/50625));}
    if PAGED && EARTH {
        let end=COUNT-2*50625;
        let first=climateFirst()-2*50625+rockPrefix();
        if i>=end {return grid[climateFirst()+i-COUNT];}
        if i>=first {
            // Only vertex density is consumed on the two guard faces.
            return (5u<<16u)|64960u;
        }
    }
    return grid[i-rockPrefix()];
}
fn vertex(i:i32)->i32 {return (i32(tileWord(i))<<16u)>>16u;}
// Caps keep products within i32. Check the rounded quotient before use.
fn extent(w:vec3i,budget:i32,lip:i32)->vec3i {
    let limit=w*max(0,budget);
    let q=vec3i(min(vec3f(1023.),vec3f(limit)/f32(lip)));
    return q-vec3i(q*lip>limit);
}
override ALPINE:bool=false;
override PACKED:bool=false;
override PREDICT:bool=false;
override ADAPTIVE:bool=false;
override TEMPORAL:bool=false;
override CACHE:bool=false;
@group(0) @binding(5) var<storage,read_write> bricks:array<i32>;
const GRID_LAYERS=TOP+25;
const SKY=TOP*1024;
const COUNT=225*225*GRID_LAYERS;
// Earth caps signed controls at 8096 directly. For the original field
// a bound on |knot| is 2048+896+384+128+32 = 3488.
// With vertical bias and two more octaves the packed magnitude
// is at most 4*(3488+24*192)+96 = 32480. No quantization.
// Four jittered planting sites per 16 m cube. Wild uses an occupancy bit per site.
// Adjacent Highlands layers cannot both plant at the same XZ site.
// Share one byte per pair, with a layer bit and seven elevation bits.
// A 5³ brick leaves one unused halfword. Its 16 bits cover the 4×4
// columns of root masks. The summary is independent of the active window.
// Four 16 m columns in each horizontal axis and twenty slices
// 4 m deep, including four above the allocation. Adjacent slice masks
// share one word. Keep horizontal overhangs separate during expansion.
var<workgroup> canopyInterior:array<atomic<u32>,10>;
var<workgroup> canopyEdges:array<atomic<u32>,10>;
fn stampCanopy(local:vec3i,root:vec2i,code:u32,kind:i32) {
    let b=modelBounds(kind);
    let mid=local.xz*256+root;
    let lo=(mid-b.x)>>vec2u(8);
    let hi=(mid+b.x)>>vec2u(8);
    let l=vec2u(max(lo,vec2i(0)));
    let h=vec2u(min(hi,vec2i(3)));
    let mask=columnMask(l,h);
    let cols=(vec2u(15u)<<l)&(vec2u(15u)>>(vec2u(3u)-h));
    let edge=select(0u,cols.y,lo.x<0)|select(0u,cols.y<<4u,hi.x>3)
         |select(0u,cols.x<<8u,lo.y<0)|select(0u,cols.x<<12u,hi.y>3);
    let start=local.y*256+rootLift(code);
    let end=start+b.y-1;
    for(var a=start>>6u;a<=end>>6u;a++) {
        let shift=u32(a&1)*16u;
        atomicOr(&canopyInterior[a>>1u],mask<<shift);
        if edge!=0u {atomicOr(&canopyEdges[a>>1u],edge<<shift);}
    }
}
fn canopyAddr(i:i32)->i32 {
    let b=tileSlot(i);
    if b<0 {return -1;}
    return slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+63;
}
fn outerRing(a:i32,k:i32)->u32 {
    if a<0 {return 0u;}
    return u32(bricks[a+10+k]);
}
fn spreadZ(v:u32)->u32 {
    let a=v&0x000f000fu;
    return (a&0x00010001u)|((a&0x00020002u)<<3u)|((a&0x00040004u)<<6u)|((a&0x00080008u)<<9u);
}
// A slot can also receive canopy from its eight neighbours. The
// diagonal corner of a box must overhang the corresponding X edge
// in its first or last Z column. Extra corner bits only shorten jumps.
fn gatherSlot(i:i32,k:i32,n:vec4i,d:vec4i)->u32 {
    var mask=0u;
    if i>=0 {mask=u32(bricks[i+k]);}
    let sides=spreadZ(outerRing(n.x,k)>>4u)|(spreadZ(outerRing(n.y,k))<<3u)
        |((outerRing(n.z,k)>>12u)&0x000f000fu)|((outerRing(n.w,k)<<4u)&0xf000f000u);
    let corners=((outerRing(d.x,k)>>7u)&0x00010001u)|(outerRing(d.y,k)&0x00080008u)
        |((outerRing(d.z,k)<<8u)&0x10001000u)|((outerRing(d.w,k)<<15u)&0x80008000u);
    return mask|sides|corners;
}
fn gatherCanopy(i:i32,b:i32) {
    let a=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+63;
    let n=vec4i(canopyAddr(i-1),canopyAddr(i+1),canopyAddr(i-225),canopyAddr(i+225));
    let d=vec4i(canopyAddr(i-226),canopyAddr(i-224),canopyAddr(i+224),canopyAddr(i+226));
    let j=i-50625;
    let below=canopyAddr(j);
    let nb=vec4i(canopyAddr(j-1),canopyAddr(j+1),canopyAddr(j-225),canopyAddr(j+225));
    let db=vec4i(canopyAddr(j-226),canopyAddr(j-224),canopyAddr(j+224),canopyAddr(j+226));
    for(var k=0;k<10;k++) {
        var mask=gatherSlot(a,k,n,d);
        if k<2 {mask|=gatherSlot(below,k+8,nb,db);}
        bricks[a+20+k]=i32(mask);
    }
}
// Select the Y interval first. The mask includes every touched 16 m
// column. A possible crown ends the beam early. No false empty cells.
fn intersectsCanopy(tile:vec3i,index:i32,slot:i32,low:vec3i,high:vec3i)->bool {
    var b=slot;
    var shift=0;
    if b<0 {
        b=tileSlot(index-50625);
        if b<0 {return true;}
        shift=16;
    }
    let lo=max(low-1024*tile,vec3i(0));
    let hi=min(high-1024*tile,vec3i(1023));
    let columns=columnMask(vec2u(lo.xz)>>vec2u(8u),vec2u(hi.xz)>>vec2u(8u));
    let first=(lo.y>>6u)+shift;
    let last=min(19,(hi.y>>6u)+shift);
    let a=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+83;
    for(var k=first>>1u;k<=last>>1u;k++){
        let bits=select(columns,0u,2*k<first)|select(columns<<16u,0u,2*k+1>last);
        if (u32(bricks[a+k])&bits)!=0u {return true;}
    }
    return false;
}

var<workgroup> sites:array<i32,64>;
var<workgroup> siteCount:atomic<u32>;
var<workgroup> coverBits:atomic<u32>;
var<workgroup> rockBits:array<atomic<u32>,2>;
var<workgroup> grove:array<atomic<u32>,32>;
var<workgroup> stemBits:array<atomic<u32>,2>;
var<workgroup> stemHeights:atomic<u32>;
fn stemCache()->bool {return HIGHLANDS && GAME_EDITS && TREES && EARTH && PACKED;}
fn strideWords()->i32 {return select(63,select(71,97+19*i32(stemCache())+21*i32(cacheStands()),HIGHLANDS),TREES);}
fn treeIndex(c:vec3i)->i32 {return dot(c&vec3i(3),vec3i(1,16,4));}
// Two vertically adjacent planting sites occupy each byte. An odd layer
// and its lower neighbor share a word. Read it once for native traversal
// and sunlight. An even layer may straddle two 64 m allocations.
fn pairWord(c:vec3i,slot:i32)->u32 {
    let i=treeIndex(c);
    let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot+63;
    let pair=(i&15)+((i>>1)&16);
    if cacheStands() {
        let a=instanceBase(slot)+pair*4;
        let words=vec4u(vec4i(geometry[a],geometry[a+1],geometry[a+2],geometry[a+3]));
        return dot(words&vec4u(255u),vec4u(1u,256u,65536u,16777216u));
    }
    return u32(bricks[addr+pair]);
}
fn layerMask(sites:u32,odd:bool)->u32 {
    let other=((sites^select(0u,0x80808080u,odd))>>7u)&0x01010101u;
    return sites&0x7f7f7f7fu&~(other*127u);
}
fn treeMask(c:vec3i,slot:i32)->u32 {
    if HIGHLANDS {return layerMask(pairWord(c,slot),(c.y&1)!=0);}
    let i=treeIndex(c);
    let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot+63;
    let word=bricks[addr+i/8];
    return (u32(word)>>u32(4*(i%8)))&15u;
}
fn quadrant(p:vec3i)->u32 {return u32(((p.x>>7u)&1)+((p.z>>6u)&2));}
// Native plant geometry uses Q15 like habitat.rs. Lighting can use
// weather() but must never feed a floating comparison back into a stand.
const UNIT:i32=32768;
fn weatherKnot(i:i32)->vec2i {
    let word=grid[i];
    return vec2i(i32(word&65535u),i32(word>>16u));
}
fn siteWeather(p:vec3i)->vec2i {
    if !WILD {return vec2i(UNIT/2);}
    let cell=clamp((p.xz>>vec2u(13))-(view.origin.xz>>vec2u(3)),vec2i(0),vec2i(28));
    let i=climateFirst()+cell.x+30*cell.y;
    let f=p.xz&vec2i(8191);
    // Keep one guard bit through both interpolation steps. The maximum
    // intermediate is 131070*8192+4096. Scale the u16 range to Q15.
    let a=(weatherKnot(i)*(8192-f.x)+weatherKnot(i+1)*f.x+2048)>>vec2u(12);
    let b=(weatherKnot(i+30)*(8192-f.x)+weatherKnot(i+31)*f.x+2048)>>vec2u(12);
    let m=(a*(8192-f.y)+b*f.y+4096)>>vec2u(13);
    return (m+2+(m>>vec2u(16)))>>vec2u(2);
}
fn siteRain(p:vec3i,moisture:i32)->i32 {
    let broad=scalar(p+vec3i(6713,821,3209),14u,64);
    let local=scalar(p,12u,64);
    return (98*32*(moisture-UNIT/2)+26*broad+23*4*local)/3200;
}
fn recruited(score:i32,fraction:i32)->i32 {
    return (score>>15u)*fraction+(((score&(UNIT-1))*fraction)>>15u);
}
// At the same XZ, an upper site requires a solid base precisely
// where the site below requires air. At most one of them can grow.
fn siteSeed(cell:vec3i,k:u32)->u32 {
    let column=select(cell,vec3i(cell.x,0,cell.z),HIGHLANDS);
    let h=hash(column,19u+k);
    // In humid woods young trees compete for gaps otherwise occupied
    // by shrubs. Use a column-wide draw to keep vertical sites exclusive.
    if EARTH && HIGHLANDS && ((h>>8u)&15u)<4u {
        return competingSeed(h,siteWeather(column*256));
    }
    return h;
}
fn competingSeed(h:u32,habitat:vec2i)->u32 {
    if 1000*habitat.y>(540+14*i32((h>>20u)&15u))*UNIT && 100*habitat.x>19*UNIT {
        return h|2048u|(1u<<17u);
    }
    return h;
}
fn poleCandidate(h:u32)->bool {
    return EARTH && ((h>>8u)&15u)>=4u && ((h&48u)==0u || (h&0x80008u)==0u);
}
fn poleSite(h:u32,cell:vec3i)->bool {
    return poleCandidate(h) && poleClimate(h,siteWeather(cell*256));
}
fn poleClimate(h:u32,site:vec2i)->bool {
    let sparse=1000*site.y<(550+12*i32((h>>16u)&15u))*UNIT;
    return (sparse || (h&0x80038u)==0u) && 1000*site.x<(400+11*i32((h>>20u)&15u))*UNIT;
}
// Earth admits roots anywhere in their 8 m square. In a 128-cell
// sector around a grid vertex, only the four incident squares can
// contribute. Their native crowns are disjoint disks. See stands.rs.
struct Stand {key:vec2i,lo:vec2i,hi:vec2i,root:vec2i}
fn cacheStands()->bool {return stemCache() && !PAGED;}
fn standPair(key:vec2i)->vec2u {
    let p=key+vec2i(vec2u(view.size.z,view.size.z>>8u)&vec2u(127u));
    let which=hash(vec3i(p.x>>4u,0,p.y>>4u),751u)&3u;
    let local=u32((p.x&127)+128*(p.y&127));
    let addr=ATLAS_VARIANTS*43904u+2u*(local+16384u*which);
    return vec2u(plants[addr],plants[addr+1u]);
}
fn traceStand(xz:vec2i,stepXZ:vec2i)->Stand {
    if EARTH && HIGHLANDS {
        let first=(xz>>vec2u(7))-vec2i((xz&vec2i(64))==vec2i(0));
        let pair=standPair(first);
        let delta=xz-first*128;
        let shift=vec4u(0u,8u,16u,24u);
        let dx=vec4i((vec4u(pair.x)>>shift)&vec4u(127u))+vec4i(0,128,0,128)-delta.x;
        let dz=vec4i((vec4u(pair.y)>>shift)&vec4u(127u))+vec4i(0,0,128,128)-delta.y;
        let d=dx*dx+dz*dz;
        let index=vec4i(0,1,2,3);
        // Minimize the same power distance as stands::owner. The
        // low two bits resolve empty-space ties in CPU order.
        let compact=((vec4u(pair.x)>>shift)&vec4u(128u))!=vec4u(0u);
        let ranked=(d-select(vec4i(3481),vec4i(1600),compact))*4+index;
        let a=min(ranked.xy,ranked.zw);
        let k=min(a.x,a.y)&3;
        // Relative signed coordinates point forward on each axis.
        // A receding, separated axis excludes that candidate for the
        // entire sector. Otherwise keep just one separating half-plane.
        let x=dx*stepXZ.x;
        let z=dz*stepXZ.y;
        let far=max(x,z);
        let test=(index!=vec4i(k))&(min(x,z)>=vec4i(-55));
        let free=vec4i(256);
        let xwall=select(free,x-56,test&(x>=z)&(x>=vec4i(56)));
        let zwall=select(free,z-56,test&(x<z)&(z>=vec4i(56)));
        let close=test&(far<vec4i(56))&(far>vec4i(0));
        let gx=min(xwall.xy,xwall.zw);
        let gz=min(zwall.xy,zwall.zw);
        var gap=vec2i(min(gx.x,gx.y),min(gz.x,gz.y));
        if any(close) {
            let gap2=select(vec4i(131072),d,close);
            let near=min(gap2.xy,gap2.zw);
            let r=max(0,((i32(sqrt(f32(min(near.x,near.y))))-60)*181)>>8u);
            gap=min(gap,vec2i(r));
        }
        let low=first*128+55;
        let key=first+vec2i(k&1,k>>1u);
        let root=xz+vec2i(dx[k],dz[k]);
        return Stand(key,max(low,xz-gap),min(low+145,xz+gap),root);
    }
    let key=xz>>vec2u(7);
    return Stand(key,key*128,key*128+127,vec2i(0));
}
fn standAt(xz:vec2i)->Stand {return traceStand(xz,vec2i(1));}
// In the horizontal plane every traversed integer sample is less than
// sqrt(2) cells from the forward ray through the current cell. Each
// coordinate differs from the exact displacement by less than one.
// Inflate both support disks by two cells and sort forward entries.
var<private> standAxisRay:vec2f;
fn firstStand(xz:vec2i,sg:vec2i,activeSites:u32)->Stand {
    if !EARTH || !HIGHLANDS {return standAt(xz);}
    let first=(xz>>vec2u(7))-vec2i((xz&vec2i(64))==vec2i(0));
    if (activeSites&(activeSites-1u))==0u {
        // A single stamp supplies the root. Avoid both the lattice
        // lookup and the four analytic tests in sparse stands.
        let k=i32(countTrailingZeros(activeSites));
        let low=first*128+64;
        return Stand(first+vec2i(k&1,k>>1u),low,low+127,vec2i(0));
    }
    let pair=standPair(first);
    let delta=xz-first*128;
    let shift=vec4u(0u,8u,16u,24u);
    let dx=vec4i((vec4u(pair.x)>>shift)&vec4u(127u))+vec4i(0,128,0,128)-delta.x;
    let dz=vec4i((vec4u(pair.y)>>shift)&vec4u(127u))+vec4i(0,0,128,128)-delta.y;
    let u=standAxisRay;
    let along=vec4f(dx)*u.x+vec4f(dz)*u.y;
    let across=vec4f(dz)*u.x-vec4f(dx)*u.y;
    let compact=((vec4u(pair.x)>>shift)&vec4u(128u))!=vec4u(0u);
    let reach=select(vec4f(3721.),vec4f(1764.),compact)-across*across;
    let h=sqrt(max(reach,vec4f(0.)));
    let d2=dx*dx+dz*dz;
    let inside=d2<=select(vec4i(3481),vec4i(1600),compact);
    let possible=(vec4u(activeSites)&vec4u(1u,2u,4u,8u))!=vec4u(0u);
    let t=select(select(vec4f(1024.),along-h,(reach>=vec4f(0.))&(along+h>=vec4f(0.))&possible),vec4f(-512.),inside&possible);
    let a=min(t.xy,t.zw);
    let b=max(t.xy,t.zw);
    let start=min(a.x,a.y);
    let second=min(max(a.x,a.y),min(b.x,b.y));
    let k=select(select(select(3,2,t.z==start),1,t.y==start),0,t.x==start);
    let key=first+vec2i(k&1,k>>1u);
    let low=first*128+55;
    var end=select(xz-low,low+145-xz,sg>vec2i(0));
    let limit=max(0,i32(second*max(abs(u.x),abs(u.y)))-2);
    if second<=2. {end=vec2i(0);}
    else if abs(u.x)>=abs(u.y) {end.x=min(end.x,limit);}
    else {end.y=min(end.y,limit);}
    let root=xz+vec2i(dx[k],dz[k]);
    return Stand(key,xz-end,xz+end,root);
}
fn standCell(site:Stand,y:i32)->vec3i {
    return vec3i(site.key.x>>1u,y,site.key.y>>1u);
}
fn standIndex(site:Stand)->u32 {
    return u32((site.key.x&1)+2*(site.key.y&1));
}
fn rootXZ(h:u32,k:u32,cell:vec3i)->vec2i {
    let offset=128*vec2i(i32(k&1u),i32(k>>1u));
    if EARTH && HIGHLANDS {
        let key=cell.xz*2+(offset>>vec2u(7));
        return offset+vec2i(standPair(key)&vec2u(127u));
    }
    let small=HIGHLANDS && ((h>>8u)&15u)<3u;
    let offsets=select(41+vec2i(i32(h%46u),i32((h>>7u)%46u)),
                       18+vec2i(i32(h%92u),i32((h>>7u)%92u)),small);
    return offsets+offset;
}
// Linear reference for conservative beam certificates.
// 4^3 denominator, then convert from 64 m units to 16 m units.
fn quarter(base:vec3i,f:vec3i)->i32 {
    let i=index3(base);
    let a=vec4i(vertex(i),vertex(i+1),vertex(i+225),vertex(i+226));
    let b=vec4i(vertex(i+50625),vertex(i+50625+1),vertex(i+50625+225),vertex(i+50625+226));
    let w=vec4i(4-f.x,f.x,4-f.x,f.x)*vec4i(4-f.z,4-f.z,f.z,f.z);
    return (dot(a*(4-f.y)+b*f.y,w)+8)>>4u;
}
// The eight corners and their axial second differences serve all
// 125 native control samples of one block. Use the same rounding and
// face restrictions as the CPU reference in volume_fbm::sculpt.
var<workgroup> strata:array<vec4i,8>;
var<workgroup> stencil:array<vec4i,8>;
struct Shape {ground:vec3i,gradient:vec3i}
fn sculpt(tile:vec3i,f:vec3i,lane:i32)->Shape {
    if lane<8 {
        let ip=tile+((vec3i(lane)>>vec3u(0,1,2))&vec3i(1));
        let i=index3(ip);
        let v=vertex(i);
        let q=ip-view.origin.xyz;
        let d=select(vec3i(0),vec3i(1,50625,225),(q>vec3i(0))&(q<vec3i(224,GRID_LAYERS-1,224)));
        let sums=vec3i(vertex(i-d.x)+vertex(i+d.x),vertex(i-d.y)+vertex(i+d.y),vertex(i-d.z)+vertex(i+d.z));
        let delta=vec3i(vertex(i+d.x)-vertex(i-d.x),vertex(i+d.y)-vertex(i-d.y),vertex(i+d.z)-vertex(i-d.z));
        let slope=abs(delta.x)+abs(delta.z)-abs(delta.y);
        strata[lane]=vec4i(delta,clamp((slope+40)>>2u,0,64));
        stencil[lane]=vec4i(sums-2*v,v);
    }
    workgroupBarrier();
    var total=0;
    var base=0;
    var exposure=vec4i(0);
    var lo=32767;
    var hi=-32768;
    let influence=f*(4-f);
    for(var j=0;j<8;j++){
        let bit=(vec3i(j)>>vec3u(0,1,2))&vec3i(1);
        let w=select(4-f,f,bit==vec3i(1));
        let weight=w.x*w.y*w.z;
        exposure+=weight*strata[j];
        let v=stencil[j].w;
        let lap=stencil[j].xyz;
        lo=select(lo,min(lo,v),weight>0);
        hi=select(hi,max(hi,v),weight>0);
        base+=weight*v;
        total+=weight*dot(influence,lap);
    }
    let start=(base+8)>>4u;
    let corrected=clamp(((base<<5u)-total+256)>>9u,4*lo,4*hi);
    // Match the face-local support ceiling in volume_fbm::sculpt.
    let ground=vec3i(clamp(corrected,start-CURVE,start+CURVE),8*max(0,hi)-14,exposure.w>>6u);
    return Shape(ground,(exposure.xyz+32)>>vec3u(6));
}

// A 16 m control lies at a lattice point of octave 8 and on
// a vertex or edge midpoint of the octave 9 simplex subdivision.
fn reliefAtControl(p:vec3i)->i32 {
    let cell=p>>vec3u(8);
    let base=cell>>vec3u(1);
    let parity=cell&vec3i(1);
    let a=simplexCorners(cell,8u,32,vec3i(0),vec3i(0));
    let b=simplexCorners(base,9u,32,parity,vec3i(0));
    return a.x+b.x+b.y;
}
var<workgroup> unfiltered:array<i32,125>;
var<workgroup> knots:array<i32,126>;
// One four-bit slope cost per shared 16 m vertex. The two sides of a
// 64 m face share its tangential knots but not each other's interior.
// For the normal axis use the centered 64 m gradient from sculpt. Both
// spacings store density differences in the same units per native cell.
var<workgroup> soilCosts:array<i32,128>;
fn slopeCost(j:i32,f:vec3i,coarse:vec3i)->i32 {
    let step=select(vec3i(0),vec3i(1,25,5),(f>vec3i(0))&(f<vec3i(4)));
    let lo=vec3i(knots[j-step.x],knots[j-step.y],knots[j-step.z]);
    let hi=vec3i(knots[j+step.x],knots[j+step.y],knots[j+step.z]);
    let d=select(coarse,hi-lo,step!=vec3i(0));
    if d.y>=0 {return 15;}
    let lateral=abs(d.xz);
    let slope=32*max(lateral.x,lateral.y)+13*min(lateral.x,lateral.y);
    return min(15,(slope-2*d.y)/(-4*d.y));
}
fn slopePossible(i:i32)->bool {
    // 4 * 11 is the largest tolerance. A convex blend of eight
    // costs at or above that threshold cannot support any shoot.
    let lo=vec4i(soilCosts[i],soilCosts[i+1],soilCosts[i+5],soilCosts[i+6]);
    let hi=vec4i(soilCosts[i+25],soilCosts[i+26],soilCosts[i+30],soilCosts[i+31]);
    return any(min(lo,hi)<vec4i(11));
}
@compute @workgroup_size(125)
fn expand(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) idx:u32) {
    // Previously scheduled rows of the immutable page are complete.
    let first=select(0,view.origin.w>>10u,PAGED);
    let b=i32(group.x+group.y*256u)+first*256;
    let n=bricks[slotHeader()];
    if b>=n {return;}
    let tile=bricks[slotHeader()+2+b];
    let base=view.origin.xyz+vec3i(tile%225,tile/50625,(tile/225)%225);
    let j=i32(idx);
    let p=base*1024+vec3i(j%5,j/25,j/5%5)*256;
    // On the last grid plane extrapolate within the closed boundary
    // simplex. The vertex opposite the upper plane has zero weight.
    let limit=(view.origin.xyz+vec3i(224,GRID_LAYERS-1,224))*1024;
    let anchor=min(p,limit-1);
    let coarse=sample3(anchor,10u,64);
    var value64=coarse.w+dot(p-anchor,coarse.xyz);
    var ceiling=32767;
    var cliff=0;
    var centered=vec3i(0);
    if HIGHLANDS {
        let shape=sculpt(base,(p-base*1024)>>vec3u(8),j);
        value64=shape.ground.x*256;
        ceiling=shape.ground.y;
        cliff=shape.ground.z;
        centered=shape.gradient;
    }
    var relief=reliefAtControl(p);
    if HIGHLANDS {
        let q=vec3i(p.x+(p.z>>1u),p.y>>3u,p.z-(p.x>>1u))+vec3i(3919,1163,671);
        let joint=scalar(q,9u,32)>>8u;
        let tooth=scalar(q+vec3i(4181,203,1821),8u,32)>>8u;
        let cut=clamp(122-6*abs(joint+tooth/2),0,112);
        // Limit cuts to the spare density outside the unresolved band.
        // This preserves the strong and weak classifications of every
        // 16 m control, including those capped by the support ceiling.
        let spare=(3*max(0,abs((value64>>8u)+relief)-15))>>2u;
        relief=max(-96,relief-min(spare,(cliff*cut)>>6u));
    }
    var knot=min(ceiling,(value64>>8u)+relief);
    if HIGHLANDS {
        unfiltered[j]=knot;
        workgroupBarrier();
        // Match Recipe::quarter_knot. A face shared with another brick
        // must use only neighbors on that face. Reading a separate array
        // makes this one simultaneous test, independent of lane order.
        if knot> -14 && knot<=14 {
            let f=vec3i(j%5,j/25,j/5%5);
            let step=select(vec3i(0),vec3i(1,25,5),(f>vec3i(0))&(f<vec3i(4)));
            let lo=vec3i(unfiltered[j-step.x],unfiltered[j-step.y],unfiltered[j-step.z]);
            let hi=vec3i(unfiltered[j+step.x],unfiltered[j+step.y],unfiltered[j+step.z]);
            if all(max(lo,hi)<=vec3i(14)) {
                knot=min(knot,max(-14,(value64>>8u)-96));
            }
        }
    }
    let start=slotHeader()+2+bricks[slotHeader()+1];
    if PACKED {
        knots[j]=knot;
        workgroupBarrier();
        let slot=tileSlot(tile);
        let addr=start+strideWords()*slot;
        if stemCache() {
            soilCosts[j]=slopeCost(j,vec3i(j%5,j/25,j/5%5),centered);
            workgroupBarrier();
            if j<16 {
                var word=0u;
                for(var k=0;k<8;k++){
                    word|=u32(soilCosts[8*j+k])<<u32(k*4);
                }
                bricks[addr+99+j]=i32(word);
            }
        }
        if TREES {
            if j<64 {
                let local=vec3i(j%4,j/16,j/4%4);
                let c=base*4+local;
                let i=dot(local,vec3i(1,25,5));
                let lo=vec4i(knots[i],knots[i+1],knots[i+5],knots[i+6]);
                let hi=vec4i(knots[i+25],knots[i+26],knots[i+30],knots[i+31]);
                // All eight values <= -14 prove the entire simplex
                // cell clear of rock even with the fine octaves
                // (-14*256 + 3776 - 248 <= 0). Flora is separate.
                // The aperture and 16 m climate certificate depend only
                // on the site, so compute them once at brick expansion.
                var band=coverBand(c.y*256);
                if band>0 {
                    let upperAir=coverClimate(c*256+128)+8;
                    // Ineligible even for the most tolerant native shoot.
                    // This rejects entire cliff cells before tracing any
                    // detailed density or sampling individual pigments.
                    if upperAir.y<26 || upperAir.x<18 || upperAir.x-max(0,c.y*256+1120)/157<10 ||
                       !slopePossible(i) {
                        band=0;
                    } else {
                        atomicOr(&stemBits[j/32],1u<<u32(j%32));
                        // Each axis moves at most 4/256 of the climate
                        // interval from the centre. Bilinear weights
                        // bound the total wetness increase by 8. All
                        // vertical layers share the same XZ climate.
                        let level=u32((shootBonus(upperAir.y)+511)>>9u);
                        atomicOr(&stemHeights,level<<u32(2*(j&15)));
                    }
                }
                if HIGHLANDS && any(max(lo,hi)>vec4i(-14-band/256)) {
                    atomicOr(&rockBits[j/32],1u<<u32(j%32));
                }
                // With the full tail, -14*256 is still air and 15*256
                // is still solid. Keep every possible upright bracket.
                let floorSite=select(any(lo>vec4i(14)) && any(hi<vec4i(-14)),
                    any(lo>vec4i(-14)) && any(hi<vec4i(15)),EARTH && HIGHLANDS);
                let ceilingSite=HIGHLANDS && any(hi>vec4i(14)) && any(lo<vec4i(-14));
                if c.y>=select(-5,-6,HIGHLANDS) && c.y<select(15,127,EARTH) && (floorSite || ceilingSite) {
                    if HIGHLANDS {
                        sites[atomicAdd(&siteCount,1u)]=j;
                    } else {
                        var mask=0u;
                        for(var k=0u;k<4u;k++){
                            if habitat(c,lo,hi,k)!=0u {mask|=1u<<k;}
                        }
                        atomicOr(&grove[j/8],mask<<u32(4*(j%8)));
                    }
                }
            }
            workgroupBarrier();
            if HIGHLANDS {
                // Run the four root searches in parallel. The common case
                // has only a few planting cells among the 64 candidates.
                let count=4u*atomicLoad(&siteCount);
                for(var job=idx;job<count;job+=125u){
                    let site=sites[job>>2u];
                    let k=job&3u;
                    let local=vec3i(site%4,site/16,site/4%4);
                    let i=dot(local,vec3i(1,25,5));
                    let lo=vec4i(knots[i],knots[i+1],knots[i+5],knots[i+6]);
                    let hi=vec4i(knots[i+25],knots[i+26],knots[i+30],knots[i+31]);
                    let code=rootCode(base*4+local,lo,hi,k);
                    if code!=0u {
                        let layer=select(0u,128u,(site&16)!=0);
                        atomicOr(&grove[(site&15)+((site>>1)&16)],(code|layer)<<(8u*k));
                        atomicOr(&coverBits,1u<<u32(site%16));
                    }
                }
                workgroupBarrier();
            }
            if cacheStands() {
                // The byte selects the unique live layer, including at
                // negative elevations. One writer owns each descriptor.
                for(var rank=j;rank<128;rank+=125) {
                    let pair=rank>>2u;
                    let k=u32(rank&3);
                    let packed=(atomicLoad(&grove[pair])>>(8u*k))&255u;
                    var word=0u;
                    if packed!=0u {
                        let local=vec3i(pair&3,((pair>>3u)&2)+i32(packed>>7u),(pair>>2u)&3);
                        let cell=base*4+local;
                        let code=packed&127u;
                        let h=siteSeed(cell,k);
                        let root=rootXZ(h,k,cell);
                        let kind=plantKind(h,cell,k,code);
                        stampCanopy(local,root,code,kind);
                        let xy=vec2u(root)&vec2u(127u);
                        word=packed|(xy.x<<8u)|(xy.y<<15u)|((h&0x70000u)<<7u)|(u32(kind)<<26u);
                    }
                    geometry[instanceBase(slot)+rank]=i32(word);
                }
                workgroupBarrier();
                if j<10 {bricks[addr+63+j]=i32(atomicLoad(&canopyInterior[j]));bricks[addr+73+j]=i32(atomicLoad(&canopyEdges[j]));}
            }
            if stemCache() && j<2 {bricks[addr+97+j]=i32(atomicLoad(&stemBits[j]));}
            if stemCache() && j==0 {bricks[addr+115]=i32(atomicLoad(&stemHeights));}
            if HIGHLANDS && j<2 {bricks[addr+95+j]=i32(atomicLoad(&rockBits[j]));}
            if !cacheStands() && j<select(8,32,HIGHLANDS) {bricks[addr+63+j]=i32(atomicLoad(&grove[j]));}
        }
        if j<63 {
            var hi=knots[2*j+1];
            if TREES && HIGHLANDS && j==62 {hi=i32(atomicLoad(&coverBits));}
            bricks[addr+j]=(knots[2*j]&65535)|(hi<<16u);
        }
    } else {bricks[start+125*tileSlot(tile)+j]=knot;}
}
fn control(i:i32)->i32 {
    if CACHE {return bricks[i];}
    return vertex(i);
}

override EXACT:bool=false;
override TREES:bool=false;
var<private> treeStep:vec3i;
var<private> treeWall:vec3i;
var<private> plant:i32;
// The full game history retains a signed 32-bit hit. Bit 29 marks shoots,
// bit 30 carries the seasonal response of the actual model through reuse.
// This is lighting metadata only and is excluded from native hit records.
const SEASONAL:i32=1<<30u;
fn seasonTag(kind:i32)->i32 {
    // Temperate broadleaf forms 2,3,5,7,8,45,46,49,53,54,62 and the short
    // forked larch 58. Keep tropical evergreen crowns and shrubs green.
    let young=(1u<<2u)|(1u<<3u)|(1u<<5u)|(1u<<7u)|(1u<<8u);
    let mature=(1u<<13u)|(1u<<14u)|(1u<<17u)|(1u<<21u)|(1u<<22u)|(1u<<26u)|(1u<<30u);
    let mask=select(young,mature,kind>=32);
    return i32((mask>>(u32(kind)&31u))&1u)*SEASONAL;
}

// The sculpt cap 8*max(0,hi)-14 keeps a face with no positive
// coarse controls at or below -14. A shared knot above this cutoff
// excludes uniform air in every allocation touched by a crown.
fn sharedSupport(p:vec3i,face:vec4i,cutoff:i32)->bool {
    let t=p.xz&vec2i(1023);
    let l=t<=vec2i(968);
    let r=t>=vec2i(55);
    let mask=vec4<bool>(l.x,r.x,l.x,r.x)&vec4<bool>(l.y,l.y,r.y,r.y);
    return any(mask&(face>vec4i(cutoff)));
}
fn rootWeights(root:vec2i)->vec4i {
    let a=min(root.x,root.y);
    let b=max(root.x,root.y);
    return vec4i(256-b,select(0,b-a,root.x>=root.y),select(0,b-a,root.y>root.x),a);
}
// A face is shared by both vertical owners. Use strict positive solid
// throughout, including the extrema of the asymmetric residual range.
fn rootSolid(p:vec3i,d:i32)->bool {
    if d>bandLimit() || d<=bandBias()-bandLimit() {return d>0;}
    let mid=d+broadDetail(p);
    if mid>704 || mid<=select(-648,-664,earthBands()) {return mid>0;}
    return mid+shortDetail(p)>0;
}
fn uprightSupport(seed:vec3i,weights:vec4i,lo:vec4i,hi:vec4i)->bool {
    let lowerFace=dot(lo,weights);
    let upperFace=dot(hi,weights);
    // Reject sheer faces even when a column straddles solid rock.
    let slope=abs(lo.y+lo.w-lo.x-lo.z)+abs(lo.z+lo.w-lo.x-lo.y);
    if 128*slope>lowerFace-upperFace {return false;}
    if !EARTH || !HIGHLANDS {return lowerFace>3776 && upperFace<= -3776;}
    if lowerFace<= -3528 || upperFace>3776 || !sharedSupport(seed,lo,-14) {return false;}
    // Neighbouring layers ask opposite questions at exactly the same
    // point. Zero belongs to the air half, as in the native terrain.
    return rootSolid(seed,lowerFace) && !rootSolid(seed+vec3i(0,256,0),upperFace);
}
// Project to the approximate native surface for ecological sampling.
// Endpoints within their unresolved residual band agree exactly on the
// shared face. The signed 16-bit controls keep 256*a in range.
fn shelterLift(lower:i32,upper:i32)->i32 {
    let a=max(0,lower-3776);
    let b=max(0,-upper-3528);
    return select(128,256*a/max(1,a+b),a+b!=0);
}
// Salt exposure across the plane 10 m above sea level. Use the ratio
// of coarse densities only for habitat. Each real attachment still
// passes uprightSupport and the native bisection in rootCode.
fn inland(layer:i32,h:u32,lowerFace:i32,upperFace:i32,area:i32,grove:i32)->bool {
    let rank=i32((h*0x85ebca6bu)>>24u);
    let line=rank-84-(area>>12u)-(grove>>10u);
    let a=lowerFace>>9u;
    let b=upperFace>>9u;
    return 256*select(a,b,layer== -6)>line*(a-b);
}
// Preserve the original Highlands world and its existing save identity.
fn classicFamily(seed:vec3i,layer:i32,h:u32,wet:f32)->u32 {
    let draw=f32(h>>24u);
    if !HIGHLANDS {return select(0u,1u,wet>= -.18 && draw<=168.+300.*wet);}
    let area=scalar(seed+vec3i(711,1179,5513),11u,64);
    let grove=scalar(seed+vec3i(853,198,738),9u,64);
    let shelter=f32(area)/131072.+.65*f32(grove)/32768.;
    let alpine=max(0.,f32(layer-9))*36.;
    let chance=145.+206.*wet+234.*shelter-alpine;
    let roll=(h>>8u)&15u;
    var family=1u;
    if layer== -6 {
        if draw>176.+96.*shelter {return 0u;}
    } else if wet< -.20 {
        let density=select(42.,107.,roll<3u);
        if roll==3u || layer>6 || draw>density+47.*shelter {return 0u;}
        family=select(107u,86u,roll<3u);
    } else if roll>=4u && (h&3u)==0u && layer>= -4 && layer<=9 &&
        wet<.32 && shelter<.06 && draw<204.+60.*shelter {
        family=86u;
    } else if draw>chance && !(roll<2u && draw<201.+84.*wet) {return 0u;}
    if family==1u && layer!= -6 && layer<3 && roll>=4u && (h&3u)!=0u {
        let heat=(.5-weather(seed).x)+.76*f32(scalar(seed+vec3i(817,-3001,2000),15u,64))/2097152.;
        let coast=f32(max(0,layer+5))*.039;
        if heat+coast<.035+.24*wet+.12*shelter {family=86u;}
    }
    return family;
}
fn earthStand(shelterPoint:vec3i)->vec3i {
    // Match stand_fields in habitat.rs. Pairwise sums counter the
    // simplex diagonal stretch. Split x + z before it can overflow.
    let v=shelterPoint-(shelterPoint>>vec3u(2));
    let q=vec3i(v.x+v.y,v.y+v.z,v.z+(v.x&2047));
    let origin=vec3i(0,0,v.x>>11u);
    let grove=scalarRelative(q+vec3i(853,198,738),9u,64,4*origin);
    let gaps=scalarRelative(q+vec3i(107,65,3047),9u,64,4*origin);
    // Break straight shelter contours using the two existing 32 m
    // fields. The sample can move up to 32 m on either axis.
    let bend=vec3i((grove+gaps)>>7u,0,(grove-gaps)>>7u);
    let area=scalarRelative(q+bend+vec3i(711,1179,5513),11u,64,origin);
    return vec3i(area,grove,gaps);
}
// Recruitment is independent of the attachment search. Native roots
// supply both signed faces and their Q15 weather. The distant display
// can reuse every site law without reading a nonresident brick.
fn earthFamily(cell:vec3i,h:u32,shelterPoint:vec3i,conditions:vec2i,wet:i32,
               lowerFace:i32,upperFace:i32,pole:bool)->u32 {
    var family=1u;
    let fields=earthStand(shelterPoint);
    let area=fields.x;
    let grove=fields.y;
    let gaps=fields.z;
    let shelter=(25*area+65*grove)/100;
    let warmth=conditions.x;
    if 100*warmth>68*UNIT && cell.y> -5 && cell.y<=6 && 100*conditions.y+9*shelter<12*UNIT {return 0u;}
    let exposure=max(0,shelterPoint.y*(UNIT/256)-6*UNIT-108*warmth);
    let tundra=max(0,19*UNIT-100*warmth)*18;
    // Drought and frost open gaps even in otherwise sheltered
    // stands. Keep the same ecological thresholds in habitat.rs.
    let sites=65*UNIT+574*wet+688*shelter+129*max(0,warmth-46*UNIT/100)-19*exposure-tundra;
    let humid=clamp((conditions.y-56*UNIT/100)*4,0,UNIT);
    let recruits=(humid*clamp(warmth*6-65*UNIT/100,0,UNIT))>>15u;
    // Reuse the shelter and gap fields to open wet forest in exposed
    // places. Keep at least one eighth of the nursery contribution.
    let opening= -(area>>1u)-((grove+gaps)>>2u)-UNIT/2;
    let vacant=(recruits*clamp(opening,0,7*UNIT/8))>>15u;
    let recruitment=recruits-vacant;
    let nursery=236*UNIT+84*wet+95*gaps-19*exposure-tundra;
    let chance=min(max(sites,recruited(nursery,recruitment)),182*UNIT+clamp(wet*135,0,61*UNIT)+67*gaps+46*recruitment);
    let roll=(h>>8u)&15u;
    let draw=i32(h>>24u)*UNIT;
    let strand=cell.y<= -5 && roll>=4u && 100*warmth>=10*UNIT && 100*wet>= -20*UNIT;
    let woody=strand && inland(cell.y,h,lowerFace,upperFace,area,grove);
    if cell.y== -6 {
        if woody && draw<=chance && !pole {family=107u;}
        else if draw>176*UNIT+96*shelter {return 0u;}
    } else if strand && !woody {
        if (h&3u)!=0u || draw>176*UNIT+96*shelter || pole {return 0u;}
        family=86u;
    } else if 100*warmth<10*UNIT || (cell.y-18)*UNIT>108*warmth {
        if roll>=3u || draw>104*UNIT+162*wet+76*shelter {return 0u;}
    } else if roll<3u && 1000*wet> -285*UNIT && 100*shelter<28*UNIT {
        // Retain an ordinary ground site for the meadow.
    } else if 100*wet< -20*UNIT && 100*warmth>54*UNIT {
        let small=roll<3u;
        let density=select(24,78,small)*UNIT-clamp(-wet-27*UNIT/100,0,24*UNIT/100)*420;
        if roll==3u || cell.y>6 || draw>density+47*shelter {return 0u;}
        family=select(107u,86u,small);
    } else {
        // Palms exclude h&3 == 0. Reuse those broad, non-palm sites
        // for flowering shrubs along the dry edges of the groves.
        if roll>=4u && (h&3u)==0u && cell.y>= -4 && cell.y<=9 &&
            100*conditions.y<59*UNIT && 100*wet<32*UNIT && 100*shelter<6*UNIT && draw<204*UNIT+60*shelter {
            family=86u;
        } else if draw>chance && !(roll<2u && draw<201*UNIT+84*wet) {
            if roll<4u || (h&3u)!=0u || draw>=chance+128*vacant || pole {return 0u;}
            family=86u;
        }
    }
    // Near the coast, sheltered palm groves alternate with ordinary
    // trees. Reject unsuitable draws before sampling the heat field.
    let recruit=select(family==1u,family==107u,cell.y== -6);
    if recruit && cell.y<3 && roll>=4u && (h&3u)!=0u && 100*warmth>72*UNIT {
        let rank=i32((h*0x27d4eb2du)>>24u);
        let palms=157+((area*3)>>12u)+(grove>>9u)-21*max(0,cell.y+5);
        if rank<palms {
            let thermal=scalar(shelterPoint+vec3i(817,-3001,2000),15u,64);
            let heat=1000*(UNIT/2-warmth)+((95*thermal)>>3u);
            let coast=max(0,cell.y+5)*39*UNIT;
            if heat+coast<35*UNIT+240*wet+120*shelter {family=86u;}
        }
    }
    return family;
}
// One candidate per 8 x 16 x 8 m cell. Upright models need rock
// at the base and air above it. Hanging deposits reverse this test.
// Root columns have a fixed orientation across every vertical layer.
fn habitat(cell:vec3i,lo:vec4i,hi:vec4i,k:u32)->u32 {
    let h=siteSeed(cell,k);
    let root=rootXZ(h,k,cell);
    let weights=rootWeights(root);
    let seed=cell*256+vec3i(root.x,0,root.y);
    // Half the wide shrub sites look up instead of down. The
    // orientation stays fixed through the entire XZ column.
    if HIGHLANDS && ((h>>8u)&15u)==3u && (h&32u)!=0u {
        if cell.y== -6 || dot(lo,weights)> -3776 || dot(hi,weights)<=3776 {return 0u;}
        if !EARTH {return select(0u,86u,rainfall(seed)>= -.15);}
        if !sharedSupport(seed,hi,14) {return 0u;}
        return select(0u,86u,100*siteRain(seed,siteWeather(seed).y)>= -15*UNIT);
    }
    if !uprightSupport(seed,weights,lo,hi) {return 0u;}
    var family=1u;
    var caveWet=false;
    if EARTH && HIGHLANDS {
        let shelterPoint=seed+vec3i(0,shelterLift(dot(lo,weights),dot(hi,weights)),0);
        let conditions=siteWeather(seed);
        let wet=siteRain(shelterPoint,conditions.y);
        caveWet=100*wet> -15*UNIT;
        family=earthFamily(cell,h,shelterPoint,conditions,wet,dot(lo,weights),dot(hi,weights),poleSite(h,cell));
        if family==0u {return 0u;}
    } else {
        let wet=rainfall(seed);
        family=classicFamily(seed,cell.y,h,wet);
        if family==0u {return 0u;}
        caveWet=wet> -.15;
    }
    // Between successive grid planes the trilinear reference in a
    // vertical column is affine. The upper face of this 16 m site
    // is already known clear. Test the planes above it. Use 25 cm steps in XZ so the dot
    // products fit in a signed word. Allow some clearance for detail.
    if HIGHLANDS {
        let xz=(seed.xz&vec2i(1023))>>vec2u(2);
        let planeWeights=vec4i(256-xz.x,xz.x,256-xz.x,xz.x)*vec4i(256-xz.y,256-xz.y,xz.y,xz.y);
        let start=seed>>vec3u(10);
        for(var y=((seed.y+256)>>10u)+1;y<=TOP;y++){
            let i=index3(vec3i(start.x,y,start.z));
            let row=vec4i(vertex(i),vertex(i+1),vertex(i+225),vertex(i+226));
            let roof=dot(row,planeWeights);
            if roof> -18*65536 {
                return select(0u,107u,cell.y!= -6 && ((h>>8u)&15u)<3u && roof>48*65536 && caveWet);
            }
        }
    } else {
        for(var i=1;i<=6;i++){
            if scalar(seed+vec3i(0,512*i,0),10u,64)>0 {return 0u;}
        }
    }
    return family;
}
@group(0) @binding(8) var<storage,read> plants:array<u32>;
// Model orientation follows the seed. Empty atlas pages report how
// far the native ray may travel before it could touch a populated page.
// Within a layer the 127 nonzero indices select both an elevation
// and a plant family. Reserve the finest brackets for small plants.
fn rootLift(code:u32)->i32 {
    let start=select(86,107,code>=107u);
    return select(3*(i32(code)-1),12*(i32(code)-start),code>=86u);
}
fn plantCode(mask:u32,k:u32)->u32 {
    if HIGHLANDS {return (mask>>(8u*k))&127u;}
    return (mask>>k)&1u;
}
// A model can span a second 16 m layer. Species and maturity are
// independent of the remaining space above its root in this layer.
fn plantKind(h:u32,cell:vec3i,k:u32,code:u32)->i32 {
    var conditions=vec2i(0);
    if EARTH && HIGHLANDS {conditions=siteWeather(cell*256);}
    return plantKindAt(h,cell,k,code,conditions);
}
fn plantKindAt(h:u32,cell:vec3i,k:u32,code:u32,conditions:vec2i)->i32 {
    let kind=select(i32((h>>14u)&3u),i32((h>>14u)&1u),cell.y>=8);
    if !HIGHLANDS {return kind;}
    let pole=poleCandidate(h) && poleClimate(h,conditions);
    let roll=(h>>8u)&15u;
    // The low shore occupies [-96,-80) m. Grass starts above
    // the ordinary swash line, while rocks extend into the surf.
    if cell.y== -6 && code<86u {
        if rootLift(code)<54 {return 37+i32((h>>22u)&1u);}
        let base=select(select(30,32,rootLift(code)>=126 && roll>=9u),28,roll<3u || pole);
        return base+i32((h>>22u)&1u);
    }
    if pole {
        if code>=86u {return 24+i32((h>>22u)&1u);}

        return 51+i32((h>>22u)&1u);
    }
    let conifer=cell.y>=8 || kind<2;
    // The shore uses 86..106 for palms and 107..127 for forest.
    if code>=86u && !(cell.y== -6 && code>=107u) {
        var base=select(16,18,code>=107u)+select(0,4,roll<4u);
        if code<107u && roll<3u {base=24;}
        if code<107u && roll>=4u && (h&3u)==0u {return 42+((i32(roll)-4)>>2u);}
        if code>=107u && roll>=4u && roll<9u {base=26;}
        return base+i32((h>>22u)&1u);
    }
    if EARTH && roll<3u && (h&7u)!=0u {
        let site=conditions;
        let temp=2500*site.x-16*max(0,cell.y+4)*UNIT;
        if temp<425*UNIT {return 15;}
        if temp<900*UNIT {return 36;}
        if 100*site.y<49*UNIT {return 34;}
        return select(12,35,100*site.y<70*UNIT);
    }
    if roll==0u {
        if cell.y== -5 {return 13;}
        return select(12,14,cell.y>5 || (h&32u)!=0u);
    }
    if (roll==1u && (h&64u)!=0u) || (roll==2u && (h&3u)==0u && cell.y<7) {
        let form=i32((h>>22u)&3u);
        return select(33+form,15,form==0);
    }
    if roll==1u {return 11;}
    if roll==2u {return 9;}
    if roll==3u {return 10;}
    if EARTH {
        let local=conditions;
        // Level 10 reads signed terrain controls. Use the same hashed
        // 128 m habitat noise as the CPU for root cohorts.
        let soil=scalar(cell*256+vec3i(913,777,117),11u,64)>>2u;
        let age=i32((h>>13u)&127u);
        let vigor=100*local.y+28*soil+54*age*(UNIT/128)-32*UNIT;
        let summer=100*local.x+13*soil;
        let forest=clamp(500*local.y-275*UNIT,0,100*UNIT);
        let key=cell.xz*2+vec2i(i32(k&1u),i32(k>>1u));
        let mature=age>=16 && 100*vigor>5100*UNIT-14*forest && 100*local.y>40*UNIT;
        let compact=mature && (standPair(key).x&128u)!=0u;
        if 25*summer<(650+14*cell.y+200*i32((h>>14u)&3u))*UNIT {
            if compact {return 61;}
            if mature {
                let form=i32(h&7u);
                if form<3 {return 48;}
                if form<6 {return 54+form;}
                return select(60,58,age<=70);
            }
            if vigor<31*UNIT {return 41;}
            if vigor<55*UNIT {return select(40,1,(h&8u)!=0u);}
            return select(0,39,(h&8u)!=0u);
        }
        if summer>64*UNIT && 100*local.y+15*soil<46*UNIT && age>=24 {return 8;}
        if compact {return select(62,63,summer>58*UNIT);}
        if mature && 100*local.y+18*soil>61*UNIT && (h&0x60u)!=0u {
            return 53+2*i32(summer>58*UNIT)+i32((h>>22u)&1u);
        }
        if mature && (h&128u)!=0u {return select(49,50,100*local.y>70*UNIT && summer>51*UNIT);}
        if mature {return select(select(45,46,vigor<78*UNIT),47,summer>72*UNIT && (h&4u)!=0u);}
        if summer>72*UNIT && vigor>72*UNIT && (h&4u)!=0u {return 4;}
        if age<=11 || vigor<32*UNIT {return 7;}
        if age<=23 || vigor<51*UNIT {return 5;}
        return select(2,3,vigor<72*UNIT);
    }
    if roll<6u {return select(7,8,conifer);}
    if roll<8u {return select(5,6,conifer);}
    if roll<10u {return select(3,4,conifer);}
    if conifer && roll<=12u {return 39+i32(roll)-10;}
    return kind;
}
// Search a bracket with one solid endpoint. A nonmonotone column
// may have multiple surfaces. Every attachment is still a solid cell.
fn rootCode(cell:vec3i,lo:vec4i,hi:vec4i,k:u32)->u32 {
    let family=habitat(cell,lo,hi,k);
    if family==0u {return 0u;}
    let h=siteSeed(cell,k);
    let r=rootXZ(h,k,cell);
    // Ceiling deposits end at y=99 above their local start.
    // Bracket their last air and first solid samples in reverse.
    let hanging=family==86u && ((h>>8u)&15u)==3u;
    var low=select(family,85u,hanging);
    var high=select(family+select(85u,21u,family!=1u),100u,hanging);
    for(var i=0;i<8;i++) {
        if high==low+1u {break;}
        let code=(low+high)/2u;
        let y=rootLift(code)+select(0,99,hanging);
        let mx=max(max(r.x,r.y),y);
        let mn=min(min(r.x,r.y),y);
        let md=r.x+r.y+y-mx-mn;
        let first=select(select(lo.z,hi.x,mx==y),lo.y,mx==r.x);
        let second=select(select(hi.z,lo.w,mn==y),hi.y,mn==r.y);
        let d=lo.x*(256-mx)+first*(mx-md)+second*(md-mn)+hi.w*mn;
        let solid=rootSolid(cell*256+vec3i(r.x,y,r.y),d);
        if solid!=hanging {low=code;}else{high=code;}
    }
    if cell.y== -6 {
        if family!=1u {return select(0u,low,rootLift(low)>=126);}
        let roll=(h>>8u)&15u;
        // Even the lowest embedded stone begins at lift 54.
        // Reserve lower lifts for submerged shoots on wide sites.
        if rootLift(low)<63 {return select(0u,low,rootLift(low)<54 && roll>=3u && !poleSite(h,cell));}
        // Bury the lower part of an outcrop. Its centre still
        // contains the tested solid cell. Grass keeps its root.
        if poleSite(h,cell) || roll<9u || rootLift(low)<126 {low-=select(3u,1u,roll<3u || poleSite(h,cell));}
    }
    if hanging {return select(0u,high,high>86u && high<100u);}
    return low;
}

fn modelBounds(kind:i32)->vec2i {
    // One radius and exclusive height per Highlands model at atlas end.
    let info=plants[arrayLength(&plants)-ATLAS_VARIANTS+u32(kind)];
    return vec2i(i32(info&255u),i32(info>>8u));
}
struct Instance {root:vec2i, orientation:u32, kind:i32}
fn stampedPair(c:vec3i,k:u32,b:i32)->u32 {
    if b<0 {return 0u;}
    let i=treeIndex(c);
    let pair=(i&15)+((i>>1)&16);
    return u32(geometry[instanceBase(b)+4*pair+i32(k)]);
}
// Return a packed stamp whose bit 7 identifies the lower owner. A
// pair represents the even layer and the odd layer directly above.
fn stampAt(c:vec3i,k:u32,index:i32,slot:i32)->u32 {
    let i=index3(c>>vec3u(2));
    var b=slot;
    if i!=index {b=tileSlot(i);}
    let word=stampedPair(c,k,b);
    if (c.y&1)!=0 {return word^128u;}
    if word!=0u && (word&128u)==0u {return word;}
    if (c.y&3)==0 {b=tileSlot(i-50625);}
    let lower=stampedPair(c-vec3i(0,1,0),k,b);
    return select(0u,lower,(lower&128u)!=0u);
}
fn instanceAt(cell:vec3i,k:u32,site:Stand,code:u32,word:u32)->Instance {
    if cacheStands() {
        let local=vec2i((vec2u(word)>>vec2u(8u,15u))&vec2u(127u));
        let root=local+128*vec2i(i32(k&1u),i32(k>>1u));
        return Instance(root,(word>>7u)&0x70000u,i32(word>>26u));
    }
    let h=siteSeed(cell,k);
    if EARTH && HIGHLANDS {
        return Instance(site.root-cell.xz*256,h,plantKind(h,cell,k,code));
    }
    return Instance(rootXZ(h,k,cell),h,plantKind(h,cell,k,code));
}
// Included only in local hit audits. Save these register counters
// alongside a continuation so the two passes form one measurement.
var<private> auditQueries:vec4u;
fn plantAt(p:vec3i,sg:vec3i,code:u32,cell:vec3i,record:Instance) {
    if AUDIT_HITS && !PAGED {auditQueries.y++;}
    let root=record.root;
    let h=record.orientation;
    let local=p-cell*256;
    let offset=local.xz-root;
    let rot=select(offset,offset.yx,(h&65536u)!=0u);
    let xz=rot*select(vec2i(1),vec2i(-1),(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u))+56;
    let lift=rootLift(code);
    let u=vec3i(xz.x,local.y-lift,xz.y);
    let kind=record.kind;
    var excess=max(-u,u-vec3i(111,223,111));
    if HIGHLANDS {
        var bounds=modelBounds(kind);
        if GAME_EDITS && (u32(view.shadow.w)&CROWN_PROBES)!=0u {
            // Exact top of the surviving atlas instance. Hash collisions
            // fall through to the unmodified atlas and point edit walk.
            let base=cell*256+vec3i(root.x,lift,root.y);
            let slot=(u32(base.x)*73u+u32(base.z)*37u)&127u;
            let entry=view.crowns[slot];
            if entry.w>0 && all(entry.xyz==base) {bounds.y=min(bounds.y,(entry.w&255)-1);}
        }
        let sides=abs(rot)-bounds.x;
        excess=max(excess,vec3i(sides.x,u.y+1-bounds.y,sides.y));
    }
    let outside=max(excess.x,max(excess.y,excess.z));
    if outside>0 {
        // Only the most separated axis must stay outside the model.
        let gap=select(excess,excess.zyx,(h&65536u)!=0u);
        if HIGHLANDS {
            // If movement takes us farther from any separating plane,
            // the entire remaining site is clear of this instance.
            let side=vec3i(offset.x,u.y,offset.y);
            if any((gap>vec3i(0))&(side*sg>vec3i(0))) {return;}
        }
        treeStep=select(vec3i(256),gap-1,gap==vec3i(outside));
        return;
    }
    let page=plants[43904*kind+dot(u>>vec3u(2),vec3i(1,784,28))];
    {
        // Include the remainder of the current empty page on each axis.
        // Invert the model reflection and permutation for world traversal.
        let f=u&vec3i(3);
        let mirrored=select(f.xz,3-f.xz,(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u));
        let world=select(mirrored,mirrored.yx,(h&65536u)!=0u);
        let phase=vec3i(world.x,f.y,world.y);
        let end=select(phase,3-phase,sg>vec3i(0));
        let direction=select(sg.xz,sg.zx,(h&65536u)!=0u);
        let forward=direction*select(vec2i(1),vec2i(-1),(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u));
        let octant=dot(vec3u(vec3i(forward,sg.y)>vec3i(0)),vec3u(1,2,4));
        if page<0x80000000u {
            let span=i32((page>>(3u*octant))&7u);
            treeStep=4*span+end;
            return;
        }
        let cellWord=plants[(page&0x7fffffffu)+u32(dot(f,vec3i(1,16,4)))];
        var pigment=i32(cellWord);
        if EARTH && GAME_EDITS {pigment|=seasonTag(kind);}
        plant=select(pigment,0,(cellWord>>31u)!=0u);
        // The certificate reaches into adjacent pages of this model.
        // The owner and lattice walls still bound the ray externally.
        treeStep=vec3i(i32((cellWord>>(3u*octant))&7u));
    }
}
// The high bit in the terrain tag reserves empty air above a
// potentially occupied brick. There is no rock allocation for this tile.

fn siteMask(c:vec3i)->u32 {
    let slot=tileSlot(index3(c>>vec3u(2)));
    if slot<0 {return 0u;}
    return treeMask(c,slot);
}
fn rootLayers(c:vec3i,local:i32,slotHere:i32)->vec2u {
    let i=index3(c>>vec3u(2));
    var b=slotHere;
    if i!=local {b=tileSlot(i);}
    let odd=(c.y&1)!=0;
    var upper=0u;
    if b>=0 {upper=pairWord(c,b);}
    var lower=upper;
    if !odd {
        let slot=select(b,tileSlot(i-50625),(c.y&3)==0);
        lower=0u;
        if slot>=0 {lower=pairWord(c-vec3i(0,1,0),slot);}
    }
    return vec2u(layerMask(upper,odd),layerMask(lower,!odd));
}
// A 59-cell radius fits inside one 16 m neighbour in either axis.
// Expand the 4x4 bitboard horizontally including both adjacent tiles.
fn horizontalCover(i:i32)->u32 {
    let same=treeColumns(tileSlot(i));
    let left=treeColumns(tileSlot(i-1));
    let right=treeColumns(tileSlot(i+1));
    return same|((same<<1u)&0xeeeeu)|((same>>1u)&0x7777u)
        |((left>>3u)&0x1111u)|((right<<3u)&0x8888u);
}
fn canopyCover(i:i32)->u32 {
    let h=horizontalCover(i);
    return (h|(h>>4u)|(h<<4u)|(horizontalCover(i-225)>>12u)|(horizontalCover(i+225)<<12u))&65535u;
}
// Local Earth words 63..82 hold the original canopy masks, 83..92
// their horizontal gathers and 93 the two whole-column summaries.
// Keeping this last word in the slot frees the expansion list to change
// without invalidating the summaries of unrelated, overlapping tiles.
fn canopyMaskAddress(b:i32)->i32 {
    return slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+93;
}
@compute @workgroup_size(64)
fn publishCanopy(@builtin(global_invocation_id) id:vec3u) {
    let j=i32(id.x);
    if j>=bricks[slotHeader()] {return;}
    let i=bricks[slotHeader()+2+j];
    let y=i/50625-24;
    let xz=vec2i(i%225,(i/225)%225);
    // A valid gather has eight complete neighbours. Each needs one
    // more control for curvature. Match CANOPY_HALO in cache_map.
    if y< -3 || y>32 || any(xz<vec2i(2)) || any(xz>=vec2i(222)) {return;}
    let slot=tileSlot(i);
    gatherCanopy(i,slot);
    let mask=canopyCover(i)|(canopyCover(i-50625)<<16u);
    bricks[canopyMaskAddress(slot)]=i32(mask);
}
fn possibleTrees(b:i32,below:bool)->u32 {
    if b<0 {return 65535u;}
    let mask=u32(bricks[canopyMaskAddress(b)]);
    return (mask&65535u)|select(0u,mask>>16u,below);
}
// Four adjacent root squares at one 8 m vertex. The low and high
// halves of the 64 m tile each use a four-bit mask per vertex. A
// 16 m native stencil cannot straddle the boundary between halves.
fn sectorBase(b:i32)->i32 {
    return slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+116;
}
@compute @workgroup_size(21)
fn publishSectors(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    let j=i32(group.x+256u*group.y);
    if j>=bricks[slotHeader()] {return;}
    let i=bricks[slotHeader()+2+j];
    let y=i/50625-24;
    let xz=vec2i(i%225,(i/225)%225);
    if y< -3 || y>32 || any(xz<vec2i(2)) || any(xz>=vec2i(222)) {return;}
    let b=tileSlot(i);
    let dest=sectorBase(b)+i32(lane);
    let live=u32(bricks[canopyMaskAddress(b)]);
    if live==0u {bricks[dest]=0;return;}
    var packed=0u;
    for(var jx=0u;jx<4u;jx++) {
        let index=lane+21u*jx;
        if index>=81u {break;}
        let vertex=(xz+view.origin.xz)*8+vec2i(i32(index%9u),i32(index/9u));
        for(var k=0u;k<4u;k++) {
            let delta=vec2i(i32(k&1u),i32(k>>1u))-1;
            let key=vertex+delta;
            let c=vec3i(key.x>>1u,4*y,key.y>>1u);
            let site=u32((key.x&1)+2*(key.y&1));
            let near=index3(c>>vec3u(2));
            let here=tileSlot(near);
            let below=tileSlot(near-50625);
            for(var pair= -1;pair<=1;pair++) {
                let word=stampedPair(c+vec3i(0,pair*2,0),site,select(here,below,pair<0));
                let code=word&127u;
                if code==0u {continue;}
                let bounds=modelBounds(i32(word>>26u));
                let root=delta*128+vec2i((vec2u(word)>>vec2u(8u,15u))&vec2u(127u));
                if any(root+vec2i(bounds.x)<vec2i(-64)) || any(root-vec2i(bounds.x)>vec2i(63)) {continue;}
                let lift=pair*512+i32((word>>7u)&1u)*256+rootLift(code);
                let low=u32(lift<512 && lift+bounds.y>0);
                let high=u32(lift<1024 && lift+bounds.y>512);
                packed|=(low|(high<<4u))<<(8u*jx+k);
            }
        }
    }
    bricks[dest]=i32(packed);
}
fn canopyRun(p:vec3i,sg:i32,index:i32,slot:i32)->i32 {
    var b=slot;
    var layer=(p.y&1023)>>8u;
    if b<0 {
        if layer!=0 || airTag(index)!=CROWN_AIR {return 256;}
        b=tileSlot(index-50625);
        if b<0 {return 256;}
        layer=4;
    }
    let a=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+83+layer*2;
    let i=dot((vec2u(p.xz)>>vec2u(8u))&vec2u(3u),vec2u(1u,4u));
    let v=(vec2u(vec2i(bricks[a],bricks[a+1]))>>vec2u(i))&vec2u(0x10001u);
    let bits=dot(v,vec2u(1u,4u));
    let mask=(bits|(bits>>15u))&15u;
    if mask==0u {return 256;}
    let y=u32((p.y&255)>>6u);
    let lead=select(countLeadingZeros(mask<<(31u-y)),countTrailingZeros(mask>>y),sg>0);
    let f=p.y&63;
    return min(256,max(-1,64*i32(lead)-1-select(63-f,f,sg>0)));
}
fn canopyInCell(p:vec3i,index:i32,slot:i32)->bool {
    if !cacheStands() {return wooded(p,index,slot);}
    var b=slot;
    var first=(p.y&1023)>>8u;
    if b<0 {
        if first!=0 || airTag(index)!=CROWN_AIR {return false;}
        b=tileSlot(index-50625);
        if b<0 {return false;}
        first=4;
    }
    let a=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+83+first*2;
    let flags=u32(bricks[a]|bricks[a+1]);
    let i=dot((vec2u(p.xz)>>vec2u(8u))&vec2u(3u),vec2u(1u,4u));
    return (flags&(0x10001u<<i))!=0u;
}
fn wooded(p:vec3i,index:i32,b:i32)->bool {
    if !EARTH || !HIGHLANDS {return true;}
    let c=(vec2u(p.xz)>>vec2u(8u))&vec2u(3u);
    if stemCache() && !PAGED {
        var level=b;
        var below=(p.y&1023)<256;
        if b<0 {
            let tag=airTag(index);
            if tag>0u && (tag!=CROWN_AIR || !below) {return false;}
            if tag==CROWN_AIR {level=tileSlot(index-50625);below=false;}
        }
        return (possibleTrees(level,below)&(1u<<(c.x+4u*c.y)))!=0u;
    }
    // Pages may omit upper lighting layers. Keep their direct root
    // lookup on possible columns and in the entire boundary fringe.
    var flags=treeColumns(b);
    if (p.y&1023)<256 {flags|=treeColumns(tileSlot(index-50625));}
    let cols=(7u<<c.x)>>1u;
    let occupied=((flags|(flags>>4u)|(flags<<4u)) & ((cols&15u)<<(4u*c.y)))!=0u;
    return occupied || any(abs(2*(p.xz&vec2i(1023))-1023)>vec2i(913));
}
struct Proof {g:vec3i,budget:i32,reverse:vec3i,limit:i32}
// Native ground cover. A stem must have a path to a solid voxel through
// a continuous band of air. Soil color never substitutes for a flower.
// Keep the integer recipe synchronized with highlands_shoots.rs.
const TURF_BAND=9984;
// Experimental local display only. The normal renderer, query paths,
// and native audit retain the full shoot classifier.
override INTEGRATE_MEADOW:bool=false;
const MAX_SHOOT=11;
const SHOOT=536870912;
fn coverBand(y:i32)->i32 {
    return select(0,TURF_BAND,EARTH && GAME_EDITS && HIGHLANDS && PACKED && TREES && y>= -1536 && y<32768);
}
// Extra growth above the dry meadow's five levels, in 1/256 steps.
// Only the accelerator rounds the envelope up to pairs of levels.
fn shootBonus(wet:i32)->i32 {
    return clamp(12*(wet-64),0,6*256);
}
fn soilColumn(p:vec3i)->i32 {
    if AUDIT_HITS && !PAGED {auditQueries.z++;}
    let tile=index3(p>>vec3u(10));
    let slot=tileSlot(tile);
    if slot<0 {return select(-TURF_BAND,1,(airTag(tile))==0u);}
    let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot;
    let stride=vec3i(1,25,5);
    let i=dot((p>>vec3u(8))&vec3i(3),stride);
    let f=p&vec3i(255);
    let hi=max(max(f.x,f.y),f.z);
    let lo=min(min(f.x,f.y),f.z);
    let mid=f.x+f.y+f.z-lo-hi;
    let a=packedDensity(addr,i);
    let b=packedDensity(addr,i+dot(vec3i(f==vec3i(hi)),stride));
    let c=packedDensity(addr,i+dot(vec3i(f>vec3i(lo)),stride));
    let d=packedDensity(addr,i+31);
    var v=a*(256-hi)+b*(hi-mid)+c*(mid-lo)+d*lo;
    if v>bandLimit() || v<=bandBias()-bandLimit()-TURF_BAND {return v;}
    v+=broadDetail(p);
    if v>704 || v<=select(-648,-664,earthBands())-TURF_BAND {return v;}
    return v+shortDetail(p);
}
fn coverClimate(p:vec3i)->vec2i {
    let c=(p.xz>>vec2u(13))-(view.origin.xz>>vec2u(3));
    let i=climateFirst()+c.x+30*c.y;
    let f=(p.xz&vec2i(8191))>>vec2u(5);
    let u=vec4u(grid[i],grid[i+1],grid[i+30],grid[i+31]);
    let w=vec4i(256-f.x,f.x,256-f.x,f.x)*vec4i(256-f.y,256-f.y,f.y,f.y);
    return vec2i(dot(w,vec4i((u>>vec4u(8))&vec4u(255))),dot(w,vec4i(u>>vec4u(24))))>>vec2u(16);
}
// XZ cuts of two immutable 3D noise octaves. Cache the eight
// original 7-bit corners of each intersected cube in exactly two words.
// Include a guard cube after the phase offset in either direction.
// A complete 224 x 64 m span covers at most 449 and 113 cubes.
// Match MEADOW_WORDS in highlands.rs. The tables end at limitsStart().
const MEADOW_GROWTH=450u;
const MEADOW_STAND=114u;
const MEADOW_OFFSET=2u*MEADOW_GROWTH*MEADOW_GROWTH;
fn meadowStart()->i32 {
    return limitsStart()-i32(MEADOW_OFFSET+2u*MEADOW_STAND*MEADOW_STAND);
}
fn meadowOrigin(k:u32)->vec2i {
    let off=select(vec2i(853,738),vec2i(711,5513),k==11u);
    return (view.origin.xz*1024+off)>>vec2u(k);
}
fn meadowQuad(a:vec3i,k:u32)->u32 {
    let h=vec4u(hash(a,k),hash(a+vec3i(1,0,0),k),hash(a+vec3i(0,0,1),k),hash(a+vec3i(1,0,1),k));
    return dot(h&vec4u(127),vec4u(1,256,65536,16777216));
}
fn packMeadow(cell:vec2u,k:u32,start:u32,width:u32) {
    let q=meadowOrigin(k)+vec2i(cell);
    let i=start+2u*(cell.x+cell.y*width);
    bricks[meadowStart()+i32(i)]=i32(meadowQuad(vec3i(q.x,0,q.y),k));
    bricks[meadowStart()+i32(i)+1]=i32(meadowQuad(vec3i(q.x,1,q.y),k));
}
fn meadowNoise(p:vec3i,k:u32,start:u32,width:u32)->i32 {
    if !cacheStands() {return scalar(p,k,64);}
    let n=1i<<k;
    let local=vec2u((p.xz>>vec2u(k))-meadowOrigin(k));
    let i=start+2u*(local.x+local.y*width);
    let a=u32(bricks[meadowStart()+i32(i)]);
    let b=u32(bricks[meadowStart()+i32(i)+1]);
    let f=p&vec3i(n-1);
    let hi=max(f.x,max(f.y,f.z));
    let lo=min(f.x,min(f.y,f.z));
    let mid=f.x+f.y+f.z-hi-lo;
    let u=dot(vec2u(f.xz==vec2i(hi)),vec2u(8,16));
    let v=dot(vec2u(f.xz>vec2i(lo)),vec2u(8,16));
    let left=(select(a,b,f.y==hi)>>u)&127u;
    let right=(select(a,b,f.y>lo)>>v)&127u;
    let values=vec4i(vec4u(a&127u,left,right,b>>24u));
    return dot(values,vec4i(n-hi,hi-mid,mid-lo,lo))-n*64;
}
var<private> stemLimit:i32;
var<private> supportUpper:i32;
// The four XZ corners span seven nibbles, at most two words. With
// shift=0 both reads address the same word and the OR is idempotent.
fn soilPlane(base:i32,i:i32)->vec4i {
    let a=u32(bricks[base+(i>>3u)]);
    let b=u32(bricks[base+((i+6)>>3u)]);
    let shift=u32((i&7)*4);
    let bits=(a>>shift)|(b<<((32u-shift)&31u));
    return vec4i((vec4u(bits)>>vec4u(0,4,20,24))&vec4u(15));
}
// Along a stem the shared trilinear field is affine within a cube.
// Return signed margin here and its increment per cell of ascent.
// 256^3 / 4 = 2^22; keep the full interpolant until the strict test.
fn soilMargin(base:i32,p:vec3i,site:u32)->vec2i {
    let i=dot((p>>vec3u(8))&vec3i(3),vec3i(1,25,5));
    let f=p&vec3i(255);
    let w=vec4i(256-f.x,f.x,256-f.x,f.x)*vec4i(256-f.z,256-f.z,f.z,f.z);
    let lo=dot(w,soilPlane(base,i));
    let hi=dot(w,soilPlane(base,i+25));
    let tolerance=13+i32((site>>19u)&31u);
    return vec2i((tolerance<<22u)-lo*256+(lo-hi)*f.y,lo-hi);
}
// Only a cut in the support interval [p.y-MAX_SHOOT, p.y-1] can
// invalidate an otherwise proven stem. A runway cuts everything above
// its grade within the strip. Its header does not bound appended edits.
fn stemMayBeCut(p:vec3i)->bool {
    let root=reports[EDIT_ROOT];
    if (root.hit&CUT)==0u {return false;}
    if (root.hit&RUNWAY)!=0u {
        return root.steps>EDIT_ROOT+1u ||
            (p.y-1>root.ray.y && all(p.xz>=root.cell.xz) && all(p.xz<=root.ray.xz));
    }
    return all(p-vec3i(0,1,0)>=root.cell) && all(p-vec3i(0,MAX_SHOOT,0)<=root.ray);
}
// The nearest surviving centre can lie across either site boundary.
// As on the CPU, squared distance wins first, then unsigned site hash.
// A one-cell rim can touch no more than four proposal squares.
fn flowerSite(col:vec2i,flush:i32,water:i32)->vec2u {
    var best=vec2u(3u,0u);
    if flush<=0 {return best;}
    let lo=(col-1)>>vec2u(2);
    let hi=(col+1)>>vec2u(2);
    for(var z=lo.y;z<=hi.y;z++) {
        for(var x=lo.x;x<=hi.x;x++) {
            let site=hash(vec3i(x,0,z),272u);
            if i32((site>>8u)&255u)>=flush {continue;}
            let f=col-4*vec2i(x,z)-vec2i((vec2u(site)>>vec2u(16u,18u))&vec2u(3u));
            let d2=u32(dot(f,f));
            let spike=water>102+i32((site>>24u)&127u) && (site&64u)==0u;
            let radius=select(1u+((site>>7u)&1u),0u,spike);
            if d2<=radius && (d2<best.x || (d2==best.x && site<best.y)) {
                best=vec2u(d2,site);
            }
        }
    }
    return best;
}
// The native hit and the display estimate share the same integer
// palette. Bud opening varies along the spike, from zero to three.
struct FlowerClimate {thermal:i32,rain:i32,tuft:i32,stand:i32,growth:i32,colony:i32,chance:i32}
struct FlowerPigments {rim:vec3i,centre:vec3i}
fn flowerPigments(site:u32,spike:bool,bud:i32,air:FlowerClimate)->FlowerPigments {
    let niche=air.rain+air.tuft/2-air.thermal/4+i32(site>>28u)+i32((site>>20u)&15u)-7;
    var rim=select(vec3i(183,13,2),vec3i(243,88,3),air.stand+air.tuft> -16);
    if niche>64 {rim=vec3i(246,170,15);}
    if niche>88 {rim=select(vec3i(48,19,132),vec3i(113,52,164),air.growth> -16);}
    if air.thermal+i32((site>>1u)&15u)<86 {rim=vec3i(157,18,54);}
    if (site>>28u)==0u || niche>135 {rim=vec3i(218,204,161);}
    var centre=select(vec3i(51,14,1),vec3i(249,135,10),niche>88);
    if spike {centre=(rim*(9-bud)+vec3i(211,152,223)*bud)/9;}
    return FlowerPigments(rim,centre);
}

// Shared by native stem classification and by display filtering after
// visibility has been resolved. Keep the same integer rounding in both.
fn flowerClimate(col:vec3i,humidity:i32,thermal:i32)->FlowerClimate {
    let growth=meadowNoise(col+vec3i(853,198,738),9u,0u,MEADOW_GROWTH)>>8u;
    let tuft=scalar(col+vec3i(109,41,57),5u,64)>>5u;
    let stand=meadowNoise(col+vec3i(711,1179,5513),11u,MEADOW_OFFSET,MEADOW_STAND)>>10u;
    let rain=humidity+growth/3+tuft/3;
    // Open gaps can support a dense flush of stems and taller
    // flower heads. No colour is painted onto bare ground.
    let opening=clamp((-stand-growth/2-18)*3,0,154);
    let flush=min(humidity-40,206-humidity)*5;
    let colony=min(opening,max(0,flush));
    let chance=min(flush,clamp(24-growth-stand-tuft+colony,0,216));
    return FlowerClimate(thermal,rain,tuft,stand,growth,colony,chance);
}

fn bladePigment(h:u32,climate:FlowerClimate)->vec3i {
    let thermal=climate.thermal;
    let rain=climate.rain;
    let tuft=climate.tuft;
    let stand=climate.stand;
    let growth=climate.growth;
    let tone=i32((h>>16u)&15u);
    var pigment=vec3i(11+tone,27+tone,4+tone/3);
    // Stagger senescence across slopes, drainage and individual tufts.
    // Blend pigments in integer space to keep simulation colours exact.
    let dry=clamp(109-rain,0,36);
    let wet=clamp(rain-139,0,36);
    let straw=vec3i(53+tone,43+tone,9+tone/2);
    let fern=vec3i(5+tone/2,24+tone,7+tone/3);
    pigment=(pigment*(36-dry-wet)+dry*straw+wet*fern)/36;
    let chill=thermal+stand/4+growth/6+tuft/4+tone-8;
    let fall=clamp(65-chill,0,42);
    let amber=select(vec3i(84,25,5),vec3i(112,56,14),tuft+growth>0);
    pigment=(pigment*(42-fall)+amber*fall)/42;
    return pigment;
}

fn coverPigment(p:vec3i,density:i32,vertical:i32,ceiling:i32,soilBase:i32,baseOnly:bool,certified:i32)->i32 {
    if AUDIT_HITS && !PAGED {auditQueries.x++;}
    if p.y<= -1440 {return 0;}
    let col=vec3i(p.x,0,p.z);
    let h=hash(col,271u);
    let blade=h*0x9e3779b9u;
    // Holes, clumps and different stem heights at 6.25 cm spacing.
    let draw=i32(h&255u);
    if draw>=225 {return 0;}
    let air=coverClimate(p);
    if air.y<26 || air.x<18 {return 0;}
    // The thermal index cools with altitude. A shoot can only have
    // a smaller admissible footprint higher up its own column.
    stemLimit=TURF_BAND;
    let thermal=air.x-max(0,p.y+1120)/157;
    if thermal<10 || draw>=min(225,thermal*5) {return 0;}
    stemLimit=0;
    let habitat=flowerClimate(col,air.y,thermal);
    let stand=habitat.stand;
    let rain=habitat.rain;
    let tuft=habitat.tuft;
    let colony=habitat.colony;
    let cover=clamp(27+rain+tuft+stand/3+colony/2+i32((h>>10u)&63u),0,225);
    if draw>=cover || rain<31 {return 0;}
    // Stable stochastic rounding varies individual stems without
    // introducing a height step on a 16 m certificate boundary.
    let bonus=(shootBonus(air.y)+i32(h>>24u))>>8u;
    let limit=5+bonus;
    var height=2+i32((h>>8u)&3u)+clamp((rain+tuft-54)/33,0,min(5,bonus));
    // Seed heads form colonies with ragged margins among the grasses.
    let chance=habitat.chance;
    let proposal=flowerSite(p.xz,chance,rain+stand/4);
    let site=proposal.y;
    let centre=proposal.x==0u;
    // Wet swales favour slender flower spikes, dry banks open low
    // radial discs. Shape uses only XZ so an entire stalk agrees.
    let spike=rain+stand/4>102+i32((site>>24u)&127u) && (site&64u)==0u;
    let petals=proposal.x<3u;
    if petals {
        // Shorten the whole flower proportionally in dry meadows,
        // retaining the taller centres and the spikes.
        let rank=i32((site>>20u)&3u)+clamp((rain-79)/40,0,2)+i32(centre)+2*i32(spike)+colony/54;
        height=limit-(max(0,5-rank)*(limit-1)+5)/10;
    } else if rain>145 {
        // A smaller proportion of leaves reach above the wet grass.
        height=min(limit,height+select(0,2,(blade&0x3000u)==0u));
    }
    let rim=select(0,212*i32(proposal.x)+i32((blade>>5u)&511u),petals && !centre);
    let reach=height*896-rim;
    stemLimit=reach;
    if density<= -reach {return 0;}
    let head=min(reach-896,select(select(872,1320,centre),2580,spike)+colony*2);
    let blooms=petals && thermal>24 && thermal<225;
    var tip=blooms && density<=head-reach;
    let headCells=select(select(1,2,centre && colony>=96),3,spike);
    let stalk=max(1,height-headCells);
    if certified>0 {
        tip=tip || (blooms && certified>stalk);
    } else {
        // Consult the slope stencil only once the air cell could contain
        // this stem. Its reach is independent of soil and constant in XZ.
        var margin=soilMargin(soilBase,p,blade);
        if margin.x<=0 {
            let end=select(0,255,margin.y>0)-(p.y&255);
            if margin.x+end*margin.y<=0 {stemLimit=0;}
            return 0;
        }
        // Bound all intervening edges using the full residual slope.
        // If every intervening vertical edge increases toward rock, then
        // all intervening air cells also pass the same occupancy threshold.
        // Signed density alone would stretch the stalk in a shallow
        // gradient. Bound the path in physical cells independently.
        let n=min(height,min(p.y&255,p.y+1440));
        var anchored=density+n*(vertical-bandSlope())>0;
        if !anchored && n==height {
            let last=soilColumn(p-vec3i(0,n,0));
            let fall=max(0,bandSlope()-vertical);
            if last<=0 {
                // A root above the sample must lie outside the air
                // intervals guaranteed by both endpoint derivatives.
                let rise=max(1,ceiling+bandSlope());
                let fromTop=min(n-1,(-density)/rise);
                if max(last,-TURF_BAND)<= -(n-1-fromTop)*fall {
                    // No cell on the stem segment can have density
                    // greater than either opposing derivative bound. Split
                    // near their intersection. For j <= span use the top
                    // bound. For j >= span+1 use the bottom bound.
                    let end=max(last,-TURF_BAND);
                    let span=clamp((end+n*fall-density)/max(1,rise+fall),0,n-1);
                    let middle=max(density+span*rise,end+(n-1-span)*fall);
                    // A neighbouring column may have taller grass. Extend
                    // the proof to the *full* support interval before using
                    // it to move the ray laterally.
                    if (p.y&255)>=MAX_SHOOT {
                        supportUpper=max(min(middle,end+n*fall),end+(MAX_SHOOT-n)*rise);
                    }
                    return 0;
                }
            } else {
                // The last sample is solid and all intervening cells
                // meet the density threshold, even for a folded slope.
                anchored=density-(n-1)*fall> -reach;
            }
        }
        // In the monotone case the root lies within n cells. Positive
        // margins at both possible stem endpoints cover every air cell.
        // If the far endpoint fails, check the actual shorter stem below.
        let testHead=blooms && !tip && !baseOnly;
        let cuts=!baseOnly && stemMayBeCut(p);
        if !anchored || margin.x<=(n-1)*margin.y || cuts || (testHead && vertical<=bandSlope()) {
            var found=false;
            let canSkip=!cuts && margin.x>(n-1)*margin.y;
            for(var j=1;j<=height;j++){
                // All terrain octaves use the same simplex orientation and
                // dyadic knots. Descending a column, the sign can change
                // at most once before the next Y=0, Y=X or Y=Z modulo 8.
                // Check just the endpoint if all intervening soil margins
                // were positive. An excavation needs every cell instead.
                let y=p.y-j;
                let extra=min((y-p.x)&7,min((y-p.z)&7,y&7));
                // A jump may not cross the physical flower head without
                // checking the sign on its lower boundary.
                let low=select(n,min(stalk,n),testHead && j<=stalk);
                let stride=select(0,clamp(low-j,0,extra),canSkip);
                j+=stride;
                let cell=p-vec3i(0,j,0);
                if cell.y< -1440 {return 0;}
                let soil=soilColumn(cell);
                if soil<= -reach {return 0;}
                if cuts && (editAt(cell)&CUT)!=0u {return 0;}
                if soil>0 {found=true;tip=tip || (testHead && j>stalk);break;}
                if (cell.y&255)==255 {
                    let slot=tileSlot(index3(cell>>vec3u(10)));
                    if slot<0 {return 0;}
                    let base=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot;
                    margin=soilMargin(base+99,cell,blade);
                } else {
                    margin.x-=(1+stride)*margin.y;
                }
                if margin.x<=0 {return 0;}
            }
            if !found {return 0;}
        } else if testHead && stalk<n && density+stalk*(vertical-bandSlope())<=0 {
            // Strict monotonicity makes one test sufficient.
            tip=soilColumn(p-vec3i(0,stalk,0))<=0;
        }
    }
    let rise=1+(-density)/896;
    var pigment:vec3i;
    if tip {
        let flower=flowerPigments(site,spike,clamp(3+rise-height,0,3),habitat);
        pigment=select(flower.rim,flower.centre,centre || spike);
    } else {
        pigment=bladePigment(h,habitat)*(4+rise*7/height)/9;
    }
    return SHOOT | select(0x1f000000,0x1e000000,tip) | dot(pigment,vec3i(1,256,65536));
}

// Each 6.25 cm column has two independent 16 m slabs. Bit 15 certifies
// a solid prefix followed by the given number of shoots. Bit 14 alone
// certifies air from a conservative cap to the top of the slab. Other
// columns (including caves and folds) always use the full classifier.
fn patchSide()->i32 {return view.currentPatch.w;}
fn patchArea()->i32 {return patchSide()*patchSide();}
const CLEAR_FROM=16384u;
fn patchCeiling(span:u32)->i32 {
    if (span&32768u)!=0u {return 1+i32(span&255u)+i32((span>>8u)&31u);}
    return select(256,i32(span&255u),(span&CLEAR_FROM)!=0u);
}
fn patchPrevious()->vec4i {return view.previous_patch;}
fn patchFirst()->vec3i {return view.currentPatch.xyz;}
fn patchAddress(xz:vec2i)->i32 {
    let q=xz&vec2i(patchSide()-1);
    return i32(arrayLength(&geometry))-patchArea()+q.x+patchSide()*q.y;
}
// At native resolution, store the vertical instance as a backwards
// pointer into its original atlas. Lift has 10 signed bits including
// spill from the slab below. The coarser footprints cache 32
// independent Y tests per word. All addresses are world-relative.
fn nearStart()->i32 {
    let area=patchArea();
    return i32(arrayLength(&geometry))-3*area-(area>>4u);
}
fn floorAddress(xz:vec2i)->i32 {
    let key=(xz>>vec2u(6))&vec2i(63);
    let side=patchSide()/64;
    return nearStart()-16*side*side-4096+key.x+64*key.y;
}
// Choose storage near likely ground, never the answer to a density
// query. Each 4 m group uses its own centre. The same integer weights
// select the same slabs as the local control window moves.
fn estimateFloor(xz:vec2i)->i32 {
    let tile=(xz>>vec2u(10))-view.origin.xz;
    let i=lightsStart()-50625+tile.x+225*tile.y;
    let h=bitcast<vec4f>(vec4i(bricks[i],bricks[i+1],bricks[i+225],bricks[i+226]));
    let f=2*((xz>>vec2u(6))&vec2i(15))+1;
    let w=vec4i(32-f.x,f.x,32-f.x,f.x)*vec4i(32-f.y,32-f.y,f.y,f.y);
    let cells=dot(w,vec4i(round(h*1024.)));
    return clamp((cells-96*1024)>>18u,-6,126);
}
fn nearColumn(p:vec3i)->i32 {
    let q=p.xz&vec2i(patchSide()-1);
    return nearStart()+q.x+patchSide()*q.y;
}
const NEAR_BLOCKS=true;
fn nearBlock(p:vec3i)->i32 {
    let q=(p.xz&vec2i(patchSide()-1))>>vec2u(6);
    let side=patchSide()/64;
    let plane=(p.y>>5u)&15;
    return nearStart()-16*side*side+q.x+side*(q.y+side*plane);
}
fn nearPlane(p:vec3i,level:u32)->i32 {
    let side=patchSide()>>level;
    let xz=(p.xz&vec2i(patchSide()-1))>>vec2u(level);
    let plane=(p.y>>5u)&15;
    let offset=patchArea()+select(0,patchArea(),level==4u);
    return nearStart()+offset+xz.x+side*(xz.y+side*plane);
}
fn atlasColumns()->u32 {
    return shadowStart()-88u*88u*48u-112u*112u*ATLAS_VARIANTS;
}
// The same translation applies to a shared mask built on arrival
// and a single leaf retrieved on demand. The 224-bit atlas has no
// padding word at either end.
fn columnBits(column:vec2i,height:i32,j:i32)->u32 {
    let prefix=u32(clamp(height-32*j,0,32));
    var bits=select((1u<<(prefix&31u))-1u,0xffffffffu,prefix==32u);
    if column.x!=0 {
        let shift=u32(column.y&31);
        let row=j-(column.y>>5u);
        if u32(row)<7u {bits|=plants[column.x+row]<<shift;}
        if shift>0u && u32(row-1)<7u {bits|=plants[column.x+row-1]>>((32u-shift)&31u);}
    }
    return bits;
}
fn leafMask(p:vec3i,layer:u32)->u32 {
    let span=u32(geometry[patchAddress(p.xz)])>>(16u*layer);
    let packed=geometry[nearColumn(p)];
    let visible=(u32(packed)&(1u<<(20u+layer)))!=0u;
    let back=u32(packed)&0xfffffu;
    if visible && back==0u {return 0xffffffffu;}
    let address=select(0u,atlasColumns()-7u*back,visible);
    let lift=(packed>>22u)-256*i32(layer);
    return columnBits(vec2i(i32(address),lift),patchCeiling(span),(p.y&255)>>5u);
}
// A descent may begin above both compiled slabs. Use the existing
// 16 m rock and crown bounds to enter the volume without taking on
// the full plant and density state. A possible contact ends the walk.
fn aboveVolume(p:vec3i,sg:vec3i)->vec3i {
    if p.y< -1536 || p.y>=32768 {return vec3i(-1);}
    let index=index3(p>>vec3u(10));
    let tag=airTag(index);
    let local=p&vec3i(255);
    let wall=select(local,255-local,sg>vec3i(0));
    if tag!=0u && tag!=CROWN_AIR {return wall;}
    let slot=tileSlot(index);
    if slot>=0 {
        let f=(p>>vec3u(8))&vec3i(3);
        let bit=dot(f,vec3i(1,16,4));
        let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot;
        if (u32(bricks[addr+95+(bit>>5u)])&(1u<<u32(bit&31)))!=0u {return vec3i(-1);}
    } else if tag==0u {
        return vec3i(-1);
    }
    let run=canopyRun(p,sg.y,index,slot);
    if run<0 {return vec3i(-1);}
    return vec3i(wall.x,min(run,wall.y),wall.z);
}
fn nearEmpty(p:vec3i,sg:vec3i)->vec3i {
    let origin=patchFirst();
    if any(vec2u(p.xz-origin.xz)>=vec2u(u32(patchSide()))) {
        return vec3i(-1);
    }
    let layer=u32((p.y>>8u)-geometry[floorAddress(p.xz)]);
    if layer>=8u {return vec3i(-1);}
    if layer>=2u {
        if sg.y>=0 {return vec3i(-1);}
        return aboveVolume(p,sg);
    }
    let y=u32(p.y&31);
    let bit=1u<<y;
    var mask=0xffffffffu;
    var limit=63;
    if NEAR_BLOCKS {mask=u32(geometry[nearBlock(p)]);}
    if (mask&bit)!=0u {
        mask=u32(geometry[nearPlane(p,4u)]);
        limit=15;
    }
    if (mask&bit)!=0u {
        mask=u32(geometry[nearPlane(p,2u)]);
        limit=3;
        if (mask&bit)!=0u {
            mask=leafMask(p,layer);
            limit=0;
            if (mask&bit)!=0u {
                // A monotone slab encodes a solid prefix and the
                // following rooted stalk. A crown can hide the stalk,
                // but never the rock. Use the normal walk for cuts.
                if DEFER_MATERIALS && MATERIAL_PASS && !PAGED {
                    let span=u32(geometry[patchAddress(p.xz)])>>(16u*layer);
                    let record=u32(geometry[nearColumn(p)]);
                    if (p.y&255)>=patchCeiling(span) && (record&0xfffffu)!=0u &&
                       (record&(1u<<(20u+layer)))!=0u && (u32(view.shadow.w)&CROWN_PROBES)==0u {
                        return vec3i(-32);
                    }
                    if (span&32768u)!=0u {
                        let rise=(p.y&255)-i32(span&255u);
                        if rise<=0 {return vec3i(-2);}
                        if rise<=i32((span>>8u)&31u) && (record&(1u<<(20u+layer)))==0u {
                            return vec3i(-2-rise);
                        }
                    }
                }
                return vec3i(-1);
            }
        }
    }
    let rise=min(32u-y,countTrailingZeros(mask>>y));
    let drop=min(1u+y,countLeadingZeros(mask<<(31u-y)));
    let f=p.xz&vec2i(limit);
    let local=p.xz-origin.xz;
    let end=select(local,patchSide()-1-local,sg.xz>vec2i(0));
    let edge=min(end,select(f,limit-f,sg.xz>vec2i(0)));
    return vec3i(edge.x,i32(select(drop,rise,sg.y>0))-1,edge.y);
}
fn patchSlab(xz:vec2i,slab:i32)->u32 {
    if slab< -6 || slab>=128 {return 0u;}
    let p=vec3i(xz.x,slab*256,xz.y);
    let index=index3(p>>vec3u(10));
    let slot=tileSlot(index);
    if slot<0 {return select(0u,CLEAR_FROM,airTag(index)!=0u);}
    let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot;
    let f=(p>>vec3u(8))&vec3i(3);
    let bit=dot(f,vec3i(1,16,4));
    let flag=1u<<u32(bit&31);
    if (u32(bricks[addr+95+(bit>>5u)])&flag)==0u {return CLEAR_FROM;}
    let i=dot(f,vec3i(1,25,5));
    let a=vec4i(packedDensity(addr,i),packedDensity(addr,i+1),
                packedDensity(addr,i+5),packedDensity(addr,i+6));
    let b=vec4i(packedDensity(addr,i+25),packedDensity(addr,i+26),
                packedDensity(addr,i+30),packedDensity(addr,i+31));
    // Every vertical simplex derivative is one of four parallel edges.
    // Require a strictly downward field even with the steepest residual.
    // Keep the certificate only if every integer ascent loses density.
    let drop=a-b;
    let phase=xz&vec2i(255);
    // For fixed X,Z the middle Y edge is selected by X versus Z.
    let downward=min(min(drop.x,drop.w),select(drop.z,drop.y,phase.x>=phase.y));
    if downward<=bandSlope() {return 0u;}
    let weights=rootWeights(phase);
    if !rootSolid(p,dot(a,weights)) {
        // The whole interval is free of rock. Stems rooted in the
        // slab below can still occupy the first MAX_SHOOT cells.
        let habitat=(u32(bricks[addr+97+(bit>>5u)])&flag)!=0u;
        return CLEAR_FROM|select(0u,u32(MAX_SHOOT),habitat);
    }
    if rootSolid(p+vec3i(0,256,0),dot(b,weights)) {return 0u;}
    var rock=0;
    for(var stride=128;stride!=0;stride/=2) {
        if soilColumn(p+vec3i(0,rock+stride,0))>0 {rock+=stride;}
    }
    var shoots=0;
    if (u32(bricks[addr+97+(bit>>5u)])&flag)!=0u {
        // A shoot needs every lower air cell to pass slope and reach.
        // Thermal eligibility can only shrink with height. Occupied
        // shoot cells therefore form a prefix of the first MAX_SHOOT air cells.
        var end=min(MAX_SHOOT+1,256-rock);
        while shoots+1<end {
            let candidate=(shoots+end)>>1u;
            let at=p+vec3i(0,rock+candidate,0);
            let v=soilColumn(at);
            if coverPigment(at,v,downward,65536,addr+99,true,0)==0 {end=candidate;}
            else {shoots=candidate;}
        }
    }
    return 32768u|u32(rock)|(u32(shoots)<<8u);
}
@compute @workgroup_size(8,8)
fn surveyPatch(@builtin(global_invocation_id) id:vec3u) {
    let first=patchFirst();
    let xz=first.xz+vec2i(id.xy);
    let old=patchPrevious();
    if old.w==patchSide() && all(vec2u(xz-old.xz)<vec2u(u32(patchSide()))) {return;}
    let low=estimateFloor(xz);
    // A fresh group has exactly one writer, including at an unaligned
    // window edge. A partially retained group already has the same base.
    if all(xz==max(first.xz,xz&vec2i(-64))) {geometry[floorAddress(xz)]=low;}
    let a=patchSlab(xz,low);
    let b=patchSlab(xz,low+1);
    geometry[patchAddress(xz)]=i32(a|(b<<16u));
}

// An empty crown certificate survives finer ground queries. It is
// valid only on one monotone walk, clipped to the density stencil.
// The radial walk resets the certificate at its turning point.
var<private> crownEnd:vec3i;
// The first shoot contributes a residual over the same background
// used by fully filtered rays. Carry its native crossing and pigment
// through queue splits. Zero means no residual on this ray.
var<private> meadowFront:vec2u;
var<private> meadowActive:bool;
const HAS_SHOOT=0x80000000u;
// Saturated L-infinity distance to the nearest live edit page's tight
// bounds. An inner node gives a lower bound only: two distant grazers
// must not disable shoot filtering across the whole valley between them.
const MEADOW_KEEP=256;
const MEADOW_EXTENT=512;
fn meadowGap(p:vec3i,stop:i32,limit:i32)->i32 {
    let root=reports[EDIT_ROOT];
    if (root.hit&(CUT|PLACED|WET|DRY))==0u {return limit;}
    let gap=max(root.cell-p,p-root.ray);
    var best=limit;
    if (root.hit&RUNWAY)!=0u {
        // The grade fills below and cuts above its XZ strip. Its header
        // never encloses the independent forest which follows it.
        best=min(best,max(gap.x,gap.z));
        if best<=stop {return stop;}
    } else if max(gap.x,max(gap.y,gap.z))>=limit {return limit;}
    var i=EDIT_ROOT+1u;
    while i<root.steps {
        let n=reports[i];
        let d=max(n.cell-p,p-n.ray);
        let lower=max(d.x,max(d.y,d.z));
        // steps skips the whole subtree or the leaf's optional payload.
        // Ignore tombstones left behind by rollback or a receding wake.
        if lower>=best || (n.hit&(CUT|PLACED|WET|DRY))==0u {i=n.steps;continue;}
        if (n.hit&LEAF)!=0u {
            if lower<=stop {return stop;}
            best=lower;
            i=n.steps;
            continue;
        }
        // A nonempty branch entirely inside the hard guard proves zero
        // weight without descending to a single edited voxel.
        if lower<=stop && all(max(p-n.cell,n.ray-p)<=vec3i(stop)) {return stop;}
        i++;
    }
    return best;
}
fn meadowSupport(p:vec3i,pad:i32)->f32 {
    let gap=meadowGap(p,MEADOW_KEEP+pad,MEADOW_EXTENT+pad);
    return smoothstep(f32(MEADOW_KEEP),f32(MEADOW_EXTENT),f32(gap-pad));
}

// Projected width in native cells. Keep resolved stems through two
// cells and retire their residual beyond a flower proposal spacing.
const MEADOW_START=2.;
const MEADOW_FULL=4.5;
fn cellsAcross(z:f32)->f32 {
    return 2.*z*length(view.up.xyz)/f32(view.size.y);
}
fn meadowVector(p:vec3i)->vec3f {
    return vec3f(p-view.cell.xyz)+.5-vec3f(view.phase.xyz)*(1./524288.);
}
// Slabs only bound work. A proof can retire the shoot classifier
// when every cell's residual is already zero. A partially covered
// slab uses exactly the same per-hit transfer on either side.
fn skipShoots(p:vec3i,sg:vec3i)->bool {
    let center=(p&vec3i(-256))+128;
    // Only cells ahead of the cursor can be visited in this stencil.
    // Minimise projected depth over that axis-aligned box. A predicting
    // walk can sweep backwards too, so keep the entire stencil then.
    let farCell=(p&vec3i(-256))+select(vec3i(0),vec3i(255),sg>vec3i(0));
    let back=select(p,farCell,vec3f(sg)*view.forward.xyz<vec3f(0.));
    let test=select(back,center,PREDICT);
    let slack=select(1.,129.,PREDICT);
    let z=dot(vec3f(test-view.cell.xyz),view.forward.xyz)-slack*dot(abs(view.forward.xyz),vec3f(1.));
    // This proof only needs a yes/no answer. Stop on the first leaf
    // inside the expanded guard instead of finding the nearest one.
    let extent=MEADOW_EXTENT+128;
    return (meadowFront.x!=0u || cellsAcross(z)>=MEADOW_FULL) && meadowGap(center,extent-1,extent)==extent;
}
fn meadowWeight(p:vec3i)->f32 {
    let width=cellsAcross(dot(meadowVector(p),view.forward.xyz));
    if width<=MEADOW_START {return 0.;}
    return smoothstep(MEADOW_START,MEADOW_FULL,width)*meadowSupport(p,0);
}

fn classify(p:vec3i,sg:vec3i,w:vec3i,known:vec3i)->Proof {

    // Use integer weights w to stretch the proven box along the ray.
    // With upper slopes L, dot(L, extent) cannot exceed the air budget.
    var tail=bandLimit()+24576*i32(!CACHE);
    var shift=bandBias()+768*i32(!CACHE);
    let side=1024-768*i32(CACHE);
    var i=index3(p>>vec3u(10));
    var band=0;
    var soilBase=0;
    if CACHE {
        let b=tileSlot(i);
        let offset=(p>>vec3u(8))&vec3i(3);
        let inRange=TREES && p.y>=select(-1280,-1536,HIGHLANDS) && p.y<select(select(3840,4096,HIGHLANDS),32768,EARTH);
        var inspectTree=false;
        var activeSites=15u;
        var sectorWall=vec3i(256);
        if TREES && all(known>=vec3i(0)) {
            treeWall=known;
        } else if inRange && cacheStands() {
            let run=canopyRun(p,sg.y,i,b);
            if run>=0 {treeWall.y=run;}
            else if b>=0 {
                let local=p&vec3i(1023);
                let s=(local.xz+64)>>vec2u(7);
                let key=s.x+9*s.y;
                let column=u32(bricks[sectorBase(b)+(key%21)]);
                activeSites=(column>>u32(8*(key/21)+((local.y>>7u)&4)))&15u;
                let f=(local.xz+64)&vec2i(127);
                let end=select(f,127-f,sg.xz>vec2i(0));
                sectorWall=vec3i(end.x,256,end.y);
                treeWall=sectorWall;
                inspectTree=activeSites!=0u;
            } else {inspectTree=true;}
        } else if inRange && wooded(p,i,b) {inspectTree=true;}
        if inspectTree {
            let site=firstStand(p.xz,sg.xz,activeSites);
            let c=standCell(site,p.y>>8u);
            let k=standIndex(site);
            var occupied=true;
            var word=0u;
            if cacheStands() {
                word=stampAt(c,k,i,b);
            } else {
                var layers=vec2u(0u);
                if HIGHLANDS {layers=rootLayers(c,i,b);}
                else if b>=0 {layers.x=treeMask(c,b);}
                occupied=(layers.x|(layers.y&0x7e7e7e7eu))!=0u;
                if occupied {
                    word=plantCode(layers.x|layers.y,k)|select(0u,128u,plantCode(layers.y,k)!=0u);
                }
            }
            let code=word&127u;
            if code!=0u {
                let base=c-vec3i(0,i32((word>>7u)&1u),0);
                plantAt(p,sg,code,base,instanceAt(base,k,site,code,word));
            }
            if occupied || (EARTH && HIGHLANDS) {
                let end=select(p.xz-site.lo,site.hi-p.xz,sg.xz>vec2i(0));
                treeWall=min(sectorWall,vec3i(end.x,256,end.y));
            }
        } else if inRange && EARTH && HIGHLANDS && !cacheStands() && any(known<vec3i(0)) {
            let local=p.xz&vec2i(1023);
            let edge=select(local,1023-local,sg.xz>vec2i(0))-55;
            treeWall=vec3i(edge.x,256,edge.y);
        }
        crownEnd=min(treeWall,treeStep);
        if b<0 {
            if HIGHLANDS && (airTag(i))==CROWN_AIR {
                return Proof(vec3i(0),1024,vec3i(0),1023);
            }
            return Proof(vec3i(0),-1,vec3i(0),0);
        }
        if HIGHLANDS && TREES && PACKED {
            // The expansion pass already proved entire 16 m cells
            // empty of rock AND shoots. Crown intersections above still
            // constrain the jump. Do not fetch eight knots just to
            // reconstruct a sign already in the occupancy mask.
            let bit=dot(offset,vec3i(1,16,4));
            let address=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+95+(bit>>5u);
            let flag=1u<<u32(bit&31);
            if (u32(bricks[address])&flag)==0u {
                return Proof(vec3i(0),1024,vec3i(0),1023);
            }
            if cacheStands() && !PREDICT {
                let origin=patchFirst();
                if view.currentPatch.w!=0 && all(vec2u(p.xz-origin.xz)<vec2u(u32(patchSide()))) {
                    let layer=u32((p.y>>8u)-geometry[floorAddress(p.xz)]);
                    if layer<2u {
                        let span=u32(geometry[patchAddress(p.xz)])>>(layer*16u);
                        if (span&32768u)!=0u {
                            let y=p.y&255;
                            let rock=i32(span&255u);
                            if y<=rock {return Proof(vec3i(0),-1,vec3i(0),0);}
                            let gap=y-rock-i32((span>>8u)&31u);
                            if gap>0 && gap<=12 {
                                treeWall.x=0;
                                treeWall.z=0;
                                if sg.y<0 {treeWall.y=min(treeWall.y,gap-1);}
                                return Proof(vec3i(0),1024,vec3i(0),1023);
                            }
                        }
                    }
                }
            }
            if stemCache() && coverBand(p.y)>0
               && ((p.y<= -1440 && !PREDICT) || (u32(bricks[address+2])&flag)!=0u)
               && !(INTEGRATE_MEADOW && meadowActive && skipShoots(p,sg)) {
                if p.y<= -1440 && !PREDICT {
                    // The sea plane crosses a 16 m stencil. All cells
                    // through that plane exclude ground shoots. End an
                    // upward proof there, even when the ocean is dry.
                    if sg.y>0 {treeWall.y=min(treeWall.y,-1440-p.y);}
                } else {
                    soilBase=address+4-(bit>>5u);
                    let heights=u32(bricks[soilBase+16]);
                    let level=(heights>>u32(2*(bit&15)))&3u;
                    band=(5+2*i32(level))*896;
                }
            }
        }
        i=dot(offset,vec3i(1,25,5));
        if PACKED {i+=2*strideWords()*b;} else {i+=slotHeader()+2+bricks[slotHeader()+1]+125*b;}
    }
    let z=225-220*i32(CACHE);
    let y=z*z;
    var a0:i32;var b0:i32;var c0:i32;var d0:i32;
    var a1:i32;var b1:i32;var c1:i32;var d1:i32;
    if PACKED {
        let base=slotHeader()+2+bricks[slotHeader()+1]+(i>>1u);
        let parity=i&1;
        // X pairs start at offsets 0,5,25,30 in the 5³ brick.
        // Exactly two pairs lie within one word. The other two span
        // adjacent words. The slot stride is even in halfwords.
        // Even origin: whole words 0,15 and split pairs at 2,12.
        // Odd origin: whole words 3,13 and split pairs at 0,15.
        let pair=vec2i(bricks[base+3*parity],bricks[base+15-2*parity]);
        let j=base+2-2*parity;
        let k=base+12+3*parity;
        let odd=vec2i(bricks[j],bricks[k])>>vec2u(16);
        let next=(vec2i(bricks[j+1],bricks[k+1])<<vec2u(16))>>vec2u(16);
        let l=vec4i((pair<<vec2u(16))>>vec2u(16),odd);
        let r=vec4i(pair>>vec2u(16),next);
        let left=select(l.xzwy,l.zxyw,parity==1);
        let right=select(r.xzwy,r.zxyw,parity==1);
        a0=left.x;c0=left.y;a1=left.z;c1=left.w;
        b0=right.x;d0=right.y;b1=right.z;d1=right.w;
    } else {
        a0=control(i);b0=control(i+1);c0=control(i+z);d0=control(i+z+1);
        a1=control(i+y);b1=control(i+y+1);c1=control(i+y+z);d1=control(i+y+z+1);
    }
    let mx=max(vec4i(a0,b0,c0,d0),vec4i(a1,b1,c1,d1));
    if max(max(mx.x,mx.y),max(mx.z,mx.w))*side<=shift-tail-band {return Proof(vec3i(0),1024,vec3i(0),1023);}
    let slopes=vec3i(upper(b0-a0,d0-c0,b1-a1,d1-c1,sg.x)
        ,upper(a1-a0,b1-b0,c1-c0,d1-d0,sg.y)
        ,upper(c0-a0,d0-b0,c1-a1,d1-b1,sg.z));
    if band>0 && !PREDICT && (p.y&255)>=MAX_SHOOT {
        // Every stem must have solid ground no more than MAX_SHOOT cells
        // underneath. In one slab, bound that gain by its largest
        // downward edge plus all residual derivatives. Stop the
        // proof before it would need a different slab's edges.
        let drop=max(max(a0-a1,b0-b1),max(c0-c1,d0-d1));
        let need=MAX_SHOOT*max(0,drop+bandSlope());
        if need<band {
            band=need;
            if sg.y<0 {treeWall.y=min(treeWall.y,(p.y&255)-MAX_SHOOT);}
        }
    }
    var lip=1+dot(w,max(vec3i(0),slopes));
    var fine=0;
    let scale=w.x+w.y+w.z;
    let f=p&vec3i(side-1);
    let lo=min(f.x,min(f.y,f.z));
    let hi=max(f.x,max(f.y,f.z));
    let mid=f.x+f.y+f.z-hi-lo;
    let first=select(select(c0,a1,hi==f.y),b0,hi==f.x);
    let second=select(select(c1,d0,lo==f.y),b1,lo==f.z);
    var density=a0*(side-hi)+first*(hi-mid)+second*(mid-lo)+d1*lo;
    if WALK_ONLY {
        // All unexpanded fields and possible ground cover can only
        // reach cells above this margin. The prefix ends at the first
        // inconclusive sample, even if the atlas also reports a leaf.
        return Proof(max(vec3i(0),slopes),shift-tail-density-band,vec3i(0),1023);
    }
    // Resolve grouped octaves only while the sign is uncertain or the
    // proven air interval is short. Neither test depends on camera distance.
    if !CACHE && (density+tail-shift+band)*16> -lip && density<=tail {
        density+=scalar(p,9u,32);
        tail-=16384; lip+=scale*63;
        density+=scalar(p,8u,32);
        shift=bandBias();fine+=126;tail-=8192; lip+=scale*63;
    }
    if (density+tail-shift+band)*16> -lip && density<=tail {
        if AUDIT_HITS && !PAGED {auditQueries.w++;}
        density+=broadDetail(p);
        let derivative=select(62,35,earthBands());
        shift=select(56,40,earthBands());fine+=derivative;tail=704;lip+=scale*derivative;
    }
    if (density+tail-shift+band)*16> -lip && density<=tail {
        density+=shortDetail(p);
        let derivative=select(61,54,earthBands());
        shift=0;fine+=derivative;tail=0;lip+=scale*derivative;
    }
    // Only enter the native stem classifier once signed terrain
    // density is exact. Air certificates must include the whole band.
    if band>0 && density<=0 && density> -band && tail==0 {
        if plant==0 {
            // A vertical stalk crosses at most three affine pieces in
            // this stencil. The order of X and Z is fixed. Include every
            // Y edge on the possible path down to a root, including ties.
            let top=max(f.x,f.z);
            let bottom=min(f.x,f.z);
            let middle=select(c0-c1,b0-b1,f.x>=f.z);
            let drop=vec3i(d0-d1,middle,a0-a1);
            let crossed=vec3<bool>(f.y-MAX_SHOOT<bottom,f.y>bottom && f.y-MAX_SHOOT<top,f.y>top);
            let lower=select(vec3i(65536),drop,crossed);
            let upperDrop=select(vec3i(-65536),drop,crossed);
            let vertical=min(lower.x,min(lower.y,lower.z));
            let ceiling=max(upperDrop.x,max(upperDrop.y,upperDrop.z));
            // The maximum density along the full root interval
            // inherits the directional upper derivatives of the whole
            // stencil. Translate all samples together, clipping the
            // walk where the bottom would enter the next stencil.
            supportUpper=1;
            stemLimit=0;
            if f.y>=MAX_SHOOT && !PREDICT {
                supportUpper=density+MAX_SHOOT*max(0,ceiling+bandSlope());
            }
            if supportUpper>0 {
                plant=coverPigment(p,density,vertical,ceiling,soilBase,false,0);
            }
            if supportUpper<=0 && !PREDICT {
                if sg.y<0 {treeWall.y=min(treeWall.y,f.y-MAX_SHOOT);}
                return Proof(max(vec3i(0),slopes+bandSlope()),-supportUpper,vec3i(0),1023);
            }
            if plant==0 && density<= -stemLimit && p.y> -1440 && !PREDICT {
                // Within the same XZ cell the admissible density
                // threshold is fixed unless slope or temperature can reopen it.
                let rise=max(0,slopes.y+bandSlope());
                treeWall.x=0;treeWall.z=0;
                return Proof(vec3i(0,rise,0),-density-stemLimit,vec3i(0),1023);
            }
        }
        return Proof(vec3i(1),0,vec3i(1),0);
    }
    var reverse=vec3i(0);
    if PREDICT {
        reverse=vec3i(upper(b0-a0,d0-c0,b1-a1,d1-c1,-sg.x),
                      upper(a1-a0,b1-b0,c1-c0,d1-d0,-sg.y),
                      upper(c0-a0,d0-b0,c1-a1,d1-b1,-sg.z))+fine;
    }
    // A negative coarse slope can offset the unresolved fine slope.
    // Clamp only after adding them, when constructing a monotone box.
    var g=slopes;
    var radius=1023;
    if CACHE && !PREDICT && !EXACT {
        // When each coordinate moves at most half the smallest sorted
        // gap, their order cannot change. Inside this closed simplex
        // the three edge differences give the exact affine gradient.
        // The rate comparison only selects between two safe proofs.
        let room=min(hi-mid,mid-lo)>>1u;
        let useLocal=room*lip>(shift-tail-density)*128;
        let gradient=select(select(vec3i(second-first),vec3i(first-a0),f==vec3i(hi)),vec3i(d1-second),f==vec3i(lo));
        g=select(g,gradient*sg,useLocal);
        radius=select(radius,room,useLocal);
    }
    return Proof(max(vec3i(0),g+fine),select(shift-density-tail-band,-1,density>tail),max(vec3i(0),reverse),radius);
}
// Mirror the origin into the positive octant. A ray starting exactly
// on a face enters the lower cell immediately when moving backwards,
// matching world::raycast_cells. gap is the distance to the next plane.
var<private> rayGap:vec3f;
var<private> rayBias:vec3i;
fn startRay(d:vec3u,sg:vec3i)->vec3i {
    if !GAME_EDITS {
        rayGap=vec3f(.5);
        rayBias=vec3i(d.yzx)-vec3i(d);
        return view.cell.xyz;
    }
    let f=view.phase.xyz;
    let gap=524288-((f*sg)&vec3i(524287));
    rayGap=vec3f(gap)/524288.;
    // For a pair a,b the cross product is an integer plus
    // C = (gap.a*d.b - gap.b*d.a) / 2^19. Twice floor(C) plus one
    // for a nonzero remainder preserves sign AND equality against any
    // integer. Split Q22 directions at bit 11 so signed products fit.
    let lo=vec3i(d&vec3u(2047));
    let hi=vec3i(d>>vec3u(11));
    let top=gap*hi.yzx-gap.yzx*hi;
    let tail=gap*lo.yzx-gap.yzx*lo+((top&vec3i(255))<<vec3u(11));
    let whole=(top>>vec3u(8))+(tail>>vec3u(19));
    rayBias=2*whole+vec3i((tail&vec3i(524287))!=vec3i(0));
    return view.cell.xyz-vec3i((f==vec3i(0))&(sg<vec3i(0)));
}

// Cross the first face of a proven-empty box. Use floating point only
// to predict a crossing. Exact integer residuals correct both round-off
// and ties. Products wrap mod 2^32, but their small differences fit i32.
struct Step {delta:vec3i,t:f32,axis:u32}
fn advance(edge:vec3i,d:vec3u)->Step {
    let num=vec3f(edge)+rayGap;
    let dt=select(num/vec3f(max(d,vec3u(1u))),vec3f(1e20),d==vec3u(0));
    let best=min(dt.x,min(dt.y,dt.z));
    if best>select(.0235,3.1,PAGED || LONG_EDIT_RAY) {return Step(vec3i(0),32000000.,0u);}
    // Compare x/y, y/z, z/x simultaneously. For close crossings the
    // wrapped cross-product difference fits i32 and resolves the order.
    let near=abs(num-dt.yzx*vec3f(d))<vec3f(select(.25,32.,PAGED || LONG_EDIT_RAY));
    let e=vec3u(edge);
    let diff=vec3i(2u*(e*d.yzx-e.yzx*d))+rayBias;
    // Include equality for X before Y and Y before Z. Z must be
    // strictly earlier than X to win the cyclic comparison.
    let before=select(dt<dt.yzx,diff<vec3i(1,1,0),near);
    let x=before.x && !before.z;
    let y=!x && before.y;
    let n=select(select(e.z,e.y,y),e.x,x);
    let den=select(select(d.z,d.y,y),d.x,x);
    let ratio=select(select(dt.z,dt.y,y),dt.x,x);
    // Use the winning row of the antisymmetric pairwise bias.
    let b=rayBias;
    let bias=select(select(vec3i(b.z,-b.y,0),vec3i(-b.x,0,b.y),y),vec3i(0,b.x,-b.z),x);
    let pred=vec3f(d)*ratio+(1.-rayGap);
    if PAGED || LONG_EDIT_RAY {
        // Correct the rounded estimate against the previous crossing.
        // The full quotient handles long rays with several cells of
        // float error. Offset by sixteen cells to keep it unsigned.
        var count=vec3u(pred+.5);
        let err=vec3i(2u*(d*n-(count-1u)*den))+bias;
        let unit=vec3i(i32(2u*den));
        if all(err>= -unit) && all(err<2*unit) {
            count+=vec3u(err>=unit)-vec3u(err<vec3i(0));
        } else {
            count+=vec3u(err+16*unit)/(2u*den)-16u;
        }
        return Step(vec3i(count),ratio*length(vec3f(d)),select(select(3u,2u,y),1u,x));
    }
    // Below .0235 * 2^22 cells the float error is under .1 cell.
    // Bias down by a quarter, then restore the last crossing on each
    // axis by exact comparison, including simultaneous crossings.
    var q=vec3u(max(vec3f(0.),pred-.25));
    let residual=vec3i(2u*(d*n-q*den))+bias;
    q+=vec3u(residual>=vec3i(0));
    return Step(vec3i(q),ratio*length(vec3f(d)),select(select(3u,2u,y),1u,x));
}
override OCEAN:bool=false;
// Game mode reuses the diagnostic buffer. Two records store the palette.
// Nodes follow in preorder: cell/ray = inclusive bounds, hit = flags,
// steps = next record after the subtree. A uniform dry cut omits its 512-byte payload.
override GAME_EDITS:bool=false;
const CUT:u32=16u;
const PLACED:u32=32u;
const WET:u32=64u;
const DRY:u32=128u;
const LEAF:u32=256u;
const ALL_CUT:u32=512u;
const RUNWAY:u32=1024u;
const EDIT_ROOT:u32=2u;
// Match highland_edits::light_flags. The low byte is a probe limit,
// the high flags let unedited scenes bypass every new storage access.
const CROWN_PROBES:u32=255u;
const LIGHT_STRIP:u32=1u<<8u;
const LIGHT_PLACED:u32=1u<<9u;
const LIGHT_CAVITY:u32=1u<<10u;
const ROOM_AIR:u32=1u<<14u;
const LIGHT_DIRECTORY:u32=18u; // reports, including 128 crown addresses
const LIGHT_CROWNS:u32=16u;    // words, after bounds and sun

fn editWord(i:u32)->u32 {
    let row=reports[i>>3u];
    let word=select(vec4u(vec3u(row.cell),row.hit),vec4u(vec3u(row.ray),row.steps),(i&4u)!=0u);
    return word[i&3u];
}
fn editByte(node:u32,p:vec3i)->u32 {
    if reports[node].steps==node+1u {return CUT|DRY;}
    let k=dot(vec3u(p)&vec3u(7u),vec3u(1u,8u,64u));
    let word=editWord((node+1u)*8u+(k>>2u));
    return (word>>(8u*(k&3u)))&255u;
}
// Match edit_light.rs. Only the air cell adjacent to this precise
// face can supply a correction. One header, one sun record and 128
// crown offsets precede the sparse 8³ cavity directory.
fn excavationLight(p:vec3i,face:vec3f)->vec2f {
    let missing=vec2f(-1.);
    if !GAME_EDITS || (u32(view.shadow.w)&LIGHT_CAVITY)==0u {return missing;}
    let base=reports[1].steps;
    if base==0u {return missing;}
    let bounds=reports[base];
    let q=p+vec3i(face);
    let page=q>>vec3u(3);
    if bounds.steps==0u || any(page<bounds.cell) || any(page>bounds.ray) {return missing;}
    let h=vec3u(page)*vec3u(73856093u,19349663u,83492791u);
    let mixed=h.x^h.y^h.z;
    let key=(mixed^(mixed>>16u))*2654435761u;
    var slot=(key^(key>>16u))&bounds.hit;
    for(var i=0u;i<bounds.steps;i++){
        let pair=reports[base+LIGHT_DIRECTORY+(slot>>1u)];
        let entry=select(vec4i(pair.cell,i32(pair.hit)),vec4i(pair.ray,i32(pair.steps)),(slot&1u)!=0u);
        if entry.w==0 {break;}
        if all(entry.xyz==page) {
            let k=dot(vec3u(q)&vec3u(7u),vec3u(1u,8u,64u));
            let word=editWord(base*8u+u32(entry.w)+(k>>1u));
            let light=word>>(16u*(k&1u));
            let code=light&255u;
            if code==0u {break;}
            let ambient=f32(code-1u)/254.;
            // Natural air under a placed roof keeps its slope lighting.
            // Direct visibility already comes from the exact edit ray.
            if (light&ROOM_AIR)!=0u {return vec2f(ambient,-1.);}
            let bit=select(0u,select(2u,4u,face.z!=0.),face.x==0.)+u32(any(face<vec3f(0.)));
            let valid=all(bitcast<vec3f>(reports[base+1u].cell)==view.shadow.xyz);
            let sun=valid && (light&(256u<<bit))!=0u;
            return vec2f(ambient,f32(sun));
        }
        slot=(slot+1u)&bounds.hit;
    }
    return missing;
}
// Native, destructible grade. Same integer half-open strip and inlay
// dimensions as DirtRunway::grade, in the survey coordinate system.
fn runwayAt(p:vec3i,strip:Report)->u32 {
    if any(p.xz<strip.cell.xz) || any(p.xz>strip.ray.xz) {return 0u;}
    if p.y>strip.ray.y {return CUT|RUNWAY;}
    if p.y<=strip.ray.y-4 {return PLACED|3u;}
    if p.y==strip.ray.y {
        let center=(strip.cell.xz+strip.ray.xz+1)/2;
        let delta=p.xz-center;
        let m=max(delta,-delta-1);
        let ab=select(m.yx,m,strip.ray.x-strip.cell.x>strip.ray.z-strip.cell.z);
        if max(strip.ray.x-strip.cell.x,strip.ray.z-strip.cell.z)>60000 {
            let end=33600-ab.x;
            let paint=(ab.y>=444 && ab.y<452) || (ab.y<6 && end>850 && end%800<480)
              || (end>=160 && end<700 && ab.y<384 && ab.y%64<32)
              || (end>=4800 && end<5520 && ab.y>=160 && ab.y<288)
              || (end>=1600 && end<10400 && end%2400<320 && ab.y>=144 && ab.y<208);
            return PLACED|select(3u,8u,paint);
        }
        if (ab.y>=170 && ab.y<174) || (ab.y<3 && ab.x%320<160) ||
           (ab.x>=3808 && ab.x<4000 && ab.y<144 && ab.y%32<16) {
            return PLACED|8u;
        }
    }
    return PLACED|select(2u,3u,max(strip.ray.x-strip.cell.x,strip.ray.z-strip.cell.z)>60000);
}
fn editAt(p:vec3i)->u32 {
    let root=reports[EDIT_ROOT];
    let runway=(root.hit&RUNWAY)!=0u;
    // A normal root encloses every append tree. The runway header
    // describes only its strip, with independent edits allowed outside.
    if !runway && (any(p<root.cell) || any(p>root.ray)) {return 0u;}
    var i=EDIT_ROOT+u32(runway);
    let end=root.steps;
    while i<end {
        let n=reports[i];
        if any(p<n.cell) || any(p>n.ray) {i=n.steps;continue;}
        if (n.hit&LEAF)!=0u {
            let v=editByte(i,p)|(n.hit&ALL_CUT);
            if v!=0u {return v;}
            break;
        }
        i++;
    }
    if runway {return runwayAt(p,root);}
    return 0u;
}
// Native edits and the terrain beam are independent. Intersect additions
// even inside a certified empty beam. The float test only rejects obvious
// misses. At a leaf the last entry plane and every subsequent crossing
// use the same exact rational arithmetic as the native terrain walk.
fn editRayTo(eye:vec3i,sg:vec3i,d:vec3u,mask:u32,stop:i32,limit:f32)->Step {
    var best=Step(vec3i(0),32000000.,0u);
    var count=stop;
    let end=reports[EDIT_ROOT].steps;
    let inv=4194304./vec3f(max(d,vec3u(1u)));
    var i=EDIT_ROOT;
    while i<end {
        let n=reports[i];
        let strip=(n.hit&RUNWAY)!=0u;
        let nextIndex=select(n.steps,i+1u,strip);
        if (n.hit&mask)==0u {i=nextIndex;continue;}
        let a=(n.cell-eye)*sg;
        let b=(n.ray-eye)*sg;
        let first=max(vec3i(0),min(a,b));
        let last=max(a,b);
        if any(last<vec3i(0)) || any(first>vec3i(i32(limit)+1)) ||
            any((first>vec3i(0))&(d==vec3u(0u))) || dot(first,vec3i(1))>=count {
            i=nextIndex;continue;
        }
        // The mirrored eye can lie anywhere in the first cell. Only
        // reject definite misses here, leaving slack for slab rounding.
        let pad=select(1.125,16.,PAGED || LONG_EDIT_RAY);
        let near=(vec3f(first)-pad)*inv;
        let far=(vec3f(last)+pad)*inv;
        if max(near.x,max(near.y,near.z))>min(far.x,min(far.y,far.z)) {i=nextIndex;continue;}
        if (n.hit&LEAF)==0u {i++;continue;}
        var s=Step(vec3i(0),0.,0u);
        if any(first>vec3i(0)) {
            let side=hitFace(first,d,sg);
            s=advance(select(vec3i(32000000),first-1,side!=vec3f(0.)),d);
        }
        while s.t<=limit && all(s.delta<=last) {
            let rank=dot(s.delta,vec3i(1));
            if rank>=count {break;}
            let point=eye+sg*s.delta;
            var code=0u;
            if strip {
                if (mask&PLACED)==0u {break;}
                if all(s.delta>=first) {code=editAt(point);}
            } else {
                code=editByte(i,point);
            }
            if (code&mask)!=0u {
                best=s;
                count=rank;
                break;
            }
            s=advance(s.delta,d);
        }
        i=nextIndex;
    }
    return best;
}
fn editRay(eye:vec3i,sg:vec3i,d:vec3u,mask:u32,stop:i32)->Step {
    return editRayTo(eye,sg,d,mask,stop,view.eye.w);
}

struct OceanField {
    ocean_grid:vec4i,
    ocean_phase:array<vec4i,2>,
    ocean_dx:array<vec4i,2>,
    ocean_dz:array<vec4i,2>,
    ocean_amp:array<vec4i,256>,
}
@group(0) @binding(9) var<uniform> lattice_view:OceanField;

struct SeaHit {cell:vec3i, t:f32, steps:u32, submerged:bool, axis:u32}
// --wind supplies one constant velocity over the whole field. Every
// node therefore carries identical energy, including after recentering.
// Packed as in Surface::pack_surface. The bottom five bits are the
// signed native lift. Pressure residue may only tilt reflected light.
fn wakeByte(j:i32)->i32 {
    let word=geometry[16+(j>>2u)];
    return (word<<u32(24-8*(j&3)))>>24u;
}
fn wakeLift(value:i32)->i32 {
    return (value<<27u)>>27u;
}
fn wakeHeight(j:i32)->f32 {
    let value=wakeByte(j);
    return f32(wakeLift(value))+.125*f32(value>>5u);
}
// Lift and Chebyshev radius safe for the analytic wave interval.
// Keep the first published tile for overlaps, as in Surface::highlands_head.
fn wakeAt(q:vec2i)->vec2i {
    var radius=32000000;
    for(var i=0;i<i32(view.up.w);i++){
        // Elevated water has independent wet and dry voxels in the
        // journal. Its pressure field must never move the sea below.
        if geometry[4*i+2]!=0 {continue;}
        let local=q-vec2i(geometry[4*i],geometry[4*i+1]);
        let distance=max(-local,local-127);
        let k=max(distance.x,distance.y);
        if k<=0 {
            let j=local.x+128*local.y+16384*i;
            return vec2i(wakeLift(wakeByte(j)),0);
        }
        radius=min(radius,k-1);
    }
    return vec2i(0,radius);
}
// Native heights divided by native horizontal distance give metres per
// metre. Taper the optical gradient at the patch perimeter, never lift.
fn wakeSlope(q:vec2i,channel:bool)->vec2f {
    if !GAME_EDITS || view.up.w==0. {return vec2f(0.);}
    for(var i=0;i<i32(view.up.w);i++){
        if (geometry[4*i+2]!=0)!=channel {continue;}
        let local=q-vec2i(geometry[4*i],geometry[4*i+1]);
        let edge=min(local,127-local);
        let margin=min(edge.x,edge.y);
        if margin<1 {continue;}
        let j=local.x+128*local.y+16384*i;
        let slope=vec2f(wakeHeight(j+1)-wakeHeight(j-1),wakeHeight(j+128)-wakeHeight(j-128));
        return .5*smoothstep(0.,8.,f32(margin))*slope;
    }
    return vec2f(0.);
}
// Thousands of rays can visit one nearby ocean column. Evaluate each
// oscillator once per cell in the 32 m square. Far cells use identical math.
@compute @workgroup_size(8,8)
fn waterTile(@builtin(global_invocation_id) id:vec3u) {
    let q=view.cell.xz+vec2i(i32(id.x)*4,i32(id.y))-256;
    let j=u32(OCEAN_BASE)+4u*id.x+512u*id.y;
    geometry[j]=ocean_fixed(q);
    geometry[j+1u]=ocean_fixed(q+vec2i(1,0));
    geometry[j+2u]=ocean_fixed(q+vec2i(2,0));
    geometry[j+3u]=ocean_fixed(q+vec2i(3,0));
}
fn gameSwell(q:vec2i)->i32 {
    let local=q-view.cell.xz+256;
    if abs(view.cell.y+1440)<=256 && all(vec2u(local)<vec2u(512)) {
        return geometry[OCEAN_BASE+local.x+512*local.y];
    }
    return ocean_fixed(q);
}
fn swellFixed(q:vec2i)->i32 {
    if GAME_EDITS {return gameSwell(q)+wakeAt(q).x*1048576;}
    return ocean_sum(q,lattice_view.ocean_amp[0]);
}
// Derivative of the unrounded parabolic bands at this cell. Only
// highlights use this derivative. Wetness retains both integer shifts.
fn waveSlope(q:vec2i)->vec2f {
    var result=vec2f(0.);
    var amp=lattice_view.ocean_amp[0];
    if GAME_EDITS {amp=ocean_amplitude(q);}
    for(var b=0u;b<2u;b++) {
        let dx=lattice_view.ocean_dx[b];
        let dz=lattice_view.ocean_dz[b];
        let p=q.x*dx+q.y*dz+lattice_view.ocean_phase[b];
        let phase=vec4f((p&vec4i(65535))-vec4i(32768));
        let tangent=(.5-abs(phase)/32768.)*vec4f(amp);
        let scale=select(1.,.25,b==1u)/1048576.;
        result+=scale*vec2f(dot(tangent,vec4f(dx)),dot(tangent,vec4f(dz)));
    }
    return result;
}
// Approximate the footprint of a sunbeam on a submerged voxel.
// Back-project through a flat interface, then use the curvature of
// the short waves to estimate how the footprint expands or contracts.
fn seabedFlux(p:vec3i,depth:f32,sun:vec3f)->f32 {
    let eta=.75;
    let down=sqrt(1.-eta*eta*(1.-sun.y*sun.y));
    let bend=1.-eta*sun.y/down;
    let offset=depth*eta*sun.xz/down;
    let dx=lattice_view.ocean_dx[1];
    let dz=lattice_view.ocean_dz[1];
    let phase=(p.x*dx+p.z*dz+lattice_view.ocean_phase[1])&vec4i(65535);
    let kx=vec4f(dx)*.0000958738;
    let kz=vec4f(dz)*.0000958738;
    let theta=vec4f(phase)*.0000958738+kx*offset.x+kz*offset.y;
    // Smooth periodic curvature avoids discontinuities at the joins
    // of the piecewise parabolic oscillator. Heights stay unchanged.
    var amplitude=vec4f(lattice_view.ocean_amp[0])/1024.;
    if GAME_EDITS {amplitude=vec4f(ocean_amplitude(p.xz))/1024.;}
    // Higher integer harmonics of those same phases approximate
    // capillary structure. Each join is periodic under phase wrap.
    let detail=sin(vec4f(5.,4.,4.,3.)*theta+2.2*sin(theta.yzwx)+1.3*cos(2.*theta.zwxy)+vec4f(.6,1.4,3.2,2.1));
    let c=(sin(theta)*amplitude+detail*min(vec4f(11.),vec4f(10.,4.7,7.1,4.8)*sqrt(amplitude)))*(bend*depth);
    let xx=1.+dot(c,kx*kx);
    let zz=1.+dot(c,kz*kz);
    let xz=dot(c,kx*kz);
    let area=abs(xx*zz-xz*xz);
    let focus=clamp(.62/(.063+area),.38,4.2);
    return mix(1.,focus,1.-smoothstep(121.,340.,depth));
}
fn packedDensity(start:i32,j:i32)->i32 {
    let word=bricks[start+(j>>1u)];
    return (word<<u32(16-16*(j&1)))>>16u;
}
// Native distances around each shore rock precede the shadow maps.
// Run only in occupied shore tiles. Foam follows water in world space.
fn shadowStart()->u32 {
    return arrayLength(&plants)-ATLAS_VARIANTS*(1u+8u*8192u);
}
fn surfContact(p:vec3i,slot:i32)->f32 {
    if (p.y>>8u)!= -6 {return 0.;}
    let site=standAt(p.xz);
    let cell=standCell(site,-6);
    let k=standIndex(site);
    var owner=slot;
    if EARTH && HIGHLANDS {
        owner=tileSlot(index3(cell>>vec3u(2)));
        if owner<0 {return 0.;}
    }
    var word=0u;
    if cacheStands() {
        word=stampedPair(cell,k,owner);
        if (word&128u)!=0u {return 0.;}
    } else {word=plantCode(treeMask(cell,owner),k);}
    let code=word&127u;
    if code==0u {return 0.;}
    let record=instanceAt(cell,k,site,code,word);
    let h=record.orientation;
    let rock=record.kind-28;
    if rock<0 || rock>=4 {return 0.;}
    let v=p-cell*256;
    let delta=v.xz-record.root;
    let rot=select(delta,delta.yx,(h&65536u)!=0u);
    let xz=rot*select(vec2i(1),vec2i(-1),(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u))+44;
    let q=vec3i(xz.x,v.y-rootLift(code)+10,xz.y);
    if any(vec3u(q)>=vec3u(88,48,88)) {return 0.;}
    let base=shadowStart()-88u*88u*48u;
    let i=u32(dot(q,vec3i(1,88*88,88))+rock*88*88*48);
    let gap=f32((plants[base+(i>>2u)]>>((i&3u)*8u))&255u);
    let edge=min(xz,87-xz);
    return (1.-smoothstep(1.,10.,gap))*smoothstep(0.,4.,f32(min(edge.x,edge.y)));
}
var<private> contact:f32;
// Use the rock density at the first wet cell for the surf zone.
// Read the four ordered simplex corners from the same native brick.
fn shoreGap(p:vec3i)->f32 {
    let tile=index3(p>>vec3u(10));
    let frac=vec3f(p&vec3i(1023))/1024.;
    let a0=vec4f(f32(vertex(tile)),f32(vertex(tile+1)),f32(vertex(tile+225)),f32(vertex(tile+226)));
    let a1=vec4f(f32(vertex(tile+50625)),f32(vertex(tile+50626)),f32(vertex(tile+50850)),f32(vertex(tile+50851)));
    let row=mix(a0,a1,frac.y);
    let col=mix(row.xz,row.yw,frac.x);
    let broad=mix(col.x,col.y,frac.z)*1024.;
    let slot=tileSlot(tile);
    if slot<0 {return max(0.,-broad/208.);}
    if TREES {contact=surfContact(p,slot);}
    // Positive support vanishes on a certified air face. Taking the
    // positive part before interpolation preserves narrow banks where
    // a strong rock corner and a deep water corner cancel.
    let support=mix(max(vec4f(0.),a0+28.),max(vec4f(0.),a1+28.),frac.y);
    let pair=mix(support.xz,support.yw,frac.x);
    let influence=smoothstep(0.,12.,mix(pair.x,pair.y,frac.z));
    let start=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot;
    let stride=vec3i(1,25,5);
    let i=dot((p>>vec3u(8))&vec3i(3),stride);
    let f=p&vec3i(255);
    let hi=max(f.x,max(f.y,f.z));
    let lo=min(f.x,min(f.y,f.z));
    let mid=f.x+f.y+f.z-hi-lo;
    let a=packedDensity(start,i);
    let b=packedDensity(start,i+dot(vec3i(f==vec3i(hi)),stride));
    let c=packedDensity(start,i+dot(vec3i(f>vec3i(lo)),stride));
    let e=packedDensity(start,i+31);
    let rho=a*(256-hi)+b*(hi-mid)+c*(mid-lo)+e*lo;
    var local=f32(rho);
    if rho> -14500 {
        let extra=broadDetail(p)+shortDetail(p);
        local+=smoothstep(-14500.,-9500.,local)*f32(extra);
    }
    return max(0.,-mix(broad,local,influence)/208.);
}
fn wetAt(p:vec3i,peak:i32)->bool {
    let y=p.y+1440;
    if y>=peak {return false;}
    if y< -peak {return true;}
    return y<((swellFixed(p.xz)+524288)>>20u);
}
// Same cell-centre test as medium::Water::wet. The transform addresses
// a native hold in its moving local frame, with up to 12,288 dry bits.
fn hullRow(i:i32)->vec4f {
    return bitcast<vec4f>(vec4i(geometry[i],geometry[i+1],geometry[i+2],geometry[i+3]));
}
fn dryHold(offset:vec3i)->bool {
    if any(abs(offset)>vec3i(32)) {return false;}
    let p=vec4f(vec3f(offset),1.);
    let pos=vec3f(dot(p,hullRow(HULL_BASE+4)),dot(p,hullRow(HULL_BASE+8)),dot(p,hullRow(HULL_BASE+12)));
    let first=HULL_BASE+16;
    let extent=first+4;
    let lo=vec3i(geometry[first],geometry[first+1],geometry[first+2]);
    let size=vec3u(vec3i(geometry[extent],geometry[extent+1],geometry[extent+2]));
    let c=vec3u(vec3i(floor(pos+.5))-lo);
    if any(c>=size) || pos.y<=bitcast<f32>(geometry[extent+3]) {return false;}
    let j=c.x+size.x*(c.y+size.y*c.z);
    return (u32(geometry[extent+4+i32(j>>5u)])&(1u<<(j&31u)))!=0u;
}
// March only inside the bounded crest slab. The same Q22 crossings as
// terrain give an integer ordering even when a ray grazes two surfaces.
fn seaHit(eye:vec3i,sg:vec3i,d:vec3u,w:vec3i,stop:i32,eligible:bool)->SeaHit {
    var peak=lattice_view.ocean_grid.z+select(0,8,GAME_EDITS && view.up.w>0.);
    let startWet=wetAt(eye,peak);
    var below=startWet;
    var limit=stop;
    var edited=false;
    if GAME_EDITS {
        edited=(reports[EDIT_ROOT].hit&(WET|DRY))!=0u;
        if edited {
            let flags=editAt(eye);
            if (flags&(WET|DRY))!=0u {below=(flags&WET)!=0u;}
        }
    }
    let hasHull=HULL_MASK && geometry[HULL_BASE+3]!=0;
    var anchor=vec3i(0);
    if hasHull {
        anchor=vec3i(geometry[HULL_BASE],geometry[HULL_BASE+1],geometry[HULL_BASE+2]);
        if dryHold(eye-anchor) {below=false;}
        // Only an immersed eye needs to find the dry hold before the
        // next wave crossing. Keep the whole compartment in the slab.
        if below {peak=max(peak,abs(anchor.y+1440)+33);}
    }
    var miss=SeaHit(eye,32000000.,0u,below,0u);
    // The first flight page initializes every pixel. If the ray missed
    // its core, no crossing can survive the page's eligibility test.
    // Still preserve immersion at the exact eye, including edited water.
    if PAGED && !eligible {return miss;}
    if GAME_EDITS && edited {
        let kind=select(WET,DRY,below);
        if (reports[EDIT_ROOT].hit&kind)!=0u {
            let hit=editRay(eye,sg,d,kind,stop);
            if hit.t<=view.eye.w {
                limit=dot(hit.delta,vec3i(1));
                miss=SeaHit(eye+sg*hit.delta,hit.t,u32(limit),below,hit.axis);
            }
        }
    }
    var axis=0u;
    let y=eye.y+1440;
    var q=vec3i(0);
    var t=0.;
    if below==startWet && (y>=peak || y< -peak) {
        if d.y==0u || (below!=(sg.y>0)) {return miss;}
        let gap=select(y-peak,-peak-1-y,below);
        let entry=advance(vec3i(32000000,gap,32000000),d);
        q=entry.delta;t=entry.t;axis=entry.axis;
    }
    // For a phase displacement D, the Q12 oscillator changes by at
    // most (abs(D)+15)/2+1, accounting for both integer shifts.
    // Add the quarter-strength short band and round the combined
    // remainder up to 12 per amplitude unit. No amplitude gradient
    // is needed for spatially uniform wind.
    let amp=lattice_view.ocean_amp[0];
    let dx=lattice_view.ocean_dx;
    let dz=lattice_view.ocean_dz;
    var gx=(dot(amp,4*abs(dx[0])+abs(dx[1]))+127)>>7u;
    var gz=(dot(amp,4*abs(dz[0])+abs(dz[1]))+127)>>7u;
    var rounding=12*dot(amp,vec4i(1));
    if GAME_EDITS {
        // Nonuniform weather uses the Field-wide slope bound. Reserve
        // oscillator rounding and two bilinear truncations per channel.
        gx=lattice_view.ocean_grid.w;
        gz=gx;
        rounding=12*((peak*1024+4)/5)+8*5120;
    }
    let closing=select(0,65536,below==(sg.y>0));
    let horizontal=1+w.x*gx+w.z*gz;
    let lip=horizontal+w.y*closing;
    loop {
        let steps=q.x+q.y+q.z;
        if steps>=limit || t>view.eye.w {break;}
        let p=eye+sg*q;
        let v=p.y+1440;
        // At the final trough (or crest from beneath), the first
        // changed cell can lie just OUTSIDE the oscillator slab.
        // Its sign is known exactly, so emit that crossing before exit.
        if v>=peak || v< -peak {
            if (v< -peak)==below {break;}
            if (GAME_EDITS && edited && (editAt(p)&select(DRY,WET,below))!=0u)
                || (hasHull && !below && dryHold(p-anchor)) {
                let next=advance(q,d);
                q=next.delta;t=next.t;axis=next.axis;
                continue;
            }
            return SeaHit(p,t,u32(steps),below,axis);
        }
        var h:i32;
        var radius=32000000;
        if GAME_EDITS {
            let wake=wakeAt(p.xz);
            radius=wake.y;
            h=gameSwell(p.xz)+wake.x*1048576;
        } else {h=swellFixed(p.xz);}
        let gap=v*1048576+524288-h;
        if hasHull && gap<=0 && dryHold(p-anchor) {
            if below {return SeaHit(p,t,u32(steps),true,axis);}
            let next=advance(q,d);
            q=next.delta;t=next.t;axis=next.axis;
            continue;
        }
        if (gap<=0)!=below {
            if GAME_EDITS && edited && (editAt(p)&select(DRY,WET,below))!=0u {
                let next=advance(q,d);
                q=next.delta;t=next.t;axis=next.axis;
                continue;
            }
            return SeaHit(p,t,u32(steps),below,axis);
        }
        let budget=max(0,(abs(gap)-1-rounding)>>4u);
        // Whole vertical cells leave some slack. Spend the remainder
        // on the horizontal interval within the last proven layer.
        let up=extent(w,budget,lip).y;
        let span=extent(w,budget-closing*up,horizontal);
        var edge=q+vec3i(span.x,up,span.z);
        if GAME_EDITS && view.up.w>0. {
            edge=min(edge,q+vec3i(radius,32000000,radius));
        }
        if hasHull && below {
            let delta=abs(p-anchor);
            let safe=max(0,max(delta.x,max(delta.y,delta.z))-33);
            edge=min(edge,q+vec3i(safe));
        }
        let next=advance(edge,d);
        q=next.delta;t=next.t;axis=next.axis;
    }
    return miss;
}


// Select the latest crossed plane. A zero count contributes no face.
// Break simultaneous crossings in the same X,Y,Z order as picking.
fn hitFace(q:vec3i,direction:vec3u,sg:vec3i)->vec3f {
    let d=max(direction,vec3u(1u));
    let e=vec3u(q-1);
    let num=max(vec3f(0.),vec3f(q-1)+rayGap);
    let t=num/vec3f(d);
    let near=(abs(num-t.yzx*vec3f(d))<vec3f(select(.25,32.,PAGED || LONG_EDIT_RAY))) &
        (q>vec3i(0)) & (q.yzx>vec3i(0));
    let diff=vec3i(2u*(e*d.yzx-e.yzx*d))+rayBias;
    let later=select(t>t.yzx,diff>vec3i(0),near);
    let tied=select(t==t.yzx,diff==vec3i(0),near);
    let x=(later.x || tied.x) && !later.z;
    let y=!x && (later.y || tied.y);
    return -vec3f(sg)*select(select(vec3f(0,0,1),vec3f(0,1,0),y),vec3f(1,0,0),x);
}
// Fixed world-space material fields. Use both the native face and local
// rock slope. The lighting probes never participate in visibility.
// Regional moisture and temperature fields are continuous in all three
// dimensions. Local slope and shelter determine the final material.
fn weather(p:vec3i)->vec2f {
    if !WILD {return vec2f(.5);}
    let cell=clamp((p.xz>>vec2u(13))-(view.origin.xz>>vec2u(3)),vec2i(0),vec2i(28));
    let i=climateFirst()+cell.x+30*cell.y;
    let f=vec2f(p.xz&vec2i(8191))/8192.;
    return mix(mix(unpack2x16unorm(grid[i]),unpack2x16unorm(grid[i+1]),f.x),
               mix(unpack2x16unorm(grid[i+30]),unpack2x16unorm(grid[i+31]),f.x),f.y);
}
// Basalt fraction, hydrothermal recharge, accumulated ice, runoff.
// Interpolate in world space so the same deposit survives grid rebases.
fn deposits(p:vec3i)->vec4f {
    if !EARTH || !WILD || !HIGHLANDS {return vec4f(0.);}
    let cell=(p.xz>>vec2u(10))-view.origin.xz;
    let i=climateFirst()+900+cell.x+225*cell.y;
    let f=vec2f(p.xz&vec2i(1023))/1024.;
    return mix(mix(unpack4x8unorm(grid[i]),unpack4x8unorm(grid[i+1]),f.x),
               mix(unpack4x8unorm(grid[i+225]),unpack4x8unorm(grid[i+226]),f.x),f.y);
}
fn rainfall(p:vec3i)->f32 {
    return rainfallAt(p,weather(p).y);
}
fn rainfallAt(p:vec3i,moisture:f32)->f32 {
    return .98*(moisture-.5)+select(.83,.26,EARTH)*f32(scalar(p+vec3i(6713,821,3209),14u,64))/1048576.
          +.23*f32(scalar(p,12u,64))/262144.;
}
// One regional snow balance for stone, understory and crowns. The
// weather texture stores sea-level heat. Elevation and precipitation
// act in the same units for every material. Exposure changes retention.
fn coldAir(p:vec3i,heat:f32)->f32 {
    let mass=f32(scalar(p+vec3i(817,-3001,2000),15u,64))/2097152.;
    return smoothstep(-.17,.46,(.50-heat)+.76*mass);
}
fn snowBalance(y:f32,heat:f32,rain:f32,cold:f32,arid:f32)->f32 {
    return y+93.*rain+99.*cold-2010.*heat-115.*arid-94.;
}
fn snowLoad(p:vec3i,air:vec2f,skyView:f32,retention:f32)->f32 {
    let y=f32(p.y)/16.;
    // rainfallAt <= .98 and retention <= 1. Even a saturated cold
    // front cannot reach the accumulation threshold below this point.
    if y-2010.*air.x<80. || skyView<=.14 {return 0.;}
    let rain=rainfallAt(p,air.y);
    let dry=1.-smoothstep(-.35,-.025,rain);
    let high=snowBalance(y,air.x,rain,coldAir(p,air.x),dry);
    return smoothstep(300.,392.,high+42.+46.*retention)*smoothstep(.14,.68,skyView);
}
// The final slab of the cache holds illumination only. No traversal,
// occupancy or material classification depends on the light volume.
// Flight pages retain one copy of the constant sky and bedrock
// lighting layers. The last three layers use the boundary colour.
fn lightSpan()->vec2i {
    if !PAGED {return vec2i(0,GRID_LAYERS);}
    let limits=grid[arrayLength(&grid)-1u];
    return vec2i(i32(limits&255u),i32((limits>>8u)&255u));
}
fn lightsStart()->i32 {
    let span=lightSpan();
    return i32(arrayLength(&bricks))-50625*(span.y-span.x);
}
// One word per 8 x 8 local roof tile bounds the layers where the
// illumination probes may be unsaturated. Both atomics start at zero.
// The deficit is GRID_LAYERS minus the first non-bedrock layer.
var<workgroup> floorDeficit:atomic<u32>;
var<workgroup> skyStart:atomic<u32>;
fn limitsStart()->i32 {return lightsStart()-50625-29*29;}
@compute @workgroup_size(8,8)
fn roofMap(@builtin(global_invocation_id) id:vec3u,
           @builtin(workgroup_id) group:vec3u,
           @builtin(local_invocation_index) lane:u32){
    if all(id.xy<vec2u(225)){
        let col=i32(id.x+225u*id.y);
        if cacheStands() {
            for(var j=0u;j<4u;j++){
                packMeadow(id.xy*2u+vec2u(j&1u,j>>1u),9u,0u,MEADOW_GROWTH);
            }
            if all(id.xy<vec2u(MEADOW_STAND)) {packMeadow(id.xy,11u,MEADOW_OFFSET,MEADOW_STAND);}
        }
        var roof=-25.;
        var prev=-65535.;
        var high=0u;
        for(var i=GRID_LAYERS-1;i>=0;i--){
            let d=f32(vertex(col+i*50625));
            if GAME_EDITS && !PAGED && high==0u && d> -256. {high=u32(i+1);}
            if d>=0. {
                roof=f32(i-24)+d/max(1.,d-prev);
                break;
            }
            prev=d;
        }
        bricks[lightsStart()-50625+col]=bitcast<i32>(roof);
        if GAME_EDITS && !PAGED {
            var low=0;
            while low<GRID_LAYERS && vertex(col+low*50625)>=256 {low++;}
            atomicMax(&floorDeficit,u32(GRID_LAYERS-low));
            atomicMax(&skyStart,high);
        }
    }
    if GAME_EDITS && !PAGED {
        workgroupBarrier();
        if lane==0u {
            let low=u32(GRID_LAYERS)-atomicLoad(&floorDeficit);
            bricks[limitsStart()+i32(group.x+29u*group.y)]=i32(low|(atomicLoad(&skyStart)<<8u));
        }
    }
}
fn skylight(col:i32,h:f32)->f32 {
    let roof=bitcast<f32>(bricks[lightsStart()-50625+col]);
    return smoothstep(-.42,.64,h-roof);
}
@compute @workgroup_size(8,4,4)
fn illuminate(@builtin(global_invocation_id) gid:vec3u){
    let span=lightSpan();
    let id=gid+vec3u(0u,0u,u32(span.x));
    if any(id>=vec3u(225,225,u32(span.y))){return;}
    let col=i32(id.x+225u*id.y);
    let index=col+50625*i32(id.z);
    let address=lightsStart()+index-50625*span.x;
    let q=vec3i(id.xzy)+view.origin.xyz;
    if any(id.xy<vec2u(4)) || any(id.xy>vec2u(220)) || q.y>=TOP-2 {
        bricks[address]=bitcast<i32>(pack4x8unorm(vec4f(1.,0.,1.,1.)));
        return;
    }
    if GAME_EDITS && !PAGED {
        // Each probe reaches at most four knots. The nine inclusive
        // positions on each axis touch exactly two 8-knot roof tiles.
        let t=(id.xy-vec2u(4u))>>vec2u(3u);
        let a=limitsStart()+i32(t.x+29u*t.y);
        let limits=vec4u(vec4i(bricks[a],bricks[a+1],bricks[a+29],bricks[a+30]));
        let floor=limits&vec4u(255u);
        let sky=limits>>vec4u(8u);
        // At least one full solid layer overhead shuts off skylight.
        // The nearest side and first sun probes also saturate black.
        if id.z+1u<min(min(floor.x,floor.y),min(floor.z,floor.w)) &&
                (id.z>0u || view.sunlight.y>=0.) {
            bricks[address]=0;
            return;
        }
        // The roof lies below this level and even a downward sun
        // probe stays in air with d <= -256. The widest smoothstep
        // ends at 146000, below 256 * 1024.
        if id.z>=max(max(sky.x,sky.y),max(sky.z,sky.w))+4u {
            bricks[address]=-1;
            return;
        }
    }
    let height=f32(q.y);
    let up=skylight(col,height);
    var side=0.;
    var access=0.;
    if up<1. {
        var dirs=array<i32,8>(1,-1,225,-225,226,-226,224,-224);
        for(var i=0;i<8;i++){
            let d=dirs[i];
            let a=smoothstep(-240.,185.,-f32(vertex(index+d)));
            let b=a*smoothstep(-168.,123.,-f32(vertex(index+2*d+50625)));
            let c=b*smoothstep(-120.,92.,-f32(vertex(index+4*d+101250)));
            let near=a*skylight(col+d,height);
            let mid=b*skylight(col+2*d,height+1.);
            let far=c*skylight(col+4*d,height+2.);
            side+=max(near,max(.79*mid,.51*far));
            access+=a;
        }
    }
    var sun=1.;
    for(var k=1;k<=4;k++){
        let p=q*1024+vec3i(view.sunlight.xyz*f32(k*1024));
        if p.y>=SKY {break;}
        let width=50000.+24000.*f32(k);
        sun=min(sun,smoothstep(-width,width,-f32(scalar(p,10u,64))));
    }
    let port=mix(1.-exp(-side*.66),1.,up);
    bricks[address]=bitcast<i32>(pack4x8unorm(vec4f(up,port,sun,max(up,access*.125))));
}
// Approximate reflected radiance from the same 3D ridge field. Probe
// above the waterline so submerged banks do not reflect as cliffs.
fn reflectedShore(p:vec3i,dir:vec3f)->f32 {
    var blocked=0.;
    for(var i=0;i<8;i++){
        let reach=96+i*(88+21*i*i);
        let v=p+vec3i(vec3f(dir.x,max(0.,dir.y),dir.z)*f32(reach));
        let radius=abs(v.xz-select(view.cell.xz,p.xz,PAGED));
        let extent=max(radius.x,radius.y);
        if extent>=97000 {break;}
        let width=43000.+18.*f32(reach);
        let d=f32(scalar(v,10u,64));
        let taper=1.-smoothstep(84400.,97000.,f32(extent));
        blocked=max(blocked,taper*smoothstep(-width,width,d)*exp(-.000052*f32(reach)));
    }
    return blocked;
}
fn lightPair(i:i32,f:f32)->vec4f {
    return mix(unpack4x8unorm(u32(bricks[i])),unpack4x8unorm(u32(bricks[i+1])),f);
}
fn lightPlane(i:i32,f:vec2f)->vec4f {
    return mix(lightPair(i,f.x),lightPair(i+225,f.x),f.y);
}
fn lightAt(p:vec3i)->vec4f {
    if PAGED {
        // Surface normals and secondary water hits may extend beyond
        // the owning core. Use the stored lighting halo on either side.
        let col=(p.xz>>vec2u(10))-view.origin.xz;
        if any(col<vec2i(0)) || any(col>=vec2i(224)) {return vec4f(1.);}
    }
    let q=clamp(p.y,-24576,SKY-1);
    let pos=vec3i(p.x,q,p.z);
    let f=vec3f(pos&vec3i(1023))/1024.;
    if PAGED {
        let span=lightSpan();
        let layer=(q>>10u)-view.origin.y;
        let edge=vec4f(1.,0.,1.,1.);
        if layer>=GRID_LAYERS-3 {return edge;}
        let base=lightsStart()+index3(vec3i(pos.x>>10u,view.origin.y,pos.z>>10u))-50625*span.x;
        let z=clamp(vec2i(layer,layer+1),vec2i(span.x),vec2i(span.y-1));
        let a=lightPlane(base+50625*z.x,f.xz);
        if layer==GRID_LAYERS-4 {return mix(a,edge,f.y);}
        return mix(a,lightPlane(base+50625*z.y,f.xz),f.y);
    }
    let i=lightsStart()+index3(pos>>vec3u(10));
    return mix(lightPlane(i,f.xz),lightPlane(i+50625,f.xz),f.y);
}

// Farther ridges cast broad penumbrae. Clip the probe at a fixed
// eye-relative radius inside the resident halo. Window shifts do not
// move this guard. All directions and sample spacings are world-fixed.
fn ridgeLight(p:vec3i,sun:vec3f)->f32 {
    var light=1.;
    for(var i=2;i<9;i++){
        let offset=2048+i*(784+92*i);
        let q=p+vec3i(sun*f32(offset));
        if q.y>=SKY {break;}
        let reach=abs(q.xz-select(view.cell.xz,p.xz,PAGED));
        let radius=max(reach.x,reach.y);
        if radius>=97000 {break;}
        let density=f32(scalar(q,10u,64));
        let width=42000.+f32(offset)*14.;
        let shade=smoothstep(-width,width,density);
        let visible=1.-smoothstep(84400.,97000.,f32(radius));
        light=min(light,1.-visible*shade);
        if EARTH && light==0. {break;}
    }
    return light;
}

// The original oriented atlas remains immutable. The worker checks
// every surviving native sample of a changed instance, including partial
// branch cuts. The full signed key is required even on a hash collision.
// -2 = all removed, -1 = regular atlas. Nonnegative slots may have a map.
// crowns[].w holds geometry height + 1 in the low byte and visible
// footprint radius + 1 above it. A buried remnant has zero footprint.
fn editedCrown(root:vec3i)->i32 {
    let flags=u32(view.shadow.w);
    if !GAME_EDITS || (flags&(CROWN_PROBES|LIGHT_STRIP))==0u {return -1;}
    if (flags&LIGHT_STRIP)!=0u {
        let edits=reports[EDIT_ROOT];
        if all(root.xz>=edits.cell.xz+56) && all(root.xz<=edits.ray.xz-56) {return -2;}
    }
    let probes=flags&CROWN_PROBES;
    if probes!=0u {
        let h=u32(root.x)*73u+u32(root.z)*37u;
        for(var i=0u;i<probes;i++){
            let slot=(h+i)&127u;
            let entry=view.crowns[slot];
            if entry.w==0 {break;}
            if all(entry.xyz==root) {return select(i32(slot),-2,(entry.w>>8u)==0);}
        }
    }
    return -1;
}

fn crownDepths(root:vec3i,atlas:u32,offset:u32,delta:u32)->vec4u {
    let slot=editedCrown(root);
    if slot== -2 {return vec4u(0u);}
    if slot>=0 {
        let base=reports[1].steps;
        if base!=0u && all(bitcast<vec3f>(reports[base+1u].cell)==view.shadow.xyz) {
            let relative=editWord(8u*base+LIGHT_CROWNS+u32(slot));
            if relative!=0u {
                let i=8u*base+relative+offset;
                return vec4u(editWord(i),editWord(i+delta),editWord(i+32u),editWord(i+delta+32u));
            }
        }
    }
    let i=atlas+offset;
    return vec4u(plants[i],plants[i+delta],plants[i+32u],plants[i+delta+32u]);
}

fn rootShade(p:vec3i)->f32 {
    // The contact falloff is zero outside [p.y-58,p.y+58]. That interval
    // touches at most two consecutive root layers, with one shared owner.
    // Center the same pair query as traversal on its upper endpoint.
    let top=p+vec3i(0,58,0);
    let index=index3(top>>vec3u(10));
    let slot=tileSlot(index);
    if cacheStands() && slot>=0 && !wooded(top,index,slot) {return 1.;}
    let site=standAt(p.xz);
    let c=standCell(site,top.y>>8u);
    let k=standIndex(site);
    var word=0u;
    if cacheStands() {word=stampAt(c,k,index,slot);}
    else {
        let layers=rootLayers(c,index,slot);
        word=plantCode(layers.x|layers.y,k)|select(0u,128u,plantCode(layers.y,k)!=0u);
    }
    let code=word&127u;
    if code==0u {return 1.;}
    let cell=c-vec3i(0,i32((word>>7u)&1u),0);
    let record=instanceAt(cell,k,site,code,word);
    let root=cell*256+vec3i(record.root.x,rootLift(code),record.root.y);
    let changed=editedCrown(root);
    if changed== -2 {return 1.;}
    let q=p.xz-root.xz;
    let kind=record.kind;
    let bounds=modelBounds(kind);
    // Hanging calcite touches the ceiling at the top of the model.
    let anchor=root.y+select(0,bounds.y-1,kind==20 || kind==21);
    let y=p.y-anchor;
    var span=f32(bounds.x)+1.;
    if changed>=0 {span=max(3.,f32(view.crowns[u32(changed)].w>>8u));}
    let r=length(vec2f(q));
    return 1.-.76*(1.-smoothstep(2.,span,r))*(1.-smoothstep(17.,59.,abs(f32(y))));
}

fn shadowTest(p:vec3i,root:vec3i,h:u32,kind:i32,sun:vec3f,axis:vec3f)->f32 {
    let offset=vec3f(p-root-vec3i(0,112,0));
    let uv=vec2f(dot(offset,axis),dot(offset,cross(axis,sun)))+vec2f(64.,128.);
    if any(uv<vec2f(0.)) || any(uv>=vec2f(127.,255.)) {return 0.;}
    let index=vec2u(uv);
    let orientation=(h>>16u)&7u;
    let base=shadowStart();
    let address=base+(8u*u32(kind)+orientation)*8192u;
    let shift=(index.x&3u)*8u;
    let offsetWord=index.y*32u+(index.x>>2u);
    let shifts=vec4u(shift,(shift+8u)&31u,shift,(shift+8u)&31u);
    let words=crownDepths(root,address,offsetWord,select(0u,1u,shift==24u));
    let depths=(words>>shifts)&vec4u(255u);
    let distance=vec4f(depths)-(dot(offset,sun)+129.);
    let covered=select(vec4f(0.),1.-smoothstep(vec4f(332.),vec4f(441.),distance),
        (depths!=vec4u(0u))&(distance>vec4f(0.)));
    let f=fract(uv);
    let row=mix(covered.xz,covered.yw,f.x);
    return mix(row.x,row.y,f.y);
}
// Traverse shadow sites using the actual strip boundaries. A new
// strip may also change the locations of the transverse cuts.
fn plantShadow(p:vec3i,direction:vec3f)->f32 {
    let sun=select(direction,view.shadow.xyz,GAME_EDITS);
    let axis=normalize(select(vec3f(-sun.z,0.,sun.x),vec3f(1.,0.,0.),dot(sun.xz,sun.xz)<1.e-12));
    let sign=select(vec3i(-1),vec3i(1),sun>=vec3f(0.));
    let inv=1./max(abs(sun),vec3f(.0000001));
    var cursor=p;
    var shade=0.;
    for(var i=0;i<14;i++){
        let index=index3(cursor>>vec3u(10));
        let b=tileSlot(index);
        var low=cursor&vec3i(-256);
        var high=low+255;
        if wooded(cursor,index,b) {
            let site=traceStand(cursor.xz,sign.xz);
            let c=standCell(site,cursor.y>>8u);
            let k=standIndex(site);
            var word=0u;
            if cacheStands() {word=stampAt(c,k,index,b);}
            else {
                let layers=rootLayers(c,index,b);
                word=plantCode(layers.x|layers.y,k)|select(0u,128u,plantCode(layers.y,k)!=0u);
            }
            let code=word&127u;
            if code!=0u {
                let cell=c-vec3i(0,i32((word>>7u)&1u),0);
                let record=instanceAt(cell,k,site,code,word);
                let r=record.root;
                let root=cell*256+vec3i(r.x,rootLift(code),r.y);
                shade=max(shade,shadowTest(p,root,record.orientation,record.kind,sun,axis));
                if shade>=1. {break;}
            }
            low=vec3i(site.lo.x,c.y*256,site.lo.y);
            high=vec3i(site.hi.x,c.y*256+255,site.hi.y);
        } else if EARTH && !cacheStands() {
            let corner=cursor&vec3i(-1024);
            low=max(low,corner+vec3i(55,0,55));
            high=min(high,corner+vec3i(968,1023,968));
        }
        let edge=abs(select(low,high,sign>vec3i(0))-p);
        let next=(vec3f(edge)+.5)*inv;
        let t=min(next.x,min(next.y,next.z));
        if t>448. {break;}
        let delta=select(vec3i(abs(sun)*t+.5),edge+1,next==vec3f(t));
        cursor=p+sign*delta;
    }
    return 1.-.88*shade;
}

// Probe the same root masks used by traversal for soft canopy shadows.
fn canopy(p:vec3i,sun:vec3f)->f32 {
    if HIGHLANDS {return plantShadow(p,sun);}
    var occlusion=0.;
    for(var i=1;i<=6;i++){
        let v=p+vec3i(sun*f32(i*54));
        let c=v>>vec3u(8);
        let k=quadrant(v);
        let code=plantCode(siteMask(c),k);
        if code==0u {continue;}
        let h=siteSeed(c,k);
        let root=rootXZ(h,k,c);
        let down=182+i32((h>>14u)&63u)-(v.y&255);
        let r=length(vec2f((v.xz&vec2i(255))-root));
        let size=clamp(.25*f32(down),0.,43.);
        occlusion=max(occlusion,1.-smoothstep(size-16.,size+16.,r));
    }
    return 1.-.82*occlusion;
}
// The same wind-sheared cloud sheet is sampled by the sky and by
// sunlight incident on a voxel. Positions are in native cells.
fn cloudNoise(q:vec2f)->f32 {
    let cell=vec2i(floor(q));
    let d=fract(q);
    let f=d*d*(3.-2.*d);
    let coord=vec2u(cell)*vec2u(0x9e3779b9u,0x85ebca6bu);
    let next=coord+vec2u(0x9e3779b9u,0x85ebca6bu);
    var h=vec4u(coord.x,next.x,coord.x,next.x)^vec4u(coord.yy,next.yy)^vec4u(view.size.z);
    h=(h^(h>>vec4u(16)))*0x7feb352du;
    h=(h^(h>>vec4u(15)))*0x846ca68bu;
    let a=vec4f(h>>vec4u(8))/16777216.;
    let row=mix(a.xz,a.yw,f.x);
    return mix(row.x,row.y,f.y);
}
const CLOUD_Y=42500.;
const CLOUD_SCALE=vec2f(.000046,.000062);
const CLOUD_OFFSET=vec2f(42.8,-13.9);
fn cloudUV(p:vec3f,dir:vec3f)->vec2f {
    let plane=p.xz+dir.xz*((CLOUD_Y-p.y)/max(.025,dir.y));
    return ((plane-view.drift.xy)*CLOUD_SCALE+CLOUD_OFFSET)*.51;
}
fn airMass()->f32 {
    return 1.-smoothstep(.035,.51,view.sunlight.y);
}
// Thick cover cools the skylight and screens the sun. Independent
// wind and cover still allow a strong swell under clear skies.
fn overcast()->f32 {return smoothstep(.57,.98,view.sunlight.w);}
fn sunlight()->vec3f {
    return mix(vec3f(1.68,1.48,1.20),vec3f(2.10,.71,.31),airMass())*(1.-.78*overcast());
}
// The same phase field drives cloud banks and the rain below them.
// The shear displaces falling water relative to the advecting cloud.
fn rainRate(q:vec2f)->vec2f {
    return mat2x2f(vec2f(.000135,-.000084),vec2f(.000208,.000072))*q;
}
fn rainPhase(q:vec2f)->vec2f {
    return rainRate(q)+vec2f(vec2u(view.size.z,view.size.z>>8u)&vec2u(255u))*.0245436926;
}
fn squall(rgb:vec3f,dir:vec3f,stop:f32,amount:f32)->vec3f {
    let top=CLOUD_Y;
    let entry=max(0.,view.eye.y-top)/max(-dir.y,.000001);
    let exit=select(stop,min(stop,(top-view.eye.y)/max(dir.y,.000001)),dir.y>0.);
    let extent=max(0.,exit-entry);
    let halfPath=.5*extent;
    let shear=view.drift.zw*.014;
    let start=view.eye.xz-view.drift.xy+(top-view.eye.y)*shear;
    let step=dir.xz-dir.y*shear;
    let origin=rainPhase(start+entry*step);
    let delta=rainRate(step*halfPath);
    let centre=origin+delta;
    // Exact integral of (1+cos u)(1+cos v)/4 on the clipped interval.
    let f=vec4f(centre,centre.x+centre.y,centre.x-centre.y);
    let d=vec4f(delta,delta.x+delta.y,delta.x-delta.y);
    let near=abs(d)<vec4f(.01);
    let sinc=select(sin(d)/select(d,vec4f(1.),near),1.-d*d/6.,near);
    let mass=max(0.,.25+dot(cos(f)*sinc,vec4f(.25,.25,.125,.125)));
    let alpha=1.-exp(-.000053*extent*mass*amount);
    let shine=pow(max(0.,dot(dir,view.sunlight.xyz)),6.);
    let light=vec3f(.031,.064,.126)+sunlight()*(.018+.28*shine);
    return mix(rgb,light,alpha);
}
fn cloudLayer(v:vec2f)->f32 {
    let r=mat2x2f(vec2f(1.64,1.23),vec2f(-1.23,1.64));
    return .69*cloudNoise(v)+.31*cloudNoise(r*v+12.8);
}
fn cloudBank(uv:vec2f,elevation:f32)->f32 {
    let cloud=cloudLayer(uv);
    if overcast()<=0. {return cloud;}
    let q=(uv/.51-CLOUD_OFFSET)/CLOUD_SCALE;
    let c=.5+.5*cos(rainPhase(q));
    return cloud+.51*overcast()*c.x*c.y*smoothstep(.11,.38,elevation);
}
const VOLUME_CLOUDS=true;
fn earthSky()->bool {
    return VOLUME_CLOUDS && EARTH && GAME_EDITS && HIGHLANDS && !SPHERICAL;
}
fn coverage()->f32 {
    return max(view.skyControls.x,smoothstep(.36,.88,view.sunlight.w));
}
fn cloudBase()->f32 {return view.skyControls.y*16.-1440.;}
fn cloudTop()->f32 {return view.skyControls.z*16.-1440.;}
fn cloudField(xz:vec2f)->vec2f {
    return ((xz-view.drift.xy)*CLOUD_SCALE+CLOUD_OFFSET)*.51;
}
// A vertical slice through a cloud narrows towards the top. Shadows
// and ocean reflections use the same advected footprint as the volume.
fn cloudFoot(xz:vec2f)->f32 {
    let field=cloudBank(cloudField(xz),.5);
    return field-(.795-.515*coverage());
}
fn staticShadow(p:vec3f,dir:vec3f)->f32 {
    if p.y>=cloudTop() || dir.y<=0. || coverage()<=0. {return 0.;}
    let low=max(cloudBase(),p.y);
    let centre=mix(low,cloudTop(),.37);
    let xz=p.xz+dir.xz*((centre-p.y)/max(.035,dir.y));
    let column=smoothstep(-.056,.162,cloudFoot(xz))*smoothstep(0.,.20,coverage());
    return column*smoothstep(0.,.38,(cloudTop()-low)/(cloudTop()-cloudBase()));
}
fn skyShadow(p:vec3f,dir:vec3f)->f32 {
    let sky=staticShadow(p,dir);
    if WORLD_WEATHER {return weatherShadow(p,dir,sky);}
    return sky;
}
fn cloudPlane(cell:vec3u,f:vec2f)->f32 {
    let ip=cell*vec3u(0x9e3779b9u,0xc2b2ae35u,0x85ebca6bu);
    let x=ip.x+vec4u(0u,0x9e3779b9u,0u,0x9e3779b9u);
    let y=ip.y+vec4u(0u,0u,0xc2b2ae35u,0xc2b2ae35u);
    var h=x^y^vec4u(ip.z^view.size.z);
    h=(h^(h>>vec4u(16)))*0x7feb352du;
    h=(h^(h>>vec4u(15)))*0x846ca68bu;
    let raw=vec4f(h>>vec4u(8))*(1./16777216.);
    let rows=mix(raw.xz,raw.yw,f.x);
    return mix(rows.x,rows.y,f.y);
}
fn vapour(v:vec3f)->f32 {
    let c=vec3u(vec3i(floor(v)));
    let d=fract(v);
    let f=d*d*(3.-2.*d);
    return mix(cloudPlane(c,f.xy),cloudPlane(c+vec3u(0,0,1),f.xy),f.z);
}
fn skyEye()->vec3f {
    return vec3f(view.cell.xyz)+vec3f(view.phase.xyz)/524288.;
}
// Clip the integral to the first visible contact. Both entry and exit
// vary continuously through the deck, including on descending flights.
fn skyRange(eye:vec3f,dir:vec3f)->vec2f {
    var base=cloudBase();
    var roof=cloudTop();
    if WORLD_WEATHER && view.solver[1].w>0. {
        base=min(base,view.solver[2].x*16.-1440.);
        roof=max(roof,view.solver[2].y*16.-1440.);
    }
    if (eye.y<=base && dir.y<=0.) || (eye.y>=roof && dir.y>=0.) {return vec2f(0.);}
    let dy=select(-1.,1.,dir.y>=0.)*max(.000001,abs(dir.y));
    let limits=(vec2f(base,roof)-eye.y)/dy;
    return vec2f(max(0.,min(limits.x,limits.y)),min(480000.,max(limits.x,limits.y)));
}
// Radiance and transmittance are independent of the colour behind them.
fn skyTransport(eye:vec3f,dir:vec3f,first:f32,last:f32)->vec4f {
    if last<=first {return vec4f(0.,0.,0.,1.);}
    let base=cloudBase();
    let roof=cloudTop();
    let sun=view.sunlight.xyz;
    let facing=max(0.,dot(sun,dir));
    let warm=airMass();
    let shade=mix(vec3f(.168,.222,.355),vec3f(.173,.112,.182),warm);
    let light=mix(vec3f(1.07,1.003,.924),vec3f(1.143,.598,.341),warm);
    let skyLight=mix(vec3f(.51,.64,.86),vec3f(.703,.433,.353),warm);
    let storm=overcast();
    let mid=mix(base,roof,.35);
    let spin=mat2x2f(vec2f(.72,.69),vec2f(-.69,.72));
    var through=1.;
    var cloud=vec3f(0.);
    // Anchor the intervals in distance, independent of view elevation.
    // At a grazing angle fixed vertical layers crossed the same bank
    // kilometres apart, producing horizontal stripes. Integrate the two
    // partial boundary intervals as well as the complete interior ones.
    // The mean of Henyey–Greenstein over all directions is one.
    // Scattered skylight has a broad vertical gradient, even inside
    // a spatially uniform wet layer. Keep it separate from the narrow
    // forward lobe of the direct beam through the sunward column.
    let g=.46;
    let phaseDen=1.+g*g-2.*g*clamp(dot(sun,dir),-1.,1.);
    let phase=(1.-g*g)*inverseSqrt(phaseDen)/phaseDen;
    let dome=mix(vec3f(.46,.53,.60),skyLight,.46+.31*dir.y)*(.93+.31*dir.y);
    let shadowStep=sun.xz*vec2f(.126,.17);
    let skyRotation=mat3x3f(vec3f(.8,-.6,0.),vec3f(.36,.48,.8),vec3f(-.48,-.64,.6));
    let origin=27648.;
    let rate=1./15.;
    let ratio=exp2(rate);
    let shell=max(0.,floor(log2(1.+first/origin)/rate)-1.);
    var end=origin*exp2(shell*rate);
    for(var i=0;i<72;i++) {
        let a=max(first,end-origin);
        end*=ratio;
        let b=min(last,end-origin);
        if a>=last {break;}
        if b<=a {continue;}
        let span=b-a;
        let t=.5*(a+b);
        let p=eye+dir*t;
        let h=clamp((p.y-base)/(roof-base),0.,1.);
        let shear=vec2f(.11,-.06)*(p.y-mid);
        let uv=cloudField(p.xz+shear);
        let field=cloudBank(uv,.5);
        let mass=field-(.809-.515*coverage())-.262*h*h;
        let air=weatherSample(p);
        let liquid=max(0.,air.x-(4./255.)*air.z);
        let drops=max(0.,air.y-(1./255.)*air.z);
        // Integrate precipitation on the same clipped interval as the
        // cloud. A storm behind an opaque deck cannot darken it again.
        // For pure rain avoid the much more expensive cloud shape.
        if liquid<=0. && (mass< -.234 || (WORLD_WEATHER && (h<=0. || h>=1. || air.z>=1.))) {
            if drops>0. {
                let alpha=1.-exp(-.00016*span*drops);
                let source=mix(shade,skyLight,.32+.29*pow(facing,6.))*(1.-.64*storm);
                cloud+=through*alpha*source;
                through*=1.-alpha;
                if through<.003 {break;}
            }
            continue;
        }
        let baseNoise=vec3f(spin*uv,h*.58);
        let puff=vapour(baseNoise*3.85);
        let flow=skyRotation*baseNoise*9.7+vec3f(.51,-.37,.62)*puff;
        let folds=vapour(flow);
        let streak=vapour(skyRotation*flow*2.51+.67*vec3f(folds));
        let grain=vapour(baseNoise*57.);
        let detail=folds-.5+.52*(streak-.5)+.265*(grain-.5);
        let footprint=span*.000031;
        let body=mass+.34*(puff-.52)+.185*detail;
        let floorHeight=.025+.115*puff;
        let shape=smoothstep(floorHeight,floorHeight+.082,h)*(1.-smoothstep(.82,1.,h));
        var density=smoothstep(-.032-.065*footprint,.086+.078*footprint,body)
                  *shape*smoothstep(0.,.16,coverage());
        if WORLD_WEATHER {
            // The atmospheric cells carry the large-scale liquid field.
            // Add bounded subcell erosion. Noise cannot create cloud
            // in a dry simulated cell, including in a clear forecast.
            let textureGain=clamp(1.+.63*(puff-.5)+.54*detail,.34,1.65);
            let inside=1.-exp(-9.5*liquid*textureGain/max(.001,air.z));
            density=mix(density,inside,air.z);
        }
        if density<=0. && drops<=0. {continue;}
        // Approximate incident light through a second column towards
        // the sun and resolve small lit edges with a shorter probe.
        let lit=cloudLayer(uv+shadowStep);
        let ahead=vec3f(spin*shadowStep,.142*sun.y);
        let bump=vapour((baseNoise+ahead)*3.85);
        let facingLight=field-lit+.32*(puff-bump);
        let edge=clamp(.53+2.8*facingLight-1.6*body+.19*detail,0.,1.);
        var relief=clamp(.037+.55*edge+.55*h+.32*detail,0.,1.);
        var ambient=vec3f(0.);
        if WORLD_WEATHER && air.z>0. {
            let overhead=weatherSample(p+sun*5160.);
            let shadeAbove=exp(-5.7*overhead.x-1.1*air.y);
            let sunward=clamp(.19+.71*shadeAbove+.24*detail+.19*(puff-bump),0.,1.);
            let fill=dome*(.52+.51*sunward);
            let beam=light*phase*shadeAbove*(.10+.17*sunward);
            ambient=fill+beam;
        }
        let rim=pow(facing,19.)*(1.-smoothstep(.04,.21,body));
        var source=mix(shade,light,relief)+light*.32*rim;
        if WORLD_WEATHER {source=mix(source,ambient,air.z);}
        let clear=exp(-.0000021*t);
        let incoming=mix(skyLight,source,clear)*(1.-.72*storm);
        // Saturate extinction before integrating the clipped interval.
        let alpha=(1.-exp(-.00030*span*density-.00016*span*drops))*(1.-smoothstep(290000.,480000.,t));
        cloud+=through*alpha*incoming;
        through*=1.-alpha;
        if through<.003 {break;}
    }
    return vec4f(cloud,through);
}
// The local host supplies this value for both the dispatch and interpolation.
override SKY_INTERVAL:u32=3u;
const REUSE_SKY=true;
fn skyDimensions()->vec2u {return (view.size.xy-1u)/SKY_INTERVAL+2u;}
fn sharedSky()->bool {
    // Once the last continuation is consumed the local job buffer is
    // dead until the next frame. Paged traversal needs it for depth.
    return REUSE_SKY && DEFER_MATERIALS && MATERIAL_PASS && !PAGED &&
        SPATIAL_SAMPLES==1u && all(view.size.xy>=vec2u(4));
}
@compute @workgroup_size(8,8)
fn prepareSky(@builtin(global_invocation_id) id:vec3u) {
    let size=skyDimensions();
    if !earthSky() || !sharedSky() || (!WORLD_WEATHER && coverage()<=0.) || any(id.xy>=size) {return;}
    let dir=pixelDir(id.xy*SKY_INTERVAL);
    let eye=skyEye();
    let span=skyRange(eye,dir);
    let v=bitcast<vec4u>(skyTransport(eye,dir,span.x,span.y));
    work.jobs[id.x+id.y*size.x]=Work(v.x,v.y,v.z,v.w);
}
fn skySample(i:u32)->vec4f {
    let m=work.jobs[i];
    return bitcast<vec4f>(vec4u(m.a,m.b,m.c,m.pixel));
}
// The independent long-range display has its own terrain bindings.
// Its ray can terminate inside the deck, beyond the local aperture.
fn skyVolume(input:vec3f,dir:vec3f,stop:f32)->vec3f {
    if !earthSky() || (!WORLD_WEATHER && coverage()<=0.) {return input;}
    let eye=skyEye();
    let span=skyRange(eye,dir);
    let v=skyTransport(eye,dir,span.x,min(stop,span.y));
    return input*v.w+v.xyz;
}
fn displaySky(input:vec3f,dir:vec3f,stop:f32,i:u32)->vec3f {
    if !earthSky() || (!WORLD_WEATHER && coverage()<=0.) {return input;}
    let eye=skyEye();
    let span=skyRange(eye,dir);
    let last=min(span.y,stop);
    if last<=span.x {return input;}
    var v:vec4f;
    if sharedSky() && stop>=span.y {
        let pixel=vec2u(i%view.size.x,i/view.size.x);
        let stride=skyDimensions().x;
        let p=pixel/SKY_INTERVAL;
        let k=p.x+p.y*stride;
        let f=vec2f(pixel%SKY_INTERVAL)/f32(SKY_INTERVAL);
        let a=mix(skySample(k),skySample(k+1u),f.x);
        let b=mix(skySample(k+stride),skySample(k+stride+1u),f.x);
        v=mix(a,b,f.y);
    } else {
        // A contact inside the layer needs its own truncated integral.
        // No sky sample behind it may leak out.
        v=skyTransport(eye,dir,span.x,last);
    }
    return input*v.w+v.xyz;
}
fn cloudShade(p:vec3f)->f32 {
    if earthSky() {return 1.-.57*skyShadow(p,view.sunlight.xyz);}
    if view.sunlight.w<=0. {return 1.;}
    let q=cloudUV(p,view.sunlight.xyz);
    let field=cloudBank(q,view.sunlight.y);
    return 1.-.67*smoothstep(.84,1.25,field+.79*view.sunlight.w)*smoothstep(0.,.18,view.sunlight.w);
}
fn daylight(dir:vec3f,origin:vec3f)->vec3f {
    let sun=view.sunlight.xyz;
    let g=clamp(dot(dir,sun),0.,1.);
    let warm=airMass();
    let gold=vec3f(1.,.54,.24);
    let low=mix(vec3f(.70,.81,.95),vec3f(.86,.48,.32),warm);
    let zenith=mix(vec3f(.019,.127,.41),vec3f(.019,.039,.134),warm);
    var blue=mix(low,zenith,1.-exp(-4.3*max(0.,dir.y)));
    if SPHERICAL {
        // The brightest part of the sky follows the atmospheric limb,
        // below the local horizontal when flying at stratospheric height.
        let height=max(0.,(origin.y+1440.)*.0625);
        let down=min(0.,dir.y);
        let drop=(6371000.+height)*down*down/(1.+sqrt(max(0.,1.-down*down)));
        let grazing=exp(-max(0.,height-drop)/8500.);
        let vertical=1.-exp(-4.3*max(0.,dir.y));
        let upper=mix(vec3f(.006,.024,.077),zenith,exp(-height/12700.));
        let limb=mix(vec3f(.48,.659,.847),vec3f(.823,.395,.264),warm);
        let clear=1.-exp(-4.2*grazing);
        blue=mix(upper,limb,clear*(1.-vertical));
    }
    let tint=mix(vec3f(1.,.89,.70),gold,warm);
    var sky=blue+tint*(.16*pow(g,7.)+.27*pow(g,65.));
    var open=1.;
    if !earthSky() && dir.y>.026 && view.sunlight.w>0. && (!PAGED || origin.y<CLOUD_Y) {
        // Approximate depth by projecting the lit shoulder of a bank
        // above its shaded base. The two surfaces share a wind field.
        let v=cloudUV(origin,dir);
        let rot=mat2x2f(vec2f(.72,.69),vec2f(-.69,.72));
        let base=cloudBank(v,dir.y);
        let body=cloudNoise(rot*v*4.3);
        let shoulder=v+dir.xz*vec2f(.112,.149)*(.52+.48*body)/max(.32,dir.y);
        let top=cloudLayer(shoulder);
        let detail=.52*body+.29*cloudNoise(v*9.6)+.14*cloudNoise(rot*v*21.)+.05*cloudNoise(v*48.);
        let field=.66*base+.34*detail+.86*view.sunlight.w;
        let edge=.63*top+.19*cloudNoise(rot*shoulder*4.7)+.18*detail+.86*view.sunlight.w;
        let alpha=smoothstep(.928,1.079,field);
        let upper=smoothstep(.958,1.13,edge)*(1.-alpha);
        let extent=smoothstep(.026,.203,dir.y)*smoothstep(0.,.18,view.sunlight.w);
        let light=cloudLayer(v+.17*sun.xz);
        let rim=clamp(.39+3.8*(base-light)+.95*(body-detail)-1.96*(field-1.),0.,1.);
        let shade=mix(vec3f(.237,.327,.50),vec3f(.186,.116,.209),warm);
        let lit=mix(vec3f(1.32,1.227,1.076),vec3f(1.54,.656,.314),warm);
        let cloud=mix(shade,lit,rim)*(1.-.80*overcast());
        let fringe=mix(shade,lit,.72+.24*detail+.29*pow(g,25.));
        sky+=extent*(alpha*(cloud-sky)+upper*(fringe-sky));
        open=1.-.97*extent*(alpha+upper);
    }
    let storm=overcast();
    let cloudBase=vec3f(.092,.125,.173);
    let haze=mix(vec3f(.32,.417,.518),cloudBase,smoothstep(0.,.34,dir.y));
    sky=mix(sky,haze+.24*sky,storm);
    open*=1.-.95*storm;
    // For a view down through the atmosphere, the far radiance comes
    // from the ocean. A sky-colored lower hemisphere made a bright ring.
    if !SPHERICAL && dir.y<0. && origin.y> -1440. {
        let distant=mix(vec3f(.036,.145,.241),vec3f(.123,.077,.132),warm);
        sky=mix(sky,distant,1.-exp(9.*dir.y));
    }
    return sky+open*tint*((.52+.33*warm)*pow(g,720.)+1.32*pow(g,16900.)+4.*smoothstep(.999975,.99999,g));
}
// Integrate a parabolic altitude profile times a nonnegative
// wind-advected density. Each horizontal mode is evaluated exactly
// along the clipped ray. No sampling step or viewport grid.
fn valleyMist(rgb:vec3f,dir:vec3f,range:f32,strength:f32)->vec3f {
    let storm=overcast();
    let base=mix(-1510.,-1640.,storm);
    let span=mix(3450.,6090.,storm);
    let h=(view.eye.y-base)/span;
    let rise=dir.y/span;
    var a=0.;
    var b=range;
    if abs(dir.y)>.000001 {
        let lo=-h/rise;
        let hi=(1.-h)/rise;
        a=max(a,min(lo,hi));
        b=min(b,max(lo,hi));
    }
    if b<=a {return rgb;}
    let mid=.5*(a+b);
    let halfSpan=.5*(b-a);
    let alt=clamp(h+rise*mid,0.,1.);
    let d=rise*halfSpan;
    let w=alt*(1.-alt);
    let m=w-d*d/3.;
    if m<=0. {return rgb;}

    // Expand (1+.73 cos u)(1+.81 cos v). Normalized zeroth,
    // first and second moments on [-1,1] are finite at grazing angles.
    let wave=mat2x2f(vec2f(.000202,.000349),vec2f(-.000077,.000456));
    let phase=wave*(view.eye.xz+mid*dir.xz-.34*view.drift.xy)+vec2f(1.82,4.13)+
        vec2f(vec2u(view.size.z,view.size.z>>8u)&vec2u(255u))*.0245436926;
    let delta=wave*(dir.xz*halfSpan);
    let phi=vec4f(phase,phase.x+phase.y,phase.x-phase.y);
    let z=vec4f(delta,delta.x+delta.y,delta.x-delta.y);
    let small=abs(z)<vec4f(.24);
    let inv=1./select(z,vec4f(1.),small);
    let z2=z*z;
    let j0=select(sin(z)*inv,1.-z2*(1./6.-z2/120.),small);
    let j1=select((j0-cos(z))*inv,z*(1./3.-z2*(1./30.-z2/840.)),small);
    let j2=select(j0-2.*j1*inv,1./3.-z2*(.1-z2/168.),small);
    let terms=(w*j0-d*d*j2)*cos(phi)-d*(1.-2.*alt)*j1*sin(phi);
    let mass=max(0.,m+dot(terms,vec4f(.73,.81,.29565,.29565)));
    let path=6.*(b-a)*mass;
    let opacity=1.-exp(-strength*path*.000021);
    let shine=max(dot(dir,view.sunlight.xyz),0.);
    let color=mix(vec3f(.318,.438,.596)+sunlight()*(.09+.51*pow(shine,6.)),vec3f(.243,.329,.438),storm);
    return mix(rgb,color,opacity);
}

// Integrate a density that falls with altitude. The farthest atmospheric
// path meets the background sky continuously, including over open sea.
// Integrated column length above sea level, with density clamped
// below the datum. The series avoids cancellation on horizontal rays.
fn columnLength(a:f32,b:f32,h:f32)->f32 {
    let lo=min(a,b);let hi=max(a,b);
    if hi<=0. {return 1.;}
    let below=max(0.,-lo)/max(.00001,hi-lo);
    let x=(hi-max(lo,0.))/h;
    var factor=1.-x*.5+x*x/6.;
    if x>.002 {factor=(1.-exp(-x))/x;}
    return mix(exp(-max(lo,0.)/h)*factor,1.,below);
}
// Integrate the two exponential density profiles along a straight
// chord. Squared radius at u equals the interpolated squared radii
// minus u*(1-u)*length^2. Factor out sea level to avoid cancellation.
// The finite quadrature affects only light transport, never occupancy.
fn opticalColumns(a:f32,b:f32,length:f32)->vec2f {
    if !SPHERICAL {
        return vec2f(columnLength(a,b,8500.),columnLength(a,b,1300.));
    }
    let radius=6371000.;
    var previous=a;
    var sum=vec2f(0.);
    for(var i=1;i<=8;i++) {
        let u=f32(i)*.125;
        let excess=mix(a*(2.*radius+a),b*(2.*radius+b),u)-u*(1.-u)*length*length;
        let height=excess/(sqrt(radius*radius+excess)+radius);
        sum+=vec2f(columnLength(previous,height,8500.),columnLength(previous,height,1300.));
        previous=height;
    }
    return sum*.125;
}

fn atmosphere(rgb:vec3f,sky:vec3f,p:vec3i,t:f32)->vec3f {
    var local=vec2f(0.);
    if EARTH {local=weather(p);}
    return atmosphereAt(rgb,sky,p,t,local);
}
fn atmosphereAt(rgb:vec3f,sky:vec3f,p:vec3i,t:f32,local:vec2f)->vec3f {
    let altitude=max(0.,(view.eye.y+f32(p.y)+2880.)*.5);
    var haze=.0000056*(1.+4.6*overcast())*exp(-altitude*.000054);
    if EARTH {
        // The game uses optical columns below. Only the local
        // single-grid preview uses this two-endpoint haze estimate.
        if !GAME_EDITS {
            let humid=.5*(weather(view.cell.xyz).y+local.y);
            haze*=.58+1.12*smoothstep(.30,.88,humid);
        }
    }
    let warm=airMass();
    var scatter=mix(mix(vec3f(.091,.215,.43),vec3f(.245,.139,.223),warm),vec3f(.184,.24,.308),overcast());
    if EARTH {
        // Overhead skylight on short paths is much dimmer than the bright
        // horizon. Suspended dust warms the light over hot dry terrain.
        let dust=smoothstep(.54,.93,local.x)*(1.-smoothstep(.11,.46,local.y));
        let humid=smoothstep(.60,.87,local.y)*smoothstep(.53,.83,local.x);
        let humidAir=mix(vec3f(.071,.141,.218),vec3f(.176,.216,.238),humid);
        let day=mix(humidAir,vec3f(.264,.193,.117),dust);
        scatter=mix(day,scatter,max(warm,overcast()));
        if GAME_EDITS {
            let a=(view.eye.y+1440.)*.0625;
            let b=(f32(p.y)+1440.)*.0625;
            let columns=opticalColumns(a,b,t*.0625);
            let molecular=vec3f(.000011,.000019,.000032)*columns.x;
            let aerosol=(.000024+.000038*local.y)*(1.+4.6*overcast())*columns.y;
            // As the column grows, use regional airlight instead of
            // projecting the local biome into distant haze.
            scatter=mix(scatter,mix(vec3f(.148,.234,.345),vec3f(.24,.17,.15),warm),smoothstep(140000.,820000.,t));
            let through=exp(-t*.0625*(molecular+aerosol));
            return mix(scatter,rgb,through);
        }
    }
    let air=mix(scatter,sky,smoothstep(select(9000.,24500.,EARTH),92000.,t));
    let u=clamp(t/96000.,0.,1.);
    let through=exp(-t*haze)*(1.-u*u)*(1.-u*u);
    return mix(air,rgb,through);
}

// Derivatives of the cubic interpolant through the same eight native
// noise controls. These affect incident light and pigment only. The
// first-hit test still evaluates the exact integer simplex at every scale.
fn pigment(p:vec3i,k:u32,a:i32)->vec4f {
    let n=1i<<k;
    let base=(p>>vec3u(k));
    let prime=vec3u(0x9e3779b9u,0x85ebca6bu,0xc2b2ae35u);
    let l=vec3u(base)*prime+vec3u(0x7f4a7c15u,0x38123da7u,0xb2f4ba3bu);
    let h=l+prime;
    let pairs=vec4u(l.x,h.x,l.x,h.x)^vec4u(l.y,l.y,h.y,h.y)^vec4u(view.size.z^(k*0x27d4eb2du));
    let low=pairs^vec4u(l.z);
    let high=pairs^vec4u(h.z);
    let x=vec4f(detailValue(((low^(low>>vec4u(15)))*0x846ca68bu)>>vec4u(26),a));
    let y=vec4f(detailValue(((high^(high>>vec4u(15)))*0x846ca68bu)>>vec4u(26),a));
    let t=vec3f(p&vec3i(n-1))/f32(n);
    let u=t*t*(3.-2.*t);
    let du=6.*t*(1.-t);
    let s=mix(x,y,u.z);
    let dx=mix(s.y-s.x,s.w-s.z,u.y);
    let dy=mix(s.z-s.x,s.w-s.y,u.x);
    let b=mix(vec4f(x.xz,y.xz),vec4f(x.yw,y.yw),u.x);
    let c=mix(b.xz,b.yw,u.y);
    return vec4f(du*vec3f(dx,dy,c.y-c.x),mix(c.x,c.y,u.z)*f32(n));
}
// Incident-light slope of the actual 16 m control field. Interpolate
// each directed difference from its interval centre, so the slope
// agrees at shared faces. Read four more knots along each axis.
// Horizontal and vertical neighbors use the same packed coordinates.
fn slopePlane(i:i32,r:i32,s:i32)->vec4f {
    return vec4f(vec4i(packedDensity(0,i),packedDensity(0,i+r),
                        packedDensity(0,i+s),packedDensity(0,i+r+s)));
}
fn slopeAxis(key:i32,base:i32,cell:i32,stride:i32,tile:i32,
             plane:vec2i,f:vec3f,left:vec4f,right:vec4f)->f32 {
    let weights=vec4f(1.-f.y,f.y,1.-f.y,f.y)*vec4f(1.-f.z,1.-f.z,f.z,f.z);
    let forward=f.x>=.5;
    let extra=select(-1,2,forward);
    let a=dot(weights,left);
    let b=dot(weights,right);
    var adjacent=base+extra*stride;
    if cell+extra<0 || cell+extra>4 {
        let direction=select(-1,1,forward);
        let neighbor=tileSlot(key+direction*tile);
        // Uniform bricks have no array. Use the one-sided derivative
        // on the mixed side instead of reading a nonexistent slot.
        if neighbor<0 {return b-a;}
        let slotJump=(neighbor-tileSlot(key))*2*strideWords();
        adjacent+=slotJump-4*direction*stride;
    }
    let c=dot(weights,slopePlane(adjacent,plane.x,plane.y));
    return mix(b-a,select(a-c,c-b,forward),abs(f.x-.5));
}
fn surfaceSlope(p:vec3i,prior:vec3f)->vec3f {
    let key=index3(p>>vec3u(10));
    let slot=tileSlot(key);
    if slot<0 {return prior;}
    let f=vec3f(p&vec3i(255))/256.;
    let c=(p>>vec3u(8))&vec3i(3);
    let base=2*(slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot)+dot(c,vec3i(1,25,5));
    let a=slopePlane(base,1,5);
    let b=slopePlane(base+25,1,5);
    return vec3f(
        slopeAxis(key,base,c.x,1,1,vec2i(25,5),f,vec4f(a.x,b.x,a.z,b.z),vec4f(a.y,b.y,a.w,b.w)),
        slopeAxis(key,base,c.y,25,50625,vec2i(5,1),f.yzx,a.xzyw,b.xzyw),
        slopeAxis(key,base,c.z,5,225,vec2i(1,25),f.zxy,vec4f(a.xy,b.xy),vec4f(a.zw,b.zw)));
}
// The native and distant hit paths share one complete material law.
// Supply regional fields explicitly so a distant hit never reads a
// resident-grid sample at the wrong coordinates. Weights correspond to
// 1, 4, 8 and 16 m texture bands and the four vertical bedding scales.
// Native voxels use all bands at unit strength.
fn rockAlbedo(p:vec3i,face:vec3f,broad:vec3f,normal:vec3f,rockGrad:vec3f,
              vein:f32,fineSoil:f32,h:f32,skyView:f32,regional:vec2f,geology:vec4f,
              weights:vec4f,bedWeights:vec4f)->vec4f {
    let y=f32(p.y)/16.;
    let slope=.35*normal.y+.65*broad.y;
    let climate=f32(scalar(p+vec3i(-315,120,480),11u,64))/131072.;
    let soil=smoothstep(-1.05,1.12,.57*vein+.08*h+.95*climate);
    let rock=mix(vec3f(.129,.122,.113),vec3f(.34,.29,.258),soil);
    let meadow=mix(vec3f(.018,.073,.041),vec3f(.245,.255,.074),soil);
    let green=smoothstep(.45,.82,slope+.032*vein+.07*climate)*(1.-smoothstep(125.,305.,y-61.*climate));
    let drift=y+99.*slope-18.*vein+7.*h-42.*climate;
    let snow=smoothstep(340.,380.,drift)*smoothstep(.12,.51,slope);
    var base=mix(mix(rock,meadow,green),vec3f(.78,.865,.96),snow)*(.87+.23*h);
    if ALPINE && !WILD {
        // Use local shelter and two independent wind-scoured bands. All samples
        // are tied to the hit cell, including on the underside of an arch.
        let pocket=f32(scalar(p+vec3i(317,-93,748),9u,64))/32768.;
        let fleck=f32(scalar(p+vec3i(-38,51,9),6u,64))/4096.*weights.y;
        let exposure=dot(broad,vec3f(.72,0.,-.43));
        let cover=.65*broad.y+.35*normal.y+.14*pocket+.09*fleck-.13*exposure;
        let line=y+106.*cover-39.*vein+11.*h-64.*climate;
        let frost=smoothstep(274.,394.,line)*smoothstep(.03,.47,cover+.001*(y-320.));
        let grass=smoothstep(.38,.77,cover)*(1.-smoothstep(94.,275.,line-75.*cover));
        let granite=mix(vec3f(.07,.079,.10),vec3f(.39,.306,.228),soil);
        let heath=mix(vec3f(.013,.051,.038),vec3f(.30,.25,.055),soil);
        base=mix(mix(granite,heath,grass),vec3f(.84,.92,1.),frost)*(.87+.22*h+.08*fleck);
    }
    if WILD {
        let rain=rainfallAt(p,regional.y);
        var arid=1.-smoothstep(-.42,.02,rain+.03*vein);
        if HIGHLANDS {arid=1.-smoothstep(-.35,-.025,rain+.018*vein);}
        let cold=coldAir(p,regional.x);
        let facing=dot(broad,vec3f(.65,0.,-.72));
        var bank=.73*broad.y+.27*normal.y+.08*climate-.09*facing;
        if HIGHLANDS {
            // Small exposed ledges break up the green on steep walls.
            bank=mix(bank,normalize(-rockGrad+vec3f(0.,.01,0.)).y,.28)+.067*vein;
        }
        let mottle=.9*vein+.6*climate+.35*h;
        // Irregular depositional bands tilt with the long waves.
        let beds=y+.04*f32(p.x)/16.+11.*climate+2.*vein;
        let lens=f32(scalar(vec3i(p.x>>2u,i32(beds*75.),p.z>>2u),9u,64))/32768.*bedWeights.y;
        let seam=smoothstep(-.67,.72,lens+.19*bedWeights.x*sin(beds*1.46)+.21*vein);
        var sediment=vec3f(0.);
        var sandstone=mix(vec3f(.236,.055,.025),vec3f(.83,.418,.148),seam);
        if HIGHLANDS {
            // Beds are stretched 3D fields. The second field makes
            // mineral seams end inside the cliff instead of repeating
            // at a fixed spacing across every slope.
            let fold=f32(scalar(p+vec3i(851,211,-736),13u,64))/524288.;
            let strataP=vec3i(p.x>>2u,i32(36.*(beds-37.*fold)),p.z>>2u);
            let clay=f32(scalar(strataP,9u,64))/32768.*bedWeights.z;
            let quartz=f32(scalar(strataP*vec3i(1,3,1),8u,64))/16384.*bedWeights.w;
            let ferric=smoothstep(-.36,.58,.72*clay+.56*lens+.2*vein);
            let strata=mix(vec3f(.221,.045,.024),vec3f(.74,.304,.107),.63*ferric+.37*seam);
            let cream=smoothstep(.38,.73,quartz+.26*clay+.29*fold+.06*vein);
            sediment=vec3f(ferric,cream,quartz);
            sandstone=mix(strata,vec3f(.81,.583,.341),.48*cream);
        }
        let basalt=mix(vec3f(.060,.066,.089),vec3f(.322,.294,.249),.68*soil+.32*seam);
        let moss=f32(scalar(p+vec3i(-19,47,84),6u,64))/4096.*weights.y;
        let forest=mix(vec3f(.012,.057,.033),vec3f(.216,.343,.075),smoothstep(.03,1.,soil+.19*moss));
        var field=mix(forest,vec3f(.504,.30,.072),smoothstep(-.06,.73,climate+.24*mottle-.66*rain+.12*moss));
        var sand=mix(vec3f(.86,.54,.246),vec3f(.42,.128,.048),soil);
        // Regional lithology is independent of soil moisture. Cold, dry
        // steppes can share the same bedrock as the wooded slopes below.
        var redBeds=arid;
        var treeline=y+98.*cold-44.*climate;
        if EARTH {
            let rock=f32(scalar((p>>vec3u(2))+vec3i(9371,8027,4113),14u,64))/1048576.;
            redBeds=smoothstep(.19,.62,rock+.065*vein+.05*climate
                +.26*smoothstep(.15,.48,-rain));
            // Resistant crystalline cores break up the red sedimentary
            // succession at high elevation. Keep some tilted strata.
            redBeds*=1.-.78*smoothstep(785.,1620.,y+143.*climate+79.*vein);
            let heatIndex=regional.x;
            let water=smoothstep(-.31,.28,rain+.095*moss+.04*vein-.08*facing);
            let canopy=smoothstep(.02,.38,rain+.15*moss+.09*vein+.12*climate);
            // Thermal and moisture gradients overlap. The same climate
            // lattice controls the actual crowns and the exposed understory.
            let temp=heatIndex-.0004*max(0.,y+70.)-.043*facing;
            let warm=smoothstep(.47,.78,temp);
            let polar=1.-smoothstep(.04,.25,temp+.045*vein);
            let grasses=mix(vec3f(.36,.276,.144),vec3f(.55,.318,.064),warm);
            let pasture=mix(vec3f(.122,.242,.067),vec3f(.166,.245,.038),warm);
            let sod=mix(grasses,pasture,water);
            let bog=mix(vec3f(.029,.077,.046),vec3f(.048,.125,.027),heatIndex);
            field=mix(sod,bog,canopy)*(.83+.33*soil+.12*vein+.07*h);
            sand=mix(vec3f(.40,.309,.189),vec3f(.61,.399,.208),redBeds)*(.70+.41*soil+.11*moss);
            let fen=mix(vec3f(.179,.079,.028),vec3f(.206,.206,.067),smoothstep(-.26,.29,mottle+.42*vein+.12*moss));
            let heath=mix(vec3f(.32,.26,.17),fen,water);
            // Match the grove field that gates actual tree sites. The
            // dark understorey connects crown shadows within each stand.
            let nursery=earthStand(p);
            let stand=f32(25*nursery.x+65*nursery.y)/3276800.;
            let wood=smoothstep(-.08,.28,stand+.94*rain)*smoothstep(.09,.24,temp);
            field=mix(field,bog,.84*wood);
            // Shaded litter under stands and hydrated soils have lower
            // albedo. Dry grass retains its bright straw-coloured tips.
            field*=mix(vec3f(.92,.84,.73),vec3f(.57,.61,.51),max(wood,.84*water));
            field=mix(field,heath,polar*.88);
            field=mix(field,vec3f(.019,.089,.028)*(.83+.58*soil),warm*canopy);
            sand=mix(sand,vec3f(.68,.396,.171)*(.80+.26*soil+.15*vein),warm);
            arid=(1.-smoothstep(-.40,-.16,rain+.055*vein+.08*moss))*(.38+.62*smoothstep(.23,.58,heatIndex));
            sand=mix(sand,vec3f(.72,.385,.126)*(.91+.15*soil+.055*moss),smoothstep(.50,.81,heatIndex));
            let marsh=(1.-smoothstep(-89.,-72.,y+6.*vein+1.9*moss))*smoothstep(.02,.31,rain)*smoothstep(.58,.88,bank);
            field=mix(field,mix(vec3f(.221,.24,.043),vec3f(.028,.088,.027),warm),marsh);
            treeline=.34*y+55.*facing-51.*vein-303.*heatIndex-70.*rain;
        }
        let shrub=smoothstep(.36,.74,bank+.065*mottle)*(1.-smoothstep(166.,290.,y+98.*cold-44.*climate));
        let ground=mix(mix(basalt,sandstone,arid),mix(field,sand,arid),shrub);
        var high=y+102.*bank-33.*mottle-44.*climate+114.*cold-185.*arid;
        if EARTH {
            // Rain and lee exposure lower the equilibrium snowline. Warm
            // ranges can retain bare ridges far above the tree line.
            high=snowBalance(y,regional.x,rain,cold,arid)+78.*bank-87.*mottle;
        }
        var ice=smoothstep(315.,401.,high)*smoothstep(.08,.49,bank+.001*(y-290.));
        if HIGHLANDS {
            let drift=high-19.*moss+14.*facing;
            ice=smoothstep(300.,379.,drift)*smoothstep(.10,.53,bank+.0008*(y-310.)+.076*moss);
        }
        let shore=(1.-smoothstep(-87.,-81.,y+3.*mottle))*smoothstep(.48,.82,bank);
        var meadow=ground;
        var frost=vec3f(.78,.89,.99);
        if HIGHLANDS {
            let grain=scalar(p+vec3i(48,119,-75),4u,64);
            let rough=f32(grain)/1024.*weights.x;
            let heather=smoothstep(.18,.65,.42*moss+.46*climate+.13*rough+.16*vein);
            var turf=smoothstep(.47,.81,bank+.12*moss+.044*mottle+.07*rough)*(1.-smoothstep(166.,290.,y+98.*cold-44.*climate));
            if EARTH {turf=smoothstep(.46,.78,bank+.12*moss+.044*mottle+.07*rough)*(1.-smoothstep(194.,355.,treeline));}
            var grass=field*(.80+.33*h+.23*rough);
            if turf>0. && arid<1. && skyView>.08 {
                // Reuse the finest relief bands at this actual hit.
                // Vertical faces expose roots among the upper blades.
                let blade=fineSoil+.45*rough+.14*vein;
                let ripe=smoothstep(.14,.54,blade+.22*climate-.28*rain+.12*moss)*select(1.,.28,EARTH);
                let lush=smoothstep(-.28,.27,blade+.18*moss+.06*h);
                let shoot=mix(field*vec3f(.46,.61,.70),field*vec3f(1.52,1.37,.99),lush);
                let straw=mix(shoot,vec3f(.53,.378,.105),.67*ripe);
                let dirt=vec3f(.134,.071,.033)*(.86+.34*soil);
                let roots=(1.-smoothstep(-.38,-.05,blade+.13*moss))*(1.-.46*face.y);
                grass=mix(grass,mix(straw,dirt,.62*roots)*(.91+.18*h),.64);
            }
            let brush=mix(grass,vec3f(.37,.127,.109)*(.34+.65*h),heather*select(.65,.18,EARTH));
            let cleavage=f32(scalar(p+vec3i(327,-415,138),8u,64))/16384.*weights.w;
            let exposure=smoothstep(.036,.89,.60*soil+.13*seam+.15*moss+.09*rough+.29*cleavage);
            let schist=smoothstep(.32,.72,seam+.11*rough+.091*moss);
            let granite=mix(vec3f(.041,.052,.071),vec3f(.42,.401,.36),.93*exposure+.07*schist);
            let chalk=smoothstep(.22,.8,.52*climate+.31*rain+.34*vein+.29*cleavage);
            let limestone=mix(granite,vec3f(.461,.434,.354),chalk*.65);
            var stone=mix(limestone,sandstone,redBeds);
            if EARTH {
                // Hard sandstone beds emerge in dry scarp faces. The
                // broader lenses control iron enrichment and pale ledges.
                let desert=smoothstep(.16,.43,-rain)*(1.-smoothstep(630.,1540.,y));
                let iron=smoothstep(-.16,.53,sediment.x+.19*vein-.29*climate);
                let redRock=mix(vec3f(.175,.043,.024),vec3f(.56,.19,.086),iron);
                let sunbleached=mix(redRock,vec3f(.736,.486,.281),sediment.y*.80);
                let scarp=1.-smoothstep(.49,.84,bank+.075*moss);
                stone=mix(stone,sunbleached,desert*scarp*(.27+.59*redBeds));
                // Warm rain sustains ferns in fissures on slopes too
                // steep for a tree. The lee side stays pale and exposed.
                let wetClimate=regional;
                let forest=smoothstep(.53,.82,wetClimate.x)*smoothstep(-.03,.32,rain+.23*(wetClimate.y-.5))
                    *(1.-smoothstep(385.,830.,y));
                if forest>0. {
                    // Tilt the joints slightly with the rock. Runoff
                    // follows continuous seams down successive beds.
                    let joint=vec3i(p.x+(p.y>>4u),p.y>>3u,p.z-(p.y>>5u));
                    let seam=f32(scalar(joint+vec3i(3091,617,193),9u,64))/32768.;
                    let drip=f32(scalar(joint+vec3i(19,787,153),7u,64))/8192.*weights.z;
                    let stain=abs(seam+.27*drip+.17*vein);
                    let run=1.-smoothstep(.06,.49,stain);
                    let calcite=mix(vec3f(.086,.082,.075),vec3f(.51,.475,.368),
                        smoothstep(-.24,.48,.42*drip+.48*climate+.39*soil+.23*vein-.42*run));
                    let slope=bank+.15*moss+.13*vein+.16*rough+.28*run;
                    let patches=smoothstep(.13,.55,slope-.16*abs(facing)+.21*seam);
                    let wetWall=mix(vec3f(.011,.043,.018),vec3f(.093,.165,.041),.65*soil+.35*run);
                    stone=mix(stone,mix(calcite,wetWall,patches),forest*.96);
                }
            }
            // Dissolved iron follows tilted sediment beds. In sheltered
            // rock a second, vertical field stains the exposed layers.
            let shade=1.-skyView;
            let gneiss=mix(vec3f(.044,.056,.079),vec3f(.355,.305,.261),.71*sediment.x+.29*schist);
            let bedding=mix(gneiss,vec3f(.62,.507,.324),.7*sediment.y);
            stone=mix(stone,bedding,(.16+.52*shade)*(1.-redBeds));
            if shade>0. {
                let seep=vec3i(p.x+3*i32(9.*climate),p.y>>4u,p.z-2*i32(13.*climate));
                let flow=f32(scalar(seep,6u,64))/4096.*weights.y;
                let wet=smoothstep(.15,.61,flow+.25*rain+.19*cleavage);
                let seam=1.-smoothstep(.026,.156,abs(sediment.z+.63*lens+.17*vein));
                let calcite=seam*smoothstep(-.04,.53,cleavage+.33*rain);
                let oxide=mix(vec3f(.19,.063,.019),vec3f(.57,.252,.081),sediment.x);
                stone=mix(stone,oxide,shade*wet*(.32+.19*rough));
                // Thin bands of flowstone track fractures in the bedrock.
                let ribbon=abs(.51*flow+.22*moss+.14*rough+.24*fineSoil);
                let stream=1.-smoothstep(.014,.12,ribbon);
                let honey=vec3f(.72,.641,.51);
                let crust=smoothstep(.15,.44,wet+.28*rain+.37*cleavage);
                let film=max(.58*calcite,.35*stream*crust);
                stone=mix(stone,honey,shade*film);
            }
            if EARTH {
                // Deep red sand grades through ochre to cool buff across
                // the alluvial fans. Retain rock ribs in the dry beds.
                let bars=smoothstep(-.34,.57,.55*vein+.61*climate+.27*cleavage+.11*rough);
                let ochre=mix(vec3f(.445,.166,.058),vec3f(.856,.62,.335),bars);
                sand=mix(sand,ochre,.56*arid);
                // Mobile sand buries soil patches and fine vegetation.
                // Use the same prevailing wind as the volume controls.
                let mobile=smoothstep(.62,.89,regional.x)
                    *(1.-smoothstep(.07,.25,regional.y))*(1.-smoothstep(45.,230.,y));
                let wind=select(vec2f(.8,.6),vec2f(-.6,.8),(view.size.z&1u)!=0u);
                let lee=smoothstep(-.24,.35,dot(broad.xz,wind)+.036*vein);
                let ocher=mix(vec3f(.458,.129,.033),vec3f(.857,.352,.095),.72*lee+.28*bars);
                sand=mix(sand,ocher*(.88+.13*soil+.047*moss),mobile);
                arid=max(arid,mobile);
                turf*=1.-.58*arid*(1.-smoothstep(.55,.91,bank+.12*moss));
                turf=mix(turf,smoothstep(.19,.54,.72*broad.y+.28*bank),mobile);
            }
            let lichen=mix(stone,vec3f(.028,.097,.042),.36*turf*skyView);
            meadow=mix(lichen,mix(brush,sand,arid),turf*smoothstep(.08,.76,skyView));
            ice*=skyView;
            if EARTH {
                let local=regional;
                // At this climatic elevation both the turf and talus
                // weights are exactly zero, independent of the camera.
                if treeline<840. {
                    // Dark humus and litter accumulate under humid woodland.
                    let woodland=smoothstep(.04,.32,rain+.14*vein+.11*climate);
                    meadow=mix(meadow,vec3f(.026,.049,.016)*(.79+.29*soil),woodland*turf*.57);
                    // Short ground cover and flowering understory. The flowering
                    // field follows the same stand breaks as the root sampler.
                    // It is evaluated at every hit, with no distance switch.
                    let season=local.x-.0004*max(0.,y+64.);
                    // Ground shoots sample their entire column at
                    // fixed Y. Match the same two fields on exposed soil.
                    let col=vec3i(p.x,0,p.z);
                    let floretNoise=f32(scalar(col+vec3i(853,198,738),9u,64))/32768.;
                    let stand=f32(scalar(col+vec3i(711,1179,5513),11u,64))/131072.;
                    let cover=turf*skyView*smoothstep(-88.,-78.,y)*(1.-.87*arid);
                    let ribbons=vein*.33+floretNoise*.47+stand*.25+.16*moss+.10*fineSoil;
                    let rusty=mix(vec3f(.26,.024,.019),vec3f(.57,.136,.018),smoothstep(-.14,.38,ribbons+.17*facing));
                    let sedge=mix(vec3f(.39,.232,.046),vec3f(.071,.104,.027),smoothstep(-.32,.28,floretNoise+.76*rain));
                    // Saturated soils favour sedge. Berry shrubs turn red
                    // on drained shoulders, with gravel on exposed ridges.
                    let bog=smoothstep(-.22,.40,rain-.37*stand+.21*vein);
                    let heathland=mix(sedge,vec3f(.060,.102,.041),.72*bog);
                    let berry=mix(heathland,rusty,smoothstep(-.18,.28,ribbons+.32*facing-.24*bog+.11));
                    let gravel=smoothstep(.12,.53,stand+.23*cleavage+.13*moss-.19*rain);
                    let autumn=(1.-smoothstep(.09,.23,season+.048*vein))*smoothstep(-.42,-.12,rain);
                    meadow=mix(meadow,mix(berry,stone,.84*gravel)*(.82+.28*soil+.16*rough),.92*autumn*cover);
                    // Native flower heads provide petal color. Keep
                    // the sparse soil between stalks in its own palette.
                    // Broken alpine turf, pale scree fans and salt marsh
                    // occupy the transition between tree line and bare stone.
                    let alpine=smoothstep(245.,460.,treeline)*(1.-smoothstep(490.,840.,treeline));
                    let talus=smoothstep(.48,.84,bank+.15*stand+.12*cleavage);
                    let scree=mix(vec3f(.155,.138,.114),vec3f(.355,.34,.296),.5+.38*soil+.09*rough);
                    meadow=mix(meadow,scree,alpine*talus*(.36+.28*vein));
                    let salt=(1.-smoothstep(-85.,-68.,y))*smoothstep(.51,.83,local.y)*cover;
                    meadow=mix(meadow,mix(vec3f(.074,.112,.035),vec3f(.34,.255,.096),.51+.4*ribbons),salt*.84);
                }
                // Wind strips exposed ridges. Cold, sheltered gullies retain snow.
                let wind=select(vec2f(.8,.6),vec2f(-.6,.8),(view.size.z&1u)!=0u);
                let lee=dot(broad.xz,wind);
                let pack=f32(scalar(p+vec3i(13253,4722,-1727),12u,64))/262144.;
                let retain=.44*bank+.56*broad.y+.061*moss+.078*cleavage
                    +.135*lee+.12*(local.y-local.x)+.18*pack;
                ice*=smoothstep(.36,.77,retain);
            }
            if ice>0. {
                // Wind-driven snow gathers in flutes between buttresses.
                // Keep the ridge field fixed to the exposed world cell.
                let gully=vec3i(p.x-(p.z>>1u),p.y>>3u,p.z+(p.x>>1u));
                let warp=i32(74.*cleavage+62.*climate);
                let rill=f32(scalar(gully+vec3i(warp,2817,-warp),8u,64))/16384.*weights.w;
                let rib=abs(rill+.23*cleavage+.07*moss+.06*rough);
                let flute=smoothstep(.04,.64,rib);
                let scour=smoothstep(.02,.66,-rain+.42*facing+.23*flute);
                let drift=select(.00025*(y-290.),.00015*min(y-290.,850.)-.34*scour,EARTH);
                let hold=bank-.08*facing+.08*vein+.04*rough+drift;
                let comb=f32(scalar(gully+vec3i(517,1737,121),6u,64))/4096.*weights.y;
                let crack=1.-smoothstep(.055,.24,abs(rill+.163*comb+.073*rough));
                let gather=smoothstep(238.,373.,high+24.*crack-12.*moss)*smoothstep(-.09,.21,hold);
                let thin=smoothstep(.16,.46,hold-.34*flute);
                let blue=vec3f(.25,.56,.72);
                let compact=(1.-smoothstep(.05,.64,hold))*(1.-flute);
                frost=mix(vec3f(.86,.91,.98),blue,.78*compact);
                ice=mix(ice,max(ice*thin,.89*gather*crack*skyView),smoothstep(0.,.03,ice));
            }
        }
        if EARTH {
            let lava=geology.x;
            if lava>0. {
                var basaltRock=mix(vec3f(.017,.019,.027),vec3f(.108,.094,.085),soil);
                // Cooling joints on exposed lava. Offset rows of centres
                // form a triangular lattice. Local shear and tilted columns
                // vary its surface fractures through the rock volume.
                if lava>.46 && y<55. && bank<.94 {
                    let bed=vec2f(p.xz)/48.+vec2f(.29,-.38)*y*.036
                         + vec2f(vein,mottle)*.39 + vec2f(1.,-.72)*.021*moss;
                    let pitch=vec2f(1.,1.73205);
                    let a=(fract(bed/pitch+.5)-.5)*pitch;
                    let b=(fract(bed/pitch)-.5)*pitch;
                    let offset=abs(select(a,b,dot(b,b)<dot(a,a)));
                    let rim=max(offset.x,dot(offset,vec2f(.5,.866025)));
                    let opening=smoothstep(.438,.502,rim+.019*vein);
                    let weight=smoothstep(.46,.87,lava)*(1.-smoothstep(14.,55.,y))
                        *(1.-smoothstep(.58,.94,bank));
                    basaltRock*=1.-.78*opening*weight;
                }
                let crust=smoothstep(.21,.73,bank+.09*mottle)*smoothstep(-.23,.17,rain+.18*vein);
                let cushion=mix(vec3f(.094,.138,.037),vec3f(.35,.347,.087),smoothstep(-.3,.58,vein+.3*moss));
                let flowRock=mix(basaltRock,cushion,crust*(.46+.39*soil));
                meadow=mix(meadow,flowRock,lava*(1.-.50*smoothstep(.55,.88,bank))*.93);
            }
            // Sediment and ice transported from higher snowfields. Debris
            // collects on the margins while glacial ice fills the trough.
            if geology.z>0. && y>160. && high>135. {
                let bed=geology.z+.055*mottle+.032*vein;
                let frozen=smoothstep(135.,405.,high)*smoothstep(160.,450.,y);
                let apron=smoothstep(.16,.40,bed)*(1.-smoothstep(.42,.61,bed))*frozen;
                meadow=mix(meadow,vec3f(.17,.154,.139)*(.65+.73*soil),apron*.7);
                let tongue=smoothstep(.32,.69,bed)*smoothstep(.26,.68,bank)*skyView*frozen;
                // Concentrated ice follows the actual upstream snow load.
                // Debris bands bend with the bed margins. On a steep reach
                // the exposed ice fractures across the slope.
                let flowline=bed+.04*climate+.023*moss+.016*fineSoil;
                let edge=1.-smoothstep(.012,.057,abs(flowline-.54));
                let debris=mix(vec3f(.107,.12,.118),vec3f(.36,.303,.243),soil);
                let ridge=y+.87*vein+2.7*climate+.24*moss;
                let fault=f32(scalar(vec3i(p.x>>2u,i32(41.*ridge),p.z>>2u),8u,64))/16384.*weights.w;
                let extension=smoothstep(.07,.38,1.-broad.y);
                let fissure=1.-smoothstep(.021,.14,abs(fault+.14*vein+.035*fineSoil));
                let filled=mix(vec3f(.54,.737,.813),vec3f(.73,.904,.938),.52+.42*climate);
                let clearIce=mix(filled,vec3f(.034,.204,.263),fissure*(.22+.68*extension));
                let surface=mix(clearIce,debris,edge*.71);
                let buried=smoothstep(475.,1100.,high)*(1.-extension);
                frost=mix(frost,surface,tongue*(1.-.79*buried));
                ice=max(ice,tongue);
            }
            // Mineral crusts in dry terminal flats, green ribbons through
            // grassland and desert. Reuse the actual catchment discharge.
            if arid>0. {
                let low=1.-smoothstep(-84.,-43.,y+4.*mottle);
                let pan=arid*low*smoothstep(.69,.91,bank);
                let ribbon=geology.w*smoothstep(.47,.88,bank)*smoothstep(-89.,-66.,y);
                meadow=mix(meadow,mix(vec3f(.17,.19,.042),vec3f(.033,.128,.043),soil),ribbon*arid*.78);
                meadow=mix(meadow,vec3f(.77,.704,.60)*(.87+.19*soil),pan*.81);
            }
        }
        var beach=vec3f(.71,.53,.31);
        if HIGHLANDS && shore>0. {
            if EARTH {
                let climateShore=regional;
                let warm=smoothstep(.44,.83,climateShore.x);
                let shingle=mix(vec3f(.082,.077,.068),vec3f(.30,.274,.238),soil);
                let shoal=mix(shingle,vec3f(.81,.687,.434),warm);
                let mud=smoothstep(.54,.90,climateShore.y+.15*vein+.18*mottle);
                beach=mix(shoal,vec3f(.127,.106,.05),mud*(1.-.57*warm));
                // Fine sediment stays in quiet backwaters. Damp outer
                // margins remain dark where the low turf breaks into mud.
                let silt=smoothstep(.28,.83,geology.w)*smoothstep(.38,.64,climateShore.y);
                let mudflat=mix(vec3f(.081,.052,.027),vec3f(.248,.189,.09),soil);
                let reed=smoothstep(-.21,.42,vein+.46*climate+.21*moss+.13*fineSoil)
                         *smoothstep(-89.7,-86.7,y+.66*moss);
                let marsh=mix(mudflat,vec3f(.159,.215,.041)*(.57+.74*soil),reed);
                beach=mix(beach,marsh,silt*.87);
                let salt=smoothstep(.61,.85,climateShore.x)*(1.-smoothstep(.07,.24,climateShore.y))
                    *smoothstep(-89.8,-87.6,y+.47*moss)*(1.-geology.w);
                beach=mix(beach,vec3f(.832,.793,.718)*(.86+.17*soil),salt*.93);
                beach*=.51+.49*smoothstep(-90.,-86.,y+.88*moss);
            }
            let streak=abs(vein+.65*moss+.14*fineSoil+.09*soil);
            let gravel=smoothstep(.32,.59,streak+.14*fineSoil);
            let shell=smoothstep(.60,.88,h+.24*fineSoil-.26*moss);
            let quartz=mix(vec3f(.23,.137,.072),vec3f(.92,.819,.62),shell);
            beach=mix(beach,quartz,.27*gravel+.04*shell);
            if EARTH {
                let black=mix(vec3f(.008,.011,.016),vec3f(.066,.069,.078),.6*gravel+.4*soil);
                beach=mix(beach,black,smoothstep(.19,.86,geology.x));
            }
        }
        base=mix(mix(meadow,beach,shore),frost,ice)*(.9+.19*h);
        if EARTH && geology.y>0. && y< -73. {
            let heat=geology.y+.048*vein+.024*moss+.013*h;
            let deposit=smoothstep(.10,.24,heat)*(1.-smoothstep(-88.,-78.,y+3.*mottle));
            let oxide=mix(vec3f(.60,.13,.019),vec3f(.75,.43,.065),smoothstep(.23,.38,heat));
            let rim=mix(vec3f(.78,.732,.60),oxide,smoothstep(.16,.25,heat));
            base=mix(base,rim*(.82+.26*soil),deposit*skyView);
        }
    }
    return vec4f(base,soil);
}
// Approximate the box integral of each octave at the projected footprint.
// Separate weights along the bedding normal avoid erasing fine rock
// layers viewed edge-on across a wide, nearly horizontal pixel.
fn horizonWeights(width:f32,periods:vec4f)->vec4f {
    let w=vec4f(width)/periods;
    return inverseSqrt(vec4f(1.)+w*w);
}

// Integrate the same integer slope tolerance used by soilMargin over
// all 32 site tolerances. Outside the stored 16 m stencil estimate its
// cost from the local tangent plane using the same octagonal norm.
fn horizonSoil(p:vec3i,n:vec3f,resident:f32)->f32 {
    let d=abs(n.xz);
    let slope=(8.*max(d.x,d.y)+3.25*min(d.x,d.y))/max(.01,n.y);
    let estimate=clamp((44.-4.*slope)/32.,0.,1.);
    if resident<=0. {return estimate;}
    let b=tileSlot(index3(p>>vec3u(10)));
    if b<0 {return estimate;}
    let base=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+99;
    let margin=soilMargin(base,p,0u).x;
    let valid=clamp(31+((margin+4194303)>>22u),0,32);
    return mix(estimate,f32(valid)/32.,resident);
}

// Reconstruct low-frequency fluctuations in the actual proposal field.
// A site covers 4x4 columns. Bilinear weights have mean squared sum
// 4/9, so their standard deviation is 2/3 that of one proposal. Match
// the 1/sqrt(area) attenuation of independent sites at larger widths.
// The analytic expectation supplies the rest and the long-range limit.
fn meadowSites(col:vec2i,shift:vec2f,threshold:f32,water:f32)->f32 {
    let uv=(vec2f(col&vec2i(3))-shift-1.5)*.25;
    let base=(col>>vec2u(2))+vec2i(floor(uv));
    let f=fract(uv);
    var area=0.;
    for(var j=0;j<4;j++) {
        let offset=vec2i(j&1,j>>1u);
        let q=base+offset;
        let site=hash(vec3i(q.x,0,q.y),272u);
        let draw=f32((site>>8u)&255u);
        let spike=(site&64u)==0u && water>102.+f32((site>>24u)&127u);
        let cells=select(5.+4.*f32((site>>7u)&1u),1.,spike);
        let w=select(1.-f,f,offset!=vec2i(0));
        area+=w.x*w.y*cells*smoothstep(draw,draw+1.,threshold);
    }
    return area/16.;
}

// Expected pigment and first-hit probability of the native shoot field.
// World-anchored colonies, dry tufts and flower heads follow coverPigment.
// Only the subpixel hash draws and vertical column crossings are averaged.
fn horizonShoots(p:vec3i,regional:vec2f,n:vec3f,dir:vec3f,width:f32,resident:f32)->vec4f {
    if coverBand(p.y)==0 || p.y<= -1440 {return vec4f(0.);}
    let air=regional*255.;
    let thermal=air.x-max(0.,f32(p.y+1120))/157.;
    if air.x<18. || air.y<26. || thermal<10. {return vec4f(0.);}
    let col=vec3i(p.x,0,p.z);
    let band=horizonWeights(width,vec4f(2.,32.,128.,512.));
    let growth=f32(scalar(col+vec3i(853,198,738),9u,64))*band.y/256.;
    let tuft=f32(scalar(col+vec3i(109,41,57),5u,64))*band.x/32.;
    let stand=f32(scalar(col+vec3i(711,1179,5513),11u,64))*band.z/1024.;
    let rain=air.y+(growth+tuft)/3.;
    let opening=clamp((-stand-.5*growth-18.)*3.,0.,154.);
    let flush=max(0.,min(air.y-40.,206.-air.y)*5.);
    let colony=min(opening,flush);
    let density=clamp(27.+rain+tuft+stand/3.+colony*.5+31.5,0.,225.);
    let chance=min(density,thermal*5.)*smoothstep(22.,40.,rain)/256.;
    if chance<=0. {return vec4f(0.);}
    let bonus=f32(shootBonus(i32(air.y)))/256.;
    let height=3.5+clamp((rain+tuft-54.)/33.,0.,min(5.,bonus));
    // Count crossed stalk columns through a tangent layer H cells high.
    // The support predicate is shared across the local footprint.
    let crossings=height*(abs(dir.x)+abs(dir.z))*max(0.,n.y)/max(.10,-dot(n,dir));
    let soil=horizonSoil(p,n,resident);
    var coverage=soil*(1.-pow(1.-chance,1.+crossings));
    if INTEGRATE_MEADOW {
        // Slope tolerance is drawn per column. A ray crossing several
        // columns gets several chances to find a supported shoot.
        coverage=1.-pow(1.-chance*soil,1.+crossings);
    }
    let dry=clamp(109.-rain,0.,36.);
    let wet=clamp(rain-139.,0.,36.);
    var blade=(vec3f(18.5,34.5,6.)*(36.-dry-wet)
               +vec3f(60.5,50.5,12.5)*dry+vec3f(8.5,31.5,9.)*wet)/36.;
    let chill=thermal+stand*.25+growth/6.+tuft*.25-.5;
    let amber=mix(vec3f(84.,25.,5.),vec3f(112.,56.,14.),smoothstep(-14.,14.,tuft+growth));
    blade=mix(blade,amber,clamp((65.-chill)/42.,0.,1.));
    var headShare=1.;
    if INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE {
        // Given a shoot hit, the chance it was within the head layer
        // is A(h)/A(H), where A(z) is occupancy across z vertical
        // cells. Use the same supported-column probability at both
        // heights. A vertical view has no lateral crossings.
        let top=1.-pow(1.-chance*soil,1.+.75*crossings/height);
        headShare=saturate(top/max(.00001,coverage));
        // Native bladePigment is brighter near the tip. Dampen its
        // height factor since adjacent blades have different heights.
        blade*=mix(.925,10./9.,headShare);
    }
    let niche=rain+tuft*.5-thermal*.25+8.;
    // A smoothstep CDF with half-width h has variance h²/5. The
    // two four-bit site draws contribute 42.5. Approximate unresolved
    // tuft variance by its lost power, scaled by (1/3+1/2)² in niche.
    // 64-amplitude uniform knots, mean squared simplex weights 2/5.
    let spread=select(11.,sqrt(5.*(42.5+379.*(1.-band.x*band.x))),INTEGRATE_MEADOW);
    var bloom=mix(vec3f(183.,13.,2.),vec3f(243.,88.,3.),smoothstep(-30.,-2.,stand+tuft));
    bloom=mix(bloom,vec3f(246.,170.,15.),smoothstep(64.-spread,64.+spread,niche));
    let violet=mix(vec3f(48.,19.,132.),vec3f(113.,52.,164.),smoothstep(-30.,-2.,growth));
    bloom=mix(bloom,violet,smoothstep(88.-spread,88.+spread,niche));
    bloom=mix(bloom,vec3f(157.,18.,54.),1.-smoothstep(70.,87.,thermal));
    bloom=mix(bloom,vec3f(218.,204.,161.),.0625+.9375*smoothstep(135.-spread,135.+spread,niche));
    let centre=mix(vec3f(51.,14.,1.),vec3f(249.,135.,10.),smoothstep(88.-spread,88.+spread,niche));
    bloom=mix(bloom,centre,1./7.);
    // A centre can fall in any of 16 phases. Average the probability
    // of at least one petal across interior, edge and corner columns.
    // Axial neighbours contribute one and diagonal neighbours half.
    // A spike only contributes its own centre. The distribution is a
    // display estimate. The native query resolves the actual overlap.
    let spike=.5*clamp((rain+.25*stand-102.)/128.,0.,1.);
    let centreChance=min(flush,clamp(24.-growth-stand-tuft+colony,0.,216.))/4096.;
    let petal=centreChance*(1.-spike);
    let interior=1.-centreChance-6.*petal;
    let edge=(1.-centreChance-4.*petal)*(1.-2.*petal);
    let corner=(1.-centreChance-2.5*petal)*(1.-.5*petal)*(1.-1.5*petal)*(1.-1.5*petal);
    let miss=.25*(interior+corner)+.5*edge;
    var tips=select(0.,1.-pow(miss,1.+min(2.,.125*crossings)),thermal>24. && thermal<225.);
    if INTEGRATE_MEADOW && tips>0. {
        let shift=dir.xz*(height*n.y/max(.10,-dot(n,dir)));
        let local=meadowSites(p.xz,shift,centreChance*4096.,rain+.25*stand);
        let rms=inverseSqrt(1.+pow(width/.375,2.));
        // Stems below the head can hide a bloom at grazing angles.
        tips=headShare*mix(1.-miss,local,rms);
    }
    return vec4f(mix(blade,bloom,tips)/255.,coverage);
}

// Integrate the projected shoot layer on the native terrain hit. This
// estimates survival and light, so it cannot certify geometric coverage.
fn meadowDisplay(p:vec3i,n:vec3f,ground:vec3f,exposure:f32)->vec3f {
    let v=meadowVector(p);
    let dir=normalize(v);
    let width=.125*dot(v,view.forward.xyz)*length(view.up.xyz)
             *inverseSqrt(max(.10,-dot(n,dir)))/f32(view.size.y);
    let shoots=horizonShoots(p,vec2f(coverClimate(p))/255.,n,dir,width,1.);
    if shoots.w<=0. {return ground;}
    let sun=view.sunlight.xyz;
    let visible= -dir/dot(abs(dir),vec3f(1.));
    let incidence=visible*sun;
    let wrap=.33+.50*dot(max(incidence,vec3f(0.)),vec3f(1.))
             +.18*dot(max(-incidence,vec3f(0.)),vec3f(1.));
    let ambient=vec3f(.19,.25,.39)*(.72+.28*visible.y)*(1.-.40*airMass());
    let light=ambient+sunlight()*wrap*exposure;
    let lit=1.02*shoots.rgb*light;
    let peak=max(lit.x,max(lit.y,lit.z));
    return mix(ground,lit/(1.+.62*max(0.,peak-.5)),shoots.w);
}

fn color(p:vec3i,face:vec3f,t:f32,sky:vec3f,woodLight:f32,cut:vec2f)->vec3f {
    let coarse=sample3(p,10u,64);
    var grad=vec3f(0.);
    var vein=0.;
    var fineSoil=0.;
    for(var k=9i;k>=3;k--){
        if earthBands() && k==6 {continue;}
        var a=32i>>u32((10-k)/3);
        if earthBands() && (k==7 || k==5) {a=select(18,20,k==5);}
        var v=vec4f(0.);
        if HIGHLANDS && k>=5 {v=pigment(p,u32(k),a);}
        else {v=vec4f(sample3(p,u32(k),a));}
        grad+=select(v.xyz,vec3f(0.),k<5 || (HIGHLANDS && k>=8));
        if HIGHLANDS && k<5 {fineSoil+=v.w*select(.0061,.0043,k==4);}
        vein+=f32(k-2)*.115*v.w/f32(a<<u32(k));
    }
    var smoothGrad=vec3f(coarse.xyz);
    if HIGHLANDS {
        smoothGrad=surfaceSlope(p,smoothGrad);
    } else {
        let dx=vec3i(512,0,0);
        smoothGrad=vec3f(vec3i(
            scalar(p+dx,10u,64)-scalar(p-dx,10u,64),
            scalar(p+dx.zxy,10u,64)-scalar(p-dx.zxy,10u,64),
            scalar(p+dx.yzx,10u,64)-scalar(p-dx.yzx,10u,64)))/1024.;
    }
    let rockGrad=grad+mix(smoothGrad,vec3f(coarse.xyz),select(.23,0.,ALPINE));
    let broad=normalize(-smoothGrad+vec3f(0.,.01,0.));
    let normal=normalize(-rockGrad+vec3f(0.,.01,0.)+face*26.);
    let sun=select(normalize(vec3f(-.94,.55,.13)),view.sunlight.xyz,HIGHLANDS);
    let y=f32(p.y)/16.;
    let h=f32(hash(p,0u)&255u)/255.;
    let slope=.35*normal.y+.65*broad.y;
    var skyView=1.;
    var illumination=vec4f(1.);
    if HIGHLANDS {
        illumination=lightAt(p+vec3i(220.*broad));
        skyView=smoothstep(.14,.68,illumination.x);
    }
    let pigmentHere=rockAlbedo(p,face,broad,normal,rockGrad,vein,fineSoil,h,skyView,
                               weather(p),deposits(p),vec4f(1.),vec4f(1.));
    var base=pigmentHere.rgb;
    let soil=pigmentHere.w;
    var shade=0.;
    // All direct-light factors are nonnegative and multiplicative.
    // A zero factor certifies that later shadow queries cannot matter.
    if cut.y<0. && dot(normal,sun)>0. && (!EARTH || illumination.z>0.) {
        shade=1.;
        for(var i=1;i<=6;i++){
            let l=290+i*i*43;
            let q=p+vec3i(sun*f32(l));
            if q.y>=SKY {break;}
            let b=scalar(q,10u,64)-coarse.w;
            shade=min(shade,smoothstep(-.15,.43,-f32(b)/(192.*f32(l))));
            if EARTH && shade==0. {break;}
        }
        if !EARTH || shade>0. {
            if TREES && HIGHLANDS {shade*=woodLight;}
            if TREES && !HIGHLANDS && p.y>= -1536 && p.y<select(3840,32768,EARTH) {shade*=canopy(p,sun);}
            if HIGHLANDS {shade*=cloudShade(vec3f(p))*min(illumination.z,ridgeLight(p,sun));}
        }
    }
    var direct=max(0.,dot(normal,sun))*(.88+.12*dot(face,sun))*shade;
    // The unedited gradient and probes can be inside intact rock. Use
    // the actual exposed face when a native aperture reaches the sky.
    if cut.y>0. {
        direct=max(0.,dot(face,sun))*woodLight*cloudShade(vec3f(p))*ridgeLight(p,sun);
    }
    let ambient=vec3f(.173,.255,.385)*(.53+.47*slope)*(.83+.17*face.y);
    let light=ambient+direct*vec3f(1.52,1.22,.87);
    let haze=1.-exp(-t*.0000062);
    let air=mix(vec3f(.135,.277,.485),sky,smoothstep(8000.,100000.,t));
    if ALPINE {
        var diffuse=vec3f(.15,.26,.45)*(.67+.33*slope)*(.82+.18*face.y);
        if WILD {
            var openness=0.;
            if HIGHLANDS {openness=skyView;} else {
            for(var i=1;i<=4;i++){
                let probe=p+vec3i(0,768*i,0);
                if probe.y>=SKY {openness+=.25;}
                else {openness+=.25*smoothstep(-137000.,74000.,-f32(scalar(probe,10u,64)));}
            }
            }
            diffuse*=.11+.89*openness;
            let close=exp(-t*.0011);
            diffuse+=vec3f(.43,.26,.13)*close;
            if HIGHLANDS {
                // Cool skylight in ravines, amber bounced light on rock.
                let sheltered=1.-openness;
                diffuse+=vec3f(.098,.063,.038)*sheltered*(.41+.59*soil);
                let waterBounce=1.-smoothstep(-91.,-32.,y);
                diffuse+=vec3f(.018,.156,.17)*sheltered*waterBounce*(.38+.62*illumination.w);
                diffuse+=sheltered*(vec3f(.022,.041,.077)*illumination.w
                    +vec3f(.21,.32,.49)*illumination.y*(.78+.22*slope));
                diffuse*=1.-.36*sheltered*smoothstep(300.,9200.,t);
            }
        }
        if HIGHLANDS {
            diffuse*=mix(vec3f(1.),vec3f(.76,.52,.51),airMass())*(1.-.19*overcast());
        }
        let key=select(vec3f(1.71,1.36,1.02),sunlight(),HIGHLANDS);
        var sunbeam=direct;
        var damp=0.;
        if OCEAN && p.y+1440<128 {
            let crest=f32(swellFixed(p.xz))/1048576.;
            let level=f32(p.y+1440);
            let depth=crest-level-.5;
            if depth>0. {
                if depth<340. && direct>0. {
                    let flux=seabedFlux(p,depth,sun);
                    sunbeam*=mix(1.,flux,smoothstep(0.,8.,depth));
                }
                base*=exp(-depth*vec3f(.006,.0018,.0012));
            }
            let reach=max(crest,2.+.28*f32(lattice_view.ocean_grid.z));
            damp=1.-smoothstep(0.,14.,level-reach+3.*vein);
        }
        if cut.x>=0. {diffuse*=.006+.994*cut.x;}
        var lit=base*(diffuse+sunbeam*key);
        if HIGHLANDS && TREES && p.y>= -1536 && p.y<select(3840,32512,EARTH) {lit*=rootShade(p);}
        if OCEAN {lit*=mix(vec3f(1.),vec3f(.51,.59,.68),damp);}
        let peak=max(lit.x,max(lit.y,lit.z));
        let toned=lit/(1.+.62*max(0.,peak-.5));
        if INTEGRATE_MEADOW && meadowActive && coverBand(p.y)>0 && p.y> -1440 && cut.y<0. {
            var w=meadowWeight(p);
            // A front shoot already supplies the native term. Applying
            // its filter twice would create a dark strip during approach.
            if meadowFront.x!=0u {w=meadowSupport(p,0);}
            if w>0. {
                // Share the native stem exposure model. A terrain
                // face can be dark while the blades are backlit.
                let opening=scalar(p+vec3i(1024.*sun),10u,64);
                var exposure=0.;
                if opening<44000 {
                    exposure=smoothstep(-44000.,175000.,-f32(opening))
                        *min(lightAt(p).z,ridgeLight(p,sun))*woodLight*cloudShade(vec3f(p));
                }
                let estimated=meadowDisplay(p,broad,toned,exposure);
                return atmosphere(mix(toned,estimated,w),sky,p,t);
            }
        }
        if HIGHLANDS {return atmosphere(toned,sky,p,t);}
        let mist=mix(vec3f(.115,.256,.526),sky,smoothstep(8000.,83000.,t));
        return mix(toned,mist,1.-exp(-t*.0000087));
    }
    return mix(base*light,air,haze);
}
fn columnMask(l:vec2u,h:vec2u)->u32 {
    let cols=(15u<<l.x)&(15u>>(3u-h.x));
    let rows=(0x1111u<<(4u*l.y))&(0x1111u>>(4u*(3u-h.y)));
    return cols*rows;
}
fn treeColumns(b:i32)->u32 {
    if b<0 {return 0u;}
    return u32(bricks[slotHeader()+2+bricks[slotHeader()+1]+strideWords()*b+62])>>16u;
}
fn canopyIntersects(c:vec3i,sites:u32,lo:vec3i,hi:vec3i)->bool {
    let start=c*256;
    for(var k=0u;k<4u;k++) {
        let code=plantCode(sites,k);
        if code==0u {continue;}
        let h=siteSeed(c,k);
        let record=Instance(rootXZ(h,k,c),h,plantKind(h,c,k,code));
        let xz=start.xz+record.root;
        let lift=start.y+rootLift(code);
        let bound=modelBounds(record.kind);
        if any(xz+bound.x<lo.xz) || any(xz-bound.x>hi.xz) || lift>hi.y {continue;}
        if lift+bound.y>lo.y {return true;}
    }
    return false;
}
// An affine upper envelope anchored at the nearest cube corner. Along
// each oriented axis, every simplex derivative equals a parallel edge
// difference. Maximize the envelope over the clipped slab's eight corners.
fn planeAir(tile:vec3i,low:vec3i,high:vec3i)->bool {
    let j=index3(tile);
    let tag=airTag(j);
    if tag>0u && !(TREES && HIGHLANDS && tag==CROWN_AIR) {return true;}
    // Highlands queries the layers containing the beam and the roots
    // immediately below. Original Wild models fit their root cells.
    var pad=vec3i(0);
    if TREES && tile.y>= -2 && tile.y<select(4,32,EARTH) {
        let slot=tileSlot(j);
        if slot<0 && tag!=CROWN_AIR {return false;}
        // Clip first, then expand by the maximum horizontal radius.
        // Crossing boxes must include neighbouring root allocations.
        let margin=select(vec3i(0),vec3i(55,0,55),EARTH && HIGHLANDS);
        let lower=(max(low,tile*1024)-margin)>>vec3u(8);
        let upper=(min(high,tile*1024+1023)+margin)>>vec3u(8);
        var check=true;
        if stemCache() && !PAGED {
            let l=vec3u(max(low,tile*1024)-tile*1024)>>vec3u(8u);
            let h=vec3u(min(high,tile*1024+1023)-tile*1024)>>vec3u(8u);
            var mask=possibleTrees(slot,l.y==0u);
            if tag==CROWN_AIR {mask=select(0u,possibleTrees(tileSlot(j-50625),false),l.y==0u);}
            check=(mask&columnMask(l.xz,h.xz))!=0u;
        } else if HIGHLANDS && all((lower>>vec3u(2))==tile) && all((upper>>vec3u(2))==tile) {
            let l=vec2u(lower.xz&vec2i(3));
            let h=vec2u(upper.xz&vec2i(3));
            let flags=columnMask(l,h);
            var trees=treeColumns(slot);
            if (lower.y&3)==0 {trees|=treeColumns(tileSlot(j-50625));}
            check=(trees&flags)!=0u;
        }
        if cacheStands() {
            if check && intersectsCanopy(tile,j,slot,low,high){return false;}
        } else if check {
            for(var y=lower.y;y<=upper.y;y++){
                for(var z=lower.z;z<=upper.z;z++){
                    for(var x=lower.x;x<=upper.x;x++){
                        let cell=vec3i(x,y,z);
                        if HIGHLANDS {
                            let source=cell-vec3i(0,1,0);
                            let mask=siteMask(source);
                            if (mask&0x7e7e7e7eu)!=0u && canopyIntersects(source,mask,low,high) {return false;}
                            let here=siteMask(cell);
                            if here!=0u && canopyIntersects(cell,here,low,high) {return false;}
                        } else if slot>=0 && treeMask(cell,slot)!=0u {
                            pad=vec3i(40,256,40);
                        }
                    }
                }
            }
        }
    }
    if tag==CROWN_AIR {return true;}
    let lo=max(low-tile*1024-pad,vec3i(0));
    let hi=min(high-tile*1024+pad*vec3i(1,0,1),vec3i(1023));
    if HIGHLANDS && TREES && tileSlot(j)>=0 {
        let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*tileSlot(j)+95;
        let rock=vec2u(vec2i(bricks[addr],bricks[addr+1]));
        let l=vec3u(lo)>>vec3u(8);
        let h=vec3u(hi)>>vec3u(8);
        let columns=columnMask(l.xz,h.xz);
        // Bits x + 4z + 16y. Broadcast the XZ rectangle to every
        // layer and keep just the inclusive range of selected rows.
        let layers=vec4u(0,1,2,3);
        let levels=select(vec4u(0u),vec4u(columns),(layers>=vec4u(l.y)) & (layers<=vec4u(h.y)));
        let slabs=levels.xz|(levels.yw<<vec2u(16));
        if all((rock&slabs)==vec2u(0u)){return true;}
    }
    let flip=lo+hi>vec3i(1024);
    let stride=vec3i(1,50625,225);
    let i=j+dot(vec3i(flip),stride);
    let d=select(stride,-stride,flip);
    let x=vertex(i+d.x);let y=vertex(i+d.y);let z=vertex(i+d.z);
    let xy=vertex(i+d.x+d.y);let xz=vertex(i+d.x+d.z);let yz=vertex(i+d.y+d.z);
    let a=vertex(i);let b=vertex(i+d.x+d.y+d.z);
    let slope=max(max(vec3i(x,y,z)-a,vec3i(xy-y,yz-z,xz-x)),
                  max(vec3i(xz-z,xy-x,yz-y),b-vec3i(yz,xz,xy)));
    let v=select(lo,1024-hi,flip);
    let w=select(hi,1024-lo,flip);
    let tail=27336+select(0,CURVE*256,HIGHLANDS)+select(0,TURF_BAND,GAME_EDITS && EARTH);
    let ceiling=a*1024+dot(slope,select(v,w,slope>vec3i(0)))+tail;
    // Trilinear quarter-step slopes are convex combinations of the
    // original parallel edges. Rounding commutes with integer translation,
    // so each signed integer upper bound remains valid after rounding.
    if ceiling<=0 {return true;}
    // If the corner plane fails, try a tighter bound around the
    // clipped slab centre. Each oriented edge also bounds its reverse.
    let negative=max(max(a-vec3i(x,y,z),vec3i(y-xy,z-yz,x-xz)),
                     max(vec3i(z-xz,x-xy,y-yz),vec3i(yz,xz,xy)-b));
    if HIGHLANDS {
        let node=(v+w+256)>>vec3u(9);
        let mid=node*256;
        let anchor=quarter(tile,select(node,4-node,flip))*256;
        let upper=max((w-mid)*slope,(mid-v)*negative);
        return anchor+dot(upper,vec3i(1))+tail<=0;
    }
    let mid=(v+w)/2;
    let centre=tile*1024+select(mid,1024-mid,flip);
    let upper=max((w-mid)*slope,(mid-v)*negative);
    return scalar(centre,10u,64)+dot(upper,vec3i(1))+27336<=0;
}

override WIDTH:u32=0u;
struct BeamState { eye:vec3i, until:i32, low:vec3i, pad:i32, high:vec3i, valid:i32 }
@group(0) @binding(4) var<storage,read_write> prefix:array<BeamState>;
fn spatialSide()->u32 {
    // Survey counts are powers of four. Each axis gets half the bits.
    return 1u << (firstTrailingBit(SPATIAL_SAMPLES) >> 1u);
}
fn historyPlane()->u32 {return (u32(view.phase.w)>>16u)&1u;}
// A moving 2x2 (adaptive, checker) or 3x3 (flight) group has one
// guaranteed address and at most one complementary diagonal address.
// Each 8x8 beam saves the shared decision for all later dispatches.
fn pairedTaps()->bool {
    let paired=AA_MODE==AA_ADAPTIVE || AA_MODE==AA_CHECKER || AA_MODE==AA_FLIGHT;
    return paired && view.cell.w>1 && (view.phase.w&(1<<17u))==0;
}
// The alternate phase always differs on both axes. The opposite
// diagonal also complements the ascending base phases of the 3x3 grid.
fn alternatePhase(p:vec2u)->vec2u {
    if AA_MODE==AA_FLIGHT {return (p+vec2u(1u,2u))%vec2u(3u);}
    return vec2u(1u)-p;
}
const EXTRA_TAP=1<<24u;
// A moving Adaptive workgroup sees an 8 by 8 quadrant of this tile.
// All four beam records in it carry the same optional-sample decision.
const ADAPTIVE_TILE=16u;
// Keep the beam width fixed through resets and stops. Projection
// epochs and the stored direction extrema must have identical domains.
fn localBeamWidth()->u32 {return select(max(1u,WIDTH),8u,AA_MODE>=AA_STABLE);}
fn extraTap(id:vec2u)->bool {
    if AA_MODE==AA_CHECKER {return true;}
    let w=localBeamWidth();
    let tiles=(view.size.x+w-1u)/w;
    return (prefix[id.x/w+(id.y/w)*tiles].pad&EXTRA_TAP)!=0;
}
// Previous display information only decides where to spend a second ray.
// Both rays still traverse the current native scene. Low 24 bits of pad
// belong exclusively to the certified XYZ margins in prove().
fn extraDetail(first:vec2u)->bool {
    let size=view.size.xy;
    let start=(2u+historyPlane())*size.x*size.y;
    var low=vec3f(1.);var high=vec3f(0.);
    var near=1e6;var far= -1.;
    // A secondary workgroup spans 8x8 samples in a strided image.
    // Coherent choices keep lanes active together on a divergent walk.
    let side=select(ADAPTIVE_TILE,24u,AA_MODE==AA_FLIGHT);
    let corner=(first/side)*side+side/4u;
    for(var j=0u;j<4u;j++) {
        let p=min(corner+vec2u(j&1u,j>>1u)*(side/2u),size-1u);
        let tap=pixels[start+p.x+size.x*p.y];
        let col=unpack4x8unorm(tap.y).rgb;
        low=min(low,col);high=max(high,col);
        let d=bitcast<f32>(tap.x);
        near=min(near,d);far=max(far,d);
    }
    let delta=high-low;
    // Bias the extra sample toward visible, high-frequency detail
    // near the camera. Far patches use the ordinary quarter lattice.
    let footprint=cellsAcross(max(near,0.)*16.);
    let contrast=dot(delta,delta);
    if AA_MODE==AA_FLIGHT {
        return far>=0. && (near<0. || contrast>.090 || far-near>.22+.21*near);
    }
    return far>=0. && (near<0. || (footprint<1.6 &&
        (contrast>mix(.028,.16,smoothstep(.25,1.6,footprint)) ||
        (far-near)>.18+.18*near)));
}
fn denseTemporal()->bool {return INTERLEAVED && (view.phase.w&(1<<21u))!=0;}
fn shiftedSample()->bool {
    return INTERLEAVED && (view.phase.w&((1<<17u)|(1<<21u)))!=0;
}
fn sampleShift()->vec2f {
    let bits=(u32(view.phase.w)>>19u)&3u;
    let x=bits&1u;
    return .5*vec2f(vec2u(x,x^(bits>>1u)))-.25;
}
fn pixelDir(id:vec2u)->vec3f {
    var centre=vec2f(.5);
    if SPATIAL_SAMPLES>1u {
        let side=spatialSide();
        let phase=vec2u(view.size.w%side,view.size.w/side);
        centre=(vec2f(phase)+.5)/f32(side);
    } else if shiftedSample() {
        centre+=sampleShift();
    }
    let uv=(vec2f(id)+centre)*2./vec2f(view.size.xy)-1.;
    return normalize(view.forward.xyz+uv.x*view.right.xyz-uv.y*view.up.xyz);
}
// Integer bounds on all quantized rays, including partial screen tiles.
// Slabs are measured in units of the Q22 ray parameter times 2^22.
// Expand each axis by one cell. This covers every subcell phase and
// both choices of initial cell at a plane, even on temporal reuse.
fn prove(first:vec2u,width:u32,i:u32,initial:i32,child:bool) {
    let last=min(first+width,view.size.xy);
    var low=vec3i(5000000);var high=-low;
    // Reuse only the direction extrema on pure translations. The slab
    // error check below still runs for every beam and every eye position.
    // A stationary subpixel shift changes the quantized directions
    // even when the camera basis and integer eye are unchanged.
    let shifted=shiftedSample();
    let epoch=select(0,view.origin.w>>3u,GAME_EDITS && TEMPORAL && !child && !shifted);
    if epoch>0 && prefix[i].valid==epoch {
        low=prefix[i].low;
        high=prefix[i].high;
    } else {
        for(var y=first.y;y<last.y;y++){
            for(var x=first.x;x<last.x;x++){
                let r=vec3i(round(pixelDir(vec2u(x,y))*4194304.));
                low=min(low,r);high=max(high,r);
            }
        }
        low=low>>vec3u(10);
        high=(high+1023)>>vec3u(10);
    }
    let eye=view.cell.xyz;
    var pad=vec3i(0);
    // The validated slab and the stored origin must use the same
    // centre. Prediction moves both, with pad covering the current eye.
    var centre=eye;
    if TEMPORAL && !child {
        let old=prefix[i];
        let spread=max(max(old.low-low,high-old.high),vec3i(0));
        let error=min(abs(eye-old.eye),vec3i(1024))*4096+spread*old.until;
        // An old certificate only covers the new ray bundle if its
        // positional and angular error fit on every axis. The stored
        // centre can lead the camera, so use an absolute difference.
        let margin=(vec3i(old.pad)>>vec3u(0,8,16))&vec3i(255);
        if old.valid!=0 && all(error<=margin*4096) {return;}
        // Three contiguous groups start with different padding to
        // spread invalidations across frames. Once moving, spend the
        // larger margin along travel. Keep the current eye inside
        // the proven region even after a reversal or a fast turn.
        let panel=min(2u,(first.x/(width*8u))*3u*width*8u/view.size.x);
        pad=vec3i(6+12*i32(panel));
        if old.valid!=0 {
            let travel=clamp(eye-old.eye,vec3i(-36),vec3i(36));
            let drift=clamp(4*travel,vec3i(-36),vec3i(36));
            centre+=drift;
            pad=max(vec3i(10),abs(drift)+2);
            if any(spread>vec3i(3)) {
                centre=eye;
                pad=vec3i(6);
            }
        }
    }
    var start=initial;
    // Leave 128 cells of a control tile for angular spread and
    // temporal padding. Retry with half a tile when the beam widens.
    var span=select(896,192,child);
    let limit=i32(ceil(view.eye.w));
    loop {
        if start>=limit {break;}
        let end=min(start+span,limit);
        let lo=centre-pad+((min(low*start,low*end)-4096)>>vec3u(12));
        let hi=centre+pad+((max(high*start,high*end)+4096)>>vec3u(12));
        let a=lo>>vec3u(10);let b=hi>>vec3u(10);
        if a.y< -24 {break;}
        if any(b-a>vec3i(1)) {
            if span<=512 {break;}
            span=512;
            continue;
        }
        var clear=true;
        // At most two tiles along each axis. Use one bit for
        // each split dimension to enumerate the clipped slab.
        if a.y<TOP {
            let span3=min(b,vec3i(b.x,TOP-1,b.z))-a;
            let j=index3(a);
            let dx=span3.x;let dy=50625*span3.y;let dz=225*span3.z;
            let near=vec4u(tileWord(j),tileWord(j+dx),tileWord(j+dz),tileWord(j+dx+dz));
            let far=vec4u(tileWord(j+dy),tileWord(j+dy+dx),tileWord(j+dy+dz),tileWord(j+dy+dx+dz));
            // Ignore the low control value and the crown-only air flag.
            // With no split, both loads refer to the same valid tile.
            let tags=vec4u(0x7fff0000u);
            var flags=min(near&tags,far&tags);
            if PAGED {flags=select(flags,vec4u(0u),((near|far)&vec4u(0x80000000u))!=vec4u(0u));}
            if all(flags>vec4u(0u)) {start=end;continue;}
            let shift=vec3u(vec3i(0,span3.x+span3.z,span3.x));
            let count=1i<<u32(span3.x+span3.y+span3.z);
            for(var n=0;n<count;n++){
                let tile=a+((vec3i(n)>>shift)&span3);
                if !planeAir(tile,lo,hi) {clear=false;break;}
            }
        }
        if !clear {
            // Retry from the same certified prefix. A shorter slab can
            // still advance towards a nearby cliff without skipping it.
            if span<=64 {break;}
            span/=2;
            continue;
        }
        start=end;
    }
    prefix[i]=BeamState(centre,start,low,dot(pad,vec3i(1,256,65536)),high,select(-1,epoch,epoch>0));
}
fn tileCount(w:u32)->vec2u {return (view.size.xy+w-1u)/w;}
fn parentCount()->u32 {let n=tileCount(max(WIDTH,1u));return n.x*n.y;}
@compute @workgroup_size(8,8)
fn beam(@builtin(global_invocation_id) id:vec3u) {
    let w=localBeamWidth();
    let first=id.xy*w;
    if any(first>=view.size.xy){return;}
    if NEAR_VOLUME && SKY_PREFIX && !PAGED && MATERIAL_PASS && all(first==vec2u(0u)) {
        // One invocation advances the census before either trace pass.
        // A stale estimate only affects scheduling. The two native
        // paths see the same immutable selection for this whole frame.
        let prior=atomicExchange(&work.demand[3],0u);
        let area=view.size.x*view.size.y;
        atomicStore(&work.demand[2],u32(prior*1536u>=area));
    }
    let slot=id.x+id.y*tileCount(w).x;
    prove(first,w,slot,0,false);
    if (AA_MODE==AA_ADAPTIVE || AA_MODE==AA_FLIGHT) && pairedTaps() {
        let keep=prefix[slot].pad&0xffffff;
        prefix[slot].pad=keep|select(0,EXTRA_TAP,extraDetail(first));
    }
}
@compute @workgroup_size(8,8)
fn refine(@builtin(global_invocation_id) id:vec3u) {
    let width=max(WIDTH/2u,1u);
    let first=id.xy*width;
    if any(first>=view.size.xy){return;}
    let i=parentCount()+id.x+id.y*tileCount(width).x;
    let parent=prefix[id.x/2u+(id.y/2u)*tileCount(WIDTH).x];
    // Only split when the parent stopped short and the bundle
    // has spread by enough cells for a tighter slab to be useful.
    if parent.until>=i32(ceil(view.eye.w)) || all((parent.high-parent.low)*parent.until<vec3i(48*4096)) {
        prefix[i].until=parent.until;return;
    }
    prove(first,width,i,parent.until,true);
}

override DEFER_WATER:bool=false;
override REFLECTIONS:bool=false;
var<private> reflectionFailed:bool;
struct March {p:vec3i,depth:f32,face:vec3f,t:f32,steps:u32}
// Share all native occupancy tests and canonical face selection. Secondary
// rays run to completion here and never enqueue or write camera history.
fn owns(p:vec3i)->bool {
    let local=(p.xz>>vec2u(10))-view.origin.xz;
    return all(local>=vec2i(16)) && all(local<vec2i(208));
}
// Enter the half-open core on the original ray from the original eye.
// A single rational event advances all tied axes simultaneously.
fn pageEntry(eye:vec3i,sg:vec3i,d:vec3u)->Step {
    let low=(view.origin.xz+16)*1024;
    let high=low+192*1024-1;
    let upper=i32(view.right.w);
    let first=max(vec3i(0),select(eye-vec3i(high.x,upper-1,high.y),
        vec3i(low.x,-24576,low.y)-eye,sg>vec3i(0)));
    if all(first==vec3i(0)){return Step(first,0.,0u);}
    if any(first>vec3i(i32(view.eye.w)+1)) || any((first>vec3i(0)) & (d==vec3u(0))) {
        return Step(vec3i(0),32000000.,0u);
    }
    let side=hitFace(first,d,sg);
    return advance(select(vec3i(32000000),first-1,side!=vec3f(0.)),d);
}

fn firstWindow()->bool {
    return NEAR_VOLUME && WALK_MASK && DEFER_MATERIALS &&
        MATERIAL_PASS && !PAGED && (view.currentPatch.w>0 ||
        (SKY_PREFIX && atomicLoad(&work.demand[2])!=0u));
}

// Neither cuts nor placements can change a base hit outside their
// combined bounds. Include the support interval beneath the stalk.
// A runway may have unrelated edits outside its own header.
fn editablePath(eye:vec3i,p:vec3i)->bool {
    let root=reports[EDIT_ROOT];
    if (root.hit&(PLACED|CUT))==0u {return false;}
    if (root.hit&RUNWAY)!=0u {return true;}
    let lo=min(eye,p-vec3i(0,MAX_SHOOT,0));
    let hi=max(eye,p);
    return all(hi>=root.cell) && all(lo<=root.ray);
}

fn walkFront(eye:vec3i,d:vec3u,sg:vec3i,start:vec3i,i:u32,split:u32) {
    var q=start;
    var n=0u;
    if max(q.x,q.z)<3*patchSide()/4+16 && eye.y>= -1536 && eye.y<32768 {
        loop {
            let p=eye+sg*q;
            let reach=nearEmpty(p,sg);
            if reach.x<0 {
                // The general walk still owns all edits, deep water
                // attenuation and the far clip. Stay strictly inside the
                // optical range even on a fractional camera crossing.
                if reach.x<= -2 && p.y>= -1440 && eye.y>= -1440 &&
                   length(vec3f(q))+2.<min(view.eye.w,8192.) &&
                   !editablePath(eye,p) {
                    var face=vec3f(0.,1.,0.);
                    if any(q!=vec3i(0)) {face=hitFace(q,d,sg);}
                    // A shoot with a nonzero filter needs its background.
                    if INTEGRATE_MEADOW && meadowActive && reach.x< -2 && reach.x!= -32 && meadowWeight(p)>0. {break;}
                    // Negative material tags -1..-15 denote placements.
                    if reach.x== -32 {plant= -255;}
                    else if reach.x< -2 {plant=reach.x-254;}
                    saveDryHit(i,p,eye,face,0.,n+1u);
                    return;
                }
                break;
            }
            let next=advance(q+reach,d);
            q=next.delta;
            n++;
            if n>=split {break;}
        }
    }
    handOff(q,d,sg,i,n);
}

// Process the region above the ground cover separately. Most slant
// rays enter a mixed 64 m tile and cross several tree crowns without
// reaching the soil band. Only a native crown in proven terrain air
// is conclusive here. Any other possible contact goes to march().
fn flyFront(eye:vec3i,d:vec3u,sg:vec3i,start:vec3i,i:u32,split:u32) {
    let ray=vec2f(d.xz)*vec2f(sg.xz);
    standAxisRay=ray/max(length(ray),1.);
    var q=start;
    var count=0u;
    let w=vec3i(vec3f(d)*(127./4194304.))+1;
    var stop=false;
    for(var n=0u;n<min(24u,split);n++) {
        let p=eye+sg*q;
        if p.y< -1440 || eye.y< -1440 {break;}
        var edge=q;
        if p.y>=SKY {
            if sg.y>0 || d.y==0u {stop=true;break;}
            edge=vec3i(32000000,q.y+p.y-SKY,32000000);
        } else {
            let tag=airTag(index3(p>>vec3u(10)));
            if tag==CROWN_AIR && (p.y&1023)>=224 {
                let local=p&vec3i(1023);
                edge+=select(local-vec3i(0,224,0),1023-local,sg>vec3i(0));
            } else if tag>0u && tag!=CROWN_AIR {
                let mask=(1i<<(9u+tag))-1;
                let local=(p-(view.origin.xyz*1024))&vec3i(mask);
                edge+=select(local,vec3i(mask)-local,sg>vec3i(0));
            } else {
                treeStep=vec3i(256);treeWall=vec3i(256);
                let proof=classify(p,sg,w,vec3i(-1));
                if proof.budget<0 {break;}
                if plant>0 {
                    if length(vec3f(q))+2.<view.eye.w && !editablePath(eye,p) {
                        var face=vec3f(0.,1.,0.);
                        if any(q!=vec3i(0)) {face=hitFace(q,d,sg);}
                        saveDryHit(i,p,eye,face,0.,n+1u);
                        return;
                    }
                    break;
                }
                let f=p&vec3i(255);
                let wall=min(min(treeStep,treeWall),select(f,255-f,sg>vec3i(0)));
                let span=extent(w,proof.budget,1+dot(w,proof.g));
                edge+=min(wall,select(span,vec3i(256),proof.g==vec3i(0)));
            }
        }
        let next=advance(edge,d);
        if next.t>view.eye.w {stop=true;break;}
        q=next.delta;
        count++;
    }
    if stop && (reports[EDIT_ROOT].hit&PLACED)==0u {
        saveDryHit(i,eye,eye,vec3f(0.),-1.,count+1u);
        return;
    }
    handOff(q,d,sg,i,count);
}
fn handOff(q:vec3i,d:vec3u,sg:vec3i,i:u32,n:u32) {
    // Up to 100 steps and 96,000 cells on each axis. Zero steps
    // preserve the shared beam prefix without another face test.
    var token=n<<20u;
    if n>0u {
        let axis=vec3i(abs(hitFace(q,d,sg)));
        token|=(u32(dot(q,axis))<<2u)|u32(dot(axis,vec3i(1,2,3)));
    }
    let slot=atomicAdd(&work.demand[1],1u);
    if AUDIT_HITS {token|=min(auditQueries.y,31u)<<27u;}
    work.jobs[slot].c=token;
    work.jobs[slot].pixel=i;
}

fn frontPigment(p:vec3i,sg:vec3i) {
    if plant== -255 {
        let site=standAt(p.xz);
        let c=standCell(site,p.y>>8u);
        let k=standIndex(site);
        let index=index3(p>>vec3u(10));
        let word=stampAt(c,k,index,tileSlot(index));
        let code=word&127u;
        let base=c-vec3i(0,i32((word>>7u)&1u),0);
        plant=0;
        plantAt(p,sg,code,base,instanceAt(base,k,site,code,word));
    } else if plant< -256 {
        let rise= -plant-256;
        plant=coverPigment(p,soilColumn(p),0,0,0,false,rise);
    }
}

fn march(eye:vec3i,dir:vec3f,d:vec3u,sg:vec3i,start:vec3i,deep:i32,rangeLimit:f32,
         primary:bool,i:u32,splitAfter:u32)->March {
    var p=eye;var t=0.;var q=start;var depth=-1.;var face=vec3f(0.,1.,0.);
    if EARTH && HIGHLANDS {
        let u=vec2f(d.xz)*vec2f(sg.xz);
        standAxisRay=u/max(length(u),1.);
    }
    var forecast=vec3i(0);
    var emptyUntil=vec3i(-1);
    var steps=select(0u,splitAfter+select(0u,tailSteps(),LAST_WAVE),primary && RESUME);
    let split=select(splitAfter,splitAfter+tailSteps(),RESUME);
    // A handoff continues the same ray with its traversal budget intact.
    if primary && !RESUME && firstWindow() {steps=walked;}

    loop {
        if t>rangeLimit {break;}
        if primary && (!RESUME || (REQUEUE && !LAST_WAVE && tailSteps()!=0u))
           && SPLIT>0u && steps==split {
            if REQUEUE && tailSteps()!=0u {
                // All cursors were produced by a crossing on the same
                // quantized ray. One axis and its crossing count suffice
                // to recover the whole cell, including simultaneous ties.
                let axis=vec3i(abs(hitFace(q,d,sg)));
                let word=(u32(dot(q,axis))<<2u)|u32(dot(axis,vec3i(1,2,3)));
                if !RESUME {
                    let slot=atomicAdd(&work.count,1u);
                    work.jobs[slot].a=word;
                    work.jobs[slot].b=i;
                } else {
                    let slot=atomicAdd(&work.demand[0],1u);
                    work.jobs[slot].c=word;
                    work.jobs[slot].pixel=i;
                }
            } else {
                let slot=atomicAdd(&work.count,1u);
                work.jobs[slot]=Work(u32(q.x),u32(q.y),u32(q.z),i);
            }
            if INTEGRATE_MEADOW {pixels[i]=meadowFront;}
            if AUDIT_HITS && !PAGED {
                let counts=min(auditQueries,vec4u(65535u));
                pixels[i]=counts.xy|(counts.zw<<vec2u(16));
            }
            return March(p,-3.,face,t,steps);
        }
        steps++;
        p=eye+sg*q;
        if p.y<deep {break;}
        // Shallow water can transmit a rock hit just over the core
        // boundary. Keep a 320 m apron for this secondary dependency.
        if PAGED {
            let local=(p.xz>>vec2u(10))-view.origin.xz;
            if any(local<vec2i(11)) || any(local>=vec2i(213)) {break;}
        }
        var edge=q;
        var proof=Proof(vec3i(0),-1,vec3i(0),0);
        var wall=q;
        let w=vec3i(abs(dir)*127.)+1;
        if p.y>=SKY {
            if sg.y>0 || d.y==0u {break;}
            edge=vec3i(32000000,q.y+p.y-SKY,32000000);
        } else if p.y< -24064 {
            depth=t*.0625;break;
        } else {
            let tag=airTag(index3(p>>vec3u(10)));
            if tag==CROWN_AIR && (p.y&1023)>=224 {
                let local=p&vec3i(1023);
                edge+=select(local-vec3i(0,224,0),1023-local,sg>vec3i(0));
            } else if tag>0u && tag!=CROWN_AIR {
                let mask=(1i<<(9u+tag))-1;
                let local=(p-(view.origin.xyz*1024))&vec3i(mask);
                edge+=select(local,vec3i(mask)-local,sg>vec3i(0));
            } else {
                let mask=1023-768*i32(CACHE);
                let f=p&vec3i(mask);
                wall=q+select(f,mask-f,sg>vec3i(0));
                var ahead=vec3i(0);
                if PREDICT && any(forecast>vec3i(0)) {
                    let proposal=advance(min(wall,q+forecast),d);
                    if proposal.t<=view.eye.w && all(proposal.delta<=wall) {ahead=proposal.delta-q;}
                    forecast=vec3i(0);
                }
                treeStep=vec3i(256);treeWall=vec3i(256);
                let known=select(vec3i(-1),emptyUntil-q,TREES && CACHE && !PREDICT);
                proof=classify(p+sg*ahead,sg,w,known);
                if TREES && CACHE && !PREDICT {
                    emptyUntil=select(vec3i(-1),min(wall,q+crownEnd),plant==0 && proof.budget>=0);
                }
                // A proposed witness is valid only if its reverse cone
                // proves every crossed cell back to the real cursor.
                if PREDICT && any(ahead!=vec3i(0)) {
                    if dot(ahead,proof.reverse)>proof.budget {continue;}
                    q+=ahead;
                }
                if proof.budget<0 || (TREES && plant>0) {
                    if proof.budget<0 {plant=0;}
                    if GAME_EDITS && (reports[EDIT_ROOT].hit&CUT)!=0u {
                        let code=editAt(p);
                        if (code&CUT)!=0u {
                            // Re-enter at the next cell unless all 512
                            // samples in the native leaf have been cut.
                            if (code&RUNWAY)!=0u {
                                // Resume on the first column outside the cut
                                // or on the top of the compacted surface.
                                let lower=reports[EDIT_ROOT].cell;
                                let upper=reports[EDIT_ROOT].ray;
                                let exitXZ=select(p.xz-lower.xz,upper.xz-p.xz,sg.xz>vec2i(0));
                                let exitY=select(p.y-upper.y-1,32000000,sg.y>0);
                                let next=advance(q+vec3i(exitXZ.x,exitY,exitXZ.y),d);
                                plant=0;q=next.delta;t=next.t;
                                continue;
                            }
                            let side=select(0,7,(code&ALL_CUT)!=0u);
                            let f=p&vec3i(side);
                            let next=advance(q+select(f,side-f,sg>vec3i(0)),d);
                            plant=0;q=next.delta;t=next.t;
                            continue;
                        }
                    }
                    if INTEGRATE_MEADOW && meadowActive && plant>0 && (plant&SHOOT)!=0 {
                        let weight=meadowWeight(p);
                        if weight>0. {
                            if meadowFront.x==0u && weight<1. {
                                let axis=vec3i(abs(hitFace(q,d,sg)));
                                let key=(u32(dot(q,axis))<<2u)|u32(dot(axis,vec3i(1,2,3)));
                                meadowFront=vec2u(key,u32(plant));
                            }
                            // This cell was exact air in the terrain
                            // classifier. Continue from its first exit.
                            let next=advance(q,d);
                            plant=0;q=next.delta;t=next.t;
                            continue;
                        }
                    }
                    depth=t*.0625;break;
                }
                if TREES {wall=min(wall,q+min(treeWall,treeStep));}
                // The rounded box leaves a nonnegative remainder. Spend
                // it in whole cells, charging each axis before trying the
                // next one. Zero-cost directions can reach the wall.
                if CACHE && !PREDICT && !EXACT {wall=min(wall,q+proof.limit);}
                let g=proof.g;
                let span=extent(w,proof.budget,1+dot(w,g));
                let loose=proof.budget-dot(span,g);
                let x=i32(g.x<=loose);
                let more=loose-x*g.x;
                let y=i32(g.y<=more);
                let extra=vec3i(x,y,i32(g.z<=more-y*g.y));
                edge=min(wall,q+select(span+extra,vec3i(1023),g==vec3i(0)));
                if PREDICT && all(edge<wall) && any(edge-q>vec3i(8)) {forecast=(edge-q)*2/3;}
            }
        }
        var next=advance(edge,d);
        // Exact crossing-count prefix. After a guaranteed jump, retest
        // the first exterior cell against the SAME local slope budget.
        if EXACT && proof.budget>=0 {
            loop {
                if next.t>view.eye.w || any(next.delta>wall) {break;}
                let left=proof.budget-dot(next.delta-q,proof.g);
                if left<0 {break;}
                let extra=extent(w,left,1+dot(w,proof.g));
                next=advance(min(wall,next.delta+extra),d);
            }
        }
        if next.t<=view.eye.w && all(next.delta==q){depth=-2.;break;}
        t=next.t;q=next.delta;
    }
    // The host can certify that no placed cell would pass owns() here.
    // Keep water, cross-boundary cut queries and shadows independent.
    if GAME_EDITS && (!PAGED || (view.origin.w&32)==0) && (reports[EDIT_ROOT].hit&PLACED)!=0u {
        let stop=select(32000000,dot(abs(p-eye),vec3i(1))+1,depth>=0.);
        let placed=editRay(eye,sg,d,PLACED,stop);
        if placed.t<=rangeLimit && (!PAGED || owns(eye+sg*placed.delta)) {
            p=eye+sg*placed.delta;
            t=placed.t;
            depth=t*.0625;
            // Game geometry does not reuse plant pigment. A negative
            // marker carries the placed material through this invocation.
            plant= -i32(editAt(p)&15u);
            if INTEGRATE_MEADOW && meadowFront.x!=0u {
                let axis=vec3i(vec3u(meadowFront.x&3u)==vec3u(1,2,3));
                if u32(dot(placed.delta,axis))<(meadowFront.x>>2u) {meadowFront=vec2u(0u);}
            }
        }
    }
    // At a simultaneous crossing, different empty boxes can exit on
    // different axes. Evaluate the final rational depth on the canonical
    // face once, so equivalent fractions have the same float rounding.
    if depth>=0. && any(p!=eye) {
        face=hitFace(abs(p-eye),d,sg);
        let axis=vec3u(abs(face));
        let numerator=f32(dot(vec3u(abs(p-eye)),axis)-1u)+dot(rayGap,abs(face));
        t=numerator/f32(dot(d,axis))*length(vec3f(d));
        depth=t*.0625;
        if t>rangeLimit {depth=-1.;plant=0;}
    }
    return March(p,depth,face,t,steps);
}
// Shadows need only one blocker. Keep one walker for all rays,
// including the analytic runway. The slab pad covers division,
// multiplication and Q22 normalization at 96,000 or 12,800,000 cells.
// Exact native crossings still decide all occupancy.
fn placedOccluded(eye:vec3i,sg:vec3i,d:vec3u,begin:u32,end:u32)->bool {
    let inv=4194304./vec3f(max(d,vec3u(1u)));
    let pad=select(.125,16.,PAGED);
    var i=begin;
    while i<end {
        let n=reports[i];
        let grade=(n.hit&RUNWAY)!=0u;
        // The strip has its own bounds and never owns the other roots.
        let next=select(n.steps,i+1u,grade);
        if (n.hit&PLACED)==0u {i=next;continue;}
        let first=select(eye-n.ray,n.cell-eye,sg>vec3i(0));
        let last=select(eye-n.cell,n.ray-eye,sg>vec3i(0));
        let near=(vec3f(first)+rayGap-1.-pad)*inv;
        let far=(vec3f(last)+rayGap+pad)*inv;
        if max(max(near.x,near.y),max(near.z,0.))>min(min(far.x,far.y),min(far.z,view.eye.w)) ||
            any(last<vec3i(0)) || any((first>vec3i(0))&(d==vec3u(0))) {
            i=next;continue;
        }
        if (n.hit&LEAF)==0u {i++;continue;}
        var s=Step(vec3i(0),0.,0u);
        if any(first>vec3i(0)) {
            let start=max(first,vec3i(0));
            let side=hitFace(start,d,sg);
            s=advance(select(vec3i(32000000),start-1,side!=vec3f(0.)),d);
        }
        while s.t<=view.eye.w && all(s.delta<=last) {
            let at=eye+sg*s.delta;
            if grade {
                if all(s.delta>=first) && (editAt(at)&PLACED)!=0u {return true;}
            } else if (editByte(i,at)&PLACED)!=0u {return true;}
            s=advance(s.delta,d);
        }
        i=next;
    }
    return false;
}
// Test only edited solids. A water journal or an excavation without
// additions never traverses the edit tree for shadows. The runway is
// an analytic solid half-space below its own grade, not a forest bound.
fn placedVisibility(p:vec3i,face:vec3f,placed:bool)->f32 {
    let flags=u32(view.shadow.w);
    if !GAME_EDITS || (flags&(LIGHT_PLACED|LIGHT_STRIP))==0u {return 1.;}
    let root=reports[EDIT_ROOT];
    let sun=view.sunlight.xyz;
    if placed && dot(sun,face)<=0. {return 0.;}
    let offset=select(vec3i(0),vec3i(face),placed);
    let eye=p+offset;
    let sg=select(vec3i(-1),vec3i(1),sun>=vec3f(0.));
    let strip=(root.hit&RUNWAY)!=0u;
    let skipStrip=strip && eye.y>root.ray.y && sg.y>0;
    if skipStrip && (flags&LIGHT_PLACED)==0u {return 1.;}
    if !strip && any(select(eye-root.cell,root.ray-eye,sg>vec3i(0))<vec3i(0)) {return 1.;}

    // Use the native edit walker with its own origin. Placed surfaces
    // start exactly on the outward face, all other receivers at the
    // voxel centre. Restore the camera ray for water and reflections.
    let gap=rayGap;
    let bias=rayBias;
    let d=vec3u(round(abs(sun)*4194304.));
    let twice=vec3i(1)+abs(offset);
    rayGap=.5*vec3f(twice);
    rayBias=twice*vec3i(d.yzx)-twice.yzx*vec3i(d);
    let blocked=placedOccluded(eye,sg,d,EDIT_ROOT+u32(skipStrip),root.steps);
    rayGap=gap;
    rayBias=bias;
    return select(1.,0.,blocked);
}
fn placedColor(material:u32,p:vec3i,face:vec3f,t:f32,sky:vec3f,coastal:bool,visibility:f32,cut:vec2f)->vec3f {
    var pigment=unpack4x8unorm(editWord(material)).rgb;
    // Pigment is attached to native cells. Use a continuous mottled
    // grain across page boundaries, independent of eye and distance.
    let q=vec3f(p);
    let fleck=f32(hash(p,93u)&255u)/255.-.5;
    if material==3u {
        let grain=cloudNoise((q.xz+q.y*vec2f(.42,-.76))*.067)-.5;
        let seam=cloudNoise(vec2f(dot(q.xz,vec2f(.012,.014)),q.y*.18+grain))-.5;
        let stain=select(0.,1.-smoothstep(-2.,12.,q.y+1440.+4.*grain),coastal);
        pigment*=vec3f(.90,.88,.87)+vec3f(.32,.24,.16)*seam+.32*grain+.14*fleck;
        pigment*=mix(vec3f(1.),vec3f(.46,.57,.54),stain);
    } else if material==4u {
        let grain=cloudNoise(vec2f(q.x+.38*q.z,.09*q.y))-.5;
        pigment*=.88+.42*grain+.11*fleck;
    } else if material==2u || material==8u {
        pigment*=.94+.18*fleck+.18*(cloudNoise(q.xz*.1)-.5);
    }
    let key=max(0.,dot(face,view.sunlight.xyz));
    let ambient=vec3f(.21,.28,.40)*(.76+.24*face.y);
    let skyLight=select(1.,.006+.994*cut.x,cut.x>=0.);
    let direct=key*visibility*select(1.,cut.y,cut.y>=0.);
    let light=ambient*skyLight+sunlight()*(.16*skyLight+.84*direct)*cloudShade(vec3f(p));
    return atmosphere(pigment*light,sky,p,t);
}
fn leafPigment(c:vec3f,p:vec3i,climate:vec2f,h:f32,seed:f32,cold:f32,
               region:f32,seasonal:bool)->vec3f {
    let localSeason=EARTH && GAME_EDITS;
    let hue=select(seed,.5+.34*(seed-.5)+.32*region,localSeason);
    let copper=smoothstep(.55,.97,seed-.39*climate.y+.06*cold)*select(select(1.,.18,EARTH),0.,localSeason);
    let pine=mix(vec3f(.61,.88,1.08),vec3f(1.42,1.13,.63),hue);
    let gold=vec3f(.59,.265,.036)*(.54+.66*h);
    var material=mix(c*pine,gold,copper*mix(.81,.18,smoothstep(96.,162.,f32(p.y)/16.)));
    if EARTH {
        let temp=climate.x-.0004*max(0.,f32(p.y)/16.+70.);
        let grove=smoothstep(.23,.78,climate.y+.19*hue);
        let boreal=vec3f(.62,.87,1.34);
        let tropical=vec3f(.95,.92,.97);
        let dry=vec3f(1.52,1.08,.70);
        material*=mix(dry,mix(boreal,tropical,smoothstep(.16,.65,temp)),grove);
        // Patches of deciduous crowns turn at the margins of
        // cool, moist forest. Keep the identity of each crown.
        let season=smoothstep(.115,.25,temp)*(1.-smoothstep(.28,.44,temp));
        var copse=smoothstep(.33,.72,climate.y)*smoothstep(.42,.81,seed);
        var maple=mix(vec3f(.43,.062,.008),vec3f(.73,.337,.037),smoothstep(.57,.84,seed));
        if localSeason {
            let timing=region+.27*(seed-.5);
            let turn=smoothstep(-.31,.24,timing)*smoothstep(.26,.68,climate.y);
            copse=select(0.,turn,seasonal);
            maple=mix(vec3f(.36,.073,.015),vec3f(.58,.30,.042),smoothstep(.20,.79,hue));
        }
        material=mix(material,maple*(.65+.62*h),season*copse*.87);
    }
    return material;
}

// Local colour estimate on a confirmed shoot. Use the same 4x4 proposal
// lattice, centre offsets and tie rule as flowerSite. It never supplies
// opacity or changes the decision that a stem is present.
var<private> meadowDirection:vec3f;
// Fraction of a confirmed shoot's colour already filtered over the
// pixel footprint. This only influences the display sample's confidence.
var<private> petalFraction:f32;

fn tuftWeights(xz:vec2i,weight:vec3f,base:i32,limit:i32,margin:i32)->vec3f {
    let h=vec3u(hash(vec3i(xz.x-1,0,xz.y),271u),hash(vec3i(xz.x,0,xz.y),271u),
                hash(vec3i(xz.x+1,0,xz.y),271u));
    let draw=vec3i(h&vec3u(255));
    let cover=min(vec3i(limit),vec3i(base)+vec3i((h>>vec3u(10))&vec3u(63)));
    let slope=vec3i(((h*0x9e3779b9u)>>vec3u(19))&vec3u(31));
    return select(vec3f(0.),weight,(draw<cover)&(vec3i(margin)+(slope<<vec3u(22))>vec3i(0)));
}
fn combineSites(m:vec4u)->u32 {return m.x|m.y|m.z|m.w;}
fn petalArea(mask:u32,a:vec3f,b:vec3f,c:vec3f)->f32 {
    let m=vec3u(mask);
    return dot(a,vec3f((m>>vec3u(6,7,8))&vec3u(1)))
          +dot(b,vec3f((m>>vec3u(11,12,13))&vec3u(1)))
          +dot(c,vec3f((m>>vec3u(16,17,18))&vec3u(1)));
}
// Match the native snow tint and highlight compression. Apply both
// before averaging with the directly observed stem.
fn petalEnergy(base:vec3i,gain:vec3f,snowMix:f32)->vec3f {
    let lit=mix(vec3f(base)*(1./255.),vec3f(.73,.84,.96),snowMix)*gain;
    let peak=max(lit.x,max(lit.y,lit.z));
    return lit/(1.+.62*max(0.,peak-.5));
}
fn petalFootprint(p:vec3i,native:vec3f,tip:bool,v:vec3f,width:f32,
                  gain:vec3f,snowMix:f32,drop:f32)->vec3f {
    let d=meadowDirection;
    // Horizontal slice through the top of the sampled cell. The box is
    // aligned with XZ, an approximation for oblique and rotated pixels.
    let phase=(v.y+.5)*(d.xz/d.y)-v.xz;
    // A top hit has zero drop. Fade by the actual entry height on
    // the side, where the horizontal slice is less representative.
    let blend=(.5+.3*smoothstep(.70,.98,-d.y))*smoothstep(.75,1.8,width)
             *(1.-smoothstep(2.2,3.85,width))*smoothstep(.62,.85,-d.y)
             *(1.-.57*smoothstep(0.,.90,drop))
             *meadowSupport(p,MAX_SHOOT+2);
    if blend<=0. {return native;}
    let air=coverClimate(p);
    let thermal=air.x-max(0,p.y+1120)/157;
    if thermal<=24 || thermal>=225 {return native;}
    let col=vec3i(p.x,0,p.z);
    let habitat=flowerClimate(col,air.y,thermal);
    let chance=habitat.chance;
    if chance<=0 {return native;}
    let stand=habitat.stand;
    let rain=habitat.rain;
    let w=min(2.,width);
    let f=clamp(phase,vec2f(-.5),vec2f(.5));
    let lo=max(vec2f(0.),(.5*w-.5-f)/w);
    let hi=max(vec2f(0.),(.5*w-.5+f)/w);
    let mid=1.-lo-hi;
    let u=vec3f(lo.x,mid.x,hi.x);
    // Three columns plus a one-cell rim span at most two sites per
    // axis. The centre bit and its four edge and corner neighbours
    // encode the point, cross or disc in a 5x5 bit field.
    let q=(p.xz-2)>>vec2u(2);
    let sites=vec4u(hash(vec3i(q.x,0,q.y),272u),hash(vec3i(q.x+1,0,q.y),272u),
                    hash(vec3i(q.x,0,q.y+1),272u),hash(vec3i(q.x+1,0,q.y+1),272u));
    let x=vec4i(4*q.x-p.x)+vec4i(0,4,0,4)+vec4i((sites>>vec4u(16))&vec4u(3));
    let z=vec4i(4*q.y-p.z)+vec4i(0,0,4,4)+vec4i((sites>>vec4u(18))&vec4u(3));
    let live=(vec4i((sites>>vec4u(8))&vec4u(255))<vec4i(chance))
           &(abs(x)<=vec4i(2))&(abs(z)<=vec4i(2));
    if !any(live) {return native;}
    let spike=(vec4i(rain+stand/4)>102+vec4i((sites>>vec4u(24))&vec4u(127)))
             &((sites&vec4u(64))==vec4u(0));
    let dots=vec4u(live)<<(vec4u(12+x+5*z)&vec4u(31));
    let broad=select(dots,vec4u(0),spike);
    let across=(broad<<vec4u(1))|(broad>>vec4u(1));
    let crossMask=across|(broad<<vec4u(5))|(broad>>vec4u(5));
    let rim=select(vec4u(0),(across<<vec4u(5))|(across>>vec4u(5)),(sites&vec4u(128))!=vec4u(0));
    // Preserve the central observation, even for a partially hidden tip.
    // Bits 6–8, 11–13 and 16–18 are the inner 3x3. If the native
    // sample is a stalk beneath its head, keep that observation in
    // b.y and still integrate the other eight columns.
    let neighbours=0x739c0u&~(1u<<12u);
    let mask=combineSites(dots|crossMask|rim);
    if (mask&0x739c0u)==0u {return native;}
    // The packed tip does not retain the underlying blade height.
    // Approximate the adjacent grass by an upper blade in this habitat.
    var blade=native;
    if tip {blade=petalEnergy(bladePigment(hash(col,271u),habitat)*10/9,gain,snowMix);}
    // Evaluate the actual seeded density draw and slope tolerance of
    // each column under locally constant habitat and support slope.
    let slot=tileSlot(index3(p>>vec3u(10)));
    if slot<0 {return native;}
    let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot+99;
    let margin=soilMargin(addr,p,0u).x;
    let base=27+rain+habitat.tuft+stand/3+habitat.colony/2;
    let limit=min(225,thermal*5);
    let a=tuftWeights(p.xz-vec2i(0,1),u*lo.y,base,limit,margin);
    var b=tuftWeights(p.xz,u*mid.y,base,limit,margin);
    b.y=mid.x*mid.y; // The central stem was already observed.
    let c=tuftWeights(p.xz+vec2i(0,1),u*hi.y,base,limit,margin);
    let mass=dot(a+b+c,vec3f(1.));
    var rgb=b.y*native+(mass-b.y)*blade;
    for(var j=0u;j<4u;j++) {
        if !live[j] {continue;}
        let site=sites[j];
        let earlier=select(vec4u(0),vec4u(0xffffffffu),sites<vec4u(site));
        let edge=crossMask[j]&~(combineSites(dots)|combineSites(earlier&crossMask));
        let diag=rim[j]&~(combineSites(dots|crossMask)|combineSites(earlier&rim));
        let heart=petalArea(dots[j]&neighbours,a,b,c);
        let area=petalArea((edge|diag)&neighbours,a,b,c);
        if heart+area<=0. {continue;}
        let flower=flowerPigments(site,spike[j],3,habitat);
        rgb+=heart*(petalEnergy(flower.centre,gain,snowMix)-blade)
            +area*(petalEnergy(flower.rim,gain,snowMix)-blade);
    }
    petalFraction=blend;
    return mix(native,rgb/max(.001,mass),blend);
}
fn shadeShoot(p:vec3i,face:vec3f,t:f32,sky:vec3f,packed:u32,h:f32,access:f32,
              skyLight:f32,exposure:f32,clouds:f32,woodLight:f32)->vec3f {
    let sun=view.sunlight.xyz;
    let wrap=.33+.50*max(0.,dot(face,sun))+.18*max(0.,-dot(face,sun));
    let indirect=vec3f(.19,.25,.39)*(.72+.28*face.y)*(1.-.40*airMass());
    let direct=wrap*exposure*sunlight()*clouds;
    let c=unpack4x8unorm(packed).rgb;
    var blade=c;
    var snowMix=0.;
    if EARTH {
        let load=snowLoad(p,weather(p),access,.32+.36*face.y+.27*h);
        snowMix=load*(.74+.26*face.y);
        blade=mix(blade,vec3f(.73,.84,.96),snowMix);
    }
    let lit=blade*(indirect*skyLight+direct*woodLight)*(.84+.36*h);
    let peak=max(lit.x,max(lit.y,lit.z));
    var toned=lit/(1.+.62*max(0.,peak-.5));
    if INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE && !AUDIT_HITS && meadowActive && meadowDirection.y< -.62 {
        let v=meadowVector(p);
        let width=cellsAcross(dot(v,view.forward.xyz));
        if width>.75 && width<3.85 {
            // A cube's visible faces project in proportion to |d_i|.
            // Approximate the neighbours' incidence that way, retaining
            // the sampled shadow and sky access. The centre keeps its
            // native face, snow load and height modulation.
            let visible= -meadowDirection/dot(abs(meadowDirection),vec3f(1.));
            let incidence=visible*sun;
            let wrapN=.33+.50*dot(max(incidence,vec3f(0.)),vec3f(1.))
                     +.18*dot(max(-incidence,vec3f(0.)),vec3f(1.));
            let ambient=vec3f(.19,.25,.39)*(.72+.28*visible.y)*(1.-.40*airMass());
            let gain=(ambient*skyLight+wrapN*sunlight()*exposure*clouds*woodLight)*(.93+.18*h);
            let tip=(packed&0x1000000u)==0u;
            let drop=saturate(v.y+.5-t*meadowDirection.y);
            toned=petalFootprint(p,toned,tip,v,width,gain,snowMix,drop);
        }
    }
    return atmosphere(toned,sky,p,t);
}

fn frontShoot(p:vec3i,face:vec3f,t:f32,sky:vec3f)->vec3f {
    let sun=view.sunlight.xyz;
    let glow=lightAt(p);
    let opening=scalar(p+vec3i(1024.*sun),10u,64);
    var exposure=0.;
    var clouds=0.;
    var woodLight=1.;
    if glow.z>0. && opening<44000 {
        exposure=smoothstep(-44000.,175000.,-f32(opening))*min(glow.z,ridgeLight(p,sun));
        clouds=cloudShade(vec3f(p));
        woodLight=placedVisibility(p,face,false);
        if woodLight>0. {woodLight*=plantShadow(p,sun);}
    }
    let cut=excavationLight(p,vec3f(0.));
    let skyLight=select(1.,.006+.994*cut.x,cut.x>=0.);
    let h=f32(hash(p>>vec3u(2),17u)&255u)/255.;
    return shadeShoot(p,face,t,sky,meadowFront.y,h,glow.x,
                      skyLight,exposure,clouds,woodLight);
}

fn shadeSurface(dir:vec3f,input:vec3f,p:vec3i,face:vec3f,t:f32,depth:f32,sky:vec3f,transmission:f32)->vec3f {
    var rgb=input;
    // One canopy walk for the entire wave, before the soil, stem and
    // atlas paths diverge. Preserve the terrain height gate and the
    // separate treatment of pigmented plants and placed materials.
    let ground=depth>=0. && p.y>= -24064 && plant==0 && transmission>0.;
    var visibility=1.;
    var cut=vec2f(-1.);
    if GAME_EDITS && (ground || plant!=0) {
        cut=excavationLight(p,select(face,vec3f(0.),plant>0));
        if cut.y!=0. || plant>0 {
            visibility=placedVisibility(p,face,plant<0 || (ground && cut.y>=0.));
        }
    }
    var woodLight=visibility;
    if TREES && HIGHLANDS && visibility>0. && (plant>0 ||
        ((ground || plant<0) && cut.y!=0. && p.y>= -1536 && p.y<select(4096,32768,EARTH))) {
        woodLight*=plantShadow(p,view.sunlight.xyz);
    }
    if ground {rgb=color(p,face,t,sky,woodLight,cut);}
    if GAME_EDITS && plant<0 {
        // A new block belongs to its surroundings. These probes are
        // only bound for generated worlds, never for traceAuthored.
        // A graded strip can replace a mountain. Its old terrain probes
        // would cast a phantom shadow over the cleared runway.
        var natural=p.y>= -24064 && p.y<SKY;
        if (u32(view.shadow.w)&LIGHT_STRIP)!=0u {
            let strip=reports[EDIT_ROOT];
            if all(p.xz>=strip.cell.xz) && all(p.xz<=strip.ray.xz) {natural=false;}
        }
        if natural {
            var beam=1.;
            if cut.y<0. {
                let probe=lightAt(p);
                let skyView=max(smoothstep(.14,.68,probe.x),.28*probe.y);
                cut.x=(.11+.89*skyView)*select(1.,cut.x,cut.x>=0.);
                beam=probe.z;
            }
            // Carved apertures already resolve the nearby blockers.
            if beam>0. && woodLight>0. && cut.y!=0. {
                beam=min(beam,ridgeLight(p,view.sunlight.xyz));
            }
            woodLight*=beam;
        }
        return placedColor(u32(-plant),p,face,t,sky,true,woodLight,cut);
    }
    if TREES && plant!=0 {
        let h=f32(hash(p>>vec3u(2),17u)&255u)/255.;
        let c=unpack4x8unorm(u32(plant)).rgb;
        let sun=select(vec3f(-.94,.55,.13),view.sunlight.xyz,HIGHLANDS);
        let opening=scalar(p+vec3i(1024.*sun),10u,64);
        let light=.19+.11*face.y+smoothstep(-40000.,280000.,-f32(opening))*(.19+max(0.,dot(face,sun)));
        rgb=mix(c*light*(.64+.83*h),mix(vec3f(.115,.256,.526),sky,smoothstep(8000.,83000.,t)),1.-exp(-t*.0000087));
        if HIGHLANDS {
            let glow=lightAt(p);
            let skyLight=select(1.,.006+.994*cut.x,cut.x>=0.);
            var exposure=0.;
            var clouds=0.;
            if !EARTH || (glow.z>0. && opening<44000) {
                exposure=smoothstep(-44000.,175000.,-f32(opening))*min(glow.z,ridgeLight(p,sun));
                clouds=cloudShade(vec3f(p));
            }
            var key=exposure*clouds*(.17+.73*max(0.,dot(face,sun)));
            if GAME_EDITS && (plant&SHOOT)!=0 {
                return shadeShoot(p,face,t,sky,u32(plant),h,glow.x,skyLight,exposure,clouds,woodLight);
            }
            key*=woodLight;
            let ambient=vec3f(.19,.25,.39)*(.72+.28*face.y)*(1.-.40*airMass());
            let leaf=(plant&0x1000000)!=0;
            let exposed=(plant&0x2000000)!=0;
            let site=standAt(p.xz);
            let cell=standCell(site,p.y>>8u);
            let ident=hash(vec3i(cell.x,0,cell.z),19u+standIndex(site));
            let seed=f32((ident>>9u)&255u)/255.;
            let climate=weather(p);
            // Use the thermal sample at grove scale on Earth. Nearby
            // crowns share a season with some variation between trees.
            let localSeason=EARTH && GAME_EDITS;
            let scale=select(15u,12u,localSeason);
            let region=f32(scalar(p+vec3i(817,-3001,2000),scale,64))/select(2097152.,262144.,localSeason);
            let cold=smoothstep(-.17,.46,(.5-climate.x)+select(.76,.42,localSeason)*region);
            var ice=smoothstep(246.,342.,f32(p.y)/16.+124.*cold+43.*h+25.*seed)*smoothstep(.14,.68,glow.x);
            if EARTH {
                ice=snowLoad(p,climate,glow.x,.44+.26*face.y+.18*h+.11*seed);
            }
            let bright=select(.80,1.24,exposed);
            var material=c;
            var scatter=vec3f(0.);
            if leaf && p.y>= -1440 {
                material=leafPigment(c,p,climate,h,seed,cold,region,(plant&SEASONAL)!=0);
                // Warm transmitted light through the backs of leaf voxels.
                let toward=max(0.,dot(dir,sun));
                scatter=vec3f(.42,.36,.115)*exposure*visibility*pow(toward,4.);
            }
            if EARTH && leaf && max(c.r,c.b)>.38 && c.g<.54 {
                // Petals retain their own pigment under the foliage tint.
                material=c;
            }
            if exposed {material=mix(material,vec3f(.68,.80,.97),ice);}
            let open=f32((plant>>26u)&7)/7.;
            let light=ambient*skyLight*(.59+.56*open)+bright*(key*sunlight()*(.35+.74*open)+scatter);
            var lit=material*light*(.72+.65*h);
            if EARTH && leaf {
                // Light that reaches inner leaves has traversed other
                // leaves. Use packed local openness, independent of distance.
                lit*=mix(vec3f(.43,.59,.34),vec3f(1.,1.,.91),open);
                // Deep, interlocking crowns transmit less direct light.
                // Keep pale blooms and isolated trees in full sunlight.
                let canopy=smoothstep(.54,.83,climate.y)*smoothstep(.32,.68,climate.x);
                let leafGreen=smoothstep(.01,.07,c.g-max(c.r,c.b));
                lit/=1.+canopy*leafGreen*4.*max(lit.g-.052,0.);
            }
            if (plant>>24u)==28 {
                let diffuse=mix(vec3f(.058,.043,.038),vec3f(.185,.231,.28),glow.y);
                // Give mineral deposits the same warm near-field fill as
                // their host rock. Facets facing the eye catch more of it.
                let facing=max(0.,dot(face,-dir));
                let fill=vec3f(.35,.26,.18)*exp(-t*.0011)*(.11+.35*facing);
                let reflected=vec3f(.021,.125,.163)*(1.-smoothstep(-91.,-32.,f32(p.y)/16.));
                let openingLight=(diffuse+fill+reflected*(1.-glow.x))*(.8+.25*face.y)+key*sunlight();
                lit=c*openingLight*(.74+.48*h);
                if OCEAN && p.y< -1280 {
                    let crest=f32(swellFixed(p.xz))/1048576.;
                    let reach=max(crest,2.+.28*f32(lattice_view.ocean_grid.z));
                    let wetness=1.-smoothstep(0.,10.,f32(p.y+1440)-reach+3.*h);
                    let dry=c*(ambient+key*sunlight())*(.84+.53*h);
                    lit=dry*mix(vec3f(1.),vec3f(.55,.68,.77),wetness);
                }
            }
            if OCEAN && p.y+1440<lattice_view.ocean_grid.z {
                let depth=f32(swellFixed(p.xz))/1048576.-f32(p.y+1440)-.5;
                if depth>0. {
                    let flux=seabedFlux(p,depth,sun);
                    lit*=exp(-depth*vec3f(.006,.0018,.0012))*mix(1.,flux,.42*smoothstep(0.,8.,depth));
                }
            }
            // Match the terrain highlight shoulder so bright petals
            // retain their shade and hue in direct sunlight.
            let peakLight=max(lit.x,max(lit.y,lit.z));
            rgb=atmosphere(lit/(1.+.62*max(0.,peakLight-.5)),sky,p,t);
        }
    }
    return rgb;
}
fn reflectedLight(surface:vec3i,water:f32,ray:vec3f)->vec3f {
    // The first wet cell precedes the primary rock hit. Starting there
    // keeps the reflected walk on the same native integer lattice.
    // Limit the combined path to the resident six-kilometre radius.
    let r=vec3i(round(ray*4194304.));
    let d=vec3u(abs(r));
    let sg=select(vec3i(-1),vec3i(1),r>=vec3i(0));
    let saved=plant;
    plant=0;
    let m=march(surface,ray,d,sg,vec3i(0),-30000,96000.-water,false,0u,0u);
    reflectionFailed=reflectionFailed || m.depth== -2.;
    var incoming=vec3f(0.);
    if m.depth<0. || m.t>9000. || m.t+water>86000. {
        incoming=daylight(ray,vec3f(surface));
    }
    var result=incoming;
    if m.depth>=0. {
        let lit=shadeSurface(ray,incoming,m.p,m.face,m.t,m.depth,incoming,1.);
        result=mix(lit,incoming,smoothstep(86000.,96000.,m.t+water));
    }
    plant=saved;
    return result;
}

// A local dry hit fits in the framebuffer itself. Store the canonical
// crossing (integer axis and count) and the complete signed plant or
// edit token. No dependent read from the continuation queue is needed.
// Axis zero denotes eye, sky, or traversal failure. The diagnostic
// counters use the existing independent hit-audit record.
// A trace owns its eventual measurement address until shading. Match
// compact single-tap, paired and dense output layouts, including stops.
fn shootAddress(i:u32)->u32 {
    var j=i;
    if INTERLEAVED && view.cell.w>1 && !pairedTaps() && !denseTemporal() {j/=u32(view.cell.w);}
    return view.size.x*view.size.y+j;
}
fn saveDryHit(i:u32,p:vec3i,eye:vec3i,face:vec3f,depth:f32,steps:u32) {
    var key=0u;
    if depth<0. {key=select(4u,8u,depth== -2.);}
    else if any(p!=eye) {
        let axis=vec3i(abs(face));
        key=(u32(dot(abs(p-eye),axis))<<2u)|u32(dot(axis,vec3i(1,2,3)));
    }
    if INTEGRATE_MEADOW && meadowFront.x!=0u {
        pixels[shootAddress(i)]=meadowFront;
        key|=HAS_SHOOT;
    }
    pixels[i]=vec2u(key,bitcast<u32>(plant));
    if AUDIT_HITS {
        let k=view.size.x*view.size.y+3u*i;
        pixels[k]=auditQueries.xy;
        pixels[k+1u]=auditQueries.zw;
        pixels[k+2u]=vec2u(steps,0u);
    }
}
@compute @workgroup_size(8,8)
fn trace(@builtin(global_invocation_id) gid:vec3u, @builtin(local_invocation_index) lane:u32, @builtin(workgroup_id) group:vec3u){
    let separate=DEFER_MATERIALS && MATERIAL_PASS;
    if SHADE_HITS && !separate {return;}
    if WALK_ONLY && !firstWindow() {return;}
    if separate && !SHADE_HITS && (view.origin.w&1)!=0 {return;}
    var id=gid;
    if INTERLEAVED && !RESUME && view.cell.w>1 {
        let offset=vec2u(u32(view.phase.w)&255u,(u32(view.phase.w)>>8u)&255u);
        let phase=select(offset,alternatePhase(offset),gid.z!=0u);
        id=vec3u(gid.xy*u32(view.cell.w)+phase,0u);
        // A compacted job may be anywhere on screen. Select only on
        // the original dispatch and on the matching shade dispatch.
        if gid.z!=0u && (WALK_ONLY || SHADE_HITS || !firstWindow()) {
            if any(id.xy>=view.size.xy) || !extraTap(id.xy) {return;}
        }
    }
    if PAGED {id+=vec3u(view.size.w&65535u,view.size.w>>16u,0u);}
    // Neighboring slots came from lanes that stalled together. Consume
    // adjacent jobs in one group, including on non-multiple dimensions.
    let job=64u*(group.x+group.y*((view.size.x+7u)/8u))+lane;
    var cursor=0u;
    if !WALK_ONLY && !RESUME && !SHADE_HITS && firstWindow() {
        let spacing=select(1u,u32(view.cell.w),INTERLEAVED && view.cell.w>1);
        let columns=(view.size.x+8u*spacing-1u)/(8u*spacing);
        let rows=(view.size.y+8u*spacing-1u)/(8u*spacing);
        let slot=64u*(group.x+(group.y+group.z*rows)*columns)+lane;
        if slot>=atomicLoad(&work.demand[1]) {return;}
        let index=work.jobs[slot].pixel;
        cursor=work.jobs[slot].c;
        id=vec3u(index%view.size.x,index/view.size.x,0u);
    }
    if RESUME {
        var index=0u;
        if LAST_WAVE {
            if tailSteps()==0u || job>=atomicLoad(&work.demand[0]) {return;}
            index=work.jobs[job].pixel;
        } else {
            if job>=atomicLoad(&work.count){return;}
            if !REQUEUE || tailSteps()==0u {index=work.jobs[job].pixel;}
            else {index=work.jobs[job].b;}
        }
        if AUDIT_HITS && !PAGED {
            let counts=pixels[index];
            auditQueries=vec4u(counts&vec2u(65535u),counts>>vec2u(16));
        }
        id=vec3u(index%view.size.x,index/view.size.x,0u);
    }
    if any(id.xy>=view.size.xy){return;}
    let i=id.x+id.y*view.size.x;
    if REFLECTIONS && (pixels[i].y>>31u)!=0u {return;}
    if INTEGRATE_MEADOW {
        // Fall back to native visibility on devices without history.
        meadowActive=arrayLength(&pixels)>=4u*view.size.x*view.size.y;
        if RESUME {meadowFront=pixels[i];}
    }
    let dir=pixelDir(id.xy);
    if INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE && !REFLECTIONS &&
       view.cell.w>=1 && (view.phase.w&(1<<17u))==0 {meadowDirection=dir;}
    let ray=vec3i(round(dir*4194304.));
    let d=vec3u(abs(ray));
    let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
    let eye=startRay(d,sg);
    var q=vec3i(0);var t=0.;var face=vec3f(0.,1.,0.);
    let reuse=REFLECTIONS || (TEMPORAL && (view.origin.w&1)!=0);
    var until=0;
    if !SHADE_HITS && !PAGED && WIDTH>0u && !reuse && (!RESUME || (AUTO_SPLIT && (view.size.w>0u || AUDIT_HITS))) {
        let width=localBeamWidth();
        until=prefix[id.x/width+(id.y/width)*tileCount(width).x].until;
        if ADAPTIVE {
            let child=max(width/2u,1u);
            until=prefix[parentCount()+id.x/child+(id.y/child)*tileCount(child).x].until;
        }
    }
    // Broad bundles in open views tend to have a sparse long tail.
    // Only scheduling changes. A resumed ray starts at its exact cursor.
    let splitAfter=select(select(SPLIT,32u,AUTO_SPLIT && until>=8192),0xffffffffu,PAGED);
    if RESUME {
        // Only in-range cursors enter the queue. The final hit cell
        // determines depth and face even on the first resumed iteration.
        if !REQUEUE || tailSteps()==0u {
            q=vec3i(i32(work.jobs[job].a),i32(work.jobs[job].b),i32(work.jobs[job].c));
        } else {
            var token=0u;
            if LAST_WAVE {token=work.jobs[job].c;}
            else {token=work.jobs[job].a;}
            let axis=vec3u(token&3u)==vec3u(1,2,3);
            q=advance(select(vec3i(32000000),vec3i(i32(token>>2u)-1),axis),d).delta;
        }
    } else if until>0 {
        // Every crossing up to this Q22 parameter is covered by the
        // beam, including ties. Count crossings directly, with the
        // residual of the high product folded into the low product.
        // This visits the native cell at the endpoint. A hit recovers
        // its canonical face and physical depth after the loop.
        let u=vec3u(u32(min(until,i32(ceil(view.eye.w)))));
        let high=(d>>vec3u(10))*u;
        let low=((high&vec3u(4095))<<vec3u(10))+(d&vec3u(1023))*u;
        let phase=vec3u((1.-rayGap)*4194304.);
        q=vec3i((high>>vec3u(12))+((low+phase)>>vec3u(22)));
    }
    if WALK_ONLY {
        if SKY_PREFIX && view.currentPatch.w==0 {flyFront(eye,d,sg,q,i,splitAfter);}
        else {walkFront(eye,d,sg,q,i,splitAfter);}
        return;
    }
    if AUDIT_HITS && !RESUME && !SHADE_HITS {auditQueries.y=cursor>>27u;}
    if (cursor&3u)!=0u {
        let axis=vec3u(cursor&3u)==vec3u(1,2,3);
        let count=(cursor&0xfffffu)>>2u;
        q=advance(select(vec3i(32000000),vec3i(i32(count)-1),axis),d).delta;
        walked=(cursor>>20u)&127u;
    }
    var sky=mix(vec3f(.84,.87,.94),vec3f(.045,.199,.52),1.-exp(-4.1*max(0.,dir.y+.025)));
    if ALPINE && !HIGHLANDS {
        let v=vec3i(dir*vec3f(3400.,14800.,3400.));
        let cloud=f32(scalar(v,11u,64))/131072.+.43*f32(scalar(v,9u,64))/32768.+.17*f32(scalar(v,7u,64))/8192.;
        let blue=mix(vec3f(.80,.842,.91),vec3f(.018,.115,.355),1.-exp(-5.8*max(0.,dir.y+.035)));
        sky=mix(blue,vec3f(1.,.955,.91),.64*smoothstep(.12,.74,cloud));
    }
    if WILD && !HIGHLANDS {
        let v=vec3i(dir*vec3f(6800.,21000.,6800.));
        let vapor=f32(scalar(v,11u,64))/131072.+.5*f32(scalar(v,9u,64))/32768.;
        sky=mix(sky,vec3f(.94,.811,.73),.42*smoothstep(.18,.75,vapor));
        let glow=max(0.,dot(dir,normalize(vec3f(-.94,.55,.13))));
        sky+=vec3f(1.,.7,.36)*(.30*pow(glow,12.)+.55*pow(glow,90.)+3.*pow(glow,12000.));
    }
    if HIGHLANDS {sky=vec3f(0.);}

    var rgb=sky;var depth=-1.;var p=eye;var steps=0u;
    if reuse && !INTEGRATE_MEADOW {
        var g:vec4i;
        if GAME_EDITS {
            let k=view.size.x*view.size.y+3u*i;
            g=bitcast<vec4i>(vec4u(pixels[k],pixels[k+1u]));
            depth=bitcast<f32>(pixels[k+2u].x);
            plant=g.w;
            g.w=i32(pixels[k+2u].y);
        } else {
            let address=4u*i;
            g=vec4i(geometry[address],geometry[address+1u],geometry[address+2u],geometry[address+3u]);
            depth=bitcast<f32>(pixels[i].x);
            plant=i32(u32(g.w)>>3u);
        }
        p=g.xyz;
        if GAME_EDITS && REFLECTIONS && (reports[EDIT_ROOT].hit&PLACED)!=0u {
            let code=editAt(p);
            if (code&PLACED)!=0u {plant= -i32(code&15u);}
        }
        let axis=vec3i(1,2,3)==vec3i(g.w&3);
        face=vec3f(axis)*select(1.,-1.,(g.w&4)!=0);
        t=depth*16.;
        if depth>=0. && p.y< -24064 {rgb=vec3f(.11);}
    }
    // Every downward ray from above the crest envelope has crossed
    // water by y = -1440 - peak - 1. Another 4320 cells of path give
    // exp(-108), below half the smallest positive f32. Four extra Y
    // cells cover both crossing ties and the Q22 direction rounding.
    // The shader still finds the first wet voxel by exact traversal.
    let peak=lattice_view.ocean_grid.z+select(0,8,GAME_EDITS && view.up.w>0.);
    // The host excludes frames where dry edits can interrupt the path.
    let opaque=OCEAN && (view.origin.w&2)!=0;
    let clip=opaque && eye.y>=peak-1440;
    let deep=select(-30000,-1440-peak-4-i32(abs(dir.y)*4320.),clip);
    // Below the lowest trough for the first 512 m, extinction
    // reduces even a sunlit background to less than half an ULP.
    let immersed=opaque && eye.y+1440+4+i32(max(dir.y,0.)*8192.)< -peak;
    let rangeLimit=select(view.eye.w,min(view.eye.w,8200.),immersed);
    let firstPage=(view.origin.w&8)!=0;
    var eligible=true;
    var prior=0xffffffffu;
    if PAGED {
        let entry=pageEntry(eye,sg,d);
        q=entry.delta;
        eligible=entry.t<=rangeLimit && owns(eye+sg*q);
        if !firstPage {
            prior=work.jobs[i].pixel;
            if !eligible || u32(dot(q,vec3i(1)))>=prior {return;}
            // Directory probe. Exactly the same pixel, ray and entry
            // comparisons as the real pass. No page data is read yet.
            if (view.origin.w&16)!=0 {
                atomicOr(&work.count,1u<<u32(view.origin.w>>5u));
                return;
            }
        }
    }
    if SHADE_HITS && (!reuse || INTEGRATE_MEADOW) {
        var dry=pixels[i];
        if INTEGRATE_MEADOW {
            // Identical cameras can replay the packed crossing directly.
            // Archive it separately, leaving N+i for the matching shoot.
            let archive=2u*view.size.x*view.size.y+i;
            if reuse {dry=pixels[archive];}
            if (view.origin.w&4)!=0 {pixels[archive]=dry;}
            if (dry.x&HAS_SHOOT)!=0u {
                meadowFront=pixels[shootAddress(i)];
                dry.x&=~HAS_SHOOT;
            }
        }
        plant=bitcast<i32>(dry.y);
        let axis=vec3u(dry.x&3u)==vec3u(1,2,3);
        if any(axis) {
            // Reconstruct all three integer crossings including ties.
            let edge=select(vec3i(32000000),vec3i(i32(dry.x>>2u)-1),axis);
            let hit=advance(edge,d);
            p=eye+sg*hit.delta;
            face= -vec3f(sg)*vec3f(axis);
            t=hit.t;
            depth=t*.0625;
        } else {
            depth= -f32(dry.x>>2u);
            if depth== -2. {rgb=vec3f(1.,0.,1.);}
        }
        if depth>=0. && p.y< -24064 {rgb=vec3f(.11);}
        if AUDIT_HITS {
            let k=view.size.x*view.size.y+3u*i;
            auditQueries=vec4u(pixels[k],pixels[k+1u]);
            steps=pixels[k+2u].x;
        }
        if NEAR_VOLUME {frontPigment(p,sg);}
        if NEAR_VOLUME && SKY_PREFIX && !PAGED && plant>0 && (plant&SHOOT)==0 {
            // One primary per 16 by 16 grid of measured taps. Account
            // for the physical footprint of interleaved taps.
            let stride=select(1u,u32(view.cell.w),INTERLEAVED && view.cell.w>1);
            if all(((id.xy/stride)&vec2u(15u))==vec2u(7u)) {
                atomicAdd(&work.demand[3],stride*stride);
            }
        }
    } else if !SHADE_HITS && !reuse && eligible {
        let m=march(eye,dir,d,sg,q,deep,rangeLimit,true,i,splitAfter);
        if m.depth== -3. {return;}
        p=m.p;t=m.t;face=m.face;steps=m.steps;depth=m.depth;
        if depth== -2. {rgb=vec3f(1.,0.,1.);}
        if depth>=0. && p.y< -24064 {rgb=vec3f(.11);}
    }
    if separate && !SHADE_HITS {
        saveDryHit(i,p,eye,face,depth,steps);
        return;
    }
    // Depth and diagnostics always keep the actual underwater geometry.
    // Material lighting is redundant only at exactly zero transmission.
    var water=100000.;
    if WILD && eye.y> -1440 && dir.y<0. {water=(-1440.-f32(eye.y))/dir.y;}
    var wet=WILD && water<=view.eye.w && (depth== -1. || water<t);
    var sea=SeaHit(eye,32000000.,0u,false,0u);
    if OCEAN {
        let stop=select(32000000,dot(abs(p-eye),vec3i(1)),depth>=0.);
        if REFLECTIONS {
            // Reconstruct the exact Q22 crossing, including simultaneous
            // plane crossings, without walking the wave field again.
            let token=pixels[i].y;
            let axis=vec3u(token&3u)==vec3u(1,2,3);
            let edge=select(vec3i(32000000),vec3i(i32(token>>2u)-1),axis);
            let hit=advance(edge,d);
            sea=SeaHit(eye+sg*hit.delta,hit.t,u32(dot(hit.delta,vec3i(1))),false,hit.axis);
            if view.size.w>0u {
                // In diagnostic runs compare every reconstructed crossing
                // with an independent traversal of the wave surface.
                let actual=seaHit(eye,sg,d,vec3i(abs(dir)*127.)+1,stop,true);
                reflectionFailed=any(actual.cell!=sea.cell) || actual.steps!=sea.steps || actual.t!=sea.t;
            }
        } else {
            sea=seaHit(eye,sg,d,vec3i(abs(dir)*127.)+1,stop,eligible);
        }
        water=sea.t;
        wet=sea.steps!=0u;
    }
    if PAGED {
        wet=wet && eligible && owns(sea.cell);
        if !wet && depth>=0. && !owns(p) {depth=-1.;plant=0;}
        if !wet {water=32000000.;}
        var rank=0xffffffffu;
        if depth>=0. || wet {
            rank=u32(dot(abs(select(p,sea.cell,wet)-eye),vec3i(1)));
        }
        if !firstPage && rank>=prior {return;}
        work.jobs[i].pixel=rank;
    }
    var seaFace=face;
    if wet {seaFace=hitFace(abs(sea.cell-eye),d,sg);}
    displayRay(i,eye,dir,ray,p,face,t,depth,steps,sea,seaFace,peak,wet,water,reuse,sky,rgb);
}

// Share optical properties with the optional display horizon. Native
// water retains its precise cell, face, clearance, contact and lighting.
fn channelFacet(surface:vec3i)->vec4f {
    // Elevated stream water cannot be an ocean breaker. Advect
    // its highlights along the same +Z supply as the wet channel.
    let uv=vec2f(surface.xz)-vec2f(0.,22.4*view.weather.w);
    let ripple2=vec2f(cloudNoise(uv*.13),cloudNoise(uv*.08+17.))-.5;
    let slope=wakeSlope(surface.xz,true);
    let facets=normalize(vec3f(.13*ripple2.x-slope.x,1.,.16*ripple2.y-slope.y));
    return vec4f(facets,.12*smoothstep(.2,.49,ripple2.x));
}
fn waterSun(surface:vec3i,eye:vec3i,sun:vec3f,access:vec4f,base:f32)->f32 {
    var lit=base;
    lit*=min(access.z,ridgeLight(surface,sun));
    // Sample broad occlusion in world space. The distance
    // guard is relative to the eye so window shifts are invisible.
    for(var i=0;i<2;i++){
        let delta=512i<<u32(i);
        let test=surface+vec3i(sun*f32(delta));
        if !PAGED && any(abs(test-eye)>vec3i(97000)) {break;}
        let density=scalar(test,10u,64);
        let scale=28000.+32.*f32(delta);
        lit=min(lit,smoothstep(-scale,scale,-f32(density)));
    }
    return lit;
}
fn waterFacet(surface:vec3i,side:vec3f,ripple:f32,wave:f32,swell:f32,chop:f32,
              gap:f32,touch:f32)->vec4f {
    let q=surface.xz;
    let gradient=waveSlope(q)+wakeSlope(q,false);
    let crest=f32(surface.y+1440);
    let wind=smoothstep(1.,22.,length(view.drift.zw));
    let drift=view.drift.xy;
    let uv=vec2f(q)-.083*drift;
    let pattern=vec2f(cloudNoise(uv*.032),cloudNoise((uv+.035*drift)*.066+vec2f(17.,-8.)))-.5;
    let gust=cloudNoise((vec2f(q)-.41*drift)*.0019);
    let rippleSlope=.15*pattern+vec2f(.024*ripple+.028*swell,.023*wave+.026*chop);
    let slopes=gradient-rippleSlope*(.18+wind*(.52+1.19*gust));
    let facets=normalize(vec3f(-slopes.x,1.,-slopes.y)+.015*side);
    // Break on the forward slope at a raised crest. Absolute
    // slope traces a lattice where two wave trains cross.
    let along=view.drift.zw/max(1.,length(view.drift.zw));
    let front=-dot(gradient,along);
    let spray=smoothstep(.11,.53,pattern.y+.31*gust+.32*wave);
    let breaker=smoothstep(.12,.44,front*.47+.19*chop+.19*pattern.x+.24*spray);
    var whitecap=wind*breaker*smoothstep(6.,19.,crest+5.*ripple)*(.14+.69*spray);
    let froth=smoothstep(.03,.59,pattern.y+.46*gust+.32*wave);
    let wash=gap+7.*chop+4.*ripple;
    let swash=1.-smoothstep(2.,39.,wash);
    let lace=smoothstep(-.14,.2,pattern.x+.39*wave+.17*ripple);
    let edge=1.-smoothstep(.5,9.,abs(wash-4.-8.*froth));
    whitecap+=swash*(.08+.23*lace)+edge*(.20+.34*wind)*(.29+lace);
    whitecap+=touch*(.24+.72*lace)*(.55+.67*wind);
    whitecap+=swash*wind*smoothstep(-5.,6.,crest)*(.27+.59*froth);
    return vec4f(facets,whitecap);
}
fn waterReflection(surface:vec3i,ray:vec3f,zenith:vec3f,bank:f32)->vec3f {
    let horizon=1.-smoothstep(-.06,.36,ray.y);
    let reflection=mix(zenith,mix(vec3f(.41,.61,.85),vec3f(.69,.34,.22),airMass()),horizon);
    let tint=mix(vec3f(.036,.058,.068),vec3f(.16,.082,.063),airMass());
    let uv=cloudUV(vec3f(surface),ray);
    let cloud=cloudBank(uv,ray.y);
    var cover=smoothstep(.92,1.09,cloud+.86*view.sunlight.w)*smoothstep(.03,.28,ray.y)*smoothstep(0.,.18,view.sunlight.w);
    if earthSky() {cover=skyShadow(vec3f(surface),ray)*smoothstep(.01,.26,ray.y);}
    return mix(mix(reflection+.18*cover,vec3f(.18,.26,.33)+.07*cover,overcast()),tint,bank);
}
fn waterColumn(surface:vec3i,region:vec2f,deposit:vec4f,swell:f32,chop:f32,gap:f32)->vec3f {
    // Scattering in the water column. Gap is a local clearance
    // estimate in cells. Keep sun, Fresnel and bottom transmission.
    let warm=smoothstep(.26,.82,region.x);
    let plume=f32(scalar(surface+vec3i(3291,57,1237),12u,64))/262144.;
    let suspended=smoothstep(.45,.87,region.y+.29*plume+.08*swell);
    let deep=mix(vec3f(.009,.044,.053),vec3f(.004,.057,.125),warm);
    let blue=mix(vec3f(.034,.154,.148),vec3f(.014,.408,.347),warm);
    let green=mix(vec3f(.081,.132,.086),vec3f(.15,.171,.063),warm);
    let particles=suspended*(1.-smoothstep(35.,1020.,gap));
    let depth=max(0.,gap*(1.+.29*plume+.06*swell));
    var lagoon=mix(deep,blue,exp(-depth*.0039));
    lagoon=mix(lagoon,green,.67*particles);
    // Pale warm shallows. Mottling follows the real seabed
    // clearance, so the breaks move with the coastline.
    let shoal=warm*(1.-smoothstep(100.,470.,depth))*(1.-.76*suspended);
    let reef=mix(vec3f(.021,.237,.255),vec3f(.089,.611,.47),
        smoothstep(-.22,.41,.72*plume+.24*swell+.14*chop));
    lagoon=mix(lagoon,reef,shoal*.69);
    let silt=deposit.w*(1.-smoothstep(85.,640.,depth));
    let flour=mix(vec3f(.045,.21,.159),vec3f(.135,.394,.465),1.-warm);
    lagoon=mix(lagoon,flour,silt*.67);
    // Open sea dilutes vent water. Turquoise appears along the
    // actual shallow margin, never a contour of the vent map.
    let heat=deposit.y+.033*swell+.04*plume;
    let mineral=mix(vec3f(.012,.455,.353),vec3f(.003,.091,.227),smoothstep(32.,232.,depth));
    let dilution=1.-smoothstep(135.,495.,depth);
    lagoon=mix(lagoon,mineral,smoothstep(.16,.50,heat)*dilution);
    lagoon*=.95+.09*plume+.07*chop;
    return lagoon;
}

// The offline frame has four vec2u words per pixel. The running sum
// occupies [N,3N). The extended reference uses [0,N) and [3N,4N)
// for this subray's depth and native radiance until shadeHorizon.
// Project an axis-aligned cell into the unit square of a destination
// pixel. Each of the three coordinate planes gives two support planes
// through the eye. Across one pixel their signed distances are affine.
// Integrate a single plane exactly: the distribution of x*dx+y*dy over
// the square is trapezoidal, with a quadratic CDF near either extreme.
// The tightest such integral is an upper bound on the isolated cube's
// coverage. Multiple edges and closer occluders may reduce it further.
fn pixelHalfspace(c:vec3f,dx:vec3f,dy:vec3f)->vec3f {
    let a=max(max(abs(dx),abs(dy)),vec3f(1e-10));
    let b=max(min(abs(dx),abs(dy)),vec3f(1e-10));
    let tail=max(vec3f(0.),.5*(a+b)-abs(c));
    let minority=select(.5-abs(c)/a,tail*tail/(2.*a*b),tail<b);
    return select(minority,1.-minority,c>=vec3f(0.));
}
fn cellCoverage(i:u32,p:vec3i)->f32 {
    let centre=vec3f(p-view.cell.xyz)+.5-vec3f(view.phase.xyz)*(1./524288.);
    let signDir=select(vec3f(-1.),vec3f(1.),centre>=vec3f(0.));
    let lo=abs(centre)-.5;
    let hi=lo+1.;
    // With reflected axes a nonnegative near face uses the other
    // axis's far extent. When the near face contains the eye's axis
    // its support plane uses the other near extent instead.
    let a=select(hi.yzx,lo.yzx,lo<vec3f(0.));
    let b=select(hi.zxy,lo.zxy,lo<vec3f(0.));
    let step=2./vec2f(view.size.xy);
    let uv=(vec2f(vec2u(i%view.size.x,i/view.size.x))+.5)*step-1.;
    let d=signDir*(view.forward.xyz+view.right.xyz*uv.x-view.up.xyz*uv.y);
    let dx=signDir*view.right.xyz*step.x;
    let dy=signDir*view.up.xyz*step.y;
    let left=pixelHalfspace(a*d-lo*d.yzx,a*dx-lo*dx.yzx,a*dy-lo*dy.yzx);
    let right=pixelHalfspace(b*d-lo*d.zxy,b*dx-lo*dx.zxy,b*dy-lo*dy.zxy);
    let bound=min(select(vec3f(1.),left,a>vec3f(0.)),select(vec3f(1.),right,b>vec3f(0.)));
    return min(bound.x,min(bound.y,bound.z));
}

fn storeRadiance(i:u32,depth:f32,signal:vec3f) {
    var rgb=signal;
    if SPATIAL_SAMPLES>1u {
        // Integrate shaded radiance before 8-bit packing and game post.
        // History and hit audits are disabled in this survey mode.
        let j=view.size.x*view.size.y+2u*i;
        if view.size.w!=0u {
            rgb+=bitcast<vec3f>(vec3u(pixels[j],pixels[j+1u].x));
        }
        if view.size.w+1u<SPATIAL_SAMPLES {
            pixels[j]=bitcast<vec2u>(rgb.xy);
            pixels[j+1u]=vec2u(bitcast<u32>(rgb.z),0u);
            return;
        }
        rgb/=f32(SPATIAL_SAMPLES);
    }
    pixels[i]=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(pow(max(rgb,vec3f(0.)),vec3f(.454545)),1.)));
}
// Both flat and spherical traversals finish with the same native materials,
// atmosphere, water optics and hit diagnostics.
fn displayRay(i:u32,eye:vec3i,dir:vec3f,ray:vec3i,p:vec3i,face:vec3f,t:f32,
              rawDepth:f32,steps:u32,sea:SeaHit,seaFace:vec3f,peak:i32,
              wet:bool,water:f32,reuse:bool,background:vec3f,baseColor:vec3f) {
    var depth=rawDepth;
    var sky=background;
    var rgb=baseColor;
    if AUDIT_HITS {
        // Emit visible lattice coordinates, signed face, pigment or
        // edit token and water flag before shading and depth projection.
        let k=view.size.x*view.size.y+3u*i;
        let valid=wet || depth>=0.;
        let cell=select(vec3i(0),select(p,sea.cell,wet),valid);
        var normal=face;
        if wet {normal=seaFace;}
        let side=select(0,dot(vec3i(normal),vec3i(1,2,3)),valid);
        pixels[k]=bitcast<vec2u>(cell.xy);
        let token=select(plant,plant&~SEASONAL,EARTH && GAME_EDITS && plant>0);
        pixels[k+1u]=bitcast<vec2u>(vec2i(cell.z,select(0,token,valid && !wet)));
        var info=u32(valid)+u32(wet);
        if !PAGED {
            info|=(min(steps,4095u)<<2u)|(min(auditQueries.x,511u)<<14u)|
                  (min(auditQueries.y,511u)<<23u);
        }
        var normalWord=bitcast<u32>(side);
        if !PAGED {
            normalWord=(normalWord&15u)|(min(auditQueries.z,16383u)<<4u)|
                (min(auditQueries.w,16383u)<<18u);
        }
        pixels[k+2u]=vec2u(normalWord,info);
        if !PAGED {
            // The host can independently walk the *actual* quantized
            // ray. Reconstructing it from a camera matrix on the CPU
            // can perturb grazing intersections by one Q22 unit.
            // Match hit_audit::RAY_COUNT and the allocation in encode.
            let n=view.size.x*view.size.y;
            let span=(n+63u)/64u;
            let slot=i/span;
            let start=slot*span;
            let offset=((slot+view.size.z)*0x9e3779b9u)%min(span,n-start);
            if i==start+offset {
                let j=4u*n+2u*slot;
                pixels[j]=bitcast<vec2u>(ray.xy);
                pixels[j+1u]=vec2u(bitcast<u32>(ray.z),i);
            }
        }
    }
    if GAME_EDITS && !INTEGRATE_MEADOW && (view.origin.w&4)!=0 {
        // Keep the dry hit independent of the animated water depth.
        let k=view.size.x*view.size.y+3u*i;
        let axis=dot(vec3i(abs(face)),vec3i(1,2,3));
        pixels[k]=bitcast<vec2u>(p.xy);
        pixels[k+1u]=bitcast<vec2u>(vec2i(p.z,plant));
        pixels[k+2u]=vec2u(bitcast<u32>(depth),u32(axis)|select(0u,4u,any(face<vec3f(0.))));
    }
    if !GAME_EDITS && (TEMPORAL || DEFER_WATER) && !reuse {
        // Six axis-aligned faces need just three bits. Keep all
        // 29 bits of native pigment, exposure and local sky access.
        let axis=dot(vec3i(abs(face)),vec3i(1,2,3));
        let signBit=select(0,4,any(face<vec3f(0.)));
        let address=4u*i;
        geometry[address]=p.x;geometry[address+1u]=p.y;geometry[address+2u]=p.z;
        geometry[address+3u]=(plant<<3u)|axis|signBit;
    }
    if DEFER_WATER && wet && !sea.submerged {
        // Final pixels have opaque alpha. An unfinished water pixel
        // uses the spare color word for a face axis and crossing count.
        let delta=abs(sea.cell-eye);
        // Store the actual exit axis. Other faces of the same tied
        // crossing can round the floating-point distance differently.
        let token=(u32(delta[sea.axis-1u])<<2u)|sea.axis;
        pixels[i]=vec2u(bitcast<u32>(depth),token);
        if !GAME_EDITS && view.size.w>0u {reports[i]=Report(p,u32(depth>=0.)|(u32(RESUME)<<1u)|(sea.steps<<2u),ray,steps);}
        return;
    }
    if PAGED && depth== -1. && !wet && !sea.submerged {
        // A later page can still cover the sky. Compute daylight
        // only if the whole frame leaves this ray unresolved.
        pixels[i]=bitcast<vec2u>(vec2f(-1.,view.eye.w));
        return;
    }
    // Game Earth hits use atmospheric scattering, independent of
    // background radiance even at the horizon. Misses still need
    // daylight for the sky and underwater transmission window.
    let legacyAir=!(EARTH && ALPINE && GAME_EDITS);
    if HIGHLANDS && (depth<0. || (legacyAir && t>9000.)) {
        sky=daylight(dir,view.eye.xyz);
        if depth== -1. {rgb=sky;}
    }
    let basin=select(96000.,t-water,depth>=0.);
    var transmission=1.;
    if wet && !sea.submerged {transmission=.48*exp(-max(0.,basin)*.025);}
    rgb=shadeSurface(dir,rgb,p,face,t,depth,sky,transmission);
    // Translucent sea over the terrain hit. Keep the rock depth available
    // to the native-cell audit, including through shallow turquoise water.
    if wet {
        let surface=select(eye+vec3i(dir*water),sea.cell,OCEAN);
        let ripple=f32(scalar(surface,6u,64))/4096.;
        let shallow=exp(-basin*.0024);
        let teal=mix(vec3f(.008,.078,.126),vec3f(.018,.58,.47),shallow);
        let fresnel=.04+.42*pow(1.+dir.y,5.);
        let foam=(1.-smoothstep(1.,24.,basin+12.*ripple))*.67;
        let wave=f32(scalar(surface,4u,64))/1024.;
        let normal=normalize(vec3f(.125*ripple,1.,.084*wave));
        let spec=pow(max(0.,dot(reflect(dir,normal),normalize(vec3f(-.94,.55,.13)))),310.);
        let flatSea=mix(teal,vec3f(.21,.44,.69),fresnel)*(.95+.16*ripple+.06*wave)+foam+vec3f(2.3,1.92,1.29)*spec;
        if !OCEAN && !HIGHLANDS {rgb=mix(mix(flatSea,sky,1.-exp(-water*.000006)),rgb,transmission);}
        if HIGHLANDS {
            let sun=view.sunlight.xyz;
            let swell=f32(scalar(surface,9u,64))/32768.;
            let chop=f32(scalar(surface+vec3i(307,71,-62),8u,64))/16384.;
            var facets=normalize(vec3f(.045*ripple+.058*swell,1.,.031*wave+.06*chop));
            var whitecap=0.;
            var gap=basin;
            if GAME_EDITS && surface.y+1440>peak {
                let layer=channelFacet(surface);
                facets=layer.xyz;
                whitecap=layer.w;
            } else if OCEAN {
                gap=shoreGap(surface);
                let layer=waterFacet(surface,seaFace,ripple,wave,swell,chop,gap,contact);
                facets=layer.xyz;
                whitecap=layer.w;
            }
            let sunward=clamp(dot(reflect(dir,facets),sun),0.,1.);
            let glitter=pow(sunward,390.)*.93+.14*pow(sunward,48.);
            var lit=cloudShade(vec3f(surface));
            if GAME_EDITS {lit*=placedVisibility(surface,seaFace,false);}
            let access=lightAt(surface);
            if OCEAN {
                lit=waterSun(surface,eye,sun,access,lit);
            }
            var reflection=mix(vec3f(.025,.143,.36),vec3f(.36,.16,.19),airMass());
            if OCEAN {
                let ray=reflect(dir,facets);
                if REFLECTIONS {
                    // At a grazing facet the neighboring waves mask the
                    // horizon. Approximate their radiance without recursion.
                    reflection=vec3f(.012,.050,.073)*(.22+.78*lit);
                    if !sea.submerged && ray.y>0. {
                        let visibility=smoothstep(0.,.055,ray.y);
                        reflection=mix(reflection,reflectedLight(surface,water,ray),visibility);
                    }
                } else {
                    reflection=waterReflection(surface,ray,reflection,reflectedShore(surface,ray));
                }
            }
            let shelf=select(exp(-basin*.0037),1.-smoothstep(0.,178.,gap),OCEAN);
            var lagoon=mix(vec3f(.008,.059,.111),vec3f(.015,.39,.37),shelf);
            if EARTH {
                lagoon=waterColumn(surface,weather(surface),deposits(surface),swell,chop,gap);
            }
            let angle=select(1.+dir.y,clamp(1.+dot(dir,facets),0.,1.),OCEAN);
            let reflectance=.062+.66*pow(angle,4.);
            let scatter=lagoon*(.99+.06*ripple+.07*swell);
            let clear=mix(scatter,reflection,reflectance);
            var waterColor=(clear+.73*foam)*(.27+.73*lit)*(1.-.39*airMass())+glitter*lit*sunlight();
            if OCEAN {
                let indirect=smoothstep(.08,.67,access.x+.46*access.y);
                let sunlit=.11+.28*indirect+.61*lit;
                let fresnelColor=clear*(.86+.27*facets.x-.18*facets.z+.085*ripple);
                let froth=clamp(whitecap,0.,1.);
                waterColor=mix(fresnelColor,vec3f(.74,.89,.98),froth)
                    *sunlit*(1.-.33*airMass())+glitter*lit*sunlight();
                if REFLECTIONS && !sea.submerged {
                    // Reflected cliffs have already been shaded at their
                    // own hit point, even if the water is in shadow.
                    let local=sunlit*(1.-.33*airMass());
                    let body=scatter*(.86+.27*facets.x-.18*facets.z+.085*ripple);
                    let surfaceColor=mix(body*local,reflection,reflectance);
                    waterColor=mix(surfaceColor,vec3f(.74,.89,.98)*local,froth);
                }
                if sea.submerged {
                    // Internal reflection at glancing angles. Terrain
                    // remains available through the upward window.
                    transmission=smoothstep(.59,.79,dot(dir,facets));
                    waterColor=vec3f(.016,.135,.159)*(.78+.32*facets.z);
                }
            } else {
                let roof=scalar(surface+vec3i(0,4096,0),10u,64);
                waterColor*=1.-.78*smoothstep(-127000.,136000.,f32(roof));
            }
            rgb=mix(atmosphere(waterColor,sky,surface,water),rgb,transmission);
        }
    }
    if OCEAN && sea.submerged {
        let path=select(select(96000.,t,depth>=0.),water,wet);
        rgb=mix(vec3f(.004,.075,.097),rgb,exp(-max(0.,path)*vec3f(.012,.004,.003)));
    }
    let stop=min(select(view.eye.w,t,depth>=0.),select(view.eye.w,water,wet));
    if PAGED {
        // Save linear colour without rounding. a,b,c are unused by the
        // paged rank path, which does not enqueue continuation work.
        work.jobs[i].a=bitcast<u32>(rgb.x);
        work.jobs[i].b=bitcast<u32>(rgb.y);
        work.jobs[i].c=bitcast<u32>(rgb.z);
        let front=select(depth,water*.0625,wet && !sea.submerged);
        pixels[i]=bitcast<vec2u>(vec2f(front,select(stop,-1.,sea.submerged)));
        return;
    }
    if HIGHLANDS && !sea.submerged {
        rgb=displaySky(rgb,dir,select(stop,480000.,!wet && depth== -1.),i);
        rgb=nearAir(rgb,dir,stop);
    }
    if REFLECTIONS && reflectionFailed {depth=-2.;}
    if GAME_EDITS && wet && !sea.submerged {depth=water*.0625;}
    let backFraction=select(petalFraction,0.,wet);
    var residualCoverage=0.;
    var residualWeight=0.;
    if INTEGRATE_MEADOW && meadowFront.x!=0u {
        let axis=vec3u(meadowFront.x&3u)==vec3u(1,2,3);
        let edge=select(vec3i(32000000),vec3i(i32(meadowFront.x>>2u)-1),axis);
        let hit=advance(edge,vec3u(abs(ray)));
        let sign=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
        let front=eye+sign*hit.delta;
        if !wet || hit.t<water {
            let normal= -vec3f(sign)*vec3f(axis);
            let blend=meadowWeight(front);
            petalFraction=0.;
            var native=frontShoot(front,normal,hit.t,sky);
            native=nearAir(displaySky(native,dir,hit.t,i),dir,hit.t);
            rgb=mix(native,rgb,blend);
            // Reprojection follows the weighted disparity. A far
            // background cannot drag a nearly opaque flower with it.
            let back=select(view.eye.w,depth*16.,depth>0.);
            depth=.0625/mix(1./hit.t,1./back,blend);
            residualWeight=1.-blend;
            if AA_MODE>=AA_STABLE {residualCoverage=cellCoverage(i,front);}
        }
    }
    if SPATIAL_SAMPLES>1u && !PAGED && view.right.w!=0. {
        // The local horizon is dispatched for this subray. Do not
        // quantize its native fallback or add its sky contribution yet.
        pixels[i]=bitcast<vec2u>(vec2f(depth,rgb.r));
        pixels[3u*view.size.x*view.size.y+i]=bitcast<vec2u>(rgb.gb);
        return;
    }
    // An Adaptive meadow reset has a full set of current taps. Save
    // them in the existing sample plane until the spatial pass finishes.
    if AA_MODE>=AA_STABLE && (denseTemporal() || view.cell.w>1 ||
       (INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE && view.cell.w==1)) && (view.phase.w&(1<<17u))==0 {
        var coverage=1.;
        if !wet && depth>=0. {
            coverage=cellCoverage(i,p);
        }
        if INTEGRATE_MEADOW {coverage=mix(coverage,residualCoverage,residualWeight);}
        if INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE {
            // A tap that already covers several columns needs less
            // reconstruction. Use the same front/back weights as colour.
            let filtered=mix(backFraction,petalFraction,residualWeight);
            coverage=mix(coverage,1.,filtered);
        }
        let j=select(i/u32(view.cell.w),i,denseTemporal() || pairedTaps());
        let color=pow(max(rgb,vec3f(0.)),vec3f(.454545));
        pixels[view.size.x*view.size.y+j]=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(color,coverage)));
    } else if denseTemporal() {
        storeRadiance(view.size.x*view.size.y+i,depth,rgb);
    } else if INTERLEAVED && view.cell.w>1 {
        // Each row has one measured column per stride and measured
        // rows are separated by at least one complete row. Consequently
        // i / stride is unique even at odd image sizes.
        storeRadiance(view.size.x*view.size.y+i/u32(view.cell.w),depth,rgb);
    } else {
        storeRadiance(i,depth,rgb);
    }
    if !GAME_EDITS && view.size.w>0u && !REFLECTIONS {reports[i]=Report(p,u32(depth>=0.)|(u32(RESUME)<<1u)|(sea.steps<<2u),ray,steps);}
}


// Shelter, light shafts and valley weather depend on the eye and
// the nearest 270 m, never the climate at a remote page boundary.
fn nearAir(input:vec3f,dir:vec3f,stop:f32)->vec3f {
    var rgb=input;
    // Integrate locally scattered light from the openings volume to
    // the first visible surface. The last slab is clipped continuously.
    // At an open-air camera the shelter weight goes to zero.
    if HIGHLANDS {
        let atEye=lightAt(view.cell.xyz);
        let shelter=1.-smoothstep(.11,.84,atEye.x);
        if shelter>0. {
            let range=min(96000.,stop);
            let forward=max(0.,dot(dir,view.sunlight.xyz));
            let beam=sunlight()*(.49+2.15*pow(forward,8.));
            var sum=vec3f(0.);
            var weight=1.;
            for(var k=0;k<5;k++) {
                let span=clamp(range-864.*f32(k),0.,864.);
                if span<=0. {break;}
                let at=vec3i(view.eye.xyz+dir*(864.*f32(k)+.5*span));
                let light=lightAt(at);
                let shaft=light.z*smoothstep(.18,.99,.77*light.x+.55*light.y);
                let source=vec3f(.049,.119,.205)*light.y+beam*shaft;
                let fraction=span*.000038*shelter;
                sum+=weight*fraction*source;
                weight*=1.-fraction;
            }
            // Adapt to dim chambers without blowing out a bright entrance.
            let dark=shelter*(1.-smoothstep(.06,.67,atEye.y));
            let luma=dot(rgb,vec3f(.2126,.7152,.0722));
            rgb*=1.+1.22*dark/(1.+12.*luma);
            rgb=weight*rgb+sum;
        }
        var mist=smoothstep(.48,.78,view.sunlight.w)*(.33+.67*max(airMass(),overcast()));
        if EARTH && view.sunlight.w>0. {
            let humidity=weather(view.cell.xyz).y;
            mist=max(mist,.32*smoothstep(.62,.94,humidity)*smoothstep(.1,.49,view.sunlight.w));
        }
        // A resolved weather volume already integrates extinction up
        // to the nearest hit. A second column over the resulting colour
        // would let water below an opaque cloud change its silhouette.
        if mist>0. && (!WORLD_WEATHER || view.solver[1].w<=0.) {
            rgb=valleyMist(rgb,dir,stop,mist*(1.-shelter));
            if overcast()>0. {
                rgb=squall(rgb,dir,stop,overcast()*(1.-shelter));
            }
        }
    }
    return rgb;
}

// This pass runs once, bound to the page containing the camera.
// It sees only the winning native ray, including on the curved chart.
@compute @workgroup_size(8,8)
fn resolveFlight(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=view.size.xy) {return;}
    let i=id.x+id.y*view.size.x;
    let sample=bitcast<vec2f>(pixels[i]);
    var rgb=bitcast<vec3f>(vec3u(work.jobs[i].a,work.jobs[i].b,work.jobs[i].c));
    if sample.y>=0. {
        let dir=pixelDir(id.xy);
        if sample.x== -1. {rgb=daylight(dir,view.eye.xyz);}
        rgb=displaySky(rgb,dir,select(sample.y,480000.,sample.x== -1.),i);
        rgb=nearAir(rgb,dir,sample.y);
    }
    pixels[i]=vec2u(bitcast<u32>(sample.x),pack4x8unorm(vec4f(pow(max(rgb,vec3f(0.)),vec3f(.454545)),1.)));
}

// Sparse authored scenes have an exact all-air base. One traversal of the
// native edit BVH suffices, with no procedural grid or sea-plane queries.
@compute @workgroup_size(8,8)
fn traceAuthored(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=view.size.xy) {return;}
    let dir=pixelDir(id.xy);
    let sky=daylight(dir,view.eye.xyz);
    let ray=vec3i(round(dir*4194304.));
    let d=vec3u(abs(ray));
    let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
    let eye=startRay(d,sg);
    let immersed=(reports[EDIT_ROOT].hit&WET)!=0u && (editAt(eye)&WET)!=0u;
    let hit=editRay(eye,sg,d,select(PLACED|WET,PLACED,immersed),32000000);
    var rgb=sky;
    var depth=-1.;
    if hit.t<=min(view.eye.w,view.forward.w*16.) {
        let p=eye+sg*hit.delta;
        let face=hitFace(hit.delta,d,sg);
        let code=editAt(p);
        depth=hit.t*.0625;
        if (code&WET)!=0u {
            let reflection=daylight(reflect(dir,face),vec3f(p));
            let fresnel=.055+.92*pow(1.-abs(dot(dir,face)),5.);
            let water=vec3f(.02,.165,.194)*(.74+.26*face.y);
            rgb=atmosphere(mix(water,reflection,fresnel),sky,p,hit.t);
        } else {
            rgb=placedColor(code&15u,p,face,hit.t,sky,false,placedVisibility(p,face,true),vec2f(-1.));
        }
    }
    if immersed {
        // Stop attenuation exactly where this connected water layer ends.
        // Empty worlds have no implicit global sea level. A ceiling, side
        // wall, or a dry cell in a tank can terminate the same wet run.
        var edge=vec3i(0);
        var path=min(hit.t,view.forward.w*16.);
        loop {
            let crossing=advance(edge,d);
            if crossing.t>=path {break;}
            if (editAt(eye+sg*crossing.delta)&WET)==0u {
                path=crossing.t;
                break;
            }
            edge=crossing.delta;
        }
        rgb=mix(vec3f(.004,.075,.097),rgb,exp(-path*vec3f(.012,.004,.003)));
    }
    pixels[id.x+id.y*view.size.x]=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(pow(max(rgb,vec3f(0.)),vec3f(.454545)),1.)));
}
