override PAGED:bool=false;
override SPHERICAL:bool=false;
override AUDIT_HITS:bool=false;
override EARTH:bool=false;
override HIGHLANDS:bool=false;
override CURVE:i32=0;
override WILD:bool=false;
struct View {
    eye:vec4f,forward:vec4f,right:vec4f,up:vec4f,
    size:vec4u,origin:vec4i,sunlight:vec4f,drift:vec4f,
    weather:vec4f,shadow:vec4f,crowns:array<vec4i,128>,
}
override SPLIT:u32=0u;
override AUTO_SPLIT:bool=false;
override RESUME:bool=false;
struct Work {q:vec3i,pixel:u32}
struct Queue {count:atomic<u32>,demand:array<atomic<u32>,32>,jobs:array<Work>}
@group(0) @binding(6) var<storage,read_write> geometry:array<vec4i>;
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
        return (vec4i(bits)&vec4i(2*a-1))-a;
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
    let n=1i<<k;
    let q=p>>vec3u(k);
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
var<workgroup> sites:array<i32,64>;
var<workgroup> siteCount:atomic<u32>;
var<workgroup> coverBits:atomic<u32>;
var<workgroup> rockBits:array<atomic<u32>,2>;
var<workgroup> grove:array<atomic<u32>,32>;
var<workgroup> stemBits:array<atomic<u32>,2>;
fn stemCache()->bool {return HIGHLANDS && GAME_EDITS && TREES && EARTH && PACKED;}
fn strideWords()->i32 {return select(63,select(71,97+2*i32(stemCache()),HIGHLANDS),TREES);}
fn treeIndex(c:vec3i)->i32 {return dot(c&vec3i(3),vec3i(1,16,4));}
// Two vertically adjacent planting sites occupy each byte. An odd layer
// and its lower neighbor share a word. Read it once for native traversal
// and sunlight. An even layer may straddle two 64 m allocations.
fn pairWord(c:vec3i,slot:i32)->u32 {
    let i=treeIndex(c);
    let addr=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot+63;
    return u32(bricks[addr+(i&15)+((i>>1)&16)]);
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
// At the same XZ, an upper site requires a solid base precisely
// where the site below requires air. At most one of them can grow.
fn siteSeed(cell:vec3i,k:u32)->u32 {
    let column=select(cell,vec3i(cell.x,0,cell.z),HIGHLANDS);
    let h=hash(column,19u+k);
    // In humid woods young trees compete for gaps otherwise occupied
    // by shrubs. Use a column-wide draw to keep vertical sites exclusive.
    if EARTH && HIGHLANDS && ((h>>8u)&15u)<4u {
        let habitat=weather(column*256);
        if habitat.y>.54+.014*f32((h>>20u)&15u) && habitat.x>.19 {
            return h|2048u|(1u<<17u);
        }
    }
    return h;
}
fn poleSite(h:u32,cell:vec3i)->bool {
    if !EARTH || ((h>>8u)&15u)<4u || ((h&48u)!=0u && (h&0x80008u)!=0u) {return false;}
    let site=weather(cell*256);
    let sparse=site.y<.55+.012*f32((h>>16u)&15u);
    return (sparse || (h&0x80038u)==0u) && site.x<.40+.011*f32((h>>20u)&15u);
}
// Nonuniform, disjoint crown ownership. The 64 m border stays fixed so
// the tile's signed air and overhead crown certificates are unchanged.
// Cut spacing >=112, signed displacement <=63, inverse within one site.
struct Stand {key:vec2i,lo:vec2i,hi:vec2i}
fn standEdge(i:i32,h:u32)->i32 {
    let limit=16*min(i,8-i);
    return 128*i+clamp(2*i32(h&63u)-63,-limit,limit);
}
fn standStrip(x:i32,h:u32)->i32 {
    let i=x>>7u;
    return i-i32(x<standEdge(i,h))+i32(x>=standEdge(i+1,h));
}
fn standBounds(tile:vec2i,v:vec2i,inverse:bool)->Stand {
    let h=hash(vec3i(tile.x,-1,tile.y),333u);
    let swap=(h&256u)!=0u;
    let uv=select(v,v.yx,swap);
    var row=uv.y;
    if inverse {row=standStrip(uv.y,h);}
    let j=hash(vec3i(tile.x,row,tile.y),333u);
    var col=uv.x;
    if inverse {col=standStrip(uv.x,j);}
    let lo=vec2i(standEdge(col,j),standEdge(row,h));
    let hi=vec2i(standEdge(col+1,j),standEdge(row+1,h));
    return Stand(tile*8+select(vec2i(col,row),vec2i(row,col),swap),
        tile*1024+select(lo,lo.yx,swap),tile*1024+select(hi,hi.yx,swap)-1);
}
fn standAt(xz:vec2i)->Stand {
    if EARTH && HIGHLANDS {return standBounds(xz>>vec2u(10),xz&vec2i(1023),true);}
    let key=xz>>vec2u(7);
    return Stand(key,key*128,key*128+127);
}
fn standCell(site:Stand,y:i32)->vec3i {
    return vec3i(site.key.x>>1u,y,site.key.y>>1u);
}
fn standIndex(site:Stand)->u32 {
    return u32((site.key.x&1)+2*(site.key.y&1));
}
// The inverse query already located the exact rectangle. Reuse it
// during traversal and shading instead of reconstructing both cuts.
fn rootInStand(h:u32,cell:vec3i,site:Stand)->vec2i {
    let small=((h>>8u)&15u)<3u;
    let wide=((h>>8u)&15u)>=4u && (h&0xfe000u)>15u*8192u;
    let radius=select(select(select(40,17,small),55,wide),23,poleSite(h,cell));
    let lo=max(vec2i(0),site.lo+radius-cell.xz*256);
    let hi=min(vec2i(256),site.hi+1-radius-cell.xz*256);
    let v=vec2u(h,(h>>17u)|(h<<15u));
    return lo+vec2i(v%vec2u(hi-lo));
}
fn placedRoot(h:u32,k:u32,cell:vec3i,site:Stand)->vec2i {
    if EARTH && HIGHLANDS {return rootInStand(h,cell,site);}
    return rootXZ(h,k,cell);
}
fn rootXZ(h:u32,k:u32,cell:vec3i)->vec2i {
    // Shrub and short sapling models have a smaller footprint, so
    // they can use a wider range without crossing a site boundary.
    let small=HIGHLANDS && ((h>>8u)&15u)<3u;
    if EARTH && HIGHLANDS {
        let key=cell.xz*2+vec2i(i32(k&1u),i32(k>>1u));
        let site=standBounds(key>>vec2u(3),key&vec2i(7),false);
        return rootInStand(h,cell,site);
    }
    let offsets=select(41+vec2i(i32(h%46u),i32((h>>7u)%46u)),
                       18+vec2i(i32(h%92u),i32((h>>7u)%92u)),small);
    return offsets+128*vec2i(i32(k&1u),i32(k>>1u));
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
var<workgroup> strata:array<i32,8>;
var<workgroup> stencil:array<vec4i,8>;
fn sculpt(tile:vec3i,f:vec3i,lane:i32)->vec3i {
    if lane<8 {
        let ip=tile+((vec3i(lane)>>vec3u(0,1,2))&vec3i(1));
        let i=index3(ip);
        let v=vertex(i);
        let q=ip-view.origin.xyz;
        let d=select(vec3i(0),vec3i(1,50625,225),(q>vec3i(0))&(q<vec3i(224,GRID_LAYERS-1,224)));
        let sums=vec3i(vertex(i-d.x)+vertex(i+d.x),vertex(i-d.y)+vertex(i+d.y),vertex(i-d.z)+vertex(i+d.z));
        let delta=vec3i(vertex(i+d.x)-vertex(i-d.x),vertex(i+d.y)-vertex(i-d.y),vertex(i+d.z)-vertex(i-d.z));
        let slope=abs(delta.x)+abs(delta.z)-abs(delta.y);
        strata[lane]=clamp((slope+40)>>2u,0,64);
        stencil[lane]=vec4i(sums-2*v,v);
    }
    workgroupBarrier();
    var total=0;
    var base=0;
    var cliff=0;
    var lo=32767;
    var hi=-32768;
    let influence=f*(4-f);
    for(var j=0;j<8;j++){
        let bit=(vec3i(j)>>vec3u(0,1,2))&vec3i(1);
        let w=select(4-f,f,bit==vec3i(1));
        let weight=w.x*w.y*w.z;
        cliff+=weight*strata[j];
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
    return vec3i(clamp(corrected,start-CURVE,start+CURVE),8*max(0,hi)-14,cliff>>6u);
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
    if HIGHLANDS {
        let shape=sculpt(base,(p-base*1024)>>vec3u(8),j);
        value64=shape.x*256;
        ceiling=shape.y;
        cliff=shape.z;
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
        let addr=start+strideWords()*tileSlot(tile);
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
                       !holdsSoil(lo,hi,31u<<19u) {
                        band=0;
                    } else {
                        atomicOr(&stemBits[j/32],1u<<u32(j%32));
                    }
                }
                if HIGHLANDS && any(max(lo,hi)>vec4i(-14-band/256)) {
                    atomicOr(&rockBits[j/32],1u<<u32(j%32));
                }
                let floorSite=any(lo>vec4i(14)) && any(hi<vec4i(-14));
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
            if stemCache() && j<2 {bricks[addr+97+j]=i32(atomicLoad(&stemBits[j]));}
            if HIGHLANDS && j<2 {bricks[addr+95+j]=i32(atomicLoad(&rockBits[j]));}
            if j<select(8,32,HIGHLANDS) {bricks[addr+63+j]=i32(atomicLoad(&grove[j]));}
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

// One candidate per 8 x 16 x 8 m cell. Upright models need rock
// at the base and air above it. Hanging deposits reverse this test.
// Root columns have a fixed orientation across every vertical layer.
fn habitat(cell:vec3i,lo:vec4i,hi:vec4i,k:u32)->u32 {
    let h=siteSeed(cell,k);
    let root=rootXZ(h,k,cell);
    let a=min(root.x,root.y);
    let b=max(root.x,root.y);
    let weights=vec4i(256-b,select(0,b-a,root.x>=root.y),select(0,b-a,root.y>root.x),a);
    let seed=cell*256+vec3i(root.x,0,root.y);
    // Half the wide shrub sites look up instead of down. The
    // orientation stays fixed through the entire XZ column.
    if HIGHLANDS && ((h>>8u)&15u)==3u && (h&32u)!=0u {
        if cell.y== -6 || dot(lo,weights)> -3776 || dot(hi,weights)<=3776 {return 0u;}
        return select(0u,86u,rainfall(seed)>= -.15);
    }
    if dot(lo,weights)<=3776 || dot(hi,weights)> -3776 {return 0u;}
    // Test the horizontal derivative against the vertical change.
    // This rejects sheer faces even when a column straddles solid rock.
    let slope=abs(lo.y+lo.w-lo.x-lo.z)+abs(lo.z+lo.w-lo.x-lo.y);
    if 128*slope>dot(lo-hi,weights) {return 0u;}
    let wet=rainfall(seed);
    var family=1u;
    if HIGHLANDS {
        // Two scales of shelter produce groves, open meadows, and a
        // broken treeline. Sample in three dimensions at the root.
        let area=scalar(seed+vec3i(711,1179,5513),11u,64);
        let grove=scalar(seed+vec3i(853,198,738),9u,64);
        let shelter=f32(area)/131072.+.65*f32(grove)/32768.;
        let alpine=max(0.,f32(cell.y-9))*36.;
        var chance=145.+206.*wet+234.*shelter-alpine;
        let warmth=weather(seed).x;
        if EARTH {
            if warmth>.68 && cell.y> -5 && cell.y<=6 && weather(seed).y+.09*shelter<.12 {return 0u;}
            let exposure=max(0.,f32(cell.y)-6.-108.*warmth);
            let tundra=max(0.,.19-warmth)*1800.;
            // Drought and frost open gaps even in otherwise sheltered
            // stands. Keep the same ecological thresholds in habitat.rs.
            chance=65.+574.*wet+688.*shelter+129.*max(0.,warmth-.46)-19.*exposure-tundra;
            let gaps=f32(scalar(seed+vec3i(107,65,3047),9u,64))/32768.;
            let humid=clamp((weather(seed).y-.56)*4.,0.,1.);
            let recruit=humid*clamp(warmth*6.-.65,0.,1.);
            let nursery=236.+84.*wet+95.*gaps-19.*exposure-tundra;
            chance=min(max(chance,recruit*nursery),182.+clamp(wet*135.,0.,61.)+67.*gaps+46.*recruit);
        }
        let roll=(h>>8u)&15u;
        let draw=f32(h>>24u);
        if cell.y== -6 {
            if draw>176.+96.*shelter {return 0u;}
        } else if EARTH && (warmth<.10 || f32(cell.y)>18.+108.*warmth) {
            if roll>=3u || draw>104.+162.*wet+76.*shelter {return 0u;}
        } else if EARTH && roll<3u && wet> -.285 && shelter<.28 {
            // Retain an ordinary ground site for the meadow.
        } else if wet< -.20 && (!EARTH || warmth>.54) {
            let small=roll<3u;
            var density=select(select(42.,107.,small),select(24.,78.,small),EARTH);
            if EARTH {density-=clamp(-wet-.27,0.,.24)*420.;}
            if roll==3u || cell.y>6 || draw>density+47.*shelter {return 0u;}
            family=select(107u,86u,small);
        } else {
            // Palms exclude h&3 == 0. Reuse those broad, non-palm sites
            // for flowering shrubs along the dry edges of the groves.
            if roll>=4u && (h&3u)==0u && cell.y>= -4 && cell.y<=9 &&
                (!EARTH || weather(seed).y<.59) && wet<.32 && shelter<.06 && draw<204.+60.*shelter {
                family=86u;
            } else if draw>chance && !(roll<2u && draw<201.+84.*wet) {return 0u;}
            if cell.y<3 && roll>=4u && (!EARTH || cell.y<= -4 || (h&192u)==0u) {
                let heat=(.5-weather(seed).x)+.76*f32(scalar(seed+vec3i(817,-3001,2000),15u,64))/2097152.;
                let coast=f32(cell.y+5)*.039;
                if heat+coast<.035+.24*wet+.12*shelter && (h&3u)!=0u && (!EARTH || weather(seed).x>.72) {family=86u;}
            }
        }
    } else if wet< -.18 || f32(h>>24u)>168.+300.*wet {return 0u;}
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
                return select(0u,107u,cell.y!= -6 && ((h>>8u)&15u)<3u && roof>48*65536 && wet> -.15);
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
fn plantKind(h:u32,cell:vec3i,code:u32)->i32 {
    let kind=select(i32((h>>14u)&3u),i32((h>>14u)&1u),cell.y>=8);
    if !HIGHLANDS {return kind;}
    let roll=(h>>8u)&15u;
    // The low shore occupies [-96,-80) m. Grass starts above
    // the ordinary swash line, while rocks extend into the surf.
    if cell.y== -6 {
        if rootLift(code)<54 {return 37+i32((h>>22u)&1u);}
        let base=select(select(30,32,rootLift(code)>=126 && roll>=9u),28,roll<3u || poleSite(h,cell));
        return base+i32((h>>22u)&1u);
    }
    if poleSite(h,cell) {
        if code>=86u {return 24+i32((h>>22u)&1u);}

        return 51+i32((h>>22u)&1u);
    }
    let conifer=cell.y>=8 || kind<2;
    if code>=86u {
        var base=select(16,18,code>=107u)+select(0,4,roll<4u);
        if code<107u && roll<3u {base=24;}
        if code<107u && roll>=4u && (h&3u)==0u {return 42+((i32(roll)-4)>>2u);}
        if code>=107u && roll>=4u && roll<9u {base=26;}
        return base+i32((h>>22u)&1u);
    }
    if EARTH && roll<3u && (h&7u)!=0u {
        let site=weather(cell*256);
        let temp=site.x-.0064*f32(max(0,cell.y+4));
        if temp<.17 {return 15;}
        if temp<.36 {return 36;}
        if site.y<.49 {return 34;}
        return select(12,35,site.y<.70);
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
        let local=weather(cell*256);
        // Level 10 reads signed terrain controls. Use the same hashed
        // 128 m habitat noise as the CPU for root cohorts.
        let soil=f32(scalar(cell*256+vec3i(913,777,117),11u,64))/131072.;
        let age=f32((h>>13u)&127u)/128.;
        let vigor=local.y+.28*soil+.54*age-.32;
        let summer=local.x+.13*soil;
        let mature=vigor>.51-.14*clamp(5.*(local.y-.55),0.,1.) && local.y>.40 && age>.12;
        if summer<.26+.0056*f32(cell.y)+.24*f32((h>>14u)&3u)/3. {
            if mature {
                let form=i32(h&7u);
                if form<3 {return 48;}
                if form<6 {return 54+form;}
                return select(60,58,age<.55);
            }
            if vigor<.31 {return 41;}
            if vigor<.55 {return select(40,1,(h&8u)!=0u);}
            return select(0,39,(h&8u)!=0u);
        }
        if summer>.64 && local.y+.15*soil<.46 && age>.18 {return 8;}
        if mature && local.y+.18*soil>.61 && (h&0x60u)!=0u {
            return 53+2*i32(summer>.58)+i32((h>>22u)&1u);
        }
        if mature && (h&128u)!=0u {return select(49,50,local.y>.70 && summer>.51);}
        if mature {return select(select(45,46,vigor<.78),47,summer>.72 && (h&4u)!=0u);}
        if summer>.72 && vigor>.72 && (h&4u)!=0u {return 4;}
        if age<.09 || vigor<.32 {return 7;}
        if age<.18 || vigor<.51 {return 5;}
        return select(2,3,vigor<.72);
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
    for(var i=0;i<7;i++) {
        if high==low+1u {break;}
        let code=(low+high)/2u;
        let y=rootLift(code)+select(0,99,hanging);
        let mx=max(max(r.x,r.y),y);
        let mn=min(min(r.x,r.y),y);
        let md=r.x+r.y+y-mx-mn;
        let first=select(select(lo.z,hi.x,mx==y),lo.y,mx==r.x);
        let second=select(select(hi.z,lo.w,mn==y),hi.y,mn==r.y);
        var d=lo.x*(256-mx)+first*(mx-md)+second*(md-mn)+hi.w*mn;
        if d<=3776 && d> -3528 {
            let p=cell*256+vec3i(r.x,y,r.y);
            d+=scalar(p,7u,16)+scalar(p,6u,16)+scalar(p,5u,16)+scalar(p,4u,8)+scalar(p,3u,8);
        }
        if (d>0)!=hanging {low=code;}else{high=code;}
    }
    if cell.y== -6 {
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
fn plantAt(p:vec3i,k:u32,sg:vec3i,code:u32,cell:vec3i,site:Stand) {
    let h=siteSeed(cell,k);
    let root=placedRoot(h,k,cell,site);
    let local=p-cell*256;
    let offset=local.xz-root;
    let rot=select(offset,offset.yx,(h&65536u)!=0u);
    let xz=rot*select(vec2i(1),vec2i(-1),(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u))+56;
    let lift=rootLift(code);
    let u=vec3i(xz.x,local.y-lift,xz.y);
    let kind=plantKind(h,cell,code);
    var excess=max(-u,u-vec3i(111,223,111));
    if HIGHLANDS {
        var bounds=modelBounds(kind);
        if GAME_EDITS && view.shadow.w>0. {
            // Exact top of the surviving atlas instance. Hash collisions
            // fall through to the unmodified atlas and point edit walk.
            let base=cell*256+vec3i(root.x,lift,root.y);
            let slot=(u32(base.x)*73u+u32(base.z)*37u)&127u;
            let entry=view.crowns[slot];
            if entry.w>0 && all(entry.xyz==base) {bounds.y=min(bounds.y,entry.w-1);}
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
        plant=select(i32(cellWord),0,(cellWord>>31u)!=0u);
        treeStep=min(end,vec3i(i32((cellWord>>(2u*octant))&3u)));
    }
}
// The high bit in the terrain tag reserves empty air above a
// potentially occupied brick. There is no rock allocation for this tile.

fn siteMask(c:vec3i)->u32 {
    let slot=tileSlot(index3(c>>vec3u(2)));
    if slot<0 {return 0u;}
    return treeMask(c,slot);
}
fn rootLayers(c:vec3i,i:i32,b:i32)->vec2u {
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
// The ownership cut moves less than 64 cells in either direction.
// A full 16 m column only needs its own roots and eight neighbours.
// Every site remains inside its original 64 m tile.
fn wooded(p:vec3i,index:i32,b:i32)->bool {
    if !EARTH || !HIGHLANDS {return true;}
    var flags=treeColumns(b);
    if (p.y&1023)<256 {flags|=treeColumns(tileSlot(index-50625));}
    let c=vec2u((p.xz>>vec2u(8))&vec2i(3));
    let cols=(7u<<c.x)>>1u;
    return ((flags|(flags>>4u)|(flags<<4u)) & ((cols&15u)<<(4u*c.y)))!=0u;
}
struct Proof {g:vec3i,budget:i32,reverse:vec3i,limit:i32}
// Native ground cover. A stem must have a path to a solid voxel through
// a continuous band of air. Soil color never substitutes for a flower.
// Keep the integer recipe synchronized with highlands_shoots.rs.
const TURF_BAND=9984;
const SHOOT=536870912;
fn coverBand(y:i32)->i32 {
    return select(0,TURF_BAND,EARTH && GAME_EDITS && HIGHLANDS && PACKED && TREES && y>= -1536 && y<32768);
}
fn soilColumn(p:vec3i)->i32 {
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
    if v>3776 || v<= -3776-TURF_BAND {return v;}
    v+=scalar(p,7u,16)+scalar(p,6u,16);
    if v>704 || v<= -704-TURF_BAND {return v;}
    return v+scalar(p,5u,16)+scalar(p,4u,8)+scalar(p,3u,8);
}
fn coverClimate(p:vec3i)->vec2i {
    let c=(p.xz>>vec2u(13))-(view.origin.xz>>vec2u(3));
    let i=climateFirst()+c.x+30*c.y;
    let f=(p.xz&vec2i(8191))>>vec2u(5);
    let u=vec4u(grid[i],grid[i+1],grid[i+30],grid[i+31]);
    let w=vec4i(256-f.x,f.x,256-f.x,f.x)*vec4i(256-f.y,256-f.y,f.y,f.y);
    return vec2i(dot(w,vec4i((u>>vec4u(8))&vec4u(255))),dot(w,vec4i(u>>vec4u(24))))>>vec2u(16);
}
var<private> stemLimit:i32;
// Terrain gradient from the eight signed 16 m controls. Compare
// horizontal and vertical change in the same units. Individual roots
// differ in how much slope they tolerate. A new layer can suppress a
// tip, but the stalk must also pass every layer back to its root.
fn holdsSoil(lo:vec4i,hi:vec4i,site:u32)->bool {
    let sum=lo+hi;
    let sx=abs(sum.y+sum.w-sum.x-sum.z);
    let sz=abs(sum.z+sum.w-sum.x-sum.y);
    let normal=dot(lo-hi,vec4i(1));
    let tolerance=13+i32((site>>19u)&31u);
    return normal>0 && 32*max(sx,sz)+13*min(sx,sz)<normal*tolerance;
}
fn underlyingSoil(p:vec3i,site:u32)->bool {
    let slot=tileSlot(index3(p>>vec3u(10)));
    if slot<0 {return false;}
    let base=slotHeader()+2+bricks[slotHeader()+1]+strideWords()*slot;
    let i=dot((p>>vec3u(8))&vec3i(3),vec3i(1,25,5));
    let lo=vec4i(packedDensity(base,i),packedDensity(base,i+1),
                 packedDensity(base,i+5),packedDensity(base,i+6));
    let hi=vec4i(packedDensity(base,i+25),packedDensity(base,i+26),
                 packedDensity(base,i+30),packedDensity(base,i+31));
    return holdsSoil(lo,hi,site);
}
fn coverPigment(p:vec3i,density:i32,vertical:i32,lo:vec4i,hi:vec4i)->i32 {
    if p.y<= -1440 {return 0;}
    let col=vec3i(p.x,0,p.z);
    let h=hash(col,271u);
    let site=hash(col>>vec3u(2),272u);
    // Holes, clumps and different stem heights at 6.25 cm spacing.
    let draw=i32(h&255u);
    if draw>=225 || !holdsSoil(lo,hi,site) {return 0;}
    let air=coverClimate(p);
    if air.y<26 || air.x<18 {return 0;}
    // The thermal index cools with altitude. A shoot can only have
    // a smaller admissible footprint higher up its own column.
    stemLimit=TURF_BAND;
    let thermal=air.x-max(0,p.y+1120)/157;
    if thermal<10 || draw>=min(225,thermal*5) {return 0;}
    stemLimit=0;
    let growth=scalar(col+vec3i(853,198,738),9u,64)>>8u;
    let tuft=scalar(col+vec3i(109,41,57),5u,64)>>5u;
    let stand=scalar(col+vec3i(711,1179,5513),11u,64)>>10u;
    let rain=air.y+growth/3+tuft/3;
    // Open gaps can support a dense flush of stems and taller
    // flower heads. No colour is painted onto bare ground.
    let opening=clamp((-stand-growth/2-18)*3,0,154);
    let flush=min(air.y-40,206-air.y)*5;
    let colony=min(opening,max(0,flush));
    let cover=clamp(27+rain+tuft+stand/3+colony/2+i32(site&63u),0,225);
    if draw>=cover || rain<31 {return 0;}
    var height=2+i32((h>>8u)&3u)+clamp((rain+tuft-54)/33,0,5);
    // Seed heads form colonies with ragged margins among the grasses.
    let rosette=i32((site>>8u)&255u)<min(flush,clamp(24-growth-stand-tuft+colony,0,236));
    let f=(p.xz&vec2i(3))-1-vec2i((vec2u(site)>>vec2u(16,17))&vec2u(1));
    let centre=all(f==vec2i(0));
    // Wet swales favour slender flower spikes, dry banks open low
    // radial discs. Shape uses only XZ so an entire stalk agrees.
    let spike=rain+stand/4>102+i32((site>>24u)&127u) && (site&64u)==0u;
    let radius=select(select(1,2,(site&0x4000u)!=0u),0,spike);
    let petals=rosette && dot(f,f)<=radius;
    if petals {
        height=min(11,6+i32((site>>20u)&3u)+clamp((rain-79)/40,0,2)+i32(centre)+2*i32(spike)+colony/54);
    } else if rain>145 {
        // Leaf fans in the wettest clumps, taller along the midrib.
        height=min(11,height+select(0,2,select(f.x,f.y,(site&4u)!=0u)==0));
    }
    let reach=height*896;
    stemLimit=reach;
    if density<= -reach {return 0;}
    // The maximum derivative of the residual is 31+31+31+15+15.
    // If every intervening vertical edge increases toward rock, then
    // all intervening air cells also pass the same occupancy threshold.
    let n=min(18,min(p.y&255,p.y+1440));
    var anchored=density+n*(vertical-123)>0;
    if !anchored && n==18 && vertical>123 {
        // This column increases strictly downwards. The final
        // endpoint decides whether any of the 18 samples is rock.
        if soilColumn(p-vec3i(0,18,0))<=0 {return 0;}
        anchored=true;
    }
    if !anchored || (reports[EDIT_ROOT].hit&CUT)!=0u {
        var found=false;
        for(var j=1;j<=18;j++){
            let cell=p-vec3i(0,j,0);
            if cell.y< -1440 {return 0;}
            let soil=soilColumn(cell);
            if soil<= -reach {return 0;}
            if (reports[EDIT_ROOT].hit&CUT)!=0u && (editAt(cell)&CUT)!=0u {return 0;}
            if soil>0 {
                if j>(p.y&255)+1 && !underlyingSoil(cell+vec3i(0,1,0),site) {
                    stemLimit=TURF_BAND;
                    return 0;
                }
                found=true;break;
            }
        }
        if !found {return 0;}
    }
    let tip=petals && density<=select(select(1420,1920,centre),3640,spike)+colony*5-reach && thermal>24 && thermal<225;
    let rise=1+(-density)/896;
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
    if tip {
        // Warm, dry colonies favor poppies and asters. Cool moist
        // swales favor bellflowers and heather. Pale seed heads persist.
        let niche=rain+tuft/2-thermal/4+i32(site>>28u);
        pigment=select(vec3i(183,13,2),vec3i(243,88,3),stand+tuft> -16);
        if niche>64 {pigment=vec3i(246,170,15);}
        if niche>88 {pigment=select(vec3i(48,19,132),vec3i(113,52,164),growth> -16);}
        if thermal<79 {pigment=vec3i(157,18,54);}
        if (site>>28u)==0u || niche>135 {pigment=vec3i(218,204,161);}
        if spike {
            // Pale buds open from the base of the raceme.
            let bud=clamp(3+rise-height,0,3);
            pigment=(pigment*(9-bud)+vec3i(211,152,223)*bud)/9;
        } else if centre {
            pigment=select(vec3i(51,14,1),vec3i(249,135,10),niche>88);
        }
    } else {
        pigment=pigment*(4+rise*7/height)/9;
    }
    return SHOOT | select(0x1f000000,0x1e000000,tip) | dot(pigment,vec3i(1,256,65536));
}

// An empty crown certificate survives finer ground queries. It is
// valid only on one monotone walk, clipped to the density stencil.
// The radial walk resets the certificate at its turning point.
var<private> crownEnd:vec3i;
fn classify(p:vec3i,sg:vec3i,w:vec3i,known:vec3i)->Proof {

    // Use integer weights w to stretch the proven box along the ray.
    // With upper slopes L, dot(L, extent) cannot exceed the air budget.
    var tail=28352-24576*i32(CACHE);
    var shift=1016-768*i32(CACHE);
    let side=1024-768*i32(CACHE);
    var i=index3(p>>vec3u(10));
    var band=0;
    if CACHE {
        let b=tileSlot(i);
        let offset=(p>>vec3u(8))&vec3i(3);
        if TREES && all(known>=vec3i(0)) {
            treeWall=known;
        } else if TREES && p.y>=select(-1280,-1536,HIGHLANDS) && p.y<select(select(3840,4096,HIGHLANDS),32768,EARTH) && wooded(p,i,b) {
            let site=standAt(p.xz);
            let c=standCell(site,p.y>>8u);
            var mask=0u;
            var lower=0u;
            if HIGHLANDS {
                let layers=rootLayers(c,i,b);
                mask=layers.x;
                lower=layers.y;
            } else if b>=0 {mask=treeMask(c,b);}
            // Empty shifted sites may end before the density stencil.
            let occupied=(mask|(lower&0x7e7e7e7eu))!=0u;
            if occupied {
                let k=standIndex(site);
                let code=plantCode(mask|lower,k);
                if code!=0u {
                    let base=c-vec3i(0,i32(plantCode(lower,k)!=0u),0);
                    plantAt(p,k,sg,code,base,site);
                }
            }
            if occupied || (EARTH && HIGHLANDS) {
                let end=select(p.xz-site.lo,site.hi-p.xz,sg.xz>vec2i(0));
                treeWall=vec3i(end.x,256,end.y);
            }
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
            if stemCache() && coverBand(p.y)>0 {
                band=select(0,TURF_BAND,(u32(bricks[address+2])&flag)!=0u);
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
    // Resolve grouped octaves only while the sign is uncertain or the
    // proven air interval is short. Neither test depends on camera distance.
    if !CACHE && (density+tail-shift+band)*16> -lip && density<=tail {
        density+=scalar(p,9u,32);
        tail-=16384; lip+=scale*63;
        density+=scalar(p,8u,32);
        shift=248;fine+=126;tail-=8192; lip+=scale*63;
    }
    if (density+tail-shift+band)*16> -lip && density<=tail {
        density+=scalar(p,7u,16);
        tail-=2048; lip+=scale*31;
        density+=scalar(p,6u,16);
        shift=56;fine+=62;tail-=1024; lip+=scale*31;
    }
    if (density+tail-shift+band)*16> -lip && density<=tail {
        density+=scalar(p,5u,16);
        tail-=512; lip+=scale*31;
        density+=scalar(p,4u,8);
        tail-=128; lip+=scale*15;
        density+=scalar(p,3u,8);
        shift=0;fine+=61;tail-=64; lip+=scale*15;
    }
    // Only enter the native stem classifier once signed terrain
    // density is exact. Air certificates must include the whole band.
    if band>0 && density<=0 && density> -band && tail==0 {
        if plant==0 {
            let gradient=vec4i(a0,b0,c0,d0)-vec4i(a1,b1,c1,d1);
            let vertical=min(min(gradient.x,gradient.y),min(gradient.z,gradient.w));
            stemLimit=0;
            plant=coverPigment(p,density,vertical,vec4i(a0,b0,c0,d0),vec4i(a1,b1,c1,d1));
            if plant==0 && density<= -stemLimit && p.y> -1440 && !PREDICT {
                // Within the same XZ cell the admissible density
                // threshold is fixed, except at a thermal rejection.
                let rise=max(0,slopes.y+123);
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
// Cross the first face of a proven-empty box. Use floating point only
// to predict a crossing. Exact integer residuals correct both round-off
// and ties. Products wrap mod 2^32, but their small differences fit i32.
struct Step {delta:vec3i,t:f32,axis:u32}
fn advance(edge:vec3i,d:vec3u)->Step {
    let num=vec3u(edge*2+1);
    var dt=vec3f(num)/vec3f(max(d,vec3u(1u)));
    if PAGED {dt=select(dt,vec3f(1e20),d==vec3u(0));}
    let best=min(dt.x,min(dt.y,dt.z));
    if best>select(.047,6.2,PAGED) {return Step(vec3i(0),32000000.,0u);}
    // Compare x/y, y/z, z/x simultaneously. For close crossings the
    // wrapped cross-product difference fits i32 and resolves the order.
    let near=abs(vec3f(num)-dt.yzx*vec3f(d))<vec3f(select(.25,32.,PAGED));
    let diff=vec3i(num*d.yzx-num.yzx*d);
    // Include equality for X before Y and Y before Z. Z must be
    // strictly earlier than X to win the cyclic comparison.
    let before=select(dt<dt.yzx,diff<vec3i(1,1,0),near);
    let x=before.x && !before.z;
    let y=!x && before.y;
    let n=select(select(num.z,num.y,y),num.x,x);
    let den=select(select(d.z,d.y,y),d.x,x);
    let ratio=select(select(dt.z,dt.y,y),dt.x,x);
    if PAGED {
        // Predict with a single-precision quotient, then correct in
        // integer arithmetic. Products wrap mod 2^32, but the small
        // signed difference fits i32. Round half crossings upward.
        var count=vec3u(.5*(vec3f(d)*ratio)+.5);
        // floor((err+den)/(2*den)), with a nonnegative numerator
        // even when the prediction overshoots. Only the residual is
        // signed. Offsetting by 16 whole cells fits u32 even at Q22.
        let err=vec3i(d*n-2u*count*den);
        // If the prediction is within one cell of the winner, the
        // residual gives the exact answer with two signed comparisons.
        // Otherwise correct all components with the full quotient.
        let half=vec3i(i32(den));
        if all(abs(err)<3*half) {
            count+=vec3u(err>=half)-vec3u(err< -half);
        } else {
            count+=vec3u(err+vec3i(i32(33u*den)))/(2u*den)-16u;
        }
        return Step(vec3i(count),ratio*length(vec3f(d))*.5,select(select(3u,2u,y),1u,x));
    }
    // Bias the prediction down by a quarter cell. The maximum
    // half-product is .047 * 2^21 < 99000. At that magnitude the
    // division and product rounding together cost under .05 cell,
    // so the predicted count is exact or one low. The residual
    // restores the missing crossing, including exact half-cell ties.
    var q=vec3u(.5*(vec3f(d)*best+.5));
    let residual=vec3i(d*n-2u*q*den);
    q+=select(vec3u(0u),vec3u(1u),residual>=vec3i(i32(den)));
    return Step(vec3i(q),ratio*length(vec3f(d))*.5,select(select(3u,2u,y),1u,x));
}
// Select the latest crossed plane of the hit voxel. A zero count
// contributes no face. Break simultaneous crossings in X,Y,Z order.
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
fn editRay(eye:vec3i,sg:vec3i,d:vec3u,mask:u32,stop:i32)->Step {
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
        if any(last<vec3i(0)) || any(first>vec3i(i32(view.eye.w))) ||
            any((first>vec3i(0))&(d==vec3u(0u))) || dot(first,vec3i(1))>=count {
            i=nextIndex;continue;
        }
        let near=(vec3f(first)-.6)*inv;
        let far=(vec3f(last)+.6)*inv;
        if max(near.x,max(near.y,near.z))>min(far.x,min(far.y,far.z)) {i=nextIndex;continue;}
        if (n.hit&LEAF)==0u {i++;continue;}
        var s=Step(vec3i(0),0.,0u);
        if any(first>vec3i(0)) {
            let side=hitFace(first,d,sg);
            s=advance(select(vec3i(32000000),first-1,side!=vec3f(0.)),d);
        }
        while s.t<=view.eye.w && all(s.delta<=last) {
            let rank=dot(s.delta,vec3i(1));
            if rank>=count {break;}
            let point=eye+sg*s.delta;
            var code=0u;
            if strip {
                if mask!=PLACED {break;}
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
// Lift and Chebyshev radius safe for the analytic wave interval.
// Keep the first published tile for overlaps, as in Surface::highlands_head.
fn wakeAt(q:vec2i)->vec2i {
    var radius=32000000;
    for(var i=0;i<i32(view.up.w);i++){
        let local=q-geometry[i].xy;
        let distance=max(-local,local-127);
        let k=max(distance.x,distance.y);
        if k<=0 {
            let j=local.x+128*local.y;
            let word=geometry[4+i*1024+(j>>4u)][(j>>2u)&3];
            let value=(word<<u32(24-8*(j&3)))>>24u;
            return vec2i(value,0);
        }
        radius=min(radius,k-1);
    }
    return vec2i(0,radius);
}
// Thousands of rays can visit one nearby ocean column. Evaluate each
// oscillator once per cell in the 32 m square. Far cells use identical math.
@compute @workgroup_size(8,8)
fn waterTile(@builtin(global_invocation_id) id:vec3u) {
    let q=vec2i(view.eye.xz)+vec2i(i32(id.x)*4,i32(id.y))-256;
    geometry[4100u+id.x+128u*id.y]=vec4i(
        ocean_fixed(q),ocean_fixed(q+vec2i(1,0)),
        ocean_fixed(q+vec2i(2,0)),ocean_fixed(q+vec2i(3,0)));
}
fn gameSwell(q:vec2i)->i32 {
    let local=q-vec2i(view.eye.xz)+256;
    if abs(i32(view.eye.y)+1440)<=256 && all(vec2u(local)<vec2u(512)) {
        return geometry[4100+(local.x>>2u)+128*local.y][local.x&3];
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
    let code=plantCode(treeMask(cell,slot),k);
    if code==0u {return 0.;}
    let h=siteSeed(cell,k);
    let rock=plantKind(h,cell,code)-28;
    if rock<0 || rock>=4 {return 0.;}
    let v=p-cell*256;
    let delta=v.xz-placedRoot(h,k,cell,site);
    let rot=select(delta,delta.yx,(h&65536u)!=0u);
    let xz=rot*select(vec2i(1),vec2i(-1),(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u))+44;
    let q=vec3i(xz.x,v.y-rootLift(code)+10,xz.y);
    if any(vec3u(q)>=vec3u(88,48,88)) {return 0.;}
    let base=shadowStart()-88u*88u*48u;
    let i=u32(dot(q,vec3i(1,88*88,88))+rock*88*88*48);
    let gap=f32((plants[base+(i>>2u)]>>((i&3u)*8u))&255u);
    let local=v.xz&vec2i(127);
    let edge=min(local,127-local);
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
        let extra=scalar(p,7u,16)+scalar(p,6u,16)+scalar(p,5u,16)+scalar(p,4u,8)+scalar(p,3u,8);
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
// March only inside the bounded crest slab. The same Q22 crossings as
// terrain give an integer ordering even when a ray grazes two surfaces.
fn seaHit(eye:vec3i,sg:vec3i,d:vec3u,w:vec3i,stop:i32)->SeaHit {
    let peak=lattice_view.ocean_grid.z+select(0,8,GAME_EDITS && view.up.w>0.);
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
    var miss=SeaHit(eye,32000000.,0u,below,0u);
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
            if GAME_EDITS && edited && (editAt(p)&select(DRY,WET,below))!=0u {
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
        let next=advance(edge,d);
        q=next.delta;t=next.t;axis=next.axis;
    }
    return miss;
}


fn hitFace(q:vec3i,direction:vec3u,sg:vec3i)->vec3f {
    let d=max(direction,vec3u(1u));
    let num=vec3u(max(q*2-1,vec3i(0)));
    let t=vec3f(num)/vec3f(d);
    let near=abs(vec3f(num)-t.yzx*vec3f(d))<vec3f(select(.25,32.,PAGED));
    let diff=vec3i(num*d.yzx-num.yzx*d);
    let later=select(t>t.yzx,diff>vec3i(0),near);
    let tied=near & (diff==vec3i(0));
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
    return .98*(weather(p).y-.5)+select(.83,.26,EARTH)*f32(scalar(p+vec3i(6713,821,3209),14u,64))/1048576.
          +.23*f32(scalar(p,12u,64))/262144.;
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
@compute @workgroup_size(8,8)
fn roofMap(@builtin(global_invocation_id) id:vec3u){
    if any(id.xy>=vec2u(225)){return;}
    let col=i32(id.x+225u*id.y);
    var roof=-25.;
    var prev=-65535.;
    for(var i=GRID_LAYERS-1;i>=0;i--){
        let d=f32(vertex(col+i*50625));
        if d>=0. {
            roof=f32(i-24)+d/max(1.,d-prev);
            break;
        }
        prev=d;
    }
    bricks[lightsStart()-50625+col]=bitcast<i32>(roof);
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
        let radius=abs(v.xz-select(vec2i(view.eye.xz),p.xz,PAGED));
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
        let reach=abs(q.xz-select(vec2i(view.eye.xz),p.xz,PAGED));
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

fn rootShade(p:vec3i)->f32 {
    let site=standAt(p.xz);
    let c=standCell(site,p.y>>8u);
    let slot=tileSlot(index3(c>>vec3u(2)));
    if slot<0 {return 1.;}
    let k=standIndex(site);
    let code=plantCode(treeMask(c,slot),k);
    if code==0u {return 1.;}
    let h=siteSeed(c,k);
    let q=p.xz-c.xz*256-placedRoot(h,k,c,site);
    let kind=plantKind(h,c,code);
    let bounds=modelBounds(kind);
    // Hanging calcite touches the ceiling at the top of the model.
    let anchor=rootLift(code)+select(0,bounds.y-1,kind==20 || kind==21);
    let y=(p.y&255)-anchor;
    let span=f32(bounds.x)+1.;
    let r=length(vec2f(q));
    return 1.-.76*(1.-smoothstep(2.,span,r))*(1.-smoothstep(17.,59.,abs(f32(y))));
}

fn shadowTest(p:vec3i,root:vec3i,h:u32,cell:vec3i,code:u32,sun:vec3f,axis:vec3f)->f32 {
    let offset=vec3f(p-root-vec3i(0,112,0));
    let uv=vec2f(dot(offset,axis),dot(offset,cross(axis,sun)))+vec2f(64.,128.);
    if any(uv<vec2f(0.)) || any(uv>=vec2f(127.,255.)) {return 0.;}
    let kind=plantKind(h,cell,code);
    let index=vec2u(uv);
    let orientation=(h>>16u)&7u;
    let base=shadowStart();
    let address=base+(8u*u32(kind)+orientation)*8192u+index.y*32u+(index.x>>2u);
    let shift=(index.x&3u)*8u;
    let other=address+select(0u,1u,shift==24u);
    let shifts=vec4u(shift,(shift+8u)&31u,shift,(shift+8u)&31u);
    let words=vec4u(plants[address],plants[other],plants[address+32u],plants[other+32u]);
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
            let site=standAt(cursor.xz);
            let c=standCell(site,cursor.y>>8u);
            let k=standIndex(site);
            let layers=rootLayers(c,index,b);
            let code=plantCode(layers.x|layers.y,k);
            let below=i32(plantCode(layers.y,k)!=0u);
            if code!=0u {
                let h=siteSeed(c,k);
                let r=placedRoot(h,k,c,site);
                let cell=c-vec3i(0,below,0);
                let root=cell*256+vec3i(r.x,rootLift(code),r.y);
                shade=max(shade,shadowTest(p,root,h,cell,code,sun,axis));
                if shade>=1. {break;}
            }
            low=vec3i(site.lo.x,c.y*256,site.lo.y);
            high=vec3i(site.hi.x,c.y*256+255,site.hi.y);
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
fn cloudShade(p:vec3f)->f32 {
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
    if dir.y>.026 && view.sunlight.w>0. && (!PAGED || origin.y<CLOUD_Y) {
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
    let altitude=max(0.,(view.eye.y+f32(p.y)+2880.)*.5);
    var haze=.0000056*(1.+4.6*overcast())*exp(-altitude*.000054);
    if EARTH {
        // The game uses optical columns below. Only the local
        // single-grid preview uses this two-endpoint haze estimate.
        if !GAME_EDITS {
            let humid=.5*(weather(vec3i(view.eye.xyz)).y+weather(p).y);
            haze*=.58+1.12*smoothstep(.30,.88,humid);
        }
    }
    let warm=airMass();
    var scatter=mix(mix(vec3f(.091,.215,.43),vec3f(.245,.139,.223),warm),vec3f(.184,.24,.308),overcast());
    if EARTH {
        // Overhead skylight on short paths is much dimmer than the bright
        // horizon. Suspended dust warms the light over hot dry terrain.
        let local=weather(p);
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
    let mask=vec4i(2*a-1);
    let x=vec4f((vec4i(((low^(low>>vec4u(15)))*0x846ca68bu)>>vec4u(26))&mask)-vec4i(a));
    let y=vec4f((vec4i(((high^(high>>vec4u(15)))*0x846ca68bu)>>vec4u(26))&mask)-vec4i(a));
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
fn color(p:vec3i,face:vec3f,t:f32,sky:vec3f,woodLight:f32)->vec3f {
    let coarse=sample3(p,10u,64);
    var grad=vec3f(0.);
    var vein=0.;
    var fineSoil=0.;
    for(var k=9i;k>=3;k--){
        let a=32i>>u32((10-k)/3);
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
        let fleck=f32(scalar(p+vec3i(-38,51,9),6u,64))/4096.;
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
        let rain=rainfall(p);
        let heat=(.50-weather(p).x)+.76*f32(scalar(p+vec3i(817,-3001,2000),15u,64))/2097152.;
        var arid=1.-smoothstep(-.42,.02,rain+.03*vein);
        if HIGHLANDS {arid=1.-smoothstep(-.35,-.025,rain+.018*vein);}
        let cold=smoothstep(-.17,.46,heat);
        let facing=dot(broad,vec3f(.65,0.,-.72));
        var bank=.73*broad.y+.27*normal.y+.08*climate-.09*facing;
        if HIGHLANDS {
            // Small exposed ledges break up the green on steep walls.
            bank=mix(bank,normalize(-rockGrad+vec3f(0.,.01,0.)).y,.28)+.067*vein;
        }
        let mottle=.9*vein+.6*climate+.35*h;
        // Irregular depositional bands tilt with the long waves.
        let beds=y+.04*f32(p.x)/16.+11.*climate+2.*vein;
        let lens=f32(scalar(vec3i(p.x>>2u,i32(beds*75.),p.z>>2u),9u,64))/32768.;
        let seam=smoothstep(-.67,.72,lens+.19*sin(beds*1.46)+.21*vein);
        var sediment=vec3f(0.);
        var sandstone=mix(vec3f(.236,.055,.025),vec3f(.83,.418,.148),seam);
        if HIGHLANDS {
            // Beds are stretched 3D fields. The second field makes
            // mineral seams end inside the cliff instead of repeating
            // at a fixed spacing across every slope.
            let fold=f32(scalar(p+vec3i(851,211,-736),13u,64))/524288.;
            let strataP=vec3i(p.x>>2u,i32(36.*(beds-37.*fold)),p.z>>2u);
            let clay=f32(scalar(strataP,9u,64))/32768.;
            let quartz=f32(scalar(strataP*vec3i(1,3,1),8u,64))/16384.;
            let ferric=smoothstep(-.36,.58,.72*clay+.56*lens+.2*vein);
            let strata=mix(vec3f(.221,.045,.024),vec3f(.74,.304,.107),.63*ferric+.37*seam);
            let cream=smoothstep(.38,.73,quartz+.26*clay+.29*fold+.06*vein);
            sediment=vec3f(ferric,cream,quartz);
            sandstone=mix(strata,vec3f(.81,.583,.341),.48*cream);
        }
        let basalt=mix(vec3f(.060,.066,.089),vec3f(.322,.294,.249),.68*soil+.32*seam);
        let moss=f32(scalar(p+vec3i(-19,47,84),6u,64))/4096.;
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
            let heatIndex=weather(p).x;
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
            let stand=f32(scalar(p+vec3i(711,1179,5513),11u,64))/131072.;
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
            high=y+78.*bank-87.*mottle+93.*rain+99.*cold-2010.*weather(p).x-115.*arid-94.;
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
            let rough=f32(grain)/1024.;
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
            let cleavage=f32(scalar(p+vec3i(327,-415,138),8u,64))/16384.;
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
                let wetClimate=weather(p);
                let forest=smoothstep(.53,.82,wetClimate.x)*smoothstep(-.03,.32,rain+.23*(wetClimate.y-.5))
                    *(1.-smoothstep(385.,830.,y));
                if forest>0. {
                    // Tilt the joints slightly with the rock. Runoff
                    // follows continuous seams down successive beds.
                    let joint=vec3i(p.x+(p.y>>4u),p.y>>3u,p.z-(p.y>>5u));
                    let seam=f32(scalar(joint+vec3i(3091,617,193),9u,64))/32768.;
                    let drip=f32(scalar(joint+vec3i(19,787,153),7u,64))/8192.;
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
                let flow=f32(scalar(seep,6u,64))/4096.;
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
                let mobile=smoothstep(.62,.89,weather(p).x)
                    *(1.-smoothstep(.07,.25,weather(p).y))*(1.-smoothstep(45.,230.,y));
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
                let local=weather(p);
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
                    let floretNoise=f32(scalar(p+vec3i(853,198,738),9u,64))/32768.;
                    let stand=f32(scalar(p+vec3i(711,1179,5513),11u,64))/131072.;
                    let clear=1.-smoothstep(-.27,.16,stand+.65*floretNoise+.45*rain);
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
                let rill=f32(scalar(gully+vec3i(warp,2817,-warp),8u,64))/16384.;
                let rib=abs(rill+.23*cleavage+.07*moss+.06*rough);
                let flute=smoothstep(.04,.64,rib);
                let scour=smoothstep(.02,.66,-rain+.42*facing+.23*flute);
                let drift=select(.00025*(y-290.),.00015*min(y-290.,850.)-.34*scour,EARTH);
                let hold=bank-.08*facing+.08*vein+.04*rough+drift;
                let comb=f32(scalar(gully+vec3i(517,1737,121),6u,64))/4096.;
                let crack=1.-smoothstep(.055,.24,abs(rill+.163*comb+.073*rough));
                let gather=smoothstep(238.,373.,high+24.*crack-12.*moss)*smoothstep(-.09,.21,hold);
                let thin=smoothstep(.16,.46,hold-.34*flute);
                let blue=vec3f(.25,.56,.72);
                let compact=(1.-smoothstep(.05,.64,hold))*(1.-flute);
                frost=mix(vec3f(.86,.91,.98),blue,.78*compact);
                ice=mix(ice,max(ice*thin,.89*gather*crack*skyView),smoothstep(0.,.03,ice));
            }
        }
        let geology=deposits(p);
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
                let fault=f32(scalar(vec3i(p.x>>2u,i32(41.*ridge),p.z>>2u),8u,64))/16384.;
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
                let climateShore=weather(p);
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
    var shade=0.;
    // All direct-light factors are nonnegative and multiplicative.
    // A zero factor certifies that later shadow queries cannot matter.
    if dot(normal,sun)>0. && (!EARTH || illumination.z>0.) {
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
    let direct=max(0.,dot(normal,sun))*(.88+.12*dot(face,sun))*shade;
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
        var lit=base*(diffuse+sunbeam*key);
        if HIGHLANDS && TREES && p.y>= -1536 && p.y<select(3840,32512,EARTH) {lit*=rootShade(p);}
        if OCEAN {lit*=mix(vec3f(1.),vec3f(.51,.59,.68),damp);}
        let peak=max(lit.x,max(lit.y,lit.z));
        let toned=lit/(1.+.62*max(0.,peak-.5));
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
        let xz=start.xz+rootXZ(h,k,c);
        let lift=start.y+rootLift(code);
        let bound=modelBounds(plantKind(h,c,code));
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
        // A displaced crown can straddle its 16 m root stencil, but
        // never reaches farther than the 63-cell boundary shift.
        let margin=select(vec3i(0),vec3i(63,0,63),EARTH && HIGHLANDS);
        let lower=max(low-margin,tile*1024)>>vec3u(8);
        let upper=min(high+margin,tile*1024+1023)>>vec3u(8);
        var check=true;
        if HIGHLANDS {
            let l=vec2u(lower.xz&vec2i(3));
            let h=vec2u(upper.xz&vec2i(3));
            let flags=columnMask(l,h);
            var trees=treeColumns(slot);
            if (lower.y&3)==0 {trees|=treeColumns(tileSlot(j-50625));}
            check=(trees&flags)!=0u;
        }
        if check {
            for(var y=lower.y;y<=upper.y;y++){
                for(var z=lower.z;z<=upper.z;z++){
                    for(var x=lower.x;x<=upper.x;x++){
                        let cell=vec3i(x,y,z);
                        if HIGHLANDS {
                            let source=cell-vec3i(0,1,0);
                            let mask=siteMask(source);
                            if (mask&0x7e7e7e7eu)!=0u && canopyIntersects(source,mask,low,high) {return false;}
                        }
                        if slot>=0 && treeMask(cell,slot)!=0u {
                            if HIGHLANDS {
                                if canopyIntersects(cell,treeMask(cell,slot),low,high) {return false;}
                            } else {pad=vec3i(40,256,40);}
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
fn pixelDir(id:vec2u)->vec3f {
    let uv=(vec2f(id)+.5)*2./vec2f(view.size.xy)-1.;
    return normalize(view.forward.xyz+uv.x*view.right.xyz-uv.y*view.up.xyz);
}
// Integer bounds on all quantized rays, including partial screen tiles.
// Slabs are measured in units of the Q22 ray parameter times 2^22.
// Expand each axis by half a cell for the native centre displacement.
fn prove(first:vec2u,width:u32,i:u32,initial:i32,child:bool) {
    let last=min(first+width,view.size.xy);
    var low=vec3i(5000000);var high=-low;
    // Reuse only the direction extrema on pure translations. The slab
    // error check below still runs for every beam and every eye position.
    let epoch=select(0,view.origin.w>>3u,GAME_EDITS && TEMPORAL && !child);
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
    let eye=vec3i(view.eye.xyz);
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
    loop {
        if start>=96000 {break;}
        let end=min(start+span,96000);
        let lo=centre-pad+((min(low*start,low*end)-2048)>>vec3u(12));
        let hi=centre+pad+((max(high*start,high*end)+2048)>>vec3u(12));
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
    let first=id.xy*WIDTH;
    if any(first>=view.size.xy){return;}
    prove(first,WIDTH,id.x+id.y*tileCount(WIDTH).x,0,false);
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
    if parent.until>=96000 || all((parent.high-parent.low)*parent.until<vec3i(48*4096)) {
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
fn march(eye:vec3i,dir:vec3f,d:vec3u,sg:vec3i,start:vec3i,deep:i32,rangeLimit:f32,
         primary:bool,i:u32,splitAfter:u32)->March {
    var p=eye;var t=0.;var q=start;var depth=-1.;var face=vec3f(0.,1.,0.);
    var forecast=vec3i(0);
    var emptyUntil=vec3i(-1);
    var steps=select(0u,splitAfter,primary && RESUME);

    loop {
        if t>rangeLimit {break;}
        if primary && !RESUME && SPLIT>0u && steps==splitAfter {
            let slot=atomicAdd(&work.count,1u);
            work.jobs[slot]=Work(q,i);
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
    if GAME_EDITS && (reports[EDIT_ROOT].hit&PLACED)!=0u {
        let stop=select(32000000,dot(abs(p-eye),vec3i(1))+1,depth>=0.);
        let placed=editRay(eye,sg,d,PLACED,stop);
        if placed.t<=rangeLimit && (!PAGED || owns(eye+sg*placed.delta)) {
            p=eye+sg*placed.delta;
            t=placed.t;
            depth=t*.0625;
            // Game geometry does not reuse plant pigment. A negative
            // marker carries the placed material through this invocation.
            plant= -i32(editAt(p)&15u);
        }
    }
    // At a simultaneous crossing, different empty boxes can exit on
    // different axes. Evaluate the final rational depth on the canonical
    // face once, so equivalent fractions have the same float rounding.
    if depth>=0. && any(p!=eye) {
        face=hitFace(abs(p-eye),d,sg);
        let axis=vec3u(abs(face));
        let numerator=dot(vec3u(abs(p-eye)),axis)*2u-1u;
        t=f32(numerator)/f32(dot(d,axis))*length(vec3f(d))*.5;
        depth=t*.0625;
    }
    return March(p,depth,face,t,steps);
}
fn placedColor(material:u32,p:vec3i,face:vec3f,t:f32,sky:vec3f,coastal:bool)->vec3f {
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
    let light=ambient+sunlight()*(.16+.84*key)*cloudShade(vec3f(p));
    return atmosphere(pigment*light,sky,p,t);
}
fn shadeSurface(dir:vec3f,input:vec3f,p:vec3i,face:vec3f,t:f32,depth:f32,sky:vec3f,transmission:f32)->vec3f {
    var rgb=input;
    // One canopy walk for the entire wave, before the soil, stem and
    // atlas paths diverge. Preserve the terrain height gate and the
    // separate treatment of authored materials.
    let ground=depth>=0. && p.y>= -24064 && plant==0 && transmission>0.;
    var woodLight=1.;
    if TREES && HIGHLANDS && (plant>0 || (ground && p.y>= -1536 && p.y<select(4096,32768,EARTH))) {
        woodLight=plantShadow(p,view.sunlight.xyz);
    }
    if ground {rgb=color(p,face,t,sky,woodLight);}
    if GAME_EDITS && plant<0 {
        return placedColor(u32(-plant),p,face,t,sky,true);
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
            var exposure=0.;
            var clouds=0.;
            if !EARTH || (glow.z>0. && opening<44000) {
                exposure=smoothstep(-44000.,175000.,-f32(opening))*min(glow.z,ridgeLight(p,sun));
                clouds=cloudShade(vec3f(p));
            }
            var key=exposure*clouds*(.17+.73*max(0.,dot(face,sun)));
            if GAME_EDITS && (plant&SHOOT)!=0 {
                // Thin grass transmits backlight. Keep the native face
                // and real crown shadows for each sampled stem.
                let wrap=.33+.50*max(0.,dot(face,sun))+.18*max(0.,-dot(face,sun));
                let indirect=vec3f(.19,.25,.39)*(.72+.28*face.y)*(1.-.40*airMass());
                let direct=wrap*exposure*sunlight()*clouds;
                let lit=c*(indirect+direct*woodLight)*(.84+.36*h);
                let peak=max(lit.x,max(lit.y,lit.z));
                return atmosphere(lit/(1.+.62*max(0.,peak-.5)),sky,p,t);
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
            let cold=smoothstep(-.17,.46,(.5-climate.x)
                +.76*f32(scalar(p+vec3i(817,-3001,2000),15u,64))/2097152.);
            var ice=smoothstep(246.,342.,f32(p.y)/16.+124.*cold+43.*h+25.*seed)*smoothstep(.14,.68,glow.x);
            if EARTH {
                ice=smoothstep(300.,392.,f32(p.y)/16.+85.*cold+45.*h+39.*seed-390.*climate.x)*smoothstep(.14,.68,glow.x);
            }
            let bright=select(.80,1.24,exposed);
            var material=c;
            var scatter=vec3f(0.);
            if leaf && p.y>= -1440 {
                let copper=smoothstep(.55,.97,seed-.39*climate.y+.06*cold)*select(1.,.18,EARTH);
                let pine=mix(vec3f(.61,.88,1.08),vec3f(1.42,1.13,.63),seed);
                let gold=vec3f(.59,.265,.036)*(.54+.66*h);
                material=mix(c*pine,gold,copper*mix(.81,.18,smoothstep(96.,162.,f32(p.y)/16.)));
                if EARTH {
                    let temp=climate.x-.0004*max(0.,f32(p.y)/16.+70.);
                    let grove=smoothstep(.23,.78,climate.y+.19*seed);
                    let boreal=vec3f(.62,.87,1.34);
                    let tropical=vec3f(.95,.92,.97);
                    let dry=vec3f(1.52,1.08,.70);
                    material*=mix(dry,mix(boreal,tropical,smoothstep(.16,.65,temp)),grove);
                    // Patches of deciduous crowns turn at the margins of
                    // cool, moist forest. Keep the identity of each crown.
                    let season=smoothstep(.115,.25,temp)*(1.-smoothstep(.28,.44,temp));
                    let copse=smoothstep(.33,.72,climate.y)*smoothstep(.42,.81,seed);
                    let maple=mix(vec3f(.43,.062,.008),vec3f(.73,.337,.037),smoothstep(.57,.84,seed));
                    material=mix(material,maple*(.65+.62*h),season*copse*.87);
                }
                // Warm transmitted light through the backs of leaf voxels.
                let toward=max(0.,dot(dir,sun));
                scatter=vec3f(.42,.36,.115)*exposure*pow(toward,4.);
            }
            if EARTH && leaf && max(c.r,c.b)>.38 && c.g<.54 {
                // Petals retain their own pigment under the foliage tint.
                material=c;
            }
            if exposed {material=mix(material,vec3f(.68,.80,.97),ice);}
            let open=f32((plant>>26u)&7)/7.;
            let light=ambient*(.59+.56*open)+bright*(key*sunlight()*(.35+.74*open)+scatter);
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

@compute @workgroup_size(8,8)
fn trace(@builtin(global_invocation_id) gid:vec3u, @builtin(local_invocation_index) lane:u32, @builtin(workgroup_id) group:vec3u){
    var id=gid;
    if PAGED {id+=vec3u(view.size.w&65535u,view.size.w>>16u,0u);}
    // Neighboring slots came from lanes that stalled together. Consume
    // adjacent jobs in one group, including on non-multiple dimensions.
    let job=64u*(group.x+group.y*((view.size.x+7u)/8u))+lane;
    if RESUME {
        if job>=atomicLoad(&work.count){return;}
        let index=work.jobs[job].pixel;
        id=vec3u(index%view.size.x,index/view.size.x,0u);
    }
    if any(id.xy>=view.size.xy){return;}
    let i=id.x+id.y*view.size.x;
    if REFLECTIONS && (pixels[i].y>>31u)!=0u {return;}
    let dir=pixelDir(id.xy);
    let ray=vec3i(round(dir*4194304.));
    let d=vec3u(abs(ray));
    let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
    let eye=vec3i(view.eye.xyz);
    var q=vec3i(0);var t=0.;var face=vec3f(0.,1.,0.);
    let reuse=REFLECTIONS || (TEMPORAL && (view.origin.w&1)!=0);
    var until=0;
    if !PAGED && WIDTH>0u && !reuse && (!RESUME || (AUTO_SPLIT && view.size.w>0u)) {
        let width=max(WIDTH,1u);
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
        q=work.jobs[job].q;
    } else if until>0 {
        // Every crossing up to this Q22 parameter is covered by the
        // beam, including ties. Count crossings directly, with the
        // residual of the high product folded into the low product.
        // This visits the native cell at the endpoint. A hit recovers
        // its canonical face and physical depth after the loop.
        let u=vec3u(u32(until));
        let high=(d>>vec3u(10))*u;
        let low=((high&vec3u(4095))<<vec3u(10))+(d&vec3u(1023))*u;
        q=vec3i((high>>vec3u(12))+((low+vec3u(2097152))>>vec3u(22)));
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
    if reuse {
        var g:vec4i;
        if GAME_EDITS {
            let k=view.size.x*view.size.y+3u*i;
            g=bitcast<vec4i>(vec4u(pixels[k],pixels[k+1u]));
            depth=bitcast<f32>(pixels[k+2u].x);
            plant=g.w;
            g.w=i32(pixels[k+2u].y);
        } else {
            g=geometry[i];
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
    let clip=OCEAN && (view.origin.w&2)!=0 && eye.y>=peak-1440;
    let deep=select(-30000,-1440-peak-4-i32(abs(dir.y)*4320.),clip);
    // Below the lowest trough for the first 512 m, extinction
    // reduces even a sunlit background to less than half an ULP.
    let immersed=OCEAN && (view.origin.w&2)!=0 &&
        eye.y+1440+4+i32(max(dir.y,0.)*8192.)< -peak;
    let rangeLimit=select(view.eye.w,8200.,immersed);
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
    if !reuse && eligible {
        let m=march(eye,dir,d,sg,q,deep,rangeLimit,true,i,splitAfter);
        if m.depth== -3. {return;}
        p=m.p;t=m.t;face=m.face;steps=m.steps;depth=m.depth;
        if depth== -2. {rgb=vec3f(1.,0.,1.);}
        if depth>=0. && p.y< -24064 {rgb=vec3f(.11);}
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
                let actual=seaHit(eye,sg,d,vec3i(abs(dir)*127.)+1,stop);
                reflectionFailed=any(actual.cell!=sea.cell) || actual.steps!=sea.steps || actual.t!=sea.t;
            }
        } else {
            sea=seaHit(eye,sg,d,vec3i(abs(dir)*127.)+1,stop);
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
        pixels[k+1u]=bitcast<vec2u>(vec2i(cell.z,select(0,plant,valid && !wet)));
        pixels[k+2u]=vec2u(bitcast<u32>(side),u32(valid)+u32(wet));
    }
    if GAME_EDITS && (view.origin.w&4)!=0 {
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
        geometry[i]=vec4i(p,(plant<<3u)|axis|signBit);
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
                // Elevated stream water cannot be an ocean breaker. Advect
                // its highlights along the same +Z supply as the wet channel.
                let uv=vec2f(surface.xz)-vec2f(0.,22.4*view.weather.w);
                let ripple2=vec2f(cloudNoise(uv*.13),cloudNoise(uv*.08+17.))-.5;
                facets=normalize(vec3f(.13*ripple2.x,1.,.16*ripple2.y));
                whitecap=.12*smoothstep(.2,.49,ripple2.x);
            } else if OCEAN {
                gap=shoreGap(surface);
                let q=surface.xz;
                let gradient=waveSlope(q);
                let side=seaFace;
                let crest=f32(surface.y+1440);
                let wind=smoothstep(1.,22.,length(view.drift.zw));
                let drift=view.drift.xy;
                let uv=vec2f(q)-.083*drift;
                let pattern=vec2f(cloudNoise(uv*.032),cloudNoise((uv+.035*drift)*.066+vec2f(17.,-8.)))-.5;
                let gust=cloudNoise((vec2f(q)-.41*drift)*.0019);
                let rippleSlope=.15*pattern+vec2f(.024*ripple+.028*swell,.023*wave+.026*chop);
                let slopes=gradient-rippleSlope*(.18+wind*(.52+1.19*gust));
                facets=normalize(vec3f(-slopes.x,1.,-slopes.y)+.015*side);
                // Break on the forward slope at a raised crest. Absolute
                // slope traces a lattice where two wave trains cross.
                let along=view.drift.zw/max(1.,length(view.drift.zw));
                let front=-dot(gradient,along);
                let spray=smoothstep(.11,.53,pattern.y+.31*gust+.32*wave);
                let breaker=smoothstep(.12,.44,front*.47+.19*chop+.19*pattern.x+.24*spray);
                whitecap=wind*breaker*smoothstep(6.,19.,crest+5.*ripple)*(.14+.69*spray);
                let froth=smoothstep(.03,.59,pattern.y+.46*gust+.32*wave);
                let wash=gap+7.*chop+4.*ripple;
                let swash=1.-smoothstep(2.,39.,wash);
                let lace=smoothstep(-.14,.2,pattern.x+.39*wave+.17*ripple);
                let edge=1.-smoothstep(.5,9.,abs(wash-4.-8.*froth));
                whitecap+=swash*(.08+.23*lace)+edge*(.20+.34*wind)*(.29+lace);
                whitecap+=contact*(.24+.72*lace)*(.55+.67*wind);
                whitecap+=swash*wind*smoothstep(-5.,6.,crest)*(.27+.59*froth);

            }
            let sunward=clamp(dot(reflect(dir,facets),sun),0.,1.);
            let glitter=pow(sunward,390.)*.93+.14*pow(sunward,48.);
            var lit=cloudShade(vec3f(surface));
            let access=lightAt(surface);
            if OCEAN {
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
                    let horizon=1.-smoothstep(-.06,.36,ray.y);
                    reflection=mix(reflection,mix(vec3f(.41,.61,.85),vec3f(.69,.34,.22),airMass()),horizon);
                    let bank=reflectedShore(surface,ray);
                    let tint=mix(vec3f(.036,.058,.068),vec3f(.16,.082,.063),airMass());
                    let uv=cloudUV(vec3f(surface),ray);
                    let cloud=cloudBank(uv,ray.y);
                    let cover=smoothstep(.92,1.09,cloud+.86*view.sunlight.w)*smoothstep(.03,.28,ray.y)*smoothstep(0.,.18,view.sunlight.w);
                    reflection=mix(mix(reflection+.18*cover,vec3f(.18,.26,.33)+.07*cover,overcast()),tint,bank);
                }
            }
            let shelf=select(exp(-basin*.0037),1.-smoothstep(0.,178.,gap),OCEAN);
            var lagoon=mix(vec3f(.008,.059,.111),vec3f(.015,.39,.37),shelf);
            if EARTH {
                // Scattering in the water column. Gap is a local clearance
                // estimate in cells. Keep sun, Fresnel and bottom transmission.
                let region=weather(surface);
                let warm=smoothstep(.26,.82,region.x);
                let plume=f32(scalar(surface+vec3i(3291,57,1237),12u,64))/262144.;
                let suspended=smoothstep(.45,.87,region.y+.29*plume+.08*swell);
                let deep=mix(vec3f(.009,.044,.053),vec3f(.004,.057,.125),warm);
                let blue=mix(vec3f(.034,.154,.148),vec3f(.014,.408,.347),warm);
                let green=mix(vec3f(.081,.132,.086),vec3f(.15,.171,.063),warm);
                let particles=suspended*(1.-smoothstep(35.,1020.,gap));
                let depth=max(0.,gap*(1.+.29*plume+.06*swell));
                lagoon=mix(deep,blue,exp(-depth*.0039));
                lagoon=mix(lagoon,green,.67*particles);
                // Pale warm shallows. Mottling follows the real seabed
                // clearance, so the breaks move with the coastline.
                let shoal=warm*(1.-smoothstep(100.,470.,depth))*(1.-.76*suspended);
                let reef=mix(vec3f(.021,.237,.255),vec3f(.089,.611,.47),
                    smoothstep(-.22,.41,.72*plume+.24*swell+.14*chop));
                lagoon=mix(lagoon,reef,shoal*.69);
                let deposit=deposits(surface);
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
        // Save linear colour without rounding. q is unused by the
        // paged rank path, which does not enqueue continuation work.
        work.jobs[i].q=bitcast<vec3i>(rgb);
        let front=select(depth,water*.0625,wet && !sea.submerged);
        pixels[i]=bitcast<vec2u>(vec2f(front,select(stop,-1.,sea.submerged)));
        return;
    }
    if HIGHLANDS && !sea.submerged {
        rgb=nearAir(rgb,dir,stop);
    }
    if REFLECTIONS && reflectionFailed {depth=-2.;}
    if GAME_EDITS && wet && !sea.submerged {depth=water*.0625;}
    pixels[i]=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(pow(max(rgb,vec3f(0.)),vec3f(.454545)),1.)));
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
        let atEye=lightAt(vec3i(view.eye.xyz));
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
            let humidity=weather(vec3i(view.eye.xyz)).y;
            mist=max(mist,.32*smoothstep(.62,.94,humidity)*smoothstep(.1,.49,view.sunlight.w));
        }
        if mist>0. {
            rgb=valleyMist(rgb,dir,stop,mist*(1.-shelter));
            if overcast()>0. {rgb=squall(rgb,dir,stop,overcast()*(1.-shelter));}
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
    var rgb=bitcast<vec3f>(work.jobs[i].q);
    if sample.y>=0. {
        let dir=pixelDir(id.xy);
        if sample.x== -1. {rgb=daylight(dir,view.eye.xyz);}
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
    let eye=vec3i(view.eye.xyz);
    let ray=vec3i(round(dir*4194304.));
    let d=vec3u(abs(ray));
    let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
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
            rgb=placedColor(code&15u,p,face,hit.t,sky,false);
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
