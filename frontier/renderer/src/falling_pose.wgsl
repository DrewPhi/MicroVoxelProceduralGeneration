struct BodyPose {
    high: vec4f,
    low: vec4f,
    inverse_rotation: vec4f,
}
@group(0) @binding(3) var<storage,read> poses: array<BodyPose>;

fn grid_enabled(grid: Grid, mask: u32) -> bool {
    if poses[0].high.w == 0. { return true; }
    return (u32(poses[u32(grid.origin.x)].low.w) & mask) != 0u;
}

fn posed_grid(grid: Grid, eye_high: vec3f, eye_low: vec3f) -> Grid {
    if poses[0].high.w == 0. { return grid; }
    let model_pose = poses[u32(grid.origin.x)];
    var g=grid;
    g.origin=vec4f((model_pose.high.xyz-eye_high)+(model_pose.low.xyz-eye_low),grid.origin.w);
    g.inverse_rotation=model_pose.inverse_rotation;
    return g;
}
