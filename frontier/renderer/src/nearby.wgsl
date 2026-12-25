
// Build a sliding volume 32 m high. A clear bit proves an
// empty native base cell. A set bit needs a proof of occupancy or
// the full classifier. Edits can remove rock and unsupported growth.
// Placements have an independent ray walk.
fn nearbyColumn(p:vec3i,index:i32,slot:i32)->vec2i {
    if !canopyInCell(p,index,slot) {return vec2i(0);}
    let site=standAt(p.xz);
    let c=standCell(site,p.y>>8u);
    let k=standIndex(site);
    let word=stampAt(c,k,index,slot);
    let code=word&127u;
    if code==0u {return vec2i(0);}
    let fromBelow=i32((word>>7u)&1u);
    let cell=c-vec3i(0,fromBelow,0);
    let record=instanceAt(cell,k,site,code,word);
    let h=record.orientation;
    let offset=p.xz-cell.xz*256-record.root;
    let rot=select(offset,offset.yx,(h&65536u)!=0u);
    let xz=rot*select(vec2i(1),vec2i(-1),(vec2u(h)&vec2u(131072u,262144u))!=vec2u(0u))+56;
    if any(vec2u(xz)>=vec2u(112)) {return vec2i(0);}
    let start=atlasColumns();
    let i=start+u32(xz.x+112*(xz.y+112*record.kind));
    return vec2i(i32(plants[i]),rootLift(code)-fromBelow*256);
}

var<workgroup> closeCells:array<u32,2048>;
var<workgroup> closeBlocks:array<u32,128>;

@compute @workgroup_size(16,16)
fn surveyNearby(@builtin(workgroup_id) group:vec3u,@builtin(local_invocation_index) lane:u32) {
    if !NEAR_VOLUME || !WALK_MASK {return;}
    let first=patchFirst();
    let low=first.xz+vec2i(group.xy)*16;
    let old=patchPrevious();
    // Both origins and all 16×16 groups are aligned to the same grid.
    if old.w==patchSide() && all(vec2u(low-old.xz)<vec2u(u32(patchSide()))) {return;}
    var packed=0u;
    for(var layer=0u;layer<2u;layer++) {
        let slab=geometry[floorAddress(low)]+i32(layer);
        let block=vec3i(low.x,slab*256,low.y);
        let p=block+vec3i(i32(lane&15u),0,i32(lane>>4u));
        var height=256;
        var column=vec2i(0);
        if slab>= -6 && slab<128 {
            let index=index3(p>>vec3u(10));
            let slot=tileSlot(index);
            let span=u32(geometry[patchAddress(p.xz)])>>(16u*layer);
            height=patchCeiling(span);
            if height<256 {column=nearbyColumn(p,index,slot);}
        }
        if column.x!=0 {
            // Consecutive nonempty atlas entries have exactly seven
            // words. This index counts columns backwards from the end.
            let index=(atlasColumns()-u32(column.x))/7u;
            let record=index|(u32(column.y+256*i32(layer))<<22u);
            if layer==1u && packed!=0u && (packed&0xffcfffffu)!=record {
                // Different plants at the same XZ, for example in a cave.
                // Preserve both masks. The ordinary classifier resolves
                // their identities only if a ray reaches the leaf.
                packed=3u<<20u;
            } else {
                packed|=record|(1u<<(20u+layer));
            }
        }
        for(var j=0;j<8;j++){
            let bits=columnBits(column,height,j);
            closeCells[u32(j)*256u+lane]=bits;
        }
        workgroupBarrier();
        if lane<128u {
            let x=(lane&3u)*4u;
            let z=lane&12u;
            let y=lane>>4u;
            let base=x+16u*z+256u*y;
            var bits=0u;
            for(var k=0u;k<4u;k++){
                let i=base+16u*k;
                bits|=closeCells[i]|closeCells[i+1u]|closeCells[i+2u]|closeCells[i+3u];
            }
            geometry[nearPlane(block+vec3i(vec3u(x,32u*y,z)),2u)]=i32(bits);
            closeBlocks[lane]=bits;
        }
        workgroupBarrier();
        if lane<8u {
            var bits=0u;
            for(var k=0u;k<16u;k++){bits|=closeBlocks[16u*lane+k];}
            geometry[nearPlane(block+vec3i(0,32*i32(lane),0),4u)]=i32(bits);
        }
        // Each layer reuses the same shared scratch arrays.
        workgroupBarrier();
    }
    let xz=low+vec2i(i32(lane&15u),i32(lane>>4u));
    geometry[nearColumn(vec3i(xz.x,0,xz.y))]=i32(packed);
}

// Reduce the 16 m slabs in physical address order. A 4 m group can
// straddle the moving edge. The union then includes both ends of the
// torus. It is safe to consult it up to the edge on either side.
@compute @workgroup_size(8,8)
fn surveyNearbyBlocks(@builtin(global_invocation_id) id:vec3u) {
    if !NEAR_VOLUME || !WALK_MASK || !NEAR_BLOCKS ||
        any(id.xy>=vec2u(u32(patchSide()/64))) {return;}
    let p=vec3i(i32(id.x)*64,i32(id.z)*32,i32(id.y)*64);
    let i=nearPlane(p,4u);
    var bits=0;
    for(var k=0;k<4;k++) {
        let j=i+k*(patchSide()/16);
        bits|=geometry[j]|geometry[j+1]|geometry[j+2]|geometry[j+3];
    }
    geometry[nearBlock(p)]=bits;
}
