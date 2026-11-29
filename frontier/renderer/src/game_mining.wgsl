struct View {
    clip: mat4x4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    light: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> grids: array<Grid>;
@group(0) @binding(2) var<storage, read> cells: array<u32>;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
    @location(1) @interpolate(flat) grid: u32,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, @builtin(instance_index) i: u32) -> Vertex {
    let grid = grids[i];
    let base = vec3<f32>(grid.minimum.xyz) - 0.5;
    let q = grid.inverse_rotation;
    let rotation = vec4(-q.xyz, q.w);
    var lo = vec2(1.0);
    var hi = vec2(-1.0);
    var near_clip = false;
    for (var c = 0u; c < 8u; c++) {
        let corner = vec3<f32>(vec3(c & 1u, (c >> 1u) & 1u, c >> 2u));
        let local = (base + corner * vec3<f32>(grid.size_offset.xyz)) * grid.origin.w;
        let clip = view.clip * vec4(grid.origin.xyz + rotate(rotation, local), 1.0);
        if clip.w < 0.025 {
            near_clip = true;
        } else {
            let p = clamp(clip.xy / clip.w, vec2(-1.0), vec2(1.0));
            lo = min(lo, p);
            hi = max(hi, p);
        }
    }
    if near_clip {
        lo = vec2(-1.0);
        hi = vec2(1.0);
    }
    let uv = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
         vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0))[index];
    let p = mix(lo, hi, uv);
    return Vertex(vec4(p, 0.0, 1.0), p, i);
}

struct Fragment {
    @builtin(frag_depth) depth: f32,
    @location(0) color: vec4<f32>,
}

@fragment
fn fragment(input: Vertex) -> Fragment {
    let ray = normalize(view.forward.xyz + input.ndc.x * view.right.xyz + input.ndc.y * view.up.xyz);
    let hit = intersect_grid(grids[input.grid], vec3(0.0), ray, 65000.0);
    if hit.color == 0u {
        discard;
    }
    let clip = view.clip * vec4(ray * hit.distance, 1.0);
    if clip.z < 0.0 || clip.z > clip.w {
        discard;
    }
    let srgb = vec3<f32>(vec3(hit.color & 255u, (hit.color >> 8u) & 255u, (hit.color >> 16u) & 255u)) / 255.0;
    let rgb = select(pow((srgb + 0.055) / 1.055, vec3(2.4)), srgb / 12.92, srgb < vec3(0.04045));
    let light = 0.52 + 0.38 * max(0.0, dot(hit.normal, view.light.xyz)) + 0.10 * max(0.0, hit.normal.y);
    return Fragment(clip.z / clip.w, vec4(rgb * light, 1.0));
}
