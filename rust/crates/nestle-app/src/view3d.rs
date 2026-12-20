//! Basic 3-D preview: the (floor-trimmed) profile extruded across the table width, drawn with a tiny
//! software renderer (orthographic, back-face culling, painter's-algorithm walls, caps drawn last).

use crate::app::App;
use crate::canvas::{tessellate, Tri};
use eframe::egui::{Align2, Color32, FontId, Mesh, PointerButton, Pos2, Sense, Shape as EShape, Stroke, Ui, Vec2};
use nestle_core::layers::solid_region;
use nestle_core::Pt;

/// One extruded piece of the profile: rings in profile space, extruded from `z0` to `z1`.
pub struct Solid {
    pub rings: Vec<Vec<Pt>>,
    pub tri: Tri,
    pub z0: f64,
    pub z1: f64,
}

#[derive(Clone, Copy)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: Vec2,
}

impl Default for Orbit {
    fn default() -> Self { Self { yaw: -0.6, pitch: 0.45, zoom: 1.0, pan: Vec2::ZERO } }
}

type V3 = [f32; 3];

fn rot(o: &Orbit, p: V3) -> V3 {
    let (cy, sy, cp, sp) = (o.yaw.cos(), o.yaw.sin(), o.pitch.cos(), o.pitch.sin());
    let (x1, z1) = (p[0] * cy + p[2] * sy, -p[0] * sy + p[2] * cy);
    [x1, p[1] * cp - z1 * sp, p[1] * sp + z1 * cp]
}

impl App {
    fn build_model(&self) -> Vec<Solid> {
        let p = &self.design.params;
        let mut out = vec![];
        for s in self.design.ribbons() {
            let (z0, z1) = (s.z0.clamp(0.0, p.width), s.z1.unwrap_or(p.width).clamp(0.0, p.width));
            if z1 <= z0 { continue; }
            for pc in solid_region(&[s], p) {
                let tri = tessellate(&pc.outer, &pc.holes);
                let mut rings = vec![pc.outer];
                rings.extend(pc.holes);
                out.push(Solid { rings, tri, z0, z1 });
            }
        }
        out
    }

    pub fn view_model(&mut self, ui: &mut Ui) {
        if self.model.is_none() { self.model = Some(self.build_model()); }
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        painter.rect_filled(resp.rect, 0.0, Color32::from_gray(244));
        if self.cams[3].is_none() { self.orbit = Orbit::default(); self.cams[3] = Some(crate::canvas::Camera { scale: 1.0, origin: Pos2::ZERO }); }
        let o = &mut self.orbit;
        if resp.dragged_by(PointerButton::Primary) && !ui.input(|i| i.modifiers.shift) {
            let d = resp.drag_delta();
            o.yaw += d.x * 0.01;
            o.pitch = (o.pitch + d.y * 0.01).clamp(-1.55, 1.55);
        }
        if resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) || (resp.dragged_by(PointerButton::Primary) && ui.input(|i| i.modifiers.shift)) {
            o.pan += resp.drag_delta();
        }
        if resp.hovered() {
            let sc = ui.input(|i| i.smooth_scroll_delta.y * 0.002);
            let z = ui.input(|i| i.zoom_delta());
            o.zoom = (o.zoom * z * sc.exp()).clamp(0.1, 20.0);
        }
        if resp.double_clicked() { self.cams[3] = None; }
        let o = self.orbit;
        let model = self.model.as_ref().unwrap();
        if model.is_empty() {
            painter.text(resp.rect.center(), Align2::CENTER_CENTER, "Nothing to show: add a ribbon with at least two points.", FontId::proportional(16.0), Color32::from_gray(130));
            return;
        }
        // model bounds -> centre and fit scale
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for s in model {
            for q in &s.tri.verts { for (a, v) in [q[0] as f32, q[1] as f32].into_iter().enumerate() { lo[a] = lo[a].min(v); hi[a] = hi[a].max(v); } }
            lo[2] = lo[2].min(s.z0 as f32); hi[2] = hi[2].max(s.z1 as f32);
        }
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let diag = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt().max(1.0);
        let scale = resp.rect.width().min(resp.rect.height()) * 0.85 / diag * o.zoom;
        let origin = resp.rect.center() + o.pan;
        let to_v = |p: V3| rot(&o, [p[0] - c[0], p[1] - c[1], p[2] - c[2]]);
        let scr = |v: V3| Pos2::new(origin.x + v[0] * scale, origin.y - v[1] * scale);
        let light = { let l: V3 = [0.35, 0.65, 0.7]; let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt(); [l[0] / n, l[1] / n, l[2] / n] };
        let shade = |n: V3, base: (u8, u8, u8)| {
            let k = 0.42 + 0.58 * (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0);
            Color32::from_rgb((base.0 as f32 * k) as u8, (base.1 as f32 * k) as u8, (base.2 as f32 * k) as u8)
        };

        // ground plane at the floor (or the lowest point), a little larger than the model
        let gy = self.design.params.floor.map_or(lo[1], |f| f as f32);
        let m = diag * 0.15;
        let ground: Vec<Pos2> = [[lo[0] - m, lo[2] - m], [hi[0] + m, lo[2] - m], [hi[0] + m, hi[2] + m], [lo[0] - m, hi[2] + m]].iter().map(|q| scr(to_v([q[0], gy, q[1]]))).collect();
        painter.add(EShape::convex_polygon(ground, Color32::from_rgb(226, 228, 232), Stroke::new(1.0, Color32::from_gray(190))));

        // walls, collected then sorted far to near
        let mut walls: Vec<(f32, [Pos2; 4], Color32)> = vec![];
        for s in model {
            let base = (214, 168, 118);
            for ring in &s.rings {
                let n = ring.len();
                for i in 0..n {
                    let (a, b) = (ring[i], ring[(i + 1) % n]);
                    let (dx, dy) = ((b[0] - a[0]) as f32, (b[1] - a[1]) as f32);
                    let l = dx.hypot(dy);
                    if l < 1e-6 { continue; }
                    let nv = rot(&o, [dy / l, -dx / l, 0.0]);
                    if nv[2] <= 0.0 { continue; }
                    let pts = [[a[0] as f32, a[1] as f32, s.z0 as f32], [b[0] as f32, b[1] as f32, s.z0 as f32], [b[0] as f32, b[1] as f32, s.z1 as f32], [a[0] as f32, a[1] as f32, s.z1 as f32]];
                    let vs: Vec<V3> = pts.iter().map(|p| to_v(*p)).collect();
                    let depth = vs.iter().map(|v| v[2]).sum::<f32>() / 4.0;
                    walls.push((depth, [scr(vs[0]), scr(vs[1]), scr(vs[2]), scr(vs[3])], shade(nv, base)));
                }
            }
        }
        walls.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        for (_, q, col) in walls { painter.add(EShape::convex_polygon(q.to_vec(), col, Stroke::new(0.5, col))); }

        // the cap that faces the camera is nearer than everything behind it, so it goes last
        for s in model {
            let base = (214, 168, 118);
            let front = rot(&o, [0.0, 0.0, 1.0])[2] > 0.0; // is the +z cap facing the camera?
            let (z, nrm) = if front { (s.z1, [0.0, 0.0, 1.0]) } else { (s.z0, [0.0, 0.0, -1.0]) };
            let col = shade(rot(&o, nrm), base);
            let mut mesh = Mesh::default();
            for q in &s.tri.verts { mesh.colored_vertex(scr(to_v([q[0] as f32, q[1] as f32, z as f32])), col); }
            mesh.indices = s.tri.idx.clone();
            painter.add(EShape::mesh(mesh));
            for r in &s.rings {
                let pts: Vec<Pos2> = r.iter().map(|q| scr(to_v([q[0] as f32, q[1] as f32, z as f32]))).collect();
                painter.add(EShape::closed_line(pts, Stroke::new(1.0, Color32::from_rgba_unmultiplied(60, 40, 20, 160))));
            }
        }
        let p = &self.design.params;
        painter.text(resp.rect.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP,
            format!("Extruded {:.1}\" wide ({} layers of {:.2}\" ply{}) · drag = orbit · right/middle/Shift+drag = pan · wheel = zoom · double-click or Fit view = reset",
                p.width, self.layers.layers.len(), p.ply, if p.floor.is_some() { ", trimmed at floor" } else { "" }), FontId::proportional(12.0), Color32::from_gray(110));
    }
}
