//! Storage and carried mass for a vented compartment. Build from the
//! actual interior cell centres. Each horizontal layer has its own inertia
//! and displaced volume. Native compartments can advance two damped
//! free-surface modes and integrate the tilted load over vertical runs.
use crate::{liquid::Compartment, Mass};
use glam::{DVec3, IVec3};
#[path = "compartments.rs"]
mod compartments;
#[path = "hold_slosh.rs"]
mod slosh;
use std::collections::BTreeMap;

pub struct Hold {
    pub fluid: Compartment,
    surface: slosh::Surface,
    layers: Vec<(f64, Mass)>,
    cells: Vec<IVec3>,
    ports: Vec<IVec3>,
    density: f64,
    edge: f64,
}

impl Hold {
    pub fn build(cells: impl Iterator<Item = DVec3>, edge: f64, density: f64) -> Option<Self> {
        if !(edge > 0. && density > 0. && density.is_finite() && edge.is_finite()) {
            return None;
        }
        let mut levels = BTreeMap::new();
        let mut count = 0;
        for center in cells {
            if !center.is_finite() {
                return None;
            }
            let point = Mass::block(density, center, DVec3::splat(edge));
            levels
                .entry((center.y / edge).round() as i64)
                .and_modify(|m: &mut Mass| *m = m.join(point))
                .or_insert(point);
            count += 1;
        }
        let layers = levels
            .into_values()
            .map(|mass| (mass.center.y - edge * 0.5, mass))
            .collect();
        Some(Self {
            fluid: Compartment::new(f64::from(count) * edge.powi(3), 0.)?,
            surface: Default::default(),
            layers,
            cells: Vec::new(),
            ports: Vec::new(),
            density,
            edge,
        })
    }

    /// Each opening contributes one native face. The iterator supplies
    /// local elevation and exterior head in metres at the same instant.
    /// Resolve opposing flows against one waterline and clamp only the net
    /// volume. The return value is the actual debit from the reservoir.
    pub fn exchange_faces(
        &mut self,
        dt: f64,
        openings: impl IntoIterator<Item = (f64, f64)>,
    ) -> f64 {
        let volume = self.face_transfer(dt, openings);
        self.fluid.exchange(volume)
    }

    /// Query exterior head at each puncture in local metres. All heads
    /// refer to the same tick and only this compartment receives the net.
    pub fn exchange_ports(&mut self, dt: f64, mut sample: impl FnMut(DVec3) -> f64) -> f64 {
        let volume = self.face_transfer(
            dt,
            self.ports.iter().map(|p| {
                let local = p.as_dvec3() * self.edge;
                (local.y - self.rise(local), sample(local))
            }),
        );
        self.fluid.exchange(volume)
    }

    fn face_transfer(&self, dt: f64, openings: impl IntoIterator<Item = (f64, f64)>) -> f64 {
        if !dt.is_finite() || dt <= 0. {
            return 0.;
        }
        let level = if self.fluid.water() > 0. {
            self.waterline()
        } else {
            f64::NEG_INFINITY
        };
        let rate = openings
            .into_iter()
            .map(|(y, outside)| {
                if !y.is_finite() || !outside.is_finite() {
                    return 0.;
                }
                let head = outside.max(0.) - (level - y).max(0.);
                Compartment::opening_flux(self.edge * self.edge, head)
            })
            .sum::<f64>();
        rate * dt
    }

    /// Return water mass, centre and inertia, plus height of the liquid
    /// relative to the design origin. A partially filled layer occupies
    /// the lower part of every cell, including its reduced intrinsic moment.
    fn level_payload(&self) -> (Mass, f64) {
        let mut payload = Mass::point(0., DVec3::ZERO);
        let mut remaining = self.fluid.water() * self.density;
        let mut height = self.layers[0].0;
        for &(base, layer) in &self.layers {
            if remaining <= 0. {
                break;
            }
            let fraction = (remaining / layer.kg).min(1.);
            height = base + self.edge * fraction;
            let difference = (self.edge * self.edge / 12.) * (1. - fraction * fraction) * layer.kg;
            let mut part = layer;
            part.kg *= fraction;
            part.center.y = base + 0.5 * self.edge * fraction;
            part.inertia = (part.inertia
                - glam::DMat3::from_diagonal(DVec3::new(difference, 0., difference)))
                * fraction;
            payload = payload.join(part);
            remaining -= layer.kg;
        }
        (payload, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_breach_and_independent_reservoirs() {
        let build = || Hold::build([DVec3::ZERO, DVec3::Y].into_iter(), 1., 1000.).unwrap();
        let mut a = build();
        let mut b = build();
        let dt = 1. / 120.;
        let debit = a.exchange_faces(dt, [(0., 0.4), (0., -0.1), (0., 0.4)]);
        let single = b.exchange_faces(dt, [(0., 0.4)]);
        assert_eq!(debit, 2. * single);
        assert_eq!(a.fluid.water(), debit);
        assert_eq!(a.exchange_faces(dt, []), 0.);
        assert_eq!(a.exchange_faces(dt, [(1., 0.)]), 0.);
        a.fluid.exchange(1. - debit);
        assert_eq!(a.exchange_faces(dt, [(0., 0.), (0., 1.)]), 0.);
        assert_eq!(a.exchange_faces(50., [(0., 3.)]), 1.);
        assert_eq!(a.exchange_faces(50., [(-0.5, 0.)]), -2.);
        assert_eq!(b.fluid.water(), single);
    }

    #[test]
    fn half_layer_and_uneven_sides() {
        let cells = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let mut hold = Hold::build(cells.into_iter(), 1., 1000.).unwrap();
        hold.fluid.exchange(1.);
        let (water, height) = hold.payload();
        assert_eq!(height, 0.);
        let explicit = Mass::block(1000., DVec3::new(0.5, -0.25, 0.), DVec3::new(2., 0.5, 1.));
        assert_eq!(water.center, explicit.center);
        assert!(water.inertia.abs_diff_eq(explicit.inertia, 1e-9));
        hold.fluid.exchange(9.);
        let (water, height) = hold.payload();
        assert_eq!(height, 1.5);
        assert_eq!(water.kg, 3000.);
        assert!((water.center.x - 1. / 3.).abs() < 1e-8);
        hold.fluid.exchange(-3.);
        assert_eq!(hold.payload().0.kg, 0.);
    }
}
