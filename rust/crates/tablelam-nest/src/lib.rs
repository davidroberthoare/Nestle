//! Sparrow-backed nester.
//!
//! Sparrow solves *strip packing*: fixed strip height, minimise strip length. We use the sheet height
//! (minus margins) as the strip height. If everything fits within one sheet length we are done;
//! otherwise we pack everything into one long strip, slice that solution into sheet-sized chunks in
//! x-order (so each chunk is spatially coherent) and re-pack every chunk to fit a single sheet.

pub mod optimize;
mod fill;
mod gang;

use anyhow::{bail, Context, Result};
use jagua_rs::io::ext_repr::{ExtItem as BaseItem, ExtOrientation, ExtRotation, ExtSPolygon, ExtShape};
use jagua_rs::io::import::Importer;
use jagua_rs::probs::spp::entities::SPSolution;
use jagua_rs::probs::spp::io::ext_repr::{ExtItem, ExtSPInstance};
use jagua_rs::Instant;
use rand::rngs::Xoshiro256PlusPlus;
use rand::SeedableRng;
use sparrow::config::{ShrinkDecayStrategy, DEFAULT_SPARROW_CONFIG};
use sparrow::consts::{DEFAULT_FAIL_DECAY_RATIO_CMPR, DEFAULT_MAX_CONSEQ_FAILS_EXPL, LBF_SAMPLE_CONFIG};
use sparrow::optimizer::lbf::LBFBuilder;
use sparrow::optimizer::optimize;
use sparrow::util::listener::{ReportType, SolutionListener};
use sparrow::util::terminator::Terminator;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tablelam_core::layers::{BBox, Layers};
use tablelam_core::model::Params;
use tablelam_core::nest::{rotate, rotation_set, NestResult, Placement, SheetLayout};
use tablelam_core::Pt;

/// Work in hundredths of an inch: keeps f32 coordinates well inside precision for a 96" sheet.
const SCALE: f64 = 100.0;

#[derive(Clone)]
pub struct NestOptions {
    /// Approximate total time budget. Chunk re-packs can exceed it slightly.
    pub time: Duration,
    pub seed: u64,
    /// Max copies of an identical part nested as one rigid stack (0/1 = off).
    pub gang: usize,
    pub workers: usize,
    pub cancel: Arc<AtomicBool>,
}

impl Default for NestOptions {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(20),
            seed: 1,
            gang: 0,
            workers: std::thread::available_parallelism().map_or(3, |n| n.get()).min(8),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub stage: String,
    /// Overall completion, 0..1 (time-based estimate).
    pub frac: f32,
    /// Best feasible strip length found so far in the current run (inches), if any.
    pub strip_len: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Item { layer: usize, piece: usize }

struct StripOut {
    width_in: f64,
    placed: Vec<(Item, f64, Pt)>, // item, rotation (deg), translation (inches, strip coords, before margin)
}

struct Term { timeout: Option<Instant>, cancel: Arc<AtomicBool> }
impl Terminator for Term {
    fn kill(&self) -> bool { self.cancel.load(Ordering::Relaxed) || self.timeout.is_some_and(|t| Instant::now() > t) }
    fn new_timeout(&mut self, d: Duration) { self.timeout = Some(Instant::now() + d); }
    fn timeout_at(&self) -> Option<Instant> { self.timeout }
}

struct Listener<'a> { cb: &'a mut dyn FnMut(Option<f32>) }
impl SolutionListener for Listener<'_> {
    fn report(&mut self, t: ReportType, s: &SPSolution) {
        if matches!(t, ReportType::ExplFeas | ReportType::CmprFeas | ReportType::Final) {
            (self.cb)(Some(s.strip_width() / SCALE as f32));
        }
    }
    fn report_compression_progress(&mut self, _shrink: f32) { (self.cb)(None); }
}

fn geom_key(pc: &tablelam_core::layers::Piece) -> Vec<i64> {
    pc.outer.iter().chain(pc.holes.iter().flatten()).flat_map(|p| [(p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64]).collect()
}

struct Built {
    instance: jagua_rs::probs::spp::entities::SPInstance,
    groups: Vec<(Vec<gang::Unit>, Pt)>, // identical units, local origin (bbox min, inches)
    config: sparrow::config::SparrowConfig,
}

/// Number of geometrically distinct parts (what you'd have to label as separate templates).
pub fn distinct_parts(layers: &Layers) -> usize {
    let mut set = std::collections::HashSet::new();
    for l in &layers.layers { for pc in l.pieces.iter() { set.insert(geom_key(pc)); } }
    set.len()
}

fn ring_key(r: &[Pt]) -> Vec<i64> {
    r.iter().flat_map(|p| [(p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64]).collect()
}

/// Group identical units (single parts or gangs of identical parts) and build the sparrow instance for a strip of height `strip_h` (inches).
fn build(layers: &Layers, items: &[Item], strip_h: f64, p: &Params, workers: usize, gang_n: usize) -> Result<Built> {
    for &it in items {
        if !layers.layers[it.layer].pieces[it.piece].holes.is_empty() {
            bail!("piece with holes (uncut closed loop) cannot be nested; add seams to the closed ribbon");
        }
    }
    let units = gang::make_units(layers, items, p, gang_n, strip_h);
    let mut groups: Vec<(Vec<gang::Unit>, Pt)> = Vec::new();
    let mut index: HashMap<Vec<i64>, usize> = HashMap::new();
    let mut ext_items = Vec::new();
    for u in units {
        let g = *index.entry(ring_key(&u.ring)).or_insert_with(|| {
            let b = BBox::of(u.ring.iter());
            let ring: Vec<(f32, f32)> = u.ring.iter().map(|q| (((q[0] - b.x0) * SCALE) as f32, ((q[1] - b.y0) * SCALE) as f32)).collect();
            groups.push((vec![], [b.x0, b.y0]));
            ext_items.push(ExtItem {
                base: BaseItem {
                    id: groups.len() as u64 - 1,
                    orientation: ExtOrientation {
                        rotation: ExtRotation::Discrete { angles: rotation_set(&p.rot).into_iter().map(|a| a as f32).collect() },
                        reflection_axes: vec![],
                    },
                    shape: ExtShape::SimplePolygon(ExtSPolygon(ring)),
                    min_quality: None,
                },
                demand: 0,
            });
            groups.len() - 1
        });
        groups[g].0.push(u);
        ext_items[g].demand += 1;
    }
    let mut config = DEFAULT_SPARROW_CONFIG;
    config.expl_cfg.max_conseq_failed_attempts = Some(DEFAULT_MAX_CONSEQ_FAILS_EXPL);
    config.cmpr_cfg.shrink_decay = ShrinkDecayStrategy::FailureBased(DEFAULT_FAIL_DECAY_RATIO_CMPR);
    config.expl_cfg.separator_config.n_workers = workers;
    config.cmpr_cfg.separator_config.n_workers = workers;
    let ext = ExtSPInstance {
        name: "tablelam".into(),
        min_item_separation: (p.spacing * SCALE) as f32,
        items: ext_items,
        strip_height: (strip_h * SCALE) as f32,
    };
    let importer = Importer::new(config.cde_config, config.poly_simpl_tolerance, config.narrow_concavity_cutoff_ratio);
    let instance = jagua_rs::probs::spp::io::import_instance(&importer, &ext).context("importing instance")?;
    Ok(Built { instance, groups, config })
}

/// Fast screening estimate: strip length (inches) of sparrow's constructive (LBF) placement, no optimisation.
/// Also returns how many pieces cannot fit the sheet at all.
pub fn estimate_strip_len(layers: &Layers, p: &Params, seed: u64, gang_n: usize) -> Result<(f64, usize)> {
    let (items, unfit) = collect_items(layers, p, true);
    if items.is_empty() { return Ok((0.0, unfit.len())); }
    let h = p.sheet_h - 2.0 * p.margin;
    let built = build(layers, &items, h, p, 1, gang_n)?;
    let lbf = LBFBuilder::new(built.instance, Xoshiro256PlusPlus::seed_from_u64(seed), LBF_SAMPLE_CONFIG)?.construct()?;
    Ok((lbf.prob.strip_width() as f64 / SCALE, unfit.len()))
}

/// Items that can fit the sheet in some allowed rotation, plus the ones that cannot.
fn collect_items(layers: &Layers, p: &Params, _filter: bool) -> (Vec<Item>, Vec<(usize, usize)>) {
    let (w, h) = (p.sheet_w - 2.0 * p.margin, p.sheet_h - 2.0 * p.margin);
    let angles = rotation_set(&p.rot);
    let (mut items, mut unplaced) = (Vec::new(), Vec::new());
    for l in &layers.layers {
        for (i, pc) in l.pieces.iter().enumerate() {
            let fits = angles.iter().any(|&a| {
                let b = BBox::of(pc.outer.iter().map(|&q| rotate(q, a)).collect::<Vec<_>>().iter());
                b.w() <= w && b.h() <= h
            });
            if fits { items.push(Item { layer: l.index, piece: i }); } else { unplaced.push((l.index, i)); }
        }
    }
    (items, unplaced)
}

/// Pack `items` into a strip of height `strip_h` (inches).
fn pack_strip(layers: &Layers, items: &[Item], strip_h: f64, p: &Params, secs: f64, opt: &NestOptions, seed: u64,
              on_width: &mut dyn FnMut(Option<f32>)) -> Result<StripOut> {
    let Built { instance, groups, mut config } = build(layers, items, strip_h, p, opt.workers, opt.gang)?;
    config.expl_cfg.time_limit = Duration::from_secs_f64(secs * 0.8);
    config.cmpr_cfg.time_limit = Duration::from_secs_f64(secs * 0.2);
    let mut term = Term { timeout: None, cancel: opt.cancel.clone() };
    let mut listener = Listener { cb: on_width };
    let sol = optimize(instance, Xoshiro256PlusPlus::seed_from_u64(seed), &mut listener, &mut term,
                       &config.expl_cfg, &config.cmpr_cfg, None).context("sparrow optimize")?;
    let out = jagua_rs::probs::spp::io::export(&sol, *sparrow::EPOCH);

    let mut next: Vec<usize> = vec![0; groups.len()];
    let mut placed = Vec::new();
    for pi in out.layout.placed_items {
        let g = pi.item_id as usize;
        let unit = &groups[g].0[next[g]];
        next[g] += 1;
        let rot = pi.transformation.rotation as f64;
        let t = [pi.transformation.translation.0 as f64 / SCALE, pi.transformation.translation.1 as f64 / SCALE];
        // jagua: world = R(local) + t, local = p - origin  =>  world = R(p) + (t - R(origin))
        let ro = rotate(groups[g].1, rot);
        let tu = [t[0] - ro[0], t[1] - ro[1]];
        for &(item, o) in &unit.members {
            let r_o = rotate(o, rot);
            placed.push((item, rot, [tu[0] + r_o[0], tu[1] + r_o[1]]));
        }
    }
    if placed.len() != items.len() { bail!("sparrow returned {} of {} items", placed.len(), items.len()); }
    Ok(StripOut { width_in: out.strip_width as f64 / SCALE, placed })
}

fn placement(it: Item, rot: f64, t: Pt, margin: f64) -> Placement {
    Placement { layer: it.layer, piece: it.piece, rot_deg: rot, tx: t[0] + margin, ty: t[1] + margin }
}

fn finish_sheet(layers: &Layers, items: Vec<Placement>, margin: f64) -> SheetLayout {
    let x1 = items.iter().map(|pl| BBox::of(pl.outer(layers).iter()).x1).fold(margin, f64::max);
    SheetLayout { items, used_len: x1 - margin }
}

/// Nest every piece of every layer onto sheets.
pub fn nest(layers: &Layers, p: &Params, opt: &NestOptions, progress: &mut dyn FnMut(Progress)) -> Result<NestResult> {
    let (w, h) = (p.sheet_w - 2.0 * p.margin, p.sheet_h - 2.0 * p.margin);
    let mut result = NestResult::default();
    let (items, unfit) = collect_items(layers, p, true);
    result.unplaced = unfit;
    let area_of: HashMap<Item, f64> = items.iter().map(|&i| (i, layers.layers[i.layer].pieces[i.piece].area())).collect();
    if items.is_empty() { return Ok(result); }

    let t0 = std::time::Instant::now();
    let budget = opt.time.as_secs_f64();
    let report = |stage: &str, frac: f32, len: Option<f32>, progress: &mut dyn FnMut(Progress)| progress(Progress { stage: stage.into(), frac: frac.clamp(0.0, 1.0), strip_len: len });

    // Pass A: everything in one long strip.
    let first_secs = budget * 0.65;
    let mut best_len: Option<f32> = None;
    let mut tick = |len: Option<f32>, progress: &mut dyn FnMut(Progress), stage: &str, base: f32, span: f32| {
        if let Some(l) = len { best_len = Some(l); }
        let el = t0.elapsed().as_secs_f32();
        report(stage, base + span * (el / (budget as f32 * 0.65)).min(1.0), best_len, progress);
    };
    let a = {
        let mut cb = |len: Option<f32>| tick(len, &mut *progress, "Packing all parts", 0.0, 0.65);
        pack_strip(layers, &items, h, p, first_secs, opt, opt.seed, &mut cb)?
    };
    if a.width_in <= w + 1e-6 {
        let pls = a.placed.iter().map(|&(it, r, t)| placement(it, r, t, p.margin)).collect();
        result.sheets.push(finish_sheet(layers, pls, p.margin));
        report("Done", 1.0, None, progress);
        return Ok(result);
    }

    // Cut the long strip into sheets, keeping the strip's exact (tight) placements. Each cut is placed at the
    // x-position that slices through the least material; pieces crossing a cut are carried over and re-packed
    // together with the tail of the strip.
    let total_area: f64 = items.iter().map(|i| area_of[i]).sum();
    let density = total_area / (a.width_in * h);
    struct Pl { it: Item, rot: f64, t: Pt, x0: f64, x1: f64 }
    let mut unassigned: Vec<Pl> = a.placed.iter().map(|&(it, rot, t)| {
        let pc = &layers.layers[it.layer].pieces[it.piece];
        let b = BBox::of(placement(it, rot, t, 0.0).transform(&pc.outer).iter());
        Pl { it, rot, t, x0: b.x0, x1: b.x1 }
    }).collect();
    let mut carry: Vec<Item> = Vec::new();
    let mut cursor = 0.0f64;
    loop {
        let max_x = unassigned.iter().map(|p| p.x1).fold(cursor, f64::max);
        if max_x - cursor <= w * 0.97 { break; }
        // best cut in [cursor + 0.85 w, cursor + w]
        let (mut best_c, mut best_score) = (cursor + w, f64::MAX);
        let mut c = cursor + 0.85 * w;
        while c <= cursor + w + 1e-9 {
            let crossing: f64 = unassigned.iter().filter(|p| p.x0 < c && p.x1 > c).map(|p| area_of[&p.it]).sum();
            let waste = (cursor + w - c) * h * density * 0.6;
            if crossing + waste < best_score { best_score = crossing + waste; best_c = c; }
            c += 0.25;
        }
        let (inside, rest): (Vec<Pl>, Vec<Pl>) = unassigned.into_iter().partition(|p| p.x1 <= best_c + 1e-9);
        let (cross, rest): (Vec<Pl>, Vec<Pl>) = rest.into_iter().partition(|p| p.x0 < best_c);
        carry.extend(cross.iter().map(|p| p.it));
        unassigned = rest;
        let pls = inside.iter().map(|q| { let mut pl = placement(q.it, q.rot, q.t, p.margin); pl.tx -= cursor; pl }).collect();
        result.sheets.push(finish_sheet(layers, pls, p.margin));
        cursor = best_c;
        if opt.cancel.load(Ordering::Relaxed) { bail!("cancelled"); }
    }
    // Everything left (tail + carried pieces) is re-packed with sparrow.
    // General rule: before re-packing, squeeze spillover into free space on the sheets already cut.
    report("Filling gaps on cut sheets", 0.65, None, progress);
    let mid: HashMap<Item, f64> = unassigned.iter().map(|q| (q.it, (q.x0 + q.x1) / 2.0)).collect();
    let spill: Vec<Item> = unassigned.iter().map(|q| q.it).chain(carry.iter().copied()).collect();
    let tf = std::time::Instant::now();
    let left = fill::fill(layers, p, &mut result.sheets, &spill, &opt.cancel);
    if std::env::var("TABLELAM_DEBUG").is_ok() { eprintln!("fill1: {} spill -> {} left in {:.1}s", spill.len(), left.len(), tf.elapsed().as_secs_f32()); }
    if opt.cancel.load(Ordering::Relaxed) { bail!("cancelled"); }
    let mut remaining: Vec<(Item, f64)> = left.iter().map(|&i| (i, mid.get(&i).copied().unwrap_or(0.0))).collect();
    remaining.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap());
    let pool_area: f64 = remaining.iter().map(|(i, _)| area_of[i]).sum();
    let k_est = (pool_area / (density.max(0.2) * w * h)).ceil().max(1.0);
    let chunk_secs = (budget * 0.35 / k_est).max(2.0);

    let mut frac = 1.0;
    let mut sheet_no = 0;
    while !remaining.is_empty() {
        sheet_no += 1;
        let mut attempts = 0;
        loop {
            let rem_area: f64 = remaining.iter().map(|(i, _)| area_of[i]).sum();
            let target = density * w * h * frac;
            let take = if rem_area <= target * 1.04 {
                remaining.len()
            } else {
                let (mut acc, mut n) = (0.0, 0);
                for (i, _) in &remaining { if acc + area_of[i] > target && n > 0 { break; } acc += area_of[i]; n += 1; }
                n
            };
            let chunk: Vec<Item> = remaining[..take].iter().map(|(i, _)| *i).collect();
            let done_frac = 0.65 + 0.35 * (1.0 - remaining.len() as f32 / items.len().max(1) as f32);
            let stage = format!("Sheet {sheet_no}: packing {take} parts");
            let mut cb = |len: Option<f32>| { report(&stage, done_frac, len, &mut *progress); };
            let out = pack_strip(layers, &chunk, h, p, chunk_secs, opt, opt.seed + sheet_no as u64 * 7 + attempts, &mut cb)?;
            if out.width_in <= w + 1e-6 || take == 1 {
                if take == 1 && out.width_in > w + 1e-6 { bail!("a single piece does not fit the sheet"); }
                let pls = out.placed.iter().map(|&(it, r, t)| placement(it, r, t, p.margin)).collect();
                result.sheets.push(finish_sheet(layers, pls, p.margin));
                remaining.drain(..take);
                break;
            }
            // Too long: shrink the chunk proportionally to the overshoot and retry.
            frac *= ((w / out.width_in) * 0.99).min(0.97);
            attempts += 1;
            if opt.cancel.load(Ordering::Relaxed) { bail!("cancelled"); }
            if attempts > 8 { bail!("could not fit chunk onto a sheet"); }
        }
    }
    // End of round: try to move parts of the last sheet into gaps of earlier sheets (may remove it entirely).
    if result.sheets.len() > 1 {
        report("Consolidating last sheet", 0.98, None, progress);
        let mut last = result.sheets.pop().unwrap();
        let its: Vec<Item> = last.items.iter().map(|q| Item { layer: q.layer, piece: q.piece }).collect();
        let tf = std::time::Instant::now();
        let left = fill::fill(layers, p, &mut result.sheets, &its, &opt.cancel);
        if std::env::var("TABLELAM_DEBUG").is_ok() { eprintln!("fill2: {} -> {} left in {:.1}s", its.len(), left.len(), tf.elapsed().as_secs_f32()); }
        let keep: std::collections::HashSet<Item> = left.into_iter().collect();
        last.items.retain(|q| keep.contains(&Item { layer: q.layer, piece: q.piece }));
        if !last.items.is_empty() { result.sheets.push(finish_sheet(layers, std::mem::take(&mut last.items), 0.0 + p.margin)); }
    }
    report("Done", 1.0, None, progress);
    Ok(result)
}

