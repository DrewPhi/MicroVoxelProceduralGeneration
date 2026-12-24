//! Solution passages where an erodible bed meets an open fracture.
//! All coordinates are in the same 64 m control space as the host rock.
//! The two surfaces bend through the volume, independently of the surface
//! elevation after erosion. A side valley can expose either end of a tube.
use super::{noise, ramp, Province};

/// Shared by exposed dissolution, covered passages and the intervening
/// rock. A gully crossing this bed can open a daylight window.
#[derive(Clone, Copy)]
pub(super) struct Formation {
    pub seed: u32,
    pub rock: [f64; 3],
    pub side: f64,
    pub shear: f64,
}
impl Formation {
    pub fn soluble(self) -> f64 {
        let [a, y, b] = self.rock;
        noise(
            self.seed ^ 0xdcc1b,
            [a / 58. + 0.48, y / 55. + 0.24, b / 45.],
        )
    }

    pub fn joints(self) -> [f64; 2] {
        let Self {
            seed,
            rock: [a, y, b],
            side,
            shear,
        } = self;
        let strike = a + 2.3 * shear + 0.086 * y;
        let dip = b + 1.7 * side - 0.038 * y;
        let joint = noise(seed ^ 0x129bd, [strike / 4.3, y / 28. + 0.23, dip / 6.3]);
        let lens = noise(
            seed ^ 0x88a32,
            [strike / 8.4 + 0.28 * joint, y / 38. + 0.1, dip / 3.7],
        );

        [(joint + 0.24 * lens).abs(), (lens - 0.18 * joint).abs()]
    }

    pub fn carve(
        self,
        province: &Province,
        gain: f64,
        signed: i32,
        runoff: f64,
        basalt: f64,
    ) -> i32 {
        let Self {
            seed,
            rock: [a, y, b],
            side,
            shear,
        } = self;
        if signed <= -400 || y <= -5. || province.base <= 45. {
            return signed;
        }
        let Province {
            warp, base, rough, ..
        } = *province;
        // Overburden closes fractures away from the weathering front.
        // Use the signed host density before clamping, undoing the steep
        // density gradient of a weathered plain for a comparable distance.
        let cover = f64::from(signed) / (3. * gain);
        if cover >= 368. {
            return signed;
        }
        let height = 64. * y + 90.;
        let abundance = ramp(45., 230., base) * ramp(-5., -3., y);
        // The older, uplifted bed and the lower spring horizon share a dip,
        // but the distance between them varies with local tectonic strain.
        let dip = 104. * shear + 73. * side + 158. * warp;
        let lower = 62. + 0.31 * base + dip;
        let upper = 298. + 0.65 * base + dip * 1.5;
        // Beyond the 57 m bed warp and 3.45 radii of the tallest
        // possible vault the blend vanishes, even on a joint crossing.
        if (height - lower).abs().min((height - upper).abs()) > 57. + 3.45 * 125. {
            return signed;
        }
        // The same limestone province that weathers into towers at the surface.
        let soluble = self.soluble();
        let belt = ramp(
            -0.20,
            0.34,
            soluble + 0.13 * shear + 0.13 * rough + 0.15 * runoff - 0.28 * basalt,
        );
        let potential = belt * abundance * (1. - ramp(189., 368., cover));
        if potential <= 0. {
            return signed;
        }
        // Two steep fracture families feed one another. Cavities at the
        // intersections grow upwards, leaving a flatter stream floor.
        let [along, across] = self.joints();
        let meeting = 1. - ramp(0.06, 0.42, along.max(across));
        let span = along.min(across * 1.47 + 0.043);
        let bed = noise(seed ^ 0x402fa, [a / 9. + 0.61, y / 8. + 0.26, b / 8.4]);
        let ceiling = 55. + meeting * 39. + 17. * bed + 14. * runoff;
        let floor = 41. + 17. * meeting;
        // Choose the closest wall *after* bending the beds. Switching
        // horizons by height alone would chop off a high asymmetric vault.
        let distance = |horizon| {
            let level: f64 = height - horizon - 57. * bed;
            level.abs() / if level >= 0. { ceiling } else { floor }
        };
        let rise = distance(lower).min(distance(upper));
        let sideways = span / (0.122 + 0.015 * meeting + 0.012 * runoff);
        // A signed cap cuts through even a massive core. Keep a broad
        // positive shoulder so foundation smoothing can keep the passage open
        // next to dense rock, without adding mass to any wall.
        let radius = (rise * rise + sideways * sideways).sqrt();
        let reach = potential * (1.08 + 0.13 * rough);
        let limit = 364. * (radius - reach);
        let blend = ramp(0., 0.23, potential) * (1. - ramp(2.12, 3.45, radius));
        let removed = (f64::from(signed) - limit.max(-400.)).max(0.) * blend;
        signed - removed.round() as i32
    }
}
