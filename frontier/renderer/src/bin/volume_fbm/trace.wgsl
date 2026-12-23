struct View {
    eye:vec4f,forward:vec4f,right:vec4f,up:vec4f,
    size:vec4u,origin:vec4i,
}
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
fn value(p:vec3i,k:u32,a:i32)->i32 {
    if k==10u {return (i32(grid[index3(p)])<<16u)>>16u;}
    return (i32(hash(p,k))&(2*a-1))-a;
}
// Sort fractional coordinates, then follow three edges of the simplex.
fn sample3(p:vec3i,k:u32,a:i32)->vec4i {
    let n=1i<<k;
    let q=p>>vec3u(k);
    let f=p&vec3i(n-1);
    let u=vec3i(vec3<bool>(f.x>=max(f.y,f.z),f.y>f.x && f.y>=f.z,f.z>max(f.x,f.y)));
    let v=vec3i(vec3<bool>(f.x>=min(f.y,f.z),f.y>f.x || f.y>=f.z,f.z>min(f.x,f.y)));
    let c0=value(q,k,a);
    let c1=value(q+u,k,a);
    let c2=value(q+v,k,a);
    let c3=value(q+1,k,a);
    let grad=u*(c1-c0)+(v-u)*(c2-c1)+(1-v)*(c3-c2);
    return vec4i(grad,c0*n+dot(grad,f));
}
fn upper(a:i32,b:i32,c:i32,d:i32,sg:i32)->i32 {
    let v=vec4i(a,b,c,d)*sg;
    return max(0,max(max(v.x,v.y),max(v.z,v.w)));
}
fn vertex(i:i32)->i32 {return (i32(grid[i])<<16u)>>16u;}
// Caps keep products within i32. Check the rounded quotient before use.
fn extent(w:vec3i,budget:i32,lip:i32)->vec3i {
    let limit=w*max(0,budget);
    let q=vec3i(min(vec3f(1023.),vec3f(limit)/f32(lip)));
    return q-vec3i(q*lip>limit);
}
override CACHE:bool=false;
@group(0) @binding(5) var<storage,read_write> bricks:array<i32>;
const COUNT=225*225*49;
@compute @workgroup_size(125)
fn expand(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) idx:u32) {
    let b=i32(group.x+group.y*256u);
    let n=bricks[COUNT];
    if b>=n {return;}
    let tile=bricks[COUNT+2+b];
    let base=view.origin.xyz+vec3i(tile%225,tile/50625,(tile/225)%225);
    let j=i32(idx);
    let p=base*1024+vec3i(j%5,j/25,j/5%5)*256;
    // On the last grid plane extrapolate within the closed boundary
    // simplex. The vertex opposite the upper plane has zero weight.
    let limit=(view.origin.xyz+vec3i(224,48,224))*1024;
    let anchor=min(p,limit-1);
    let coarse=sample3(anchor,10u,64);
    let value64=coarse.w+dot(p-anchor,coarse.xyz);
    bricks[COUNT+2+bricks[COUNT+1]+125*bricks[tile]+j]=(value64+sample3(p,9u,32).w+sample3(p,8u,32).w)>>8u;
}
fn control(i:i32)->i32 {
    if CACHE {return bricks[i];}
    return vertex(i);
}

override EXACT:bool=false;
struct Proof {g:vec3i,budget:i32}
fn classify(p:vec3i,sg:vec3i,w:vec3i)->Proof {

    // Use integer weights w to stretch the proven box along the ray.
    // With upper slopes L, dot(L, extent) cannot exceed the air budget.
    var tail=28352-24576*i32(CACHE);
    var shift=1016-768*i32(CACHE);
    let side=1024-768*i32(CACHE);
    var i=index3(p>>vec3u(10));
    if CACHE {
        let b=bricks[i];
        if b<0 {return Proof(vec3i(0),-1);}
        let offset=(p>>vec3u(8))&vec3i(3);
        i=COUNT+2+bricks[COUNT+1]+125*b+dot(offset,vec3i(1,25,5));
    }
    let z=225-220*i32(CACHE);
    let y=z*z;
    let a0=control(i);let b0=control(i+1);let c0=control(i+z);let d0=control(i+z+1);
    let a1=control(i+y);let b1=control(i+y+1);let c1=control(i+y+z);let d1=control(i+y+z+1);
    let mx=max(vec4i(a0,b0,c0,d0),vec4i(a1,b1,c1,d1));
    if max(max(mx.x,mx.y),max(mx.z,mx.w))*side<=shift-tail {return Proof(vec3i(0),1024);}
    let slopes=vec3i(upper(b0-a0,d0-c0,b1-a1,d1-c1,sg.x)
        ,upper(a1-a0,b1-b0,c1-c0,d1-d0,sg.y)
        ,upper(c0-a0,d0-b0,c1-a1,d1-b1,sg.z));
    var lip=1+dot(w,slopes);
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
    if !CACHE && (density+tail-shift)*16> -lip && density<=tail {
        density+=sample3(p,9u,32).w;
        tail-=16384; lip+=scale*63;
        density+=sample3(p,8u,32).w;
        shift=248;fine+=126;tail-=8192; lip+=scale*63;
    }
    if (density+tail-shift)*16> -lip && density<=tail {
        density+=sample3(p,7u,16).w;
        tail-=2048; lip+=scale*31;
        density+=sample3(p,6u,16).w;
        shift=56;fine+=62;tail-=1024; lip+=scale*31;
    }
    if (density+tail-shift)*16> -lip && density<=tail {
        density+=sample3(p,5u,16).w;
        tail-=512; lip+=scale*31;
        density+=sample3(p,4u,8).w;
        tail-=128; lip+=scale*15;
        density+=sample3(p,3u,8).w;
        shift=0;fine+=61;tail-=64; lip+=scale*15;
    }
    return Proof(slopes+fine,select(shift-density-tail,-1,density>tail));
}
// Cross the first face of a proven-empty box. Use floating point only
// to predict a crossing. Exact integer residuals correct both round-off
// and ties. Products wrap mod 2^32, but their small differences fit i32.
struct Step {delta:vec3i,face:vec3f,t:f32}
fn advance(edge:vec3i,d:vec3u,sign:vec3i)->Step {
    let num=vec3u(edge*2+1);
    let dt=vec3f(num)/vec3f(max(d,vec3u(1u)));
    let best=min(dt.x,min(dt.y,dt.z));
    if best>0.047 {return Step(vec3i(0),vec3f(0.),100000.);}
    // Compare x/y, y/z, z/x simultaneously. For close crossings the
    // wrapped cross-product difference fits i32 and resolves the order.
    let near=abs(vec3f(num)-dt.yzx*vec3f(d))<vec3f(.25);
    let diff=vec3i(num*d.yzx-num.yzx*d);
    let before=select(dt<dt.yzx,diff<vec3i(0),near);
    let tied=near & (diff==vec3i(0));
    let x=(before.x || tied.x) && !before.z;
    let y=!x && (before.y || tied.y);
    let axis=vec3u(vec3<bool>(x,y,!x && !y));
    let n=dot(num,axis);let den=dot(d,axis);
    let ratio=f32(n)/f32(den);
    var q=vec3u(.5*(vec3f(d)*ratio+1.));
    let residual=vec3i(d*n-2u*q*den);
    q+=select(vec3u(0u),vec3u(1u),residual>=vec3i(i32(den)));
    q-=select(vec3u(0u),vec3u(1u),residual<vec3i(-i32(den)));
    // A ray may cross another cell face exactly as it exits the
    // certified box. Choose X then Y then Z independently of box size.
    let crossed=d*n==(2u*q-1u)*den;
    let face=-vec3f(sign)*select(select(vec3f(0,0,1),vec3f(0,1,0),crossed.y),vec3f(1,0,0),crossed.x);
    return Step(vec3i(q),face,ratio*length(vec3f(d))*.5);
}
// Fixed world-space material fields. Use both the native face and local
// rock slope. The lighting probes never participate in visibility.
fn color(p:vec3i,face:vec3f,t:f32,sky:vec3f)->vec3f {
    let coarse=sample3(p,10u,64);
    var grad=coarse.xyz;
    var vein=0.;
    for(var k=9i;k>=3;k--){
        let a=32i>>u32((10-k)/3);
        let v=sample3(p,u32(k),a);
        grad+=select(v.xyz,vec3i(0),k<5);
        vein+=f32(k-2)*.115*f32(v.w)/f32(a<<u32(k));
    }
    // Centre differences across one knot spacing soften the material
    // boundaries of the piecewise-linear field without moving any cell.
    let dx=vec3i(512,0,0);
    let smoothGrad=vec3f(vec3i(
        sample3(p+dx,10u,64).w-sample3(p-dx,10u,64).w,
        sample3(p+dx.zxy,10u,64).w-sample3(p-dx.zxy,10u,64).w,
        sample3(p+dx.yzx,10u,64).w-sample3(p-dx.yzx,10u,64).w))/1024.;
    let rockGrad=vec3f(grad-coarse.xyz)+mix(smoothGrad,vec3f(coarse.xyz),.23);
    let broad=normalize(-smoothGrad+vec3f(0.,.01,0.));
    let normal=normalize(-rockGrad+vec3f(0.,.01,0.)+face*26.);
    let sun=normalize(vec3f(-.94,.55,.13));
    let y=f32(p.y)/16.;
    let h=f32(hash(p,0u)&255u)/255.;
    let slope=.35*normal.y+.65*broad.y;
    let climate=f32(sample3(p+vec3i(-315,120,480),11u,64).w)/131072.;
    let soil=smoothstep(-1.05,1.12,.57*vein+.08*h+.95*climate);
    let rock=mix(vec3f(.129,.122,.113),vec3f(.34,.29,.258),soil);
    let meadow=mix(vec3f(.018,.073,.041),vec3f(.245,.255,.074),soil);
    let green=smoothstep(.45,.82,slope+.032*vein+.07*climate)*(1.-smoothstep(125.,305.,y-61.*climate));
    let drift=y+99.*slope-18.*vein+7.*h-42.*climate;
    let snow=smoothstep(340.,380.,drift)*smoothstep(.12,.51,slope);
    let base=mix(mix(rock,meadow,green),vec3f(.78,.865,.96),snow)*(.87+.23*h);
    var shade=1.;
    for(var i=1;i<=6;i++){
        let l=290+i*i*43;
        let q=p+vec3i(sun*f32(l));
        if q.y>=24576 {break;}
        let b=sample3(q,10u,64).w-coarse.w;
        shade=min(shade,smoothstep(-.15,.43,-f32(b)/(192.*f32(l))));
    }
    let direct=max(0.,dot(normal,sun))*(.88+.12*dot(face,sun))*shade;
    let ambient=vec3f(.173,.255,.385)*(.53+.47*slope)*(.83+.17*face.y);
    let light=ambient+direct*vec3f(1.52,1.22,.87);
    let haze=1.-exp(-t*.0000062);
    let air=mix(vec3f(.135,.277,.485),sky,smoothstep(8000.,100000.,t));
    return mix(base*light,air,haze);
}
// An affine upper envelope anchored at the nearest cube corner. Along
// each oriented axis, every simplex derivative equals a parallel edge
// difference. Maximize the envelope over the clipped slab's eight corners.
fn planeAir(tile:vec3i,low:vec3i,high:vec3i)->bool {
    let j=index3(tile);
    if (grid[j]>>16u)>0u {return true;}
    let lo=max(low-tile*1024,vec3i(0));
    let hi=min(high-tile*1024,vec3i(1023));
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
    return a*1024+dot(slope,select(v,w,slope>vec3i(0)))+27336<=0;
}

override WIDTH:u32=0u;
@group(0) @binding(4) var<storage,read_write> prefix:array<i32>;
fn pixelDir(id:vec2u)->vec3f {
    let uv=(vec2f(id)+.5)*2./vec2f(view.size.xy)-1.;
    return normalize(view.forward.xyz+uv.x*view.right.xyz-uv.y*view.up.xyz);
}
// Integer bounds on all quantized rays, including partial screen tiles.
// Slabs are measured in units of the Q22 ray parameter times 2^22.
// Expand each axis by half a cell for the native centre displacement.
@compute @workgroup_size(8,8)
fn beam(@builtin(global_invocation_id) id:vec3u) {
    let first=id.xy*WIDTH;
    if any(first>=view.size.xy){return;}
    let last=min(first+WIDTH,view.size.xy);
    var low=vec3i(5000000);var high=-low;
    for(var y=first.y;y<last.y;y++){
        for(var x=first.x;x<last.x;x++){
            let r=vec3i(round(pixelDir(vec2u(x,y))*4194304.));
            low=min(low,r);high=max(high,r);
        }
    }
    low=low>>vec3u(10);
    high=(high+1023)>>vec3u(10);
    var start=0;
    let eye=vec3i(view.eye.xyz);
    loop {
        if start>=96000 {break;}
        let end=min(start+512,96000);
        let lo=eye+((min(low*start,low*end)-2048)>>vec3u(12));
        let hi=eye+((max(high*start,high*end)+2048)>>vec3u(12));
        let a=lo>>vec3u(10);let b=hi>>vec3u(10);
        if a.y< -24 || any(b-a>vec3i(1)) {break;}
        var clear=true;
        for(var y=a.y;y<=min(23,b.y);y++){
            for(var z=a.z;z<=b.z;z++){
                for(var x=a.x;x<=b.x;x++){
                    clear=clear && planeAir(vec3i(x,y,z),lo,hi);
                }
            }
        }
        if !clear {break;}
        start=end;
    }
    prefix[id.x+id.y*((view.size.x+WIDTH-1u)/WIDTH)]=start;
}

@compute @workgroup_size(8,8)
fn trace(@builtin(global_invocation_id) id:vec3u){
    if any(id.xy>=view.size.xy){return;}
    let i=id.x+id.y*view.size.x;
    let dir=pixelDir(id.xy);
    let ray=vec3i(round(dir*4194304.));
    let d=vec3u(abs(ray));
    let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
    let eye=vec3i(view.eye.xyz);
    var q=vec3i(0);var t=0.;var face=vec3f(0.,1.,0.);
    if WIDTH>0u {
        let width=max(WIDTH,1u);
        let until=prefix[id.x/width+(id.y/width)*((view.size.x+width-1u)/width)];
        if until>0 {
            // Cross a face no later than the certified end. Re-enter
            // the normal traversal at the exact native cell and face.
            let edge=max(vec3i(0),(vec3i(d>>vec3u(10))*until-2048)>>vec3u(12));
            let next=advance(edge,d,sg);
            q=next.delta;t=next.t;face=next.face;
        }
    }
    let sky=mix(vec3f(.84,.87,.94),vec3f(.045,.199,.52),1.-exp(-4.1*max(0.,dir.y+.025)));
    var rgb=sky;var depth=-1.;var p=eye;var steps=0u;
    loop {
        if t>view.eye.w {break;}
        steps++;
        p=eye+sg*q;
        var edge=q;
        var proof=Proof(vec3i(0),-1);
        var wall=q;
        let w=vec3i(abs(dir)*124.)+4;
        if p.y>=24576 {
            if sg.y>0 || d.y==0u {break;}
            edge=vec3i(200000,q.y+p.y-24576,200000);
        } else if p.y< -24064 {
            depth=t*.0625;rgb=vec3f(.11);break;
        } else {
            let tag=grid[index3(p>>vec3u(10))]>>16u;
            if tag>0u {
                let mask=(1i<<(9u+tag))-1;
                let local=(p-(view.origin.xyz*1024))&vec3i(mask);
                edge+=select(local,vec3i(mask)-local,sg>vec3i(0));
            } else {
                proof=classify(p,sg,w);
                if proof.budget<0 {
                    depth=t*.0625;break;
                }
                let mask=1023-768*i32(CACHE);
                let f=p&vec3i(mask);
                wall=q+select(f,mask-f,sg>vec3i(0));
                edge=min(wall,q+extent(w,proof.budget,1+dot(w,proof.g)));
            }
        }
        var next=advance(edge,d,sg);
        // Exact crossing-count prefix. After a guaranteed jump, retest
        // the first exterior cell against the SAME local slope budget.
        if EXACT && proof.budget>=0 {
            loop {
                if next.t>view.eye.w || any(next.delta>wall) {break;}
                let left=proof.budget-dot(next.delta-q,proof.g);
                if left<0 {break;}
                let extra=extent(w,left,1+dot(w,proof.g));
                next=advance(min(wall,next.delta+extra),d,sg);
            }
        }
        if next.t<=96000. && all(next.delta==q){depth=-2.;rgb=vec3f(1.,0.,1.);break;}
        t=next.t;q=next.delta;face=next.face;
    }
    if depth>=0. && p.y>= -24064 {rgb=color(p,face,t,sky);}
    pixels[i]=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(pow(max(rgb,vec3f(0.)),vec3f(.454545)),1.)));
    if view.size.w>0u {reports[i]=Report(p,u32(depth>=0.),ray,steps);}
}
