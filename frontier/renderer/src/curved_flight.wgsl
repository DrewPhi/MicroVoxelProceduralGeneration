
// The tangent chart fixes x,z and uses radial altitude for voxel y.
// Time is measured in units of one Q22 direction vector. All positions
// below are relative to the original eye in x,z and absolute in y.
const BASE_RADIUS=101937440; // 6371000 * 16 + 1440
struct ShellRay {rho:i32, rv:i64, norm:i64, dx:vec2i}
struct ShellCursor {xz:vec2i, y:i32, up:bool, time:f64, axis:i32}
struct Border {n:i32,m:i32,axis:i32}

fn shellRay(eyeY:i32,dir:vec3i)->ShellRay {
    let rho=BASE_RADIUS+eyeY;
    let a=vec3<i64>(dir);
    return ShellRay(rho,-i64(rho)*a.y,a.x*a.x+a.y*a.y+a.z*a.z,abs(dir.xz));
}
// Return four times the discriminant. Close to a double root, recover
// the low word modulo 2^64. The double prediction has absolute error
// much less than 2^63, so it uniquely selects the missing high word.
// This also keeps lateral root prediction accurate at grazing angles.
fn disc4(r:ShellRay,b:i32)->f64 {
    let lo=i64(b-2*r.rho);
    let hi=i64(b+2*r.rho);
    let disc=f64(r.norm)*f64(lo*hi)+4.lf*f64(r.rv)*f64(r.rv);
    if abs(disc)<1.e25lf {
        let low=f64(r.norm*lo*hi+i64(4)*r.rv*r.rv);
        let unit=18446744073709551616.lf;
        return round((disc-low)/unit)*unit+low;
    }
    return disc;
}
fn radial(r:ShellRay,t:f64)->f64 {
    return sqrt(f64(r.rho)*f64(r.rho)+t*(t*f64(r.norm)-2.lf*f64(r.rv)))-f64(BASE_RADIUS);
}
// Sign at a rational x/z crossing within 1e-5 cells of a half wall.
// m<=2^23, so 4 m^2 (radius+wall) * 1e-5 < 6.1e17.
fn wallResidual(r:ShellRay,e:Border,b:i32)->i64 {
    let n=i64(e.n);
    let m=i64(e.m);
    return i64(4)*n*(r.norm*n-i64(2)*r.rv*m)
         +i64(2*r.rho-b)*i64(2*r.rho+b)*m*m;
}
fn afterTurn(r:ShellRay,e:Border)->bool {
    let k=f64(r.norm)*f64(e.n)-f64(r.rv)*f64(e.m);
    if abs(k)>1.e8lf {return k>0.lf;}
    return r.norm*i64(e.n)-r.rv*i64(e.m)>=i64(0);
}
fn lateralBorder(r:ShellRay,end:vec2i,last:bool)->Border {
    let n=2*end+1;
    let m=2*r.dx;
    if m.x==0 || (last && n.x<=0) {return Border(n.y,m.y,3);}
    if m.y==0 || (last && n.y<=0) {return Border(n.x,m.x,1);}
    let a=i64(n.x)*i64(m.y);
    let b=i64(n.y)*i64(m.x);
    if select(a<=b,a>=b,last) {return Border(n.x,m.x,1);}
    return Border(n.y,m.y,3);
}
fn shellLateral(r:ShellRay,e:Border)->ShellCursor {
    let t=f64(e.n)/f64(e.m);
    let up=afterTurn(r,e);
    let h=radial(r,t);
    let k=i32(floor(h));
    var y=i32(floor(h+.5lf));
    var axis=e.axis;
    if abs(h-f64(k)-.5lf)<.00001lf {
        let b=2*(BASE_RADIUS+k)+1;
        let rem=wallResidual(r,e,b);
        y=k+i32(rem>i64(0) || (up && rem==i64(0)));
        if rem==i64(0) && disc4(r,b)>0.lf {axis=min(axis,2);}
    }
    let a=select(0u,1u,e.axis==1);
    // Product fits the significand. A non-tie is at least 1/m
    // from a half-integer, more than 32 ulps over this chart.
    // Some backends lower division to reciprocal and multiply.
    // Repair exact ties by comparing doubled integer numerators.
    let twice=i64(2*e.n)*i64(r.dx[a]);
    var other=i32(floor(f64(e.n)*f64(r.dx[a])/f64(e.m)+.5lf));
    let delta=twice-i64(2*other-1)*i64(e.m);
    if delta>=i64(2*e.m) {other++;}
    if a==0u && (delta==i64(0) || delta==i64(2*e.m)) {axis=1;}
    var q=vec2i((e.n+1)/2);
    q[a]=other;
    return ShellCursor(q,y,up,t,axis);
}
// Side crossings coincident with the shell crossing enter together.
// disc4 uses exact integer recovery near tangency, so prediction error
// in the rounded lateral counts is far below one cell.
fn shellWall(r:ShellRay,b:i32,up:bool,disc:f64)->ShellCursor {
    let dt=.5lf*sqrt(disc);
    let t=(f64(r.rv)+select(-dt,dt,up))/f64(r.norm);
    var q=vec2i(0);
    var axis=2;
    for(var a=0u;a<2u;a++) {
        let d=r.dx[a];
        let h=t*f64(d);
        let k=i32(floor(h));
        q[a]=i32(floor(h+.5lf));
        if d>0 && abs(h-f64(k)-.5lf)<.00001lf {
            let e=Border(2*k+1,2*d,1);
            let rising=afterTurn(r,e);
            var through=up;
            if rising==up {
                let rem=wallResidual(r,e,b);
                through=select(rem>=i64(0),rem<=i64(0),up);
                if rem==i64(0) && a==0u {axis=1;}
            }
            q[a]=k+i32(through);
        }
    }
    return ShellCursor(q,(b+select(-1,1,up))/2-BASE_RADIUS,up,t,axis);
}
fn shellTurn(r:ShellRay)->ShellCursor {
    let t=f64(r.rv)/f64(r.norm);
    let h=radial(r,t);
    let k=i32(floor(h));
    var y=i32(floor(h+.5lf));
    if abs(h-f64(k)-.5lf)<.00001lf {
        y=k+i32(disc4(r,2*(k+BASE_RADIUS)+1)<=0.lf);
    }
    var q=vec2i(0);
    var axis=2;
    for(var a=0u;a<2u;a++) {
        let x=f64(r.dx[a])*t;
        let j=i32(floor(x));
        q[a]=i32(floor(x+.5lf));
        if abs(x-f64(j)-.5lf)<.00001lf {
            let rem=i64(2)*r.rv*i64(r.dx[a])-r.norm*i64(2*j+1);
            q[a]=j+i32(rem>=i64(0));
            if rem==i64(0) && axis==2 {axis=1+2*i32(a);}
        }
    }
    return ShellCursor(q,y,true,t,axis);
}
fn shellAdvance(r:ShellRay,p:ShellCursor,span:vec3i)->ShellCursor {
    let b=2*(BASE_RADIUS+p.y)+select(-1,1,p.up)*(2*span.y+1);
    let e=lateralBorder(r,p.xz+span.xz,false);
    // A nearly vertical ray may have its next side wall outside
    // the entire chart. Avoid evaluating the shell there.
    if e.m!=0 && e.n<=4*e.m {
        let side=shellLateral(r,e);
        if p.up==side.up && abs(side.y-p.y)<=span.y {return side;}
    }
    let disc=disc4(r,b);
    if disc<=0.lf {return shellTurn(r);}
    return shellWall(r,b,p.up,disc);
}

fn shellRank(c:ShellCursor,eyeY:i32)->u32 {
    // The descending and ascending arms occupy disjoint rank ranges
    // even for a ray that turns inside a voxel.
    return u32(c.xz.x+c.xz.y+eyeY+select(-c.y,49152+c.y,c.up));
}
// A crown certificate is clipped to one 16 m stencil. Its end is
// stored in oriented world coordinates, monotone on each radial arm.
fn shellBox(p:vec3i,sg:vec3i,w:vec3i,end:ptr<function,vec3i>)->vec3i {
    let tag=airTag(index3(p>>vec3u(10)));
    if tag==CROWN_AIR && (p.y&1023)>=224 {
        let local=p&vec3i(1023);
        return select(local-vec3i(0,224,0),1023-local,sg>vec3i(0));
    }
    if tag>0u && tag!=CROWN_AIR {
        let mask=(1i<<(9u+tag))-1;
        let local=(p-(view.origin.xyz*1024))&vec3i(mask);
        return select(local,vec3i(mask)-local,sg>vec3i(0));
    }
    let f=p&vec3i(255);
    treeStep=vec3i(256);treeWall=vec3i(256);
    let proof=classify(p,sg,w,*end-p*sg);
    if proof.budget<0 || plant>0 {
        if proof.budget<0 {plant=0;}
        return vec3i(-1);
    }
    let stencilEnd=select(f,255-f,sg>vec3i(0));
    *end=p*sg+min(crownEnd,stencilEnd);
    let wall=min(min(treeWall,treeStep),min(vec3i(proof.limit),stencilEnd));
    let g=proof.g;
    let span=extent(w,proof.budget,1+dot(w,g));
    let loose=proof.budget-dot(span,g);
    let x=i32(g.x<=loose);
    let more=loose-x*g.x;
    let y=i32(g.y<=more);
    let extra=vec3i(x,y,i32(g.z<=more-y*g.y));
    return min(wall,select(span+extra,vec3i(1023),g==vec3i(0)));
}

@compute @workgroup_size(8,8)
fn curvedTrace(@builtin(global_invocation_id) gid:vec3u) {
    let id=gid.xy+vec2u(view.size.w&65535u,view.size.w>>16u);
    if any(id>=view.size.xy) {return;}
    let i=id.x+id.y*view.size.x;
    let dir=pixelDir(id);
    let ray=vec3i(round(dir*4194304.));
    let eye=vec3i(view.eye.xyz);
    let first=(view.origin.w&8)!=0;
    let peak=lattice_view.ocean_grid.z+select(0,8,view.up.w>0.);
    var prior=0xffffffffu;
    if !first {prior=work.jobs[i].pixel;}
    var rank=0xffffffffu;
    var sea=SeaHit(eye,32000000.,0u,false,0u);
    var wet=false;
    var p=eye;var t=0.;var depth=-1.;var steps=0u;
    var face=vec3f(0.,1.,0.);
    var seaFace=face;
    let r=shellRay(eye.y,ray);
    let ceiling=select(i32(view.right.w),SKY,(view.origin.w&16)!=0);
    let top=2*(BASE_RADIUS+ceiling)-1;
    let disc=disc4(r,top);
    if ray.y<0 && disc>0.lf {
        let sgXZ=select(vec2i(-1),vec2i(1),ray.xz>=vec2i(0));
        let low=(view.origin.xz+16)*1024;
        let high=low+192*1024-1;
        let entry=max(vec2i(0),select(eye.xz-high,low-eye.xz,sgXZ>vec2i(0)));
        var c=shellWall(r,top,false,disc);
        let lengthQ=sqrt(f64(r.norm));
        if any(c.xz<entry) {
            if any((entry>vec2i(0)) & (r.dx==vec2i(0))) {
                c.time=100.lf;
            } else {
                let side=lateralBorder(r,entry-1,true);
                if f64(side.n)*lengthQ<=f64(view.eye.w)*f64(side.m) {
                    c=shellLateral(r,side);
                } else {c.time=100.lf;}
            }
        }
        let w=vec3i(abs(dir)*127.)+1;
        var crown=vec3i(-1000000000);
        loop {
            let dist=c.time*lengthQ;
            if dist>f64(view.eye.w) || c.y>=ceiling || c.y< -24576 {break;}
            let xz=eye.xz+sgXZ*c.xz;
            p=vec3i(xz.x,c.y,xz.y);
            let candidate=shellRank(c,eye.y);
            if !wet {
                if !owns(p) || candidate>=prior {break;}
                // An entry strictly below the first guaranteed wet layer
                // has already been occluded by water or ground. Likewise
                // on the rising branch if the minimum penetrated it.
                let trough= -1440-peak;
                if c.y<trough-1 || (c.up && disc4(r,2*(BASE_RADIUS+trough)-1)>0.lf) {break;}
                if (view.origin.w&16)!=0 {
                    // Minimise radial height on the entire owned segment.
                    // The closest point of the infinite line may lie
                    // before entry or beyond the first lateral exit.
                    let end=select(eye.xz-low,high-eye.xz,sgXZ>vec2i(0));
                    let wall=lateralBorder(r,end,false);
                    var last=f64(view.eye.w)/lengthQ;
                    if wall.m>0 {last=min(last,f64(wall.n)/f64(wall.m));}
                    let t0=max(c.time,min(last,f64(r.rv)/f64(r.norm)));
                    let floorY=i32(floor(radial(r,t0)))-2;
                    let bit=u32(view.origin.w>>5u);
                    atomicMax(&work.demand[bit],u32(SKY-floorY));
                    atomicOr(&work.count,1u<<bit);
                    return;
                }
            } else if f32(dist)>sea.t+4322. {break;}
            steps++;
            let sg=vec3i(sgXZ.x,select(-1,1,c.up),sgXZ.y);
            var span=shellBox(p,sg,w,&crown);
            if span.x<0 {
                if !wet {rank=candidate;}
                face=-vec3f(sg)*vec3f(vec3i(1,2,3)==vec3i(c.axis));
                t=f32(dist);depth=t*.0625;
                break;
            }
            if !wet {
                let v=p.y+1440;
                if v>=peak {
                    if !c.up {span.y=min(span.y,v-peak);}
                } else {
                    // Move within the intersection of dry air and
                    // empty rock. As in seaHit, a rise in altitude
                    // cannot close a positive gap to the sea.
                    var gap=0;
                    var radius=32000000;
                    if v>= -peak {
                        let wake=wakeAt(p.xz);
                        radius=wake.y;
                        gap=(v-wake.x)*1048576+524288-gameSwell(p.xz);
                    }
                    if gap<=0 {
                        wet=true;
                        rank=candidate;
                        sea=SeaHit(p,f32(dist),steps,false,u32(c.axis));
                        seaFace=-vec3f(sg)*vec3f(vec3i(1,2,3)==vec3i(c.axis));
                    } else {
                        let rounding=12*((peak*1024+4)/5)+8*5120;
                        let budget=max(0,(gap-1-rounding)>>4u);
                        let closing=select(65536,0,c.up);
                        let horizontal=1+(w.x+w.z)*lattice_view.ocean_grid.w;
                        let dy=min(span.y,extent(w,budget,horizontal+w.y*closing).y);
                        let reach=extent(w,budget-closing*dy,horizontal);
                        span=min(span,vec3i(min(radius,reach.x),dy,min(radius,reach.z)));
                    }
                }
            }
            let before=c.up;
            c=shellAdvance(r,c,span);
            if before!=c.up {crown=vec3i(-1000000000);}
        }
    }
    if (view.origin.w&16)!=0 || (!first && rank>=prior) {return;}
    work.jobs[i].pixel=rank;
    displayRay(i,eye,dir,ray,p,face,t,depth,steps,sea,seaFace,peak,wet,sea.t,false,vec3f(0.),vec3f(0.));
}
