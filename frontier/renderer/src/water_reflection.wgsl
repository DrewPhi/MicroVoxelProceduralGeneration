// The camera color and depth already include the opaque vegetation, terrain and
// aircraft. Only tagged water pixels look into that image. On-screen depth
// crossings replace the environment term of the water interface.
const WATER_REFLECTIONS:bool=false;

fn water_project(clip:vec4f)->vec2f {
    return fma(clip.xy/clip.w,vec2f(.5,-.5),vec2f(.5));
}
fn water_frame_edge(uv:vec2f)->f32 {
    return min(min(uv.x,uv.y),min(1.-uv.x,1.-uv.y));
}
fn water_reflected_scene(base:vec3f,tag:f32,p:vec3f)->vec3f {
    let code=(pack2x16float(vec2f(tag,0.))&65535u)-0x8400u;
    if code>=7u*4096u {return base;}
    let qn=(vec2f(vec2u(code&63u,(code>>6u)&63u))-31.)/31.;
    let oct=qn*abs(qn);
    let n=normalize(vec3f(oct.x,max(.0001,1.-abs(oct.x)-abs(oct.y)),oct.y));
    let eye_ray=normalize(p);
    let cosine=-dot(eye_ray,n);
    if cosine<=0. {return base;}
    let reflected=reflect(eye_ray,n);
    let c0=atmosphere.camera_projection*vec4f(p,1.);
    let step=atmosphere.camera_projection*vec4f(reflected,0.);
    let sky=water_sky(reflected,atmosphere.sun.xyz,atmosphere.weather.z);
    var light=sky;
    if step.w>.0001 {
        let sky_uv=water_project(step);
        let edge=water_frame_edge(sky_uv);
        if edge>0. {
            let actual=alpine_sky(reflected,sky_uv);
            light=mix(light,actual,smoothstep(0.,.045,edge));
        }
    }
    let size=vec2i(textureDimensions(scene));
    let start=max(.08,length(p)*.0009);
    var t=start;
    var previous=0.;
    for(var i=0u;i<26u;i+=1u) {
        let clip=fma(vec4f(t),step,c0);
        if clip.w<=.025 {break;}
        let uv=water_project(clip);
        if water_frame_edge(uv)<=0. {break;}
        let pixel=clamp(vec2i(uv*vec2f(size)),vec2i(0),size-1);
        let d=textureLoad(depth,pixel,0);
        if d<1. && clip.z/clip.w>=d {
            var lo=previous;
            var hi=t;
            for(var j=0u;j<5u;j+=1u) {
                let mid=(lo+hi)*.5;
                let c=fma(vec4f(mid),step,c0);
                let q=clamp(vec2i(water_project(c)*vec2f(size)),vec2i(0),size-1);
                if c.z/c.w>=textureLoad(depth,q,0) {hi=mid;} else {lo=mid;}
            }
            let end=fma(vec4f(hi),step,c0);
            let uv_hit=water_project(end);
            let hit_pixel=clamp(vec2i(uv_hit*vec2f(size)),vec2i(0),size-1);
            let sample=textureLoad(scene,hit_pixel,0);
            if sample.a>=0. {
                let hit_depth=textureLoad(depth,hit_pixel,0);
                let receiver=reconstruct((vec2f(hit_pixel)+.5)/vec2f(size),hit_depth);
                let gap=length(receiver-fma(vec3f(hi),reflected,p));
                let tolerance=.16+length(receiver)*.003+hi*.009;
                let overlap=1.-smoothstep(tolerance,2.*tolerance,gap);
                let edge=smoothstep(0.,.036,water_frame_edge(uv_hit));
                light=mix(light,sample.rgb,overlap*edge);
                break;
            }
            // Step over other water pixels and keep looking for the bank.
        }
        previous=t;
        t=fma(t,1.44,.25);
    }
    let ct=sqrt(1.-(1.-cosine*cosine)/(1.333*1.333));
    let s=(cosine-1.333*ct)/(cosine+1.333*ct);
    let q=(1.333*cosine-ct)/(1.333*cosine+ct);
    let amount=f32(code>>12u)/6.*.5*(s*s+q*q);
    return max(vec3f(0.),base+amount*(light-sky));
}
