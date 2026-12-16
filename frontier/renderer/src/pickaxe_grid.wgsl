struct Grid {
    origin: vec4<f32>,
    inverse_rotation: vec4<f32>,
    minimum: vec4<i32>,
    size_offset: vec4<u32>,
}

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

struct Hit {
    distance: f32,
    color: u32,
    normal: vec3<f32>,
    cell: vec3i,
}

fn intersect_grid(grid: Grid, origin: vec3<f32>, ray: vec3<f32>, limit: f32) -> Hit {
    let miss = Hit(limit, 0u, vec3(0.0), vec3i(0));
    let lo = vec3<f32>(grid.minimum.xyz) - 0.5;
    let extent = vec3<f32>(grid.size_offset.xyz);
    let local_origin = rotate(grid.inverse_rotation, origin - grid.origin.xyz) / grid.origin.w - lo;
    let local_ray = rotate(grid.inverse_rotation, ray) / grid.origin.w;
    let safe = select(local_ray, select(vec3(-1e-8), vec3(1e-8), local_ray >= vec3(0.0)), abs(local_ray) < vec3(1e-8));
    let near = min(-local_origin / safe, (extent - local_origin) / safe);
    let far = max(-local_origin / safe, (extent - local_origin) / safe);
    let begin = max(near.x, max(near.y, near.z));
    let end = min(limit, min(far.x, min(far.y, far.z)));
    if max(begin, 0.0) >= end {
        return miss;
    }

    let sign_step = select(vec3<i32>(-1), vec3<i32>(1), local_ray > vec3(0.0));
    let stride = abs(1.0 / safe);
    let size = vec3<i32>(grid.size_offset.xyz);
    var distance = max(0.0, begin);
    var cell = clamp(vec3<i32>(floor(local_origin + local_ray * (distance + min(1e-6, (end - distance) * 0.5)))), vec3(0), size - 1);
    let side = vec3<f32>(cell) + select(vec3(0.0), vec3(1.0), local_ray > vec3(0.0));
    var next = (side - local_origin) / safe;
    var axis = select(select(2u, 1u, near.y >= near.z), 0u, near.x >= max(near.y, near.z));
    let stride_y = grid.size_offset.x;
    let stride_z = stride_y * grid.size_offset.y;
    let limit_steps = grid.size_offset.x + grid.size_offset.y + grid.size_offset.z;
    for (var i = 0u; i < limit_steps; i++) {
        let address = grid.size_offset.w + u32(cell.x) + stride_y * u32(cell.y) + stride_z * u32(cell.z);
        // An interval certificate changes only the payload address. Cell
        // coordinates, hit normal and entry distance still use native units.
        let color = cells[select(address,grid.size_offset.w,grid.minimum.w==1)];
        if color != 0u {
            var normal = vec3(0.0);
            normal[axis] = -f32(sign_step[axis]);
            let q = grid.inverse_rotation;
            return Hit(distance, color, rotate(vec4(-q.xyz, q.w), normal), cell+grid.minimum.xyz);
        }
        axis = select(select(2u, 1u, next.y <= next.z), 0u, next.x <= min(next.y, next.z));
        distance = next[axis];
        if distance >= end {
            break;
        }
        cell[axis] += sign_step[axis];
        if any(cell < vec3(0)) || any(cell >= size) {
            break;
        }
        next[axis] += stride[axis];
    }
    return miss;
}
