struct View {
    clip: mat4x4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    light: vec4<f32>,
    sky: vec4<f32>,
    terrain_sun: vec4<f32>,
    eye_high: vec4f,
    eye_low: vec4f,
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
    if !grid_enabled(grids[i], 1u) { return Vertex(vec4f(2.,2.,2.,1.), vec2f(0.), i); }
    let grid = posed_grid(grids[i],view.eye_high.xyz,view.eye_low.xyz);
    let base = vec3<f32>(grid.minimum.xyz) - 0.5;
    let q = grid.inverse_rotation;
    let rotation = vec4(-q.xyz, q.w);
    var lo = vec2(1.0);
    var hi = vec2(-1.0);
    var clips: array<vec4<f32>, 8>;
    var in_front = 0u;
    for (var c = 0u; c < 8u; c++) {
        let corner = vec3<f32>(vec3(c & 1u, (c >> 1u) & 1u, c >> 2u));
        let local = (base + corner * vec3<f32>(grid.size_offset.xyz)) * grid.origin.w;
        let clip = view.clip * vec4(grid.origin.xyz + rotate(rotation, local), 1.0);
        clips[c] = clip;
        if clip.w >= 0.025 {
            in_front++;
            let p = clamp(clip.xy / clip.w, vec2(-1.0), vec2(1.0));
            lo = min(lo, p);
            hi = max(hi, p);
        }
    }
    if in_front == 0u {
        return Vertex(vec4(0.0, 0.0, -1.0, 1.0), vec2(0.0), i);
    }
    if in_front < 8u {
        // Only the clipped box's twelve edges can add a projected extremum.
        for (var c = 0u; c < 8u; c++) {
            for (var bit = 1u; bit <= 4u; bit <<= 1u) {
                if (c & bit) != 0u { continue; }
                let a = clips[c];
                let b = clips[c | bit];
                if (a.w >= 0.025) == (b.w >= 0.025) { continue; }
                let p = clamp(mix(a.xy, b.xy, (0.025 - a.w) / (b.w - a.w)) / 0.025,
                    vec2(-1.0), vec2(1.0));
                lo = min(lo, p);
                hi = max(hi, p);
            }
        }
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

const FRESH_ROCK=false;

// Native bodies are drawn after Earth's water pass. Apply the same
// optical coefficients here, converted from 6.25 cm cells to metres.
fn through_water(rgb:vec3f, ray:vec3f, distance_m:f32)->vec3f {
    if view.forward.w<.5 { return rgb; }
    var path=max(0.,distance_m);
    let eye_y=view.eye_high.y+view.eye_low.y;
    if eye_y<0. && ray.y>0. {
        // Approximate exit at the mean sea surface for upward rays.
        path=min(path,-eye_y/ray.y);
    }
    return mix(vec3f(.004,.075,.097),rgb,exp(-path*vec3f(.192,.064,.048)));
}

// Keep the native pigment on the fragment as it rotates and fractures.
// Each surviving cell has the same body-local address after a split.
fn mineral_tint(cell:vec3i) -> vec3f {
    let p=vec3u(cell);
    var h=p.x*0x9e3779b9u ^ p.y*0x85ebca6bu ^ p.z*0xc2b2ae35u;
    h=(h^(h>>16u))*0x7feb352du;
    let grain=f32((h^(h>>15u))&255u)/255.-.5;
    let bedding=dot(vec3f(cell),vec3f(.086,.73,-.043))*.0625;
    let seam=1.-smoothstep(.012,.065,abs(fract(bedding+.025*grain+.38)-.5));
    let quartz=vec3f(1.11,1.075,1.025)*(1.+.19*grain);
    return mix(quartz,vec3f(.76,.71,.66),.78*seam);
}

@fragment
fn fragment(input: Vertex) -> Fragment {
    let ray = normalize(view.forward.xyz + input.ndc.x * view.right.xyz + input.ndc.y * view.up.xyz);
    let hit = intersect_grid(posed_grid(grids[input.grid],view.eye_high.xyz,view.eye_low.xyz), vec3(0.0), ray, 65000.0);
    if hit.color == 0u {
        discard;
    }
    let clip = view.clip * vec4(ray * hit.distance, 1.0);
    if clip.z < 0.0 || clip.z > clip.w {
        discard;
    }
    let srgb = vec3<f32>(vec3(hit.color & 255u, (hit.color >> 8u) & 255u, (hit.color >> 16u) & 255u)) / 255.0;
    let rgb = select(pow((srgb + 0.055) / 1.055, vec3(2.4)), srgb / 12.92, srgb < vec3(0.04045));
    let material = hit.color >> 24u;
    if material != 255u {
        let sun = view.terrain_sun.xyz;
        let facing = dot(hit.normal, sun);
        let visibility=woodland_sun_visibility(ray*hit.distance+hit.normal*.20);
        var light = mix(vec3f(.12,.105,.085),vec3f(.28,.33,.40),.5+.5*hit.normal.y)
            + vec3f(.78,.70,.58)*max(facing,0.)*visibility;
        if view.sky.w > .5 {
            light = native_outdoor_light(hit.normal, sun, view.sky.x, visibility, select(.80,.95,hit.normal.y>.5), view.sky.yz);
            if material == 5u {
                light += vec3f(.12,.145,.047)*max(-facing,0.)*mix(.25,1.,visibility)*(1.-.72*view.sky.x);
            }
        }
        if FRESH_ROCK && material==3u {
            return Fragment(clip.z / clip.w, vec4(through_water(rgb*mineral_tint(hit.cell)*light,ray,hit.distance),1.));
        }
        return Fragment(clip.z / clip.w, vec4(through_water(rgb*light,ray,hit.distance),1.));
    }
    let light = 0.52 + 0.38 * max(0.0, dot(hit.normal, view.light.xyz)) + 0.10 * max(0.0, hit.normal.y);
    return Fragment(clip.z / clip.w, vec4(through_water(rgb*light,ray,hit.distance),1.));
}
