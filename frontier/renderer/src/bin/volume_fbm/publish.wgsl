// A complete, private next density grid and the live slot directory are
// published together before roof, expansion and lighting. COUNT is the
// number of 64 m controls. The shader sees no pending window.
@group(0) @binding(0) var<storage,read> packet:array<u32>;
@group(0) @binding(1) var<storage,read> previous:array<u32>;
@group(0) @binding(2) var<storage,read_write> grid:array<u32>;
@group(0) @binding(3) var<storage,read_write> cache:array<u32>;

fn strip(index:u32)->u32 {
    return (packet[packet[6]+index/2u]>>(16u*(index&1u)))&65535u;
}

@compute @workgroup_size(128)
fn publish(@builtin(global_invocation_id) id:vec3u) {
    let i=id.x;
    if i>=COUNT {
        // Climate and landscape do not have the density grid's layout.
        if i<arrayLength(&grid) {grid[i]=packet[packet[7]+i-COUNT];}
        return;
    }
    let x=i%225u;
    let z=(i/225u)%225u;
    let y=i/50625u;
    let sx=packet[2];
    let sz=packet[3];
    // Unsigned subtraction folds the low-side nonmembers out of range.
    let u=x-packet[4];
    let v=z-packet[5];
    var density=0u;
    if u<sx {
        density=strip((i/225u)*sx+u);
    } else if v<sz {
        density=strip((COUNT/225u)*sx+(y*sz+v)*225u+x);
    } else {
        let old=i+packet[0]+225u*packet[1];
        density=previous[old]&65535u;
    }
    let tag=(packet[9u+i/8u]>>(4u*(i&7u)))&15u;
    grid[i]=density|select(tag<<16u,0x80000000u,tag==8u);

    let table=packet[8];
    let group=table+1u+2u*(i/32u);
    let mask=packet[group];
    let bit=1u<<(i&31u);
    var slot=0xffffffffu;
    if (mask&bit)!=0u {
        let rank=countOneBits(mask&(bit-1u));
        slot=packet[table+packet[group+1u]+rank];
    }
    cache[i]=slot;
}
