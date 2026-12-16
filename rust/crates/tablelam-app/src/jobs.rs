//! Background nesting / optimisation job with progress and cancel.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tablelam_core::model::Design;
use tablelam_nest::optimize::{optimize, OptOptions, OptResult};
use tablelam_nest::{NestOptions, Progress};

pub enum Msg {
    Progress(Progress),
    Done(Result<Box<OptResult>, String>),
}

pub struct Job {
    pub rx: Receiver<Msg>,
    pub cancel: Arc<AtomicBool>,
    pub started: Instant,
    pub title: String,
    pub progress: Progress,
}

impl Job {
    pub fn spawn(ctx: &eframe::egui::Context, title: &str, design: Design, secs: u64, finalists: usize, part_penalty: f64, group: usize, group_tol: f64) -> Job {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let opts = OptOptions {
            nest: NestOptions { time: Duration::from_secs(secs), cancel: cancel.clone(), ..Default::default() },
            finalists,
            part_penalty,
            group,
            group_tol,
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let r = optimize(&design, &opts, &mut |p| {
                let _ = tx2.send(Msg::Progress(p));
                ctx2.request_repaint();
            });
            let _ = tx.send(Msg::Done(r.map(Box::new).map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
        Job { rx, cancel, started: Instant::now(), title: title.to_string(), progress: Progress { stage: "Starting".into(), frac: 0.0, strip_len: None } }
    }

    pub fn request_cancel(&self) { self.cancel.store(true, Ordering::Relaxed); }
}
