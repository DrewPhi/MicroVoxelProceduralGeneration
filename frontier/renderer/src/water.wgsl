// Water surface optics in linear light. Distances are in metres.
fn water_ripple(p:vec3<f32>,normal:vec3<f32>,time:f32,amplitude:f32)->vec3<f32> {
    // Integer harmonics of a 128 m repeat let the CPU rebase the phase
    // without jumping when the native snapshot changes its world origin.
    let wave=0.049087385;
    let warp=sin(dot(p.xz,vec2(6.,-11.)*wave)+time*0.34)*1.8
        +sin(dot(p.xz,vec2(16.,8.)*wave)-time*0.22)*0.69;
    let a=dot(p.xz,vec2(79.,35.)*wave)+time*1.8+warp;
    let b=dot(p.xz,vec2(-43.,100.)*wave)-time*1.45-warp*0.8;
    let c=dot(p.xz,vec2(147.,-88.)*wave)+time*2.1+warp*1.2;
    let wind=0.83+0.29*sin(dot(p.xz,vec2(9.,14.)*wave)+0.35*time);
    let slope=vec2(wind*sin(a)+0.57*sin(b)+0.18*sin(c),
        0.48*wind*sin(a)-sin(b)-0.21*sin(c));
    return normalize(normal+vec3(slope.x,0.,slope.y)*amplitude*abs(normal.y));
}

fn water_resolved_ripple(phase:vec2f,normal:vec3f,time:f32,footprint:f32)->vec3f {
    // Three bands of waves. Filter slope, rather than fading by camera range,
    // so a grazing view and a top-down view agree on what the pixel can see.
    let swell=1.-smoothstep(1.0,3.6,footprint);
    if swell<=0. {return normal;}
    let wave=.049087385;
    let long=sin(dot(phase,vec2f(24.,-20.)*wave)+time*.91);
    var slope=vec2f(.012,-.010)*long*swell;
    let ripple=1.-smoothstep(.38,1.34,footprint);
    if ripple>0. {
        let warp=sin(dot(phase,vec2f(6.,-11.)*wave)+time*.34);
        let a=sin(dot(phase,vec2f(79.,35.)*wave)+time*1.8+warp);
        let b=sin(dot(phase,vec2f(-43.,100.)*wave)-time*1.45-warp*.8);
        slope+=ripple*(vec2f(.033,.015)*a+vec2f(-.014,.029)*b);
        let fine=1.-smoothstep(.24,.76,footprint);
        if fine>0. {
            let c=sin(dot(phase,vec2f(147.,-88.)*wave)+time*2.1+warp*1.2);
            slope+=fine*vec2f(.016,-.010)*c;
        }
    }
    return normalize(normal+vec3f(slope.x,0.,slope.y)*abs(normal.y));
}

// A wet column can inherit turf from its dry interpolation corner. Shade
// its submerged substrate as sediment, using the same policy for voxel rays.
fn water_bed_material(material:u32)->u32 {
    return select(material,2u,material==1u || material==5u || material==6u);
}

fn water_bed_pattern(phase:vec2f,time:f32,footprint:f32,path:f32)->f32 {
    let weight=(1.-smoothstep(.17,.60,footprint))*(1.-smoothstep(.25,2.2,path));
    if weight<=0. {return 1.;}
    let wave=.049087385;
    let warp=1.9*sin(dot(phase,vec2f(43.,-35.)*wave)-time);
    let wave_light=sin(dot(phase,vec2f(183.,82.)*wave)+time*1.5+warp);
    return 1.+.14*weight*wave_light;
}

fn water_fresnel(cosine:f32)->f32 {
    let edge=1.-clamp(cosine,0.,1.);
    let square=edge*edge;
    return 0.0204+0.9796*square*square*edge;
}

fn water_medium(color:vec3<f32>,distance:f32)->vec3<f32> {
    let transmission=exp(-vec3(0.88,0.43,0.39)*distance);
    return mix(vec3(0.013,0.063,0.056),color,transmission);
}

fn water_sky(ray:vec3<f32>,sun:vec3<f32>,overcast:f32)->vec3<f32> {
    let dusk=1.-smoothstep(0.05,0.5,sun.y);
    let horizon=mix(vec3(0.37,0.52,0.63),vec3(0.65,0.45,0.33),dusk*0.6);
    let zenith=vec3(0.09,0.27,0.50);
    let sky=mix(horizon,zenith,sqrt(clamp(ray.y,0.,1.)));
    return mix(sky,vec3(0.39,0.45,0.49),overcast*0.65);
}

fn water_glint(direction:vec3<f32>,normal:vec3<f32>,sun:vec3<f32>,overcast:f32)->vec3<f32> {
    let alignment=max(dot(reflect(direction,normal),sun),0.);
    let glint=pow(alignment,95.)*0.17+pow(alignment,420.)*0.37;
    return vec3(1.,0.82,0.57)*glint*(1.-0.9*overcast);
}

struct WaterOptics {
    normal: vec3f,
    below: vec3f,
    detail: f32,
}

fn water_deep() -> vec3f {
    return water_medium(vec3f(.03,.10,.08),8.);
}

fn water_interface(d:vec3f,n:vec3f,below:vec3f,above:vec3f,sun:vec3f,overcast:f32)->vec3f {
    let fresnel=water_fresnel(-dot(d,n));
    return mix(below,above,fresnel)+water_glint(d,n,sun,overcast)*min(1.,3.*fresnel);
}
