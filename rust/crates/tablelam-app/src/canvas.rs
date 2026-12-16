//! Camera, grid and polygon tessellation helpers shared by all views.

use eframe::egui::{self, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke};
use tablelam_core::Pt;

/// World (inches, y up) <-> screen.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub scale: f32,
    /// Screen position of world (0, 0).
    pub origin: Pos2,
}

impl Camera {
    pub fn w2s(&self, p: Pt) -> Pos2 { Pos2::new(self.origin.x + p[0] as f32 * self.scale, self.origin.y - p[1] as f32 * self.scale) }
    pub fn s2w(&self, s: Pos2) -> Pt { [((s.x - self.origin.x) / self.scale) as f64, ((self.origin.y - s.y) / self.scale) as f64] }

    /// Fit world box `(x0, y0, x1, y1)` into `rect` with a margin.
    pub fn fit(rect: Rect, bb: (f64, f64, f64, f64)) -> Camera {
        let (w, h) = (((bb.2 - bb.0) as f32).max(1.0), ((bb.3 - bb.1) as f32).max(1.0));
        let scale = ((rect.width() - 80.0) / w).min((rect.height() - 80.0) / h).max(0.01);
        let cx = rect.center().x - (bb.0 + bb.2) as f32 / 2.0 * scale;
        let cy = rect.center().y + (bb.1 + bb.3) as f32 / 2.0 * scale;
        Camera { scale, origin: Pos2::new(cx, cy) }
    }

    pub fn zoom_at(&mut self, at: Pos2, f: f32) {
        let w = self.s2w(at);
        self.scale = (self.scale * f).clamp(0.05, 2000.0);
        self.origin = Pos2::new(at.x - w[0] as f32 * self.scale, at.y + w[1] as f32 * self.scale);
    }
}

pub fn grid(painter: &Painter, cam: &Camera, rect: Rect) {
    let step = if cam.scale > 20.0 { 1.0 } else if cam.scale > 5.0 { 6.0 } else { 12.0 };
    let a = cam.s2w(rect.left_bottom());
    let b = cam.s2w(rect.right_top());
    let major = Color32::from_gray(200);
    let minor = Color32::from_gray(232);
    let mut x = (a[0] / step).floor() * step;
    while x <= b[0] {
        let sx = cam.w2s([x, 0.0]).x;
        painter.line_segment([Pos2::new(sx, rect.top()), Pos2::new(sx, rect.bottom())], Stroke::new(1.0, if (x % 12.0).abs() < 1e-6 { major } else { minor }));
        x += step;
    }
    let mut y = (a[1] / step).floor() * step;
    while y <= b[1] {
        let sy = cam.w2s([0.0, y]).y;
        painter.line_segment([Pos2::new(rect.left(), sy), Pos2::new(rect.right(), sy)], Stroke::new(1.0, if (y % 12.0).abs() < 1e-6 { major } else { minor }));
        y += step;
    }
}

/// Triangulated polygon (outer ring + holes), world coordinates.
#[derive(Clone, Default)]
pub struct Tri {
    pub verts: Vec<Pt>,
    pub idx: Vec<u32>,
}

pub fn tessellate(outer: &[Pt], holes: &[Vec<Pt>]) -> Tri {
    let mut flat: Vec<f64> = Vec::new();
    let mut verts: Vec<Pt> = Vec::new();
    let mut hole_idx = Vec::new();
    for p in outer { flat.extend_from_slice(p); verts.push(*p); }
    for h in holes {
        hole_idx.push(verts.len());
        for p in h { flat.extend_from_slice(p); verts.push(*p); }
    }
    let idx = earcutr::earcut(&flat, &hole_idx, 2).unwrap_or_default().into_iter().map(|i| i as u32).collect();
    Tri { verts, idx }
}

/// Add `tri` (shifted by `off` in world units) to the painter in a flat colour.
pub fn fill(painter: &Painter, cam: &Camera, tri: &Tri, off: Pt, color: Color32) {
    if tri.idx.is_empty() { return; }
    let mut mesh = Mesh::default();
    for p in &tri.verts { mesh.colored_vertex(cam.w2s([p[0] + off[0], p[1] + off[1]]), color); }
    mesh.indices = tri.idx.clone();
    painter.add(Shape::mesh(mesh));
}

pub fn outline(painter: &Painter, cam: &Camera, ring: &[Pt], off: Pt, stroke: Stroke) {
    let pts: Vec<Pos2> = ring.iter().map(|p| cam.w2s([p[0] + off[0], p[1] + off[1]])).collect();
    painter.add(Shape::closed_line(pts, stroke));
}

pub const PALETTE: [(u8, u8, u8); 8] = [(230, 85, 13), (49, 130, 189), (49, 163, 84), (117, 107, 177), (197, 27, 138), (140, 109, 49), (23, 190, 207), (99, 99, 99)];
pub fn layer_color(i: usize, alpha: u8) -> Color32 {
    let (r, g, b) = PALETTE[i % PALETTE.len()];
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

pub fn _unused(_: &egui::Ui) {}
