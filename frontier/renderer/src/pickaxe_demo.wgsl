const EDGE: f32 = 0.0625;
const FLOOR: f32 = -0.53125;
const FAR: f32 = 45.0;

struct Camera {
    eye: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    counts: vec4<u32>,
}

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<storage, read> grids: array<Grid>;
@group(0) @binding(2) var<storage, read> cells: array<u32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> VertexOutput {
    let p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0))[i];
    return VertexOutput(vec4(p, 0.0, 1.0), p);
}

fn trace(origin: vec3<f32>, ray: vec3<f32>, distance: f32) -> Hit {
    var hit = Hit(distance, 0u, vec3(0.0), vec3i(0));
    for (var i = 0u; i < camera.counts.x; i++) {
        let candidate = intersect_grid(grids[i], origin, ray, hit.distance);
        if candidate.color != 0u {
            hit = candidate;
        }
    }
    return hit;
}

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let origin = camera.eye.xyz;
    let ray = normalize(camera.forward.xyz + input.ndc.x * camera.right.xyz + input.ndc.y * camera.up.xyz);
    let sun = normalize(vec3(-0.65, 0.90, -0.51));
    let floor_distance = select(FAR, min(FAR, (FLOOR - origin.y) / min(ray.y, -1e-6)), ray.y < 0.0);
    let hit = trace(origin, ray, floor_distance);
    if hit.color == 0u && floor_distance >= FAR {
        let sky = mix(vec3(0.16, 0.22, 0.29), vec3(0.035, 0.065, 0.11), clamp(ray.y + 0.22, 0.0, 1.0));
        return vec4(sky, 1.0);
    }

    var albedo = vec3(0.0);
    var normal = hit.normal;
    let position = origin + ray * hit.distance;
    if hit.color == 0u {
        let tile = floor(position.xz / (EDGE * 4.0));
        let parity = fract((tile.x + tile.y) * 0.5) * 2.0;
        albedo = mix(vec3(0.090, 0.125, 0.15), vec3(0.103, 0.141, 0.17), parity);
        normal = vec3(0.0, 1.0, 0.0);
    } else {
        let srgb = vec3<f32>(vec3(hit.color & 255u, (hit.color >> 8u) & 255u, (hit.color >> 16u) & 255u)) / 255.0;
        albedo = pow(srgb, vec3(2.2));
    }
    let diffuse = max(0.0, dot(normal, sun));
    var direct = 0.0;
    if diffuse > 0.0 && hit.distance < 5.0 {
        let shadow = trace(position + normal * 0.0013, sun, 3.5);
        direct = select(0.0, diffuse, shadow.color == 0u);
    } else {
        direct = diffuse;
    }
    let ambient = mix(vec3(0.36, 0.42, 0.51), vec3(0.58, 0.65, 0.76), normal.y * 0.5 + 0.5);
    let color = albedo * (ambient + direct * vec3(0.92, 0.82, 0.71));
    let fog = smoothstep(1.8, 12.0, hit.distance);
    return vec4(mix(color / (1.0 + 0.24 * color), vec3(0.13, 0.18, 0.24), fog), 1.0);
}
