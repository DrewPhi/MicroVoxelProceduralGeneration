// Front station. The primary flight group is flanked by incidence and
// vertical speed on the left, matched engine instruments on the right.
fn blackbird(uv:vec2f)->vec3f {
    let xy=uv*vec2f(512.,288.);
    let mach=view.wind.w/(340.3*sqrt(1.-.0000225577*clamp(view.flight.y,0.,11000.)));
    let knots=view.flight.x/1.852;
    let feet=max(0.,view.flight.y*3.28084);
    let deck=vec3f(.099,.119,.127)*(.88+.19*uv.y);
    if xy.y<47. {
        let slot=u32(xy.x/102.4);
        let p=vec2f(xy.x-102.4*f32(slot),xy.y);
        if any(abs(p-vec2f(51.,23.))>vec2f(49.,21.)) {return deck;}
        if slot==0u || slot==4u {
            let gear=slot==0u;

            let lamp=select(select(view.motion.y,view.motion.x,p.x>51.)>.83 && select(view.screen_pages.w!=0u,view.motion.w>0.,p.x>51.),view.radio.w==1.,gear);
            var lit=select(AMBER,MINT,gear);
            if gear && view.radio.w>1. {lit=AMBER;}
            var ink=label(p,vec2f(44.,7.),vec2f(2.),vec3u(65,66,32));
            if gear {ink=letters(p,vec2f(36.,7.),vec2f(2.),array<u32,8>(71,69,65,82,0,0,0,0),4u);}
            if abs(p.y-30.)<6. && abs(abs(p.x-51.)-17.)<13. {
                return lit*select(.09,1.,lamp || (gear && view.radio.w>1.));
            }
            return mix(FACE,WHITE,ink);
        }
        let col=slot-1u;
        let units=array<vec3u,3>(vec3u(69,65,83),vec3u(65,76,84),vec3u(77,67,72));
        let values=array<f32,3>(knots,feet,mach*100.);
        let digits=select(3u,5u,col==1u);
        let origin=vec2f(52.-6.*f32(digits),21.);
        var ink=number(p,origin,vec2f(3.),u32(round(values[col])),digits);
        if col==2u && length(p-vec2f(origin.x+10.,35.))<2. {ink=1.;}
        return mix(mix(INK,WHITE,label(p,vec2f(40.,6.),vec2f(2.),units[col])),vec3f(1.,.81,.49),ink);
    }
    let bottom=xy.y>=167.;
    let engine=xy.x>=352.;
    let idx=min(4u,select(min(2u,u32(xy.x/117.34)),3u+u32(max(0.,xy.x-352.)/80.),engine));
    if engine && abs(xy.y-167.)<13. {
        let ap=xy.x<432.;
        let lit=select(view.radio.z>.5,view.radio.y>.5,ap);
        let ink=select(AMBER,MINT,ap)*select(.29,1.,lit);
        let name=select(vec3u(65,79,65),vec3u(72,76,68),ap);
        return mix(FACE,ink,label(xy,vec2f(select(454.,375.,ap),160.),vec2f(3.),name));
    }
    let center=vec2f(select((f32(idx)+.5)*117.34,392.+80.*(f32(idx)-3.),engine),select(107.,227.,bottom));
    let radius=select(56.,39.,engine);
    let p=(xy-center)/radius;
    let r=length(p);
    let aa=.85/radius;
    if r>1. {
        let screw=abs(p)-.86;
        if length(screw)<.068 {return select(vec3f(.22),INK,abs(screw.x+screw.y)<.022);}
        if any(abs(p)>vec2f(1.025)) {return deck;}
        return FACE;
    }
    if r>.89 {return vec3f(.06,.073,.082)*(.85-.53*p.y+.4*cos(64.*r));}
    if idx==1u && !bottom {return dial(p,2u);}
    var color=vec3f(.011,.016,.019)+vec3f(.016)*max(0.,-p.y);
    let hsi=idx==1u;
    let power=select(view.motion.y,view.motion.x,idx==4u);
    let running=select(view.motion.w>0.,view.screen_pages.w!=0u,idx==3u);
    let rpm=select(0.,58.+42.*min(power/.83,1.),running);
    let exhaust=select(0.,320.+430.*power,running);
    let vsi=view.nav.y*196.8504;
    let heading=view.nav.x;
    let nums=array<f32,5>(select(view.motion.z,vsi/100.,bottom),heading,select(knots,feet,bottom),select(rpm,exhaust,bottom),select(rpm,exhaust,bottom));
    let units=array<vec3u,5>(select(vec3u(65,79,65),vec3u(86,83,73),bottom),vec3u(72,68,71),select(vec3u(75,84,83),vec3u(70,84,32),bottom),vec3u(82,80,77),vec3u(82,80,77));
    let ranges=array<f32,5>(select(40.,120.,bottom),360.,select(800.,1000.,bottom),select(110.,1000.,bottom),select(110.,1000.,bottom));
    let value=nums[idx];
    let alt=idx==2u && bottom;
    let fraction=select(clamp((value+select(0.,select(10.,60.,bottom),idx==0u))/ranges[idx],0.,1.),fract(value/1000.),alt);
    let sweep=select(4.89,TAU,alt || hsi);
    let start=select(-sweep*.5,select(0.,-radians(heading),hsi),alt || hsi);
    let angle=atan2(p.x,-p.y);
    let a=fract((angle-start)/TAU+1.)*TAU;
    let divisions=select(10.,8.,idx==2u && !bottom);
    let tick=a/sweep*select(divisions*5.,36.,hsi);
    let major=round(tick)%select(5.,3.,hsi)==0.;
    if a<sweep+.01 && r>select(.78,.69,major) && abs(tick-round(tick))<select(.115,.19,major) {color=WHITE;}
    if hsi {
        let cardinal=round(tick/9.);
        let names=array<u32,4>(78,69,83,87);
        let loc=radial(start+cardinal*TAU*.25)*.56;
        color=mix(color,WHITE,label(p,loc-vec2f(.061,.10),vec2f(.041),vec3u(names[u32(cardinal)%4u],32,32)));
        if abs(p.x)<.05 && p.y<-.69 {color=AMBER;}
    }
    if !hsi && !engine && r>.47 && r<.7 {
        let j=round(a/sweep*divisions);
        let at=radial(start+sweep*j/divisions)*.588;
        let n=select(j*100.,j,alt);
        let digit=select(abs(select(j*4.-10.,j*12.-60.,bottom)),select(n,n%10.,alt),idx==2u);
        if (j%2.==0. || alt) && a<sweep+.04 {
            let count=select(select(1u,2u,digit>=10.),3u,digit>=100.);
            color=mix(color,WHITE,number(p,at-vec2f(.049*f32(count),.067),vec2f(.026),u32(digit),count));
        }
    }
    let dir=radial(select(start+sweep*fraction,view.nav.z,hsi));
    if !hsi || view.nav.w>.005 {color=mix(color,select(WHITE,AMBER,hsi),stroke(p,-dir*.15,dir*.72,.019,aa));}
    if r<.087 {color=select(vec3f(.23),FACE,r<.06);}
    let unit=select(units[idx],vec3u(69,71,84),engine && bottom);
    let size=select(.034,.041,engine);
    let digits=select(3u,5u,alt);
    if abs(p.y-.32)<.13 && abs(p.x)<size*2.*f32(digits)+.04 {color=INK;}
    let ink=number(p,vec2f(-size*(2.*f32(digits)-.5),.32-size*2.5),vec2f(size),u32(round(abs(value))),digits);
    if value<0. && abs(p.y-.32)<.02 && abs(p.x+.28)<.04 {color=WHITE;}
    return mix(color,WHITE,max(ink,label(p,vec2f(-5.5*size,-.39),vec2f(size),unit)));
}

// Integrate emission only along the portion of the eye ray inside each
// nozzle's bounding volume. Pressure cells contract and fade downstream.
fn reheat(v:V)->vec4f {
    let port=v.local.x>0.;
    let power=select(view.motion.x,view.motion.y,port);
    let running=select(view.motion.w>0.,view.screen_pages.w!=0u,port);
    let ray=normalize(v.local-view.eye.xyz);
    if !running || dot(ray,v.normal)>=0. {discard;}
    let burn=smoothstep(.83,1.,power);
    let origin=v.local-vec3f(select(-4.95,4.95,port),0.,-15.5);
    let halfSize=vec3f(1.25,1.25,4.25);
    let limit=(halfSize-sign(ray)*origin)/max(abs(ray),vec3f(1e-6));
    let stride=min(limit.x,min(limit.y,limit.z))/24.;
    let phase=view.sun.w*17.+select(0.,4.,port);
    let extent=1.24+power*1.65+burn*5.0;
    var light=vec3f(0.);
    var depth=0.;
    for(var i=0;i<24;i++) {
        let p=origin+ray*((f32(i)+.5)*stride);
        let d=3.94-p.z;
        if d<0. || d>extent {continue;}
        let t=d/extent;
        let pulse=sin(d*6.8-phase);
        let diamond=cos(4.2*d+.15*pulse);
        let radius=(.65-.26*t+.09*diamond+.04*pulse)*(1.-t*t);
        let r=length(p.xy)/max(.02,radius);
        let fade=(1.-t)*(1.-smoothstep(.62,1.38,r));
        let core=1.-smoothstep(.02,.75,r);
        let white=core*(.65+.35*diamond);
        let hot=mix(vec3f(1.,.26,.055),vec3f(1.,.91,.65),white);
        let edge=mix(hot,vec3f(.36,.40,1.),smoothstep(.73,1.22,r));
        let gas=fade*stride*(.065+power*.19+burn*(1.8+white));
        light+=mix(vec3f(.44,.41,.39),edge,burn)*gas;
        depth+=gas;
    }
    if depth<.001 {discard;}
    return vec4f(light/max(.001,depth),1.-exp(-depth));
}

// Rear station range and bearing are relative to the departure point.
fn navigator(uv:vec2f)->vec3f {
    let p=(uv-.5)*vec2f(1.77,1.);
    let r=length(p);
    if view.screen_pages.z==0u {return FACE;}
    if abs(p.x)>.45 {
        let i=min(3u,u32(uv.y*4.));
        let row=vec2f(abs(p.x)-.455,fract(uv.y*4.));
        if row.x>.40 || row.y<.04 || row.y>.96 {return vec3f(.11,.13,.14);}
        let left=p.x<0.;
        let a=array<vec3u,4>(vec3u(72,68,71),vec3u(75,84,83),vec3u(65,76,84),vec3u(86,83,73));
        let b=array<vec3u,4>(vec3u(66,82,71),vec3u(78,77,32),vec3u(84,65,83),vec3u(65,79,65));
        let x=array<f32,4>(view.nav.x,view.flight.x/1.852,view.flight.y*3.28084,view.nav.y*196.85);
        let y=array<f32,4>((view.nav.x+degrees(view.nav.z)+360.)%360.,view.nav.w/1.852,view.wind.w*1.94384,view.motion.z);
        let value=select(y[i],x[i],left);
        let t=vec2f(p.x-select(.65,-.65,left),row.y*.25);
        let name=label(t,vec2f(-.085,.035),vec2f(.014),select(b[i],a[i],left));
        let digit=number(t,vec2f(-.14,.135),vec2f(.014),u32(round(abs(value))),5u);
        if value<0. && abs(t.y-.17)<.01 && abs(t.x+.17)<.02 {return MINT;}
        return mix(mix(INK,WHITE,name),MINT,digit);
    }
    if r>.41 {return vec3f(.09,.11,.12);}
    if r>.36 {return vec3f(.03+.02*sin(r*205.));}
    let range=exp2(ceil(log2(max(1.,view.nav.w))));
    let ring=abs(fract(r/.083+.5)-.5);
    let beam=radial(view.nav.z)*.332*view.nav.w/range;
    let crosshair=min(abs(p.x),abs(p.y))<.002;
    var c=vec3f(.018,.054,.036)+MINT*f32(crosshair || ring<.029)*.25;
    if view.nav.w>.005 {c+=MINT*stroke(p,vec2f(0.),beam,.002,.002);}
    if length(p-beam)<.012 {return MINT;}
    return c;
}
