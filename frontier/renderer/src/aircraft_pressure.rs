//! Project a small pressure patch on the posed, surviving station cells.
//! Frozen wreckage joints share the same query and omit ejected chips.
use super::*;
use damage::FragmentStructure;

const SAMPLES: usize = 9;

struct Face {
    station: usize,
    direction: DVec3,
    distance: f64,
    area: f64,
}

impl Hull {
    pub(crate) fn pressure_bounds(&self) -> (DVec3, DVec3) {
        (self.low.as_dvec3(), self.high.as_dvec3())
    }

    pub(crate) fn blocks_pressure(
        &self, from: DVec3, to: DVec3, wreck: Option<&FragmentStructure>,
    ) -> bool {
        self.blocks_except(Mat3::IDENTITY, from.as_vec3(), to.as_vec3(), 0.,
            |part, cell| wreck.is_some_and(|w| w.ejected(part, cell)))
    }

    pub(crate) fn pressure_samples(
        &self, source: DVec3, reach: f64, wreck: Option<&FragmentStructure>,
        mut sample: impl FnMut(usize, DVec3, f64, f64),
    ) {
        for (_, face) in self.closest_faces::<SAMPLES>(source, reach, wreck) {
            // Stop just before the face to allow for the f32 posed lattice.
            let end = source + face.direction * (face.distance - 0.00002);
            if face.distance <= 0.00002 || !self.blocks_pressure(source, end, wreck) {
                sample(face.station, face.direction, face.distance, face.area);
            }
        }
    }

    /// A coplanar contact can average several points. Resolve the closest
    /// occupied, posed cell of the surviving assembly to that resultant.
    pub(crate) fn contact_station(&self, local: Vec3, wreck: &FragmentStructure) -> Option<usize> {
        let reach = f64::from(self.radius_from(local)) + 1.;
        self.closest_faces::<1>(local.as_dvec3(), reach, Some(wreck))
            .first()
            .map(|(_, face)| face.station)
    }

    fn closest_faces<const N: usize>(
        &self, source: DVec3, reach: f64, wreck: Option<&FragmentStructure>,
    ) -> Vec<(f64, Face)> {
        // Visit the nearest pages first. A close patch on a large aircraft
        // needs only those pages which can improve the current farthest face.
        let mut queue = Vec::new();
        for s in &self.parts {
            if source.distance_squared(source.clamp(s.low.as_dvec3(), s.high.as_dvec3()))
                >= reach * reach
            {
                continue;
            }
            for page in pages(self.kind, s.part) {
                if page.members & self.attached == 0 {
                    continue;
                }
                let (center, half) = page.posed_box(s, self.flex_limit());
                let gap = (source - center.as_dvec3()).abs() - half.as_dvec3() - 0.00001;
                let bound = gap.max(DVec3::ZERO).length_squared();
                if bound < reach * reach {
                    queue.push((bound, s, page));
                }
            }
        }
        queue.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut patch: Vec<(f64, Face)> = Vec::with_capacity(N + 1);
        let edge = f64::from(damage::EDGE);
        let half = DVec3::splat(0.5 * edge);
        let mut limit = reach * reach;
        for (bound, s, page) in queue {
            if bound >= limit {
                break;
            }
            let axes = Mat3::from_mat4(s.joint).as_dmat3();
            let inverse = axes.inverse();
            let area = edge * edge * axes.determinant().abs();
            let base = (page.low >> 3u32) << 3u32;
            for (z, mut bits) in page.layers.into_iter().enumerate() {
                while bits != 0 {
                    let index = bits.trailing_zeros() as i32;
                    bits &= bits - 1;
                    let c = base + IVec3::new(index & 7, index >> 3, z as i32);
                    let Some((station, center)) = self.posed_cell(s, c) else { continue };
                    if wreck.is_some_and(|w| w.ejected(s.part, c)) {
                        continue;
                    }
                    let delta = center.as_dvec3() - source;
                    let local = inverse * delta;
                    let closest = axes * (local - local.clamp(-half, half));
                    let d2 = closest.length_squared();
                    if d2 >= limit {
                        continue;
                    }
                    let margin = (reach - d2.sqrt()) / delta.distance(closest).max(edge);
                    let direction = closest.lerp(delta, margin.min(0.5))
                        .try_normalize().unwrap_or(DVec3::Y);
                    let ray = inverse * direction;
                    let mut distance = 0.;
                    let mut rate = ray.abs().max_element();
                    for i in 0..3 {
                        if ray[i] != 0. {
                            let entry = (local[i] - half[i] * ray[i].signum()) / ray[i];
                            if entry > distance {
                                distance = entry;
                                rate = ray[i].abs();
                            }
                        }
                    }
                    if distance >= reach {
                        continue;
                    }
                    // A scaled strut's projected area is the determinant
                    // times the directional rate in its own cell frame.
                    let face = Face { station, direction, distance, area: area * rate };
                    let pos = patch.partition_point(|&(d, _)| d <= d2);
                    patch.insert(pos, (d2, face));
                    patch.truncate(N);
                    if patch.len() == N {
                        limit = patch[N - 1].0;
                    }
                }
            }
        }
        patch
    }
}
