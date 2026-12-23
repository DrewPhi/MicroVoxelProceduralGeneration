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
fn classify(p:vec3i,sg:vec3i)->i32 {
    var s=sample3(p,10u,64);
    var tail=48000;
    // Each axis derivative of a noise octave is bounded by the
    // difference of any two adjacent vertex values.
    let i=index3(p>>vec3u(10));
    let a0=vertex(i);let b0=vertex(i+1);let c0=vertex(i+225);let d0=vertex(i+226);
    let a1=vertex(i+50625);let b1=vertex(i+50626);let c1=vertex(i+50850);let d1=vertex(i+50851);
    var lip=1+upper(b0-a0,d0-c0,b1-a1,d1-c1,sg.x)
        +upper(a1-a0,b1-b0,c1-c0,d1-d0,sg.y)
        +upper(c0-a0,d0-b0,c1-a1,d1-b1,sg.z);
    for(var k=9i;k>=3;k--){
        if s.w+tail<= -lip*4 {return (-s.w-tail)/lip;}
        if s.w>tail {return -1;}
        let a=128i>>u32((14-k)/3);
        s+=sample3(p,u32(k),a);
        tail-=a<<u32(k);
        lip+=3*(2*a-1);
    }
    return select((-s.w)/lip,-1,s.w>0);
}
// Cross the first face of a proven-empty box. Use floating point only
// to predict a crossing. Exact integer residuals correct both round-off
// and ties. Products wrap mod 2^32, but their small differences fit i32.
struct Step {delta:vec3i,face:vec3f,t:f32}
fn advance(edge:vec3i,d:vec3u,sign:vec3i)->Step {
    let num=vec3u(edge*2+1);
    let dt=vec3f(num)/vec3f(max(d,vec3u(1u)));
    var i=select(select(2u,1u,dt.y<dt.z),0u,dt.x<=min(dt.y,dt.z));
    if dt[i]>0.047 {return Step(vec3i(0),vec3f(0.),100000.);}
    for(var j=0u;j<3u;j++){
        if abs(f32(num[j])-dt[i]*f32(d[j]))<.25 && i32(num[j]*d[i]-num[i]*d[j])<0 {i=j;}
    }
    let n=num[i];let den=d[i];
    let ratio=f32(n)/f32(den);
    var q=vec3u(.5*(vec3f(d)*ratio+1.));
    let residual=vec3i(d*n-2u*q*den);
    q+=select(vec3u(0u),vec3u(1u),residual>=vec3i(i32(den)));
    q-=select(vec3u(0u),vec3u(1u),residual<vec3i(-i32(den)));
    var face=vec3f(0.);face[i]=-f32(sign[i]);
    return Step(vec3i(q),face,ratio*length(vec3f(d))*.5);
}
fn color(p:vec3i,face:vec3f,ray:vec3f,t:f32,sky:vec3f)->vec3f {
    var grad=sample3(p,10u,64).xyz;
    for(var k=9i;k>=5;k--){grad+=sample3(p,u32(k),128i>>u32((14-k)/3)).xyz;}
    let normal=normalize(-vec3f(grad)+vec3f(0.,.01,0.));
    let sun=normalize(vec3f(-.6,.65,-.48));
    let y=f32(p.y)/16.;
    let h=f32(hash(p,0u)&255u)/255.;
    let band=sin(dot(vec3f(p),vec3f(.0016,.016,-.002)));
    let rock=mix(vec3f(.29,.235,.215),vec3f(.41,.315,.23),.5+.5*band);
    let moss=mix(vec3f(.085,.192,.093),vec3f(.39,.37,.13),.5+.5*sin(y*.035+band*.4));
    let green=smoothstep(.45,.84,normal.y)*(1.-smoothstep(170.,320.,y));
    let snow=smoothstep(315.,410.,y+normal.y*80.+h*6.)*smoothstep(.08,.6,normal.y);
    let base=mix(mix(rock,moss,green),vec3f(.96,.97,1.),snow)*(.86+.24*h);
    let direct=max(0.,dot(normal,sun))*(.77+.23*dot(face,sun));
    let ambient=vec3f(.22,.29,.39)*(.6+.4*normal.y)*(.85+.15*face.y);
    let light=ambient+direct*vec3f(1.1,.94,.74);
    let haze=1.-exp(-t*.000011);
    return mix(base*light,sky,haze);
}
@compute @workgroup_size(8,8)
fn trace(@builtin(global_invocation_id) id:vec3u){
    if any(id.xy>=view.size.xy){return;}
    let i=id.x+id.y*view.size.x;
    let uv=(vec2f(id.xy)+.5)*2./vec2f(view.size.xy)-1.;
    let dir=normalize(view.forward.xyz+uv.x*view.right.xyz-uv.y*view.up.xyz);
    let ray=vec3i(round(dir*4194304.));
    let d=vec3u(abs(ray));
    let sg=select(vec3i(-1),vec3i(1),ray>=vec3i(0));
    let eye=vec3i(view.eye.xyz);
    var q=vec3i(0);var t=0.;var face=vec3f(0.,1.,0.);
    let sky=mix(vec3f(.60,.76,.89),vec3f(.13,.34,.66),smoothstep(-.05,.7,dir.y));
    var rgb=sky;var depth=-1.;var p=eye;var steps=0u;
    loop {
        if t>view.eye.w {break;}
        steps++;
        p=eye+sg*q;
        var edge=q;
        if p.y>=24576 {
            if sg.y>0 || d.y==0u {break;}
            edge=vec3i(200000,q.y+p.y-24576,200000);
        } else if p.y< -24576 {
            depth=t*.0625;rgb=vec3f(.11);break;
        } else {
            let tag=grid[index3(p>>vec3u(10))]>>16u;
            if tag>0u {
                let mask=(1i<<(9u+tag))-1;
                let local=(p-(view.origin.xyz*1024))&vec3i(mask);
                edge+=select(local,vec3i(mask)-local,sg>vec3i(0));
            } else {
                let sample=classify(p,sg);
                if sample<0 {
                    depth=t*.0625;rgb=color(p,face,dir,t,sky);break;
                }
                let f=p&vec3i(1023);
                edge+=min(vec3i(sample),select(f,1023-f,sg>vec3i(0)));
            }
        }
        let next=advance(edge,d,sg);
        if next.t<=96000. && all(next.delta==q){depth=-2.;rgb=vec3f(1.,0.,1.);break;}
        t=next.t;q=next.delta;face=next.face;
    }
    pixels[i]=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(pow(max(rgb,vec3f(0.)),vec3f(.454545)),1.)));
    if view.size.w>0u {reports[i]=Report(p,u32(depth>=0.),ray,steps);}
}
