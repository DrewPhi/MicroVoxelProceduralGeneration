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

// Material coordinates are carried by the immutable local grid. These
// functions mirror trace.wgsl placedColor with an explicit source seed.
// Unlike a standing cell a moving assembly has no static sky cache.
fn bodyHash(seed:u32,p:vec3i,k:u32)->u32 {
    var h=u32(p.x)*0x9e3779b9u ^ u32(p.y)*0x85ebca6bu ^ u32(p.z)*0xc2b2ae35u ^ seed ^ (k*0x27d4eb2du);
    h=(h^(h>>16u))*0x7feb352du;
    h=(h^(h>>15u))*0x846ca68bu;
    return h^(h>>16u);
}
fn bodyNoise(seed:u32,q:vec2f)->f32 {
    let cell=vec2i(floor(q));
    let d=fract(q);
    let f=d*d*(3.-2.*d);
    let coord=vec2u(cell)*vec2u(0x9e3779b9u,0x85ebca6bu);
    let next=coord+vec2u(0x9e3779b9u,0x85ebca6bu);
    var h=vec4u(coord.x,next.x,coord.x,next.x)^vec4u(coord.yy,next.yy)^vec4u(seed);
    h=(h^(h>>vec4u(16)))*0x7feb352du;
    h=(h^(h>>vec4u(15)))*0x846ca68bu;
    let a=vec4f(h>>vec4u(8))/16777216.;
    let row=mix(a.xz,a.yw,f.x);
    return mix(row.x,row.y,f.y);
}
fn releasedSurface(base:vec3f, material:u32, p:vec3i, seed:u32, face:vec3f, sun:vec3f, visibility:f32)->vec3f {
    var pigment=base;
    let coastal=true;
    let q=vec3f(p);
    let fleck=f32(bodyHash(seed,p,93u)&255u)/255.-.5;
    if material==3u {
        let grain=bodyNoise(seed,(q.xz+q.y*vec2f(.42,-.76))*.067)-.5;
        let seam=bodyNoise(seed,vec2f(dot(q.xz,vec2f(.012,.014)),q.y*.18+grain))-.5;
        let stain=select(0.,1.-smoothstep(-2.,12.,q.y+1440.+4.*grain),coastal);
        pigment*=vec3f(.90,.88,.87)+vec3f(.32,.24,.16)*seam+.32*grain+.14*fleck;
        pigment*=mix(vec3f(1.),vec3f(.46,.57,.54),stain);
    } else if material==4u {
        let grain=bodyNoise(seed,vec2f(q.x+.38*q.z,.09*q.y))-.5;
        pigment*=.88+.42*grain+.11*fleck;
    } else if material==2u || material==8u {
        pigment*=.94+.18*fleck+.18*(bodyNoise(seed,q.xz*.1)-.5);
    }
    let warm=1.-smoothstep(.035,.51,sun.y);
    let cover=smoothstep(.57,.98,view.sky.x);
    let daylight=mix(vec3f(1.68,1.48,1.20),vec3f(2.10,.71,.31),warm)*(1.-.78*cover);
    let direct=max(0.,dot(face,sun))*visibility;
    let ambient=vec3f(.21,.28,.40)*(.76+.24*face.y);
    return pigment*(ambient+daylight*(.16+.84*direct));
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
        let local=grids[input.grid];
        if local.inverse_rotation.w==2. && poses[0].high.w!=0. {
            let cell=vec3i(local.inverse_rotation.xyz)+hit.cell;
            let seed=u32(local.origin.y) | (u32(local.origin.z)<<16u);
            let shaded=releasedSurface(rgb,material,cell,seed,hit.normal,sun,visibility);
            return Fragment(clip.z/clip.w,vec4f(through_water(shaded,ray,hit.distance),1.));
        }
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
