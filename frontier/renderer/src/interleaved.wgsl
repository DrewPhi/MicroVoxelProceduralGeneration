// The display, measured taps and two history planes each occupy N
// vec2<u32> elements. Two ten-word projections follow. Dense and
// sparse sampling never overwrite a live projection or prior plane.
fn cameraStart(n:u32,k:u32)->u32 {return 4u*n+10u*k;}
fn sampleOffset()->vec2i {
    return vec2i(view.phase.w&255,(view.phase.w>>8u)&255);
}
fn sparseTap(s:vec2i)->vec2u {
    let size=vec2i(view.size.xy);
    let phase=sampleOffset();
    // Resets and stopped frames return before sparseTap. In between,
    // Adaptive always has stride 2 and stores both taps at full indices.
    // Let the compiler remove the per-neighbour variable divisions.
    let stride=select(view.cell.w,2,AA_MODE==AA_ADAPTIVE);
    let upper=(size-1-phase)/vec2i(stride);
    let p=clamp(s,vec2i(0),upper)*stride+phase;
    let i=p.x+size.x*p.y;
    return pixels[size.x*size.y+select(i/stride,i,AA_MODE==AA_ADAPTIVE || pairedTaps())];
}
fn previousPixel(ray:vec3f,depth:f32,n:u32)->vec4f {
    let h=cameraStart(n,historyPlane());
    let cell=bitcast<vec3i>(vec3u(pixels[h],pixels[h+1u].x));
    let phase=bitcast<vec3i>(vec3u(pixels[h+2u],pixels[h+3u].x));
    let offset=vec3f(view.cell.xyz-cell)+vec3f(view.phase.xyz-phase)*(1./524288.);
    let front=bitcast<vec3f>(vec3u(pixels[h+4u],pixels[h+5u].x));
    let right=bitcast<vec3f>(vec3u(pixels[h+6u],pixels[h+7u].x));
    let up=bitcast<vec3f>(vec3u(pixels[h+8u],pixels[h+9u].x));
    let v=select(ray*depth+offset*.0625,ray,depth<0.);
    let z=dot(v,front);
    if z<=.0001 {return vec4f(-1.);}
    let scale=max(vec2f(dot(right,right),dot(up,up))*z,vec2f(.00001));
    let uv=vec2f(dot(v,right),-dot(v,up))/scale;
    // Magnitude of parallax in pixels at the reconstructed range.
    // Only translation transverse to the ray changes its screen
    // position when the guessed depth changes. Rotation cancels.
    let travel=.0625*length(offset-ray*dot(offset,ray));
    let parallax=.5*f32(view.size.y)*travel/(length(up)*z);
    return vec4f((uv+1.)*.5*vec2f(view.size.xy)-.5,select(length(v),-1.,depth<0.),parallax);
}
// First-order disagreement in pixels between the expected old range R
// and a measured range d. Parallax at R scales as 1/R, so the difference
// is parallax(R)*abs(1-R/d). A sky ray has zero inverse range and
// previousPixel reports its translation at unit distance. Never relax
// depth tests for zero distances or a failed trace (negative sentinel).
fn parallaxError(d:f32,depth:f32,uvz:vec4f)->f32 {
    let ratio=select(select(1.,0.,depth<0.),
        select(abs(d-uvz.z),1.,depth<0.)/max(.01,d),d>0.);
    return select(1e6,uvz.w*ratio,(d>0. || d== -1.) && (depth>0. || depth== -1.));
}
// In the curvature stencil, either depth agreement or a subpixel
// parallax difference can make a neighbour useful.
fn crossQuality(d:f32,depth:f32,uvz:vec4f,invTol:f32)->f32 {
    let diff=min(abs(d-uvz.z)*invTol,10.*parallaxError(d,depth,uvz));
    return 1.-smoothstep(.85,2.,diff);
}
// For a pair A, B between L and R, accumulate the two weighted
// differences 2A-L-B and 2B-A-R. Sharing one third of each weight
// with the other centre gives four-point Lagrange weights at unit
// gain on a fully supported line. Keep invalid depths out of the mix.
fn cubicLine(i:u32,step:u32,a:vec2u,b:vec2u,gains:vec2f,check:vec2f,
             depth:f32,uvz:vec4f,invTol:f32)->vec3f {
    let l=pixels[i-step];
    let r=pixels[i+2u*step];
    let checkL=crossQuality(bitcast<f32>(l.x),depth,uvz,invTol);
    let checkR=crossQuality(bitcast<f32>(r.x),depth,uvz,invTol);
    let k=(1./3.)*min(check.x,check.y);
    let w=mix(gains,gains.yx,k)*min(check.yx,vec2f(checkL,checkR));
    let x=unpack4x8unorm(a.y).rgb;
    let y=unpack4x8unorm(b.y).rgb;
    return w.x*(x-unpack4x8unorm(l.y).rgb)+w.y*(y-unpack4x8unorm(r.y).rgb)+(w.x-w.y)*(x-y);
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
// The optional taps for an 8 by 8 output group lie between -1 and
// +9 from its origin. That reaches one adjoining decision tile per
// axis. A negative neighbour wraps to an out-of-range unsigned index.
fn tapFlags(tile:vec2u,group:vec2u,size:vec2u)->vec4<bool> {
    let side=vec2i(i32(ADAPTIVE_TILE));
    let delta=select(-side,side,(group&vec2u(1u))!=vec2u(0u));
    let next=vec2u(vec2i(tile)+delta);
    return vec4<bool>(extraTap(tile),
                      next.x<size.x && extraTap(vec2u(next.x,tile.y)),
                      next.y<size.y && extraTap(vec2u(tile.x,next.y)),
                      all(next<size) && extraTap(next));
}

// RGB8 approximates light^(1/2.2). In squared-code space the
// power mean has order 1.1. Its second-order variance term at the
// midpoint gives this bounded approximation, even for a black endpoint.
fn mixEnergy(a:vec3f,b:vec3f,w:f32)->vec3f {
    let delta=a-b;
    let lift=.10*w*(1.-w)*delta*delta/max(vec3f(1e-5),a+b);
    return sqrt(mix(a,b,w)+lift);
}

// Each group spans at most five primary taps per axis. Include one
// neighbour on either side for the 3 by 3 filter. All lanes participate
// in staging, including lanes past the edge of a partial workgroup.
var<workgroup> primary:array<vec2u,49>;
@compute @workgroup_size(8,8)
fn resolveSamples(@builtin(global_invocation_id) id:vec3u,@builtin(workgroup_id) group:vec3u,
                  @builtin(local_invocation_index) lane:u32){
    let size=view.size.xy;
    let tileBase=vec2i(group.xy*4u);
    let tiled=AA_MODE==AA_ADAPTIVE;
    if tiled && pairedTaps() {
        if lane<49u {
            primary[lane]=sparseTap(tileBase+vec2i(i32(lane%7u),i32(lane/7u))-1);
        }
        workgroupBarrier();
    }
    if any(id.xy>=size){return;}
    let n=size.x*size.y;
    let i=id.x+id.y*size.x;
    if view.cell.w==1 && !denseTemporal() {
        var current=vec2u(0u);
        if INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE {
            // A cut has no previous frame. Read the immutable dense plane.
            // Use the footprint bound to preserve fully covered samples.
            let tap=pixels[n+i];
            let color=unpack4x8unorm(tap.y);
            let centre=color.rgb*color.rgb;
            var energy=vec3f(0.);
            var mass=0.;
            for(var j=0u;j<4u;j++) {
                let axis=select(vec2i(1,0),vec2i(0,1),j>=2u);
                let p=vec2i(id.xy)+select(axis,-axis,(j&1u)!=0u);
                if any(vec2u(p)>=size) {continue;}
                let other=pixels[n+u32(p.x)+u32(p.y)*size.x];
                let c=unpack4x8unorm(other.y).rgb;
                energy+=c*c;
                mass+=1.;
            }
            let weight=.58*(1.-color.a);
            let rgb=mixEnergy(centre,energy/max(1.,mass),weight);
            current=vec2u(tap.x,pack4x8unorm(vec4f(rgb,1.)));
            pixels[i]=current;
        } else {
            current=pixels[i];
        }
        pixels[2u*n+i]=vec2u(current.x,(current.y&0xffffffu)|0x10000000u);
        if i==0u {saveProjection(cameraStart(n,0u));}
        return;
    }
    if (view.phase.w&(1<<17u))!=0 {
        resolveStationary(id.xy,i,n);
        return;
    }
    let phase=vec2f(sampleOffset());
    let stride=select(f32(view.cell.w),2.,AA_MODE==AA_ADAPTIVE);
    let xy=(vec2f(id.xy)-phase)/stride;
    // At stride two a phase mismatch rounds to the next primary tap.
    // The same bit locates the lower corner of the optional quartet.
    let mismatch=(id.xy^vec2u(phase))&vec2u(1u);
    let nearest=select(vec2i(floor(xy+.5)),vec2i((id.xy+mismatch-vec2u(phase))/2u),tiled);
    let index=dot(nearest-tileBase+1,vec2i(1,7));
    var base=vec2u(0u);
    if tiled {base=primary[index];} else {base=sparseTap(nearest);}
    var measured=all(vec2f(nearest)==xy);
    let alt=vec2i(alternatePhase(vec2u(phase)));
    let spacing=select(2,3,AA_MODE==AA_FLIGHT);
    let tile=(group.xy/2u)*ADAPTIVE_TILE;
    var flags=vec4<bool>(false);
    if tiled {flags=tapFlags(tile,group.xy,size);}
    if pairedTaps() && all(vec2i(id.xy)%vec2i(spacing)==alt) &&
            (flags.x || (!tiled && extraTap(id.xy))) {
        base=pixels[n+i];
        measured=true;
    }
    let anchor=bitcast<f32>(base.x);
    let direct=measured;
    let offset=vec2f(nearest)-xy+select(vec2f(0.),sampleShift(),denseTemporal());
    let coverageFilter=AA_MODE>=AA_STABLE;
    let adaptive=INTEGRATE_MEADOW && AA_MODE==AA_ADAPTIVE;
    let coverage=unpack4x8unorm(base.y).a;
    let partial=select(0.,1.-coverage,coverageFilter && direct);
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
    let count=select(9,13,select(pairedTaps(),any(flags),tiled));
    for(var j=0;j<count;j++) {
        let other=vec2i(j%3,j/3)-1;
        var sample=vec2u(0u);
        var delta=vec2f(other)+offset;
        if j>=9 {
            // Signed integer division truncates toward zero. Add one
            // full interval before the remainder at the left/top edge.
            let origin=select(vec2i(id.xy)-(vec2i(id.xy)+spacing-alt)%vec2i(spacing),
                              vec2i(id.xy+mismatch)-1,tiled);
            let q=origin+vec2i((j-9)&1,(j-9)>>1u)*spacing;
            if any(vec2u(q)>=size) {continue;}
            if tiled {
                let side=(vec2u(q)/ADAPTIVE_TILE)!=(tile/ADAPTIVE_TILE);
                if !select(select(flags.x,flags.y,side.x),select(flags.z,flags.w,side.x),side.y) {continue;}
            } else if !extraTap(vec2u(q)) {continue;}
            sample=pixels[n+u32(q.x)+size.x*u32(q.y)];
            delta=(vec2f(q)-vec2f(id.xy))/stride;
        } else if tiled {
            sample=primary[index+other.x+7*other.y];
        } else {
            sample=sparseTap(nearest+other);
        }
        let rgb=unpack4x8unorm(sample.y).rgb;
        let value=lumaChroma(rgb);
        let d=bitcast<f32>(sample.x);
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
        let kernel=select(11.-2.*partial,9.-4.*partial,denseTemporal());
        let spread=select(select(8.,6.4,denseTemporal()),kernel,coverageFilter);
        let influence=exp2(-spread*r2);
        let gain=influence*(.87+.13*fit);
        energy+=gain*rgb*rgb;
        weight+=gain;
        layer+=influence*fit*vec2f(d,1.);
    }
    let integrated=sqrt(energy/max(.00001,weight));
    let depth=select(layer.x/max(.00001,layer.y),anchor,direct || anchor<0.);
    // A sky ray changes with orientation only. Subtract exact integer
    // cells before converting to floating point, even far from spawn.
    // History is centred at the display lattice. A measured ray can
    // be displaced by a quarter pixel during full-resolution motion.
    let uv0=(vec2f(id.xy)+.5)*2./vec2f(view.size.xy)-1.;
    let ray=normalize(view.forward.xyz+uv0.x*view.right.xyz-uv0.y*view.up.xyz);
    let uvz=previousPixel(ray,depth,n);
    mean/=total;
    let sigma=sqrt(max(vec3f(0.),square/total-mean*mean));
    // Partially restore contrast lost during spatial and temporal
    // interpolation. Clip the correction to the measured neighbourhood.
    let centre=lumaChroma(integrated);
    let contrast=saturate(5.*length(sigma));
    // A large baseline increases uncertainty at silhouettes. Taper
    // terrain sharpening according to transverse motion.
    let travel=smoothstep(.5,3.,uvz.w);
    let strength=select(1.,1.-.8*travel,adaptive && depth>=0.);
    let sharpening=select(select(.54,.43,denseTemporal()),
        mix(.44,.19,partial)*strength,coverageFilter);
    let code=clamp(centre+sharpening*(centre-mean),min(centre,lo),max(centre,hi));
    let current=saturate(sampleRgb(code));
    var result=current;
    // Interpolate the four old taps in display space to limit repeated
    // colour bleed. Adaptive then blends that estimate with the new
    // observation in approximate light energy.
    // Accumulate fractional sample mass. Eight bits with sixteen
    // levels per sample represent both small footprints and long runs.
    // Direct samples carry information at frequencies above the sparse
    // lattice. Reconstructed holes should not erase a valid past tap.
    let measuredWeight=select(.23,.95-.40*partial,direct);
    let addition=select(clamp(weight,.20,1.),measuredWeight,coverageFilter);
    var confidence=addition;
    // Failed traces have no valid range for history. Only -1 is sky.
    if (!adaptive || depth>0. || depth== -1.) && all(uvz.xy>=vec2f(0.)) && all(uvz.xy<vec2f(size)-1.) {
        // Bound leniency even when rotation dominates. Reject a
        // mismatch earlier during a lateral pass with large parallax.
        let slack=clamp(.38*uvz.z/max(.1,uvz.w),tolerance*.6,tolerance*3.);
        let historyTolerance=select(tolerance,slack,coverageFilter && depth>=0.);
        let camera=cameraStart(n,historyPlane());
        let wasStopped=(pixels[camera+3u].y&(1u<<17u))!=0u;
        let origin=vec2u(uvz.xy);
        let phase=fract(uvz.xy);
        let f=mix(phase,phase*phase*(3.-2.*phase),select(.68,0.,coverageFilter));
        let curve=.5*phase*(1.-phase);
        var mass=0.;
        var history=vec4f(0.);
        let start=(2u+historyPlane())*n+origin.x+origin.y*size.x;
        let p00=pixels[start];
        let p10=pixels[start+1u];
        let p01=pixels[start+size.x];
        let p11=pixels[start+size.x+1u];
        var weights=vec4f(0.);
        var checks=vec4f(0.);
        let interior=all(origin>=vec2u(1u)) && all(origin+2u<size);
        for(var j=0u;j<4u;j++) {
            let step=vec2u(j&1u,j>>1u);
            let prior=select(select(p00,p10,step.x!=0u),select(p01,p11,step.x!=0u),step.y!=0u);
            let d=bitcast<f32>(prior.x);
            let error=(d-uvz.z)/historyTolerance;
            let valid=(d<0.)==(uvz.z<0.) && abs(error)<6. && (!adaptive || d>0. || d== -1.);
            // During rotation, even a branch and the sky behind it can
            // move together. Dropping one shifts the bilinear centroid.
            let px=parallaxError(d,depth,uvz);
            let aligned=select(0.,1.-smoothstep(.025,.50,px),adaptive);
            checks[j]=1.-smoothstep(.85,2.,min(abs(error),10.*px));
            let w=select(1.-f,f,step>vec2u(0u));
            let area=w.x*w.y;
            let constrained=area/(1.+select(.35,.20,coverageFilter)*error*error);
            let gain=mix(select(0.,constrained,valid),area,aligned);
            let rgb=unpack4x8unorm(prior.y);
            weights[j]=gain;
            mass+=gain;
            history+=vec4f(select(rgb.rgb*rgb.rgb,rgb.rgb,coverageFilter),select(rgb.a*(255./16.),4.,wasStopped))*gain;
        }
        if mass>.025 {
            history/=mass;
            var stable=0.;
            var magnifying=0.;
            var motion=0.;
            if adaptive {
                // High-contrast native detail aliases before the distant
                // flower integral takes over. Estimate cells per pixel at
                // forward depth, including the off-axis projection factor.
                let width=cellsAcross(16.*max(anchor,0.)*dot(ray,view.forward.xyz));
                let risk=smoothstep(.55,1.60,width)*(1.-smoothstep(2.25,MEADOW_FULL,width));
                // Fade out by half a pixel, before the nearest history tap
                // used for the cross can change. A camera turn can
                // cancel translation in screen space but still have parallax.
                // A closer view reveals detail below the old sampling rate.
                // Lower the confidence carried into the next frame. Depth
                // and uvz.z are both ranges along the respective unit rays.
                let growth=(uvz.z-depth)/max(.01,uvz.z);
                magnifying=risk*smoothstep(.0025,.030,growth);
                motion=max(length(uvz.xy-vec2f(id.xy)),uvz.w);
                stable=risk*(1.-smoothstep(.04,.50,motion))*smoothstep(.3,.85,mass);
            }
            // Use both rows and both columns of the bilinear footprint.
            // Rounding to a single centre here would switch derivatives
            // at half a pixel, just where the correction is largest.
            // The near-stationary stencil fades out before that switch.
            var historyColor=history.rgb;
            if adaptive && interior && mass>.55 && stable<1. {
                let invTol=1./historyTolerance;
                let x=cubicLine(start,1u,p00,p10,weights.xy,checks.xy,depth,uvz,invTol)
                     +cubicLine(start+size.x,1u,p01,p11,weights.zw,checks.zw,depth,uvz,invTol);
                let y=cubicLine(start,size.x,p00,p01,weights.xz,checks.xz,depth,uvz,invTol)
                     +cubicLine(start+1u,size.x,p10,p11,weights.yw,checks.yw,depth,uvz,invTol);
                historyColor+=1.25*(1.-stable)*(curve.x*x+curve.y*y)*smoothstep(.55,.9,mass)/mass;
            }
            var neighbours=vec4f(0.);
            var transport=vec3f(0.);
            var rangeLo=history.rgb;
            var rangeHi=history.rgb;
            var axialDifference=vec3f(0.);
            if coverageFilter && (!adaptive || stable>0.) && mass>.65 && interior {
                let mid=origin+vec2u(f>=vec2f(.5));
                let k=(2u+historyPlane())*n+mid.x+size.x*mid.y;
                let middle=pixels[k];
                let midRgb=unpack4x8unorm(middle.y).rgb;
                for(var axis=0u;axis<2u;axis++) {
                    let delta=select(1u,size.x,axis==1u);
                    let a=pixels[k-delta];
                    let b=pixels[k+delta];
                    let ranges=bitcast<vec3f>(vec3u(a.x,middle.x,b.x));
                    let deviation=abs(ranges-uvz.z);
                    var worst=max(deviation.x,max(deviation.y,deviation.z));
                    if adaptive {
                        // The curvature stencil needs tighter alignment than
                        // bilinear colour. Require all three to agree to 0.2 px
                        // before relaxing the original two-tolerance test.
                        let dx=parallaxError(ranges.x,depth,uvz);
                        let dy=parallaxError(ranges.y,depth,uvz);
                        let dz=parallaxError(ranges.z,depth,uvz);
                        worst=min(worst,10.*historyTolerance*max(dx,max(dy,dz)));
                    }
                    if worst<historyTolerance*2. {
                        let x=unpack4x8unorm(a.y).rgb;
                        let y=unpack4x8unorm(b.y).rgb;
                        let valid=smoothstep(.65,.90,mass)*(1.-smoothstep(.85,2.,worst/historyTolerance));
                        historyColor+=.72*select(1.,stable*valid,adaptive)*curve[axis]*(2.*midRgb-x-y);
                        // These samples were measured at different phases.
                        // Reuse the validated cross for a symmetric footprint
                        // on fresh observations. Missing axes retain centre weight.
                        if adaptive && stable>0. {
                            neighbours+=valid*vec4f(x*x+y*y,2.);
                            // Along one axis the odd term of bilinear transport
                            // is i*d*sin(w). Four taps add an odd third difference
                            // without changing DC, slope or the quadratic term.
                            // The low-frequency Taylor coefficient is 1/6. Use a
                            // larger, bounded fit for fine moving texture.
                            let d=uvz[axis]-f32(mid[axis]);
                            if valid>0. && mid[axis]>=2u && mid[axis]+2u<size[axis] {
                                let left=pixels[k-2u*delta];
                                let right=pixels[k+2u*delta];
                                let gaps=abs(bitcast<vec2f>(vec2u(left.x,right.x))-uvz.z);
                                let support=1.-smoothstep(.85,2.,max(gaps.x,gaps.y)/historyTolerance);
                                let leftRgb=unpack4x8unorm(left.y).rgb;
                                let rightRgb=unpack4x8unorm(right.y).rgb;
                                // The two-cell difference has gain sin²(w).
                                // Restore mid-frequency contrast without boosting
                                // an alternating one-pixel pattern.
                                let middleBand=.25*(2.*midRgb-leftRgb-rightRgb);
                                transport+=.80*stable*valid*support*.5*(curve.x+curve.y)*middleBand;
                                let farPair=rightRgb-leftRgb;
                                let third=(y-x)-.5*farPair;
                                let fit=mix(.31,.45,smoothstep(.04,.18,motion));
                                transport+=stable*valid*support*d*fit*third;
                                // A fading pair must not abruptly widen the bound for the other axis.
                                rangeLo=min(rangeLo,mix(midRgb,min(midRgb,min(x,y)),valid));
                                rangeHi=max(rangeHi,mix(midRgb,max(midRgb,max(x,y)),valid));
                            }
                            axialDifference+=select(1.,-1.,axis==1u)*(2.*midRgb-x-y);
                        }
                    }
                }
            }
            if adaptive && stable>0. {
                // Bilinear reprojection leaves variance 2*curve per axis.
                // Share the .28 residual equally between the axes at
                // full confidence to reduce directional trails.
                // The extra second differences preserve the sum and centroid.
                // Each complete opposite pair contributes at most two.
                let both=max(0.,.5*neighbours.w-1.);
                historyColor+=.14*stable*both*(curve.x-curve.y)*axialDifference;
                // The odd correction can advance a colour toward its neighbours
                // but cannot create a new extreme outside the accepted cross.
                historyColor=clamp(historyColor+transport,min(rangeLo,historyColor),max(rangeHi,historyColor));
            }
            let past=lumaChroma(select(sqrt(max(vec3f(0.),historyColor)),historyColor,coverageFilter));
            // A new 2x2 phase can miss a narrow flash of petal colour
            // entirely. Do not let an inferred hole clip that prior away.
            // A forward flight can have near-zero transverse parallax
            // at the centre of the image. Convert the relative change
            // in range to pixels at one focal length from the centre.
            // Tighten clipping for either source of relative motion.
            let axial=.5*f32(size.y)*abs(uvz.z-depth)/(length(view.up.xyz)*max(.01,uvz.z));
            let travelWeight=1.-smoothstep(.5,2.25,length(vec2f(uvz.w,axial)));
            let movingPad=select(0.,select(.10,.03,direct)*travelWeight,adaptive);
            let pad=vec3f(.012,.006,.006)+mix(movingPad,select(.32,.13,direct),stable);
            let radius=select(1.5,select(2.2,1.8,direct),coverageFilter);
            let lower=min(code,max(lo,mean-radius*sigma))-pad;
            let upper=max(code,min(hi,mean+radius*sigma))+pad;
            let clipped=clamp(past,lower,upper);
            let trust=clamp(mass*select(2.,2.75,coverageFilter),0.,1.)/(1.+length(clipped-past)*select(16.,8.,coverageFilter));
            let cap=select(select(2.3,1.2,denseTemporal()),mix(1.1,select(2.3,1.8,denseTemporal()),contrast),coverageFilter);
            // Inferred neighbours rotate with the 2x2 sampling phase.
            // Discount those estimates more than a direct measurement.
            // Use the same mass to update confidence and blend colours.
            // A quarter-rate tile has three inferred pixels per measured
            // ray. Keep more reliable history and lower the contribution
            // from those holes. Fade both changes with camera travel.
            let capWeight=travelWeight*(1.-stable);
            let baseCap=cap*select(1.,1.+.85*capWeight,adaptive && depth>0. && !flags.x)+1.85*stable;
            // Shorten history as motion increases while retaining
            // some support for the unmeasured pixels of the 2x2 grid.
            let travelCap=mix(baseCap,1.65,smoothstep(.015,.14,motion));
            let effective=min(mix(baseCap,min(baseCap,travelCap),stable),history.w)*trust;
            let oldRgb=sampleRgb(clipped);
            // Clipping in luma/chroma may put RGB outside the unit cube.
            // Clamp before squaring so negative overshoot cannot add light.
            let incoming=select(oldRgb,saturate(oldRgb),adaptive);
            let fresh=addition*mix(1.,select(0.,1.,direct),stable);
            // Travel is in pixels per frame. Only damp new measurements
            // near a standstill if several samples already support the
            // estimate. The next direct tap always contributes.
            let measuredHistory=smoothstep(1.22,3.25,history.w)*stable*trust;
            let quiet=1.-smoothstep(0.,.05,motion);
            let hole=select(0.,smoothstep(.65,.98,mass)*trust*travelWeight,adaptive && !direct && !flags.x);
            let accepted=fresh*(1.-.43*measuredHistory*quiet)*(1.-.66*hole);
            let blend=min(.94+.06*stable,effective/max(.0001,accepted+effective));
            result=select(sqrt(mix(current*current,incoming*incoming,blend)),mix(current,incoming,blend),coverageFilter && !adaptive);
            if adaptive && stable>0. {
                // Filter only the new observation, in approximate light
                // energy. A hole with zero fresh weight cannot accumulate
                // this blur. The four neighbours together contribute at
                // most 46% in chroma and 17.1% in luma. Keep the same
                // estimate for display and for seeding the stopped view.
                let observed=integrated*integrated;
                let residual=neighbours.rgb-neighbours.w*observed;
                let luma=dot(residual,vec3f(.25,.5,.25));
                // The red-blue opponent axis contributes neither luma
                // nor green excess. Share less of it across neighbours
                // during motion to retain saturated petal detail. At
                // rest its weight returns to the common chroma weight.
                let rb=vec3f(.5,0.,-.5)*(residual.x-residual.z);
                let corrected=saturate(observed+mix(.072,.115,quiet)*(residual-.63*luma)-.054*(1.-quiet)*rb);
                let filtered=mixEnergy(corrected,incoming*incoming,blend);
                result=mix(result,filtered,stable);
            }
            confidence=(1.-.72*magnifying)*effective+accepted;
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
