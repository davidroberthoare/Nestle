use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::time::Duration;
use tablelam_core::export::sheets_svg;
use tablelam_core::layers::slice;
use tablelam_core::model::{Design, SeamMode};
use tablelam_core::nest::validate;
use tablelam_nest::optimize::{optimize, OptOptions};
use tablelam_nest::{nest, NestOptions};

#[derive(Parser)]
#[command(name = "tablelam", about = "Bent-lamination table planner (headless)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

/// Overrides applied on top of the design file.
#[derive(Args, Clone)]
struct Overrides {
    /// even | tangent | mid (applies to every ribbon)
    #[arg(long)]
    seam_mode: Option<String>,
    #[arg(long)]
    segs: Option<u32>,
    #[arg(long)]
    max_len: Option<f64>,
    /// 0 | 180 | 90 | 45 | 15
    #[arg(long)]
    rot: Option<String>,
    /// Minimum piece length along the ribbon (0 = off).
    #[arg(long)]
    min_piece: Option<f64>,
    #[arg(long)]
    stagger: Option<u32>,
    #[arg(long)]
    stag_dist: Option<f64>,
}

/// Which settings the optimizer may choose (everything else stays as in the design file).
#[derive(Args, Clone)]
struct AutoFlags {
    /// Let the optimizer choose each ribbon's seam layout.
    #[arg(long)]
    auto_seam: bool,
    #[arg(long)]
    auto_max_len: bool,
    #[arg(long)]
    auto_rot: bool,
    #[arg(long)]
    auto_stag: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Choose the settings marked auto, then nest. Prints the candidate table.
    Optimize {
        design: PathBuf,
        #[command(flatten)]
        o: Overrides,
        #[command(flatten)]
        a: AutoFlags,
        /// Time budget in seconds for each finalist's full nest.
        #[arg(long, default_value_t = 20)]
        time: u64,
        #[arg(long, default_value_t = 3)]
        finalists: usize,
        /// Cost of one extra part, in sheets.
        #[arg(long, default_value_t = 0.001)]
        part_penalty: f64,
        /// Prefer layouts that stack up to this many identical parts together (0/1 = off).
        #[arg(long, default_value_t = 4)]
        gang: usize,
        /// A grouped layout wins if it needs at most this many extra sheets.
        #[arg(long, default_value_t = 0.08)]
        group_tol: f64,
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
    /// Slice a design into layers and print part statistics.
    Slice { design: PathBuf, #[command(flatten)] o: Overrides },
    /// Slice, nest onto sheets with sparrow, validate, and write an SVG.
    Nest {
        design: PathBuf,
        #[command(flatten)]
        o: Overrides,
        /// Total time budget in seconds.
        #[arg(long, default_value_t = 20)]
        time: u64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long)]
        workers: Option<usize>,
        /// Max identical copies stacked as one rigid unit (0 = off).
        #[arg(long)]
        gang: Option<usize>,
        /// SVG output path.
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
}

fn load(path: &PathBuf, o: &Overrides) -> anyhow::Result<Design> {
    let mut d = Design::from_json(&std::fs::read_to_string(path)?)?;
    for s in d.shapes.iter_mut() {
        if let Some(m) = &o.seam_mode {
            s.seam_mode = match m.as_str() { "tangent" => SeamMode::Tangent, "mid" => SeamMode::Mid, _ => SeamMode::Even };
        }
        if let Some(n) = o.segs { s.segs = n; }
    }
    if let Some(m) = o.max_len { d.params.max_len = m; }
    if let Some(r) = &o.rot { d.params.rot = r.clone(); }
    if let Some(m) = o.min_piece { d.params.min_piece = m; }
    if let Some(n) = o.stagger { d.params.stagger = n; }
    if let Some(x) = o.stag_dist { d.params.stag_dist = x; }
    Ok(d)
}

fn warn_small(d: &Design, l: &tablelam_core::layers::Layers) {
    let t = d.ribbons().map(|s| s.t).fold(f64::INFINITY, f64::min);
    let small = l.small_pieces(t, d.params.min_piece);
    if !small.is_empty() {
        let worst = small.iter().map(|s| s.2).fold(f64::INFINITY, f64::min);
        eprintln!("WARNING: {} piece(s) shorter than the {}\" minimum (shortest ~{:.1}\")", small.len(), d.params.min_piece, worst);
    }
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Slice { design, o } => {
            let d = load(&design, &o)?;
            let t = std::time::Instant::now();
            let l = slice(&d);
            warn_small(&d, &l);
            let (mut maxlen, mut maxwid) = (0f64, 0f64);
            for layer in &l.layers {
                for p in layer.pieces.iter() {
                    let b = p.bbox();
                    maxlen = maxlen.max(b.w().max(b.h()));
                    maxwid = maxwid.max(b.w().min(b.h()));
                }
            }
            println!("layers {}  parts {}  largest {:.1}\" x {:.1}\"  ({} ms)", l.layers.len(), l.part_count(), maxlen, maxwid, t.elapsed().as_millis());
        }
        Cmd::Optimize { design, o, a, time, finalists, part_penalty, gang, group_tol, out } => {
            let mut d = load(&design, &o)?;
            for s in d.shapes.iter_mut() { s.seam_auto = a.auto_seam; }
            d.params.auto_max_len = a.auto_max_len;
            d.params.auto_rot = a.auto_rot;
            d.params.auto_stag_dist = a.auto_stag;
            let opt = OptOptions { nest: NestOptions { time: Duration::from_secs(time), ..Default::default() }, finalists, part_penalty, group: gang, group_tol };
            let t = std::time::Instant::now();
            let mut last = String::new();
            let r = optimize(&d, &opt, &mut |p| {
                if p.stage != last { eprintln!("  [{:>3.0}%] {}", p.frac * 100.0, p.stage); last = p.stage.clone(); }
            })?;
            println!("{:<34} {:>6} {:>9} {:>9} {:>9}", "candidate", "parts", "screen", "final", "grouped");
            for row in r.rows.iter().take(12) {
                println!("{:<34} {:>6} {:>9.2} {:>9} {:>9}", row.label, row.parts, row.est_sheets, row.final_sheets.map_or("-".into(), |f| format!("{f:.2}")), row.grouped_sheets.map_or("-".into(), |f| format!("{f:.2}")));
            }
            let v = validate(&r.layers, &r.nest, &r.design.params);
            println!("\nBEST: {}{}  -> {} sheets, fractional {:.2}, {} parts, {} distinct ({:.0}s)", r.best.label(&d), if r.grouped { " [grouped]" } else { "" }, r.nest.sheets.len(), r.nest.fractional_sheets(&r.design.params), r.nest.part_count(), tablelam_nest::distinct_parts(&r.layers), t.elapsed().as_secs_f32());
            println!("validation: out_of_bounds {}  overlapping_pairs {}  min_gap {:.3}\"  => {}", v.out_of_bounds, v.overlapping_pairs, v.min_gap, if v.ok() { "OK" } else { "FAILED" });
            if let Some(p) = out { std::fs::write(&p, sheets_svg(&r.layers, &r.nest, &r.design.params))?; println!("wrote {}", p.display()); }
        }
        Cmd::Nest { design, o, time, seed, workers, gang, out } => {
            let d = load(&design, &o)?;
            let layers = slice(&d);
            println!("layers {}  parts {}", layers.layers.len(), layers.part_count());
            warn_small(&d, &layers);
            let mut opt = NestOptions { time: Duration::from_secs(time), seed, ..Default::default() };
            if let Some(w) = workers { opt.workers = w; }
            if let Some(g) = gang { opt.gang = g; }
            let t = std::time::Instant::now();
            let mut last = String::new();
            let r = nest(&layers, &d.params, &opt, &mut |p| {
                if p.stage != last { eprintln!("  [{:>3.0}%] {}", p.frac * 100.0, p.stage); last = p.stage.clone(); }
            })?;
            let v = validate(&layers, &r, &d.params);
            println!("sheets {}  fractional {:.2}  parts placed {}  unplaced {}  ({:.1}s)",
                r.sheets.len(), r.fractional_sheets(&d.params), r.part_count(), r.unplaced.len(), t.elapsed().as_secs_f32());
            for (i, s) in r.sheets.iter().enumerate() {
                println!("  sheet {}: {} parts, {:.1}\" of {:.1}\" used", i + 1, s.items.len(), s.used_len, d.params.sheet_w - 2.0 * d.params.margin);
            }
            println!("validation: out_of_bounds {}  overlapping_pairs {}  min_gap {:.3}\"  => {}",
                v.out_of_bounds, v.overlapping_pairs, v.min_gap, if v.ok() { "OK" } else { "FAILED" });
            if let Some(p) = out { std::fs::write(&p, sheets_svg(&layers, &r, &d.params))?; println!("wrote {}", p.display()); }
        }
    }
    Ok(())
}
