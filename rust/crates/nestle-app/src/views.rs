use crate::app::{App, View};
use crate::canvas::{self, fill, grid, layer_color, outline, Camera};
use eframe::egui::{self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};
use nestle_core::centerline::{flatten, nearest_arc, point_at, seam_marks};
use nestle_core::model::SeamMode;
use nestle_core::model::Kind;
use nestle_core::Pt;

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
        // floor plane: masks everything below it and shows the line
        if let Some(fy) = self.design.params.floor {
            let sy = cam.w2s([0.0, fy]).y;
            if sy < resp.rect.bottom() {
                let below = Rect::from_min_max(Pos2::new(resp.rect.left(), sy.max(resp.rect.top())), resp.rect.right_bottom());
                painter.rect_filled(below, 0.0, Color32::from_rgba_unmultiplied(225, 225, 230, 225));
            }
            let hot = self.floor_drag || resp.hover_pos().is_some_and(|p| (p.y - sy).abs() < 5.0 && self.hit_point(&cam, p).is_none());
            painter.line_segment([Pos2::new(resp.rect.left(), sy), Pos2::new(resp.rect.right(), sy)], Stroke::new(if hot { 3.0 } else { 2.0 }, Color32::from_rgb(110, 80, 50)));
            painter.text(Pos2::new(resp.rect.left() + 8.0, sy + 4.0), Align2::LEFT_TOP, format!("Floor  y = {:.2}\" (drag to move) · everything below is trimmed flat", fy), FontId::proportional(12.0), Color32::from_rgb(110, 80, 50));
        }
        // overall bounding box of the ribbons, as a faint dashed outline with its dimensions
        if self.profile.iter().any(|g| !g.polys.is_empty()) {
            let (x0, y0, x1, y1) = bb;
            let (a, b) = (cam.w2s([x0, y0]), cam.w2s([x1, y1]));
            let col = Color32::from_rgba_unmultiplied(60, 90, 140, 110);
            let r = Rect::from_two_pos(a, b);
            for e in [[r.left_top(), r.right_top()], [r.right_top(), r.right_bottom()], [r.right_bottom(), r.left_bottom()], [r.left_bottom(), r.left_top()]] {
                painter.add(egui::Shape::dashed_line(&e, Stroke::new(1.0, col), 6.0, 4.0));
            }
            painter.text(Pos2::new(r.center().x, r.bottom() + 4.0), Align2::CENTER_TOP, format!("{:.2}\"", x1 - x0), FontId::proportional(12.0), col);
            painter.text(Pos2::new(r.right() + 6.0, r.center().y), Align2::LEFT_CENTER, format!("{:.2}\"", y1 - y0), FontId::proportional(12.0), col);
        }
        // no-seam zones on the centerline
        for sh in self.design.ribbons() {
            let mut zones = sh.no_seam.clone();
            if sh.id == self.design.shapes.get(self.sel).map_or(0, |s| s.id) { if let Some((a, b)) = self.keep_drag { zones.push((a, b)); } }
            for (a, b) in zones {
                let (a, b) = (a.min(b), a.max(b));
                let n = (((b - a) * cam.scale as f64) / 6.0).ceil().max(2.0) as usize;
                let pts: Vec<Pos2> = (0..=n).map(|k| cam.w2s(point_at(sh, a + (b - a) * k as f64 / n as f64))).collect();
                painter.add(egui::Shape::line(pts, Stroke::new(7.0, Color32::from_rgba_unmultiplied(40, 170, 90, 140))));
            }
        }
        // seams: use the optimizer's resolved design when it matches, else the manual values
        let d = match &self.solved { Some(s) if !s.stale => &s.design, _ => &self.design };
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
                let picked = self.psel.contains(&(si, pi));
                painter.circle(*c, if hot || picked { 7.0 } else { 5.0 }, if picked { Color32::from_rgb(240, 130, 40) } else if sel { Color32::from_rgb(255, 255, 255) } else { Color32::from_gray(220) }, Stroke::new(1.5, if sel { Color32::from_rgb(200, 90, 20) } else { Color32::from_gray(90) }));
                if sel { painter.text(*c + Vec2::new(8.0, -8.0), Align2::LEFT_BOTTOM, format!("{}", pi + 1), FontId::proportional(11.0), Color32::from_gray(90)); }
            }
        }
        if let Some((a, b)) = self.marquee {
            let r = Rect::from_two_pos(a, b);
            painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(60, 120, 220, 35));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(60, 120, 220)), StrokeKind::Inside);
        }
        // interaction
        let mut ch = false;
        let nshapes = self.design.shapes.len();
        let valid: Vec<(usize, usize)> = self.psel.iter().copied().filter(|&(s, p)| s < nshapes && p < self.design.shapes[s].pts.len()).collect();
        self.psel = valid;
        let mods = ui.input(|i| i.modifiers);
        let zone_mod = mods.ctrl && mods.shift;
        let toggle_mod = mods.shift || mods.ctrl;
        let space = ui.input(|i| i.key_down(egui::Key::Space));
        if resp.drag_started_by(PointerButton::Primary) && zone_mod {
            if let (Some(o), Some(s)) = (ui.input(|i| i.pointer.press_origin()), self.design.shapes.get(self.sel).filter(|s| s.kind == Kind::Ribbon)) {
                let (_, arc) = nearest_arc(s, cam.s2w(o));
                self.keep_drag = Some((arc, arc));
            }
        } else if resp.drag_started_by(PointerButton::Primary) && ui.input(|i| i.pointer.press_origin()).is_some_and(|o| {
            self.design.params.floor.is_some_and(|fy| (cam.w2s([0.0, fy]).y - o.y).abs() < 6.0) && self.hit_point(&cam, o).is_none() && seam_hit(self, &cam, o).is_none()
        }) {
            self.floor_drag = true;
        } else if resp.drag_started_by(PointerButton::Primary) {
            if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                self.seam_drag = seam_hit(self, &cam, o);
                self.drag = if self.seam_drag.is_some() || space { None } else { self.hit_point(&cam, o) };
                if let Some((si, pi)) = self.drag {
                    self.sel = si;
                    if !self.psel.contains(&(si, pi)) { self.psel = vec![(si, pi)]; }
                    self.drag_orig = self.psel.iter().map(|&(s, p)| ((s, p), self.design.shapes[s].pts[p])).collect();
                    self.drag_start = cam.s2w(o);
                } else if self.seam_drag.is_none() && !space {
                    self.marquee = Some((o, o));
                }
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if self.floor_drag {
                if let Some(p) = resp.interact_pointer_pos() {
                    let g = self.design.params.snap;
                    let y = cam.s2w(p)[1];
                    self.design.params.floor = Some(if g > 0.0 { (y / g).round() * g } else { y });
                    ch = true;
                }
            } else if let Some((a, _)) = self.keep_drag {
                if let (Some(p), Some(s)) = (resp.interact_pointer_pos(), self.design.shapes.get(self.sel)) {
                    self.keep_drag = Some((a, nearest_arc(s, cam.s2w(p)).1));
                }
            } else if let Some(i) = self.seam_drag {
                if let (Some(p), Some(s)) = (resp.interact_pointer_pos(), self.design.shapes.get_mut(self.sel)) {
                    let (_, arc) = nearest_arc(s, cam.s2w(p));
                    if let Some(d) = s.seams.get_mut(i) { *d = arc; ch = true; }
                }
            } else if let Some(grab) = self.drag {
                if let Some(p) = resp.interact_pointer_pos() {
                    let w = cam.s2w(p);
                    let g = self.design.params.snap;
                    let sn = |v: f64| if g > 0.0 { (v / g).round() * g } else { v };
                    // the grabbed point snaps to the grid; everything else keeps its offset from it
                    let go = self.drag_orig.iter().find(|x| x.0 == grab).map_or([0.0, 0.0], |x| x.1);
                    let target = [go[0] + w[0] - self.drag_start[0], go[1] + w[1] - self.drag_start[1]];
                    let delta = [sn(target[0]) - go[0], sn(target[1]) - go[1]];
                    for &((s, pi), o) in &self.drag_orig {
                        if let Some(pt) = self.design.shapes.get_mut(s).and_then(|s| s.pts.get_mut(pi)) { *pt = [o[0] + delta[0], o[1] + delta[1]]; ch = true; }
                    }
                }
            } else if let Some((a, _)) = self.marquee {
                if let Some(p) = resp.interact_pointer_pos() { self.marquee = Some((a, p)); }
            } else { cam.origin += resp.drag_delta(); }
        }
        if resp.drag_stopped() {
            if let Some((a, b)) = self.keep_drag.take() {
                if (a - b).abs() > 0.05 { if let Some(s) = self.design.shapes.get_mut(self.sel) { s.no_seam.push((a.min(b), a.max(b))); ch = true; } }
            }
            if let Some((a, b)) = self.marquee.take() {
                let r = Rect::from_two_pos(a, b);
                let mut hits: Vec<(usize, usize)> = vec![];
                for (si, s) in self.design.shapes.iter().enumerate().filter(|(_, s)| s.kind == Kind::Ribbon) {
                    for (pi, q) in s.pts.iter().enumerate() { if r.contains(cam.w2s(*q)) { hits.push((si, pi)); } }
                }
                if toggle_mod { for h in hits { if !self.psel.contains(&h) { self.psel.push(h); } } } else { self.psel = hits; }
                if let Some(&(si, _)) = self.psel.first() { self.sel = si; }
            }
            self.drag = None; self.seam_drag = None; self.drag_orig.clear(); self.floor_drag = false;
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let on_pt = self.hit_point(&cam, p);
                if let (true, Some(h)) = (toggle_mod, on_pt) {
                    if let Some(i) = self.psel.iter().position(|x| *x == h) { self.psel.remove(i); } else { self.psel.push(h); self.sel = h.0; }
                } else if mods.shift {
                    // shift+click: add a manual seam on the selected ribbon (switching it to Manual if needed)
                    let pd = self.design.params.clone();
                    if let Some(s) = self.design.shapes.get_mut(self.sel).filter(|s| s.kind == Kind::Ribbon) {
                        let (dist, arc) = nearest_arc(s, cam.s2w(p));
                        if dist * (cam.scale as f64) < 40.0 {
                            if s.seam_mode != SeamMode::Manual {
                                let mut t = s.clone();
                                s.seams = nestle_core::centerline::seam_distances(&t, 0, &pd);
                                t.seam_mode = SeamMode::Manual;
                                s.seam_mode = SeamMode::Manual;
                                s.seam_auto = false;
                            }
                            s.seams.push(arc);
                            s.seams.sort_by(|a, b| a.partial_cmp(b).unwrap());
                            ch = true;
                        }
                    }
                } else if let Some(h) = on_pt { self.sel = h.0; self.psel = vec![h]; }
                else { self.psel.clear(); }
            }
        }
        if resp.double_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if self.hit_point(&cam, p).is_none() { ch |= self.add_point(&cam, p); }
            }
        }
        if resp.secondary_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let zone = self.design.shapes.get(self.sel).filter(|s| s.kind == Kind::Ribbon).and_then(|s| {
                    let (dist, arc) = nearest_arc(s, cam.s2w(p));
                    if dist * (cam.scale as f64) > 14.0 { return None; }
                    s.no_seam.iter().position(|&(a, b)| arc >= a.min(b) && arc <= a.max(b))
                });
                if let Some(i) = seam_hit(self, &cam, p) {
                    if let Some(s) = self.design.shapes.get_mut(self.sel) { s.seams.remove(i); ch = true; }
                } else if let (Some(zi), None) = (zone, self.hit_point(&cam, p)) {
                    if let Some(s) = self.design.shapes.get_mut(self.sel) { s.no_seam.remove(zi); ch = true; }
                } else if let Some(h) = self.hit_point(&cam, p) {
                    let list = if self.psel.contains(&h) { self.psel.clone() } else { vec![h] };
                    ch |= self.delete_points(list);
                }
            }
        }
        if resp.hovered() && ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) && !self.psel.is_empty() {
            ch |= self.delete_points(self.psel.clone());
        }
        self.save_cam(cam);
        if ch { self.changed(); }
        painter.text(resp.rect.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP,
            "Red = seam layer 0, blue = other staggered layers · drag empty space = box-select points · Shift/Ctrl+click toggles · Delete removes · double-click adds a point · Shift+click ribbon adds a seam · Ctrl+Shift+drag paints a no-seam zone · Space/middle-drag pans", FontId::proportional(12.0), Color32::from_gray(110));
    }

    /// Delete control points, always leaving every ribbon at least two.
    fn delete_points(&mut self, mut list: Vec<(usize, usize)>) -> bool {
        list.sort();
        list.dedup();
        let mut any = false;
        for &(si, pi) in list.iter().rev() {
            if let Some(s) = self.design.shapes.get_mut(si) { if s.pts.len() > 2 && pi < s.pts.len() { s.pts.remove(pi); any = true; } }
        }
        self.psel.clear();
        any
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
        let p = s.design.params.clone();
        let ns = s.nest.sheets.len().max(1);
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
        for (i, sh) in s.nest.sheets.iter().enumerate() {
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
