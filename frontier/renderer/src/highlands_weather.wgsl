
// Earth local window. The simulator publishes two sets of RG8 mass
// mixing ratios in one texture. Sample each at its own world position.
const WORLD_WEATHER=true;
@group(0) @binding(12) var condensate:texture_3d<f32>;
@group(0) @binding(13) var moistureSampler:sampler;

fn weatherWeight(uv:vec3f)->f32 {
    let edge=min(uv,1.-uv);
    let border=min(edge.x,edge.z);
    return smoothstep(0.,.14,border)*smoothstep(0.,.014,edge.y);
}
// Return the mass premultiplied by the fraction of the footprint
// inside the domain, plus that fraction. This also fades at a moving
// window edge when one snapshot has no observation for this point.
fn weatherSample(p:vec3f)->vec3f {
    if view.solver[1].w<=0. {return vec3f(0.);}
    let delta=(p-view.eye.xyz)*view.solver[2].zwz;
    let a=delta+view.solver[0].xyz;
    let b=delta+view.solver[1].xyz;
    let u=view.solver[0].w;
    let weight=vec2f(weatherWeight(a)*(1.-u),weatherWeight(b)*u);
    if weight.x+weight.y<=0. {return vec3f(0.);}
    let first=textureSampleLevel(condensate,moistureSampler,a,0.);
    var next=first.zw;
    if any(a!=b) {next=textureSampleLevel(condensate,moistureSampler,b,0.).zw;}
    return vec3f(first.xy*weight.x+next*weight.y,weight.x+weight.y);
}
fn weatherShadow(p:vec3f,dir:vec3f,sky:f32)->f32 {
    if view.solver[1].w<=0. || dir.y<=0. {return sky;}
    let along=dir/max(.045,dir.y);
    let layer=mix(cloudBase(),cloudTop(),.37);
    let ambient=sky*(1.-weatherSample(p+along*max(layer-p.y,0.)).z);
    let lo=max(p.y,view.solver[2].x*16.-1440.);
    let hi=view.solver[2].y*16.-1440.;
    if lo>=hi {return ambient;}
    let step=(hi-lo)/6.;
    var optical=0.;
    for(var i=0;i<6;i++) {
        let h=lo+step*(f32(i)+.5);
        let air=weatherSample(p+along*(h-p.y));
        optical+=max(0.,air.x-(4./255.)*air.z);
    }
    return 1.-(1.-ambient)*exp(-optical*step*.0021/max(dir.y,.12));
}
