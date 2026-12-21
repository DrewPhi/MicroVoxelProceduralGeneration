// Supported flow uses the same water interface and optical rays as resting
// columns. Only the search for the first occupied span has a local index.
override FLOW_LIMIT:u32=16u;
@group(0) @binding(73) var<storage,read> flowing_columns:array<u32>;

fn decoded_flow_span(word:u32,base:i32) -> vec2i {
    if word==0u {return vec2i(0);}
    return base+vec2i(i32(word&65535u),i32(word>>16u));
}

fn flow_word(map:FlowView, local:vec2u) -> u32 {
    if FLOW_LIMIT>5u && map.address.z == 0xffffffffu {
        let q=local>>vec2u(3u);
        let entry=map.address.w+3u*(q.x+q.y*(map.address.x>>3u));
        let base=flowing_columns[entry+2u]>>7u;
        if base==0u {return 0u;}
        return flowing_columns[base+(local.x&7u)+8u*(local.y&7u)];
    }
    return flowing_columns[map.address.z+local.x+local.y*map.address.x];
}

fn flow_column(cell:vec2i) -> vec2i {
    var result=vec2i(0);
    for(var i=0u;i<FLOW_LIMIT;i+=1u) {
        let map=lattice_view.flowing_water[i];
        if map.address.x==0u {break;}
        let local=cell-map.bounds.xy;
        if all(local>=vec2i(0)) && all(local<vec2i(map.address.xy)) {
            let word=flow_word(map,vec2u(local));
            let span=decoded_flow_span(word,map.bounds.z);
            if span.y>span.x && (result.y==result.x || span.y>result.y) {result=span;}
        }
    }
    return result;
}

fn flow_overlap(lo:vec2i,hi:vec2i,y0:f32,y1:f32) -> bool {
    for(var i=0u;i<FLOW_LIMIT;i+=1u) {
        let map=lattice_view.flowing_water[i];
        if map.address.x==0u {break;}
        if all(lo<map.bounds.xy+vec2i(map.address.xy)) && all(hi>map.bounds.xy)
            && min(y0,y1)<f32(map.bounds.w)*.0625+.004 && max(y0,y1)>f32(map.bounds.z)*.0625-.004 {
            return true;
        }
    }
    return false;
}

// The block is aligned with the world grid. An optical ray can skip it
// while wet only if every column contains its entire height interval.
fn flow_block_class(block:vec2i,y0:f32,y1:f32) -> u32 {
    var classification=0u;
    for(var i=0u;i<FLOW_LIMIT;i+=1u) {
        let map=lattice_view.flowing_water[i];
        if map.address.x==0u {break;}
        let local=block-map.bounds.xy;
        if all(local>=vec2i(0)) && all(local<vec2i(map.address.xy)) {
            let q=vec2u(local)>>vec2u(3u);
            let entry=map.address.w+3u*(q.x+q.y*(map.address.x>>3u));
            let broad=flowing_columns[entry];
            if broad==0u {continue;}
            let span=vec2f(decoded_flow_span(broad,map.bounds.z))*.0625;
            if min(y0,y1)>=span.y+.002 || max(y0,y1)<span.x-.002 {continue;}
            classification=1u;
            if (flowing_columns[entry+2u]&127u)==64u {
                let full=vec2f(decoded_flow_span(flowing_columns[entry+1u],map.bounds.z))*.0625;
                if min(y0,y1)>full.x+.002 && max(y0,y1)<full.y-.002 {return 2u;}
            }
        }
    }
    return classification;
}

fn flow_face(axis:u32,d:f32) -> u32 {
    if axis==0u {return select(2u,1u,d>0.);}
    if axis==1u {return select(0u,5u,d>0.);}
    return select(4u,3u,d>0.);
}

fn trace_flow_map(map:FlowView,ray:vec3f,near:f32,far:f32) -> LatticeHit {
    let extent=vec2i(map.address.xy);
    if extent.x==0 {return lattice_miss(-1.);}
    let xy=vec2f(map.bounds.xy-lattice_view.eye_cell.xy)-lattice_view.eye_fraction.xy;
    let bottom=vec3f(xy.x,f32(map.bounds.z)-16.*lattice_view.eye.y,xy.y)*.0625;
    let top=bottom+vec3f(f32(extent.x),f32(map.bounds.w-map.bounds.z),f32(extent.y))*.0625;
    let parallel=abs(ray)<vec3f(1e-12);
    if any(select(vec3<bool>(false),parallel,bottom>vec3f(0.))) ||
       any(select(vec3<bool>(false),parallel,top<=vec3f(0.))) {return lattice_miss(-1.);}
    let inv=1./select(ray,vec3f(1.),parallel);
    let a=bottom*inv;
    let b=top*inv;
    let first=select(min(a,b),vec3f(-INF),parallel);
    let last=select(max(a,b),vec3f(INF),parallel);
    let axis=select(select(2u,1u,first.y>=first.z),0u,first.x>=max(first.y,first.z));
    var face=flow_face(axis,ray[axis]);
    var t=max(near,max(first.x,max(first.y,first.z)));
    let end=min(far,min(last.x,min(last.y,last.z)));
    if t>=end {return lattice_miss(-1.);}
    let horizontal=ray.xz;
    let step=select(vec2i(-1),vec2i(1),horizontal>=vec2f(0.));
    let positive=step>vec2i(0);
    let far_edge=select(vec2i(0),vec2i(1),positive);
    let speed=abs(horizontal);
    let safe=select(speed,vec2f(1.),parallel.xz);
    let start=fma(vec2f(t),horizontal*16.,-xy);
    var cell=clamp(vec2i(floor(start+vec2f(step)*.0002)),vec2i(0),extent-1);
    var checked_block=vec2i(-1);
    var block_cross=vec2f(INF);
    var block_may_intersect=false;
    for(var i=0;i<extent.x+extent.y+2;i+=1) {
        if any(cell<vec2i(0)) || any(cell>=extent) {break;}
        let block=cell>>vec2u(3u);
        let block_edge=(block+far_edge)<<vec2u(3u);
        if any(block!=checked_block) {
            checked_block=block;
            block_cross=select((vec2f(block_edge)+xy)*.0625*vec2f(step)/safe,vec2f(INF),parallel.xz);
            let roof=flowing_columns[map.address.w+3u*(u32(block.x)+u32(block.y)*(map.address.x>>3u))];
            let block_span=vec2f(decoded_flow_span(roof,map.bounds.z))*.0625;
            let y=fma(t,ray.y,lattice_view.eye.y);
            let upper=fma(min(end,min(block_cross.x,block_cross.y)),ray.y,lattice_view.eye.y);
            block_may_intersect=roof!=0u && min(y,upper)<block_span.y+.002 && max(y,upper)>=block_span.x-.002;
        }
        var cross=block_cross;
        var stop=min(end,min(block_cross.x,block_cross.y));
        var edge=block_edge;
        var low=block<<vec2u(3u);
        var high=low+7;
        if block_may_intersect {
            edge=cell+far_edge;
            cross=select((vec2f(edge)+xy)*.0625*vec2f(step)/safe,vec2f(INF),parallel.xz);
            stop=min(end,min(cross.x,cross.y));
            low=cell;
            high=cell;
            let word=flow_word(map,vec2u(cell));
            if word!=0u && stop>t {
                let span=vec2f(decoded_flow_span(word,map.bounds.z))*.0625;
                let y=fma(t,ray.y,lattice_view.eye.y);
                let hit=water_segment(span.x,span.y,7u,y,ray.y,t,stop,rolling_normal(i32(face)));
                if hit.material==7u {
                    let at=select(face,select(5u,0u,hit.normal.y>0.),abs(hit.normal.y)>.5);
                    return LatticeHit(hit.distance,at,7u,2u,span.y-span.x);
                }
            }
        }
        if stop>=end {break;}
        let crossed=cross<=vec2f(stop);
        let side=select(2u,0u,crossed.x);
        face=flow_face(side,ray[side]);
        let position=fma(vec2f(stop),horizontal*16.,-xy);
        cell=select(clamp(vec2i(floor(position)),low,high),edge+min(step,vec2i(0)),crossed);
        t=max(t,stop);
    }
    return lattice_miss(-1.);
}

fn trace_supported_flow(ray:vec3f,near:f32,far:f32) -> LatticeHit {
    var limit=far;
    var best=lattice_miss(-1.);
    for(var i=0u;i<FLOW_LIMIT;i+=1u) {
        let map=lattice_view.flowing_water[i];
        if map.address.x==0u {break;}
        let candidate=trace_flow_map(map,ray,near,limit);
        if candidate.t>=0. {
            best=candidate;
            limit=candidate.t;
        }
    }
    return best;
}
