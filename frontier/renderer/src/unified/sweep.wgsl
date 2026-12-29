// The sweep program is compiled for this scene, projection and path alone.
// Internal nodes hold one signed cut at each endpoint and two child IDs.
// The high bit labels palette entries. Branches never interpolate colours.
fn leafColour(tag:u32)->vec4f {
    if tag==0xffffffffu {return SKY;}
    return lights[tag&0x7fffffffu];
}

@compute @workgroup_size(8,8)
fn replay(@builtin(global_invocation_id) id:vec3u) {
    let n=u32(view.size.x);
    if any(id.xy>=vec2u(n)) {return;}
    let index=id.y*n+id.x;
    var tag=offsets[index];
    if tag>=0x80000000u {
        result[index]=leafColour(tag);
        return;
    }
    let t=view.size.w;
    var p=Poly(vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(0.),vec2f(1.,0.),vec2f(1.),vec2f(0.,1.),4u);
    var steps=0u;
    loop {
        if tag>=0x80000000u {
            paint(&p,leafColour(tag));
            if count==0u {break;}
            count--;
            tag=todo[count].cursor;
            p=todo[count].poly;
        } else {
            let k=4u*tag;
            let ab=spans[k+1u];
            let cd=spans[k+3u];
            let start=bitcast<vec3f>(vec3u(spans[k],ab.x));
            let end=bitcast<vec3f>(vec3u(spans[k+2u],cd.x));
            var q=split(&p,mix(start,end,t));
            tag=cd.y;
            if q.n!=0u {
                if p.n!=0u {
                    if tag>=0x80000000u {paint(&p,leafColour(tag));}
                    else {enqueue(&p,vec2i(0),2,tag);}
                }
                tag=ab.y;
                p=q;
            }
        }
        steps++;
        if failed || steps>8192u {sum.w=-1.;break;}
    }
    result[index]=sum;
}
