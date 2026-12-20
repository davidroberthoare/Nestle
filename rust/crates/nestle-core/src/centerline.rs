//! Ribbon centerlines: flattening (straights + bend radius / spline / sharp), arc-length queries and seam placement.
//!
//! Seams are butt joints perpendicular to the ribbon, placed by arc length:
//! * `Even`    : `segs` equal-length pieces
//! * `Tangent` : at both ends of every bend (straight strips + separate bend pieces)
//! * `Mid`     : in the middle of every straight run (one bend per piece)
//!
//! `Params::max_len` then splits any piece longer than that. Layer `i` shifts its seams by
//! `(i % stagger)` steps (a fraction of a segment for `Even`, `stag_dist` inches otherwise).

use crate::model::{Mode, Params, SeamMode, Shape};
use crate::Pt;
use std::f64::consts::PI;

// ---------- flattening ----------

fn cr(out: &mut Vec<Pt>, p0: Pt, p1: Pt, p2: Pt, p3: Pt, n: usize) {
    for k in 0..n {
        let t = k as f64 / n as f64;
        let (t2, t3) = (t * t, t * t * t);
        let f = |a: f64, b: f64, c: f64, d: f64| {
            0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
        };
        out.push([f(p0[0], p1[0], p2[0], p3[0]), f(p0[1], p1[1], p2[1], p3[1])]);
    }
}

fn catmull_closed(pts: &[Pt], n: usize) -> Vec<Pt> {
    let m = pts.len();
    if m < 3 { return pts.to_vec(); }
    let mut out = Vec::new();
    for i in 0..m {
        cr(&mut out, pts[(i + m - 1) % m], pts[i], pts[(i + 1) % m], pts[(i + 2) % m], n);
    }
    out
}

fn catmull_open(pts: &[Pt], n: usize) -> Vec<Pt> {
    let m = pts.len();
    if m < 3 { return pts.to_vec(); }
    let mut out = Vec::new();
    for i in 0..m - 1 {
        cr(&mut out, pts[i.saturating_sub(1)], pts[i], pts[i + 1], pts[(i + 2).min(m - 1)], n);
    }
    out.push(pts[m - 1]);
    out
}

/// Polyline with every interior vertex replaced by a tangent arc of radius `r`, clamped so arcs never
/// overrun their neighbours.
fn rounded(pts: &[Pt], r: f64, closed: bool) -> Vec<Pt> {
    let m = pts.len();
    if m < 3 || r <= 0.0 { return pts.to_vec(); }
    let is_r = |j: usize| closed || (j > 0 && j < m - 1);
    let mut out = Vec::new();
    for i in 0..m {
        let b = pts[i];
        if !is_r(i) { out.push(b); continue; }
        let (ia, ic) = ((i + m - 1) % m, (i + 1) % m);
        let (a, c) = (pts[ia], pts[ic]);
        let (ux, uy, vx, vy) = (a[0] - b[0], a[1] - b[1], c[0] - b[0], c[1] - b[1]);
        let (lu, lv) = (ux.hypot(uy), vx.hypot(vy));
        if lu < 1e-9 || lv < 1e-9 { out.push(b); continue; }
        let (u, v) = ([ux / lu, uy / lu], [vx / lv, vy / lv]);
        let th = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0).acos();
        if th > PI - 1e-3 || th < 1e-3 { out.push(b); continue; }
        let tn = (th / 2.0).tan();
        let d = (r / tn).min(if is_r(ia) { lu / 2.0 } else { lu }).min(if is_r(ic) { lv / 2.0 } else { lv });
        let rr = d * tn;
        let t1 = [b[0] + u[0] * d, b[1] + u[1] * d];
        let t2 = [b[0] + v[0] * d, b[1] + v[1] * d];
        let (bx, by) = (u[0] + v[0], u[1] + v[1]);
        let bl = bx.hypot(by);
        let cd = rr / (th / 2.0).sin();
        let cen = [b[0] + bx / bl * cd, b[1] + by / bl * cd];
        let a1 = (t1[1] - cen[1]).atan2(t1[0] - cen[0]);
        let a2 = (t2[1] - cen[1]).atan2(t2[0] - cen[0]);
        let mut da = a2 - a1;
        while da > PI { da -= 2.0 * PI; }
        while da < -PI { da += 2.0 * PI; }
        let steps = ((da.abs() / (PI / 24.0)).ceil() as usize).max(2);
        for k in 0..=steps {
            let ang = a1 + da * k as f64 / steps as f64;
            out.push([cen[0] + rr * ang.cos(), cen[1] + rr * ang.sin()]);
        }
    }
    out
}

/// Flattened centerline of a ribbon.
pub fn flatten(s: &Shape) -> Vec<Pt> {
    match s.mode {
        Mode::Spline => if s.closed { catmull_closed(&s.pts, 14) } else { catmull_open(&s.pts, 14) },
        Mode::Rounded => rounded(&s.pts, s.radius, s.closed),
        Mode::Sharp => s.pts.clone(),
    }
}

// ---------- arc-length path ----------

pub struct PathInfo {
    pub poly: Vec<Pt>,
    pub closed: bool,
    /// Cumulative arc length at every vertex (`ne + 1` entries).
    pub cum: Vec<f64>,
    pub len: f64,
}

impl PathInfo {
    pub fn new(s: &Shape) -> Self {
        let poly = flatten(s);
        let m = poly.len();
        let ne = if s.closed { m } else { m.saturating_sub(1) };
        let mut cum = vec![0.0];
        for i in 0..ne {
            let (a, b) = (poly[i], poly[(i + 1) % m]);
            cum.push(cum[i] + (b[0] - a[0]).hypot(b[1] - a[1]));
        }
        let len = *cum.last().unwrap();
        Self { poly, closed: s.closed, cum, len }
    }
    fn ne(&self) -> usize { self.cum.len() - 1 }
}

/// Arc-length intervals where the centerline turns (bends). Sharp corners give zero-length intervals.
fn bends(info: &PathInfo) -> Vec<(f64, f64)> {
    let (poly, m) = (&info.poly, info.poly.len());
    let mut out = Vec::new();
    let mut cur: Option<(f64, f64)> = None;
    for i in 0..m {
        if !info.closed && (i == 0 || i == m - 1) {
            if let Some(c) = cur.take() { out.push(c); }
            continue;
        }
        let (a, b, c) = (poly[(i + m - 1) % m], poly[i], poly[(i + 1) % m]);
        let t = ((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]))
            .atan2((b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]))
            .abs();
        if t > 0.01 {
            match cur.as_mut() { None => cur = Some((info.cum[i], info.cum[i])), Some(c) => c.1 = info.cum[i] }
        } else if let Some(c) = cur.take() {
            out.push(c);
        }
    }
    if let Some(c) = cur { out.push(c); }
    out
}

fn base_positions(s: &Shape, info: &PathInfo) -> Vec<f64> {
    let l = info.len;
    match s.seam_mode {
        SeamMode::Manual => s.seams.clone(),
        SeamMode::Tangent | SeamMode::Mid => {
            let bd = bends(info);
            let mut pos = Vec::new();
            if s.seam_mode == SeamMode::Tangent {
                for b in &bd {
                    pos.push(b.0);
                    if b.1 - b.0 > 1e-6 { pos.push(b.1); }
                }
                return pos;
            }
            let mut edges: Vec<(f64, f64)> = Vec::new();
            if info.closed {
                for i in 0..bd.len() {
                    edges.push((bd[i].1, if i + 1 < bd.len() { bd[i + 1].0 } else { bd[0].0 + l }));
                }
            } else {
                let mut p = 0.0;
                for b in &bd { edges.push((p, b.0)); p = b.1; }
                edges.push((p, l));
            }
            for e in edges {
                if e.1 - e.0 > 0.5 { pos.push(((e.0 + e.1) / 2.0) % l); }
            }
            pos
        }
        SeamMode::Even => {
            let n = s.segs.max(1) as usize;
            if n <= 1 { return vec![]; }
            let start = if info.closed { 0 } else { 1 };
            (start..n).map(|k| k as f64 * l / n as f64).collect()
        }
    }
}

/// Arc-length positions of the seams of ribbon `s` in a layer with stagger phase index `ph`.
pub fn seam_distances(s: &Shape, ph: u32, p: &Params) -> Vec<f64> {
    let info = PathInfo::new(s);
    let l = info.len;
    if l <= 0.0 { return vec![]; }
    let per = p.stagger.max(1) as f64;
    let even = s.seam_mode == SeamMode::Even;
    let seg_len = l / s.segs.max(1) as f64;
    let shift = if even { ph as f64 / per * seg_len } else { ph as f64 * p.stag_dist };
    let mut pos: Vec<f64> = base_positions(s, &info).into_iter().map(|d| d + shift).collect();
    if info.closed {
        for d in pos.iter_mut() { *d = ((*d % l) + l) % l; }
    } else {
        pos.retain(|&d| d > 1e-6 && d < l - 1e-6);
    }
    pos.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if p.max_len > 0.0 {
        let bounds: Vec<f64> = if info.closed {
            if pos.is_empty() { vec![0.0, l] } else { let mut b = pos.clone(); b.push(pos[0] + l); b }
        } else {
            let mut b = vec![0.0];
            b.extend(&pos);
            b.push(l);
            b
        };
        let mut extra = Vec::new();
        for w in bounds.windows(2) {
            let gap = w[1] - w[0];
            let k = (gap / p.max_len - 1e-9).ceil() as usize;
            for j in 1..k { extra.push(w[0] + gap * j as f64 / k as f64); }
        }
        if info.closed && pos.is_empty() && !extra.is_empty() { extra.insert(0, 0.0); }
        pos.extend(extra.into_iter().map(|d| if info.closed { d % l } else { d }));
        pos.sort_by(|a, b| a.partial_cmp(b).unwrap());
    }
    // Manual seams are the user's explicit choice: never remove or nudge them.
    if s.seam_mode == SeamMode::Manual { return pos; }
    let pos = apply_keepout(pos, &s.no_seam, l, info.closed);
    let pos = enforce_min_piece(pos, l, info.closed, p.min_piece, p.max_len);
    apply_keepout(pos, &s.no_seam, l, info.closed)
}

/// Move every seam that falls strictly inside a keep-out zone to the zone's nearest edge. Seams pushed onto
/// the ribbon's end (open ribbons) disappear; duplicates are merged.
fn apply_keepout(mut pos: Vec<f64>, zones: &[(f64, f64)], l: f64, closed: bool) -> Vec<f64> {
    if zones.is_empty() { return pos; }
    for d in pos.iter_mut() {
        for &(a, b) in zones {
            let (a, b) = (a.min(b), a.max(b));
            if *d > a + 1e-9 && *d < b - 1e-9 { *d = if *d - a < b - *d { a } else { b }; }
        }
    }
    if closed { for d in pos.iter_mut() { *d = ((*d % l) + l) % l; } }
    else { pos.retain(|&d| d > 1e-6 && d < l - 1e-6); }
    pos.sort_by(|a, b| a.partial_cmp(b).unwrap());
    pos.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    pos
}

/// Remove or nudge seams so that no piece is shorter than `min`. For the shortest offending piece we
/// look at the seams bounding it: deleting one merges it into its neighbour; if that would break
/// `max_len` (and the neighbour can spare the length) the seam is nudged instead.
fn enforce_min_piece(mut pos: Vec<f64>, l: f64, closed: bool, min: f64, max_len: f64) -> Vec<f64> {
    if min <= 0.0 { return pos; }
    for _ in 0..500 {
        let n = pos.len();
        if closed && n < 2 { break; }
        let ng = if closed { n } else { n + 1 };
        let gap = |i: usize, pos: &[f64]| -> f64 {
            if closed {
                let b = if i + 1 < n { pos[i + 1] } else { pos[0] + l };
                b - pos[i]
            } else {
                let a = if i == 0 { 0.0 } else { pos[i - 1] };
                let b = if i == n { l } else { pos[i] };
                b - a
            }
        };
        let Some((i, tiny)) = (0..ng).map(|i| (i, gap(i, &pos))).filter(|&(_, g)| g < min - 1e-9).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap()) else { break };
        // (seam index, far gap index, is_left_seam)
        let mut cands: Vec<(usize, usize, bool)> = Vec::new();
        if closed {
            cands.push((i, (i + ng - 1) % ng, true));
            cands.push(((i + 1) % n, (i + 1) % ng, false));
        } else {
            if i > 0 { cands.push((i - 1, i - 1, true)); }
            if i < n { cands.push((i, i + 1, false)); }
        }
        let Some(&(j, far, left)) = cands.iter().min_by(|a, b| gap(a.1, &pos).partial_cmp(&gap(b.1, &pos)).unwrap()) else { break };
        let far_len = gap(far, &pos);
        let need = min - tiny;
        if max_len > 0.0 && tiny + far_len > max_len + 1e-9 && far_len - need >= min {
            pos[j] += if left { -need } else { need };
            if closed { pos[j] = ((pos[j] % l) + l) % l; }
        } else {
            pos.remove(j);
        }
        pos.sort_by(|a, b| a.partial_cmp(b).unwrap());
    }
    pos
}

/// Closest point of ribbon `s`'s centerline to `q`: (distance, arc length of that point).
pub fn nearest_arc(s: &Shape, q: Pt) -> (f64, f64) {
    let info = PathInfo::new(s);
    let (m, ne) = (info.poly.len(), info.ne());
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..ne {
        let (a, b) = (info.poly[i], info.poly[(i + 1) % m]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        if l2 < 1e-12 { continue; }
        let t = (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / l2).clamp(0.0, 1.0);
        let d = (q[0] - a[0] - t * dx).hypot(q[1] - a[1] - t * dy);
        if d < best.0 { best = (d, info.cum[i] + t * l2.sqrt()); }
    }
    best
}

/// Centerline point at arc length `d` (clamped; wraps for closed ribbons).
pub fn point_at(s: &Shape, d: f64) -> Pt {
    let info = PathInfo::new(s);
    let (m, ne) = (info.poly.len(), info.ne());
    if ne == 0 || info.len <= 0.0 { return info.poly.first().copied().unwrap_or([0.0, 0.0]); }
    let d = if info.closed { ((d % info.len) + info.len) % info.len } else { d.clamp(0.0, info.len) };
    let mut i = 0;
    while i + 1 < ne && info.cum[i + 1] <= d { i += 1; }
    let (a, b) = (info.poly[i], info.poly[(i + 1) % m]);
    let l = (info.cum[i + 1] - info.cum[i]).max(1e-12);
    let t = ((d - info.cum[i]) / l).clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// A seam: a cut line across the ribbon at a point of the centerline.
#[derive(Debug, Clone, Copy)]
pub struct SeamMark {
    pub p: Pt,
    pub tau: Pt,
    pub nrm: Pt,
    /// Half the ribbon thickness.
    pub h: f64,
}

pub fn seam_marks(s: &Shape, ph: u32, p: &Params) -> Vec<SeamMark> {
    let ds = seam_distances(s, ph, p);
    if ds.is_empty() { return vec![]; }
    let info = PathInfo::new(s);
    let (m, ne) = (info.poly.len(), info.ne());
    let mut out = Vec::new();
    for d in ds {
        let mut i = 0;
        while i + 1 < ne && info.cum[i + 1] <= d { i += 1; }
        let (a, b) = (info.poly[i], info.poly[(i + 1) % m]);
        let len = info.cum[i + 1] - info.cum[i];
        if len < 1e-9 { continue; }
        let t = (d - info.cum[i]) / len;
        let tau = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        out.push(SeamMark {
            p: [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
            tau,
            nrm: [-tau[1], tau[0]],
            h: s.t / 2.0,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Design;

    pub fn fold() -> Shape {
        Design::from_json(include_str!("../../../testdata/fold.json")).unwrap().shapes.remove(0)
    }

    #[test]
    fn fold_length_matches_js_prototype() {
        // JS prototype reports 133.7" for this ribbon.
        let l = PathInfo::new(&fold()).len;
        assert!((l - 133.7).abs() < 0.1, "length {l}");
    }

    #[test]
    fn no_piece_shorter_than_min_piece_for_any_layout() {
        let mut p = Params::default();
        p.min_piece = 6.0;
        for mode in [SeamMode::Even, SeamMode::Tangent, SeamMode::Mid] {
            for segs in [1u32, 2, 3, 4, 6] {
                for max_len in [0.0, 18.0, 24.0, 36.0] {
                    for stag_dist in [2.0, 4.0, 7.0] {
                        for ph in 0..3u32 {
                            let mut s = fold();
                            s.seam_mode = mode;
                            s.segs = segs;
                            p.max_len = max_len;
                            p.stag_dist = stag_dist;
                            p.stagger = 3;
                            let l = PathInfo::new(&s).len;
                            let mut b = vec![0.0];
                            b.extend(seam_distances(&s, ph, &p));
                            b.push(l);
                            for w in b.windows(2) {
                                // a piece may only be short if the whole ribbon is (not the case here)
                                assert!(w[1] - w[0] >= 6.0 - 1e-6, "{mode:?} segs={segs} max_len={max_len} stag={stag_dist} ph={ph}: piece {:.2}\" in {b:?}", w[1] - w[0]);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn manual_seams_are_kept_exactly() {
        let mut s = fold();
        s.seam_mode = SeamMode::Manual;
        s.seams = vec![10.0, 11.0, 40.0]; // 1" piece is below min_piece but must survive
        let p = Params { max_len: 0.0, ..Params::default() };
        assert_eq!(seam_distances(&s, 0, &p), vec![10.0, 11.0, 40.0]);
        let sh = seam_distances(&s, 1, &Params { stag_dist: 2.0, ..p.clone() });
        assert_eq!(sh, vec![12.0, 13.0, 42.0]);
        let q = nearest_arc(&s, point_at(&s, 25.0));
        assert!(q.0 < 1e-6 && (q.1 - 25.0).abs() < 1e-6);
    }

    #[test]
    fn keepout_zone_moves_seams_to_its_edge() {
        let mut s = fold();
        s.segs = 4;
        let p = Params { min_piece: 0.0, max_len: 0.0, ..Params::default() };
        let l = PathInfo::new(&s).len;
        let base = seam_distances(&s, 0, &p);
        let mid = base[1];
        s.no_seam = vec![(mid - 5.0, mid + 3.0)];
        let d = seam_distances(&s, 0, &p);
        assert!(d.iter().all(|&x| !(x > mid - 5.0 + 1e-6 && x < mid + 3.0 - 1e-6)), "{d:?}");
        assert!(d.iter().any(|&x| (x - (mid - 5.0)).abs() < 1e-6 || (x - (mid + 3.0)).abs() < 1e-6));
        assert!(d.iter().all(|&x| x > 0.0 && x < l));
    }

    #[test]
    fn even_three_segments_gives_two_seams() {
        let mut s = fold();
        s.segs = 3;
        let d = seam_distances(&s, 0, &Params::default());
        assert_eq!(d.len(), 2);
        let l = PathInfo::new(&s).len;
        assert!((d[0] - l / 3.0).abs() < 1e-9);
    }
}
