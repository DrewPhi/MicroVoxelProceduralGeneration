// Startup optical choices allow the backend to specialize the native color
// pass. Other water paths can still obtain their settings from the view.
override WATER_FIXED_FLAGS:i32 = -1;
fn physical_water_surface()->bool {
    if WATER_FIXED_FLAGS>=0 {return (WATER_FIXED_FLAGS&8)!=0;}
    return (native_view.source.w&256u)!=0u;
}
fn wave_packets_enabled()->bool {
    if WATER_FIXED_FLAGS>=0 {return (WATER_FIXED_FLAGS&4)!=0;}
    return native_view.water_wind.w>.5;
}

// Canonical near columns are the common source for the water bed on either
// side of NAADF's resident box. Positions are relative to the camera.
struct NativeView {
    grid: vec4f,
    owner_min: vec4f,
    owner_max: vec4f,
    sun: vec4f,
    sky: vec4f, // overcast, low part of eye Y, native-local eye X/Z
    voxel: vec4f, // edge, reciprocal edge, relative eye Y, tan(half vertical FOV)
    water: vec4f, // world phase of camera X/Z, elapsed seconds, reciprocal image height
    source: vec4u,
    horizon_grid: vec4f,
    world_eye: vec4f,
    palette: array<vec4f, 11>,
    tints: vec4f, // sunlight, shadow chroma, active local light count
    torches: array<vec4f,8>,
    local_light_gain: vec4f,
    water_wind: vec4f, // horizontal direction, wind strength, wave packet selection
}
@group(ROLLING_WATER_GROUP) @binding(9) var<uniform> native_view: NativeView;
@group(ROLLING_WATER_GROUP) @binding(11) var native_columns: texture_2d<i32>;
@group(ROLLING_WATER_GROUP) @binding(23) var terrain_horizon: texture_2d<f32>;
@group(ROLLING_WATER_GROUP) @binding(24) var terrain_horizon_sampler: sampler;

// Camera-relative lights use the same metre scale for both terrain owners.
fn torch_irradiance(position:vec3f,normal:vec3f)->vec3f {
    var energy=0.;
    for(var i=0u;i<u32(native_view.tints.z);i+=1u) {
        let source=native_view.torches[i];
        let delta=source.xyz-position;
        let d2=dot(delta,delta);
        let window=max(0.,1.-d2/(source.w*source.w));
        let incidence=max(0.,dot(normal,delta)*inverseSqrt(max(.0001,d2)));
        energy+=(.08+incidence)*window*window*2.5/(.35+d2);
    }
    return energy*vec3f(1.,.443,.143)*native_view.local_light_gain.rgb;
}

fn torch_emission(position:vec3f,material:u32)->vec3f {
    if material==6u {
        for(var i=0u;i<u32(native_view.tints.z);i+=1u) {
            let delta=abs(native_view.torches[i].xyz-position);
            if max(delta.x,max(delta.y,delta.z))<=native_view.voxel.x*.506 {
                return vec3f(2.4,1.19,.28)*native_view.local_light_gain.rgb;
            }
        }
    }
    return vec3f(0.);
}

// Direct sun visibility and diffuse sky openness in both terrain owners.
fn terrain_irradiance(world:vec3f)->vec2f {
    let grid=native_view.horizon_grid;
    if grid.w<=0. || native_view.source.z==0u {return vec2f(1.);}
    let uv=(world.xz-grid.xy)*(grid.z/grid.w);
    let h=textureSampleLevel(terrain_horizon,terrain_horizon_sampler,uv,0.);
    return terrain_horizon_light(native_view.sun.xyz,world.y,h);
}

fn rolling_voxel_resolution(relative:vec3f, ray:vec3f, normal:vec3f)->f32 {
    let incidence = max(.015,-dot(ray,normal));
    let footprint = 2.*length(relative)*native_view.voxel.w*native_view.water.w/incidence;
    return smoothstep(.65,2.4,native_view.voxel.x/max(.0001,footprint));
}

// Exact depth still selects the first axis-aligned voxel face. The normal
// below estimates the terrain slope only when that face pattern is subpixel.
fn rolling_surface_filter(relative:vec3f, face:vec3f, ray:vec3f)->vec4f {
    let unchanged = vec4f(face,0.);
    if (native_view.source.w & 2u)==0u {return unchanged;}
    let grid = native_view.sky.zw + relative.xz*native_view.voxel.y;
    let cell = vec2i(floor(grid-face.xz*.012));
    let stride = clamp(i32(round(.72*native_view.voxel.y)),2,20);
    let side = i32(native_view.grid.w);
    if any(cell<vec2i(stride)) || any(cell>=vec2i(side-stride)) {return unchanged;}
    let center = textureLoad(native_columns,cell,0);
    let y = relative.y + native_view.voxel.z + native_view.sky.y;
    let top = f32(center.x)*native_view.voxel.x;
    if center.w!=0 || center.z!=center.x || y>top+native_view.voxel.x*.04 ||
        y<top-max(.52,native_view.voxel.x) {return unchanged;}
    let x0 = textureLoad(native_columns,cell-vec2i(stride,0),0);
    let x1 = textureLoad(native_columns,cell+vec2i(stride,0),0);
    let z0 = textureLoad(native_columns,cell-vec2i(0,stride),0);
    let z1 = textureLoad(native_columns,cell+vec2i(0,stride),0);
    if any(vec4i(x0.w,x1.w,z0.w,z1.w)!=vec4i(0)) {return unchanged;}
    let slope = vec2f(f32(x0.x-x1.x),f32(z0.x-z1.x))/(2.*f32(stride));
    let normal = normalize(vec3f(slope.x,1.,slope.y));
    let resolve = rolling_voxel_resolution(relative,ray,normal);
    let edge = min(cell.x,min(cell.y,min(side-1-cell.x,side-1-cell.y)));
    let blend = (1.-resolve)*smoothstep(f32(stride),f32(stride)*1.5,f32(edge));
    return vec4f(normal,blend);
}

fn rolling_light_visible(normal:vec3f,visibility:f32)->vec3f {
    return rolling_light_irradiance(normal,visibility,1.);
}

fn rolling_light_irradiance(normal:vec3f,visibility:f32,openness:f32)->vec3f {
    let sky=.5+.5*normal.y;
    let cosine=max(dot(normal,native_view.sun.xyz),0.);
    if native_view.sun.w>.5 {
        let ambient=mix(vec3f(.12,.145,.075),vec3f(.25,.33,.43),sky)*(1.+native_view.sky.x*.3);
        let direct=cosine*(1.-.72*native_view.sky.x)*visibility;
        let sunlight=light_chroma(outdoor_sun_color(native_view.sun.y),native_view.tints.x);
        return shaded_ambient_tint(ambient,direct,native_view.tints.y)*openness+sunlight*direct;
    }
    return mix(vec3f(.12,.105,.085),vec3f(.28,.33,.40),sky)+vec3f(.78,.70,.58)*cosine*visibility;
}

fn rolling_water_footprint(ray:vec3f,face:vec3f,distance:f32)->f32 {
    return 2.*distance*native_view.voxel.w*native_view.water.w/max(.035,abs(dot(ray,face)));
}

// A pair of finite wave trains travelling in opposite directions. Wind changes their
// relative energy without rotating their coordinates underneath a stationary observer.
fn wind_train(position:vec2f,k:vec2f,clock:f32,group:f32,wind:vec2f)->vec2f {
    let axis=normalize(k);
    let alignment=dot(wind,axis);
    let crest=dot(position,k)*.049087385;
    let a=sin(crest-clock+group);
    let b=sin(crest+clock-group*.69+1.9);
    return axis*((.48+.42*alignment)*a+(.48-.42*alignment)*b)*(.42+.58*alignment*alignment);
}

fn rolling_wind_slope(position:vec2f,clock:f32,footprint:f32)->vec2f {
    let broad=1.-smoothstep(1.8,6.,footprint);
    if broad<=0. {return vec2f(0.);}
    let wind=native_view.water_wind.xy;
    let energy=native_view.water_wind.z;
    let phase=position*.049087385;
    let group=sin(dot(phase,vec2f(3.,5.))-.22*clock)+.54*sin(dot(phase,vec2f(-7.,4.))+.17*clock);
    let envelope=.75+.20*group;
    var slope=wind_train(position,vec2f(15.,8.),clock*1.8,group*.26,wind)*broad*(.012+.082*energy);
    let medium=1.-smoothstep(.55,2.2,footprint);
    if medium>0. {
        let x=wind_train(position,vec2f(50.,-29.),clock*3.7,group*.96,wind);
        let y=wind_train(position,vec2f(22.,62.),clock*4.1,-group,wind);
        slope+=(x*envelope+y*(1.45-envelope))*medium*(.015+.069*energy);
        let fine=1.-smoothstep(.18,.76,footprint);
        if fine>0. {
            slope+=wind_train(position,vec2f(132.,78.),clock*6.1,2.21*group,wind)*fine*(.009+.029*energy);
        }
    }
    return slope;
}

fn rolling_water_normal(relative:vec3f,face:vec3f,ray:vec3f,distance:f32)->vec3f {
    if physical_water_surface() {return face;}
    let footprint=rolling_water_footprint(ray,face,distance);
    let phase=relative.xz+native_view.water.xy;
    var ripple:vec3f;
    if wave_packets_enabled() {
        let slope=rolling_wind_slope(phase,native_view.water.z,footprint);
        ripple=normalize(face+vec3f(slope.x,0.,slope.y)*abs(face.y));
    } else {
        ripple=water_resolved_ripple(phase,face,native_view.water.z,footprint);
    }
    return select(face,ripple,dot(ray,ripple)<-.002);
}

fn rolling_bed_transmission(ray:vec3f,normal:vec3f,bed:vec3f,depth:f32,relative:vec3f,distance:f32)->vec3f {
    let transmitted=refract(ray,normal,1./1.333);
    let path=depth/max(.05,-transmitted.y);
    let phase=relative.xz+native_view.water.xy+transmitted.xz*path;
    let cell_pitch=native_view.voxel.x;
    let bed_center=(floor(phase/cell_pitch)+.5)*cell_pitch;
    let footprint=rolling_water_footprint(ray,vec3f(0.,1.,0.),distance+path);
    var variation=1.;
    if !physical_water_surface() {variation=water_bed_pattern(bed_center,native_view.water.z,footprint,path);}
    let color=bed*rolling_light_visible(vec3f(0.,1.,0.),.48)*variation;
    return water_medium(color,path);
}

fn rolling_column_optics(relative:vec3f,face:vec3f,ray:vec3f,distance:f32)->WaterOptics {
    let surface=select(face,vec3f(0.,1.,0.),(native_view.source.w&8u)!=0u);
    let normal=rolling_water_normal(relative,surface,ray,distance);
    // Sample on the water side of a voxel riser.
    let cell=vec2i(floor(native_view.sky.zw+relative.xz*native_view.voxel.y-face.xz*.005));
    if any(cell<vec2i(0)) || any(cell>=vec2i(i32(native_view.grid.w))) {
        return WaterOptics(normal,water_deep(),1.);
    }
    let column=textureLoad(native_columns,cell,0);
    let ground=f32(column.x)*native_view.voxel.x;
    let depth=(native_view.voxel.z-ground)+native_view.sky.y+relative.y;
    let bed=native_view.palette[water_bed_material(u32(column.y&255))].rgb;
    return WaterOptics(normal,rolling_bed_transmission(ray,normal,bed,max(0.,depth),relative,distance),1.);
}
