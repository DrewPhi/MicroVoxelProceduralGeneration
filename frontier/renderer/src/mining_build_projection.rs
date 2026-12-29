//! Project only the faces looking toward the eye. A cut is deliberately
//! translucent so that the existing wall remains visible inside the tool.
use super::*;
use glam::{Mat4, Vec4};

const NEAR: f32 = 0.025;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct View {
    eye: DVec3,
    matrix: Mat4,
}

impl View {
    pub fn new(camera: Camera, aspect: f32) -> Self {
        Self {
            eye: camera.position,
            matrix: camera.matrix(camera.position, aspect),
        }
    }

    pub fn clip(&self, p: DVec3) -> Vec4 {
        self.matrix * (p - self.eye).as_vec3().extend(1.)
    }

    pub fn project(&self, p: DVec3) -> Option<[f32; 2]> {
        let c = self.clip(p);
        (c.w >= NEAR).then(|| [c.x / c.w, c.y / c.w])
    }

    fn corners(&self, b: solid::Bounds) -> [Vec4; 8] {
        let source = b.corners();
        std::array::from_fn(|i| {
            let sign = |m: usize| if i & m == 0 { -1. } else { 1. };
            self.clip(center(source[i]) + DVec3::new(sign(1), sign(2), sign(4)) * voxel_size() * 0.5)
        })
    }

    pub fn faces(&self, b: solid::Bounds, exposed: u8, mut emit: impl FnMut(Face)) {
        let lo = center(b.min) - DVec3::splat(voxel_size() * 0.5);
        let hi = center(b.max) + DVec3::splat(voxel_size() * 0.5);
        let inside = self.eye.cmpge(lo).all() && self.eye.cmple(hi).all();
        let mut corners = None;
        for (axis, low, high) in [
            (0, [0, 2, 6, 4], [1, 5, 7, 3]),
            (1, [0, 4, 5, 1], [2, 3, 7, 6]),
            (2, [0, 1, 3, 2], [4, 6, 7, 5]),
        ] {
            for (face, visible, bit) in [
                (low, self.eye[axis] < lo[axis], axis * 2 + 1),
                (high, self.eye[axis] > hi[axis], axis * 2),
            ] {
                if exposed & (1 << bit) == 0 || (!visible && !inside) {
                    continue;
                }
                let points = corners.get_or_insert_with(|| self.corners(b));
                if let Some(face) = Face::clip(face.map(|i| points[i])) {
                    emit(face);
                }
            }
        }
    }
}

pub(super) struct Face {
    // Projected x, y and reciprocal depth for screen-space interpolation.
    points: [Vec3; 5],
    count: usize,
}

impl Face {
    pub fn clip(quad: [Vec4; 4]) -> Option<Self> {
        // Intersecting the near plane can turn a quad into a pentagon.
        let mut face = Self {
            points: [Vec3::ZERO; 5],
            count: 0,
        };
        let mut push = |p: Vec4| {
            face.points[face.count] = Vec3::new(p.x, p.y, 1.) / p.w;
            face.count += 1;
        };
        let mut a = quad[3];
        for b in quad {
            if (a.w < NEAR) != (b.w < NEAR) {
                push(a.lerp(b, (NEAR - a.w) / (b.w - a.w)));
            }
            if b.w >= NEAR {
                push(b);
            }
            a = b;
        }
        if face.count < 3 {
            return None;
        }
        let points = &mut face.points[..face.count];
        if (0..2).any(|axis| points.iter().all(|p| p[axis] < -1.) || points.iter().all(|p| p[axis] > 1.)) {
            return None;
        }
        // egui expects clockwise in screen space after the Y flip.
        let mut last = points[points.len() - 1];
        let mut twice_area = 0.;
        for &p in points.iter() {
            twice_area += last.x * p.y - p.x * last.y;
            last = p;
        }
        if twice_area.abs() < 1e-10 || !twice_area.is_finite() {
            return None;
        }
        if twice_area > 0. {
            points.reverse()
        }
        Some(face)
    }

    pub fn vertices(&self) -> &[Vec3] {
        &self.points[..self.count]
    }
}

// A checkerboard can yield thousands of tiny boxes. Rasterize their exact
// projected polygons into one bounded mask instead of tessellating a UI
// shape per cell. Depth comes solely from this frame's ghost geometry.
const SIDE: usize = 256;
pub(super) struct Mask {
    lo: glam::Vec2,
    hi: glam::Vec2,
    image: Arc<egui::ColorImage>,
    depth: Vec<f32>,
}

impl Mask {
    pub fn new(view: &View, b: solid::Bounds) -> Option<Self> {
        let mut lo = glam::Vec2::ONE;
        let mut hi = -lo;
        for p in view.corners(b) {
            if p.w < NEAR {
                lo = -glam::Vec2::ONE;
                hi = glam::Vec2::ONE;
                break;
            }
            let xy = glam::Vec2::new(p.x, p.y) / p.w;
            lo = lo.min(xy);
            hi = hi.max(xy);
        }
        lo = lo.max(-glam::Vec2::ONE);
        hi = hi.min(glam::Vec2::ONE);
        if (hi - lo).min_element() <= 0. {
            return None;
        }
        let size = (hi - lo)
            .to_array()
            .map(|d| (d * 720.).ceil().clamp(1., SIDE as f32) as usize);
        Some(Self {
            lo,
            hi,
            image: Arc::new(egui::ColorImage::new(size, Color32::TRANSPARENT)),
            depth: vec![0.; size[0] * size[1]],
        })
    }

    pub fn paint(&mut self, face: &Face, color: Color32) {
        let img = Arc::get_mut(&mut self.image).unwrap();
        let [width, height] = img.size;
        let s = self.hi - self.lo;
        let mut pixels = [Vec3::ZERO; 5];
        let polygon = &mut pixels[..face.count];
        let mut lo = height as f32;
        let mut hi = 0f32;
        for (q, p) in polygon.iter_mut().zip(face.vertices()) {
            *q = Vec3::new(
                (p.x - self.lo.x) * width as f32 / s.x - 0.5,
                (self.hi.y - p.y) * height as f32 / s.y - 0.5,
                p.z,
            );
            lo = lo.min(q.y);
            hi = hi.max(q.y);
        }
        for j in (lo.ceil() as usize)..(hi.ceil() as usize).min(height) {
            let y = j as f32;
            let mut a = polygon[polygon.len() - 1];
            let mut left = Vec3::splat(f32::INFINITY);
            let mut right = -left;
            for &b in polygon.iter() {
                if (a.y > y) != (b.y > y) {
                    let p = a.lerp(b, (y - a.y) / (b.y - a.y));
                    if p.x < left.x {
                        left = p
                    }
                    if p.x > right.x {
                        right = p
                    }
                }
                a = b;
            }
            for i in (left.x.ceil() as usize)..(right.x.ceil() as usize).min(width) {
                let z = left.z + (right.z - left.z) * ((i as f32 - left.x) / (right.x - left.x));
                let k = i + width * j;
                if z > self.depth[k] {
                    self.depth[k] = z;
                    img.pixels[k] = color;
                }
            }
        }
    }

    pub fn draw(&self, painter: &Painter, screen: Rect) {
        let ctx = painter.ctx();
        let id = egui::Id::new("native blueprint mask");
        type Cached = (egui::TextureHandle, std::sync::Weak<egui::ColorImage>);
        let prior = ctx.data(|d| d.get_temp::<Cached>(id));
        let options = egui::TextureOptions::NEAREST;
        let (mut texture, previous) = prior.unwrap_or_else(|| {
            let t = ctx.load_texture(
                "Native blueprint",
                egui::ColorImage::new([SIDE; 2], Color32::TRANSPARENT),
                options,
            );
            (t, std::sync::Weak::new())
        });
        let current = Arc::downgrade(&self.image);
        if !current.ptr_eq(&previous) {
            texture.set_partial([0, 0], self.image.clone(), options);
            ctx.data_mut(|d| d.insert_temp(id, (texture.clone(), current)));
        }
        let corner =
            |p: glam::Vec2| screen.center() + Vec2::new(p.x * screen.width(), -p.y * screen.height()) * 0.5;
        let uv = self.image.size.map(|n| n as f32 / SIDE as f32);
        painter.image(
            texture.id(),
            Rect::from_two_pos(corner(self.lo), corner(self.hi)),
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(uv[0], uv[1])),
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(x: f32, half: f32, d: f32) -> [Vec4; 4] {
        [(-1., -1.), (-1., 1.), (1., 1.), (1., -1.)]
            .map(|(i, j)| Vec4::new((x + i * half) * d, j * half * d, 0., d))
    }

    #[test]
    fn highlands_camera_build_projection_keeps_crossing_faces_and_rejects_hidden_ones() {
        let mut crossing = quad(0., 0.2, 1.);
        crossing[0].w = -0.05;
        let face = Face::clip(crossing).unwrap();
        assert_eq!(face.vertices().len(), 5);
        assert!(face.vertices().iter().all(|p| p.is_finite() && p.z > 0.));
        assert!(Face::clip(quad(0., 0.5, -1.)).is_none());
        assert!(Face::clip(quad(2., 0.5, 1.)).is_none());
        let p = Cell::default();
        let bounds = solid::Bounds { min: p, max: p };
        let point = center(p);
        let mut camera = Camera::fixture();
        for (offset, expected) in [(DVec3::Y, 1), (DVec3::ONE, 3)] {
            camera.set_explicit_pose(Some((point + offset).to_array()), Some(point.to_array()));
            let mut count = 0;
            View::new(camera, 1.).faces(bounds, u8::MAX, |_| count += 1);
            assert_eq!(count, expected);
        }
    }

    #[test]
    fn highlands_camera_build_projection_tracks_field_glasses() {
        let camera = Camera { yaw: 0., pitch: 0., ..Camera::fixture() };
        let near = camera.position + DVec3::Z * 3. + DVec3::X * voxel_size();
        let base = View::new(camera, 1.);
        let mut lens = crate::mining::WildlifeLens::default();
        lens.update(true, 1.);
        let zoom = View::new(lens.view(camera), 1.);
        assert!(base != zoom, "the stamp cache must reproject when the lens changes");
        let expected = base.project(near).unwrap()[0] * lens.magnification();
        assert!((zoom.project(near).unwrap()[0] - expected).abs() < 1e-5);
    }

    #[test]
    fn highlands_camera_build_projection_mask_preserves_nearest_material_and_air() {
        let cell = Cell::default();
        let bounds = solid::Bounds { min: cell, max: cell };
        let view = View {
            eye: center(cell),
            matrix: Mat4::IDENTITY,
        };
        let mut mask = Mask::new(&view, bounds).unwrap();
        assert!(mask.image.pixels.len() <= SIDE * SIDE);
        let half = voxel_size() as f32 * 0.1;
        let face = |x, d| Face::clip(quad(x, half, d)).unwrap();
        mask.paint(&face(-2. * half, 1.), Color32::RED);
        mask.paint(&face(-2. * half, 2.), Color32::GREEN);
        mask.paint(&face(2. * half, 1.), Color32::BLUE);
        assert!(mask.image.pixels.contains(&Color32::RED));
        assert!(mask.image.pixels.contains(&Color32::BLUE));
        assert!(!mask.image.pixels.contains(&Color32::GREEN));
        let [w, h] = mask.image.size;
        assert_eq!(mask.image.pixels[w * (h / 2) + w / 2], Color32::TRANSPARENT);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                mask.draw(&ctx.debug_painter(), ctx.screen_rect());
            });
            assert!(!output.shapes.is_empty());
        }
    }
}
