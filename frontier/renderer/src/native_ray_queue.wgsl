// Paused rays are completed before the wet/edit pass and before any hit reads.
// One record per screen pixel bounds the storage even if all rays pause.
struct LatticeQueue {
    count:atomic<u32>,
    pending:array<LatticeContinuation>,
}
@group(0) @binding(57) var<storage,read_write> lattice_queue:LatticeQueue;
@group(0) @binding(58) var<storage,read_write> lattice_queue_dispatch:array<u32,3>;
fn lattice_queue_store(pixel:vec2u, limit:f32, hit:LatticeHit) {
    if hit.t==LATTICE_PENDING {
        lattice_continuation.pixel=pixel.y*view.size.x+pixel.x;
        lattice_continuation.far=limit;
        let slot=atomicAdd(&lattice_queue.count,1u);
        lattice_queue.pending[slot]=lattice_continuation;
    } else {
        lattice_store_primary(pixel,hit,limit);
    }
}

fn lattice_queue_start(pixel:vec2u,scale:f32)->f32 {
    if LATTICE_BEAMS && all(view.size.xy<=vec2u(LATTICE_BEAM_MAX_EXTENT)) {
        return max(NEAR,lattice_prefix(pixel))*scale;
    }
    return NEAR*scale;
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn lattice_queue_primary(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=view.size.xy) {return;}
    let ray=screen_ray(id.xy);
    let scale=length(ray);
    let limit=view.eye.w;
    let hit=lattice_trace(ray/scale,lattice_queue_start(id.xy,scale),limit,LATTICE_SPLIT);
    lattice_queue_store(id.xy,limit,hit);
}

@compute @workgroup_size(LATTICE_DETAIL_TILE_X,LATTICE_GROUP_THREADS/LATTICE_DETAIL_TILE_X)
fn lattice_queue_local_primary(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=view.size.xy) {return;}
    let ray=screen_ray(id.xy);
    let scale=length(ray);
    let start=lattice_queue_start(id.xy,scale);
    let direction=ray/scale;
    let limit=view.eye.w;
    let local_hit=local_trace(direction,start,limit);
    if local_hit.t>=0. {
        lattice_store_primary(id.xy,local_hit,limit);
        return;
    }
    let hit=lattice_trace(direction,max(start,local_hit.water_depth-.004),limit,LATTICE_SPLIT);
    lattice_queue_store(id.xy,limit,hit);
}

@compute @workgroup_size(1)
fn lattice_queue_prepare_dispatch() {
    let count=atomicLoad(&lattice_queue.count);
    lattice_queue_dispatch[0]=(count+63u)/64u;
    lattice_queue_dispatch[1]=1u;
    lattice_queue_dispatch[2]=1u;
}

@compute @workgroup_size(64)
fn lattice_queue_resume(@builtin(global_invocation_id) id:vec3u) {
    if id.x>=atomicLoad(&lattice_queue.count) {return;}
    lattice_continuation=lattice_queue.pending[id.x];
    let index=lattice_continuation.pixel;
    let pixel=vec2u(index%view.size.x,index/view.size.x);
    let ray=screen_ray(pixel);
    let limit=lattice_continuation.far;
    let hit=lattice_trace(ray/length(ray),lattice_continuation.tile_start,limit,LATTICE_SPLIT);
    lattice_store_primary(pixel,hit,limit);
}
