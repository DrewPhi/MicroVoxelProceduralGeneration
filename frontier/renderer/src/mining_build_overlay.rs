//! Translucent selection and bottom-aligned controls. Stamps use the
//! same sparse material boxes for visibility, clearance and placement.
use super::solid::Mode;
use super::*;
use egui::{Color32, FontId, Painter, Rect, Shape, Stroke, Vec2};

#[path = "mining_build_projection.rs"]
mod projection;
use projection::{Face, Mask, View};

#[derive(Default)]
pub(super) struct StampCache(std::sync::Mutex<Option<(View, solid::Bounds, bool, Arc<Mask>)>>);

#[derive(Default)]
pub(in crate::mining) struct BuildOverlay {
    message: String,
    keys: String,
    faces: Vec<(Face, Color32)>,
    mask: Option<Arc<Mask>>,
    first: Option<[f32; 2]>,
    mode: Option<Mode>,
    blocked: bool,
}

impl Build {
    pub(in crate::mining) fn overlay(&self, camera: Camera, aspect: f32) -> BuildOverlay {
        if matches!(self, Self::Off) {
            return BuildOverlay::default();
        }
        let view = View::new(camera, aspect);
        let mut overlay = BuildOverlay::default();
        match self {
            Self::Off => unreachable!(),
            Self::Deck { message, cells } => {
                overlay.message.clone_from(message);
                for &cell in cells {
                    let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
                    let face = corners.map(|(u, v)| {
                        view.clip(center(cell) + DVec3::new(u, 1.01, v) * voxel_size() * 0.5)
                    });
                    if let Some(face) = Face::clip(face) {
                        overlay.faces.push((face, Color32::TRANSPARENT));
                    }
                }
            }
            Self::Solid(tool) => {
                overlay.mode = Some(tool.mode);
                overlay.blocked = tool.error.is_some();
                let action = match (tool.first(), tool.mode) {
                    (_, Mode::Stamp) => "K stamp",
                    (None, _) => "K set first corner",
                    (_, Mode::Copy) => "K copy",
                    (_, Mode::Cut) => "K cut",
                    (_, Mode::Fill) => "K place",
                };
                let hint = tool.error.unwrap_or(action);
                let shape = if tool.beam { "Beam" } else { "Box" };
                let mut info = match tool.mode {
                    Mode::Fill => format!("{:?} {shape}", tool.material),
                    Mode::Cut => format!("Cut {shape}"),
                    Mode::Copy => "Copy placed solids".into(),
                    Mode::Stamp => format!("Stamp {}°", tool.rotation()),
                };
                if tool.mode != Mode::Stamp {
                    info.push_str(&format!("   ·   Depth {}", tool.layers));
                }
                if let Some(bounds) = tool.ghost {
                    // A hidden first corner invalidates the whole projection.
                    overlay.first = tool.first().and_then(|c| view.project(center(c)));
                    let [x, y, z] = bounds.dimensions();
                    info.push_str(&format!("   ·   {x} × {y} × {z}"));
                    if let Some(count) = tool.affected() {
                        info.push_str(&format!("   ·   {count} cells"));
                    }
                    if tool.mode == Mode::Stamp {
                        overlay.stamp(&view, bounds, tool);
                    } else {
                        let tint = overlay.fill(tool.material);
                        view.faces(bounds, u8::MAX, |face| overlay.faces.push((face, tint)));
                    }
                }
                let keys = match tool.mode {
                    Mode::Stamp => ", / . rotate   ·   C copy again   ·   Backspace return",
                    Mode::Copy => "− / = depth   ·   Backspace reset   ·   C return   ·   1–7 build",
                    _ => "1–7 material   ·   8 cut/fill   ·   9 beam/box   ·   − / = depth   ·   U bore 7×7",
                };
                let clipboard = match tool.mode {
                    Mode::Stamp | Mode::Copy => "",
                    _ if tool.has_blueprint() => "   ·   C recall   ·   Backspace reset",
                    _ => "   ·   C copy   ·   Backspace reset",
                };
                overlay.message = format!("{info}   ·   {hint}");
                overlay.keys = format!("{keys}{clipboard}   ·   0 exit\n{}", tool.library_hint());
                if let Some(feedback) = tool.feedback() {
                    overlay.keys.push_str("   ·   ");
                    overlay.keys.push_str(feedback);
                }
            }
        }
        overlay
    }
}

impl BuildOverlay {
    fn stamp(&mut self, view: &View, bounds: solid::Bounds, tool: &solid::Tool) {
        if tool.stamp_parts().nth(96).is_some() {
            let mut cache = tool.projection.0.lock().unwrap();
            if let Some((camera, region, blocked, image)) = cache.as_ref() {
                if camera == view && *region == bounds && *blocked == self.blocked {
                    self.mask = Some(image.clone());
                    return;
                }
            }
            let Some(mut mask) = Mask::new(view, bounds) else {
                return;
            };
            for (part, material, exposed) in tool.stamp_parts() {
                let tint = self.fill(material);
                view.faces(part, exposed, |face| mask.paint(&face, tint));
            }
            let mask = Arc::new(mask);
            *cache = Some((*view, bounds, self.blocked, mask.clone()));
            self.mask = Some(mask);
        } else {
            for (part, material, exposed) in tool.stamp_parts() {
                let tint = self.fill(material);
                view.faces(part, exposed, |face| self.faces.push((face, tint)));
            }
            // Back to front for the translucent material swatches.
            self.faces
                .sort_unstable_by(|(a, _), (b, _)| a.vertices()[0].z.total_cmp(&b.vertices()[0].z));
        }
    }

    #[cfg(test)]
    pub(super) fn shares_mask(&self, other: &Self) -> bool {
        self.mask
            .as_ref()
            .zip(other.mask.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
    }

    fn fill(&self, m: Material) -> Color32 {
        if self.blocked {
            Color32::from_rgba_unmultiplied(245, 65, 36, 67)
        } else if self.mode == Some(Mode::Cut) {
            Color32::from_rgba_unmultiplied(246, 142, 26, 68)
        } else if self.mode == Some(Mode::Copy) {
            Color32::from_rgba_unmultiplied(43, 188, 235, 70)
        } else {
            let [r, g, b] = linear_rgb(m.color()).0;
            Color32::from_rgba_unmultiplied(r, g, b, 117)
        }
    }

    pub(in crate::mining) fn draw(&self, painter: &Painter, screen: Rect) {
        if self.message.is_empty() {
            return;
        }
        let project =
            |p: [f32; 2]| screen.center() + Vec2::new(p[0] * screen.width(), -p[1] * screen.height()) * 0.5;
        let accent = if self.blocked {
            Color32::from_rgb(255, 139, 110)
        } else if self.mode == Some(Mode::Cut) {
            Color32::from_rgb(255, 198, 87)
        } else if self.mode == Some(Mode::Copy) {
            Color32::from_rgb(95, 219, 255)
        } else {
            Color32::from_rgb(136, 237, 181)
        };
        if let Some(mask) = &self.mask {
            mask.draw(painter, screen);
        }
        for (face, tint) in &self.faces {
            let points = face.vertices().iter().map(|p| project([p.x, p.y])).collect();
            painter.add(Shape::convex_polygon(points, *tint, Stroke::new(1_f32, accent)));
        }
        if let Some(anchor) = self.first {
            painter.circle(
                project(anchor),
                4.,
                Color32::from_rgb(255, 220, 128),
                Stroke::new(1_f32, Color32::BLACK),
            );
        }
        let width = (screen.width() - 36.).max(1.);
        let title = painter.layout(self.message.clone(), FontId::proportional(15.), accent, width);
        let keys = (!self.keys.is_empty()).then(|| {
            painter.layout(
                self.keys.clone(),
                FontId::proportional(13.),
                Color32::WHITE,
                width,
            )
        });
        let details = keys.as_ref().map_or(Vec2::ZERO, |k| k.size() + Vec2::new(0., 4.));
        let size = Vec2::new(title.size().x.max(details.x), title.size().y + details.y);
        let top = (screen.bottom() - size.y - 24.).max(screen.top() + 8.);
        let rect = Rect::from_min_size(egui::pos2(screen.center().x - size.x * 0.5, top), size)
            .expand2(Vec2::new(12., 8.));
        painter.rect_filled(rect, 6., Color32::from_black_alpha(208));
        let line = |w: f32, y: f32| egui::pos2(screen.center().x - w * 0.5, top + y);
        if let Some(keys) = keys {
            painter.galley(line(keys.size().x, title.size().y + 4.), keys, Color32::WHITE);
        }
        painter.galley(line(title.size().x, 0.), title, accent);
    }
}
