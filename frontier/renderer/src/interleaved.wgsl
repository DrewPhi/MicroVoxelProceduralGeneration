// The display, measured taps and two history planes each occupy N
// vec2<u32> elements. Two ten-word projections follow. Dense and
// sparse sampling never overwrite a live projection or prior plane.
fn historyPlane()->u32 {return (u32(view.phase.w)>>16u)&1u;}
fn cameraStart(n:u32,k:u32)->u32 {return 4u*n+10u*k;}
fn sampleOffset()->vec2i {
    return vec2i(view.phase.w&255,(view.phase.w>>8u)&255);
}
fn sparseTap(s:vec2i)->vec2u {
    let size=vec2i(view.size.xy);
    let phase=sampleOffset();
    let stride=view.cell.w;
    let upper=(size-1-phase)/vec2i(stride);
    let p=clamp(s,vec2i(0),upper)*stride+phase;
    return pixels[size.x*size.y+(p.x+size.x*p.y)/stride];
}
fn previousPixel(id:vec2u,depth:f32,n:u32)->vec3f {
    let h=cameraStart(n,historyPlane());
    let cell=bitcast<vec3i>(vec3u(pixels[h],pixels[h+1u].x));
    let phase=bitcast<vec3i>(vec3u(pixels[h+2u],pixels[h+3u].x));
    let offset=vec3f(view.cell.xyz-cell)+vec3f(view.phase.xyz-phase)*(1./524288.);
    let front=bitcast<vec3f>(vec3u(pixels[h+4u],pixels[h+5u].x));
    let right=bitcast<vec3f>(vec3u(pixels[h+6u],pixels[h+7u].x));
    let up=bitcast<vec3f>(vec3u(pixels[h+8u],pixels[h+9u].x));
    // A sky ray changes with orientation only. Subtract exact integer
    // cells before converting to floating point, even far from spawn.
    // History is centred at the display lattice. A measured ray can
    // be displaced by a quarter pixel during full-resolution motion.
    let uv0=(vec2f(id)+.5)*2./vec2f(view.size.xy)-1.;
    let ray=normalize(view.forward.xyz+uv0.x*view.right.xyz-uv0.y*view.up.xyz);
    let v=select(ray*depth+offset*.0625,ray,depth<0.);
    let z=dot(v,front);
    if z<=.0001 {return vec3f(-1.);}
    let scale=max(vec2f(dot(right,right),dot(up,up))*z,vec2f(.00001));
    let uv=vec2f(dot(v,right),-dot(v,up))/scale;
    return vec3f((uv+1.)*.5*vec2f(view.size.xy)-.5,select(length(v),-1.,depth<0.));
}
fn lumaChroma(c:vec3f)->vec3f {
    return vec3f(dot(c,vec3f(.25,.5,.25)),.5*(c.r-c.b),c.g*.5-.25*(c.r+c.b));
}
fn sampleRgb(c:vec3f)->vec3f {
    return vec3f(c.x+c.y-c.z,c.x+c.z,c.x-c.y-c.z);
}
// At a stop each pixel can read both history records locally. The
// unused confidence byte and the older plane together fit three
// complete RGB8 taps. Keep the latest depth and filtered colour in the
// usual plane for a restart. The saved projection identifies this layout.
// Every four visits replace all three archived taps plus the current
// one. No infinite tail, no permanent freeze of clouds or moving water.
fn stopEnergy(sample:u32)->vec3f {
    return pow(unpack4x8unorm(sample).rgb,vec3f(2.2));
}
fn resolveStationary(id:vec2u,i:u32,n:u32) {
    let plane=historyPlane();
    let displayIndex=(2u+plane)*n+i;
    let archiveIndex=(3u-plane)*n+i;
    var prior=pixels[displayIndex];
    var archive=pixels[archiveIndex];
    if (view.phase.w&(1<<18u))!=0 {
        let seed=prior.y&0xffffffu;
        archive=vec2u(seed|(seed<<24u),(seed>>8u)|(seed<<16u));
        prior.y=seed|((seed>>16u)<<24u);
    }
    let stride=u32(view.cell.w);
    if all(id%stride==vec2u(sampleOffset())) {
        let tap=pixels[n+i/stride];
        let a=archive.x;
        let b=(archive.x>>24u)|(archive.y<<8u);
        let c=(archive.y>>16u)|((prior.y>>24u)<<16u);
        let d=tap.y&0xffffffu;
        let energy=(stopEnergy(a)+stopEnergy(b))+(stopEnergy(c)+stopEnergy(d));
        let rgb=pow(.25*energy,vec3f(1./2.2));
        prior=vec2u(tap.x,pack4x8unorm(vec4f(rgb,0.))|((archive.y&0xff00u)<<16u));
        archive=vec2u((archive.x<<24u)|d,(archive.y<<24u)|(archive.x>>8u));
    }
    // No neighbour references these words during the stationary pass.
    pixels[displayIndex]=archive;
    pixels[archiveIndex]=prior;
    pixels[i]=vec2u(prior.x,prior.y|0xff000000u);
    if i==0u {saveProjection(cameraStart(n,plane^1u));}
}
@compute @workgroup_size(8,8)
fn resolveSamples(@builtin(global_invocation_id) id:vec3u){
    let size=view.size.xy;
    if any(id.xy>=size){return;}
    let n=size.x*size.y;
    let i=id.x+id.y*size.x;
    if view.cell.w==1 && !denseTemporal() {
        let current=pixels[i];
        pixels[2u*n+i]=vec2u(current.x,(current.y&0xffffffu)|0x10000000u);
        if i==0u {saveProjection(cameraStart(n,0u));}
        return;
    }
    if (view.phase.w&(1<<17u))!=0 {
        resolveStationary(id.xy,i,n);
        return;
    }
    let phase=vec2f(sampleOffset());
    let stride=f32(view.cell.w);
    let xy=(vec2f(id.xy)-phase)/stride;
    let nearest=vec2i(floor(xy+.5));
    let base=sparseTap(nearest);
    let anchor=bitcast<f32>(base.x);
    let direct=all(vec2f(nearest)==xy);
    let offset=vec2f(nearest)-xy+select(vec2f(0.),sampleShift(),denseTemporal());
    let tolerance=.065+max(anchor,0.)*.009;
    // Pair a narrow reconstruction kernel with a broader support for
    // rejecting impossible history. Average approximate radiance in
    // RGB. Clip history in a luminance/chroma basis in display space.
    var lo=vec3f(1.);
    var hi=vec3f(-1.);
    var mean=vec3f(0.);
    var square=vec3f(0.);
    var total=0.;
    var energy=vec3f(0.);
    var weight=0.;
    var layer=vec2f(0.);
    for(var j=0;j<9;j++) {
        let other=vec2i(j%3,j/3)-1;
        let sample=sparseTap(nearest+other);
        let rgb=unpack4x8unorm(sample.y).rgb;
        let value=lumaChroma(rgb);
        let d=bitcast<f32>(sample.x);
        let delta=vec2f(other)+offset;
        let r2=dot(delta,delta);
        let error=(d-anchor)/tolerance;
        let same=(d<0.)==(anchor<0.);
        let fit=select(0.,1./(1.+error*error),same);
        let w=max(.03,1.-r2*.37)*(.45+.55*fit);
        total+=w;
        mean+=value*w;
        square+=value*value*w;
        lo=min(lo,value);
        hi=max(hi,value);
        // At a depth discontinuity there can be two real signals
        // inside one destination pixel. Keep both in the area average,
        // but use the centre layer for motion.
        let influence=exp2(-select(8.,6.4,denseTemporal())*r2);
        let gain=influence*(.87+.13*fit);
        energy+=gain*rgb*rgb;
        weight+=gain;
        layer+=influence*fit*vec2f(d,1.);
    }
    let integrated=sqrt(energy/max(.00001,weight));
    let depth=select(layer.x/max(.00001,layer.y),anchor,direct || anchor<0.);
    mean/=total;
    let sigma=sqrt(max(vec3f(0.),square/total-mean*mean));
    // Partially restore contrast lost during spatial and temporal
    // interpolation. Clip the correction to the measured neighbourhood.
    let centre=lumaChroma(integrated);
    let sharpening=select(.54,0.43,denseTemporal());
    let code=clamp(centre+sharpening*(centre-mean),min(centre,lo),max(centre,hi));
    let current=saturate(sampleRgb(code));
    let uvz=previousPixel(id.xy,depth,n);
    var result=current;
    // Accumulate real fractional sample mass. Eight bits with sixteen
    // levels per sample represent both small footprints and long runs.
    let addition=clamp(weight,.20,1.);
    var confidence=addition;
    if all(uvz.xy>=vec2f(0.)) && all(uvz.xy<vec2f(size)-1.) {
        let camera=cameraStart(n,historyPlane());
        let wasStopped=(pixels[camera+3u].y&(1u<<17u))!=0u;
        let origin=vec2u(uvz.xy);
        let phase=fract(uvz.xy);
        let f=mix(phase,phase*phase*(3.-2.*phase),0.68);
        var mass=0.;
        var history=vec4f(0.);
        for(var j=0u;j<4u;j++) {
            let step=vec2u(j&1u,j>>1u);
            let q=origin+step;
            let prior=pixels[(2u+historyPlane())*n+q.x+q.y*size.x];
            let d=bitcast<f32>(prior.x);
            let error=(d-uvz.z)/tolerance;
            if (d<0.)==(uvz.z<0.) && abs(error)<6. {
                let w=select(1.-f,f,step>vec2u(0u));
                let gain=w.x*w.y/(1.+.35*error*error);
                let rgb=unpack4x8unorm(prior.y);
                mass+=gain;
                history+=vec4f(rgb.rgb*rgb.rgb,select(rgb.a*(255./16.),4.,wasStopped))*gain;
            }
        }
        if mass>.025 {
            history/=mass;
            let past=lumaChroma(sqrt(max(vec3f(0.),history.rgb)));
            let pad=vec3f(.012,.006,.006);
            let lower=min(code,max(lo,mean-1.5*sigma))-pad;
            let upper=max(code,min(hi,mean+1.5*sigma))+pad;
            let clipped=clamp(past,lower,upper);
            let trust=clamp(mass*2.,0.,1.)/(1.+length(clipped-past)*16.);
            let effective=min(select(2.3,1.2,denseTemporal()),history.w)*trust;
            let incoming=sampleRgb(clipped);
            let blend=min(.94,effective/(addition+effective));
            result=sqrt(mix(current*current,incoming*incoming,blend));
            confidence=effective+addition;
        }
    }
    let resolved=vec2u(bitcast<u32>(depth),pack4x8unorm(vec4f(result,confidence*(16./255.))));
    let plane=historyPlane()^1u;
    pixels[i]=vec2u(resolved.x,resolved.y|0xff000000u);
    pixels[(2u+plane)*n+i]=resolved;
    if i==0u {saveProjection(cameraStart(n,plane));}
}
fn saveProjection(h:u32) {
    pixels[h]=bitcast<vec2u>(view.cell.xy);
    pixels[h+1u]=bitcast<vec2u>(view.cell.zw);
    pixels[h+2u]=bitcast<vec2u>(view.phase.xy);
    pixels[h+3u]=bitcast<vec2u>(view.phase.zw);
    pixels[h+4u]=bitcast<vec2u>(view.forward.xy);
    pixels[h+5u]=bitcast<vec2u>(view.forward.zw);
    pixels[h+6u]=bitcast<vec2u>(view.right.xy);
    pixels[h+7u]=bitcast<vec2u>(view.right.zw);
    pixels[h+8u]=bitcast<vec2u>(view.up.xy);
    pixels[h+9u]=bitcast<vec2u>(view.up.zw);
}
