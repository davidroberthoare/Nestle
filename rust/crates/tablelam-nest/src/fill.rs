//! Gap filling: general rule applied at the end of a nesting round — any part that spilled over (or sits alone on
//! the last sheet) is first tried in the free space of the sheets already cut. Every candidate position/rotation is
//! scanned on a grid and verified exactly (min distance ≥ spacing, no overlap, inside margins), so the result is
//! always valid regardless of what sparrow did.

use crate::Item;
use std::sync::atomic::{AtomicBool, Ordering};
use tablelam_core::layers::{BBox, Layers};
use tablelam_core::model::Params;
use tablelam_core::nest::{rotate, rotation_set, Placement, SheetLayout};
use tablelam_core::Pt;

const CHUNK: usize = 6;
const STEP: f64 = 0.5;

pub(crate) struct Ring { pub(crate) pts: Vec<Pt>, pub(crate) bbox: BBox, chunks: Vec<(BBox, usize, usize)> }

impl Ring {
    pub(crate) fn new(pts: Vec<Pt>) -> Self {
        let bbox = BBox::of(pts.iter());
        let n = pts.len();
        let mut chunks = Vec::new();
        let mut s = 0;
        while s < n {
            let e = (s + CHUNK).min(n);
            // include the closing point so the chunk covers the segments starting in [s, e)
            let b = BBox::of(pts[s..e].iter().chain(std::iter::once(&pts[e % n])));
            chunks.push((b, s, e));
            s = e;
        }
        Ring { pts, bbox, chunks }
    }
}

fn orient(a: Pt, b: Pt, c: Pt) -> f64 { (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) }

fn pt_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

fn seg_seg_lt(a: Pt, b: Pt, c: Pt, d: Pt, lim: f64) -> bool {
    let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 { return true; }
    pt_seg(a, c, d) < lim || pt_seg(b, c, d) < lim || pt_seg(c, a, b) < lim || pt_seg(d, a, b) < lim
}

fn inside(p: Pt, ring: &[Pt]) -> bool {
    let mut c = false;
    let n = ring.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] { c = !c; }
        j = i;
    }
    c
}

/// Do ring `a` (shifted by `off`) and ring `b` come closer than `lim`, or overlap?
pub(crate) fn conflict(a: &Ring, off: Pt, b: &Ring, lim: f64) -> bool {
    let (ab, bb) = (&a.bbox, &b.bbox);
    let gx = (ab.x0 + off[0] - bb.x1).max(bb.x0 - (ab.x1 + off[0]));
    let gy = (ab.y0 + off[1] - bb.y1).max(bb.y0 - (ab.y1 + off[1]));
    if gx.max(gy) >= lim { return false; }
    let (na, nb) = (a.pts.len(), b.pts.len());
    for (ca, s, e) in &a.chunks {
        for (cb, s2, e2) in &b.chunks {
            let gx = (ca.x0 + off[0] - cb.x1).max(cb.x0 - (ca.x1 + off[0]));
            let gy = (ca.y0 + off[1] - cb.y1).max(cb.y0 - (ca.y1 + off[1]));
            if gx.max(gy) >= lim { continue; }
            for i in *s..*e {
                let p = a.pts[i];
                let (p, q) = ([p[0] + off[0], p[1] + off[1]], a.pts[(i + 1) % na]);
                let q = [q[0] + off[0], q[1] + off[1]];
                for j in *s2..*e2 {
                    if seg_seg_lt(p, q, b.pts[j], b.pts[(j + 1) % nb], lim) { return true; }
                }
            }
        }
    }
    // no edge is near: either disjoint or one contains the other
    let p0 = a.pts[0];
    if inside([p0[0] + off[0], p0[1] + off[1]], &b.pts) { return true; }
    let q0 = b.pts[0];
    inside([q0[0] - off[0], q0[1] - off[1]], &a.pts)
}

struct SheetRings { rings: Vec<Ring> }

fn sheet_rings(layers: &Layers, sh: &SheetLayout) -> SheetRings {
    SheetRings { rings: sh.items.iter().map(|pl| Ring::new(pl.outer(layers))).collect() }
}

struct Cand { rot: f64, ring: Ring }

/// First free position (scan order: left to right, bottom to top) for any rotation of `cands` on one sheet.
fn find_on_sheet(sr: &SheetRings, cands: &[Cand], p: &Params, lim: f64, cancel: &AtomicBool) -> Option<(f64, f64, f64)> {
    let (xa, ya, xb, yb) = (p.margin, p.margin, p.sheet_w - p.margin, p.sheet_h - p.margin);
    // scan columns left to right; for each column try every rotation
    let mut best: Option<(f64, f64, f64)> = None;
    let max_w = cands.iter().map(|c| c.ring.bbox.w()).fold(0.0, f64::max);
    let mut x = xa;
    while x + 1e-9 <= xb - 0.0 {
        if cancel.load(Ordering::Relaxed) { return None; }
        if let Some(b) = best { if x > b.1 + max_w { break; } }
        for c in cands {
            let bb = &c.ring.bbox;
            let tx = x - bb.x0;
            if bb.x1 + tx > xb + 1e-9 { continue; }
            let mut y = ya;
            while y + bb.h() <= yb + 1e-9 {
                let ty = y - bb.y0;
                let off = [tx, ty];
                if !sr.rings.iter().any(|r| conflict(&c.ring, off, r, lim)) {
                    if best.map_or(true, |b| tx < b.1) { best = Some((c.rot, tx, ty)); }
                    break;
                }
                y += STEP;
            }
        }
        if best.is_some() { break; }
        x += STEP;
    }
    best.map(|(r, tx, ty)| (r, tx, ty))
}

/// Try to put each of `items` into free space on `sheets` (largest first). Returns the items that did not fit.
/// `skip_from`: sheets with index ≥ this are not used as targets.
pub(crate) fn fill(layers: &Layers, p: &Params, sheets: &mut [SheetLayout], items: &[Item], cancel: &AtomicBool) -> Vec<Item> {
    let lim = p.spacing + 2e-3;
    let angles = rotation_set(&p.rot);
    let mut order: Vec<Item> = items.to_vec();
    order.sort_by(|a, b| {
        let (pa, pb) = (&layers.layers[a.layer].pieces[a.piece], &layers.layers[b.layer].pieces[b.piece]);
        pb.area().partial_cmp(&pa.area()).unwrap()
    });
    let mut rings: Vec<SheetRings> = sheets.iter().map(|s| sheet_rings(layers, s)).collect();
    let mut left = Vec::new();
    // Free space only ever shrinks, so a shape that failed once fails for every identical piece.
    let mut failed: std::collections::HashSet<Vec<i64>> = std::collections::HashSet::new();
    for it in order {
        if cancel.load(Ordering::Relaxed) { left.push(it); continue; }
        let pc = &layers.layers[it.layer].pieces[it.piece];
        let key = crate::geom_key(pc);
        if failed.contains(&key) { left.push(it); continue; }
        let cands: Vec<Cand> = angles.iter().map(|&a| Cand { rot: a, ring: Ring::new(pc.outer.iter().map(|&q| rotate(q, a)).collect()) }).collect();
        let found = std::thread::scope(|sc| {
            let hs: Vec<_> = rings.iter().map(|sr| { let cands = &cands; sc.spawn(move || find_on_sheet(sr, cands, p, lim, cancel)) }).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
        });
        match found.iter().enumerate().find_map(|(i, f)| f.map(|f| (i, f))) {
            Some((si, (rot, tx, ty))) => {
                let pl = Placement { layer: it.layer, piece: it.piece, rot_deg: rot, tx, ty };
                rings[si].rings.push(Ring::new(pl.outer(layers)));
                let sh = &mut sheets[si];
                sh.items.push(pl);
                let x1 = sh.items.iter().map(|q| BBox::of(q.outer(layers).iter()).x1).fold(p.margin, f64::max);
                sh.used_len = x1 - p.margin;
            }
            None => { failed.insert(key); left.push(it); }
        }
    }
    left
}
