const DEPTH_LIGHTING:bool=false;
const SCALE_CUES:bool=false;
const SCALE_CUE_FLORA:bool=false;

// Daylight warms as its path through the atmosphere gets longer.
fn outdoor_sun_color(elevation:f32)->vec3<f32> {
    return mix(vec3(2.12,1.44,0.83),vec3(2.,1.78,1.46),smoothstep(.06,.64,elevation));
}

fn light_chroma(color:vec3f,strength:f32)->vec3f {
    if strength==1. {return color;}
    let neutral=vec3f(dot(color,vec3f(.2126,.7152,.0722)));
    return max(vec3f(0.),neutral+(color-neutral)*strength);
}

fn shaded_ambient_tint(ambient:vec3f,direct:f32,strength:f32)->vec3f {
    if strength==1. {return ambient;}
    let lit=clamp(direct*2.,0.,1.);
    return light_chroma(ambient,mix(strength,1.,lit));
}

fn native_outdoor_light(
    normal:vec3f, sun:vec3f, overcast:f32, visibility:f32, openness:f32, tints:vec2f,
)->vec3f {
    let sky=.5+.5*normal.y;
    let bounce=vec3f(.123,.100,.069);
    let skylight=vec3f(.215,.26,.323)*(1.+.58*overcast);
    let warm=1.-smoothstep(.16,.68,sun.y);
    let daylight=outdoor_sun_color(sun.y)*mix(vec3f(.72,.76,.81),vec3f(.77,.74,.67),warm);
    let sunlight=light_chroma(daylight,tints.x);
    let direct=max(dot(normal,sun),0.)*(1.-.76*overcast)*visibility;
    var ambient=mix(bounce,skylight,sky)*openness;
    if DEPTH_LIGHTING || SCALE_CUES {
        // Clear-sky shade has less warm fill. Leave sunlit and overcast ground alone.
        let exposure=clamp(fma(direct,2.,overcast),0.,1.);
        let shadow_tint=select(vec3f(.68,.77,.90),vec3f(.62,.76,.97),SCALE_CUES);
        ambient*=mix(shadow_tint,vec3f(1.),exposure);
    }
    return shaded_ambient_tint(ambient,direct,tints.y)+sunlight*direct;
}
