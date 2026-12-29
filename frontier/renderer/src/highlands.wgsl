// Resolve a native ray into the game's linear scene color and perspective depth.
struct Camera {
    eye:vec4f,forward:vec4f,right:vec4f,up:vec4f,size:vec4u,
    origin:vec4i,sun:vec4f,drift:vec4f,weather:vec4f,shadow:vec4f
}
@group(0) @binding(0) var<uniform> camera:Camera;
@group(0) @binding(1) var<storage,read> pixels:array<vec2u>;
@vertex fn vertex(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
    return vec4f(vec2f(f32((i<<1u)&2u),f32(i&2u))*2.-1.,0.,1.);
}
struct Output { @location(0) color:vec4f, @builtin(frag_depth) depth:f32 }
@fragment fn fragment(@builtin(position) screen:vec4f)->Output {
    let p=vec2u(screen.xy);
    let pixel=pixels[p.x+p.y*camera.size.x];
    let color=unpack4x8unorm(pixel.y);
    let range=bitcast<f32>(pixel.x);
    let uv=screen.xy*2./vec2f(camera.size.xy)-1.;
    let ray=camera.forward.xyz+camera.right.xyz*uv.x-camera.up.xyz*uv.y;
    let scale=length(ray);
    let z=range/scale;
    let far=camera.forward.w;
    let depth=select(clamp(far/(far-.025)*(1.-.025/max(z,.025)),0.,1.),1.,range<0.);
    // Apply weather at resolve so the traversal kernel never keeps
    // atmospheric intermediates live through long-ray continuation.
    var rgb=pow(color.rgb,vec3f(2.2));
    let day=camera.weather.x;
    let moon=camera.weather.y;
    let rain=camera.weather.z;
    // Apply moving occlusion to the current surface, after reconstruction.
    // Keep an ambient floor, fade with overcast and leave sky rays alone.
    if range>0. && range<48. && woodland_shadow_active() {
        let direct=day*(1.-.80*clamp(camera.sun.w,0.,1.));
        let shade=1.-woodland_sun_visibility(ray*z);
        let fade=1.-smoothstep(32.,48.,range);
        rgb*=1.-vec3f(.76,.70,.62)*(shade*direct*fade);
    }
    if rain>0. && camera.eye.y>=-1440. {
        // Integrate rain only below the cloud deck, up to the first hit.
        let stop=select(range,far,range<0.);
        let dy=ray.y/scale;
        let gap=(42500.-camera.eye.y)*.0625;
        let entry=max(0.,-gap)/max(-dy,.000001);
        let exit=select(stop,min(stop,gap/max(dy,.000001)),dy>0.);
        let path=max(0.,exit-entry);
        rgb=mix(rgb,vec3f(.19,.245,.31),1.-exp(-.00176*path*rain));
    }
    if day<1. {
        let night=rgb*vec3f(.085,.145,.265)*(.29+.71*moon);
        rgb=mix(night,rgb,day);
        if range<0. && ray.y>0. {
            let disk=smoothstep(.999965,.999983,dot(ray/scale,camera.sun.xyz));
            rgb+=vec3f(.68,.8,1.)*disk*moon*(1.-smoothstep(.57,.98,camera.sun.w));
        }
    }
    return Output(vec4f(rgb,1.),depth);
}
