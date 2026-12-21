use crate::canvas::{self, Camera, Tri};
use crate::jobs::{Job, Msg};
use eframe::egui::{self, Color32, Context, Pos2};
use std::path::PathBuf;
use nestle_core::layers::{slice, ribbon_outline, Layers};
use nestle_core::model::{Design, Kind};
use nestle_core::Pt;
use crate::solved::Solved;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View { Profile = 0, Sheets = 1, Scenarios = 2, Model = 3 }

pub struct ProfileGeo { pub id: u32, pub polys: Vec<(Tri, Vec<Vec<Pt>>)> }

/// Command-line hooks for headless testing: `--open f.json --view sheets --run --auto-all --secs 8 --shot out.png`.
#[derive(Default)]
pub struct Script {
    pub run: bool,
    pub auto_all: bool,
    pub shot: Option<PathBuf>,
    pub ran: bool,
    pub shot_sent: bool,
    pub ready_frames: u32,
    /// Headless hooks for scenarios: create a new scenario, turn all Auto off, name it, save the design file.
    pub new_scn: bool,
    pub none_auto: bool,
    pub name: Option<String>,
    pub scenario: Option<usize>,
    pub save: Option<PathBuf>,
    pub setup_done: bool,
    pub saved: bool,
}

pub struct App {
    pub design: Design,
    pub path: Option<PathBuf>,
    pub layers: Layers,
    pub profile: Vec<ProfileGeo>,
    pub view: View,
    pub cams: [Option<Camera>; 4],
    pub sel: usize,
    pub drag: Option<(usize, usize)>,
    pub solved: Option<Solved>,
    pub job: Option<Job>,
    pub secs: u64,
    pub finalists: usize,
    pub part_penalty: f64,
    /// Prefer layouts that stack identical parts together (0 = off); accepted if within `group_tol` sheets.
    pub group: usize,
    pub group_tol: f64,
    pub msg: String,
    pub cursor: Option<Pt>,
    pub show_seams: bool,
    pub seam_drag: Option<usize>,
    pub show_center: bool,
    pub script: Script,
    pub frame: u32,
    pub renaming: bool,
    pub confirm_delete: Option<usize>,
    /// Pending SVG import (file chosen, waiting for unit/scale confirmation).
    pub svg: Option<crate::panels::SvgDialog>,
    /// Keep-out zone being painted with Alt+drag: (start arc, current arc).
    pub keep_drag: Option<(f64, f64)>,
    /// Selected control points (shape index, point index).
    pub floor_drag: bool,
    pub updater: crate::update::Updater,
    /// Most recently opened/saved design files, newest first.
    pub recent: Vec<PathBuf>,
    pub orbit: crate::view3d::Orbit,
    pub model: Option<Vec<crate::view3d::Solid>>,
    pub psel: Vec<(usize, usize)>,
    /// Rubber-band selection rectangle in screen space.
    pub marquee: Option<(Pos2, Pos2)>,
    /// Points being dragged: original positions, and the world position where the drag started.
    pub drag_orig: Vec<((usize, usize), Pt)>,
    pub drag_start: Pt,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        let recent: Vec<PathBuf> = cc.storage.and_then(|s| s.get_string("recent")).map(|t| t.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()).unwrap_or_default();
        let mut design = crate::examples::example(0);
        let mut script = Script::default();
        let (mut view, mut secs, mut path) = (View::Profile, 20u64, None);
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--open" => { i += 1; if let Some(f) = args.get(i) { if let Ok(txt) = std::fs::read_to_string(f) { if let Ok(d) = Design::from_json(&txt) { design = d; path = Some(PathBuf::from(f)); } } } }
                "--view" => { i += 1; view = match args.get(i).map(|s| s.as_str()) { Some("sheets") => View::Sheets, Some("scenarios") => View::Scenarios, Some("3d") => View::Model, _ => View::Profile }; }
                "--secs" => { i += 1; secs = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(20); }
                "--shot" => { i += 1; script.shot = args.get(i).map(PathBuf::from); }
                "--run" => script.run = true,
                "--new-scenario" => script.new_scn = true,
                "--none-auto" => script.none_auto = true,
                "--scenario" => { i += 1; script.scenario = args.get(i).and_then(|s| s.parse().ok()); }
                "--name" => { i += 1; script.name = args.get(i).cloned(); }
                "--save" => { i += 1; script.save = args.get(i).map(PathBuf::from); }
                "--auto-all" => script.auto_all = true,
                _ => {}
            }
            i += 1;
        }
        if script.auto_all { set_all_auto(&mut design, true); }
        let layers = slice(&design);
        let mut app = App {
            design, path, layers, profile: vec![], view, cams: [None; 4], sel: 0, drag: None,
            solved: None, job: None, secs, finalists: 3, part_penalty: 0.001, group: 4, group_tol: 0.08, msg: "Ready".into(), cursor: None,
            show_seams: true, seam_drag: None, show_center: true, script, frame: 0, renaming: false, confirm_delete: None, svg: None, keep_drag: None, floor_drag: false, updater: crate::update::Updater::load(cc.storage), recent, orbit: Default::default(), model: None, psel: vec![], marquee: None, drag_orig: vec![], drag_start: [0.0, 0.0],
        };
        app.rebuild_profile();
        if let Some(p) = app.path.clone() { app.add_recent(&p); }
        app
    }

    pub fn add_recent(&mut self, p: &std::path::Path) {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        self.recent.retain(|r| *r != p);
        self.recent.insert(0, p);
        self.recent.truncate(10);
    }

    pub fn open_path(&mut self, p: PathBuf) {
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Design::from_json(&t).map_err(|e| e.to_string())) {
            Ok(d) => { self.set_design(d); self.msg = format!("Opened {}", p.display()); self.add_recent(&p); self.path = Some(p); }
            Err(e) => { self.msg = format!("Could not open {}: {e}", p.display()); self.recent.retain(|r| *r != p); }
        }
    }

    pub fn set_design(&mut self, d: Design) {
        self.design = d;
        self.sel = 0;
        self.solved = None;
        self.cams = [None; 4];
        self.model = None;
        self.renaming = false;
        match self.active_idx().or(if self.design.scenarios.is_empty() { None } else { Some(0) }) {
            Some(i) => self.activate(i),
            None => { self.design.active_scenario = None; self.layers = slice(&self.design); self.rebuild_profile(); }
        }
    }

    pub fn rebuild_profile(&mut self) {
        self.profile = self.design.shapes.iter().filter(|s| s.kind == Kind::Ribbon && s.pts.len() >= 2).map(|s| ProfileGeo {
            id: s.id,
            polys: ribbon_outline(s).into_iter().filter(|p| !p.is_empty()).map(|p| (canvas::tessellate(&p[0], &p[1..]), p)).collect(),
        }).collect();
    }

    /// Call after any edit of the design.
    pub fn changed(&mut self) {
        self.layers = slice(&self.design);
        self.rebuild_profile();
        self.model = None;
        if let Some(s) = &mut self.solved { s.stale = true; }
        self.sync_active(true);
        self.sel = self.sel.min(self.design.shapes.len().saturating_sub(1));
    }

    pub fn design_bbox(&self) -> (f64, f64, f64, f64) {
        let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for g in &self.profile { for (t, _) in &g.polys { for p in &t.verts { b = (b.0.min(p[0]), b.1.min(p[1]), b.2.max(p[0]), b.3.max(p[1])); } } }
        if b.0 > b.2 { return (0.0, 0.0, 50.0, 20.0); }
        if let Some(f) = self.design.params.floor { b.1 = b.1.max(f).min(b.3); }
        b
    }

    /// Lowest y of the untrimmed ribbons, if there are any.
    pub fn design_bbox_raw_min_y(&self) -> Option<f64> {
        let m = self.profile.iter().flat_map(|g| g.polys.iter()).flat_map(|(t, _)| t.verts.iter()).map(|p| p[1]).fold(f64::MAX, f64::min);
        (m < f64::MAX).then_some(m)
    }

    pub fn start_job(&mut self, ctx: &Context) {
        if self.job.is_some() { return; }
        if self.design.ribbons().next().is_none() { self.msg = "Nothing to nest: add a ribbon with at least two points.".into(); return; }
        let auto = self.design.any_auto();
        let title = if auto { "Optimizing settings and nesting" } else { "Nesting" };
        let finalists = if auto { self.finalists } else { 1 };
        self.job = Some(Job::spawn(ctx, title, self.design.clone(), self.secs, finalists, self.part_penalty, self.group, self.group_tol));
        self.msg = format!("{title}…");
    }

    fn poll_job(&mut self, ctx: &Context) {
        let mut done = None;
        if let Some(j) = &mut self.job {
            while let Ok(m) = j.rx.try_recv() {
                match m { Msg::Progress(p) => j.progress = p, Msg::Done(r) => done = Some(r) }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if let Some(r) = done {
            let secs = self.job.take().map_or(0.0, |j| j.started.elapsed().as_secs_f32());
            match r {
                Ok(res) => {
                    let solved = Solved::from_opt(*res, secs);
                    self.msg = format!("Done in {secs:.0}s: {} sheets ({:.2} fractional), {} parts", solved.nest.sheets.len(), solved.nest.fractional_sheets(&solved.design.params), solved.nest.part_count());
                    self.solved = Some(solved);
                    self.store_result_in_scenario();
                    self.view = View::Sheets;
                    self.cams[View::Sheets as usize] = None;
                }
                Err(e) => self.msg = if e.contains("cancelled") { "Cancelled".into() } else { format!("Nesting failed: {e}") },
            }
        }
    }

    fn script_step(&mut self, ctx: &Context) {
        self.frame += 1;
        if self.frame == 2 && !self.script.setup_done {
            self.script.setup_done = true;
            if let Some(n) = self.script.scenario { self.activate(n); }
            if self.script.new_scn { self.new_scenario(false); }
            if self.script.none_auto { set_all_auto(&mut self.design, false); self.changed(); }
        }
        if let (true, Some(n), Some(i)) = (self.script.setup_done, self.script.name.clone(), self.active_idx()) { if self.design.scenarios[i].name != n { self.design.scenarios[i].name = n; } self.script.name = None; }
        if let Some(p) = self.script.save.clone() {
            let idle = self.job.is_none() && (!self.script.run || self.solved.is_some());
            if idle && self.frame > 6 && !self.script.saved {
                self.script.saved = true;
                self.sync_active(false);
                let _ = std::fs::write(&p, serde_json::to_string_pretty(&self.design).unwrap_or_default());
            }
        }
        if self.script.run && !self.script.ran && self.frame == 3 { self.script.ran = true; self.start_job(ctx); }
        if let Some(path) = self.script.shot.clone() {
            let idle = self.job.is_none() && (!self.script.run || self.solved.is_some());
            if idle && self.frame > 6 { self.script.ready_frames += 1; }
            if self.script.ready_frames == 4 && !self.script.shot_sent {
                self.script.shot_sent = true;
                let c2 = ctx.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                    let [w, h] = img.resolution();
                    let mut raw = Vec::with_capacity(w * h * 4);
                    for p in img.pixels() { raw.extend_from_slice(&p.to_array()); }
                    if let Ok(f) = std::fs::File::create(&path) {
                        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        if let Ok(mut wr) = enc.write_header() { let _ = wr.write_image_data(&raw); }
                    }
                    c2.send_viewport_cmd(egui::ViewportCommand::Close);
                    c2.request_repaint();
                })));
            }
            ctx.request_repaint();
        }
    }

    fn busy_overlay(&mut self, ctx: &Context) {
        let Some(job) = &self.job else { return };
        let cancelling = job.cancel.load(std::sync::atomic::Ordering::Relaxed);
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("busy")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.horizontal(|ui| { ui.spinner(); ui.heading(&job.title); });
            ui.add_space(6.0);
            ui.add(egui::ProgressBar::new(job.progress.frac.clamp(0.0, 1.0)).show_percentage().animate(true));
            ui.add_space(4.0);
            ui.label(&job.progress.stage);
            ui.horizontal(|ui| {
                ui.weak(format!("{:.0}s elapsed", job.started.elapsed().as_secs_f32()));
                if let Some(l) = job.progress.strip_len { ui.weak(format!("· current best strip {:.1}\"", l)); }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!cancelling, egui::Button::new(if cancelling { "Cancelling…" } else { "Cancel" })).clicked() { cancel = true; }
                ui.weak("Settings marked Auto are being chosen for you.");
            });
        });
        if cancel { if let Some(j) = &self.job { j.request_cancel(); } }
    }
}

pub fn set_all_auto(d: &mut Design, on: bool) {
    d.params.auto_max_len = on;
    d.params.auto_rot = on;
    d.params.auto_stag_dist = on;
    for s in d.shapes.iter_mut() { s.seam_auto = on; }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let t: Vec<String> = self.recent.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        storage.set_string("recent", t.join("\n"));
        self.updater.store(storage);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_job(&ctx);
        self.script_step(&ctx);
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui, &ctx));
        egui::Panel::top("scen").show(ui, |ui| self.scenario_strip(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("left").default_size(310.0).resizable(true).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.left_panel(ui));
        });
        if self.view == View::Sheets {
            egui::Panel::right("right").default_size(330.0).resizable(true).show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.results_panel(ui));
            });
        }
        egui::CentralPanel::default().show(ui, |ui| match self.view {
            View::Profile => self.view_profile(ui),
            View::Sheets => self.view_sheets(ui),
            View::Scenarios => self.view_scenarios(ui),
            View::Model => self.view_model(ui),
        });
        self.sync_nest_cfg();
        self.delete_dialog(&ctx);
        self.svg_dialog(&ctx);
        // no network for scripted (screenshot) runs or development builds
        let may_check = self.script.shot.is_none() && !cfg!(debug_assertions);
        self.updater.tick(&ctx, may_check);
        self.update_dialog(&ctx);
        let (save_as, save) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S), i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)));
        if save_as { self.save(true); } else if save { self.save(false); }
        self.busy_overlay(&ctx);
    }
}

pub fn _p(_: Pos2, _: Color32) {}
