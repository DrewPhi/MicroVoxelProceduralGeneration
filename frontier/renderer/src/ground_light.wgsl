struct GroundLight {
    origin_strength: vec4<f32>,
    nodes: array<vec4<f32>,169>,
    bounce_settings: vec4f,
    reflected: array<vec4f,169>,
};
@group(NAADF_GROUP) @binding(NAADF_BASE+9u) var<uniform> ground_light: GroundLight;

fn ground_available() -> bool {
    return ground_light.origin_strength.w>0.;
}

fn ground_sample(position:vec3<f32>) -> vec4<f32> {
    let grid=clamp((position.xz-ground_light.origin_strength.xy)
        /ground_light.origin_strength.w,vec2(0.),vec2(12.));
    let corner=vec2<u32>(min(floor(grid),vec2(11.)));
    let weight=grid-vec2<f32>(corner);
    let i=corner.x+corner.y*13u;
    let low=mix(ground_light.nodes[i],ground_light.nodes[i+1u],weight.x);
    let high=mix(ground_light.nodes[i+13u],ground_light.nodes[i+14u],weight.x);
    return mix(low,high,weight.y);
}

const CACHED_GROUND_BOUNCE:bool=false;
fn cached_ground_bounce(position:vec3f,normal:vec3f,openness:f32)->vec3f {
    if !CACHED_GROUND_BOUNCE {return vec3f(0.);}
    let strength=ground_light.bounce_settings.x;
    if strength<=0. {return vec3f(0.);}
    let grid=(position.xz-ground_light.origin_strength.xy)/ground_light.origin_strength.w;
    let border=min(grid,12.-grid);
    let coverage=smoothstep(0.,2.,min(border.x,border.y));
    if coverage<=0. {return vec3f(0.);}
    let cell=vec2u(min(floor(grid),vec2f(11.)));
    let f=grid-vec2f(cell);
    let i=cell.x+cell.y*13u;
    let a=mix(ground_light.reflected[i],ground_light.reflected[i+1u],f.x);
    let b=mix(ground_light.reflected[i+13u],ground_light.reflected[i+14u],f.x);
    let source=mix(a,b,f.y);
    let height=position.y-source.a;
    let receive=(.5-.5*normal.y);
    let height_weight=(1.-smoothstep(4.,18.,height))*smoothstep(-7.,-1.,height);
    return source.rgb*(strength*receive*openness*coverage*height_weight*.72);
}

fn leaf_transmitted_light(
    ray:vec3f, normal:vec3f, sun:vec3f, sunlight:vec3f,
    transmission:f32, visibility:f32, ao:f32,
)->vec3f {
    let alignment=max(dot(ray,sun),0.);
    let forward=alignment*alignment*alignment*alignment;
    let back=max(-dot(normal,sun),0.);
    return sunlight*vec3f(.88,1.,.44)*.5*transmission
        *(.25+.75*forward)*back*(.08+.92*visibility)*ao*ao;
}

// First-bounce approximation for an illuminated ground hemisphere. The same
// sky/shadow inputs drive all receivers, and only diffuse illumination changes.
fn ground_irradiance(position:vec3<f32>,normal:vec3<f32>,sun:vec3<f32>,
    sunlight:vec3<f32>,overcast:f32,ground_visibility:f32) -> vec3<f32> {
    if CACHED_GROUND_BOUNCE && ground_light.bounce_settings.x>0. {
        return cached_ground_bounce(position,normal,1.);
    }
    let strength=ground_light.origin_strength.z;
    if strength<=0. || normal.y>0.98 || max(abs(position.x),abs(position.z))>66. {
        return vec3(0.);
    }
    let ground=ground_sample(position);
    let elevation=position.y-ground.a;
    let range=1.-smoothstep(2.,15.,abs(elevation));
    let directional=0.5-0.5*normal.y;
    let lit=max(sun.y,0.)*(1.-0.72*overcast)*mix(0.18,1.,ground_visibility);
    let edge=1.-smoothstep(48.,65.,max(abs(position.x),abs(position.z)));
    return ground.rgb*sunlight*(strength*range*directional*edge*(lit+0.09));
}
