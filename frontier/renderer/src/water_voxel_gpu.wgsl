struct View {
    matrix: mat4x4f,
    sun_and_edge: vec4f,
}
@group(0) @binding(0) var<uniform> view: View;

struct Vertex {
    @builtin(position) clip: vec4f,
    @location(0) relative: vec3f,
    @location(1) @interpolate(flat) normal: vec3f,
    @location(2) @interpolate(flat) body: u32,
    @location(3) @interpolate(flat) optics: u32,
}

const QUAD = array<vec2f, 6>(
    vec2f(-.5, -.5), vec2f(.5, -.5), vec2f(.5, .5),
    vec2f(-.5, -.5), vec2f(.5, .5), vec2f(-.5, .5)
);

@vertex
fn vertex(@builtin(vertex_index) index: u32, @location(0) center: vec3f, @location(1) shape: u32) -> Vertex {
    let body = shape >> 29u;
    let face = select(index / 6u, body - 1u, body != 0u);
    let axis = face % 3u;
    let sign = select(1., -1., face >= 3u);
    let corner = QUAD[index % 6u];
    var normal = vec3f(0.);
    normal[axis] = sign;
    var offset = .5 * normal;
    offset[(axis + 1u) % 3u] = sign * corner.x;
    offset[(axis + 2u) % 3u] = corner.y;
    let scale = vec3f(f32(shape & 65535u), f32((shape >> 16u) & 127u), 1.);
    let position = center + offset * scale * view.sun_and_edge.w;
    return Vertex(view.matrix * vec4f(position, 1.), position, normal, body, (shape >> 23u) & 63u);
}

@fragment
fn fragment(v: Vertex) -> @location(0) vec4f {
    let to_eye = normalize(-v.relative);
    let angle = dot(to_eye, v.normal);
    let fresnel = water_fresnel(angle);
    let light = max(0., dot(view.sun_and_edge.xyz, v.normal));
    // The small aerated volume has cloudy transmission and a sky-facing
    // reflection. Depth tests against the exact terrain and bulk water.
    let transmission = vec3f(.38, .61, .67) * (.62 + .38 * light);
    let reflection = vec3f(.65, .80, .91);
    if v.body != 0u {
        let water = vec3f(.10,.30,.34) * (.66 + .34 * light);
        let reflected_sky = vec3f(.36,.51,.64);
        let flowing = vec4f(mix(water, reflected_sky, fresnel), .51 + .46 * fresnel);
        let aeration = f32(v.optics >> 3u) / 7.;
        if aeration >= 1. { return flowing; }
        // Cooler, clearer water at pool level shares the river's sky
        // reflection and deep-water color. Approximate the transmitted path
        // with measured voxel depth and the scene already behind this face.
        let depth = (f32(v.optics & 7u) - .35) * 6. * view.sun_and_edge.w;
        let path = depth / mix(.63, 1., clamp(angle, 0., 1.));
        let light_loss = (1. - exp(-.65 * path)) * (1. - fresnel);
        let sky = water_sky(reflect(-to_eye, v.normal), view.sun_and_edge.xyz, 0.);
        let alpha = fresnel + light_loss;
        let color = (fresnel * sky + light_loss * water_deep()) / max(.001, alpha);
        return mix(vec4f(color, alpha), flowing, aeration * aeration);
    }
    if v.optics != 0u {
        // The ballistic sheet carries its own six-bit scattering value.
        // Diminishing thickness exposes the brighter, aerated margins.
        let foam = f32(v.optics-1u)/62.;
        let sun = view.sun_and_edge.xyz;
        let sky = water_sky(reflect(-to_eye,v.normal),sun,0.);
        let forward = pow(max(0.,-dot(to_eye,sun)),5.)*max(sun.y,0.);
        let clear = vec3f(.051,.225,.237) * (.61+.39*light);
        let white = vec3f(.74,.88,.91) * (.54+.46*light)+vec3f(.57,.50,.38)*forward;
        let water = mix(clear,white,foam);
        return vec4f(mix(water,sky,fresnel*(1.-.63*foam)),mix(.47,.93,max(foam,fresnel)));
    }
    if BACKLIT_SPRAY {
        let sun=view.sun_and_edge.xyz;
        let sky=water_sky(reflect(-to_eye,v.normal),sun,0.);
        let forward=pow(max(0.,-dot(to_eye,sun)),5.)*max(sun.y,0.);
        let scattered=transmission+vec3f(.57,.50,.38)*forward;
        return vec4f(mix(scattered,sky,fresnel),.65+.33*fresnel);
    }
    return vec4f(mix(transmission, reflection, fresnel), .65 + .33 * fresnel);
}
