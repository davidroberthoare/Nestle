use crate::app::{set_all_auto, App, View};
use eframe::egui::{self, Context, RichText, Ui};
use nestle_core::centerline::PathInfo;
use nestle_core::export::{sheets_dxf, sheets_svg};
use nestle_core::model::{Cap, Kind, Mode, SeamMode, Shape};

fn dv(ui: &mut Ui, v: &mut f64, speed: f64, range: std::ops::RangeInclusive<f64>, suffix: &str) -> bool {
    ui.add(egui::DragValue::new(v).speed(speed).range(range).suffix(suffix)).changed()
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> bool) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.add_sized([118.0, 18.0], egui::Label::new(label).truncate());
        ch = add(ui);
    });
    ch
}

/// A setting that can be handed to the optimizer: "Auto" checkbox + the manual editor (disabled while Auto).
fn auto_row(ui: &mut Ui, label: &str, auto: &mut bool, edit: impl FnOnce(&mut Ui) -> bool) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.add_sized([118.0, 18.0], egui::Label::new(label).truncate());
        ch |= ui.checkbox(auto, "Auto").on_hover_text("Let the optimizer choose this when you press Nest").changed();
        ui.add_enabled_ui(!*auto, |ui| ch |= edit(ui));
    });
    ch
}

/// Unit choices for SVG import: (label, inches per user unit).
const SVG_UNITS: [(&str, f64); 5] = [("inches", 1.0), ("millimetres", 1.0 / 25.4), ("centimetres", 1.0 / 2.54), ("pixels (96 dpi)", 1.0 / 96.0), ("points (72 dpi)", 1.0 / 72.0)];

pub struct SvgDialog {
    imp: nestle_core::svgpath::SvgImport,
    unit: usize,
    custom: f64,
    use_custom: bool,
    tol: f64,
}

impl SvgDialog {
    pub fn new(imp: nestle_core::svgpath::SvgImport) -> Self {
        let unit = imp.guess_in_per_unit.and_then(|g| SVG_UNITS.iter().position(|u| (u.1 - g).abs() < 1e-9));
        let custom = imp.guess_in_per_unit.unwrap_or(1.0 / 96.0);
        Self { imp, unit: unit.unwrap_or(3), custom, use_custom: false, tol: 0.03 }
    }
    fn factor(&self) -> f64 { if self.use_custom { self.custom } else { SVG_UNITS[self.unit].1 } }
    /// Polylines in inches, simplified, shifted so the overall bounding box starts at (0, 0).
    fn build(&self) -> Vec<(Vec<nestle_core::Pt>, bool)> {
        let f = self.factor();
        let mut polys: Vec<(Vec<nestle_core::Pt>, bool)> = self.imp.polys.iter().map(|p| {
            let mut pts: Vec<_> = p.pts.iter().map(|q| [q[0] * f, q[1] * f]).collect();
            if p.closed { let first = pts[0]; pts.push(first); }
            let mut pts = nestle_core::svgpath::simplify(&pts, self.tol);
            if p.closed && pts.len() > 1 { pts.pop(); }
            (pts, p.closed)
        }).filter(|p| p.0.len() >= 2).collect();
        let (mut x0, mut y0) = (f64::MAX, f64::MAX);
        for p in &polys { for q in &p.0 { x0 = x0.min(q[0]); y0 = y0.min(q[1]); } }
        for p in polys.iter_mut() { for q in p.0.iter_mut() { q[0] -= x0; q[1] -= y0; } }
        polys
    }
}

fn save_text(path: &std::path::Path, txt: &str) -> String {
    match std::fs::write(path, txt) { Ok(_) => format!("Wrote {}", path.display()), Err(e) => format!("Could not write {}: {e}", path.display()) }
}

impl App {
    pub fn top_bar(&mut self, ui: &mut Ui, ctx: &Context) {
        ui.horizontal_wrapped(|ui| {
            ui.menu_button("File", |ui| {
                ui.menu_button("New from example", |ui| {
                    for (i, n) in crate::examples::NAMES.iter().enumerate() {
                        if ui.button(*n).clicked() { self.set_design(crate::examples::example(i)); self.path = None; ui.close(); }
                    }
                });
                if ui.button("Open…").clicked() {
                    ui.close();
                    if let Some(p) = rfd::FileDialog::new().add_filter("Design", &["json"]).pick_file() { self.open_path(p); }
                }
                ui.add_enabled_ui(!self.recent.is_empty(), |ui| {
                    ui.menu_button("Open Recent", |ui| {
                        let mut open = None;
                        for r in &self.recent {
                            let name = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            let dir = r.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                            if ui.button(name).on_hover_text(format!("{dir}")).clicked() { open = Some(r.clone()); ui.close(); }
                        }
                        ui.separator();
                        if ui.button("Clear list").clicked() { self.recent.clear(); ui.close(); }
                        if let Some(p) = open { self.open_path(p); }
                    });
                });
                if ui.add(egui::Button::new("Save").shortcut_text("Ctrl+S")).clicked() { ui.close(); self.save(false); }
                if ui.add(egui::Button::new("Save As…").shortcut_text("Ctrl+Shift+S")).clicked() { ui.close(); self.save(true); }
                ui.separator();
                if ui.button("Import SVG path as ribbon…").on_hover_text("Reads <path>, <polyline> and <polygon> elements; each subpath becomes a ribbon centerline").clicked() {
                    ui.close();
                    if let Some(p) = rfd::FileDialog::new().add_filter("SVG", &["svg"]).pick_file() {
                        match std::fs::read_to_string(&p) {
                            Ok(t) => {
                                let imp = nestle_core::svgpath::parse_svg(&t);
                                if imp.polys.is_empty() { self.msg = "No paths found in that SVG".into(); }
                                else { self.svg = Some(SvgDialog::new(imp)); }
                            }
                            Err(e) => self.msg = format!("Could not read SVG: {e}"),
                        }
                    }
                }
                ui.separator();
                let have = self.solved.is_some();
                if ui.add_enabled(have, egui::Button::new("Export sheets as SVG…")).clicked() {
                    ui.close();
                    if let (Some(s), Some(p)) = (&self.solved, rfd::FileDialog::new().add_filter("SVG", &["svg"]).set_file_name("sheets.svg").save_file()) {
                        self.msg = save_text(&p, &sheets_svg(&s.layers, &s.nest, &s.design.params));
                    }
                }
                if ui.add_enabled(have, egui::Button::new("Export all sheets as DXF…")).clicked() {
                    ui.close();
                    if let (Some(s), Some(p)) = (&self.solved, rfd::FileDialog::new().add_filter("DXF", &["dxf"]).set_file_name("sheets.dxf").save_file()) {
                        self.msg = save_text(&p, &sheets_dxf(&s.layers, &s.nest, &s.design.params, None));
                    }
                }
                if let Some(s) = &self.solved {
                    for i in 0..s.nest.sheets.len() {
                        if ui.button(format!("Export sheet {} as DXF…", i + 1)).clicked() {
                            ui.close();
                            if let Some(p) = rfd::FileDialog::new().add_filter("DXF", &["dxf"]).set_file_name(format!("sheet{}.dxf", i + 1)).save_file() {
                                self.msg = save_text(&p, &sheets_dxf(&s.layers, &s.nest, &s.design.params, Some(i)));
                            }
                        }
                    }
                }
                ui.separator();
                if ui.button("Check for updates…").clicked() { ui.close(); self.updater.check(ui.ctx(), true); }
                ui.checkbox(&mut self.updater.auto, "Check automatically once a day");
            });
            ui.separator();
            for (v, n) in [(View::Profile, "Profile"), (View::Sheets, "Sheets"), (View::Scenarios, "Scenarios"), (View::Model, "3D")] {
                if ui.selectable_label(self.view == v, n).clicked() { self.view = v; }
            }
            ui.separator();
            if ui.button("Fit view").clicked() { self.cams[self.view as usize] = None; }
            // Right-aligned: the run controls (added right to left).
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let auto = self.design.any_auto();
                let label = if auto { "▶  Optimize & Nest" } else { "▶  Nest" };
                if ui.add_enabled(self.job.is_none(), egui::Button::new(RichText::new(label).strong()).fill(egui::Color32::from_rgb(190, 225, 190))).clicked() {
                    self.start_job(ctx);
                }
                ui.add(egui::DragValue::new(&mut self.secs).range(3..=600).suffix(" s")).on_hover_text("Time budget for each full nest");
                ui.label("Time per nest");
                self.updater.badge(ui);
                ui.menu_button("Options ▾", |ui| {
                    let mut on = self.group >= 2;
                    if ui.checkbox(&mut on, "Group identical parts").on_hover_text("Stack copies of the same part together (straights in blocks, similar curves nested). Easier to cut, label and track. Used whenever it costs no more than the tolerance in extra sheets.").changed() {
                        self.group = if on { 4 } else { 0 };
                    }
                    if on {
                        ui.horizontal(|ui| {
                            ui.label("Max copies per stack");
                            ui.add(egui::DragValue::new(&mut self.group).range(2..=8));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Accept up to");
                            ui.add(egui::DragValue::new(&mut self.group_tol).range(0.0..=0.5).speed(0.005).prefix("+").suffix(" sheets"));
                        }).response.on_hover_text("Accept a grouped layout if it needs at most this many extra sheets");
                    }
                    ui.horizontal(|ui| {
                        ui.add_enabled(auto, egui::DragValue::new(&mut self.finalists).range(1..=6));
                        ui.label("Finalists").on_hover_text("How many top candidates get a full nest (only when a setting is Auto)");
                    });
                });
            });
        });
    }

    /// Save the design; `as_new` (or no path yet) asks for a file name.
    pub fn save(&mut self, as_new: bool) {
        let p = if as_new || self.path.is_none() {
            let mut d = rfd::FileDialog::new().add_filter("Design", &["json"]);
            match &self.path {
                Some(cur) => {
                    if let Some(dir) = cur.parent() { d = d.set_directory(dir); }
                    d = d.set_file_name(cur.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "table.json".into()));
                }
                None => d = d.set_file_name("table.json"),
            }
            d.save_file().map(|mut p| { if p.extension().is_none() { p.set_extension("json"); } p })
        } else { self.path.clone() };
        if let Some(p) = p {
            self.sync_active(false);
            self.msg = save_text(&p, &serde_json::to_string_pretty(&self.design).unwrap_or_default());
            self.add_recent(&p);
            self.path = Some(p);
        }
    }

    pub fn svg_dialog(&mut self, ctx: &Context) {
        let Some(d) = &mut self.svg else { return };
        let (mut ok, mut cancel) = (false, false);
        let polys = d.build();
        let (mut x1, mut y1) = (0.0f64, 0.0f64);
        for p in &polys { for q in &p.0 { x1 = x1.max(q[0]); y1 = y1.max(q[1]); } }
        egui::Modal::new(egui::Id::unique("svgimp")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Import SVG as ribbon");
            ui.label(format!("{} path{} found.", d.imp.polys.len(), if d.imp.polys.len() == 1 { "" } else { "s" }));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("SVG units are");
                egui::ComboBox::from_id_salt("svgunit").selected_text(if d.use_custom { "custom scale".to_string() } else { SVG_UNITS[d.unit].0.to_string() }).show_ui(ui, |ui| {
                    for (i, u) in SVG_UNITS.iter().enumerate() { if ui.selectable_value(&mut d.unit, i, u.0).clicked() { d.use_custom = false; } }
                    if ui.selectable_label(d.use_custom, "custom scale").clicked() { d.use_custom = true; d.custom = SVG_UNITS[d.unit].1; }
                });
            });
            if d.use_custom { ui.horizontal(|ui| { ui.label("Inches per unit"); ui.add(egui::DragValue::new(&mut d.custom).speed(0.001).range(1e-6..=1000.0)); }); }
            ui.horizontal(|ui| { ui.label("Smoothing tolerance"); ui.add(egui::DragValue::new(&mut d.tol).speed(0.005).range(0.0..=1.0).suffix("\"")); }).response
                .on_hover_text("Curves are flattened to straight pieces, then points closer than this to the line are dropped");
            ui.add_space(4.0);
            ui.strong(format!("Result: {:.2}\" × {:.2}\", {} ribbon(s), {} points", x1, y1, polys.len(), polys.iter().map(|p| p.0.len()).sum::<usize>()));
            ui.weak("Transforms in the file are ignored. Imported ribbons use Sharp corners; edit points as usual.");
            ui.add_space(8.0);
            ui.horizontal(|ui| { if ui.button("Import").clicked() { ok = true; } if ui.button("Cancel").clicked() { cancel = true; } });
        });
        if ok {
            let n = polys.len();
            let (x0, y0, _, _) = self.design_bbox();
            let have = self.profile.iter().any(|g| !g.polys.is_empty());
            let off = if have { [x0, y0 - y1 - 4.0] } else { [0.0, 0.0] };
            for (pts, closed) in polys {
                let id = self.design.nid.max(self.design.shapes.iter().map(|s| s.id).max().unwrap_or(0) + 1);
                self.design.nid = id + 1;
                let pts = pts.into_iter().map(|q| [q[0] + off[0], q[1] + off[1]]).collect();
                self.design.shapes.push(Shape { id, name: format!("SVG ribbon {id}"), pts, closed, mode: Mode::Sharp, seam_auto: true, ..Default::default() });
                self.sel = self.design.shapes.len() - 1;
            }
            self.svg = None;
            self.changed();
            self.cams[self.view as usize] = None;
            self.msg = format!("Imported {n} ribbon(s) from SVG");
        }
        if cancel { self.svg = None; }
    }

    pub fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(&self.msg);
            ui.separator();
            let n = self.layers.layers.len();
            ui.label(format!("{} layers · {} parts", n, self.layers.part_count()));
            let len: f64 = self.design.ribbons().map(|s| PathInfo::new(s).len).sum();
            ui.label(format!("· ribbon length {:.1}\"", len));
            if let Some(c) = self.cursor { ui.label(format!("· cursor {:.2}, {:.2}", c[0], c[1])); }
        });
    }

    pub fn left_panel(&mut self, ui: &mut Ui) {
        let mut ch = false;
        ui.add_space(4.0);
        ui.strong("Table");
        {
            let p = &mut self.design.params;
            ch |= row(ui, "Width (across)", |ui| dv(ui, &mut p.width, 0.25, 1.0..=120.0, "\""));
            ch |= row(ui, "Ply thickness", |ui| dv(ui, &mut p.ply, 0.01, 0.1..=3.0, "\""));
            ui.weak(format!("→ {} layers", (p.width / p.ply - 1e-9).ceil().max(1.0) as usize));
            ui.add_space(4.0);
            ui.strong("Sheet");
            ch |= row(ui, "Size (L × W)", |ui| { let a = dv(ui, &mut p.sheet_w, 1.0, 12.0..=240.0, "\""); let b = dv(ui, &mut p.sheet_h, 1.0, 6.0..=120.0, "\""); a | b });
            ch |= row(ui, "Edge margin", |ui| dv(ui, &mut p.margin, 0.05, 0.0..=4.0, "\""));
            ch |= row(ui, "Part spacing", |ui| dv(ui, &mut p.spacing, 0.025, 0.0..=2.0, "\""));
        }
        ui.add_space(4.0);
        ui.strong("Floor");
        {
            let low = self.design_bbox_raw_min_y();
            let p = &mut self.design.params;
            let mut on = p.floor.is_some();
            ch |= row(ui, "Floor plane", |ui| {
                let c = ui.checkbox(&mut on, "Trim at floor").on_hover_text("Cut every ribbon flat along this horizontal line before slicing, so all feet are exactly coplanar").changed();
                if c { p.floor = if on { Some(low.unwrap_or(0.0)) } else { None }; }
                c
            });
            if let Some(f) = p.floor.as_mut() {
                ch |= row(ui, "Floor height (y)", |ui| dv(ui, f, 0.05, -500.0..=500.0, "\""));
                if let Some(l) = low { if ui.small_button("Set to lowest point").clicked() { *f = l; ch = true; } }
            }
        }
        ui.separator();
        ui.strong("Ribbons");
        let mut remove = None;
        for i in 0..self.design.shapes.len() {
            if self.design.shapes[i].kind != Kind::Ribbon { continue; }
            ui.horizontal(|ui| {
                if ui.selectable_label(self.sel == i, &self.design.shapes[i].name).clicked() { self.sel = i; }
                if ui.small_button("✕").on_hover_text("Delete ribbon").clicked() { remove = Some(i); }
            });
        }
        if let Some(i) = remove { self.design.shapes.remove(i); ch = true; }
        if ui.button("＋ Add ribbon").clicked() {
            let id = self.design.nid.max(self.design.shapes.iter().map(|s| s.id).max().unwrap_or(0) + 1);
            self.design.nid = id + 1;
            let (x0, y0, x1, _) = self.design_bbox();
            self.design.shapes.push(Shape { id, name: format!("Ribbon {id}"), pts: vec![[x0, y0 - 4.0], [(x0 + x1) / 2.0, y0 - 4.0], [x1, y0 + 2.0]], seam_auto: true, ..Default::default() });
            self.sel = self.design.shapes.len() - 1;
            ch = true;
        }
        let params_snapshot = (self.design.params.max_seg, self.design.params.stagger);
        let params_full = self.design.params.clone();
        if let Some(s) = self.design.shapes.get_mut(self.sel).filter(|s| s.kind == Kind::Ribbon) {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Selected: {}", s.name)).italics());
            ch |= row(ui, "Name", |ui| ui.text_edit_singleline(&mut s.name).changed());
            ch |= row(ui, "Corners", |ui| {
                let mut c = false;
                egui::ComboBox::from_id_salt("mode").selected_text(match s.mode { Mode::Rounded => "Rounded", Mode::Spline => "Spline", Mode::Sharp => "Sharp" }).show_ui(ui, |ui| {
                    c |= ui.selectable_value(&mut s.mode, Mode::Rounded, "Rounded (straights + bends)").changed();
                    c |= ui.selectable_value(&mut s.mode, Mode::Spline, "Spline (smooth curve)").changed();
                    c |= ui.selectable_value(&mut s.mode, Mode::Sharp, "Sharp").changed();
                });
                c
            });
            if s.mode == Mode::Rounded { ch |= row(ui, "Bend radius", |ui| dv(ui, &mut s.radius, 0.1, 0.1..=60.0, "\"")); }
            ch |= row(ui, "Wall thickness", |ui| dv(ui, &mut s.t, 0.05, 0.1..=12.0, "\""));
            ch |= row(ui, "Closed loop", |ui| ui.checkbox(&mut s.closed, "").changed());
            if !s.closed {
                ch |= row(ui, "End caps", |ui| {
                    let mut c = false;
                    egui::ComboBox::from_id_salt("cap").selected_text(match s.cap { Cap::Flat => "Flat", Cap::Round => "Round" }).show_ui(ui, |ui| {
                        c |= ui.selectable_value(&mut s.cap, Cap::Flat, "Flat").changed();
                        c |= ui.selectable_value(&mut s.cap, Cap::Round, "Round").changed();
                    });
                    c
                });
            }
            ui.add_space(4.0);
            ui.label("Seam layout");
            let mut auto = s.seam_auto;
            let prev_mode = s.seam_mode;
            ch |= auto_row(ui, "  layout", &mut auto, |ui| {
                let mut c = false;
                egui::ComboBox::from_id_salt("seam").selected_text(match s.seam_mode { SeamMode::Even => "Even", SeamMode::Tangent => "At bends", SeamMode::Mid => "Mid straights", SeamMode::Manual => "Manual" }).show_ui(ui, |ui| {
                    c |= ui.selectable_value(&mut s.seam_mode, SeamMode::Even, "Even segments").changed();
                    c |= ui.selectable_value(&mut s.seam_mode, SeamMode::Tangent, "At bend tangents").changed();
                    c |= ui.selectable_value(&mut s.seam_mode, SeamMode::Mid, "Mid straights").changed();
                    c |= ui.selectable_value(&mut s.seam_mode, SeamMode::Manual, "Manual (place by hand)").changed();
                });
                if s.seam_mode == SeamMode::Even { c |= ui.add(egui::DragValue::new(&mut s.segs).range(1..=params_snapshot.0.max(1))).changed(); }
                c
            });
            if s.seam_mode == SeamMode::Manual {
                if prev_mode != SeamMode::Manual && s.seams.is_empty() {
                    // start from the layout that was active, so it can be tweaked by hand
                    let mut t = s.clone();
                    t.seam_mode = prev_mode;
                    s.seams = nestle_core::centerline::seam_distances(&t, 0, &params_full);
                }
                auto = false;
                ui.horizontal(|ui| {
                    ui.label(format!("{} seams", s.seams.len()));
                    if ui.small_button("Clear").clicked() { s.seams.clear(); ch = true; }
                });
                ui.label(RichText::new("Profile view: Shift+click the ribbon adds a seam, drag a handle moves it, right-click a handle deletes it.").small().weak());
            }
            s.seam_auto = auto;
            if s.seam_mode != SeamMode::Manual {
                ui.add_space(2.0);
                ui.label("No-seam zones");
                let len = nestle_core::centerline::PathInfo::new(s).len;
                let mut del = None;
                for (i, z) in s.no_seam.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ch |= ui.add(egui::DragValue::new(&mut z.0).speed(0.25).range(0.0..=len).suffix("\"")).changed();
                        ui.label("to");
                        ch |= ui.add(egui::DragValue::new(&mut z.1).speed(0.25).range(0.0..=len).suffix("\"")).changed();
                        if ui.small_button("✕").clicked() { del = Some(i); }
                    });
                }
                if let Some(i) = del { s.no_seam.remove(i); ch = true; }
                if ui.small_button("＋ Add zone").clicked() { s.no_seam.push((len * 0.4, len * 0.6)); ch = true; }
                ui.label(RichText::new("Distances are along the centerline. Profile view: Ctrl+Shift+drag along the ribbon paints a zone, right-click a zone to delete it. Seams inside are moved to the zone edge.").small().weak());
            }
        }
        ui.separator();
        ui.strong("Seams & nesting");
        {
            let p = &mut self.design.params;
            ch |= row(ui, "Stagger (layers)", |ui| ui.add(egui::DragValue::new(&mut p.stagger).range(1..=12)).on_hover_text("Seam pattern repeats every N layers").changed());
            let mut a = p.auto_stag_dist;
            ch |= auto_row(ui, "Stagger distance", &mut a, |ui| dv(ui, &mut p.stag_dist, 0.25, 0.0..=40.0, "\""));
            p.auto_stag_dist = a;
            let mut a = p.auto_max_len;
            ch |= auto_row(ui, "Max piece length", &mut a, |ui| dv(ui, &mut p.max_len, 1.0, 0.0..=240.0, "\""));
            p.auto_max_len = a;
            ui.weak("  0 = no limit");
            ch |= row(ui, "Min piece length", |ui| dv(ui, &mut p.min_piece, 0.5, 0.0..=48.0, "\""));
            let mut a = p.auto_rot;
            ch |= auto_row(ui, "Rotations", &mut a, |ui| {
                let mut c = false;
                let name = |r: &str| match r { "0" => "None", "180" => "0° / 180°", "90" => "90° steps", "45" => "45° steps", "15" => "15° steps", o => o }.to_string();
                egui::ComboBox::from_id_salt("rot").selected_text(name(&p.rot)).show_ui(ui, |ui| {
                    for r in ["0", "180", "90", "45", "15"] { c |= ui.selectable_value(&mut p.rot, r.to_string(), name(r)).changed(); }
                });
                c
            });
            p.auto_rot = a;
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.small_button("All Auto").clicked() { set_all_auto(&mut self.design, true); ch = true; }
            if ui.small_button("None Auto").clicked() { set_all_auto(&mut self.design, false); ch = true; }
        });
        ui.weak("Auto settings are chosen by the optimizer; the rest stay as set.");
        ui.separator();
        ui.strong("Display");
        ui.checkbox(&mut self.show_seams, "Show seams");
        ui.checkbox(&mut self.show_center, "Show centerline");
        ui.weak("Profile: drag points (box-select several, Shift/Ctrl+click toggles) · double-click adds · right-click/Delete removes · wheel zooms · Space or middle drag pans.");
        if ch { self.changed(); }
    }

    pub fn results_panel(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.strong("Result");
        let Some(s) = &self.solved else {
            ui.weak("Nothing nested yet. Press Nest (top bar).");
            return;
        };
        let p = &s.design.params;
        if s.stale { ui.colored_label(egui::Color32::from_rgb(190, 90, 0), "⚠ Design changed since this result. Nest again."); }
        ui.label(RichText::new(format!("{:.2} sheets", s.nest.fractional_sheets(p))).heading());
        ui.label(format!("{} × {}\" sheets used: {} · {} parts · {:.0}s", p.sheet_w, p.sheet_h, s.nest.sheets.len(), s.nest.part_count(), s.secs));
        ui.label(format!("{} · {} distinct part shapes", if s.grouped { "Identical parts grouped" } else { "Parts not grouped" }, nestle_nest::distinct_parts(&s.layers)));
        if !s.nest.unplaced.is_empty() { ui.colored_label(egui::Color32::RED, format!("{} parts do not fit the sheet at all", s.nest.unplaced.len())); }
        let v = &s.validation;
        if v.ok() { ui.colored_label(egui::Color32::from_rgb(30, 130, 50), format!("✔ Verified: no overlaps, all inside margins, closest gap {:.3}\"", v.min_gap)); }
        else { ui.colored_label(egui::Color32::RED, format!("✘ {} overlaps, {} out of bounds", v.overlapping_pairs, v.out_of_bounds)); }
        for (i, sh) in s.nest.sheets.iter().enumerate() {
            ui.label(format!("Sheet {}: {} parts, {:.1}\" of {:.1}\" used", i + 1, sh.items.len(), sh.used_len, p.sheet_w - 2.0 * p.margin));
        }
        ui.add_space(6.0);
        let mut lock = false;
        ui.horizontal(|ui| {
            if ui.button("Lock in these settings").on_hover_text("Write the chosen values into the design as manual settings").clicked() { lock = true; }
        });
        ui.add_space(8.0);
        ui.strong("Candidates tried");
        ui.weak("screen = fast estimate (sheets); final = full nest (sheets). Lower is better.");
        egui::Grid::new("rows").striped(true).num_columns(5).show(ui, |ui| {
            ui.label(RichText::new("Settings").strong()); ui.label(RichText::new("Parts").strong()); ui.label(RichText::new("Screen").strong()); ui.label(RichText::new("Final").strong()); ui.label(RichText::new("Grouped").strong()); ui.end_row();
            for r in s.rows.iter().take(30) {
                let best = r.best;
                let t = |x: String| if best { RichText::new(x).strong() } else { RichText::new(x) };
                ui.label(t(format!("{}{}", if best { "★ " } else { "" }, r.label)));
                ui.label(t(r.parts.to_string()));
                ui.label(t(format!("{:.2}", r.screen)));
                ui.label(t(r.final_sheets.map_or("–".into(), |f| format!("{f:.2}"))));
                ui.label(t(r.grouped_sheets.map_or("–".into(), |f| format!("{f:.2}"))));
                ui.end_row();
            }
        });
        if lock { self.lock_in(); }
    }

    fn lock_in(&mut self) {
        let Some(s) = &mut self.solved else { return };
        let r = &s.design;
        let d = &mut self.design;
        if d.params.auto_max_len { d.params.max_len = r.params.max_len; }
        if d.params.auto_rot { d.params.rot = r.params.rot.clone(); }
        if d.params.auto_stag_dist { d.params.stag_dist = r.params.stag_dist; }
        d.params.auto_max_len = false; d.params.auto_rot = false; d.params.auto_stag_dist = false;
        for sh in d.shapes.iter_mut().filter(|x| x.seam_auto) {
            if let Some(rs) = r.shapes.iter().find(|x| x.id == sh.id) { sh.seam_mode = rs.seam_mode; sh.segs = rs.segs; }
            sh.seam_auto = false;
        }
        let stale = s.stale;
        self.changed();
        if let Some(s) = &mut self.solved { s.stale = stale; }
        self.set_active_result_stale(stale);
        self.msg = "Locked in the optimizer's choices as manual settings".into();
    }
}
