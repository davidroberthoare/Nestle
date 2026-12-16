use crate::app::{App, View};
use crate::canvas::{self, fill, grid, layer_color, outline, Camera};
use eframe::egui::{self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};
use tablelam_core::centerline::{flatten, nearest_arc, point_at, seam_marks};
use tablelam_core::model::SeamMode;
use tablelam_core::model::Kind;
use tablelam_core::Pt;

type BB = (f64, f64, f64, f64);

impl App {
    /// Allocates the drawing area, applies zoom (wheel / pinch) and returns the camera. Callers pan themselves.
    fn canvas(&mut self, ui: &mut Ui, bb: BB) -> (Response, egui::Painter, Camera) {
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let vi = self.view as usize;
        let mut cam = self.cams[vi].unwrap_or_else(|| Camera::fit(resp.rect, bb));
        if resp.hovered() {
            let (sc, z, pos) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let f = z * (sc * 0.002).exp();
            if (f - 1.0).abs() > 1e-4 { if let Some(p) = pos { cam.zoom_at(p, f); } }
            self.cursor = pos.map(|p| cam.s2w(p));
        }
        if resp.dragged_by(PointerButton::Middle) { cam.origin += resp.drag_delta(); }
        painter.rect_filled(resp.rect, 0.0, Color32::from_gray(250));
        self.cams[vi] = Some(cam);
        (resp, painter, cam)
    }

    fn save_cam(&mut self, cam: Camera) { self.cams[self.view as usize] = Some(cam); }

    fn hit_point(&self, cam: &Camera, at: Pos2) -> Option<(usize, usize)> {
        let mut best: Option<(f32, (usize, usize))> = None;
        for (si, s) in self.design.shapes.iter().enumerate().filter(|(_, s)| s.kind == Kind::Ribbon) {
            for (pi, p) in s.pts.iter().enumerate() {
                let d = cam.w2s(*p).distance(at);
                if d < 11.0 && best.map_or(true, |b| d < b.0) { best = Some((d, (si, pi))); }
            }
        }
        best.map(|b| b.1)
    }

    pub fn view_profile(&mut self, ui: &mut Ui) {
        let bb = self.design_bbox();
        let (resp, painter, mut cam) = self.canvas(ui, bb);
        grid(&painter, &cam, resp.rect);
        let axis = Stroke::new(1.0, Color32::from_gray(150));
        painter.line_segment([cam.w2s([0.0, 0.0]), cam.w2s([6.0, 0.0])], axis);
        painter.line_segment([cam.w2s([0.0, 0.0]), cam.w2s([0.0, 6.0])], axis);
        let sel_id = self.design.shapes.get(self.sel).map(|s| s.id);
        for g in &self.profile {
            let sel = Some(g.id) == sel_id;
            let col = if sel { Color32::from_rgba_unmultiplied(235, 150, 70, 210) } else { Color32::from_rgba_unmultiplied(130, 150, 180, 200) };
            for (tri, rings) in &g.polys {
                fill(&painter, &cam, tri, [0.0, 0.0], col);
                for r in rings { outline(&painter, &cam, r, [0.0, 0.0], Stroke::new(1.2, Color32::from_gray(70))); }
            }
        }
        // seams: use the optimizer's resolved design when it matches, else the manual values
        let d = match &self.solved { Some(s) if !s.stale => &s.res.design, _ => &self.design };
        if self.show_seams {
            let n = d.params.stagger.clamp(1, 6);
            for sh in d.ribbons() {
                for ph in 0..n {
                    let a = 235u8.saturating_sub(ph as u8 * 30);
                    let col = if ph == 0 { Color32::from_rgba_unmultiplied(200, 20, 20, a) } else { Color32::from_rgba_unmultiplied(40, 80, 200, a) };
                    for m in seam_marks(sh, ph, &d.params) {
                        let h = m.h;
                        let a = cam.w2s([m.p[0] - m.nrm[0] * h, m.p[1] - m.nrm[1] * h]);
                        let b = cam.w2s([m.p[0] + m.nrm[0] * h, m.p[1] + m.nrm[1] * h]);
                        painter.line_segment([a, b], Stroke::new(if ph == 0 { 2.0 } else { 1.2 }, col));
                    }
                }
            }
        }
        if self.show_center {
            for sh in self.design.ribbons() {
                let pts: Vec<Pos2> = flatten(sh).iter().map(|p| cam.w2s(*p)).collect();
                painter.add(egui::Shape::line(pts, Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 90))));
            }
        }
        // manual seam handles (selected ribbon only)
        let seam_hit = |app: &App, cam: &Camera, at: Pos2| -> Option<usize> {
            let sh = app.design.shapes.get(app.sel).filter(|s| s.kind == Kind::Ribbon && s.seam_mode == SeamMode::Manual)?;
            sh.seams.iter().enumerate().map(|(i, &d)| (i, cam.w2s(point_at(sh, d)).distance(at))).filter(|x| x.1 < 9.0)
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).map(|x| x.0)
        };
        if let Some(sh) = self.design.shapes.get(self.sel).filter(|s| s.kind == Kind::Ribbon && s.seam_mode == SeamMode::Manual) {
            let hov = resp.hover_pos().and_then(|p| seam_hit(self, &cam, p));
            for (i, &d) in sh.seams.iter().enumerate() {
                let c = cam.w2s(point_at(sh, d));
                let hot = hov == Some(i) || self.seam_drag == Some(i);
                painter.circle(c, if hot { 7.0 } else { 5.0 }, Color32::from_rgb(200, 20, 20), Stroke::new(1.5, Color32::WHITE));
            }
        }
        // control points
        let hover = resp.hover_pos().and_then(|p| self.hit_point(&cam, p));
        for (si, s) in self.design.shapes.iter().enumerate().filter(|(_, s)| s.kind == Kind::Ribbon) {
            let sel = si == self.sel;
            let ctrl: Vec<Pos2> = s.pts.iter().map(|p| cam.w2s(*p)).collect();
            if sel { painter.add(egui::Shape::dashed_line(&ctrl, Stroke::new(1.0, Color32::from_rgb(200, 90, 20)), 5.0, 4.0)); }
            for (pi, c) in ctrl.iter().enumerate() {
                let hot = hover == Some((si, pi)) || self.drag == Some((si, pi));
                painter.circle(*c, if hot { 7.0 } else { 5.0 }, if sel { Color32::from_rgb(255, 255, 255) } else { Color32::from_gray(220) }, Stroke::new(1.5, if sel { Color32::from_rgb(200, 90, 20) } else { Color32::from_gray(90) }));
                if sel { painter.text(*c + Vec2::new(8.0, -8.0), Align2::LEFT_BOTTOM, format!("{}", pi + 1), FontId::proportional(11.0), Color32::from_gray(90)); }
            }
        }
        // interaction
        let mut ch = false;
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                self.seam_drag = seam_hit(self, &cam, o);
                self.drag = if self.seam_drag.is_some() { None } else { self.hit_point(&cam, o) };
                if let Some((si, _)) = self.drag { self.sel = si; }
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(i) = self.seam_drag {
                if let (Some(p), Some(s)) = (resp.interact_pointer_pos(), self.design.shapes.get_mut(self.sel)) {
                    let (_, arc) = nearest_arc(s, cam.s2w(p));
                    if let Some(d) = s.seams.get_mut(i) { *d = arc; ch = true; }
                }
            } else if let Some((si, pi)) = self.drag {
                if let (Some(p), Some(s)) = (resp.interact_pointer_pos(), self.design.shapes.get_mut(si)) {
                    let w = cam.s2w(p);
                    let g = self.design.params.snap;
                    let sn = |v: f64| if g > 0.0 { (v / g).round() * g } else { v };
                    if let Some(pt) = s.pts.get_mut(pi) { *pt = [sn(w[0]), sn(w[1])]; ch = true; }
                }
            } else { cam.origin += resp.drag_delta(); }
        }
        if resp.drag_stopped() { self.drag = None; self.seam_drag = None; }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if ui.input(|i| i.modifiers.shift) {
                    // shift+click: add a manual seam on the selected ribbon (switching it to Manual if needed)
                    let pd = self.design.params.clone();
                    if let Some(s) = self.design.shapes.get_mut(self.sel).filter(|s| s.kind == Kind::Ribbon) {
                        let (dist, arc) = nearest_arc(s, cam.s2w(p));
                        if dist * (cam.scale as f64) < 40.0 {
                            if s.seam_mode != SeamMode::Manual {
                                let mut t = s.clone();
                                s.seams = tablelam_core::centerline::seam_distances(&t, 0, &pd);
                                t.seam_mode = SeamMode::Manual;
                                s.seam_mode = SeamMode::Manual;
                                s.seam_auto = false;
                            }
                            s.seams.push(arc);
                            s.seams.sort_by(|a, b| a.partial_cmp(b).unwrap());
                            ch = true;
                        }
                    }
                } else if let Some((si, _)) = self.hit_point(&cam, p) { self.sel = si; }
            }
        }
        if resp.double_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if self.hit_point(&cam, p).is_none() { ch |= self.add_point(&cam, p); }
            }
        }
        if resp.secondary_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if let Some(i) = seam_hit(self, &cam, p) {
                    if let Some(s) = self.design.shapes.get_mut(self.sel) { s.seams.remove(i); ch = true; }
                } else if let Some((si, pi)) = self.hit_point(&cam, p) {
                    if self.design.shapes[si].pts.len() > 2 { self.design.shapes[si].pts.remove(pi); ch = true; }
                }
            }
        }
        self.save_cam(cam);
        if ch { self.changed(); }
        painter.text(resp.rect.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP,
            "Red = seam layer 0, blue = other staggered layers · double-click adds a point · right-click deletes · Shift+click adds a seam (Manual layout)", FontId::proportional(12.0), Color32::from_gray(110));
    }

    /// Insert a point on the nearest segment of the selected ribbon, or append it.
    fn add_point(&mut self, cam: &Camera, at: Pos2) -> bool {
        let g = self.design.params.snap;
        let w = cam.s2w(at);
        let sn = |v: f64| if g > 0.0 { (v / g).round() * g } else { v };
        let new: Pt = [sn(w[0]), sn(w[1])];
        let Some(s) = self.design.shapes.get_mut(self.sel).filter(|s| s.kind == Kind::Ribbon) else { return false };
        let n = s.pts.len();
        let mut best: Option<(f32, usize)> = None;
        for i in 0..(if s.closed { n } else { n.saturating_sub(1) }) {
            let (a, b) = (cam.w2s(s.pts[i]), cam.w2s(s.pts[(i + 1) % n]));
            let ab = b - a;
            let t = if ab.length_sq() > 0.0 { ((at - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
            let d = (a + ab * t).distance(at);
            if d < 16.0 && best.map_or(true, |x| d < x.0) { best = Some((d, i)); }
        }
        match best { Some((_, i)) => s.pts.insert(i + 1, new), None => s.pts.push(new) }
        true
    }

    pub fn view_sheets(&mut self, ui: &mut Ui) {
        let Some(s) = &self.solved else {
            let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
            painter.text(resp.rect.center(), Align2::CENTER_CENTER, "No result yet.\nPress ▶ Nest in the top bar.", FontId::proportional(18.0), Color32::from_gray(130));
            return;
        };
        let p = s.res.design.params.clone();
        let ns = s.res.nest.sheets.len().max(1);
        let gap = 10.0;
        let bb = (-2.0, -((ns - 1) as f64) * (p.sheet_h + gap) - 6.0, p.sheet_w + 2.0, p.sheet_h + 6.0);
        let vi = View::Sheets as usize;
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let mut cam = self.cams[vi].unwrap_or_else(|| Camera::fit(resp.rect, bb));
        if resp.hovered() {
            let (sc, z, pos) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let f = z * (sc * 0.002).exp();
            if (f - 1.0).abs() > 1e-4 { if let Some(pp) = pos { cam.zoom_at(pp, f); } }
            self.cursor = pos.map(|q| cam.s2w(q));
        }
        if resp.dragged() { cam.origin += resp.drag_delta(); }
        painter.rect_filled(resp.rect, 0.0, Color32::from_gray(238));
        for (i, sh) in s.res.nest.sheets.iter().enumerate() {
            let oy = -(i as f64) * (p.sheet_h + gap);
            let r = Rect::from_two_pos(cam.w2s([0.0, oy]), cam.w2s([p.sheet_w, oy + p.sheet_h]));
            painter.rect_filled(r, 0.0, Color32::WHITE);
            let m = Rect::from_two_pos(cam.w2s([p.margin, oy + p.margin]), cam.w2s([p.sheet_w - p.margin, oy + p.sheet_h - p.margin]));
            painter.rect_stroke(m, 0.0, Stroke::new(1.0, Color32::from_rgb(150, 190, 230)), StrokeKind::Inside);
            for g in &s.geo[i] {
                fill(&painter, &cam, &g.tri, [0.0, oy], layer_color(g.layer, 215));
                for ring in &g.rings { outline(&painter, &cam, ring, [0.0, oy], Stroke::new(0.8, Color32::from_gray(40))); }
            }
            let ux = p.margin + sh.used_len;
            painter.line_segment([cam.w2s([ux, oy]), cam.w2s([ux, oy + p.sheet_h])], Stroke::new(1.5, Color32::from_rgb(210, 60, 60)));
            painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::from_gray(60)), StrokeKind::Outside);
            painter.text(cam.w2s([0.0, oy + p.sheet_h]) + Vec2::new(2.0, -4.0), Align2::LEFT_BOTTOM,
                format!("Sheet {} · {} parts · {:.1}\" used", i + 1, sh.items.len(), sh.used_len), FontId::proportional(13.0), Color32::from_gray(60));
        }
        self.cams[vi] = Some(cam);
        painter.text(resp.rect.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP,
            "Colour = ply layer · red line = how far along each sheet is used", FontId::proportional(12.0), Color32::from_gray(110));
        let _ = canvas::PALETTE;
    }
}
