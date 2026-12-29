// Analytic first visibility of a perspective pixel on a native volume.
// Jobs always carry disjoint subregions. Negative alpha means unresolved.
struct View {
    eye:vec4f, x:vec4f, down:vec4f, z:vec4f, size:vec4f,
}
@group(0) @binding(0) var<uniform> view:View;
@group(0) @binding(1) var<storage,read> offsets:array<u32>;
@group(0) @binding(2) var<storage,read> spans:array<vec2u>;
@group(0) @binding(3) var<storage,read> lights:array<vec4f>;
@group(0) @binding(4) var<storage,read_write> result:array<vec4f>;

struct Poly { s:vec2f,t:vec2f,u:vec2f,v:vec2f,a:vec2f,b:vec2f,c:vec2f,d:vec2f,e:vec2f,f:vec2f,g:vec2f,h:vec2f,n:u32 }
struct Job { poly:Poly, cell:vec2i, axis:i32, cursor:u32 }
var<private> todo:array<Job,8>;
var<private> count:u32;
var<private> failed:bool;
var<private> sum:vec4f;
var<private> dx:vec3f;
var<private> dz:vec3f;
var<private> down:vec3f;
var<private> stepDir:vec2i;
const SKY=vec4f(0.33,0.54,0.85,1.);

// Append into a register ring. Unused points repeat the first point.
fn push(p:ptr<function,Poly>,v:vec2f){
    if (*p).n==0u {
        *p=Poly(v,v,v,v,v,v,v,v,v,v,v,v,1u);
    } else {
        *p=Poly((*p).t,(*p).u,(*p).v,(*p).a,(*p).b,(*p).c,(*p).d,(*p).e,(*p).f,(*p).g,(*p).h,v,(*p).n+1u);
    }
}
fn edge(a:vec2f,b:vec2f,da:f32,db:f32,neg:ptr<function,Poly>,pos:ptr<function,Poly>) {
    if (da<0. && db>0.) || (da>0. && db<0.) {
        let v=a+(b-a)*(da/(da-db));
        push(neg,v);
        push(pos,v);
    }
    if db<=0. {push(neg,b);}
    if db>=0. {push(pos,b);}
}
fn split(p:ptr<function,Poly>,line:vec3f)->Poly {
    var take:Poly;
    if (*p).n==0u {return take;}
    let q=*p;
    let s=dot(line,vec3f(q.s,1.));
    let t=dot(line,vec3f(q.t,1.));
    let u=dot(line,vec3f(q.u,1.));
    let v=dot(line,vec3f(q.v,1.));
    let a=dot(line,vec3f(q.a,1.));
    let b=dot(line,vec3f(q.b,1.));
    let c=dot(line,vec3f(q.c,1.));
    let d=dot(line,vec3f(q.d,1.));
    let e=dot(line,vec3f(q.e,1.));
    let f=dot(line,vec3f(q.f,1.));
    let g=dot(line,vec3f(q.g,1.));
    let h=dot(line,vec3f(q.h,1.));
    let mn=min(min(min(a,b),min(c,d)),min(min(e,f),min(g,h)));
    let mx=max(max(max(a,b),max(c,d)),max(max(e,f),max(g,h)));
    if min(min(mn,min(u,v)),min(s,t))>=0. {return take;}
    if max(max(mx,max(u,v)),max(s,t))<=0. {(*p).n=0u; return q;}
    var keep:Poly;
    edge(q.h,q.s,h,s,&take,&keep);
    if q.n>11u {edge(q.s,q.t,s,t,&take,&keep);}
    if q.n>10u {edge(q.t,q.u,t,u,&take,&keep);}
    if q.n>9u {edge(q.u,q.v,u,v,&take,&keep);}
    if q.n>8u {edge(q.v,q.a,v,a,&take,&keep);}
    if q.n>7u {edge(q.a,q.b,a,b,&take,&keep);}
    if q.n>6u {edge(q.b,q.c,b,c,&take,&keep);}
    if q.n>5u {edge(q.c,q.d,c,d,&take,&keep);}
    if q.n>4u {edge(q.d,q.e,d,e,&take,&keep);}
    if q.n>3u {edge(q.e,q.f,e,f,&take,&keep);}
    edge(q.f,q.g,f,g,&take,&keep);
    edge(q.g,q.h,g,h,&take,&keep);
    if keep.n>12u || take.n>12u {failed=true;}
    if keep.n<3u {keep.n=0u;}
    if take.n<3u {take.n=0u;}
    *p=keep;
    return take;
}
fn cross2(a:vec2f,b:vec2f)->f32 {return a.x*b.y-a.y*b.x;}
fn paint(p:ptr<function,Poly>,c:vec4f) {
    if (*p).n==0u {return;}
    let q=*p;
    let a=q.s;
    let area=cross2(q.t-a,q.u-a)+cross2(q.u-a,q.v-a)
             +cross2(q.v-a,q.a-a)+cross2(q.a-a,q.b-a)+cross2(q.b-a,q.c-a)+cross2(q.c-a,q.d-a)+cross2(q.d-a,q.e-a)
             +cross2(q.e-a,q.f-a)+cross2(q.f-a,q.g-a)+cross2(q.g-a,q.h-a);
    sum+=c*(abs(area)*0.5);
}

fn enqueue(p:ptr<function,Poly>,cell:vec2i,axis:i32,cursor:u32) {
    if (*p).n<3u {return;}
    if count>=8u {failed=true;return;}
    todo[count]=Job(*p,cell,axis,cursor);
    count++;
}

fn fall(p:ptr<function,Poly>,cell:vec2i,drop:f32,c:vec4f) {
    let edge=cell+max(stepDir,vec2i(0));
    let dist=(vec2f(edge)-view.eye.xz)*vec2f(stepDir);
    let nx=cell+vec2i(stepDir.x,0);
    let nz=cell+vec2i(0,stepDir.y);
    var a=split(p,down*dist.x-dx*drop);
    if a.n>0u {
        var b=split(&a,dx*dist.y-dz*dist.x);
        enqueue(&b,nz,1,0u);
        enqueue(&a,nx,0,0u);
    }
    var b=split(p,down*dist.y-dz*drop);
    enqueue(&b,nz,1,0u);
    paint(p,c);
}

fn process(job:Job) {
    var p=job.poly;
    let k=job.cell;
    let side=i32(view.size.y);
    if any(k<vec2i(0)) || any(k>=vec2i(side)) {paint(&p,SKY); return;}
    let index=u32(k.y*side+k.x);
    let first=offsets[index]&0xffffffu;
    let end=offsets[index+1u]&0xffffffu;
    var shade=SKY;
    var drop=view.eye.y;
    if job.axis==2 {
        if first!=end {
            drop-=f32(spans[first].x>>8u);
            shade=lights[5u*spans[first].y+2u];
        }
    } else {
        let axis=job.axis;
        let step=stepDir[axis];
        let d=select(dx,dz,axis==1);
        let dist=(f32(k[axis]+i32(step<0))-view.eye.xz[axis])*f32(step);
        for(var j=max(first,job.cursor);j<end;j++) {
            let heights=view.eye.y-vec2f(vec2u(spans[j].x&255u, spans[j].x>>8u));
            var q=split(&p,down*dist-d*heights.x);
            if q.n==0u {continue;}
            enqueue(&p,k,axis,j+1u);
            p=split(&q,down*dist-d*heights.y);
            if q.n>0u {
                let face=select(0u,3u,axis==1)+u32(step<0);
                paint(&q,lights[5u*spans[j].y+face]);
            }
            if p.n==0u {return;}
            drop=heights.y;
            shade=lights[5u*spans[j].y+2u];
            break;
        }
    }
    fall(&p,k,drop,shade);
}

fn local(row:vec3f,xy:vec2f)->vec3f {
    return vec3f(row.xy,dot(row,vec3f(xy,1.)));
}

@compute @workgroup_size(8,8)
fn integrate(@builtin(global_invocation_id) id:vec3u) {
    let n=u32(view.size.x);
    if any(id.xy>=vec2u(n)) {return;}
    let xy=vec2f(id.xy)-view.size.x*0.5;
    let rx=local(view.x.xyz,xy);
    let rz=local(view.z.xyz,xy);
    down=local(view.down.xyz,xy);
    let square=Poly(vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(1.,0.),vec2f(1.),vec2f(0.,1.),4u);
    var lo=vec2f(1e20);
    var hi=-lo;
    var minDir=lo;
    var maxDir=hi;
    var entry=view.size.z;
    for(var i=0u;i<4u;i++) {
        let v=vec3f(f32(i&1u),f32(i>>1u),1.);
        let dir=vec2f(dot(rx,v),dot(rz,v))/dot(down,v);
        minDir=min(minDir,dir);
        maxDir=max(maxDir,dir);
        let q=view.eye.xz+dir*(view.eye.y-entry);
        let b=view.eye.xz+dir*view.eye.y;
        lo=min(lo,min(q,b));
        hi=max(hi,max(q,b));
    }
    // Scan a conservative rectangle for a common empty prefix.
    let side=u32(view.size.y);
    if all(lo>=vec2f(1.)) && all(hi<vec2f(f32(side)-1.)) {
        entry=0.;
        for(var z=u32(lo.y)-1u;z<=u32(hi.y)+1u;z++){
            for(var x=u32(lo.x)-1u;x<=u32(hi.x)+1u;x++){
                let k=z*side+x;
                entry=max(entry,f32(offsets[k]>>24u));
            }
        }
    }
    let drop=view.eye.y-entry;
    let start=vec2i(floor(view.eye.xz+minDir*drop));
    let last=vec2i(floor(view.eye.xz+maxDir*drop));
    let x0=select(-1,1,minDir.x>=0.);
    let z0=select(-1,1,minDir.y>=0.);
    let x1=select(1,-1,maxDir.x<0.);
    let z1=select(1,-1,maxDir.y<0.);
    var iters=0u;
    for(var sx=x0;sx<=x1;sx+=2) {
        for(var sz=z0;sz<=z1;sz+=2) {
            stepDir=vec2i(sx,sz);
            dx=f32(sx)*rx;
            dz=f32(sz)*rz;
            var rows=square;
            if x0!=x1 {_=split(&rows,dx);}
            if z0!=z1 {_=split(&rows,dz);}
            for(var z=start.y;z<=last.y && rows.n>0u;z++) {
                var row=rows;
                if z!=last.y {row=split(&rows,rz*drop+down*(view.eye.z-f32(z+1)));}
                for(var x=start.x;x<=last.x && row.n>0u;x++) {
                    var p=row;
                    if x!=last.x {p=split(&row,rx*drop+down*(view.eye.x-f32(x+1)));}
                    if p.n==0u {continue;}
                    enqueue(&p,vec2i(x,z),2,0u);
                    while count>0u && !failed {
                        count--;
                        process(todo[count]);
                        iters++;
                        if iters>4096u {failed=true;}
                    }
                }
            }
        }
    }
    if failed {sum.w=-1.;}
    result[id.y*n+id.x]=sum;
}
