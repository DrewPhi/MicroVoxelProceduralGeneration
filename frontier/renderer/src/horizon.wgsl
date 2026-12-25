
// Experimental Earth display extension. The native tracer owns the first
// 6 km, all hit records and all edits. These two kernels can only replace
// the colour of a completed sky ray. The controls live on fixed world knots,
// independent of the orientation of both the aircraft and its camera.
@group(0) @binding(10) var<storage,read> horizonControls:array<u32>;
@group(0) @binding(11) var<storage,read_write> radialProfile:array<vec2f>;
const HORIZON_BEARINGS=4096u;
const HORIZON_RINGS=256u;
const HORIZON_RANGE=147456.;
const HORIZON_NEAR=6000.;
const HORIZON_EARTH=6371000.;

fn horizonEye()->vec3f {
    return vec3f(view.cell.xyz)+vec3f(view.phase.xyz)/524288.;
}
// Only heights are needed for the profile. Climate lives on a sparser
// 512 m and wider lattice and is requested once per completed contact.
fn horizonPosition(q:vec2f,k:u32,n:i32)->vec2f {
    let centre=vec2i(i32(horizonControls[0]),i32(horizonControls[1]));
    let pos=q/f32(1u<<k)-vec2f(centre>>vec2u(k))+f32(n/2);
    return clamp(pos,vec2f(0.),vec2f(f32(n-1)-.001));
}
// Match terrain_word() in horizon.rs. Dry knots remain f32 heights.
// A submerged knot holds depth in 1/128 m and the exact difference of
// its two bracketing signed-density controls. The latter matters for
// sea colour, because lowland compression varies by more than 6x.
fn horizonWords(local:vec2f,k:u32)->vec4u {
    let ij=vec2i(local);
    let i=4+(i32(k)-1)*161*161+ij.x+161*ij.y;
    return vec4u(horizonControls[i],horizonControls[i+1],
                 horizonControls[i+161],horizonControls[i+162]);
}
fn horizonBand(q:vec2f,k:u32)->f32 {
    let local=horizonPosition(q,k,161);
    let w=horizonWords(local,k);
    let depth=vec4f(w&vec4u(131071u))/128.;
    let y=select(bitcast<vec4f>(w),-depth,w>=vec4u(0x80000000u));
    let f=fract(local);
    let row=mix(y.xz,y.yw,f.x);
    return mix(row.x,row.y,f.y);
}
fn horizonSpanBand(q:vec2f,k:u32)->f32 {
    let local=horizonPosition(q,k,161);
    let w=horizonWords(local,k);
    let span=vec4f((w>>vec4u(17u))&vec4u(16383u));
    let f=fract(local);
    let weights=vec4f(1.-f.x,f.x,1.-f.x,f.x)*vec4f(1.-f.y,1.-f.y,f.y,f.y);
    let wet=weights*vec4f(w>>vec4u(31u));
    let sum=dot(wet,vec4f(1.));
    return select(208.,dot(wet,span)/max(.000001,sum),sum>0.);
}
fn horizonAirBand(q:vec2f,k:u32)->vec2f {
    let local=horizonPosition(q,k+2u,43);
    let ij=vec2i(local);
    let i=4+5*161*161+(i32(k)-1)*43*43+ij.x+43*ij.y;
    let f=fract(local);
    let a=unpack2x16unorm(horizonControls[i]);
    let b=unpack2x16unorm(horizonControls[i+1]);
    let c=unpack2x16unorm(horizonControls[i+43]);
    let d=unpack2x16unorm(horizonControls[i+44]);
    return mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
}
fn horizonLevel(r:f32)->u32 {
    return u32(clamp(2+i32(floor(log2(max(1.,r)/9216.))),1,5));
}
fn horizonClimate(q:vec2f,r:f32)->vec2f {
    let k=horizonLevel(r);
    let end=9216.*f32(1u<<(k-1u));
    let local=horizonAirBand(q,k);
    if k<5u && r>.8*end {
        return mix(local,horizonAirBand(q,k+1u),smoothstep(.8*end,end,r));
    }
    return local;
}
// At the aperture use the same density as local terrain, including the
// CPU support pass. A bilinear roof would bridge open rock and move coasts.
// Refine its nearest signed crossing at steep edges and shallow beaches.
fn horizonJoin(q:vec2f)->f32 {
    let ij=vec2i(floor(q))-view.origin.xz;
    if any(ij<vec2i(0)) || any(ij>=vec2i(224)) {return horizonBand(q,1u);}
    let i=lightsStart()-50625+ij.x+225*ij.y;
    let a=bitcast<f32>(bricks[i]);
    let b=bitcast<f32>(bricks[i+1]);
    let c=bitcast<f32>(bricks[i+225]);
    let d=bitcast<f32>(bricks[i+226]);
    let f=fract(q);
    let roof=mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
    let approx=90.+64.*roof;
    if abs(approx)>10. && max(max(a,b),max(c,d))-min(min(a,b),min(c,d))<.55 {return approx;}
    let xz=vec2i(floor(q*1024.));
    var y=clamp(i32(floor(roof)),-22,TOP-3);
    var lo=f32(scalar(vec3i(xz.x,y*1024,xz.y),10u,64));
    var hi=f32(scalar(vec3i(xz.x,(y+1)*1024,xz.y),10u,64));
    if hi>=0. {
        y++;lo=hi;
        hi=f32(scalar(vec3i(xz.x,(y+1)*1024,xz.y),10u,64));
    } else if lo<0. {
        y--;hi=lo;
        lo=f32(scalar(vec3i(xz.x,y*1024,xz.y),10u,64));
    }
    if lo<0. || hi>=0. {return approx;}
    return 90.+64.*(f32(y)+lo/(lo-hi));
}
fn horizonField(q:vec2f,r:f32)->f32 {
    var sampleValue:f32;
    if r<6200. {
        // Local Stream allows a 12-knot origin shift. From either edge
        // this leaves >6.3 km of guaranteed support on all bearings.
        sampleValue=horizonJoin(q);
        if r>5980. {sampleValue=mix(sampleValue,horizonBand(q,1u),smoothstep(5980.,6200.,r));}
    } else {
        let k=horizonLevel(r);
        let end=9216.*f32(1u<<(k-1u));
        sampleValue=horizonBand(q,k);
        if k<5u && r>.8*end {
            sampleValue=mix(sampleValue,horizonBand(q,k+1u),smoothstep(.8*end,end,r));
        }
    }
    if (u32(view.shadow.w)&LIGHT_STRIP)!=0u {
        let strip=reports[EDIT_ROOT];
        let xz=vec2i(floor(q*1024.));
        if all(xz>=strip.cell.xz) && all(xz<=strip.ray.xz) {
            sampleValue=f32(strip.ray.y+1441)*.0625;
        }
    }
    return sampleValue;
}

// A fully cleared leaf may skip its entire remaining height. Resolve
// up to 64 descent steps at one control, with an early bounding-box
// reject for inactive journals. This is a roof estimate, not a cave trace.
fn horizonColumn(q:vec2f,r:f32)->f32 {
    var land=horizonField(q,r);
    let bounds=reports[EDIT_ROOT];
    if (bounds.hit&CUT)==0u || land<=0. {return land;}
    let xz=vec2i(floor(q*1024.));
    var p=vec3i(xz.x,i32(ceil(land*16.))-1441,xz.y);
    if (bounds.hit&RUNWAY)==0u && (any(p<bounds.cell) || any(p>bounds.ray)) {return land;}
    for(var j=0u;j<64u;j++) {
        let code=editAt(p);
        if (code&(CUT|WET))!=CUT {break;}
        p.y=select(p.y,p.y & (-8),(code&ALL_CUT)!=0u)-1;
        land=f32(p.y+1441)*.0625;
        if land<=0. {break;}
    }
    return land;
}
fn horizonRadius(first:f32,k:u32)->f32 {
    let f=(exp2(f32(k)/48.)-1.)/(exp2(255./48.)-1.);
    return mix(first,HORIZON_RANGE,f);
}
fn horizonStart(alt:f32)->f32 {
    // A peak above the camera can meet the 6 km sphere at a shorter
    // horizontal radius than sea level. Start two samples inside both.
    let vertical=max(alt,90.+64.*f32(TOP)-alt);
    return max(1.,sqrt(max(0.,HORIZON_NEAR*HORIZON_NEAR-vertical*vertical))-96.);
}
fn horizonIndex(bearing:u32,ring:u32)->u32 {
    // Four adjacent bearings share one row for the interpolation reads.
    return (bearing>>2u)*(4u*HORIZON_RINGS)+4u*ring+(bearing&3u);
}
var<workgroup> horizonSlopes:array<array<f32,256>,2>;
@compute @workgroup_size(256)
fn buildHorizon(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    let angle=f32(group.x)*(6.28318530718/f32(HORIZON_BEARINGS));
    let eye=horizonEye();
    let alt=(eye.y+1440.)*.0625;
    let r=horizonRadius(horizonStart(alt),lane);
    let q=eye.xz/1024.+vec2f(cos(angle),sin(angle))*(r/64.);
    let ground=horizonColumn(q,r);
    // Tangent continuation of the local flat world. Never invent a new
    // near occluder inside the native sphere, even on a downward view.
    let outwards=max(0.,r-HORIZON_NEAR);
    var rise=max(0.,ground)-alt-outwards*outwards/(2.*HORIZON_EARTH);
    if r<HORIZON_NEAR {
        let cap=sqrt(HORIZON_NEAR*HORIZON_NEAR-r*r);
        if abs(rise)<cap {rise= -cap;}
    }
    let slope=rise/r;
    // An inclusive prefix maximum makes the first terrain crossing a
    // binary search. All lanes, including low-altitude ocean, participate.
    horizonSlopes[0][lane]=slope;
    for(var j=0u;j<8u;j++) {
        workgroupBarrier();
        let src=j&1u;
        let left=lane-min(lane,1u<<j);
        horizonSlopes[src^1u][lane]=max(horizonSlopes[src][lane],horizonSlopes[src][left]);
    }
    radialProfile[horizonIndex(group.x,lane)]=vec2f(slope,horizonSlopes[0][lane]);
}

fn horizonPair(b:u32,k:u32,f:f32)->vec2f {
    let a=radialProfile[horizonIndex(b,k)];
    let c=radialProfile[horizonIndex((b+1u)&(HORIZON_BEARINGS-1u),k)];
    return mix(a,c,f);
}
// The root of a segment linearly interpolated in height (not slope).
// Both bearings share the same radius schedule, including across north.
fn horizonDistance(dir:vec3f,lengthXZ:f32,alt:f32)->f32 {
    var az=0.;
    if any(dir.xz!=vec2f(0.)) {az=atan2(dir.z,dir.x)*(f32(HORIZON_BEARINGS)/6.28318530718);}
    let b=u32(i32(floor(az)))&(HORIZON_BEARINGS-1u);
    let f=fract(az);
    let m=dir.y/lengthXZ;
    let first=horizonStart(alt);
    if horizonPair(b,HORIZON_RINGS-1u,f).y<m {return 1e9;}
    var lo=0u;
    var hi=HORIZON_RINGS-1u;
    for(var j=0u;j<8u;j++) {
        let mid=(lo+hi)>>1u;
        if horizonPair(b,mid,f).y<m {lo=mid+1u;} else {hi=mid;}
    }
    let current=horizonPair(b,lo,f).x;
    if lo==0u {
        if dir.y<0. {return max(HORIZON_NEAR,first*current/dir.y);}
        return max(HORIZON_NEAR,first/lengthXZ);
    }
    let previous=horizonPair(b,lo-1u,f).x;
    let a=horizonRadius(first,lo-1u);
    let c=horizonRadius(first,lo);
    let u=(m-previous)*a;
    let v=(current-m)*c;
    return max(HORIZON_NEAR,mix(a,c,clamp(u/max(.00001,u+v),0.,1.))/lengthXZ);
}
// Sea extends past the last terrain control, e.g. at high altitude.
// Solve alt + m*r + (r-6000)^2/(2R) = 0 on the near branch.
fn horizonSeaDistance(dir:vec3f,lengthXZ:f32,alt:f32)->f32 {
    if dir.y>=0. {return 1e9;}
    let m=dir.y/lengthXZ;
    let h=alt+HORIZON_NEAR*m;
    if h<=0. {return alt/(-dir.y);}
    let discriminant=m*m-2.*h/HORIZON_EARTH;
    if discriminant<0. {return 1e9;}
    let r=HORIZON_NEAR+2.*h/(-m+sqrt(discriminant));
    return r/lengthXZ;
}

fn horizonNormal(q:vec2f,r:f32)->vec3f {
    let stepM=clamp(r*.008,48.,1024.);
    let x=vec2f(stepM/64.,0.);
    let dx=horizonField(q-x,r)-horizonField(q+x,r);
    let dz=horizonField(q-x.yx,r)-horizonField(q+x.yx,r);
    return normalize(vec3f(dx,2.*stepM,dz));
}
fn horizonLit(p:vec3i,n:vec3f,base:vec3f,occlusion:f32)->vec3f {
    let k=max(0.,dot(n,view.sunlight.xyz))*cloudShade(vec3f(p))*occlusion;
    let diffuse=vec3f(.15,.26,.45)*(.67+.33*n.y)
        *mix(vec3f(1.),vec3f(.76,.52,.51),airMass())*(1.-.19*overcast());
    let lit=base*(diffuse+sunlight()*k);
    let peak=max(lit.x,max(lit.y,lit.z));
    return lit/(1.+.62*max(0.,peak-.5));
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
    let coverage=horizonSoil(p,n,resident)*(1.-pow(1.-chance,1.+crossings));
    let dry=clamp(109.-rain,0.,36.);
    let wet=clamp(rain-139.,0.,36.);
    var blade=(vec3f(18.5,34.5,6.)*(36.-dry-wet)
               +vec3f(60.5,50.5,12.5)*dry+vec3f(8.5,31.5,9.)*wet)/36.;
    let chill=thermal+stand*.25+growth/6.+tuft*.25-.5;
    let amber=mix(vec3f(84.,25.,5.),vec3f(112.,56.,14.),smoothstep(-14.,14.,tuft+growth));
    blade=mix(blade,amber,clamp((65.-chill)/42.,0.,1.));
    let niche=rain+tuft*.5-thermal*.25+8.;
    var bloom=mix(vec3f(183.,13.,2.),vec3f(243.,88.,3.),smoothstep(-30.,-2.,stand+tuft));
    bloom=mix(bloom,vec3f(246.,170.,15.),smoothstep(53.,75.,niche));
    let violet=mix(vec3f(48.,19.,132.),vec3f(113.,52.,164.),smoothstep(-30.,-2.,growth));
    bloom=mix(bloom,violet,smoothstep(77.,99.,niche));
    bloom=mix(bloom,vec3f(157.,18.,54.),1.-smoothstep(70.,87.,thermal));
    bloom=mix(bloom,vec3f(218.,204.,161.),.0625+.9375*smoothstep(124.,146.,niche));
    let centre=mix(vec3f(51.,14.,1.),vec3f(249.,135.,10.),smoothstep(77.,99.,niche));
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
    let tips=select(0.,1.-pow(miss,1.+min(2.,.125*crossings)),thermal>24. && thermal<225.);
    return vec4f(mix(blade,bloom,tips)/255.,coverage);
}

// Four sun samples at geometric spacing approximate distant directional
// relief. At the aperture use the actual light volume and ridge probes.
fn horizonLight(p:vec3i,n:vec3f,q:vec2f,r:f32,h:f32,resident:f32)->vec3f {
    let sun=view.sunlight.xyz;
    let eye=horizonEye().xz/1024.;
    var lit=1.;
    // Preserve the outer six per cent control halo even at the last tap.
    var along=clamp(.009*r,64.,.06*HORIZON_RANGE/27.);
    for(var j=0u;j<4u;j++) {
        let probe=q+sun.xz*(along/64.);
        let reach=length(probe-eye)*64.;
        let edge=horizonField(probe,reach)-h-sun.y*along;
        lit=min(lit,1.-smoothstep(-.045,.045,edge/along));
        along*=3.;
    }
    var sky=1.;
    var transmission=smoothstep(-.20,.86,dot(n,sun));
    if resident>0. {
        let glow=lightAt(p+vec3i(220.*n));
        sky=mix(1.,smoothstep(.14,.68,glow.x),resident);
        let direct=min(glow.z,ridgeLight(p,sun));
        lit=mix(lit,direct,resident);
        let probe=p+vec3i(1024.*sun);
        if probe.y<SKY {
            let opening=f32(scalar(probe,10u,64));
            transmission=mix(transmission,smoothstep(-44000.,175000.,-opening),resident);
        }
    }
    return vec3f(lit*cloudShade(vec3f(p)),sky,transmission);
}
fn horizonTone(lit:vec3f)->vec3f {
    let peak=max(lit.x,max(lit.y,lit.z));
    return lit/(1.+.62*max(0.,peak-.5));
}

// Project only the part of the column beyond the native empty ray.
// Positions and profile areas are in native cells. The signed kind
// distinguishes a genuinely vacant stand from model zero.
struct HorizonPlant {
    root:vec3i, kind:i32, orientation:u32, seed:f32, area:f32,
}
fn horizonPlant(p:vec3i,n:vec3f,conditions:vec2i,cached:bool)->HorizonPlant {
    let none=HorizonPlant(p,-1,0u,0.,1.);
    if p.y< -1440 || p.y>=32768 {return none;}
    let site=standAt(p.xz);
    let area=128.*128.;
    var c=standCell(site,p.y>>8u);
    let k=standIndex(site);
    let raw=hash(vec3i(c.x,0,c.z),19u+k);
    let seed=f32((raw>>9u)&255u)/255.;
    if cached {
        // The packed stamp identifies both the owner and the exact
        // orientation. Check the layer above when a sloping strip
        // stores its nearest root across the next horizontal face.
        for(var j=0;j<=1;j++) {
            let cell=c+vec3i(0,j,0);
            let index=index3(cell>>vec3u(2));
            let word=stampAt(cell,k,index,tileSlot(index));
            let code=word&127u;
            if code==0u {continue;}
            let owner=cell-vec3i(0,i32((word>>7u)&1u),0);
            let rec=instanceAt(owner,k,site,code,word);
            let root=owner*256+vec3i(rec.root.x,rootLift(code),rec.root.y);
            if abs(root.y-p.y)>224 {continue;}
            return HorizonPlant(root,rec.kind,rec.orientation,seed,area);
        }
        return none;
    }
    // Same irregular stand, site draw, Q15 recruitment and species.
    // The terrain is only a tangent-plane estimate here. In particular
    // this does not discover caves or test all vertical attachments.
    let h=select(raw,competingSeed(raw,conditions),((raw>>8u)&15u)<4u);
    if ((h>>8u)&15u)==3u && (h&32u)!=0u {return none;}
    let pole=poleCandidate(h) && poleClimate(h,conditions);
    let xz=site.root;
    let dy=i32(round(-dot(n.xz,vec2f(xz-p.xz))/max(.1,n.y)));
    let root=vec3i(xz.x,p.y+dy,xz.y);
    if root.y< -1440 || root.y>=32768 {return none;}
    c.y=root.y>>8u;
    let lift=root.y&255;
    let wet=siteRain(root,conditions.y);
    // inland() needs the ratio of the two signed face distances.
    let family=earthFamily(c,h,root,conditions,wet,lift*512,(lift-256)*512,pole);
    if family==0u || (c.y== -6 && family!=1u && lift<126) {return none;}
    let code=select(family,1u+u32(min(84,lift/3)),family==1u);
    return HorizonPlant(root,plantKindAt(h,c,k,code,conditions),h,seed,area);
}

struct HorizonModel {
    area:vec3f, top:vec4f, side:vec4f, light:vec4f,
}
fn horizonModel(tree:HorizonPlant,mask:vec4f)->HorizonModel {
    // Seven words per native model after the five terrain and climate
    // sheets. Each silhouette is partitioned into 56-cell (3.5 m) bands.
    let i=4u+5u*(161u*161u+43u*43u)+7u*u32(tree.kind);
    let a=horizonControls[i];
    let b=horizonControls[i+1u];
    let side=dot(mask,unpack4x8unorm(horizonControls[i+5u]));
    let top=dot(mask,unpack4x8unorm(horizonControls[i+6u]));
    var area=vec3f(vec3u(a>>16u,a&65535u,b&65535u))*vec3f(side,top,side);
    if (tree.orientation&65536u)!=0u {area=area.zyx;}
    let changed=editedCrown(tree.root);
    if changed== -2 {area=vec3f(0.);}
    if changed>=0 {
        let edits=view.crowns[changed].w;
        let width=min(1.,f32(edits>>8u)/f32(1u+(b>>24u)));
        let height=min(1.,f32((edits&255)-1)/max(1.,f32((b>>16u)&255u)));
        area*=width*vec3f(height,width,height);
    }
    return HorizonModel(area/tree.area,unpack4x8unorm(horizonControls[i+2u]),
        unpack4x8unorm(horizonControls[i+3u]),unpack4x8unorm(horizonControls[i+4u]));
}

// Area-weighted leaf, bark and bud pigments. The leaf tint, phenology,
// snowline, openness and direct-light law are those of shadeSurface.
fn horizonFoliage(tree:HorizonPlant,model:HorizonModel,top:f32,regional:vec2f,
                  dir:vec3f,light:vec3f,through:f32)->vec3f {
    let p=tree.root;
    let c=mix(model.side,model.top,top);
    let local=mix(model.light.zw,model.light.xy,top);
    let open=local.x;
    let region=f32(scalar(p+vec3i(817,-3001,2000),12u,64))/262144.;
    let cold=smoothstep(-.17,.46,.5-regional.x+.42*region);
    let seasonal=seasonTag(tree.kind)!=0;
    let ice=smoothstep(300.,392.,f32(p.y)/16.+85.*cold+22.5+39.*tree.seed-390.*regional.x)*light.y;
    let leaves=leafPigment(c.rgb,p,regional,.5,tree.seed,cold,region,seasonal);
    var material=mix(c.rgb,leaves,c.a);
    if max(c.r,c.b)>.38 && c.g<.54 {material=c.rgb;}
    material=mix(material,vec3f(.68,.80,.97),ice*local.y);
    let sun=view.sunlight.xyz;
    let visible= -dir/dot(abs(dir),vec3f(1.));
    let faces=dot(max(vec3f(0.),visible*sun),vec3f(1.));
    let ambient=vec3f(.19,.25,.39)*(.72+.28*visible.y)*(1.-.40*airMass());
    let key=light.x*light.z*through*(.17+.73*faces);
    let scatter=vec3f(.42,.36,.115)*light.z*c.a*pow(max(0.,dot(dir,sun)),4.);
    let direct=mix(.80,1.24,local.y)*(key*sunlight()*(.35+.74*open)+scatter);
    var lit=material*(ambient*(.59+.56*open)+direct)*1.045;
    lit*=mix(vec3f(1.),mix(vec3f(.43,.59,.34),vec3f(1.,1.,.91),open),c.a);
    let canopy=smoothstep(.54,.83,regional.y)*smoothstep(.32,.68,regional.x);
    let green=smoothstep(.01,.07,c.g-max(c.r,c.b));
    lit/=1.+canopy*green*c.a*4.*max(lit.g-.052,0.);
    return horizonTone(lit);
}

struct HorizonCanopy { rgb:vec3f, through:f32, shadow:f32 }
fn horizonCanopy(p:vec3i,n:vec3f,regional:vec2f,dir:vec3f,t:f32,
                 pixel:f32,light:vec3f)->HorizonCanopy {
    var result=HorizonCanopy(vec3f(0.),1.,1.);
    if !cacheStands() || p.y>=32768 || n.y<=.45 {return result;}
    // The exact support gate rejects |dx|+|dz| > 1. Allow a band
    // around its tangent approximation for unresolved ledges.
    let grade=(abs(n.x)+abs(n.z))/n.y;
    let support=1.-smoothstep(.80,1.25,grade);
    let conditions=vec2i(round(regional*f32(UNIT)));
    let sun=view.sunlight.xyz;
    let crossRay=vec2f(-dir.z,dir.x)/max(.001,length(dir.xz));
    // Two independent sun bands, then four eye bands front to back.
    // Never move a projected shadow with the camera heading.
    for(var i=0u;i<6u;i++) {
        let shadow=i<2u;
        if shadow && (light.x<=0. || dot(n,sun)<=0.) {continue;}
        let ray=select(-dir,sun,shadow);
        let scale=n.y/max(.08,dot(n,ray));
        let j=select(5u-i,2u*i,shadow);
        let count=select(1u,2u,shadow);
        let bands=vec4u(0u,1u,2u,3u);
        let mask=vec4f(vec4u((bands>=vec4u(j))&(bands<vec4u(j+count))));
        let lift=(f32(j)+.5*f32(count))*56.;
        var shift=ray.xz*(lift*scale);
        var visible=1.;
        if !shadow {
            // All positions closer than the aperture were tested by
            // the native tracer. Integrate only the uncovered fraction.
            visible=clamp((t-HORIZON_NEAR)/(3.5*scale)-f32(j),0.,1.);
            if visible<=0. {continue;}
            let phase=vec4f(-.375,.125,.375,-.125);
            shift+=crossRay*(phase[j]*min(24.,pixel)*16.);
        }
        let rise= -dot(n.xz,shift)/n.y;
        let q=p+vec3i(round(vec3f(shift.x,rise,shift.y)));
        let metres=length(vec2f(q.xz-view.cell.xz))/16.;
        let near=1.-smoothstep(6020.,6170.,metres);
        var tau=0.;
        var sum=vec3f(0.);
        for(var source=0u;source<2u;source++) {
            let cached=source==0u;
            let weight=select((1.-near)*support,near,cached)*visible;
            if weight<=0. {continue;}
            let tree=horizonPlant(q,n,conditions,cached);
            if tree.kind<0 || u32(tree.kind)>=ATLAS_VARIANTS {continue;}
            let model=horizonModel(tree,mask);
            // Ellipsoid interpolation is exact on each measured axis.
            // Divide by the projected area of a horizontal stand on
            // the local slope to convert to optical thickness.
            let projected=abs(ray)*model.area;
            let area=length(projected);
            let depth=weight*scale*area;
            if depth<=0. {continue;}
            tau+=depth;
            if !shadow {
                let top=projected.y/area;
                let through=pow(result.shadow,(3.5-f32(j))*.25);
                sum+=depth*horizonFoliage(tree,model,top*top,regional,dir,light,through);
            }
        }
        if tau>0. {
            let clear=exp(-tau);
            if shadow {result.shadow*=clear;}
            else {
                result.rgb+=sum*(result.through*(1.-clear)/tau);
                result.through*=clear;
            }
        }
    }
    return result;
}

fn horizonLand(dir:vec3f,p:vec3i,q:vec2f,r:f32,t:f32,land:vec3f)->vec3f {
    let resident=1.-smoothstep(5980.,6180.,r);
    var n=horizonNormal(q,r);
    var regional=land.yz;
    var geology=vec4f(0.);
    if resident>0. {
        regional=mix(regional,weather(p),resident);
        geology=deposits(p)*resident;
        if p.y<SKY-1024 {
            let slope=surfaceSlope(p,vec3f(sample3(p,10u,64).xyz));
            let local=normalize(-slope+vec3f(0.,.01,0.));
            n=normalize(mix(n,local,resident)+vec3f(0.,.0001,0.));
        }
    }
    let incidence=max(.10,-dot(n,dir));
    let pixel=2.*t*length(view.up.xyz)/f32(view.size.y*spatialSide());
    let width=pixel*inverseSqrt(incidence);
    let weights=horizonWeights(width,vec4f(1.,4.,8.,16.));
    let beds=horizonWeights(width*(.08+length(n.xz)),vec4f(4.30,6.83,14.22,2.37));
    let a=pigment(p,9u,32);
    let b=pigment(p,8u,32);
    let c=pigment(p,7u,18);
    let vein=.805*a.w*inverseSqrt(1.+width*width/1024.)/16384.
            +.69*b.w*weights.w/8192.+.575*c.w*weights.z/2304.;
    // Native normals use the derivative at 16 m and finer bands below
    // 8 m. Average the visible cube faces by their projected area.
    let grad= -n*192.+c.xyz*weights.z;
    let projected=max(vec3f(0.),-dir*n);
    let face=sign(n)*projected/max(.01,dot(projected,vec3f(1.)));
    let normal=normalize(-grad+26.*face);
    let light=horizonLight(p,n,q,r,land.x,resident);
    let canopy=horizonCanopy(p,n,regional,dir,t,pixel,light);
    let material=rockAlbedo(p,face,n,normal,grad,vein,0.,.5,light.y,regional,geology,weights,beds);
    let sun=view.sunlight.xyz;
    let direct=max(0.,dot(normal,sun))*(.88+.12*dot(face,sun))*light.x*canopy.shadow;
    let slope=.35*normal.y+.65*n.y;
    var diffuse=vec3f(.15,.26,.45)*(.67+.33*slope)*(.82+.18*face.y)*(.11+.89*light.y);
    diffuse+=vec3f(.098,.063,.038)*(1.-light.y)*(.41+.59*material.w);
    diffuse*=mix(vec3f(1.),vec3f(.76,.52,.51),airMass())*(1.-.19*overcast());
    let ground=horizonTone(material.rgb*(diffuse+sunlight()*direct));
    let shoots=horizonShoots(p,regional,n,dir,width,resident);
    let visible= -dir/dot(abs(dir),vec3f(1.));
    let incidenceSun=visible*sun;
    let wrap=.33+.50*dot(max(incidenceSun,vec3f(0.)),vec3f(1.))
             +.18*dot(max(-incidenceSun,vec3f(0.)),vec3f(1.));
    let indirect=vec3f(.19,.25,.39)*(.72+.28*visible.y)*(1.-.40*airMass());
    let stemLight=indirect+sunlight()*wrap*light.x*light.z*canopy.shadow;
    let floorLight=mix(ground,horizonTone(1.02*shoots.rgb*stemLight),shoots.w);
    return canopy.rgb+canopy.through*floorLight;
}

// shoreGap divides the signed density by 208. The slope per native
// cell of a 64 m interval is precisely the difference of its endpoints.
// Away from that interval this is an extrapolation, bounded by the
// same maximum air magnitude as rock_in.
fn horizonClearance(q:vec2f,r:f32,depth:f32)->f32 {
    let k=horizonLevel(r);
    let end=9216.*f32(1u<<(k-1u));
    var span=horizonSpanBand(q,k);
    if k<5u && r>.8*end {
        span=mix(span,horizonSpanBand(q,k+1u),smoothstep(.8*end,end,r));
    }
    return min(576.*1024.,span*depth)/208.;
}
fn horizonOcean(dir:vec3f,surface:vec3i,side:vec3f,land:vec3f,q:vec2f,r:f32,peak:i32)->vec3f {
    let ripple=f32(scalar(surface,6u,64))/4096.;
    let wave=f32(scalar(surface,4u,64))/1024.;
    let swell=f32(scalar(surface,9u,64))/32768.;
    let chop=f32(scalar(surface+vec3i(307,71,-62),8u,64))/16384.;
    let stream=surface.y+1440>peak;
    let depth=max(0.,f32(surface.y+1440)-land.x*16.);
    let near=select(0.,1.-smoothstep(5980.,6180.,r),abs(surface.y+1440)<512);
    var gap=depth;
    var layer:vec4f;
    if stream {
        layer=channelFacet(surface);
    } else {
        if near<1. {gap=horizonClearance(q,r,depth);}
        if near>0. {gap=mix(gap,shoreGap(surface),near);}
        layer=waterFacet(surface,side,ripple,wave,swell,chop,gap,contact*near);
    }
    let facets=layer.xyz;
    let ray=reflect(dir,facets);
    let zenith=mix(vec3f(.025,.143,.36),vec3f(.36,.16,.19),airMass());
    var bank=0.;
    var deposit=vec4f(0.);
    var indirect=1.;
    var lit=cloudShade(vec3f(surface))*placedVisibility(surface,side,false);
    if near>0. {
        bank=reflectedShore(surface,ray)*near;
        deposit=deposits(surface)*near;
        let access=lightAt(surface);
        lit=mix(lit,waterSun(surface,view.cell.xyz,view.sunlight.xyz,access,lit),near);
        indirect=mix(1.,smoothstep(.08,.67,access.x+.46*access.y),near);
    }
    let reflection=waterReflection(surface,ray,zenith,bank);
    let lagoon=waterColumn(surface,land.yz,deposit,swell,chop,gap);
    let reflected=.062+.66*pow(clamp(1.+dot(dir,facets),0.,1.),4.);
    let clear=mix(lagoon*(.99+.06*ripple+.07*swell),reflection,reflected);
    let spec=clamp(dot(ray,view.sunlight.xyz),0.,1.);
    let glitter=pow(spec,390.)*.93+.14*pow(spec,48.);
    let glint=clear*(.86+.27*facets.x-.18*facets.z+.085*ripple);
    return mix(glint,vec3f(.74,.89,.98),clamp(layer.w,0.,1.))
        *(.11+.28*indirect+.61*lit)*(1.-.33*airMass())+glitter*lit*sunlight();
}

fn horizonSample(dir:vec3f)->vec4f {
    let eye=horizonEye();
    let alt=(eye.y+1440.)*.0625;
    let lengthXZ=max(.000001,length(dir.xz));
    var t=horizonDistance(dir,lengthXZ,alt);
    if t>1e8 {
        let water=horizonSeaDistance(dir,lengthXZ,alt);
        if water>HORIZON_NEAR {t=water;}
    }
    // Even very narrow additions can project above the sampled roof.
    // Use the native integer edit forest, independent of angular bins.
    var surfaceCell=vec3i(0);
    var surfaceFace=vec3f(0.);
    var overrideCode=0u;
    let flags=reports[EDIT_ROOT].hit;
    let peak=lattice_view.ocean_grid.z+select(0,8,view.up.w>0.);
    let crest=view.cell.y+1440<=peak;
    if crest || (flags&(PLACED|WET))!=0u {
        let ray=vec3i(round(dir*4194304.));
        let d=vec3u(abs(ray));
        let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
        let origin=startRay(d,sg);
        // A ray starting inside a crest or a raised spring can have
        // depth -1 too. Preserve its native underwater transmission.
        if crest || (flags&WET)!=0u {
            var immersed=wetAt(origin,peak);
            if (flags&(WET|DRY))!=0u {
                let code=editAt(origin);
                if (code&(WET|DRY))!=0u {immersed=(code&WET)!=0u;}
            }
            if immersed {return vec4f(0.);}
        }
        if (flags&(PLACED|WET))!=0u {
            let limit=min(t+.125,HORIZON_RANGE)*16.;
            let hit=editRayTo(origin,sg,d,PLACED|WET,32000000,limit);
            if hit.t>view.eye.w && hit.t<=limit {
                t=hit.t*.0625;
                surfaceCell=origin+sg*hit.delta;
                surfaceFace=hitFace(hit.delta,d,sg);
                overrideCode=editAt(surfaceCell);
            }
        }
    }
    if t>1e8 {return vec4f(0.);}
    let r=min(t*lengthXZ,HORIZON_RANGE);
    let q=eye.xz/1024.+dir.xz*(r/(64.*lengthXZ));
    var land=vec3f(horizonColumn(q,r),horizonClimate(q,r));
    if t*lengthXZ>HORIZON_RANGE {land.x= -100.;}
    let xy=vec2i(floor(q*1024.));
    var p=vec3i(xy.x,i32(round(max(0.,land.x)*16.))-1440,xy.y);
    if overrideCode!=0u {p=surfaceCell;}
    var rgb:vec3f;
    if (overrideCode&PLACED)!=0u {
        let pigment=unpack4x8unorm(editWord(overrideCode&15u)).rgb;
        rgb=horizonLit(p,surfaceFace,pigment,1.);
    } else if land.x<=0. || (overrideCode&WET)!=0u {
        if overrideCode==0u {
            p.y+=(swellFixed(p.xz)-524288)>>20u;
            surfaceFace=vec3f(0.,1.,0.);
        }
        rgb=horizonOcean(dir,p,surfaceFace,land,q,r,peak);
    } else {
        rgb=horizonLand(dir,p,q,r,t,land);
    }
    // Reuse the exact Earth optical columns and the same local effects
    // as a native hit. No extra haze or fade at the aperture.
    rgb=atmosphereAt(rgb,vec3f(0.),p,t*16.,land.yz);
    rgb=skyVolume(rgb,dir,t*16.);
    rgb=nearAir(rgb,dir,t*16.);
    return vec4f(rgb,1.);
}

@compute @workgroup_size(8,8)
fn shadeHorizon(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=view.size.xy) {return;}
    let i=id.x+view.size.x*id.y;
    let original=pixels[i];
    let depth=bitcast<f32>(original.x);
    var extension=vec4f(0.);
    if depth== -1. {extension=horizonSample(pixelDir(id.xy));}
    if extension.w>0. {
        storeRadiance(i,depth,extension.rgb);
    } else if SPATIAL_SAMPLES>1u {
        let tail=pixels[3u*view.size.x*view.size.y+i];
        storeRadiance(i,depth,bitcast<vec3f>(vec3u(original.y,tail)));
    }
}
