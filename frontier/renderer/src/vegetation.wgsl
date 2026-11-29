// Scalar arrays deliberately have four-byte alignment: one 44-byte record per
// greedy quad, with original float pigment and material response unchanged.
struct Quad {
    origin:array<i32,3>, extent:array<u32,2>, face:u32,
    color:array<f32,3>, ao:f32, transmission:f32,
};
@group(3) @binding(0) var<storage,read> quads:array<Quad>;
struct NativeVertex { position:vec3<f32>, normal:vec3<f32> };
fn triangle_corner(face:u32, vertex:u32)->u32 {
    var corner=vertex%6u;
    if (face&1u)!=0u {
        switch corner {
            case 0u,3u: {corner=0u;}
            case 1u: {corner=1u;}
            case 2u,4u: {corner=2u;}
            default: {corner=3u;}
        }
    } else {
        switch corner {
            case 0u,3u: {corner=0u;}
            case 1u,5u: {corner=2u;}
            case 2u: {corner=1u;}
            default: {corner=3u;}
        }
    }
    return corner;
}
fn native_vertex(q:Quad, corner:u32)->NativeVertex {
    let axis=(q.face&7u)/2u;
    let u=(axis+1u)%3u;
    let v=(axis+2u)%3u;
    var p=vec3<i32>(q.origin[0],q.origin[1],q.origin[2]);
    if corner==1u || corner==2u {p[u]+=bitcast<i32>(q.extent[0]);}
    if corner==2u || corner==3u {p[v]+=bitcast<i32>(q.extent[1]);}
    var out:NativeVertex;
    out.position=vec3<f32>(p)*select(NATIVE_VOXEL_METERS,GROUND_DETAIL_VOXEL_METERS,(q.face&8u)!=0u);
    out.normal=vec3<f32>(0.);
    out.normal[axis]=select(-1.,1.,(q.face&1u)!=0u);
    return out;
}
// Solid native cube surfaces. Colors belong to voxels, with identical base RGB
// on all six faces; the same directional/hemispherical light as native terrain.
struct Camera { view_projection:mat4x4<f32>, eye:vec4<f32>, paint_origin:vec4<u32> };
@group(0) @binding(0) var<uniform> camera:Camera;
struct Lighting { sun:vec4<f32>, sky:vec4<f32>, horizon:vec4f, origin:vec4f };
@group(1) @binding(0) var<uniform> lighting:Lighting;
@group(1) @binding(1) var plant_horizon:texture_2d<f32>;
@group(1) @binding(2) var plant_horizon_sampler:sampler;

struct NearShadow { projection:mat4x4<f32>, parameters:vec4<f32>, naadf_lo:vec4<f32>, naadf_hi:vec4<f32> };
@group(2) @binding(0) var near_shadow_depth:texture_depth_2d;
@group(2) @binding(1) var near_shadow_sampler:sampler_comparison;
@group(2) @binding(2) var<uniform> near_shadow:NearShadow;
fn plant_shadow(local:vec3<f32>,normal:vec3<f32>,sun:vec3<f32>)->f32 {
    if near_shadow.parameters.x<0.5 { return 1.; }
    // Bounded receiver normal/light bias in metres; avoid the broad normal
    // offsets that detach microvoxel branches from their own shadow.
    let slope=1.-max(dot(normalize(normal),sun),0.);
    let receiver=local-camera.eye.xyz+normal*(0.012+0.018*slope)+sun*0.012;
    let p=(near_shadow.projection*vec4<f32>(receiver,1.)).xyz;
    let uv=p.xy*vec2<f32>(0.5,-0.5)+0.5;
    if any(uv<vec2<f32>(0.002)) || any(uv>vec2<f32>(0.998)) || p.z<=0. || p.z>=1. {return 1.;}
    let texel=1./vec2<f32>(textureDimensions(near_shadow_depth));
    let depth=p.z-0.00003;
    let a=textureSampleCompareLevel(near_shadow_depth,near_shadow_sampler,uv+vec2(-0.5,-0.5)*texel,depth);
    let b=textureSampleCompareLevel(near_shadow_depth,near_shadow_sampler,uv+vec2(0.5,-0.5)*texel,depth);
    let c=textureSampleCompareLevel(near_shadow_depth,near_shadow_sampler,uv+vec2(-0.5,0.5)*texel,depth);
    let d=textureSampleCompareLevel(near_shadow_depth,near_shadow_sampler,uv+vec2(0.5,0.5)*texel,depth);
    let edge=min(min(uv.x,uv.y),min(1.-uv.x,1.-uv.y));
    return mix(1.,(a+b+c+d)*0.25,smoothstep(0.002,0.07,edge));
}

struct Out {
    @builtin(position) position:vec4<f32>,
    @location(0) color:vec3<f32>,
    @location(1) normal:vec3<f32>,
    @location(2) @interpolate(flat) fade:f32,
    @location(3) @interpolate(flat) seed:u32,
    @location(4) local:vec3<f32>,
    @location(5) ao:f32,
    @location(6) transmission:f32,
    @location(7) @interpolate(flat) decorative:u32,
    @location(8) @interpolate(flat) ground_fade_radius:f32,
};
fn rotate(p:vec3<f32>, turn:u32)->vec3<f32> {
    switch turn&3u {
        case 1u: { return vec3<f32>(-p.z,p.y,p.x); }
        case 2u: { return vec3<f32>(-p.x,p.y,-p.z); }
        case 3u: { return vec3<f32>(p.z,p.y,-p.x); }
        default: { return p; }
    }
}
fn plant_height_scale(turn:u32)->f32 {
    let scale=select(turn>>8u,0u,(turn&16u)!=0u);
    return select(1.,f32(scale)/16384.,scale!=0u);
}
@vertex fn vs_main(
    @builtin(vertex_index) vertex:u32,
    @location(3) root:vec3<f32>, @location(4) turn:u32, @location(5) fade:f32, @location(6) seed:u32
)->Out {
    let quad=quads[vertex/6u];
    let native=native_vertex(quad,triangle_corner(quad.face,vertex));
    return vertex_out(native.position,native.normal,vec3<f32>(quad.color[0],quad.color[1],quad.color[2]),root,turn,fade,seed,quad.ao,quad.transmission);
}
@vertex fn vs_compact_indexed(
    @builtin(vertex_index) vertex:u32,
    @location(3) root:vec3<f32>, @location(4) turn:u32, @location(5) fade:f32, @location(6) seed:u32
)->Out {
    let quad=quads[vertex/4u];
    let native=native_vertex(quad,vertex%4u);
    return vertex_out(native.position,native.normal,vec3<f32>(quad.color[0],quad.color[1],quad.color[2]),root,turn,fade,seed,quad.ao,quad.transmission);
}
@vertex fn vs_expanded(
    @location(0) position:vec3<f32>, @location(1) normal:vec3<f32>, @location(2) color:vec3<f32>,
    @location(3) root:vec3<f32>, @location(4) turn:u32, @location(5) fade:f32, @location(6) seed:u32,
    @location(7) ao:f32, @location(8) transmission:f32
)->Out {
    return vertex_out(position,normal,color,root,turn,fade,seed,ao,transmission);
}
fn vertex_out(position:vec3<f32>, normal:vec3<f32>, color:vec3<f32>, root:vec3<f32>, turn:u32,
    fade:f32, seed:u32, ao:f32, transmission:f32)->Out {
    var out:Out;
    // World cell indices rotate about the root cell center, so q1 maps the
    // native cell index (x,z) to (-z,x), including negative-index cells.
    let pivot=vec3<f32>(0.5,0.,0.5)*select(
        NATIVE_VOXEL_METERS,GROUND_DETAIL_VOXEL_METERS,(turn&8u)!=0u);
    let scaled=position*vec3f(1.,plant_height_scale(turn),1.);
    out.local=root+pivot+rotate(scaled-pivot,turn);
    out.position=camera.view_projection*vec4<f32>(out.local,1.);
    out.color=color;
    out.normal=rotate(normal,turn);
    out.fade=fade;
    out.seed=seed;
    out.ao=ao;
    out.transmission=transmission;
    out.decorative=turn&8u;
    out.ground_fade_radius=select(0.,f32(turn>>8u)*0.125,(turn&16u)!=0u);
    return out;
}
fn terrain_lighting(normal:vec3<f32>,visibility:f32,ao:f32)->vec3<f32> {
    let n=normalize(normal);
    if lighting.sun.w>0.5 {
        let sky=0.5+0.5*n.y;
        let overcast=lighting.sky.x;
        let ambient=mix(vec3(0.15,0.14,0.115),vec3(0.29,0.36,0.44),sky);
        let direct=max(dot(n,lighting.sun.xyz),0.)*(1.-0.72*overcast)*visibility;
        let sunlight=light_chroma(vec3f(.83,.75,.60),lighting.sky.z);
        return shaded_ambient_tint(ambient,direct,lighting.sky.w)*(1.+overcast*0.3)*ao+sunlight*direct;
    }
    let sun=normalize(vec3<f32>(-0.5,0.8,-0.3));
    let sky=0.5+0.5*n.y;
    let ambient=mix(vec3<f32>(0.12,0.105,0.085),vec3<f32>(0.28,0.33,0.40),sky);
    return ambient+vec3<f32>(0.78,0.70,0.58)*max(dot(n,sun),0.);
}
// A bounded thin-leaf approximation, selected by canonical material rather than
// pigment. It changes illumination only: wood remains opaque and voxel geometry,
// silhouettes and depth stay identical. Ambient visibility limits interior glow.
fn beauty_plant_lighting(i:Out,visibility:f32,ao:f32)->vec3<f32> {
    let n=normalize(i.normal);
    let sun=normalize(lighting.sun.xyz);
    let overcast=clamp(lighting.sky.x,0.,1.);
    let sky=0.5+0.5*n.y;
    let ambient=mix(vec3(0.12,0.145,0.075),vec3(0.25,0.33,0.43),sky);
    let sun_color=light_chroma(outdoor_sun_color(sun.y),lighting.sky.z);
    let sunlight=sun_color*(1.-0.72*overcast);
    let direct=max(dot(n,sun),0.)*visibility;
    // Forward scattering is strongest when the observer faces the sun through
    // the leaf. A small residual represents leaf thickness below shadow texels;
    // this is artistic single scattering, not a volume transport solution.
    let transmitted=leaf_transmitted_light(normalize(i.local-camera.eye.xyz),n,sun,
        sunlight,i.transmission,visibility,ao);
    let bounce=ground_irradiance(i.local-camera.eye.xyz,n,sun,sun_color,overcast,visibility)*ao;
    let shade=shaded_ambient_tint(ambient,direct*(1.-.72*overcast),lighting.sky.w);
    return shade*(1.+overcast*0.3)*ao+sunlight*direct+transmitted+bounce;
}
@fragment fn fs_main(i:Out)->@location(0) vec4<f32> {
    // Ownership follows the occupied native cell, including faces on box edges.
    if i.decorative==0u && near_shadow.naadf_hi.w>0.5 {
        let point=(floor(i.local*VOXELS_PER_METER-i.normal*0.01)+0.5)/VOXELS_PER_METER-camera.eye.xyz;
        if all(point>=near_shadow.naadf_lo.xyz)&&all(point<near_shadow.naadf_hi.xyz) {discard;}
    }

    if near_shadow.naadf_lo.w>0.5 {return vec4(vec3(0.8)*(0.3+0.7*max(dot(normalize(i.normal),normalize(vec3(-0.5,0.8,-0.3))),0.)),1.);}
    // Fixed canonical-cell/instance threshold: no time noise or transparency.
    // Opaque survivors write normal scene depth and receive its atmosphere pass.
    var coverage=i.fade;
    if i.ground_fade_radius>0. {
        let distance=length(i.local.xz-camera.eye.xz);
        coverage=1.-smoothstep(i.ground_fade_radius*0.8,i.ground_fade_radius,distance);
    }
    if coverage<1. {
        let p=bitcast<vec3<u32>>(vec3<i32>(floor(i.local*VOXELS_PER_METER-i.normal*0.01)))+camera.paint_origin.xyz;
        var h=p.x*1597334677u ^ p.y*3812015801u ^ p.z*2798796415u ^ i.seed;
        h=(h^(h>>16u))*2246822519u;
        if f32(h&65535u)/65536.>=coverage { discard; }
    }
    return shade_vegetation(i);
}
fn shade_vegetation(i:Out)->vec4f {
    var ao=mix(1.,i.ao,lighting.sky.y);
    var visibility=plant_shadow(i.local,i.normal,lighting.sun.xyz);
    visibility*=woodland_sun_visibility(i.local-camera.eye.xyz+i.normal*.04);
    if visibility>0. {visibility=min(visibility,naadf_mesh_sun_visibility(i.local-camera.eye.xyz,normalize(i.normal),lighting.sun.xyz));}
    if lighting.horizon.w>0. {
        let point=i.local+lighting.origin.xyz;
        let uv=(point.xz-lighting.horizon.xy)*(lighting.horizon.z/lighting.horizon.w);
        let h=textureSampleLevel(plant_horizon,plant_horizon_sampler,uv,0.);
        let terrain=terrain_horizon_light(lighting.sun.xyz,point.y,h);
        visibility*=terrain.x;
        ao*=terrain.y;
    }
    if lighting.sky.y>0.5 && lighting.sun.w>0.5 {
        return vec4<f32>(i.color*beauty_plant_lighting(i,visibility,ao),1.);
    }
    return vec4<f32>(i.color*terrain_lighting(i.normal,visibility,ao),1.);
}
