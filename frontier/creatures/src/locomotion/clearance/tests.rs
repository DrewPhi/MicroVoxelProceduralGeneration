use super::*;
use crate::{humanoid, Cell, Material, VoxelGrid};

struct Floor;
impl Terrain for Floor {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn may_block(&self, lo: V, _hi: V) -> bool {
        lo.y <= 0.
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else {
            Material::Air
        }
    }
}

fn depth(part: &Part, a: Pose, other: &Part, b: Pose, pitch: f64) -> f64 {
    let mut d = pitch * pitch;
    for block in &part.cells {
        let p = b.orientation.inverse() * (a.point(block.center) - b.at);
        for target in &other.cells {
            d = d.min(p.distance_squared(target.center));
        }
    }
    1. - d.sqrt() / pitch
}

#[test]
fn walking_turns_keep_arms_outside_coat_and_limit_leg_crossings() {
    let r = humanoid::rig(68);
    let parts = r.parts().collect::<Vec<_>>();
    let bounds = parts
        .iter()
        .map(|p| Bounds::new(p, r.pitch))
        .collect::<Vec<_>>();
    let legs = 1 + 3 * r.limbs.len();
    let mut arm = vec![];
    for chain in &r.chains {
        for i in 0..chain.links.len() {
            arm.push(chain.motion == ChainMotion::ArmSwing && i > 0);
        }
    }
    let mut counts = [0; 4];
    for turn in [0., 1.58, 2.9] {
        let mut a = Animal::new(r.clone(), V::Y * r.clearance).unwrap();
        let mut clips = [0; 4];
        for tick in 0..960 {
            let heading = if turn == 0. {
                -0.94 * (tick as f64 * 0.049 / 8.).sin()
            } else if tick < 160 {
                0.
            } else {
                turn
            };
            let gaze = Q::from_rotation_y(heading) * V::X;
            a.step(
                &Floor,
                Drive {
                    heading,
                    gaze,
                    velocity: gaze * 0.736,
                    ..Default::default()
                },
            );
            if tick % 8 != 0 {
                continue;
            }
            let poses = a.poses();
            let world = bounds
                .iter()
                .zip(&poses)
                .map(|(b, p)| b.world(*p))
                .collect::<Vec<_>>();
            let mut seen = [false; 4];
            for k in 1..parts.len() {
                for j in 0..k.min(legs) {
                    let category = if k < legs {
                        if j == 0 || (j - 1) / 3 == (k - 1) / 3 {
                            continue;
                        }
                        if k % 3 == 0 && j % 3 == 0 {
                            1
                        } else {
                            0
                        }
                    } else if arm[k - legs] {
                        if j == 0 {
                            2
                        } else {
                            3
                        }
                    } else {
                        continue;
                    };
                    if world[j].intersects(world[k]) {
                        seen[category] |=
                            depth(parts[j], poses[j], parts[k], poses[k], r.pitch) > 0.25;
                    }
                }
            }
            for k in 0..4 {
                clips[k] += usize::from(seen[k]);
                counts[k] += usize::from(seen[k]);
            }
        }
        println!("Humanoid turn {turn} contacts {clips:?}");
    }
    // Count 30 Hz frames with >1/4 cell penetration. A loaded stance
    // takes priority over cosmetic clearance during abrupt turnarounds.
    let [leg, boot, coat, hand] = counts;
    assert!(
        leg < 36 && boot < 36 && coat < 10 && hand < 10,
        "{counts:?}"
    );
}

fn little_rig() -> Rig {
    let s = VoxelGrid::DEFAULT.size_m();
    let joint = Part {
        name: "joint".into(),
        density: 750.,
        cells: vec![Block {
            center: V::ZERO,
            rgb: 0x838383,
        }],
    };
    let leg = Limb {
        socket: V::ZERO,
        reach: [4. * s; 2],
        flexion: [0., 2.8],
        pole: V::X,
        rest: -V::Y * (6. * s),
        group: 0,
        force_limit: 100.,
        pieces: [joint.clone(), joint.clone(), joint.clone()],
    };
    Rig {
        pitch: s,
        trunk: joint,
        limbs: vec![leg],
        chains: Vec::new(),
        clearance: 6.5 * s,
        stride: 2. * s,
        lift: 1.5 * s,
        swing_seconds: 0.24,
    }
}

#[test]
fn edited_voxel_redirects_the_knee_then_releases_it() {
    struct Edited;
    impl Terrain for Edited {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c == (Cell { x: 3, y: 3, z: -1 }) {
                Material::Stone
            } else {
                Floor.material(c)
            }
        }
    }
    let rig = little_rig();
    let s = rig.pitch;
    let at = V::new(0.5, 6.5, 0.05) * s;
    let mut control = Animal::new(rig.clone(), at).unwrap();
    let mut a = Animal::new(rig, at).unwrap();
    let initial = a.poses();
    assert!(overlap(&Edited, initial[2].at, s * 0.5).unwrap().depth > 0.44 * s);
    for _ in 0..8 {
        a.step(&Edited, Drive::default());
        control.step(&Floor, Drive::default());
    }
    let bent = a.poses();
    assert!(overlap(&Edited, bent[2].at, s * 0.5).is_none_or(|h| h.depth < 0.001 * s));
    for i in [1, 3] {
        assert!(control.poses()[i].at.distance(bent[i].at) < 1e-9);
        assert!((bent[i].at.distance(bent[2].at) - s * 4.).abs() < 1e-9);
    }
    for _ in 0..12 {
        a.step(&Floor, Drive::default());
        control.step(&Floor, Drive::default());
    }
    assert!(a.poses()[2].at.distance(control.poses()[2].at) < 1e-9);
    assert!(a.feet[0].inherited.is_none());
}

#[test]
fn converging_knees_clear_each_other_without_shifting_stance() {
    use crate::checkpoint::Motion;
    let mut rig = little_rig();
    let s = rig.pitch;
    let leg = rig.limbs[0].clone();
    rig.limbs = [-1., 1.]
        .map(|side| {
            let d = V::Z * (0.75 * side * s);
            Limb {
                socket: d,
                rest: leg.rest + d,
                pole: V::new(1., 0., -0.2 * side),
                ..leg.clone()
            }
        })
        .to_vec();
    let start = V::Y * rig.clearance;
    let mut a = Animal::new(rig.clone(), start).unwrap();
    let initial = a.poses();
    assert!(initial[2].at.distance(initial[5].at) < 0.5 * s);
    for _ in 0..8 {
        a.step(&Floor, Drive::default());
    }
    let poses = a.poses();
    assert!(poses[2].at.distance(poses[5].at) > 0.86 * s);
    for i in [3, 6] {
        assert!(poses[i].at.distance(initial[i].at) < 0.001 * s);
    }
    let mut bytes = Vec::new();
    a.write_motion(&mut bytes);
    let mut restored = Animal::new(rig, start).unwrap();
    restored.read_motion(&mut bytes.as_slice()).unwrap();
    for _ in 0..24 {
        a.step(&Floor, Drive::default());
        restored.step(&Floor, Drive::default());
    }
    bytes.clear();
    a.write_motion(&mut bytes);
    let mut snapshot = Vec::new();
    restored.write_motion(&mut snapshot);
    assert_eq!(bytes, snapshot);
}

#[test]
fn passive_chain_separates_without_lengthening_links() {
    let mut rig = little_rig();
    let s = rig.pitch;
    rig.chains = [-1., 1.]
        .map(|side| Chain {
            socket: V::Z * (0.25 * side * s),
            links: vec![(rig.trunk.clone(), V::X * (3. * s))],
            stiffness: 50.,
            motion: ChainMotion::Follow,
        })
        .to_vec();
    let mut a = Animal::new(rig, V::Y * (6.5 * s)).unwrap();
    for _ in 0..48 {
        a.step(&Floor, Drive::default());
        for (c, l) in a.rig.chains.iter().zip(&a.links) {
            assert!((a.body.point(c.socket).distance(l.pose.at) - 3. * s).abs() < 1e-9);
        }
        assert!(a.links[0].pose.at.distance(a.links[1].pose.at) > 0.86 * s);
    }
}

#[test]
fn grazing_a_wall_pivots_the_chain_at_the_socket() {
    struct Wall;
    impl Terrain for Wall {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.x >= 3 && c.z < 0 {
                Material::Stone
            } else {
                Floor.material(c)
            }
        }
    }
    let mut rig = little_rig();
    let s = rig.pitch;
    rig.chains.push(Chain {
        socket: V::ZERO,
        links: vec![(rig.trunk.clone(), V::X * (3. * s))],
        stiffness: 50.,
        motion: ChainMotion::Follow,
    });
    let mut a = Animal::new(rig, V::new(0.5, 6.5, 0.20) * s).unwrap();
    assert!(overlap(&Wall, a.links[0].pose.at, s * 0.5).is_some());
    for _ in 0..48 {
        a.step(&Wall, Drive::default());
        let tip = a.links[0].pose.at;
        assert!((a.body.at.distance(tip) - 3. * s).abs() < 1e-9);
        assert!(overlap(&Wall, tip, s * 0.5).is_none_or(|hit| hit.depth < s * 1e-6));
    }
}

#[test]
fn folded_chain_checks_links_before_its_immediate_parent() {
    let mut rig = little_rig();
    let s = rig.pitch;
    rig.chains.push(Chain {
        socket: V::ZERO,
        links: [V::X * 3., V::Y * 3., -V::Y * 3. + V::Z * 0.5]
            .map(|d| (rig.trunk.clone(), d * s))
            .to_vec(),
        stiffness: 50.,
        motion: ChainMotion::Follow,
    });
    let mut a = Animal::new(rig, V::Y * (6.5 * s)).unwrap();
    for _ in 0..24 {
        a.step(&Floor, Drive::default());
        let tip = a.links[2].pose.at;
        assert!(tip.distance(a.links[0].pose.at) > 0.86 * s);
        let length = a.rig.chains[0].links[2].1.length();
        assert!((tip.distance(a.links[1].pose.at) - length).abs() < 1e-9);
    }
}

#[test]
fn coincident_chain_tips_find_a_tangent() {
    let mut rig = little_rig();
    let s = rig.pitch;
    let tail = Chain {
        socket: V::ZERO,
        links: vec![(rig.trunk.clone(), V::Z * (3. * s))],
        stiffness: 50.,
        motion: ChainMotion::Follow,
    };
    rig.chains = vec![tail.clone(), tail];
    let mut a = Animal::new(rig, V::Y * (6.5 * s)).unwrap();
    for _ in 0..12 {
        a.step(&Floor, Drive::default());
    }
    assert!(a.links[0].pose.at.distance(a.links[1].pose.at) > 0.86 * s);
}

#[test]
fn compact_and_large_support_sets_keep_unloaded_limb_forces() {
    for n in [4, 10] {
        let mut rig = little_rig();
        rig.limbs = vec![rig.limbs[0].clone(); n + 2];
        let h = rig.clearance;
        let mut a = Animal::new(rig, V::Y * h).unwrap();
        for (i, foot) in a.feet.iter_mut().enumerate() {
            foot.grounded = i < n;
            foot.force = -V::Y * 0.25;
            foot.grip = 0.85;
        }
        a.distribute(V::Y * 10., V::ZERO, n as f64, h);
        for (i, foot) in a.feet.iter().enumerate() {
            let expected = if i < n { 10.5 / n as f64 } else { -0.25 };
            assert!(foot.force.distance(V::Y * expected) < 1e-9);
        }
    }
}
