//! One sustained velocity request through an inlet. The wet and dry
//! banks are the same native cell steps as the biped crossing test.
use super::*;
use frontier_world::VoxelGrid;

const HALF: i64 = 104;
const SURFACE: i64 = 16; // viewing offset, in cells
fn floor(x: i64) -> i64 {
    -((HALF - x.max(-1 - x)).max(0) / 4)
}
struct Channel;
impl Terrain for Channel {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < floor(c.x) {
            Material::Sand
        } else if c.y < 0 {
            Material::Water
        } else {
            Material::Air
        }
    }
}

pub(super) fn capture(rig: &Rig) -> Value {
    let edge = HALF as f64 * Channel.grid().size_m();
    let origin = V::new(-edge - 0.65, rig.clearance + 0.001, 0.);
    let mut actor = swim::Paddler::new(rig.clone(), origin).unwrap();
    let drive = Drive {
        velocity: V::X * 0.55,
        ..Drive::default()
    };
    let mut samples = Vec::new();
    let mut floating = false;
    let mut dry_steps = 0;
    for _ in 0..1500 {
        for _ in 0..8 {
            actor.step(&Channel, drive);
        }
        let a = actor.animal();
        let grounded = a.feet().iter().any(|foot| foot.load > 0.);
        let cue = if actor.swimming() && !grounded {
            floating = true;
            "Treading water"
        } else if actor.swimming() && floating {
            "Finding footing"
        } else if actor.displaced_mass() > 0. {
            if floating {
                "Climbing out"
            } else {
                "Wading in"
            }
        } else if floating && grounded && a.body().at.x > edge + 0.60 {
            dry_steps += 1;
            "Across"
        } else {
            "Walking"
        };
        let mut poses = a.poses();
        // The shared inlet shader displays its water surface at cell 16.
        // Keep physics in the same world coordinates as the regression.
        for pose in &mut poses {
            pose.at.y += SURFACE as f64 * rig.pitch;
        }
        samples.push(Sample {
            poses,
            loads: a.feet().iter().map(|f| f.load).collect(),
            speed: a.velocity().length(),
            cue,
        });
        if dry_steps >= 24 {
            break;
        }
    }
    println!(
        "Biped crossing, {} strokes, emerged {}",
        actor.strokes(),
        dry_steps > 0
    );
    let mut study = sequence(
        rig,
        "Across the channel",
        (0.24, 0.42, 72.),
        [1., 1., 0.],
        samples,
        vec![],
    );
    study["water"] = json!(SURFACE);
    // The deep lane needs clearer water to see the kicks and landings.
    study["attenuation"] = json!(0.26);
    study["aerial"] = json!(true);
    study["ground"] = json!((-256..256)
        .map(|x| [floor(x) + SURFACE, 0])
        .collect::<Vec<_>>());
    study["x0"] = json!(-256);
    study
}
