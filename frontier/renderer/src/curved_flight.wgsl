// The tangent chart fixes x,z and uses radial altitude for voxel y.
// Time is measured in units of one Q22 direction vector. Horizontal
// crossings use a Q19 numerator and the same eye as flat flight.
const BASE_RADIUS=101937440; // 6371000 * 16 + 1440
const SHELL_Q=i64(524288);
struct ShellRay {rho:i64, rv:f64, norm:i64, dx:vec2i, v:i64, phase:vec2i}
struct ShellCursor {xz:vec2i, y:i32, up:bool, time:f64, axis:i32}
struct Border {n:i64,m:i32,axis:i32}

fn shellRay(eyeY:i32,f:vec3i,dir:vec3i)->ShellRay {
    // Radial cell indices denote centres. f is measured from the floor.
    let rho=i64(BASE_RADIUS+eyeY)*SHELL_Q+i64(f.y-262144);
    let a=vec3<i64>(dir);
    let phase=(f.xz*select(vec2i(-1),vec2i(1),dir.xz>=vec2i(0)))&vec2i(524287);
    let rv= -f64(rho)*f64(a.y)/524288.lf;
    return ShellRay(rho,rv,a.x*a.x+a.y*a.y+a.z*a.z,abs(dir.xz),-a.y,phase);
}

// The old exact tests at half-cell walls fit a single residual word.
// Q19 needs two. Use signed high and unsigned low limbs modulo 2^128
// only for near-tangencies and nearly coincident wall crossings.
struct ShellWide {lo:i64,hi:i64}
fn shellMul(a:i64,b:i64)->ShellWide {
    let mask=i64(0xffffffffu);
    let x=a&mask;
    let y=b&mask;
    let u=a>>32u;
    let v=b>>32u;
    let mid=u*y+(((x*y)>>32u)&mask);
    let hi=u*v+(mid>>32u)+((v*x+(mid&mask))>>32u);
    return ShellWide(a*b,hi);
}
fn shellProduct(a:i64,b:i64,c:i64)->ShellWide {
    let p=shellMul(a,b);
    let q=shellMul(p.lo,c);
    return ShellWide(q.lo,q.hi+(p.hi+select(i64(0),i64(1),p.lo<i64(0)))*c);
}
fn shellAdd(a:ShellWide,b:ShellWide)->ShellWide {
    let lo=a.lo+b.lo;
    let carry=select(i64(0),i64(1),bitcast<u64>(lo)<bitcast<u64>(a.lo));
    return ShellWide(lo,a.hi+b.hi+carry);
}
fn shellValue(a:ShellWide)->f64 {
    let hi=a.hi+select(i64(0),i64(1),a.lo<i64(0));
    return f64(hi)*18446744073709551616.lf+f64(a.lo);
}
fn disc4(r:ShellRay,b:i32)->f64 {
    let twice=f64(r.rho)/262144.lf;
    let disc=f64(r.norm)*(f64(b)-twice)*(f64(b)+twice)+4.lf*r.rv*r.rv;
    if abs(disc)<1.e26lf {
        // Here |disc| * 2^38 < 2^125. Individual products may wrap.
        let wall=i64(b)*SHELL_Q;
        let radius=i64(2)*r.rho;
        let a=shellProduct(wall,wall,r.norm);
        let c=shellProduct(-radius,radius,r.norm-r.v*r.v);
        return shellValue(shellAdd(a,c))/274877906944.lf;
    }
    return disc;
}
fn radial(r:ShellRay,t:f64)->f64 {
    let rho=f64(r.rho)/524288.lf;
    return sqrt(rho*rho+t*(t*f64(r.norm)-2.lf*r.rv))-f64(BASE_RADIUS);
}
// Sign of the distance from the radial wall at an exact lateral event.
// At 1e-4 cells or closer, the Q19 scaled residual fits in 100 bits.
fn wallResidual(r:ShellRay,e:Border,b:i32)->f64 {
    let m=i64(e.m);
    let twice=i64(2)*r.rho;
    let wall=i64(b)*SHELL_Q;
    let a=shellProduct(i64(4)*e.n,e.n,r.norm);
    let c=shellProduct(i64(-8)*e.n,r.rho,r.v*m);
    let d=shellProduct(twice-wall,twice+wall,m*m);
    return shellValue(shellAdd(shellAdd(a,c),d));
}
fn afterTurn(r:ShellRay,e:Border)->bool {
    let v=f64(e.n)*f64(r.norm)-524288.lf*r.rv*f64(e.m);
    if abs(v)>1.e16lf {return v>0.lf;}
    return r.norm*e.n-r.rho*r.v*i64(e.m)>=i64(0);
}
fn lateralBorder(r:ShellRay,end:vec2i,last:bool)->Border {
    let n=vec2<i64>(end+1)*SHELL_Q-vec2<i64>(r.phase);
    let m=r.dx;
    if m.x==0 || (last && n.x<=i64(0)) {return Border(n.y,m.y,3);}
    if m.y==0 || (last && n.y<=i64(0)) {return Border(n.x,m.x,1);}
    let diff=f64(n.x)*f64(m.y)-f64(n.y)*f64(m.x);
    var x=select(diff<=0.lf,diff>=0.lf,last);
    if abs(diff)<1.e12lf {
        let exact=n.x*i64(m.y)-n.y*i64(m.x);
        x=select(exact<=i64(0),exact>=i64(0),last);
    }
    if x {return Border(n.x,m.x,1);}
    return Border(n.y,m.y,3);
}
fn shellLateral(r:ShellRay,e:Border)->ShellCursor {
    let t=f64(e.n)/(524288.lf*f64(e.m));
    let up=afterTurn(r,e);
    let h=radial(r,t);
    let k=i32(floor(h));
    var y=i32(floor(h+.5lf));
    var axis=e.axis;
    if abs(h-f64(k)-.5lf)<.0001lf {
        let b=2*(BASE_RADIUS+k)+1;
        let rem=wallResidual(r,e,b);
        y=k+i32(rem>0.lf || (up && rem==0.lf));
        if rem==0.lf && disc4(r,b)>0.lf {axis=min(axis,2);}
    }
    let a=select(0u,1u,e.axis==1);
    let d=r.dx[a];
    let phase=r.phase[a];
    var other=i32(floor(t*f64(d)+f64(phase)/524288.lf));
    let unit=i64(e.m)*SHELL_Q;
    let delta=e.n*i64(d)-(i64(other)*SHELL_Q-i64(phase))*i64(e.m);
    other+=i32(delta>=unit)-i32(delta<i64(0));
    if a==0u && other>0 && (delta==i64(0) || delta==unit) {axis=1;}
    var q=vec2i(i32((e.n+SHELL_Q-i64(1))>>19u));
    q[a]=other;
    return ShellCursor(q,y,up,t,axis);
}
// Recover a near-tie with either lateral wall using the radial sign.
// Rationalise the descending root near the initial altitude.
fn shellWall(r:ShellRay,b:i32,up:bool,disc:f64)->ShellCursor {
    let positive=r.rv+.5lf*sqrt(disc);
    let rho=f64(r.rho)/524288.lf;
    let wall=.5lf*f64(b);
    let t=select((rho-wall)*(rho+wall)/positive,positive/f64(r.norm),up);
    var q=vec2i(0);
    var axis=2;
    for(var a=0u;a<2u;a++) {
        let d=r.dx[a];
        let h=t*f64(d)+f64(r.phase[a])/524288.lf;
        let k=i32(round(h));
        q[a]=i32(floor(h));
        if d>0 && k>0 && abs(h-f64(k))<.0001lf {
            let e=Border(SHELL_Q*i64(k)-i64(r.phase[a]),d,1);
            let rising=afterTurn(r,e);
            var through=up;
            if rising==up {
                let rem=wallResidual(r,e,b);
                through=select(rem>=0.lf,rem<=0.lf,up);
                if rem==0.lf && a==0u {axis=1;}
            }
            q[a]=k-1+i32(through);
        }
    }
    return ShellCursor(q,(b+select(-1,1,up))/2-BASE_RADIUS,up,t,axis);
}
fn shellTurn(r:ShellRay)->ShellCursor {
    let t=r.rv/f64(r.norm);
    let h=radial(r,t);
    let k=i32(floor(h));
    var y=i32(floor(h+.5lf));
    if abs(h-f64(k)-.5lf)<.0001lf {
        y=k+i32(disc4(r,2*(k+BASE_RADIUS)+1)<=0.lf);
    }
    var q=vec2i(0);
    var axis=2;
    for(var a=0u;a<2u;a++) {
        let x=f64(r.dx[a])*t+f64(r.phase[a])/524288.lf;
        let j=i32(round(x));
        q[a]=i32(floor(x));
        if j>0 && abs(x-f64(j))<.0001lf {
            let rem=r.rho*r.v*i64(r.dx[a])-r.norm*(SHELL_Q*i64(j)-i64(r.phase[a]));
            q[a]=j-1+i32(rem>=i64(0));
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
    if e.m!=0 && e.n<=SHELL_Q*i64(4*e.m) {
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
    let eye=view.cell.xyz-vec3i((view.phase.xyz==vec3i(0))&(ray<vec3i(0)))*vec3i(1,0,1);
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
    let r=shellRay(eye.y,view.phase.xyz,ray);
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
                if f64(side.n)*lengthQ<=f64(view.eye.w)*f64(side.m)*524288.lf {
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
                    if wall.m>0 {last=min(last,f64(wall.n)/(f64(wall.m)*524288.lf));}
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
