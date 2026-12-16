//! Auto-optimizer: picks values for every setting marked "auto".
//!
//! 1. Screening: coordinate descent over the auto dimensions. Each candidate is scored by sparrow's fast
//!    constructive (LBF) strip length, evaluated in parallel across cores.
//! 2. Finalists: the best few distinct candidates get a real sparrow nest; the best final result wins.
//!
//! Settings that are NOT auto are never touched.

use crate::{estimate_strip_len, nest, NestOptions, Progress};
use anyhow::{bail, Result};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use tablelam_core::layers::{slice, Layers};
use tablelam_core::model::{AutoConfig, Design, SeamMode};
use tablelam_core::nest::NestResult;

#[derive(Clone)]
pub struct OptOptions {
    /// Time budget (and cancel flag, workers, seed) for each finalist's full nest.
    pub nest: NestOptions,
    pub finalists: usize,
    /// Cost of one extra part, in sheets. Fewer pieces = less cutting and gluing, and it breaks near-ties.
    /// 0.001 means 100 extra parts must save about a tenth of a sheet to be worth it.
    pub part_penalty: f64,
    /// Preferred max copies of an identical part nested as one rigid stack (0/1 = never group).
    /// Grouped layouts are easier to cut, label and track, so a grouped nest of a top candidate wins
    /// whenever it needs at most `group_tol` more sheets than the best ungrouped one.
    pub group: usize,
    pub group_tol: f64,
}

impl Default for OptOptions {
    fn default() -> Self { Self { nest: NestOptions::default(), finalists: 3, part_penalty: 0.001, group: 4, group_tol: 0.08 } }
}

#[derive(Debug, Clone)]
pub struct OptRow {
    pub cfg: AutoConfig,
    pub label: String,
    pub parts: usize,
    /// Screening score in sheets (LBF strip length / sheet length); lower is better.
    pub est_sheets: f64,
    /// Fractional sheets of the full nest (finalists only).
    pub final_sheets: Option<f64>,
    /// Fractional sheets of the grouped (stacked identical parts) nest, when one was tried.
    pub grouped_sheets: Option<f64>,
    pub unplaced: usize,
    /// Fingerprint of the resulting part set: candidates with the same fingerprint are the same job.
    pub sig: u64,
}

pub struct OptResult {
    pub rows: Vec<OptRow>,
    pub best: AutoConfig,
    /// The design with all auto settings resolved to `best`.
    pub design: Design,
    pub layers: Layers,
    pub nest: NestResult,
    /// Whether the winning nest stacks identical parts into groups.
    pub grouped: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Dim { Layout, MaxLen, Rot, StagDist }

impl Dim {
    fn active(d: &Design) -> Vec<Dim> {
        let mut v = vec![];
        if d.shapes.iter().any(|s| s.seam_auto) { v.push(Dim::Layout); }
        if d.params.auto_max_len { v.push(Dim::MaxLen); }
        if d.params.auto_rot { v.push(Dim::Rot); }
        if d.params.auto_stag_dist { v.push(Dim::StagDist); }
        v
    }
    fn candidates(self, d: &Design, base: &AutoConfig) -> Vec<AutoConfig> {
        let mut out = Vec::new();
        let mut push = |f: &dyn Fn(&mut AutoConfig)| { let mut c = base.clone(); f(&mut c); out.push(c); };
        match self {
            Dim::Layout => {
                for n in 1..=d.params.max_seg.max(1) { push(&|c| c.layout = (SeamMode::Even, n)); }
                push(&|c| c.layout = (SeamMode::Tangent, 1));
                push(&|c| c.layout = (SeamMode::Mid, 1));
            }
            Dim::MaxLen => for m in [0.0, 48.0, 36.0, 30.0, 24.0, 18.0, 12.0] { push(&|c| c.max_len = m); },
            Dim::Rot => for r in ["180", "90", "45"] { push(&|c| c.rot = r.to_string()); },
            Dim::StagDist => for x in [2.0, 4.0, 6.0, 8.0] { push(&|c| c.stag_dist = x); },
        }
        out
    }
}

fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(items.len()).max(1);
    let chunk = items.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let hs: Vec<_> = items.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

fn score(r: &OptRow, pen: f64) -> f64 { r.unplaced as f64 * 100.0 + r.est_sheets + pen * r.parts as f64 }

/// Fingerprint of a sliced design: sorted (w, h, area) of every piece plus the rotation set.
fn signature(layers: &Layers, rot: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut v: Vec<(i64, i64, i64)> = layers.layers.iter().flat_map(|l| l.pieces.iter()).map(|p| {
        let b = p.bbox();
        ((b.w() * 20.0).round() as i64, (b.h() * 20.0).round() as i64, (p.area() * 10.0).round() as i64)
    }).collect();
    v.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    rot.hash(&mut h);
    h.finish()
}

/// Screen a batch of candidates in parallel: slice each, then run the LBF estimate once per distinct part set.
fn screen_batch(d: &Design, gang: usize, todo: &[AutoConfig], sig_est: &mut HashMap<u64, (f64, usize)>) -> Vec<OptRow> {
    let sliced = par_map(todo, |c| {
        let r = d.resolved(c);
        let layers = slice(&r);
        (r, layers)
    });
    let sigs: Vec<u64> = sliced.iter().map(|(r, l)| signature(l, &r.params.rot)).collect();
    let mut fresh: Vec<(u64, usize)> = Vec::new();
    for (i, s) in sigs.iter().enumerate() {
        if !sig_est.contains_key(s) && !fresh.iter().any(|f| f.0 == *s) { fresh.push((*s, i)); }
    }
    let est = par_map(&fresh, |&(_, i)| {
        let (r, layers) = &sliced[i];
        let w = r.params.sheet_w - 2.0 * r.params.margin;
        match estimate_strip_len(layers, &r.params, 1, gang) {
            Ok((len, unfit)) => (len / w, unfit),
            Err(_) => (1e6, 0), // e.g. uncut closed loop
        }
    });
    for (f, e) in fresh.iter().zip(est) { sig_est.insert(f.0, e); }
    todo.iter().zip(sliced.iter()).zip(sigs).map(|((c, (_, l)), sig)| {
        let (e, u) = sig_est[&sig];
        OptRow { cfg: c.clone(), label: c.label(d), parts: l.part_count(), est_sheets: e, final_sheets: None, grouped_sheets: None, unplaced: u, sig }
    }).collect()
}

/// Run the optimizer. If nothing is marked auto this is just a nest of the design as it is.
pub fn optimize(design: &Design, opt: &OptOptions, progress: &mut dyn FnMut(Progress)) -> Result<OptResult> {
    let cancelled = || opt.nest.cancel.load(Ordering::Relaxed);
    let dims = Dim::active(design);
    let mut cfg = AutoConfig::from_design(design);
    let mut cache: HashMap<String, OptRow> = HashMap::new();
    let mut sig_est: HashMap<u64, (f64, usize)> = HashMap::new();
    let pen = opt.part_penalty;
    let key = |c: &AutoConfig| format!("{:?}|{}|{}|{}", c.layout, c.max_len, c.rot, c.stag_dist);

    if !dims.is_empty() {
        let est_total = dims.iter().map(|d| d.candidates(design, &cfg).len()).sum::<usize>() as f32 * 1.6;
        let mut done = 0f32;
        for pass in 0..2 {
            let mut changed = false;
            for &dim in &dims {
                let cands = dim.candidates(design, &cfg);
                let todo: Vec<AutoConfig> = cands.iter().filter(|c| !cache.contains_key(&key(c))).cloned().collect();
                progress(Progress { stage: format!("Screening {} candidates (pass {})", todo.len(), pass + 1), frac: 0.35 * (done / est_total).min(1.0), strip_len: None });
                for r in screen_batch(design, 0, &todo, &mut sig_est) { cache.insert(key(&r.cfg), r); }
                done += todo.len().max(1) as f32;
                if cancelled() { bail!("cancelled"); }
                let best = cands.iter().min_by(|a, b| score(&cache[&key(a)], pen).partial_cmp(&score(&cache[&key(b)], pen)).unwrap()).unwrap();
                if *best != cfg && score(&cache[&key(best)], pen) < score(&cache[&key(&cfg)], pen) - 1e-9 { cfg = best.clone(); changed = true; }
            }
            if !changed || dims.len() < 2 { break; }
        }
    } else {
        for r in screen_batch(design, 0, std::slice::from_ref(&cfg), &mut sig_est) { cache.insert(key(&r.cfg), r); }
    }

    // Finalists: best distinct candidates by screening score.
    // Distinct part sets, and distinct families (layout kind, max length, rotation) where possible.
    let mut order: Vec<&OptRow> = cache.values().collect();
    order.sort_by(|a, b| score(a, pen).partial_cmp(&score(b, pen)).unwrap());
    let want = opt.finalists.max(1);
    let fam = |c: &AutoConfig| format!("{:?}|{}|{}", c.layout.0, c.max_len, c.rot);
    let mut picked: Vec<&OptRow> = Vec::new();
    for r in &order {
        if picked.len() >= want { break; }
        if picked.iter().any(|p| p.sig == r.sig || fam(&p.cfg) == fam(&r.cfg)) { continue; }
        picked.push(r);
    }
    for r in &order {
        if picked.len() >= want { break; }
        if !picked.iter().any(|p| p.sig == r.sig) { picked.push(r); }
    }
    let finalists: Vec<AutoConfig> = picked.iter().map(|r| r.cfg.clone()).collect();

    // Full nests. Every finalist is nested ungrouped; then the best two are also nested with identical
    // parts stacked into groups. A grouped result wins if it is within `group_tol` sheets of the best.
    type Cand = (f64, AutoConfig, Layers, NestResult, Design, bool);
    let mut ungrouped: Vec<Cand> = Vec::new();
    let try_group = opt.group >= 2;
    let n_jobs = finalists.len() + if try_group { finalists.len().min(2) } else { 0 };
    let mut job = 0usize;
    let mut run = |c: &AutoConfig, gang: usize, progress: &mut dyn FnMut(Progress)| -> Result<(f64, f64, Layers, NestResult, Design)> {
        let rd = design.resolved(c);
        let layers = slice(&rd);
        let (base, span) = (0.35 + 0.65 * job as f32 / n_jobs as f32, 0.65 / n_jobs as f32);
        job += 1;
        let label = format!("{}{}", c.label(design), if gang >= 2 { ", grouped" } else { "" });
        let no = NestOptions { gang, ..opt.nest.clone() };
        let nr = nest(&layers, &rd.params, &no, &mut |p| {
            progress(Progress { stage: format!("Nest {}/{} ({}): {}", job, n_jobs, label, p.stage), frac: base + span * p.frac, strip_len: p.strip_len })
        })?;
        let frac = nr.fractional_sheets(&rd.params) + nr.unplaced.len() as f64 * 100.0;
        Ok((frac, frac + pen * layers.part_count() as f64, layers, nr, rd))
    };
    for c in finalists.iter() {
        let (frac, s, layers, nr, rd) = run(c, 0, progress)?;
        if let Some(row) = cache.get_mut(&key(c)) { row.final_sheets = Some(frac); }
        ungrouped.push((s, c.clone(), layers, nr, rd, false));
    }
    let mut pool: Vec<Cand> = Vec::new();
    if try_group {
        let mut idx: Vec<usize> = (0..ungrouped.len()).collect();
        idx.sort_by(|&a, &b| ungrouped[a].0.partial_cmp(&ungrouped[b].0).unwrap());
        for &i in idx.iter().take(2) {
            let c = ungrouped[i].1.clone();
            let (frac, s, layers, nr, rd) = match run(&c, opt.group, progress) {
                Ok(r) => r,
                Err(e) if cancelled() => return Err(e),
                Err(_) => continue, // grouping not possible for this candidate: just skip it
            };
            if let Some(row) = cache.get_mut(&key(&c)) { row.grouped_sheets = Some(frac); }
            pool.push((s, c, layers, nr, rd, true));
        }
    }
    let best_u = ungrouped.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
    let eligible_g = pool.into_iter().filter(|c| c.0 <= best_u + opt.group_tol).min_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let chosen: Cand = match eligible_g {
        Some(g) => g,
        None => ungrouped.into_iter().min_by(|a, b| a.0.partial_cmp(&b.0).unwrap()).ok_or_else(|| anyhow::anyhow!("no candidates"))?,
    };
    let (_, bcfg, blayers, bnest, bdesign, grouped) = chosen;
    let mut rows: Vec<OptRow> = cache.into_values().collect();
    rows.sort_by(|a, b| match (a.final_sheets, b.final_sheets) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap(),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        _ => score(a, pen).partial_cmp(&score(b, pen)).unwrap(),
    });
    progress(Progress { stage: "Done".into(), frac: 1.0, strip_len: None });
    Ok(OptResult { rows, best: bcfg, design: bdesign, layers: blayers, nest: bnest, grouped })
}
