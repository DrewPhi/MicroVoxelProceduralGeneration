struct ShadowView {
    projection: mat4x4f,
    inverse: mat4x4f,
    sun: vec4f,
    eye_high: vec4f,
    eye_low: vec4f,
}
@group(0) @binding(0) var<uniform> shadow: ShadowView;
@group(0) @binding(1) var<storage, read> grids: array<Grid>;
@group(0) @binding(2) var<storage, read> cells: array<u32>;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) screen: vec2f,
    @location(1) @interpolate(flat) grid: u32,
}

@vertex
fn vertex(@builtin(vertex_index) idx: u32, @builtin(instance_index) i: u32) -> Vertex {
    if !grid_enabled(grids[i], 2u) { return Vertex(vec4f(2.,2.,2.,1.), vec2f(0.), i); }
    let grid=posed_grid(grids[i],shadow.eye_high.xyz,shadow.eye_low.xyz);
    let base=vec3f(grid.minimum.xyz)-0.5;
    let q=grid.inverse_rotation;
    let rotation=vec4f(-q.xyz,q.w);
    var lo=vec2f(1.);
    var hi=vec2f(-1.);
    for(var c=0u;c<8u;c++){
        let corner=vec3f(vec3u(c&1u,(c>>1u)&1u,c>>2u));
        let local=(base+corner*vec3f(grid.size_offset.xyz))*grid.origin.w;
        let ndc=(shadow.projection*vec4f(grid.origin.xyz+rotate(rotation,local),1.)).xy;
        lo=min(lo,ndc);hi=max(hi,ndc);
    }
    let uv=array<vec2f,6>(vec2f(0.),vec2f(1.,0.),vec2f(0.,1.),vec2f(0.,1.),vec2f(1.,0.),vec2f(1.))[idx];
    let p=clamp(mix(lo,hi,uv),vec2f(-1.),vec2f(1.));
    return Vertex(vec4f(p,0.,1.),p,i);
}

@fragment
fn fragment(input:Vertex)->@builtin(frag_depth) f32 {
    let origin=(shadow.inverse*vec4f(input.screen,0.,1.)).xyz;
    let hit=intersect_grid(posed_grid(grids[input.grid],shadow.eye_high.xyz,shadow.eye_low.xyz),origin,-shadow.sun.xyz,shadow.sun.w);
    if hit.color==0u {discard;}
    return (shadow.projection*vec4f(origin-shadow.sun.xyz*hit.distance,1.)).z;
}
