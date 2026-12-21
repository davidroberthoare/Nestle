//! "A new version is available": daily check, top-bar badge, and the install-and-restart dialog.

use crate::app::App;
use eframe::egui::{self, Context, RichText, Ui};
use nestle_update::install::{self, InstallError, Installed};
use nestle_update::{CheckError, Outcome, Release, CURRENT_VERSION};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
    stage: Mutex<String>,
}

pub struct Updater {
    /// Check once a day at startup.
    pub auto: bool,
    pub last_checked: Option<i64>,
    pub skipped: Option<String>,
    started: bool,
    manual: bool,
    open: bool,
    checking: Option<Receiver<Result<Outcome, CheckError>>>,
    release: Option<Release>,
    status: String,
    installing: Option<Receiver<Result<Installed, InstallError>>>,
    progress: Arc<Progress>,
    restart: Option<PathBuf>,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Updater {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let get = |k: &str| storage.and_then(|s| s.get_string(k));
        Self {
            auto: get("update_auto").map_or(true, |v| v != "false"),
            last_checked: get("update_last").and_then(|v| v.parse().ok()),
            skipped: get("update_skip").filter(|v| !v.is_empty()),
            started: false, manual: false, open: false, checking: None, release: None,
            status: String::new(), installing: None, progress: Default::default(), restart: None,
        }
    }

    pub fn store(&self, storage: &mut dyn eframe::Storage) {
        storage.set_string("update_auto", self.auto.to_string());
        storage.set_string("update_last", self.last_checked.map_or(String::new(), |v| v.to_string()));
        storage.set_string("update_skip", self.skipped.clone().unwrap_or_default());
    }

    /// The newer release to announce, unless the user chose to skip it.
    fn announced(&self) -> Option<&Release> {
        self.release.as_ref().filter(|r| !nestle_update::is_skipped(r, self.skipped.as_deref()))
    }

    /// Ask GitHub on a background thread. Manual checks always open the dialog with the answer.
    pub fn check(&mut self, ctx: &Context, manual: bool) {
        self.manual |= manual;
        if manual { self.open = true; self.status = "Checking…".into(); }
        if self.checking.is_some() { return; }
        let (tx, rx) = mpsc::channel();
        self.checking = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(nestle_update::check(CURRENT_VERSION));
            ctx.request_repaint();
        });
    }

    /// Once per frame.
    pub fn tick(&mut self, ctx: &Context, may_check_by_itself: bool) {
        if !self.started {
            self.started = true;
            if may_check_by_itself {
                if let Ok(exe) = std::env::current_exe() { install::clean_up_old_files(&exe); }
                if self.auto && nestle_update::is_due(self.last_checked, now()) { self.check(ctx, false); }
            }
        }
        if let Some(Ok(result)) = self.checking.as_ref().map(|r| r.try_recv()) {
            self.checking = None;
            match result {
                Ok(outcome) => {
                    self.last_checked = Some(now());
                    match outcome {
                        Outcome::Available(r) => {
                            if self.manual { self.skipped = None; }
                            self.status = String::new();
                            self.release = Some(r);
                        }
                        Outcome::UpToDate { .. } => self.status = format!("Nestle {CURRENT_VERSION} is the newest version."),
                        Outcome::NoReleasesYet => self.status = format!("You have {CURRENT_VERSION}. No releases have been published yet."),
                    }
                }
                // the automatic check stays quiet when offline
                Err(e) => self.status = e.to_string(),
            }
            self.manual = false;
        }
        if let Some(Ok(result)) = self.installing.as_ref().map(|r| r.try_recv()) {
            self.installing = None;
            match result {
                Ok(done) => { self.restart = Some(done.restart_path); self.status = "Installed. Restart to use the new version.".into(); }
                Err(InstallError::Cancelled) => self.status = String::new(),
                Err(e) => self.status = e.to_string(),
            }
        }
    }

    fn start_install(&mut self, ctx: &Context, release: Release) {
        // Taken now: after the swap, Linux reports the running file as "(deleted)".
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => { self.status = format!("Could not find the running program: {e}"); return; }
        };
        self.progress = Default::default();
        self.status = "Starting…".into();
        let (tx, rx) = mpsc::channel();
        self.installing = Some(rx);
        let (progress, ctx) = (self.progress.clone(), ctx.clone());
        std::thread::spawn(move || {
            let report = |done: u64, total: Option<u64>| {
                progress.done.store(done, Ordering::Relaxed);
                progress.total.store(total.unwrap_or(0), Ordering::Relaxed);
                ctx.request_repaint();
            };
            let _ = tx.send(install::install_update(&release, &exe, &|text| {
                if let Ok(mut s) = progress.stage.lock() { *s = text.to_string(); }
                ctx.request_repaint();
            }, &report, &progress.cancel));
            ctx.request_repaint();
        });
    }

    /// Top-bar button, shown only when there is something to announce.
    pub fn badge(&mut self, ui: &mut Ui) {
        let Some(r) = self.announced() else { return };
        let label = format!("⬆ Update {}", r.version);
        if ui.button(RichText::new(label).strong().color(egui::Color32::from_rgb(30, 90, 170))).clicked() { self.open = true; }
    }
}

impl App {
    pub fn update_dialog(&mut self, ctx: &Context) {
        if !self.updater.open { return; }
        let (mut close, mut save, mut restart) = (false, false, false);
        let u = &mut self.updater;
        egui::Modal::new(egui::Id::unique("update")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading("Software update");
            let release = u.release.clone();
            if let Some(r) = &release {
                ui.label(format!("Nestle {} is available. You have {CURRENT_VERSION}.", r.version));
                if !r.notes.is_empty() {
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| { ui.label(&r.notes); });
                }
                ui.hyperlink_to("Release page", &r.page_url);
            }
            if !u.status.is_empty() { ui.add_space(4.0); ui.label(&u.status); }
            if u.installing.is_some() {
                if let Ok(s) = u.progress.stage.lock() { if !s.is_empty() { u.status = s.clone(); } }
                let (done, total) = (u.progress.done.load(Ordering::Relaxed), u.progress.total.load(Ordering::Relaxed));
                if total > 0 { ui.add(egui::ProgressBar::new(done as f32 / total as f32).show_percentage()); } else { ui.spinner(); }
            }
            ui.add_space(8.0);
            if u.restart.is_some() {
                ui.weak("Save your work first: unsaved changes are lost on restart.");
                ui.horizontal(|ui| {
                    if ui.button("Save design").clicked() { save = true; }
                    if ui.button("Restart now").clicked() { restart = true; }
                    if ui.button("Later").clicked() { close = true; }
                });
            } else {
                ui.horizontal(|ui| {
                    if u.installing.is_some() {
                        if ui.button("Cancel").clicked() { u.progress.cancel.store(true, Ordering::Relaxed); }
                        return;
                    }
                    if let Some(r) = release {
                        if install::can_install(&r) && ui.button("Download and install").clicked() { u.start_install(ui.ctx(), r.clone()); }
                        if ui.button("Skip this version").clicked() { u.skipped = Some(r.version.to_string()); close = true; }
                    }
                    if ui.button("Close").clicked() { close = true; }
                });
            }
        });
        if save { self.save(false); }
        if restart {
            if let Some(path) = self.updater.restart.clone() {
                match std::process::Command::new(&path).spawn() {
                    Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e) => self.updater.status = format!("Could not restart: {e}. Start Nestle again by hand."),
                }
            }
        }
        if close { self.updater.open = false; }
    }
}
