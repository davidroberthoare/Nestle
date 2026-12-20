//! Scenarios: named variants of one shape (settings + saved nest result) with a tab strip and a comparison table.

use crate::app::{App, View};
use crate::solved::Solved;
use eframe::egui::{self, Color32, RichText, Ui};
use nestle_core::layers::slice;
use nestle_core::model::{Params, SeamMode};
use nestle_core::scenario::{geom_hash, NestCfg, Scenario, SeamCfg};

/// One-line description of a scenario's settings.
pub fn summarize(p: &Params, seams: &[SeamCfg], rib_ids: &[u32]) -> String {
    let mut parts = Vec::new();
    let mine: Vec<&SeamCfg> = seams.iter().filter(|s| rib_ids.contains(&s.id)).collect();
    if mine.iter().any(|s| s.seam_auto) { parts.push("seams: auto".to_string()); }
    else if let Some(s) = mine.first() {
        parts.push(match s.seam_mode {
            SeamMode::Even => format!("even ×{}", s.segs),
            SeamMode::Tangent => "at bends".into(),
            SeamMode::Mid => "mid straights".into(),
            SeamMode::Manual => format!("manual ({})", s.seams.len()),
        });
    }
    parts.push(if p.auto_max_len { "max auto".into() } else if p.max_len > 0.0 { format!("max {}\"", p.max_len) } else { "no max".into() });
    parts.push(if p.auto_rot { "rot auto".into() } else { format!("rot {}", p.rot) });
    parts.push(if p.auto_stag_dist { "stag auto".into() } else { format!("stag {}\"", p.stag_dist) });
    parts.join(" · ")
}

impl App {
    pub fn nest_cfg(&self) -> NestCfg { NestCfg { secs: self.secs, finalists: self.finalists, group: self.group, group_tol: self.group_tol } }

    pub fn active_idx(&self) -> Option<usize> {
        let id = self.design.active_scenario?;
        self.design.scenarios.iter().position(|s| s.id == id)
    }

    /// Copy live settings into the active scenario; `mark_stale` when the user edited something that affects the result.
    pub fn sync_active(&mut self, mark_stale: bool) {
        let Some(i) = self.active_idx() else { return };
        let cfg = self.nest_cfg();
        let (params, seams) = (self.design.params.clone(), nestle_core::scenario::capture_seams(&self.design));
        let sc = &mut self.design.scenarios[i];
        sc.params = params;
        sc.seams = seams;
        sc.nest = cfg;
        if mark_stale { if let Some(r) = &mut sc.result { r.stale = true; } }
    }

    /// Per-frame: nesting options live in the top bar and don't go through `changed()`.
    pub fn sync_nest_cfg(&mut self) {
        if let Some(i) = self.active_idx() {
            let c = self.nest_cfg();
            if self.design.scenarios[i].nest != c { self.design.scenarios[i].nest = c; }
        }
    }

    pub fn set_active_result_stale(&mut self, stale: bool) {
        if let Some(i) = self.active_idx() { if let Some(r) = &mut self.design.scenarios[i].result { r.stale = stale; } }
    }

    fn next_id(&self) -> u32 { self.design.scenarios.iter().map(|s| s.id).max().unwrap_or(0) + 1 }

    /// A run just finished: store it in the active scenario (creating the first scenario if there is none).
    pub fn store_result_in_scenario(&mut self) {
        if self.active_idx().is_none() {
            let mut sc = Scenario { id: self.next_id(), name: format!("Scenario {}", self.design.scenarios.len() + 1), ..Default::default() };
            sc.capture(&self.design, &self.nest_cfg());
            self.design.active_scenario = Some(sc.id);
            self.design.scenarios.push(sc);
        }
        self.sync_active(false);
        if let (Some(i), Some(s)) = (self.active_idx(), &self.solved) {
            self.design.scenarios[i].result = Some(s.to_saved());
        }
    }

    /// Switch to scenario `idx`: load its settings and its saved result.
    pub fn activate(&mut self, idx: usize) {
        let Some(sc) = self.design.scenarios.get(idx).cloned() else { return };
        sc.apply(&mut self.design);
        self.secs = sc.nest.secs; self.finalists = sc.nest.finalists; self.group = sc.nest.group; self.group_tol = sc.nest.group_tol;
        self.design.active_scenario = Some(sc.id);
        self.layers = slice(&self.design);
        self.rebuild_profile();
        self.sel = self.sel.min(self.design.shapes.len().saturating_sub(1));
        self.solved = sc.result.as_ref().and_then(|r| Solved::from_saved(r, &self.design));
        self.cams[View::Sheets as usize] = None;
        self.msg = match (&sc.result, &self.solved) {
            (Some(_), None) => format!("“{}”: the shape changed since this was nested; run it again", sc.name),
            (None, _) => format!("“{}”: no result yet. Press Nest.", sc.name),
            _ => format!("Switched to “{}”", sc.name),
        };
    }

    /// New scenario from the live settings. `duplicate` also copies the active scenario's result.
    pub fn new_scenario(&mut self, duplicate: bool) {
        self.sync_active(false);
        let name = match (duplicate, self.active_idx()) {
            (true, Some(i)) => format!("{} copy", self.design.scenarios[i].name),
            _ => format!("Scenario {}", self.design.scenarios.len() + 1),
        };
        let mut sc = Scenario { id: self.next_id(), name, ..Default::default() };
        sc.capture(&self.design, &self.nest_cfg());
        if duplicate || self.design.scenarios.is_empty() {
            // keep what is on screen: the first scenario adopts the current result; a duplicate copies it
            sc.result = self.solved.as_ref().map(|s| s.to_saved());
        }
        let keep_solved = sc.result.is_some();
        self.design.active_scenario = Some(sc.id);
        self.design.scenarios.push(sc);
        if !keep_solved { self.solved = None; }
        self.msg = "Scenario created".into();
    }

    pub fn delete_scenario(&mut self, idx: usize) {
        if idx >= self.design.scenarios.len() { return; }
        let was_active = self.active_idx() == Some(idx);
        self.design.scenarios.remove(idx);
        if was_active {
            if self.design.scenarios.is_empty() { self.design.active_scenario = None; }
            else { self.activate(idx.min(self.design.scenarios.len() - 1)); }
        }
    }

    fn tab_label(sc: &Scenario) -> String {
        match &sc.result {
            Some(r) => format!("{} · {:.2}{}", sc.name, r.stats.fractional, if r.stale { "*" } else { "" }),
            None => sc.name.clone(),
        }
    }

    pub fn scenario_strip(&mut self, ui: &mut Ui) {
        let mut go = None;
        let active = self.active_idx();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Scenario").strong());
            egui::ScrollArea::horizontal().id_salt("scn_tabs").max_width((ui.available_width() - 150.0).max(100.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, sc) in self.design.scenarios.iter().enumerate() {
                        if ui.selectable_label(active == Some(i), Self::tab_label(sc)).on_hover_text("Switch to this scenario (settings and result)").clicked() { go = Some(i); }
                    }
                    if self.design.scenarios.is_empty() { ui.weak("none yet: run Nest, or add one →"); }
                });
            });
            if ui.button("＋").on_hover_text("New scenario with the current settings, no result yet").clicked() { self.new_scenario(false); }
            if let Some(i) = active {
                if self.renaming {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.design.scenarios[i].name).desired_width(140.0));
                    r.request_focus();
                    if r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { self.renaming = false; }
                }
                ui.menu_button("Manage ▾", |ui| {
                    if ui.button("Duplicate (with result)").on_hover_text("Copy this scenario including its result, to try a variation").clicked() { self.new_scenario(true); ui.close(); }
                    if ui.button("Rename").clicked() { self.renaming = true; ui.close(); }
                    if ui.button("Delete…").clicked() { self.confirm_delete = Some(i); ui.close(); }
                });
            }
            ui.weak("* = settings changed since nested");
        });
        if let Some(i) = go { if active != Some(i) { self.activate(i); } }
    }

    pub fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(i) = self.confirm_delete else { return };
        let Some(sc) = self.design.scenarios.get(i) else { self.confirm_delete = None; return };
        let name = sc.name.clone();
        let (mut yes, mut no) = (false, false);
        egui::Modal::new(egui::Id::unique("delscen")).show(ctx, |ui| {
            ui.heading("Delete scenario?");
            ui.label(format!("“{name}” and its saved result will be removed from this design. This can't be undone."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() { yes = true; }
                if ui.button("Cancel").clicked() { no = true; }
            });
        });
        if yes { self.delete_scenario(i); self.confirm_delete = None; }
        if no { self.confirm_delete = None; }
    }

    pub fn view_scenarios(&mut self, ui: &mut Ui) {
        let rib_ids: Vec<u32> = self.design.ribbons().map(|s| s.id).collect();
        let cur_hash = geom_hash(&self.design);
        let active = self.active_idx();
        let best = self.design.scenarios.iter().enumerate()
            .filter_map(|(i, s)| s.result.as_ref().filter(|r| !r.stale && r.geom_hash == cur_hash && r.stats.valid).map(|r| (i, r.stats.fractional)))
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).map(|b| b.0);
        if self.design.scenarios.is_empty() {
            ui.add_space(20.0);
            ui.label("No scenarios yet. Press Nest and the run is saved as the first scenario, or click ＋ New above.");
            return;
        }
        let (mut open, mut dup, mut del) = (None, None, None);
        egui::ScrollArea::both().show(ui, |ui| {
            egui::Grid::new("scen_table").striped(true).num_columns(11).spacing([14.0, 6.0]).show(ui, |ui| {
                for h in ["", "Name", "Settings", "Sheets", "Parts", "Distinct", "Grouped", "Check", "Time", "Notes", ""] { ui.label(RichText::new(h).strong()); }
                ui.end_row();
                for i in 0..self.design.scenarios.len() {
                    let sc = &mut self.design.scenarios[i];
                    ui.label(if active == Some(i) { RichText::new("▶").color(Color32::from_rgb(30, 120, 200)) } else { RichText::new("") });
                    ui.add_sized([170.0, 22.0], egui::TextEdit::singleline(&mut sc.name));
                    ui.vertical(|ui| {
                        ui.set_min_width(360.0);
                        ui.label(summarize(&sc.params, &sc.seams, &rib_ids));
                        if let Some(r) = &sc.result {
                            let any_auto = sc.params.auto_max_len || sc.params.auto_rot || sc.params.auto_stag_dist || sc.seams.iter().any(|x| x.seam_auto);
                            if any_auto { ui.label(RichText::new(format!("chose: {}", r.label)).small().weak()); }
                        }
                    });
                    match &sc.result {
                        Some(r) => {
                            let outdated = r.geom_hash != cur_hash;
                            let t = format!("{:.2}  ({} sheet{})", r.stats.fractional, r.stats.sheets, if r.stats.sheets == 1 { "" } else { "s" });
                            ui.label(if best == Some(i) { RichText::new(format!("★ {t}")).strong().color(Color32::from_rgb(30, 130, 50)) } else { RichText::new(t) });
                            ui.label(r.stats.parts.to_string());
                            ui.label(r.stats.distinct.to_string());
                            ui.label(if r.stats.grouped { "yes" } else { "no" });
                            if outdated { ui.colored_label(Color32::from_rgb(190, 90, 0), "shape changed"); }
                            else if r.stale { ui.colored_label(Color32::from_rgb(190, 90, 0), "stale"); }
                            else if r.stats.valid { ui.colored_label(Color32::from_rgb(30, 130, 50), "✔ verified"); }
                            else { ui.colored_label(Color32::RED, "✘ overlaps"); }
                            ui.label(format!("{:.0}s", r.stats.secs));
                        }
                        None => { ui.weak("not run"); for _ in 0..5 { ui.label(""); } }
                    }
                    ui.add_sized([260.0, 22.0], egui::TextEdit::singleline(&mut sc.notes).hint_text("notes"));
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() { open = Some(i); }
                        if ui.button("Duplicate").clicked() { dup = Some(i); }
                        if ui.button("Delete").clicked() { del = Some(i); }
                    });
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            ui.weak("Sheets = fractional sheets of plywood (full sheets + how far along the last one is used). ★ = best verified, up-to-date result. Open loads a scenario's settings and layout.");
        });
        if let Some(i) = open { self.activate(i); self.view = View::Sheets; }
        if let Some(i) = dup { self.activate(i); self.new_scenario(true); }
        if let Some(i) = del { self.confirm_delete = Some(i); }
    }
}
