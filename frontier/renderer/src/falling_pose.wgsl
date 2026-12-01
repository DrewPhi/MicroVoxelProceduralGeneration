struct BodyPose {
    high: vec4f,
    low: vec4f,
    inverse_rotation: vec4f,
}
@group(0) @binding(3) var<uniform> model_pose: BodyPose;

fn posed_grid(grid: Grid, eye_high: vec3f, eye_low: vec3f) -> Grid {
    if model_pose.high.w == 0. { return grid; }
    var g=grid;
    g.origin=vec4f((model_pose.high.xyz-eye_high)+(model_pose.low.xyz-eye_low),grid.origin.w);
    g.inverse_rotation=model_pose.inverse_rotation;
    return g;
}
