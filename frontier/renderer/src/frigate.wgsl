// Traverse the same cell coordinates in the standing and running volumes.
// A skip is legal only if both trees have an empty node covering the ray.
struct View {
    clip:mat4x4f, eye:vec4f, forward:vec4f, right:vec4f, up:vec4f, sun:vec4f,
}
@group(0) @binding(0) var<uniform> view:View;
@group(0) @binding(1) var<storage,read> fixed_cells:array<u32>;
@group(0) @binding(2) var<storage,read> canvas:array<u32>;
struct Vertex { @builtin(position) position:vec4f, @location(0) ndc:vec2f }
@vertex fn vertex(@builtin(vertex_index) i:u32)->Vertex {
    let q=array<vec2f,3>(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3))[i];
    return Vertex(vec4f(q,0,1),q);
}
struct Color { @builtin(frag_depth) depth:f32, @location(0) color:vec4f }
struct Hit { d:f32, rgba:u32, n:vec3f, cell:vec3i }
fn trace(o:vec3f,dir:vec3f,limit:f32)->Hit {
    let sign_d=select(vec3f(-1.),vec3f(1.),dir>=vec3f(0.));
    let inv=sign_d/max(abs(dir),vec3f(1e-8));
    // Limit the personal watercraft to its eight occupied or adjacent pages.
    let compact=view.eye.w>0.5;
    let origin=vec3f(384,256,1024);
    let a=(select(vec3f(0),origin-vec3f(32.),compact)-o)*inv;
    let b=(select(vec3f(768,1280,2048),origin+vec3f(32.),compact)-o)*inv;
    let lo=min(a,b);
    let hi=max(a,b);
    var t=max(max(lo.x,max(lo.y,lo.z)),0.4);
    let end=min(limit,min(hi.x,min(hi.y,hi.z)));
    var n=vec3f(0,1,0);
    var cell=vec3i(floor(o+dir*t));
    cell=clamp(cell,vec3i(0),vec3i(767,1279,2047));
    for(var j=0; j<4096 && t<end; j++){
        let c=vec3u(cell);
        let root=(c.x>>5u)+24u*((c.y>>5u)+40u*(c.z>>5u));
        let p=fixed_cells[root];
        let q=canvas[root];
        var size=32;
        if (p|q)!=0u {
            let v=(c>>vec3u(2u))&vec3u(7u);
            let l=v.x+8u*v.y+64u*v.z;
            let h=select(0u,fixed_cells[p+l],p!=0u);
            let k=select(0u,canvas[q+l],q!=0u);
            size=4;
            if (h|k)!=0u {
                let u=c&vec3u(3u);
                let slot=u.x+4u*u.y+16u*u.z;
                let solid=select(0u,fixed_cells[h+slot],h!=0u);
                let cloth=select(0u,canvas[k+slot],k!=0u);
                let color=select(solid,cloth,cloth!=0u);
                if color!=0u { return Hit(t,color,n,cell); }
                size=1;
            }
        }
        let box=cell & vec3i(-size);
        let bound=box+select(vec3i(0),vec3i(size),sign_d>vec3f(0.));
        let times=(vec3f(bound)-o)*inv;
        t=min(times.x,min(times.y,times.z));
        let axes=times<=vec3f(t);
        n=select(vec3f(0.),-sign_d,axes);
        // At the crossing, round just the crossed coordinates toward the
        // new cell. Clamp the others to this box to avoid skipping edges.
        cell=select(clamp(vec3i(floor(o+dir*t)),box,box+vec3i(size-1)),
             bound-select(vec3i(0),vec3i(1),sign_d<vec3f(0.)),axes);
        if any(vec3u(cell)>=vec3u(768,1280,2048)){break;}
    }
    return Hit(0.,0u,vec3f(0.),vec3i(0));
}
@fragment fn fragment(v:Vertex)->Color {
    let rd=normalize(view.forward.xyz+v.ndc.x*view.right.xyz+v.ndc.y*view.up.xyz);
    let o=view.eye.xyz*16.+vec3f(384,256,1024);
    let hit=trace(o,rd,100000.);
    if hit.rgba==0u {discard;}
    let distance=hit.d/16.;
    let depth=view.clip[2].z*(-distance*dot(rd,view.forward.xyz))+view.clip[3].z;
    let w=distance*dot(rd,view.forward.xyz);
    if depth<0. || depth>w {discard;}
    let srgb=vec3f(vec3u(hit.rgba>>16u,hit.rgba>>8u,hit.rgba)&vec3u(255u))/255.;
    let rgb=pow((srgb+0.055)/1.055,vec3f(2.4));
    let n=normalize(hit.n);
    let sun=view.sun.xyz;
    let angle=max(0.,dot(sun,n));
    var light=angle;
    if angle>0.001 {
        let shadow=trace(o+rd*hit.d+n*0.04,sun,1600.);
        if shadow.rgba!=0u {light=0.;}
    }
    let cell=vec3u(hit.cell);
    let grain=0.96+0.005*f32((cell.x*41u ^ cell.y*17u ^ cell.z*23u)&15u);
    let sky=0.35+0.19*n.y;
    let lit=rgb*grain*(sky*vec3f(.87,.96,1.13)+light*vec3f(.86,.8,.69));
    return Color(depth/w,vec4f(lit,1.));
}
