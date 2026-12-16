//! Gangs: identical parts are stacked rigidly along the offset that packs them tightest, and the stack is
//! handed to the nester as ONE compound item. Sparrow then has far fewer, chunkier items to place, and
//! identical copies always end up packed side by side instead of scattered.
//!
//! A gang's polygon is the morphological closing of its copies (gaps between copies are filled), so the
//! outline keeps the required spacing to anything else while the real parts inside it stay exactly separated
//! by at least the spacing.

use crate::fill::{conflict, Ring};
use crate::Item;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tablelam_core::layers::{ring_area, BBox, Layers};
use tablelam_core::model::Params;
use tablelam_core::Pt;

/// A rigid set of parts nested as one item. Member offsets are in the piece's own coordinate frame;
/// `ring` is the outline in that same frame.
#[derive(Clone)]
pub(crate) struct Unit {
    pub members: Vec<(Item, Pt)>,
    pub ring: Vec<Pt>,
}

type Key = (Vec<i64>, i64);
fn vec_cache() -> &'static Mutex<HashMap<Key, Option<Pt>>> {
    static C: OnceLock<Mutex<HashMap<Key, Option<Pt>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn extent_perp(pts: &[Pt], u: Pt) -> f64 {
    // width of the shape measured perpendicular to u
    let n = [-u[1], u[0]];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in pts { let d = p[0] * n[0] + p[1] * n[1]; lo = lo.min(d); hi = hi.max(d); }
    hi - lo
}

/// Best stacking offset between identical copies of `pts` (min footprint per copy), if one exists.
fn stack_vector(key: &[i64], pts: &[Pt], spacing: f64) -> Option<Pt> {
    let ck = (key.to_vec(), (spacing * 1000.0).round() as i64);
    if let Some(v) = vec_cache().lock().unwrap().get(&ck) { return *v; }
    let ring = Ring::new(pts.to_vec());
    let lim = spacing + 2e-3;
    let b = BBox::of(pts.iter());
    let dmax = b.w().hypot(b.h()) + spacing * 2.0;
    let feasible = |u: Pt, d: f64| -> bool { (1..=3).all(|j| !conflict(&ring, [u[0] * d * j as f64, u[1] * d * j as f64], &ring, lim)) };
    let min_d = |theta: f64, cut: f64| -> Option<(f64, Pt)> {
        let u = [theta.to_radians().cos(), theta.to_radians().sin()];
        let ext = extent_perp(pts, u);
        let mut d = 0.1;
        let mut prev = 0.0;
        while d <= dmax {
            if d * ext >= cut { return None; }
            if feasible(u, d) {
                let (mut lo, mut hi) = (prev, d);
                for _ in 0..8 { let m = (lo + hi) / 2.0; if feasible(u, m) { hi = m } else { lo = m } }
                return Some((hi * ext, [u[0] * hi, u[1] * hi]));
            }
            prev = d;
            d += (0.25f64).max(0.03 * d);
        }
        None
    };
    let mut best: Option<(f64, f64, Pt)> = None; // score, theta, v
    let mut th = 0.0;
    while th < 360.0 {
        if let Some((sc, v)) = min_d(th, best.map_or(f64::INFINITY, |b| b.0)) { if best.map_or(true, |b| sc < b.0) { best = Some((sc, th, v)); } }
        th += 10.0;
    }
    if let Some((_, t0, _)) = best {
        let mut th = t0 - 8.0;
        while th <= t0 + 8.0 {
            if let Some((sc, v)) = min_d(th, best.unwrap().0) { if sc < best.unwrap().0 { best = Some((sc, th, v)); } }
            th += 2.0;
        }
    }
    let out = best.map(|b| b.2);
    vec_cache().lock().unwrap().insert(ck, out);
    out
}

fn ccw(mut r: Vec<Pt>) -> Vec<Pt> { if ring_area(&r) < 0.0 { r.reverse(); } r }

/// Closing of the union of `copies`: the single outer outline, or None if the copies do not merge into one simple polygon.
fn close(copies: &[Vec<Pt>], spacing: f64) -> Option<Vec<Pt>> {
    let contours: Vec<Vec<Pt>> = copies.iter().map(|c| ccw(c.clone())).collect();
    for r in [spacing / 2.0 + 0.02, 0.45, 0.7, 1.0] {
        let infl = contours.outline(&OutlineStyle::new(r).line_join(LineJoin::Round(0.3)));
        if infl.len() != 1 { continue; }
        let back = infl.outline(&OutlineStyle::new(-r).line_join(LineJoin::Round(0.3)));
        if back.len() != 1 { continue; }
        let ring = back[0][0].clone();
        if ring.len() >= 3 { return Some(ring); }
    }
    None
}

/// Build the compound units for `items`: gangs of up to `gang` identical copies where that packs well, singles otherwise.
pub(crate) fn make_units(layers: &Layers, items: &[Item], p: &Params, gang: usize, strip_h: f64) -> Vec<Unit> {
    let mut order: Vec<Vec<i64>> = Vec::new();
    let mut by: HashMap<Vec<i64>, Vec<Item>> = HashMap::new();
    for &it in items {
        let pc = &layers.layers[it.layer].pieces[it.piece];
        let k = crate::geom_key(pc);
        by.entry(k.clone()).or_insert_with(|| { order.push(k.clone()); vec![] }).push(it);
    }
    let usable_w = p.sheet_w - 2.0 * p.margin;
    let mut units = Vec::new();
    for k in order {
        let its = &by[&k];
        let pc = &layers.layers[its[0].layer].pieces[its[0].piece];
        let single = |it: Item| Unit { members: vec![(it, [0.0, 0.0])], ring: pc.outer.clone() };
        let v = if gang >= 2 && its.len() >= 2 { stack_vector(&k, &pc.outer, p.spacing) } else { None };
        let Some(v) = v else { units.extend(its.iter().map(|&i| single(i))); continue };
        // largest gang size that still fits the sheet comfortably and merges into one polygon
        let mut g = gang.min(its.len());
        let mut rings: HashMap<usize, Unit> = HashMap::new();
        while g >= 2 {
            let copies: Vec<Vec<Pt>> = (0..g).map(|j| pc.outer.iter().map(|q| [q[0] + v[0] * j as f64, q[1] + v[1] * j as f64]).collect()).collect();
            if let Some(ring) = close(&copies, p.spacing) {
                let b = BBox::of(ring.iter());
                let eff = ring_area(&ring).abs() / (g as f64 * pc.area());
                let fits = tablelam_core::nest::rotation_set(&p.rot).iter().any(|&a| {
                    let rb = BBox::of(ring.iter().map(|&q| tablelam_core::nest::rotate(q, a)).collect::<Vec<_>>().iter());
                    rb.w() <= usable_w * 0.95 && rb.h() <= strip_h * 0.45
                });
                let _ = b;
                if fits && eff < std::env::var("TABLELAM_EFF").ok().and_then(|v| v.parse().ok()).unwrap_or(1.7) {
                    rings.insert(g, Unit { members: (0..g).map(|j| (its[0], [v[0] * j as f64, v[1] * j as f64])).collect(), ring });
                    break;
                }
            }
            g -= 1;
        }
        if g < 2 { units.extend(its.iter().map(|&i| single(i))); continue; }
        // split n copies into ceil(n/g) gangs of near-equal size (sizes g and g-1)
        let n = its.len();
        let q = n.div_ceil(g);
        let mut next = 0;
        for gi in 0..q {
            let size = n / q + usize::from(gi < n % q);
            let tmpl = if size == g { rings.get(&g).cloned() } else if size >= 2 {
                let copies: Vec<Vec<Pt>> = (0..size).map(|j| pc.outer.iter().map(|q| [q[0] + v[0] * j as f64, q[1] + v[1] * j as f64]).collect()).collect();
                close(&copies, p.spacing).map(|ring| Unit { members: (0..size).map(|j| (its[0], [v[0] * j as f64, v[1] * j as f64])).collect(), ring })
            } else { None };
            match tmpl {
                Some(mut u) if size >= 2 => {
                    for (j, m) in u.members.iter_mut().enumerate() { m.0 = its[next + j]; }
                    units.push(u);
                }
                _ => units.extend(its[next..next + size].iter().map(|&i| single(i))),
            }
            next += size;
        }
    }
    units
}
