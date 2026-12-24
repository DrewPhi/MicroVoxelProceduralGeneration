//! Weathering fronts in the folded volume. Return excavation depth only.
//! The same material may survive on a cool cliff and dissolve in a wet
//! valley. No feature centres, shapes or boundaries are placed by hand.
use super::{noise, ramp};

pub(super) struct Outcrop {
    pub seed: u32,
    pub rock: [f64; 3],
    pub heat: f64,
    pub wet: f64,
    pub shear: f64,
    pub side: f64,
}

impl Outcrop {
    // Widely spaced joints guide dissolution through the mass. The
    // weathering front eats back more slowly inside resistant blocks.
    // Where neighbouring hollows merge, isolated ribs and towers remain.
    pub fn dissolution(&self, elevation: f64, formation: super::caverns::Formation) -> f64 {
        let supply = ramp(-0.04, 0.26, self.heat)
            * ramp(0., 0.33, self.wet)
            * ramp(20., 155., elevation)
            * (1. - ramp(760., 1330., elevation));
        if supply <= 0. {
            return 0.;
        }
        let soluble = formation.soluble();
        let decay = supply * ramp(-0.23, 0.25, soluble + 0.13 * self.shear);
        if decay <= 0. {
            return 0.;
        }
        let [along, transverse] = formation.joints();
        let across = transverse * 1.16;
        // A single open joint makes a gorge. Water can gather in a
        // deeper sink where two joint sets intersect. The floor stays
        // uneven, so only the deepest basins reach the water table.
        let sink = 1. - ramp(0.04, 0.34, along.max(across));
        let floor = 12. + 9. * self.shear + 5. * self.side - 27. * sink;
        let thickness = (elevation - floor).clamp(0., 485.);
        // Mature karst retains smaller cores with steeper sides. In a
        // less soluble belt, widening tapers into low, conical flanks.
        let mature = ramp(0.14, 0.68, soluble + 0.22 * self.wet);
        let fracture = along.min(across) + 0.075 * self.side;
        let block = ramp(0.05 + 0.14 * mature, 0.45 - 0.08 * mature, fracture);
        decay * thickness * (1. - 0.95 * block)
    }

    // In seasonally dry, bedded rock, a strong cap keeps ledges intact.
    // Erosion accelerates into the weak unit below. A tilted second set
    // of joints cuts branching slots back through each scarp.
    pub fn badlands(&self, elevation: f64) -> f64 {
        let [u, y, v] = self.rock;
        let dry = ramp(0.075, 0.44, -self.wet + 0.23 * self.heat)
            * ramp(22., 125., elevation)
            * (1. - ramp(740., 1420., elevation));
        if dry <= 0. {
            return 0.;
        }
        let basin = noise(
            self.seed ^ 0x142d1,
            [u / 49., y / 43. + 0.13, v / 53. + 0.69],
        );
        let layered = ramp(-0.24, 0.27, basin + 0.24 * self.shear);
        let lens = noise(
            self.seed ^ 0xa0742,
            [
                u / 7. + 0.35 * self.side,
                y / 21. + 0.12,
                v / 10. + 0.6 * self.shear,
            ],
        );
        let branch = noise(
            self.seed ^ 0xdc39,
            [u / 3.4 + 0.63 * self.shear, y / 14. + 0.55, v / 8. + lens],
        );
        // Slabs dip into the valley on one side and out on the other.
        // The gently retreating dip slope leaves a steeper opposite wall.
        let joint = lens + 0.26 * self.shear;
        let crack = joint.abs();
        let skew = 0.32 * layered * self.shear;
        let weak = 1. - ramp(0.024, 0.39, crack + skew * joint);
        let ravine =
            (1. - ramp(0.015, 0.23, (branch + 0.45 * lens).abs())) * (1. - ramp(0., 0.75, crack));
        let throat = weak.max(ravine * 0.75);
        let floor = 10. + 14. * self.shear + 11. * self.side;
        let max_cut = (elevation - floor).max(0.);
        let scour = throat.powi(2) * (76. + layered * 224.);
        let lowered = elevation - scour;
        // One hard cap and a second, thinner bed which pinches out
        // laterally. The two contributions sum to one at the end of
        // each tilted bedding interval, keeping the relief continuous.
        let dip = 0.026 * u + 0.019 * v + 0.27 * basin + 0.045 * self.side + 0.021 * y;
        let phase = (lowered / 198. + dip).rem_euclid(1.);
        let split = 0.29 * ramp(-0.25, 0.48, basin - 0.41 * self.shear);
        let seam = phase + 0.09 * lens;
        let riser =
            split * ramp(0.29, 0.44, seam) + (1. - split) * ramp(0.64 + 0.14 * layered, 1., phase);
        let ledge = (phase - riser).max(0.) * 186.;
        let bed = scour + ledge * (0.31 + 0.69 * layered);
        let slot = self.slot_incision(elevation, basin, joint, branch + 0.45 * lens, phase);
        dry * (bed + slot).min(max_cut)
    }

    // Repeated flash floods can open deep slots in the thickest beds.
    // Use signed positions across existing fractures so feeders stop
    // at the parent channel instead of tracing a grid of crossing cuts.
    fn slot_incision(
        &self,
        elevation: f64,
        basin: f64,
        joint: f64,
        feeder: f64,
        phase: f64,
    ) -> f64 {
        let head = 1. - ramp(0.22, 0.84, joint.abs());
        let supply = head
            * ramp(0.16, 0.55, basin + 0.24 * self.shear)
            * ramp(-0.22, 0.18, self.heat)
            * (1. - ramp(0.49, 0.79, -self.wet))
            * ramp(150., 450., elevation)
            * (1. - ramp(910., 1360., elevation));
        if supply <= 0. {
            return 0.;
        }
        let [u, y, v] = self.rock;
        let cross = noise(
            self.seed ^ 0x79bc6,
            [
                u / 9.7 + 0.34 * feeder,
                y / 24. - 0.16,
                v / 4.4 - 0.53 * self.side,
            ],
        );
        // Undercut soft interbeds. The cap narrows the slot again at
        // both ends of the repeating bedding interval.
        let soft = ramp(0.07, 0.32, phase) * (1. - ramp(0.48, 0.86, phase));
        let width = 0.125 + 0.068 * soft;
        let groove = |distance: f64| 1. - ramp(0.022, width, distance);
        let trunk = groove(joint.abs());
        let left = groove(feeder.abs() + (-joint).max(0.));
        let right = groove((cross + 0.41 * joint).abs() + joint.max(0.));
        // A shorter gully can turn into the first tributary. Let each
        // one lose depth towards its head. At a junction only the
        // deepest bed survives, avoiding a sump where cuts overlap.
        let spur = groove((cross - 0.57 * feeder).abs() + (-feeder).max(0.) + (-joint).max(0.))
            * (1. - ramp(0.08, 0.48, feeder));
        supply
            * (224. * trunk)
                .max(172. * left)
                .max(146. * right)
                .max(106. * spur)
    }
}

// Two interacting dune trains. Windward sand transport stalls at crests
// and slumps down the lee side. Phase and lateral taper are volumetric
// so adjacent ridges can fork, terminate and turn through the same erg.
pub(super) fn drift(seed: u32, [x, y, z]: [f64; 3], side: f64, shear: f64) -> f64 {
    let (down, across) = if seed & 1 == 0 {
        (0.8 * x + 0.6 * z, 0.8 * z - 0.6 * x)
    } else {
        (-0.6 * x + 0.8 * z, -0.8 * x - 0.6 * z)
    };
    let fetch = noise(seed ^ 0x718c2, [down / 21., y / 25. + 0.42, across / 11.]);
    let fork = noise(
        seed ^ 0xb690a,
        [down / 12. + 0.25 * shear, y / 17. + 0.48, across / 6.4],
    );
    // When a sand body thins at its margins the two tips
    // advance farther downwind. A crosswind train grows in
    // the gaps and sometimes joins the migrating arms.
    let width = noise(
        seed ^ 0x7d5a9,
        [down / 24. + 0.44 * fetch, y / 36. + 0.24, across / 8.2],
    );
    let lobe = ramp(-0.59, 0.39, width + 0.38 * fork - 0.16 * side);
    let phase = down / 11.6 + 0.43 * fetch + 0.36 * lobe + 0.17 * side + 0.15 * shear + y / 145.;
    let slip = |v: f64| {
        let f = v.rem_euclid(1.);
        let slope = (f / 0.72).min((1. - f) / 0.28);
        slope * (0.69 + 0.31 * slope)
    };
    let main = slip(phase) * (0.43 + 0.43 * lobe + 0.14 * fetch);
    let turn = 0.73 * phase - 0.051 * across + 0.29 * fork + 0.19 * shear;
    let arm = slip(turn) * (0.34 + 0.52 * ramp(-0.45, 0.33, fork - 0.33 * width));
    let ripples = slip(1.69 * phase + 0.67 * turn + 0.24 * fork);
    main.max(arm) * 168. + ripples * 16. - 24.
}

// Collapse above a shallow magma lens. Roof strength varies through the
// rock, so adjacent vents may coalesce or leave a breached rim. Only
// excavate existing material. A shallow floor may flood at the datum.
pub(super) fn collapse(
    seed: u32,
    [x, y, z]: [f64; 3],
    lava: f64,
    shear: f64,
    side: f64,
    altitude: f64,
) -> f64 {
    let strength =
        ramp(0.58, 0.97, lava) * ramp(4., 84., altitude) * (1. - ramp(830., 1540., altitude));
    if strength <= 0. {
        return 0.;
    }
    let melt = noise(
        seed ^ 0x853ba,
        [
            x / 27. + 0.12 * shear,
            0.18 + y / 114.,
            z / 23. + 0.11 * side,
        ],
    );
    let pocket = melt + 0.045 * side + 0.039 * shear;
    let ring = ramp(0.28, 0.53, pocket);
    let breach = ramp(0.49, 0.62, pocket);
    let floor = -23. + 9. * shear + 11. * side + 0.21 * (altitude - 225.).max(0.);
    let subsidence = (altitude - floor).min(520.);
    strength
        * ((0.21 * ring + 0.79 * breach) * subsidence
            + 76.
                * ramp(-0.24, 0.06, pocket)
                * (1. - ring)
                * ramp(0., 0.32, 0.34 - pocket).min(ramp(0., 130., altitude)))
}

// Exposed strata share a strike over kilometres. Successive beds pinch
// out into offshore rocks. Under weaker wave attack, shallow sand bars
// trace a broken contour of the local shelf and enclose back lagoons.
pub(super) fn shoreline(
    seed: u32,
    [u, y, v]: [f64; 3],
    height: f64,
    side: f64,
    shear: f64,
    rock: f64,
) -> f64 {
    let bedding = noise(
        seed ^ 0x5738a,
        [
            u / 5.1 + 0.56 * shear,
            y / 21. + 0.17,
            v / 23. - 0.13 * side,
        ],
    );
    let joint = noise(
        seed ^ 0x61ed7,
        [
            u / 14. - 0.21 * side,
            y / 14. + 0.36,
            v / 4. + 0.24 * bedding,
        ],
    );
    let ridge = ramp(-0.22, 0.42, bedding + 0.16 * side);
    let cleft = 1. - ramp(0.015, 0.29, (joint - 0.19 * bedding).abs());
    let shoals = ridge * (41. + 12. * shear) - cleft * (18. + 12. * ridge) - 14.;
    let head = height + 14. + 8. * side - 6. * shear;
    let bank = (1. - ramp(1., 13., head.abs())) * ramp(-0.53, 0.03, joint + 0.31 * bedding);
    let strand = bank * (4.6 + 3.8 * bedding - height)
        - 4. * ramp(-9., 0., head) * (1. - ramp(8., 21., head))
        + 8. * bedding;
    rock * shoals + (1. - rock) * strand
}

// Carbonate accumulation on warm, clear shelves. The outer break
// receives more wave energy than the back reef. Gaps where freshwater
// enters, or the sea floor drops away, remain open to the ocean.
pub(super) fn shoal(seed: u32, [x, y, z]: [f64; 3], depth: f64, side: f64, shear: f64) -> f64 {
    let shoal = ramp(0., 8., depth) * (1. - ramp(32., 68., depth));
    if shoal <= 0. {
        return 0.;
    }
    let bed = noise(
        seed ^ 0xf694a,
        [x / 8.3 + shear * 0.32, y / 7. + 0.34, z / 7.4 + 0.5 * side],
    );
    let spur = noise(
        seed ^ 0x9b53c,
        [x / 2.6 + bed * 0.42, y / 6. + 0.17, z / 3.4 + 0.48 * shear],
    );
    let colony = ramp(-0.44, 0.21, bed + 0.38 * spur);
    let crest = ramp(10., 22., depth + 8. * side);
    let lagoon = 0.34 + 0.66 * crest;
    let crown = -1.8 + 5.4 * spur + 3.6 * side;
    shoal * lagoon * colony * (depth + crown).max(0.)
}

// Competing cirques retreat towards one another. Two coincident
// erosion fronts leave an arête, and three leave a pyramidal horn.
pub(super) fn cirques(
    seed: u32,
    [u, y, v]: [f64; 3],
    base: f64,
    ice: f64,
    joint: f64,
    bed: f64,
) -> f64 {
    let high = ramp(665., 1680., base);
    if high <= 0. {
        return 0.;
    }
    let hollow = noise(
        seed ^ 0xf1b8,
        [u / 16. + 0.11 * bed, y / 62. + 0.43, v / 25. + 0.15 * joint],
    );
    let cross = noise(
        seed ^ 0xbd113,
        [u / 26. + 0.21 * joint, y / 48. - 0.29, v / 11. + 0.12 * bed],
    );
    let region = noise(seed ^ 0x95a2d, [u / 76., y / 79. + 0.41, v / 58.]);
    let strength = high * (0.21 + 0.79 * ramp(-0.42, 0.35, region + 0.28 * ice));
    // Project two folded fields onto three directions 120° apart.
    // Their winning regions meet in Y junctions. The gap between the
    // largest two projections goes continuously to zero at each divide.
    // The other two projections have the form -a/2 ± b.
    let a = hollow + 0.09 * joint - 0.05 * bed;
    let b = 0.8660254037844386 * (cross - 0.12 * hollow + 0.06 * bed).abs();
    let upper = b - 0.5 * a;
    let lower = -b - 0.5 * a;
    let first = a.max(upper);
    let second = a.min(upper).max(lower);

    // Deeper accumulation narrows the headwall and flattens the
    // floor. Thin ice leaves a longer, less concave slope. The
    // broad regional signal makes the two sides retreat unequally.
    let lee = ramp(-0.46, 0.44, a + 0.29 * region);
    let retreat = ice * (0.42 + 0.58 * lee);
    let t = ((first - second) / (0.94 - 0.28 * retreat)).min(1.);
    let bowl = t * (1. + (0.36 + 0.64 * retreat) * (1. - t));
    // Cross joints lower saddles along each divide. Spare the
    // junction itself and let the scars die out under thick ice.
    let shoulder = ramp(0.02, 0.55, first);
    let notch = 1. - ramp(0.015, 0.29, (joint + 0.28 * bed - 0.15 * cross).abs());
    let col = notch * (1. - 0.80 * bowl);
    strength * ((240. + 167. * ice) * bowl + shoulder * (102. + 135. * col))
}

// Flood plains receive fine material between channels. In humid basins
// isolated pools persist between peat hummocks. In dry basins wind and
// evaporation expose the lake bed. Active channels are cut afterwards.
pub(super) fn lowlands(
    seed: u32,
    [x, y, z]: [f64; 3],
    altitude: f64,
    wet: f64,
    runoff: f64,
    shear: f64,
    side: f64,
) -> f64 {
    let braid = ramp(0.32, 0.87, runoff);
    let fen = ramp(0.13, 0.51, wet);
    let salt = ramp(0.18, 0.51, -wet);
    let load = fen.max(braid).max(salt);
    if load == 0. {
        return 0.;
    }
    let warp = noise(
        seed ^ 0x731a,
        [x / 12. + 0.4 * side, y / 14. - 0.18, z / 11. + 0.6 * shear],
    );
    let peat = noise(
        seed ^ 0xcbee,
        [x / 3.8 + warp, y / 12. + 0.21, z / 5.4 - 0.41 * side],
    );
    let basin = 1. - ramp(2., 33., altitude.abs());
    let crack = 1. - ramp(0.03, 0.22, (peat + 0.38 * warp).abs());
    let beds = 3.7 * warp + 4.6 * peat + 2.7 * shear;
    let marsh = beds + 1.4 - 4.3 * crack;
    let bar = 3.5 + 5.8 * side + 4.8 * warp - 8.4 * crack;
    let crust = 2.8 + 3.3 * warp + 1.3 * peat;
    let target = (1. - braid) * (marsh * (1. - salt) + crust * salt) + braid * bar;
    load * basin * (target - altitude) * 0.97
}
