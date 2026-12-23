// Matching fixed-point sampler in ocean.rs. The unwrapped phase is only
// used modulo 65536, including across negative world coordinates.
fn ocean_mix(a:vec4i,b:vec4i,t:i32)->vec4i {
    return a+(((b-a)*t)>>vec4u(14u));
}
fn ocean_band(cell:vec2i,band:u32)->vec4i {
    let p=cell.x*lattice_view.ocean_dx[band]+cell.y*lattice_view.ocean_dz[band]+lattice_view.ocean_phase[band];
    let s=((p&vec4i(65535))>>vec4u(4u))-vec4i(2048);
    return (s*(vec4i(2048)-abs(s)))>>vec4u(8u);
}
fn ocean_amplitude(world:vec2i)->vec4i {
    let grid=lattice_view.ocean_grid;
    let uv=clamp(world-grid.xy,vec2i(0),vec2i(245759));
    let j=(uv.x>>14u)+16*(uv.y>>14u);
    let u=uv.x&16383;
    let a=ocean_mix(lattice_view.ocean_amp[j],lattice_view.ocean_amp[j+1],u);
    let b=ocean_mix(lattice_view.ocean_amp[j+16],lattice_view.ocean_amp[j+17],u);
    return ocean_mix(a,b,uv.y&16383);
}
fn ocean_sum(world:vec2i,amp:vec4i)->i32 {
    let h=amp*(ocean_band(world,0u)+(ocean_band(world,1u)>>vec4u(2u)));
    return h.x+h.y+h.z+h.w;
}
fn ocean_fixed(world:vec2i)->i32 {
    return ocean_sum(world,ocean_amplitude(world));
}
