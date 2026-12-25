
// Keep the normal survey and the standalone volume renderer independent
// of the simulation textures. Static branches disappear at compilation.
const WORLD_WEATHER=false;
fn weatherSample(p:vec3f)->vec3f {return vec3f(0.);}
fn weatherShadow(p:vec3f,dir:vec3f,sky:f32)->f32 {return sky;}
