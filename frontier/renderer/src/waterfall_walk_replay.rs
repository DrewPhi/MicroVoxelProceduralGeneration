//! Walking regressions through opposite banks of two seeded waterfalls.
//! Waypoints specify horizontal walking input. All heights and contacts come from the world.
use super::*;
use crate::play_water;
use frontier_world::{raycast, raycast_solid, FbmParams, FbmRecipe, FbmTerrain, Material};
use glam::DVec2;

struct Walk {
    seed: u64,
    goals: &'static [[f64; 2]],
    view: [f64; 3],
}

const WALKS: &[Walk] = &[
    Walk {
        seed: 40961,
        goals: &[
            [3925.031,8542.656], [3927.531,8540.156], [3929.531,8537.656],
            [3931.031,8535.156], [3931.531,8532.656], [3933.531,8530.656],
            [3936.031,8530.156], [3938.531,8528.656], [3941.031,8528.656], [3942.031,8528.656],
        ],
        view: [3934.05069,61.88125,8528.06192],
    },
    Walk {
        seed: 19,
        goals: &[
            [1865.594,3634.344], [1863.094,3636.844], [1860.594,3639.344],
            [1859.094,3641.844], [1859.094,3644.344], [1856.594,3646.344],
            [1856.094,3646.844], [1853.594,3649.344], [1855.094,3649.844],
            [1857.594,3649.844], [1859.094,3650.344], [1856.594,3651.344],
            [1854.094,3651.344], [1851.594,3651.344],
        ],
        view: [1859.29364,146.69375,3653.51234],
    },
];

#[test]
#[ignore = "two full production walks; FRONTIER_WATERFALL_WALK_DIR also captures GPU frames"]
fn walk_from_bank_under_the_falling_water() {
    let directory = std::env::var_os("FRONTIER_WATERFALL_WALK_DIR").map(std::path::PathBuf::from);
    let scale = (960,540);
    for walk in WALKS {
        let terrain = FbmTerrain::new(walk.seed,FbmParams { recipe:FbmRecipe::Eroded,..Default::default() })
            .unwrap().with_native_detail();
        let world = World::from_fbm_terrain(terrain).with_module_flora(true);
        let [x,z] = walk.goals[0];
        let mut eye = DVec3::new(x, world.ground_height_m(x,z)+walking::EYE_HEIGHT+0.125,z);
        let mut camera = Camera { exact: None, position:eye,yaw:0.,pitch:0.,roll:0.,far:6000.,fov_y:60. };
        let mut walker = walking::WalkingCamera::default();
        let out = directory.as_ref().map(|d|d.join(walk.seed.to_string()));
        let mut gpu = out.as_ref().map(|d| {
            std::fs::create_dir_all(d).unwrap();
            let settings=VisualSettings { native_detail:true,native_lattice:true,module_flora:true,vegetation:true,
                view_distance:6000.,naadf_enabled:true,msaa:1,..Default::default() };
            let instance=wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
            let mesh=mesh::Mesh { vertices:Vec::new(),indices:Vec::new(),origin:Cell::default(),exposed_native_faces:0 };
            let mut gpu=pollster::block_on(Gpu::new(&instance,None,None,&mesh,1,false,true)).unwrap();
            gpu.configure_visuals(&world,&settings);
            gpu.init_rolling(&world,camera).unwrap();
            gpu.settle_naadf(&world,camera).unwrap();
            gpu.settle_vegetation(&world,camera,scale.0,scale.1).unwrap();
            gpu
        });
        let mut waypoint=1;
        let mut held=0;
        let mut length=0.;
        let mut facing=DVec3::new(walk.goals[1][0]-x,-0.4,walk.goals[1][1]-z).normalize();
        for tick in 0..1800 {
            let delta = DVec2::from_array(walk.goals[waypoint])-DVec2::new(eye.x,eye.z);
            let speed=2.25_f64.min(delta.length()*18.);
            let axis=delta.normalize_or_zero();
            let velocity=if held>0 {DVec2::ZERO} else {axis*speed};
            let position=walker.physical_eye().map_or(eye,DVec3::from_array);
            let stage=play_water::surface(&world,position,position.y-walking::EYE_HEIGHT);
            walker.water_input(stage,false,play_water::surface_flow(&world,position,stage).velocity_mps);
            let previous=eye;
            eye=DVec3::from_array(walker.advance_presented(&world,eye.to_array(),velocity.to_array(),false,1./60.,true));
            length+=DVec2::new(eye.x-previous.x,eye.z-previous.z).length();
            assert_eq!(walker.wet_fraction(),0., "seed {} left the dry bank",walk.seed);
            let desired=if waypoint+2>=walk.goals.len() {(DVec3::from_array(walk.view)-eye).normalize()}
                else {DVec3::new(axis.x,-0.14,axis.y).normalize()};
            facing=facing.lerp(desired,0.07).normalize_or_zero();
            if tick%5==0 {
                camera.set_explicit_pose(Some(eye.to_array()),Some((eye+facing).to_array()));
                if let (Some(gpu), Some(d))=(&mut gpu,&out) {
                    gpu.observe_water_camera(&camera,&world,tick as f32/60.);
                    gpu.update_rolling(&world,camera).unwrap();
                    gpu.update_vegetation(&world,camera,scale.0,scale.1).unwrap();
                    gpu.naadf_raster_restored=gpu.vegetation_stats.naadf_retire_unresolved==0;
                    gpu.update_naadf(&world,camera);
                    let file=d.join(format!("{:04}.png",tick/5));
                    gpu.capture_frame(&world,&camera,&file,scale.0,scale.1,false).unwrap();
                }
            }
            if delta.length()<0.08 {
                if waypoint+1<walk.goals.len() {waypoint+=1;} else {held+=1;}
            }
            if held>=90 {break;}
        }
        assert!(held>=90,"seed {} blocked at waypoint {waypoint} of {}",walk.seed,walk.goals.len());
        let forward=(DVec3::from_array(walk.view)-eye).normalize().to_array();
        let curtain=raycast(&world,eye.to_array(),forward,9.).unwrap();
        let roof=raycast_solid(&world,eye.to_array(),[0.,1.,0.],3.).unwrap();
        assert_eq!(curtain.material,Material::Water);
        assert_eq!(roof.material,Material::Stone);
        eprintln!("seed {} walked {length:.2} m to {eye:.3?}; water {:.3} m, roof {:.3} m",walk.seed,curtain.distance,roof.distance);
    }
}
