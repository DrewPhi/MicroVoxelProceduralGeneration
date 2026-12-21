use glam::{IVec3, Mat3, Quat, Vec3};
use std::{collections::HashMap, ops::RangeInclusive};

pub const EDGE: f32 = 0.0625;
pub const STEP: f32 = crate::physics::seconds(crate::physics::TOOL);
pub const DEFAULT_HANDLE_VOXELS: i32 = 11;
pub const HANDLE_VOXELS: RangeInclusive<i32> = 6..=18;
pub const PLAYER_STRENGTH: RangeInclusive<f32> = 0.25..=3.;
const REST_ANGLE: f32 = 0.23;
pub(crate) const PICK_POINT_Z: i32 = 6;
const FRACTURE_TRAVEL: f32 = 0.05 * EDGE;
const PICK_TRAVEL: f32 = 0.22 * FRACTURE_TRAVEL;
pub const FLOOR: f32 = -0.53125;
const SKIN: f32 = 0.00015;
// The lab's coarse shape represents a tool of about 3.6 kg at the
// default handle length. Mass and inertia still come from occupied cells.
pub(crate) const VOXEL_MASS: f32 = 175. * EDGE * EDGE * EDGE;
pub(crate) const IMPACT_DURATION: f32 = 0.0038;
const FACE_AXES: [IVec3; 3] = [IVec3::X, IVec3::Y, IVec3::Z];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    pub const WHITE: Self = Self([238, 234, 225]);
    pub const GRAY: Self = Self([110, 117, 123]);
    pub const RED: Self = Self([255, 0, 0]);
    pub const BROWN: Self = Self([143, 90, 52]);

    pub fn parse(hex: &str) -> crate::Result<Self> {
        let hex = hex.trim_start_matches('#');
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("voxel colors need six RGB hex digits".into());
        }
        Ok(Self([
            u8::from_str_radix(&hex[0..2], 16)?,
            u8::from_str_radix(&hex[2..4], 16)?,
            u8::from_str_radix(&hex[4..6], 16)?,
        ]))
    }

    pub fn packed(self) -> u32 {
        u32::from_le_bytes([self.0[0], self.0[1], self.0[2], 255])
    }

    // Continuous ranges in the authored palette, evaluated before illumination.
    // Return the breaking load for one full native face, in newtons.
    pub fn strength(self) -> f32 {
        let [r, g, b] = self.0.map(|c| f32::from(c) / 255.);
        let light = (r + g + b) / 3.;
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        let blend = |lo, hi, t: f32| lo + (hi - lo) * t.clamp(0., 1.);
        let gray = blend(5100., 8800., light / 0.38);
        let pale = blend(2400., 95., (light - 0.65) / 0.23);
        let neutral = blend(gray, pale, (light - 0.46) / 0.18);
        let loose = blend(690., 340., (light - 0.52) / 0.25);
        let amber = ((r - g.max(b) - 0.08) / 0.12).clamp(0., 1.)
            * ((g - b - 0.09) / 0.055).clamp(0., 1.);
        let dense = ((0.50 - light) / 0.14).clamp(0., 1.);
        let earth = blend(loose, 6700., amber * dense);
        let colorful = blend(neutral, earth, (chroma - 0.035) / 0.135);
        // Reserve the reinforcement range for reds with very little green or blue.
        let red = (r - g.max(b) - 0.66) / 0.29;
        blend(colorful, 12500., red)
    }
}

#[derive(Clone, Copy)]
pub struct Voxel {
    pub cell: IVec3,
    pub color: Rgb,
    pub(crate) pinned: bool,
}

impl Voxel {
    pub(crate) fn center(self) -> Vec3 {
        self.cell.as_vec3() * EDGE
    }
}

struct Bond {
    ends: [usize; 2],
    normal: Vec3,
    samples: [[Vec3; 2]; 4],
    rating: f32,
    broken: bool,
}

#[derive(Clone, Copy, Default)]
struct Load {
    force: Vec3,
    torque: Vec3,
}

impl Load {
    fn dot(self, other: Self) -> f32 {
        self.force.dot(other.force) + self.torque.dot(other.torque)
    }

    fn add(&mut self, other: Self, scale: f32) {
        self.force += scale * other.force;
        self.torque += scale * other.torque;
    }
}

pub struct Lattice {
    pub voxels: Vec<Option<Voxel>>,
    cells: HashMap<IVec3, usize>,
    bonds: Vec<Bond>,
    links: Vec<Vec<usize>>,
    surface: Vec<usize>,
}

impl Lattice {
    pub(crate) fn damage(&self) -> Vec<u8> {
        self.voxels.iter().map(|v| u8::from(v.is_some()))
            .chain(self.bonds.iter().map(|b| u8::from(b.broken))).collect()
    }

    /// Restore against a fresh matching template. Keep sparse indices stable
    /// so a resumed point of contact addresses the same native voxel.
    pub(crate) fn restore_damage(&mut self, flags: &[u8]) -> bool {
        if flags.len() != self.voxels.len() + self.bonds.len() || flags.iter().any(|&f| f > 1) {
            return false;
        }
        let (cells, bonds) = flags.split_at(self.voxels.len());
        for (v, &live) in self.voxels.iter_mut().zip(cells) {
            if live == 0 {
                let Some(removed) = v.take() else {return false};
                if removed.pinned {return false;}
                self.cells.remove(&removed.cell);
            }
        }
        for (b, &broken) in self.bonds.iter_mut().zip(bonds) {
            b.broken = broken != 0;
        }
        self.update_surface();
        !self.cells.is_empty()
    }

    pub(crate) fn new(voxels: Vec<Voxel>) -> Self {
        let cells: HashMap<_, _> = voxels
            .iter()
            .enumerate()
            .map(|(i, v)| (v.cell, i))
            .collect();
        let mut bonds = Vec::new();
        let mut links = vec![Vec::new(); voxels.len()];
        for (i, v) in voxels.iter().enumerate() {
            for (axis, direction) in FACE_AXES.into_iter().enumerate() {
                let Some(&j) = cells.get(&(v.cell + direction)) else {
                    continue;
                };
                let normal = direction.as_vec3();
                let u = FACE_AXES[(axis + 1) % 3].as_vec3() * 0.25;
                let v_offset = FACE_AXES[(axis + 2) % 3].as_vec3() * 0.25;
                links[i].push(bonds.len());
                links[j].push(bonds.len());
                bonds.push(Bond {
                    ends: [i, j],
                    normal,
                    samples: [u + v_offset, u - v_offset, -u + v_offset, -u - v_offset]
                        .map(|point| [point + normal * 0.5, point - normal * 0.5]),
                    rating: v.color.strength().min(voxels[j].color.strength()),
                    broken: false,
                });
            }
        }
        let mut lattice = Self {
            voxels: voxels.into_iter().map(Some).collect(),
            cells,
            bonds,
            links,
            surface: Vec::new(),
        };
        lattice.update_surface();
        lattice
    }

    fn update_surface(&mut self) {
        self.surface.clear();
        for (i, voxel) in self.voxels.iter().enumerate() {
            let Some(v) = voxel else { continue };
            if FACE_AXES.iter().any(|axis| {
                !self.cells.contains_key(&(v.cell + axis))
                    || !self.cells.contains_key(&(v.cell - axis))
            }) {
                self.surface.push(i);
            }
        }
    }

    fn apply_stiffness(&self, vector: &[Load], output: &mut [Load]) {
        output.fill(Load::default());
        for (i, item) in vector.iter().enumerate() {
            output[i].add(*item, 0.001);
        }
        for bond in &self.bonds {
            if bond.broken {
                continue;
            }
            let [a, b] = bond.ends;
            let (Some(va), Some(vb)) = (self.voxels[a], self.voxels[b]) else {
                continue;
            };
            if va.pinned && vb.pinned {
                continue;
            }
            // Summing the four attachment points cancels the off-center
            // translation terms. Keep their torsional resistance analytically.
            let half = bond.normal * 0.5;
            let va_motion = vector[a];
            let vb_motion = vector[b];
            let force = va_motion.force - vb_motion.force
                + (va_motion.torque + vb_motion.torque).cross(half);
            let spin = va_motion.torque - vb_motion.torque;
            let couple = (spin + bond.normal * spin.dot(bond.normal)) * 0.0625;
            let lever = half.cross(force);
            if !va.pinned {
                output[a].add(
                    Load {
                        force,
                        torque: lever + couple,
                    },
                    1.,
                );
            }
            if !vb.pinned {
                output[b].add(
                    Load {
                        force: -force,
                        torque: lever - couple,
                    },
                    1.,
                );
            }
        }
    }

    // Small linear elastic solve with three translation and three rotation
    // coordinates per cell. Offsets are in voxel widths, so moment loads
    // are divided by EDGE before the solve.
    fn elastic_response(&self, index: usize, load: Load) -> Option<Vec<Load>> {
        if self.voxels[index].is_none_or(|v| v.pinned) {
            return None;
        }
        let mut diagonal = vec![
            Load {
                force: Vec3::splat(0.001),
                torque: Vec3::splat(0.001)
            };
            self.voxels.len()
        ];
        for bond in &self.bonds {
            let [a, b] = bond.ends;
            if bond.broken || self.voxels[a].is_none() || self.voxels[b].is_none() {
                continue;
            }
            let diagonal_torque = Vec3::splat(0.3125) - bond.normal * 0.1875;
            for index in [a, b] {
                diagonal[index].force += Vec3::ONE;
                diagonal[index].torque += diagonal_torque;
            }
        }
        for d in &mut diagonal {
            d.force = d.force.recip();
            d.torque = d.torque.recip();
        }
        let precondition = |r: Load, d: Load| Load {
            force: r.force * d.force,
            torque: r.torque * d.torque,
        };
        let mut residual = vec![Load::default(); self.voxels.len()];
        residual[index] = load;
        let mut search = vec![Load::default(); self.voxels.len()];
        search[index] = precondition(load, diagonal[index]);
        let mut solved = vec![Load::default(); self.voxels.len()];
        let mut product = solved.clone();
        let inner = |a: &[Load], b: &[Load]| a.iter().zip(b).map(|(a, b)| a.dot(*b)).sum::<f32>();
        let mut rr = inner(&residual, &search);
        let tolerance = rr * 0.000004;
        for _ in 0..32 {
            self.apply_stiffness(&search, &mut product);
            let denominator = inner(&search, &product);
            if denominator < 1e-12 {
                break;
            }
            let alpha = rr / denominator;
            for ((x, r), (direction, k)) in solved
                .iter_mut()
                .zip(&mut residual)
                .zip(search.iter().zip(&product))
            {
                x.add(*direction, alpha);
                r.add(*k, -alpha);
            }
            let next: f32 = residual
                .iter()
                .zip(&diagonal)
                .map(|(&r, &d)| r.dot(precondition(r, d)))
                .sum();
            if next <= tolerance {
                break;
            }
            for ((p, &r), &d) in search.iter_mut().zip(&residual).zip(&diagonal) {
                let old = *p;
                *p = precondition(r, d);
                p.add(old, next / rr);
            }
            rr = next;
        }

        Some(solved)
    }

    fn strongest_overload(&self, index: usize, load: Load, area_scale: f32) -> Option<usize> {
        let solved = self.elastic_response(index, load)?;
        self.bonds
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.broken && b.ends.iter().all(|&i| self.voxels[i].is_some()))
            .filter_map(|(i, bond)| {
                let [a, b] = bond.ends.map(|index| solved[index]);
                let ratio = bond
                    .samples
                    .iter()
                    .map(|[ra, rb]| {
                        let delta = a.force + a.torque.cross(*ra) - b.force - b.torque.cross(*rb);
                        let normal = delta.dot(bond.normal);
                        let shear = delta - normal * bond.normal;
                        // Compression withstands more load than tension, using one
                        // global ratio for every palette color.
                        let direct = (-normal).max(0.) + normal.max(0.) * 0.45;
                        direct.hypot(shear.length()) / (bond.rating * area_scale)
                    })
                    .fold(0., f32::max);
                (ratio > 1.).then_some((i, ratio))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn release_components(&mut self) -> Vec<Vec<Voxel>> {
        let mut stack: Vec<_> = self
            .voxels
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.is_some_and(|v| v.pinned).then_some(i))
            .collect();
        let mut visited = vec![false; self.voxels.len()];
        for &i in &stack {
            visited[i] = true;
        }
        let walk = |stack: &mut Vec<usize>, visited: &mut [bool], out: &mut Vec<usize>| {
            while let Some(i) = stack.pop() {
                out.push(i);
                for &link in &self.links[i] {
                    let bond = &self.bonds[link];
                    let j = bond.ends[0] ^ bond.ends[1] ^ i;
                    if !bond.broken && !visited[j] && self.voxels[j].is_some() {
                        visited[j] = true;
                        stack.push(j);
                    }
                }
            }
        };
        walk(&mut stack, &mut visited, &mut Vec::new());
        let mut components = Vec::new();
        for i in 0..self.voxels.len() {
            if visited[i] || self.voxels[i].is_none() {
                continue;
            }
            stack.push(i);
            visited[i] = true;
            let mut component = Vec::new();
            walk(&mut stack, &mut visited, &mut component);
            components.push(component);
        }
        let loose: Vec<Vec<Voxel>> = components
            .into_iter()
            .map(|component| {
                component
                    .into_iter()
                    .filter_map(|index| {
                        let voxel = self.voxels[index].take()?;
                        self.cells.remove(&voxel.cell);
                        Some(voxel)
                    })
                    .collect()
            })
            .collect();
        if !loose.is_empty() {
            self.update_surface();
        }
        loose
    }

    pub(crate) fn index(&self, cell: IVec3) -> Option<usize> {
        self.cells.get(&cell).copied()
    }

    pub(crate) fn surface_cells(&self) -> impl Iterator<Item = (usize, Vec3)> + '_ {
        self.surface
            .iter()
            .map(|&i| (i, self.voxels[i].unwrap().center()))
    }

    pub(crate) fn apply_cracks(&mut self, is_cracked: impl Fn([IVec3; 2]) -> bool) {
        for bond in &mut self.bonds {
            bond.broken |= is_cracked(bond.ends.map(|i| self.voxels[i].unwrap().cell));
        }
    }

    pub(crate) fn surviving_cracks(&self) -> impl Iterator<Item = [IVec3; 2]> + '_ {
        self.bonds.iter().filter_map(|bond| {
            let [a, b] = bond.ends.map(|i| self.voxels[i]);
            match (a, b) {
                (Some(a), Some(b)) if bond.broken => Some([a.cell, b.cell]),
                _ => None,
            }
        })
    }

    pub(crate) fn fracture(
        &mut self,
        i: usize,
        point: Vec3,
        force: Vec3,
        work: &mut f32,
    ) -> Fracture {
        self.fracture_scaled(i, point, force, work, EDGE)
    }

    // The compliant grip takes the stopping impulse over a longer interval
    // than the initial point contact. Only the peak load changes. The rigid
    // impulse, color rating and available fracture work are unchanged.
    pub(crate) fn fracture_tool(
        &mut self,
        i: usize,
        point: Vec3,
        force: Vec3,
        work: &mut f32,
    ) -> Fracture {
        const GRIP_RESPONSE: f32 = 0.014;
        self.fracture(i, point, force * (IMPACT_DURATION / GRIP_RESPONSE), work)
    }

    // A point strike can drive a flake as a unit. Follow the elastic displacement
    // field from the tip through intact faces, charging the *boundary* of each
    // possible flake rather than crushing every interior bond. A crack already
    // open has zero cost. A pinned cell cannot travel with the chip.
    pub(crate) fn fracture_pick(
        &mut self,
        i: usize,
        point: Vec3,
        force: Vec3,
        work: &mut f32,
        edge: f32,
    ) -> Fracture {
        let Some(voxel) = self.voxels[i] else {
            return Fracture::default();
        };
        let area = (edge / EDGE).powi(2);
        let load = Load {
            force,
            torque: (point / edge - voxel.cell.as_vec3()).cross(force),
        };
        if *work <= 0. || force.length_squared() < 1e-8 || voxel.pinned {
            return Fracture::default();
        }
        let solved = self.elastic_response(i, load).unwrap();
        // The effective separation of brittle stone is much shorter than the
        // pull-out distance for the shaft and head. The rating is still the
        // weaker pigment of the two cells. Work scales with area and travel.
        let travel = PICK_TRAVEL * (edge / EDGE);
        let direction = force.normalize();
        let driven = |j: usize| {
            let Some(cell) = self.voxels[j] else {
                return 0.;
            };
            if cell.pinned {
                return 0.;
            }
            solved[j].force.dot(direction) / (cell.color.strength() * area)
        };
        let mut inside = vec![false; self.voxels.len()];
        let mut queued = vec![false; self.voxels.len()];
        // Calibrated normalized load levels for initiation and propagation.
        // A seated point can extend a crack below its initiation threshold.
        const INITIATION: f32 = 0.35;
        const PROPAGATION: f32 = 0.052;
        let mut front = vec![(i, driven(i))];
        queued[i] = true;
        let mut order = Vec::new();
        let mut perimeter = 0f64;
        let mut best = 0;
        while !front.is_empty() {
            let k = front
                .iter()
                .enumerate()
                .max_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b))
                .unwrap()
                .0;
            let (j, stress) = front.swap_remove(k);
            // Require a seated point before considering a breakout. Farther
            // cells only participate if the impulse actually drives them.
            let threshold = if j == i { INITIATION } else { PROPAGATION };
            if stress < threshold {
                break;
            }
            order.push(j);
            inside[j] = true;
            for &link in &self.links[j] {
                let bond = &self.bonds[link];
                let n = bond.ends[0] ^ bond.ends[1] ^ j;
                if bond.broken || self.voxels[n].is_none() {
                    continue;
                }
                let cost = f64::from(bond.rating * area * travel);
                if inside[n] {
                    perimeter -= cost;
                } else {
                    perimeter += cost;
                    if !queued[n] {
                        queued[n] = true;
                        front.push((n, driven(n)));
                    }
                }
            }
            // Reserve work for recoil and chip motion.
            if perimeter > 0. && perimeter <= f64::from(*work) * 0.90 {
                best = order.len();
            }
        }
        if best == 0 {
            return self.fracture_scaled(i, point, force, work, edge);
        }
        for j in &order[best..] {
            inside[*j] = false;
        }
        let mut result = Fracture::default();
        for bond in &mut self.bonds {
            let [a, b] = bond.ends;
            if !bond.broken && inside[a] != inside[b] {
                if let (Some(a), Some(b)) = (self.voxels[a], self.voxels[b]) {
                    *work = (*work - bond.rating * area * travel).max(0.);
                    bond.broken = true;
                    result.severed.push([a.cell, b.cell]);
                    result.faces += 1;
                }
            }
        }
        result.loose = self.release_components();
        result
    }

    pub(crate) fn fracture_scaled(
        &mut self,
        i: usize,
        point: Vec3,
        force: Vec3,
        work: &mut f32,
        edge: f32,
    ) -> Fracture {
        let mut result = Fracture::default();
        let Some(voxel) = self.voxels[i] else {
            return result;
        };
        let load = Load {
            force,
            torque: (point - voxel.cell.as_vec3() * edge).cross(force) / edge,
        };
        // One strike has a bounded amount of fracture work. Re-evaluate the
        // load path after each break because adjacent faces may now carry it.
        let area_scale = (edge / EDGE).powi(2);
        for _ in 0..10 {
            let Some(face) = self.strongest_overload(i, load, area_scale) else {
                break;
            };
            let cost = self.bonds[face].rating * area_scale * FRACTURE_TRAVEL * (edge / EDGE);
            if cost > *work {
                break;
            }
            *work -= cost;
            self.bonds[face].broken = true;
            result.severed.push(self.bonds[face].ends.map(|i|self.voxels[i].unwrap().cell));
            result.faces += 1;
            result.loose.extend(self.release_components());
            if self.voxels[i].is_none() {
                break;
            }
        }
        result
    }
}

#[derive(Default)]
pub(crate) struct Fracture {
    pub(crate) severed: Vec<[IVec3;2]>,
    pub(crate) faces: u32,
    pub(crate) loose: Vec<Vec<Voxel>>,
}

#[derive(Clone, Copy)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Pose {
    pub const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };
    pub(crate) fn transform(self, point: Vec3) -> Vec3 {
        self.position + self.rotation * point
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Motion {
    pub(crate) start: Pose,
    pub(crate) linear: Vec3,
    pub(crate) angular: Vec3,
}

impl Motion {
    pub(crate) fn at(self, t: f32) -> Pose {
        Pose {
            position: self.start.position + t * self.linear,
            rotation: (Quat::from_scaled_axis(t * self.angular) * self.start.rotation).normalize(),
        }
    }

    pub(crate) fn speed_bound(self, local: Vec3) -> f32 {
        self.linear.length() + self.angular.length() * (local.length() + EDGE * 0.867)
    }
}

#[derive(Clone, Copy)]
struct Hit {
    time: f32,
    normal: Vec3,
    point: Vec3,
    moving: usize,
    target: Option<usize>,
}

// Separating axes for two oriented voxel cubes. The largest signed gap is a
// lower bound on separation. A moving corner cannot close any fixed gap faster
// than the translational speed plus angular speed times its distance to pivot.
fn separation(a: Vec3, a_axes: Mat3, b: Vec3, b_axes: Mat3) -> (f32, Vec3) {
    separation_scaled(a, a_axes, b, b_axes, EDGE)
}

fn separation_scaled(
    a: Vec3,
    a_axes: Mat3,
    b: Vec3,
    b_axes: Mat3,
    target_edge: f32,
) -> (f32, Vec3) {
    let a_dirs = [a_axes.x_axis, a_axes.y_axis, a_axes.z_axis];
    let b_dirs = [b_axes.x_axis, b_axes.y_axis, b_axes.z_axis];
    let mut gap = f32::NEG_INFINITY;
    let mut normal = Vec3::Y;
    let delta = a - b;
    let mut test = |axis: Vec3| {
        let magnitude = axis.length_squared();
        if magnitude < 1e-8 {
            return;
        }
        let n = axis / magnitude.sqrt();
        let a_extent = (a_axes.transpose() * n).abs().element_sum();
        let b_extent = (b_axes.transpose() * n).abs().element_sum();
        let extent = if target_edge == EDGE {
            (a_extent + b_extent) * (EDGE * 0.5)
        } else {
            a_extent * (EDGE * 0.5) + b_extent * (target_edge * 0.5)
        };
        let projected = delta.dot(n);
        let d = projected.abs() - extent;
        if d > gap {
            gap = d;
            normal = if projected >= 0. { n } else { -n };
        }
    };
    for a in a_dirs {
        test(a);
        for b in b_dirs {
            test(a.cross(b));
        }
    }
    for b in b_dirs {
        test(b);
    }
    (gap, normal)
}

fn sweep_cube(
    motion: Motion,
    local: Vec3,
    target: Vec3,
    rotation: Quat,
    limit: f32,
) -> Option<(f32, Vec3, Vec3)> {
    sweep_cube_scaled(motion, local, target, rotation, limit, EDGE)
}

pub(crate) fn sweep_cube_scaled(
    motion: Motion,
    local: Vec3,
    target: Vec3,
    rotation: Quat,
    limit: f32,
    target_edge: f32,
) -> Option<(f32, Vec3, Vec3)> {
    let speed = motion.speed_bound(local);
    let axes = Mat3::from_quat(rotation);
    let inverse = rotation.conjugate();
    let mut time = 0.;
    for _ in 0..32 {
        let pose = motion.at(time);
        let center = pose.transform(local);
        let (gap, normal) = separation_scaled(
            center,
            Mat3::from_quat(pose.rotation),
            target,
            axes,
            target_edge,
        );
        if gap <= SKIN {
            let point = target
                + rotation
                    * ((inverse * (center - target)).clamp(
                        Vec3::splat(-target_edge * 0.5),
                        Vec3::splat(target_edge * 0.5),
                    ));
            let travel = motion.linear + motion.angular.cross(point - pose.position);
            return (travel.dot(normal) < -0.0001).then_some((time, normal, point));
        }
        if speed < 1e-6 {
            return None;
        }
        time += (gap - SKIN * 0.5) / speed;
        if time > limit {
            return None;
        }
    }
    None
}

fn sweep(
    motion: Motion,
    surface: impl IntoIterator<Item = (usize, Vec3)>,
    terrain: &Lattice,
    dt: f32,
) -> Option<Hit> {
    let mut limit = dt;
    let mut earliest = None;
    for (moving, local) in surface {
        let center = motion.start.transform(local);
        let extent = motion.speed_bound(local) * limit + EDGE * 1.38;
        let lo = ((center - extent) / EDGE).ceil().as_ivec3();
        let hi = ((center + extent) / EDGE).floor().as_ivec3();
        for z in lo.z..=hi.z {
            for y in lo.y..=hi.y {
                for x in lo.x..=hi.x {
                    let Some(&i) = terrain.cells.get(&IVec3::new(x, y, z)) else {
                        continue;
                    };
                    let cell = terrain.voxels[i].unwrap().center();
                    if let Some((time, normal, point)) =
                        sweep_cube(motion, local, cell, Quat::IDENTITY, limit)
                    {
                        limit = time;
                        earliest = Some(Hit {
                            time,
                            normal,
                            point,
                            moving,
                            target: Some(i),
                        });
                    }
                }
            }
        }
        if center.y - extent > FLOOR {
            continue;
        }
        let mut t = 0.;
        let speed = motion.speed_bound(local);
        for _ in 0..32 {
            let pose = motion.at(t);
            let center = pose.transform(local);
            let up = pose.rotation.conjugate() * Vec3::Y;
            let low = center.y - up.abs().element_sum() * EDGE * 0.5;
            if low <= FLOOR + SKIN {
                let support =
                    up.map(|v| if v.abs() < 1e-5 { 0. } else { -v.signum() }) * (EDGE * 0.5);
                let point = pose.transform(local + support);
                if (motion.linear + motion.angular.cross(point - pose.position)).y < -0.0001 {
                    earliest = Some(Hit {
                        time: t,
                        normal: Vec3::Y,
                        point,
                        moving,
                        target: None,
                    });
                    limit = t;
                }
                break;
            }
            t += (low - FLOOR - SKIN * 0.5) / speed.max(1e-6);
            if t > limit {
                break;
            }
        }
    }
    earliest
}

pub(crate) fn inertia(voxels: impl Iterator<Item = Vec3>) -> Mat3 {
    inertia_scaled(voxels, EDGE, VOXEL_MASS)
}

pub(crate) fn inertia_scaled(
    voxels: impl Iterator<Item = Vec3>,
    edge: f32,
    voxel_mass: f32,
) -> Mat3 {
    let mut tensor = Mat3::ZERO;
    for r in voxels {
        let outer = Mat3::from_cols(r * r.x, r * r.y, r * r.z);
        tensor += voxel_mass
            * (Mat3::from_diagonal(Vec3::splat(r.length_squared() + edge * edge / 6.)) - outer);
    }
    tensor.inverse()
}

pub struct Loose {
    pub id: u64,
    pub voxels: Vec<Voxel>,
    pub pose: Pose,
    local_center: Vec3,
    linear: Vec3,
    angular: Vec3,
    inverse: Mat3,
    radius: f32,
    still: u16,
}

impl Loose {
    pub fn grid_pose(&self) -> Pose {
        Pose {
            position: self.pose.transform(-self.local_center),
            rotation: self.pose.rotation,
        }
    }

    fn positions(&self) -> impl Iterator<Item = (usize, Vec3)> + '_ {
        self.voxels
            .iter()
            .enumerate()
            .map(|(i, v)| (i, v.center() - self.local_center))
    }

    fn world_inverse(&self) -> Mat3 {
        let basis = Mat3::from_quat(self.pose.rotation);
        basis * self.inverse * basis.transpose()
    }

    fn inverse_mass(&self) -> f32 {
        (self.voxels.len() as f32 * VOXEL_MASS).recip()
    }

    fn advance(&mut self, terrain: &Lattice) {
        if self.still >= 56 {
            return;
        }
        self.linear.y -= crate::physics::ROUNDED_GRAVITY * STEP;
        let start = self.pose;
        let mut remaining = STEP;
        let mut touching = false;
        for _ in 0..4 {
            let motion = Motion {
                start: self.pose,
                linear: self.linear,
                angular: self.angular,
            };
            let Some(hit) = sweep(motion, self.positions(), terrain, remaining) else {
                self.pose = motion.at(remaining);
                break;
            };
            touching = true;
            remaining -= hit.time;
            self.pose = motion.at(hit.time);
            self.pose.position += hit.normal * SKIN;
            let r = hit.point - self.pose.position;
            let v = self.linear + self.angular.cross(r);
            let inverse = self.world_inverse();
            let mass = self.inverse_mass();
            let bounce = if -v.dot(hit.normal) > 0.35 { 0.17 } else { 0. };
            let j = contact_impulse(
                v,
                hit.normal,
                |d| mass + (inverse * r.cross(d)).cross(r).dot(d),
                bounce,
            );
            self.linear += mass * j;
            self.angular += inverse * r.cross(j);
            if hit.normal.y > 0.6 && v.length() < 1.2 {
                self.linear *= 0.91;
                self.angular *= 0.86;
            }
        }
        let shift = start.position.distance_squared(self.pose.position);
        let rotation = 1. - start.rotation.dot(self.pose.rotation).abs();
        if touching && shift < (STEP * 0.16).powi(2) && rotation < 0.000003 {
            self.still += 1;
        } else {
            self.still = self.still.saturating_sub(2);
        }
        if self.still >= 56 {
            self.linear = Vec3::ZERO;
            self.angular = Vec3::ZERO;
        }
    }
}

fn contact_impulse(
    velocity: Vec3,
    normal: Vec3,
    inverse_mass: impl Fn(Vec3) -> f32,
    bounce: f32,
) -> Vec3 {
    let vn = velocity.dot(normal);
    let jn = -vn.min(0.) * (1. + bounce) / inverse_mass(normal).max(0.0001);
    let tangent = velocity - vn * normal;
    let direction = tangent.normalize_or_zero();
    let jt = (tangent.length() / inverse_mass(direction).max(0.0001)).min(0.48 * jn);
    jn * normal - jt * direction
}

pub(crate) fn pivot_contact_impulse(
    velocity: Vec3,
    normal: Vec3,
    arm: Vec3,
    inverse: Mat3,
    bounce: f32,
) -> Vec3 {
    coupled_contact_impulse(
        velocity,
        normal,
        |impulse| (inverse * arm.cross(impulse)).cross(arm),
        bounce,
    )
}

pub(crate) fn coupled_contact_impulse(
    velocity: Vec3,
    normal: Vec3,
    response: impl Fn(Vec3) -> Vec3,
    bounce: f32,
) -> Vec3 {
    let normal_response = response(normal);
    let normal_inverse_mass = normal_response.dot(normal).max(1e-6);
    let normal_impulse = -velocity.dot(normal).min(0.) * (1. + bounce) / normal_inverse_mass;
    let after_normal = velocity + normal_impulse * normal_response;
    let slip = after_normal - normal * after_normal.dot(normal);
    let tangent = slip.normalize_or_zero();
    let cross_response = normal_response.dot(tangent);
    let coupling = cross_response / normal_inverse_mass;
    let tangent_inverse_mass = response(tangent).dot(tangent) - coupling * cross_response;
    let friction = 0.48;
    let friction_impulse = if tangent_inverse_mass > 1e-6 {
        let limit = friction * normal_impulse / (1. - friction * coupling).max(0.001);
        -(slip.length() / tangent_inverse_mass).min(limit)
    } else {
        0.
    };
    // Compensate for friction's effect on the normal speed. A pinned grip
    // generally couples these directions, even in an otherwise rigid tool.
    normal * (normal_impulse - coupling * friction_impulse) + tangent * friction_impulse
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Bare,
    Layered,
    Lip,
    White,
}

impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bare => "Bare backing",
            Self::Layered => "Layered target",
            Self::Lip => "Offset lip",
            Self::White => "Front color only",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Setup {
    pub head: Rgb,
    pub handle: Rgb,
    pub backing: Rgb,
    pub surface: Rgb,
    pub target: Target,
    pub handle_voxels: i32,
    pub player_strength: f32,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            head: Rgb::GRAY,
            handle: Rgb::BROWN,
            backing: Rgb::GRAY,
            surface: Rgb::WHITE,
            target: Target::Layered,
            handle_voxels: DEFAULT_HANDLE_VOXELS,
            player_strength: 1.,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Ready,
    Windup,
    Drive,
    Follow,
    Recover,
}

#[derive(Default)]
pub struct Stats {
    pub impacts: u32,
    pub broken_tool: u32,
    pub broken_terrain: u32,
    pub removed_terrain: usize,
    pub max_twist: f32,
    pub first_impact_speed: f32,
    pub first_impact_time: f32,
    pub first_impact_energy: f32,
    pub backing_impact_speed: f32,
}

pub struct Lab {
    pub terrain: Lattice,
    pub tool: Lattice,
    pub loose: Vec<Loose>,
    pub pose: Pose,
    pub setup: Setup,
    pub stats: Stats,
    pub bench_changed: bool,
    phase: Phase,
    time: f32,
    swing_time: f32,
    angular: Vec3,
    inverse: Mat3,
    next_id: u64,
}

fn bench_grip(handle_voxels: i32) -> Vec3 {
    // Aim the tapered point through the same region as the handle resizes.
    let point = Vec3::new(0., (handle_voxels - 1) as f32, PICK_POINT_Z as f32) * EDGE;
    let offset = Quat::from_rotation_x(0.8) * point;
    Vec3::new(0.022, 0.135 - offset.y, -0.186 - offset.z)
}

pub(crate) fn pick_head(handle: i32, color: Rgb) -> impl Iterator<Item = Voxel> {
    // Sections along the swing direction. The short rear chisel balances
    // the tapered point, and the full collar wraps the top of the shaft.
    let sections = [
        (0, 0, 1),
        (-1, 1, 1),
        (-1, 2, 1),
        (-1, 2, 1),
        (-1, 2, 1),
        (-1, 1, 1),
        (-1, 1, 1),
        (-1, 0, 1),
        (-1, 0, 0),
        (-1, -1, 0),
    ];
    (-3..=PICK_POINT_Z)
        .zip(sections)
        .flat_map(move |(z, (lo, hi, half_width))| {
            (-half_width..=half_width).flat_map(move |x| {
                (lo..=hi).filter_map(move |y| {
                    // The shaft supplies the voxel inside the collar.
                    (IVec3::new(x, y, z) != IVec3::new(0, -1, 0)).then_some(Voxel {
                        cell: IVec3::new(x, handle + y, z),
                        color,
                        pinned: false,
                    })
                })
            })
        })
}

impl Lab {
    pub fn new(setup: Setup) -> Self {
        let mut tool = Vec::new();
        for y in 0..setup.handle_voxels {
            tool.push(Voxel {
                cell: IVec3::new(0, y, 0),
                color: setup.handle,
                pinned: y == 0,
            });
        }
        tool.extend(pick_head(setup.handle_voxels, setup.head));
        let mut terrain = Vec::new();
        for z in -3..=1 {
            for y in -8..=3 {
                for x in -5i32..=5 {
                    let exists = match setup.target {
                        Target::Bare => z >= -2,
                        Target::Layered => z >= -2 || (x == 0 && y >= 2),
                        Target::White => true,
                        Target::Lip => z >= 0 || (x >= 1 && y >= -1 && y <= 3),
                    };
                    if !exists || (y < -4 && z < 1 && x.abs() != 5) {
                        continue;
                    }
                    let soft = match setup.target {
                        Target::Layered => z == -3,
                        Target::Lip => z < 0,
                        Target::White => true,
                        Target::Bare => false,
                    };
                    terrain.push(Voxel {
                        cell: IVec3::new(x, y, z),
                        color: if soft { setup.surface } else { setup.backing },
                        pinned: y == -8 || z == 1,
                    });
                }
            }
        }
        let tool = Lattice::new(tool);
        let inverse = inertia(tool.voxels.iter().flatten().map(|v| v.center()));
        Self {
            terrain: Lattice::new(terrain),
            tool,
            loose: Vec::new(),
            pose: Pose {
                position: bench_grip(setup.handle_voxels),
                rotation: Quat::from_rotation_x(REST_ANGLE),
            },
            setup,
            stats: Stats::default(),
            phase: Phase::Ready,
            time: 0.,
            swing_time: 0.,
            angular: Vec3::ZERO,
            inverse,
            next_id: 1,
            bench_changed: true,
        }
    }

    pub fn hold(&mut self) {
        if self.phase == Phase::Ready {
            self.phase = Phase::Windup;
        }
    }

    pub fn release(&mut self) {
        if self.phase == Phase::Windup {
            self.phase = Phase::Drive;
            self.time = 0.;
            self.swing_time = 0.;
        }
    }

    pub fn cancel(&mut self) {
        if self.phase != Phase::Ready {
            self.phase = Phase::Recover;
            self.time = 0.;
        }
    }

    fn spawn(&mut self, voxels: Vec<Voxel>, source: Pose, angular: Vec3, velocity: Vec3) {
        let center = voxels.iter().map(|v| v.center()).sum::<Vec3>() / voxels.len() as f32;
        let radius = voxels
            .iter()
            .map(|v| (v.center() - center).length())
            .fold(0., f32::max)
            + EDGE * 0.867;
        let inverse = inertia(voxels.iter().map(|v| v.center() - center));
        self.loose.push(Loose {
            id: self.next_id,
            voxels,
            pose: Pose {
                position: source.transform(center),
                rotation: source.rotation,
            },
            local_center: center,
            linear: velocity + angular.cross(source.rotation * center),
            angular,
            inverse,
            radius,
            still: 0,
        });
        self.next_id += 1;
    }

    fn swing(&mut self) {
        use Phase::*;
        self.time += STEP;
        let drive_time = 1.80
            * (self.setup.handle_voxels as f32 / DEFAULT_HANDLE_VOXELS as f32).max(1.)
            / self.setup.player_strength.sqrt().min(1.);
        match self.phase {
            Ready => return,
            Drive if self.time > drive_time => {
                self.phase = Follow;
                self.time = 0.;
            }
            Follow if self.time > 0.18 => {
                self.phase = Recover;
                self.time = 0.;
            }
            Recover if self.time > 0.60 => {
                self.phase = Ready;
                self.angular = Vec3::ZERO;
                return;
            }
            _ => {}
        }
        let drive = self.phase == Drive;
        if drive || self.phase == Follow {
            self.swing_time += STEP;
        }
        let target = match self.phase {
            Windup => -0.95,
            Drive => 1.64,
            _ => REST_ANGLE,
        };
        let error =
            (Quat::from_rotation_x(target) * self.pose.rotation.conjugate()).to_scaled_axis();
        let accel = if drive {
            let basis = Mat3::from_quat(self.pose.rotation);
            let strength = self.setup.player_strength;
            let torque =
                (error * (31. * strength) - self.angular * 0.35).clamp_length_max(38. * strength);
            basis * self.inverse * basis.transpose() * torque
        } else if self.phase == Follow {
            // Let the remaining angular momentum carry through a cut.
            -self.angular * 3.
        } else {
            error * 75. - self.angular * 15.
        };
        self.angular = (self.angular + accel * STEP).clamp_length_max(match self.phase {
            Drive | Follow => 36.,
            _ => 5.,
        });

        let mut remaining = STEP;
        for _ in 0..4 {
            let motion = Motion {
                start: self.pose,
                linear: Vec3::ZERO,
                angular: self.angular,
            };
            let points = self
                .tool
                .surface
                .iter()
                .map(|&i| (i, self.tool.voxels[i].unwrap().center()));
            let Some(hit) = sweep(motion, points, &self.terrain, remaining) else {
                self.pose = motion.at(remaining);
                break;
            };
            self.pose = motion.at(hit.time);
            remaining -= hit.time;
            let r = hit.point - self.pose.position;
            let velocity = self.angular.cross(r);
            let orientation = Mat3::from_quat(self.pose.rotation);
            let inverse = orientation * self.inverse * orientation.transpose();
            let impact_impulse =
                |bounce| pivot_contact_impulse(velocity, hit.normal, r, inverse, bounce);
            let impulse = impact_impulse(0.);
            let angular_change = inverse * r.cross(impulse);
            let active = matches!(self.phase, Drive | Follow);
            if active && -velocity.dot(hit.normal) > 0.055 {
                let first_impact = self.stats.impacts == 0;
                self.stats.impacts += 1;
                if hit.target.is_some_and(|i| {
                    self.terrain.voxels[i].is_some_and(|v| v.color == self.setup.backing)
                }) {
                    self.stats.backing_impact_speed =
                        self.stats.backing_impact_speed.max(velocity.length());
                }
                if self.phase == Drive {
                    self.phase = Follow;
                    self.time = 0.;
                }
                // A single elastic contact duration converts impulse to a
                // load estimate. It is independent of frame and physics ticks.
                let load = impulse / IMPACT_DURATION;
                // Spend only the rotational kinetic energy this contact can
                // remove. Normal and friction impulses are coupled at the grip.
                let tensor = inverse.inverse();
                let kinetic_energy = |angular: Vec3| 0.5 * angular.dot(tensor * angular);
                let before = kinetic_energy(self.angular);
                if first_impact {
                    self.stats.first_impact_speed = velocity.length();
                    self.stats.first_impact_time = self.swing_time - remaining;
                    self.stats.first_impact_energy = before;
                }
                let mut work = (before - kinetic_energy(self.angular + angular_change)).max(0.);
                let initial_work = work;
                let ground = hit
                    .target
                    .map(|i| self.terrain.fracture(i, hit.point, -load, &mut work))
                    .unwrap_or_default();
                let local = self.pose.rotation.conjugate();
                let tool = self
                    .tool
                    .fracture(hit.moving, local * r, local * load, &mut work);
                self.stats.broken_tool += tool.faces;
                self.stats.broken_terrain += ground.faces;
                let removed = ground.loose.iter().map(Vec::len).sum::<usize>();
                self.stats.removed_terrain += removed;
                if removed > 0 {
                    self.bench_changed = true;
                    for chunk in &mut self.loose {
                        chunk.still = 0;
                    }
                }
                let passage = hit.target.is_some_and(|i| self.terrain.voxels[i].is_none())
                    || self.tool.voxels[hit.moving].is_none();
                let mass = ground.loose.iter().map(Vec::len).sum::<usize>() as f32 * VOXEL_MASS;
                let transfer = if mass > 0. {
                    let momentum =
                        (-impulse * 0.34).clamp_length_max((2. * mass * work * 0.4).sqrt());
                    momentum / mass
                } else {
                    Vec3::ZERO
                };
                if passage {
                    let loss = initial_work - work + 0.5 * mass * transfer.length_squared();
                    // Apply part of the contact impulse so glancing hits still
                    // carry angular momentum into the rest of the swing.
                    let fraction = 1. - (1. - loss / initial_work.max(0.001)).clamp(0., 1.).sqrt();
                    self.angular += angular_change * fraction;
                    let after = kinetic_energy(self.angular);
                    self.angular *= ((before - loss).max(0.) / after.max(0.001)).min(1.).sqrt();
                } else {
                    self.angular += if initial_work > work {
                        angular_change
                    } else {
                        inverse * r.cross(impact_impulse(0.13))
                    };
                }
                for chunk in ground.loose {
                    self.spawn(chunk, Pose::IDENTITY, Vec3::ZERO, transfer);
                }
                if !tool.loose.is_empty() {
                    let source = self.pose;
                    let angular = self.angular;
                    for chunk in tool.loose {
                        self.spawn(chunk, source, angular, Vec3::ZERO);
                    }
                    self.inverse = inertia(self.tool.voxels.iter().flatten().map(|v| v.center()));
                }
                if passage {
                    continue;
                }
            } else {
                self.angular += angular_change;
            }
            // Keep the pose at the last valid contact when the next segment
            // would repeatedly hit the same occupied face at time zero.
            if hit.time < 0.000005 {
                break;
            }
        }
        let axis = self.pose.rotation * Vec3::Y;
        self.stats.max_twist = self.stats.max_twist.max(self.angular.dot(axis).abs());
    }

    fn loose_collisions(&mut self) {
        for i in 0..self.loose.len() {
            let (earlier, later) = self.loose.split_at_mut(i);
            let a = &mut later[0];
            for b in earlier {
                if (a.still >= 56 && b.still >= 56)
                    || a.pose.position.distance_squared(b.pose.position)
                        > (a.radius + b.radius).powi(2)
                {
                    continue;
                }
                let minimum = a
                    .positions()
                    .flat_map(|(_, p)| b.positions().map(move |(_, q)| (p, q)))
                    .filter_map(|(p, q)| {
                        let pa = a.pose.transform(p);
                        let pb = b.pose.transform(q);
                        if pa.distance_squared(pb) > 3. * EDGE * EDGE {
                            return None;
                        }
                        let (gap, n) = separation(
                            pa,
                            Mat3::from_quat(a.pose.rotation),
                            pb,
                            Mat3::from_quat(b.pose.rotation),
                        );
                        (gap < 0.).then_some((gap, n, (pa + pb) * 0.5))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((gap, normal, point)) = minimum else {
                    continue;
                };
                let ra = point - a.pose.position;
                let rb = point - b.pose.position;
                let v = a.linear + a.angular.cross(ra) - b.linear - b.angular.cross(rb);
                let ia = a.world_inverse();
                let ib = b.world_inverse();
                let ma = a.inverse_mass();
                let mb = b.inverse_mass();
                let impulse = contact_impulse(
                    v,
                    normal,
                    |d| {
                        ma + mb
                            + ((ia * ra.cross(d)).cross(ra) + (ib * rb.cross(d)).cross(rb)).dot(d)
                    },
                    0.08,
                );
                a.linear += ma * impulse;
                b.linear -= mb * impulse;
                a.angular += ia * ra.cross(impulse);
                b.angular -= ib * rb.cross(impulse);
                if impulse.length() > 0.12 {
                    a.still = 0;
                    b.still = 0;
                }
                let correction = ((-gap - SKIN).max(0.) * 0.45 / (ma + mb)) * normal;
                a.pose.position += ma * correction;
                b.pose.position -= mb * correction;
            }
        }
    }

    pub fn tick(&mut self) {
        for body in &mut self.loose {
            body.advance(&self.terrain);
        }
        self.loose_collisions();
        self.swing();
    }

    pub fn resting(&self) -> usize {
        self.loose.iter().filter(|body| body.still >= 56).count()
    }

    pub fn tool_mass(&self) -> f32 {
        self.tool.cells.len() as f32 * VOXEL_MASS
    }

    pub fn voxel_count(&self) -> usize {
        self.terrain.voxels.iter().flatten().count()
            + self.tool.voxels.iter().flatten().count()
            + self
                .loose
                .iter()
                .map(|body| body.voxels.len())
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grip_compliance_preserves_the_effect_of_a_weak_shaft() {
        let strike = |handle| {
            let mut tool = Lab::new(Setup {
                head: Rgb::RED,
                handle,
                ..Setup::default()
            })
            .tool;
            let tip = IVec3::new(0, DEFAULT_HANDLE_VOXELS - 1, PICK_POINT_Z);
            let at = tool.index(tip).unwrap();
            let mut work = 100.;
            tool.fracture_tool(at, tip.as_vec3() * EDGE, -Vec3::Z * 5500., &mut work)
        };
        assert_eq!(strike(Rgb::RED).faces, 0);
        assert!(!strike(Rgb::WHITE).loose.is_empty());
    }

    fn bank(color: Rgb) -> Lattice {
        let mut voxels = Vec::new();
        for x in -3..=3 {
            for y in -3..=3 {
                for z in 0..=3 {
                    let cell = IVec3::new(x, y, z);
                    voxels.push(Voxel {
                        cell,
                        pinned: cell.abs().max_element() == 3,
                        color,
                    });
                }
            }
        }
        Lattice::new(voxels)
    }

    #[test]
    fn point_strike_releases_a_connected_chip_and_pays_for_each_new_face() {
        let stone = Rgb([160, 164, 168]);
        let mut wall = bank(stone);
        let before = wall.cells.len();
        let at = wall.index(IVec3::ZERO).unwrap();
        let mut work = 120.;
        let hit = wall.fracture_pick(at, -Vec3::Z * EDGE * 0.5, Vec3::Z * 3500., &mut work, EDGE);
        assert_eq!(hit.loose.len(), 1);
        let chip = &hit.loose[0];
        assert!(chip.len() > 10);
        assert_eq!(wall.cells.len() + chip.len(), before);
        assert!(chip.iter().all(|v| v.color == stone && !v.pinned));
        assert!(chip.iter().any(|v| v.cell == IVec3::ZERO));
        assert!(chip.iter().any(|v| v.cell.z > 0));
        assert!(hit
            .severed
            .iter()
            .all(|[a, b]| wall.cells.contains_key(a) != wall.cells.contains_key(b)));
        let cost = hit.faces as f32 * stone.strength() * PICK_TRAVEL;
        assert!((120. - work - cost).abs() < 0.001);
        assert!(work > 0.);
    }

    #[test]
    fn open_cracks_grow_the_chip_without_charging_the_same_face_twice() {
        let strike = |cracks: &[[IVec3; 2]]| {
            let mut wall = bank(Rgb([160, 164, 168]));
            wall.apply_cracks(|face| cracks.contains(&face));
            let at = wall.index(IVec3::ZERO).unwrap();
            let mut work = 120.;
            let hit =
                wall.fracture_pick(at, -Vec3::Z * EDGE * 0.5, Vec3::Z * 3500., &mut work, EDGE);
            (hit, work)
        };
        let (fresh, fresh_work) = strike(&[]);
        let cracks = &fresh.severed[..fresh.severed.len() / 4];
        let (damaged, remaining) = strike(cracks);
        assert!(damaged.loose.iter().flatten().count() > fresh.loose.iter().flatten().count());
        assert!(damaged.severed.iter().all(|face| !cracks.contains(face)));
        assert!(remaining > fresh_work);
    }

    #[test]
    fn insufficient_energy_or_reinforced_backing_resists_point_strike() {
        for (color, mut work) in [(Rgb([160, 164, 168]), 0.01), (Rgb::RED, 120.)] {
            let mut wall = bank(color);
            let at = wall.index(IVec3::ZERO).unwrap();
            let initial = work;
            let hit =
                wall.fracture_pick(at, -Vec3::Z * EDGE * 0.5, Vec3::Z * 3500., &mut work, EDGE);
            assert_eq!(hit.faces, 0);
            assert_eq!(work, initial);
            assert!(hit.loose.is_empty());
        }
    }

    fn run_swing(setup: Setup, windup_ticks: usize) -> Lab {
        let mut lab = Lab::new(setup);
        let count = lab.voxel_count();
        lab.hold();
        for _ in 0..windup_ticks {
            lab.tick();
        }
        lab.release();
        for _ in 0..720 {
            lab.tick();
        }
        assert_eq!(lab.voxel_count(), count);
        lab
    }

    #[test]
    fn strength_uses_base_color_and_mixed_face_ratings_are_symmetric() {
        let voxel = |x, color| Voxel {
            cell: IVec3::new(x, 0, 0),
            color,
            pinned: false,
        };
        let gray = Rgb::GRAY.strength();
        let white = Rgb::WHITE.strength();
        assert!(gray > white);
        assert!(Rgb([175, 175, 175]).strength() < gray);
        assert!(Rgb([175, 175, 175]).strength() > white);
        let a = Lattice::new(vec![voxel(0, Rgb::GRAY), voxel(1, Rgb::WHITE)]);
        let b = Lattice::new(vec![voxel(0, Rgb::WHITE), voxel(1, Rgb::GRAY)]);
        assert_eq!(a.bonds[0].rating, white);
        assert_eq!(a.bonds[0].rating, b.bonds[0].rating);
    }

    #[test]
    fn white_pick_chips_against_gray_without_detaching_target_voxels() {
        let weak = run_swing(
            Setup {
                head: Rgb::WHITE,
                handle: Rgb::WHITE,
                target: Target::Bare,
                ..Setup::default()
            },
            100,
        );
        let strong = run_swing(
            Setup {
                head: Rgb::GRAY,
                handle: Rgb::GRAY,
                target: Target::Bare,
                ..Setup::default()
            },
            100,
        );
        assert!(weak.stats.broken_tool > strong.stats.broken_tool);
        assert_eq!(weak.stats.removed_terrain, 0);
        assert!(weak
            .loose
            .iter()
            .flat_map(|body| &body.voxels)
            .all(|voxel| voxel.color == Rgb::WHITE));
    }

    #[test]
    fn pale_facing_takes_energy_out_before_the_backing_hit() {
        let bare = run_swing(
            Setup {
                target: Target::Bare,
                handle_voxels: *HANDLE_VOXELS.start(),
                ..Setup::default()
            },
            100,
        );
        let layered = run_swing(
            Setup {
                handle_voxels: bare.setup.handle_voxels,
                ..Setup::default()
            },
            100,
        );
        assert!(layered.stats.backing_impact_speed > 0.);
        assert!(layered.stats.backing_impact_speed < bare.stats.backing_impact_speed);
        assert_eq!(layered.stats.broken_tool, 0);
        assert!(layered.stats.removed_terrain > 0);
        assert!(layered
            .loose
            .iter()
            .flat_map(|body| &body.voxels)
            .all(|voxel| voxel.color == Rgb::WHITE));
    }

    #[test]
    fn off_center_contact_twists_and_settled_fragments_keep_their_owners() {
        let mut lab = run_swing(
            Setup {
                target: Target::Lip,
                ..Setup::default()
            },
            100,
        );
        assert!(lab.stats.max_twist > 0.025);
        assert!(lab.stats.removed_terrain > 0);
        let mut positions = Vec::new();
        for chunk in lab.loose.iter().filter(|body| body.still >= 56) {
            positions.push((chunk.id, chunk.pose.position));
        }
        assert!(!positions.is_empty());
        for _ in 0..600 {
            lab.tick();
        }
        for (id, position) in positions {
            let piece = lab.loose.iter().find(|body| body.id == id).unwrap();
            assert!(piece.pose.position.distance(position) < EDGE);
        }
        assert!(lab.loose.iter().all(|piece| !piece.voxels.is_empty()));
    }

    #[test]
    fn short_press_drives_a_slower_contact_than_full_windup() {
        let quick = run_swing(Setup::default(), 3);
        let long = run_swing(Setup::default(), 100);
        assert!(quick.stats.first_impact_speed > 0.);
        assert!(quick.stats.first_impact_speed < long.stats.first_impact_speed);
    }

    #[test]
    fn shorter_and_longer_handles_change_inertia_and_reach_the_test_target() {
        let short = Setup {
            handle_voxels: *HANDLE_VOXELS.start(),
            ..Setup::default()
        };
        let long = Setup {
            handle_voxels: *HANDLE_VOXELS.end(),
            ..Setup::default()
        };
        let short_tool = Lab::new(short);
        let long_tool = Lab::new(long);
        assert_eq!(
            short_tool.tool.cells.len(),
            short.handle_voxels as usize + pick_head(short.handle_voxels, short.head).count()
        );
        assert_eq!(
            long_tool.tool.cells.len(),
            long.handle_voxels as usize + pick_head(long.handle_voxels, long.head).count()
        );
        assert!(long_tool.inverse.x_axis.x < short_tool.inverse.x_axis.x);
        assert!(run_swing(short, 100).stats.removed_terrain > 0);
        assert!(run_swing(long, 100).stats.removed_terrain > 0);
    }

    #[test]
    fn full_windup_reaches_the_target_with_human_scale_mass_and_tempo() {
        let setup = Setup {
            target: Target::Bare,
            head: Rgb::RED,
            handle: Rgb::RED,
            ..Setup::default()
        };
        assert!((3. ..5.).contains(&Lab::new(setup).tool_mass()));
        let normal = run_swing(setup, 100);
        let hard = run_swing(
            Setup {
                player_strength: 3.,
                ..setup
            },
            100,
        );
        assert!((6. ..9.).contains(&normal.stats.first_impact_speed));
        assert!((0.25..0.50).contains(&normal.stats.first_impact_time));
        assert!((10. ..13.).contains(&hard.stats.first_impact_speed));
        assert!(hard.stats.first_impact_time < normal.stats.first_impact_time);
        assert!(hard.stats.first_impact_energy > normal.stats.first_impact_energy);
    }

    #[test]
    fn player_strength_changes_contact_speed_without_changing_voxel_strengths() {
        let weak = run_swing(
            Setup {
                player_strength: *PLAYER_STRENGTH.start(),
                ..Setup::default()
            },
            100,
        );
        let strong = run_swing(
            Setup {
                player_strength: *PLAYER_STRENGTH.end(),
                ..Setup::default()
            },
            100,
        );
        assert!(weak.stats.first_impact_speed > 0.);
        assert!(strong.stats.first_impact_speed > weak.stats.first_impact_speed);
        assert_eq!(weak.tool.bonds[0].rating, strong.tool.bonds[0].rating);
    }

    #[test]
    fn tapered_red_pick_chips_full_gray_and_red_walls() {
        for (backing, player_strength) in [(Rgb::GRAY, 2.), (Rgb::RED, 3.)] {
            let lab = run_swing(
                Setup {
                    target: Target::Bare,
                    head: Rgb::RED,
                    handle: Rgb::RED,
                    backing,
                    player_strength,
                    ..Setup::default()
                },
                100,
            );
            assert!(lab.stats.removed_terrain > 0, "backing {backing:?}");
            assert!(lab.stats.broken_terrain > 1);
            assert_eq!(lab.stats.broken_tool, 0);
        }
    }

    #[test]
    fn pinned_swing_contact_dissipates_energy_for_nearly_aligned_hits() {
        let arm = Vec3::new(0.015, 0.028, 0.68);
        let inverse = Mat3::from_diagonal(Vec3::new(0.3, 7.5, 0.28));
        let angular = Vec3::X * 9.;
        let normal = Vec3::NEG_Z;
        let velocity = angular.cross(arm);
        let impulse = pivot_contact_impulse(velocity, normal, arm, inverse, 0.);
        let after = angular + inverse * arm.cross(impulse);
        assert!(after.cross(arm).dot(normal).abs() < 0.001);
        assert!(after.dot(inverse.inverse() * after) < angular.dot(inverse.inverse() * angular));
    }

    #[test]
    fn swept_cube_hits_a_one_voxel_obstacle_between_endpoints() {
        let motion = Motion {
            start: Pose {
                position: -Vec3::Z,
                rotation: Quat::IDENTITY,
            },
            linear: Vec3::Z * 400.,
            angular: Vec3::X * 5.,
        };
        let (time, normal, _) =
            sweep_cube(motion, Vec3::ZERO, Vec3::ZERO, Quat::IDENTITY, 0.005).unwrap();
        assert!((0.002..0.0025).contains(&time));
        assert!(normal.dot(Vec3::NEG_Z) > 0.9);
    }
}
