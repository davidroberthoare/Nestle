//! Ribbon outlines and per-layer slicing (union of ribbons minus seam slabs).

use crate::centerline::{flatten, seam_marks, SeamMark};
use crate::model::{Cap, Design, Mode, Params, Shape};
use crate::Pt;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::mesh::float::stroke::offset::StrokeOffset;
use i_overlay::mesh::float::style::{LineCap, LineJoin, StrokeStyle};
use std::collections::HashMap;
use std::sync::Arc;

/// One cuttable part: an outer ring plus optional hole rings (e.g. an uncut closed loop).
#[derive(Debug, Clone)]
pub struct Piece {
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

impl Piece {
    pub fn area(&self) -> f64 {
        ring_area(&self.outer).abs() - self.holes.iter().map(|h| ring_area(h).abs()).sum::<f64>()
    }
    pub fn bbox(&self) -> BBox { BBox::of(self.outer.iter()) }
}

#[derive(Debug, Clone, Copy)]
pub struct BBox { pub x0: f64, pub y0: f64, pub x1: f64, pub y1: f64 }
impl BBox {
    pub fn of<'a>(pts: impl Iterator<Item = &'a Pt>) -> Self {
        let mut b = BBox { x0: f64::INFINITY, y0: f64::INFINITY, x1: f64::NEG_INFINITY, y1: f64::NEG_INFINITY };
        for p in pts {
            b.x0 = b.x0.min(p[0]); b.x1 = b.x1.max(p[0]);
            b.y0 = b.y0.min(p[1]); b.y1 = b.y1.max(p[1]);
        }
        b
    }
    pub fn w(&self) -> f64 { self.x1 - self.x0 }
    pub fn h(&self) -> f64 { self.y1 - self.y0 }
}

pub fn ring_area(r: &[Pt]) -> f64 {
    let mut a = 0.0;
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        a += p[0] * q[1] - q[0] * p[1];
    }
    a / 2.0
}

type Contours = Vec<Vec<Pt>>;

fn flatten_shapes(shapes: Vec<Vec<Vec<Pt>>>) -> Contours { shapes.into_iter().flatten().collect() }

/// Ribbon = centerline offset by t/2 on each side. Outer rings CCW, holes CW (nested as shapes).
pub fn ribbon_outline(s: &Shape) -> Vec<Vec<Vec<Pt>>> {
    let line = flatten(s);
    let join = if s.mode == Mode::Sharp { LineJoin::Miter(0.3) } else { LineJoin::Round(0.12) };
    let cap = if s.cap == Cap::Round { LineCap::Round(0.2) } else { LineCap::Butt };
    let style = StrokeStyle::new(s.t.max(0.01)).start_cap(cap.clone()).end_cap(cap).line_join(join);
    line.stroke(style, s.closed)
}

/// Thin rectangle across the ribbon at a seam. Always CCW so overlapping slabs union under non-zero fill.
fn slab(mk: &SeamMark) -> Vec<Pt> {
    let (h, e) = (mk.h + 0.06, 0.002);
    let c = |a: f64, b: f64| [mk.p[0] + mk.nrm[0] * h * a + mk.tau[0] * e * b, mk.p[1] + mk.nrm[1] * h * a + mk.tau[1] * e * b];
    let mut r = vec![c(-1.0, -1.0), c(1.0, -1.0), c(1.0, 1.0), c(-1.0, 1.0)];
    if ring_area(&r) < 0.0 { r.reverse(); }
    r
}

/// Material present in one layer: union(ribbons) minus seam slabs.
pub fn region_at(active: &[&Shape], ph: u32, p: &Params) -> Vec<Piece> { region_core(active, ph, p, true) }

/// The shapes' material with no seams cut (floor trim still applied): what the finished piece looks like.
pub fn solid_region(active: &[&Shape], p: &Params) -> Vec<Piece> { region_core(active, 0, p, false) }

fn region_core(active: &[&Shape], ph: u32, p: &Params, seams: bool) -> Vec<Piece> {
    // Iterative union (subject = accumulated result, clip = next ribbon) so one ribbon's hole
    // never erases another ribbon that happens to sit inside it.
    let mut acc: Contours = Vec::new();
    let mut cuts: Contours = Vec::new();
    for s in active {
        let rib = flatten_shapes(ribbon_outline(s));
        acc = if acc.is_empty() { rib } else { flatten_shapes(acc.overlay(&rib, OverlayRule::Union, FillRule::NonZero)) };
        if seams { for mk in seam_marks(s, ph, p) { cuts.push(slab(&mk)); } }
    }
    if acc.is_empty() { return vec![]; }
    if let Some(fy) = p.floor {
        // Everything below the floor plane is removed, leaving exactly flat, coplanar feet.
        let b = BBox::of(acc.iter().flatten());
        if b.y0 < fy {
            cuts.push(vec![[b.x0 - 1.0, b.y0 - 1.0], [b.x1 + 1.0, b.y0 - 1.0], [b.x1 + 1.0, fy], [b.x0 - 1.0, fy]]);
        }
    }
    let shapes = if cuts.is_empty() {
        acc.overlay(&Contours::new(), OverlayRule::Union, FillRule::NonZero)
    } else {
        acc.overlay(&cuts, OverlayRule::Difference, FillRule::NonZero)
    };
    shapes
        .into_iter()
        .filter_map(|mut sh| {
            if sh.is_empty() { return None; }
            let outer = sh.remove(0);
            Some(Piece { outer, holes: sh })
        })
        .filter(|pc| ring_area(&pc.outer).abs() > 0.05)
        .collect()
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub index: usize,
    /// Mid-height of the layer across the table width.
    pub z: f64,
    pub pieces: Arc<Vec<Piece>>,
}

#[derive(Debug, Clone)]
pub struct Layers {
    pub layers: Vec<Layer>,
    pub bbox: BBox,
}

/// Build every layer's parts. layers = ceil(width / ply); seam phase cycles with period `stagger`.
pub fn slice(d: &Design) -> Layers {
    let p = &d.params;
    let n = ((p.width / p.ply - 1e-9).ceil() as usize).max(1);
    let per = p.stagger.max(1);
    let ribbons: Vec<&Shape> = d.ribbons().collect();
    let all: Vec<Pt> = ribbons.iter().flat_map(|s| flatten_shapes(ribbon_outline(s)).into_iter().flatten()).collect();
    let mut bbox = BBox::of(all.iter());
    if let Some(fy) = p.floor { bbox.y0 = bbox.y0.max(fy).min(bbox.y1); }
    let mut cache: HashMap<(Vec<u32>, u32), Arc<Vec<Piece>>> = HashMap::new();
    let layers = (0..n)
        .map(|i| {
            let z = (i as f64 + 0.5) * p.ply;
            let active: Vec<&Shape> = ribbons.iter().copied().filter(|s| z >= s.z0 && s.z1.map_or(true, |z1| z < z1)).collect();
            let ph = i as u32 % per;
            let key = (active.iter().map(|s| s.id).collect::<Vec<_>>(), ph);
            let pieces = cache.entry(key).or_insert_with(|| Arc::new(region_at(&active, ph, p))).clone();
            Layer { index: i, z, pieces }
        })
        .collect();
    Layers { layers, bbox }
}

impl Layers {
    pub fn part_count(&self) -> usize { self.layers.iter().map(|l| l.pieces.len()).sum() }

    /// Pieces whose estimated length (area / ribbon thickness) is below `min_len`: (layer, piece, length).
    /// Used as a guard after slicing; `min_piece` should already prevent these.
    pub fn small_pieces(&self, thickness: f64, min_len: f64) -> Vec<(usize, usize, f64)> {
        let mut out = Vec::new();
        for l in &self.layers {
            for (i, pc) in l.pieces.iter().enumerate() {
                let est = pc.area() / thickness.max(1e-6);
                if est < min_len - 0.5 { out.push((l.index, i, est)); }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Design, SeamMode};

    fn design() -> Design { Design::from_json(include_str!("../../../testdata/fold.json")).unwrap() }

    /// (seam mode, segs, max_len, expected parts) -- expected counts come from the JS prototype run on fold.json.
    const JS_REFERENCE: &[(SeamMode, u32, f64, usize)] = &[
        (SeamMode::Even, 3, 0.0, 81),
        (SeamMode::Tangent, 1, 0.0, 135),
        (SeamMode::Tangent, 1, 36.0, 189),
        (SeamMode::Mid, 1, 0.0, 81),
        (SeamMode::Mid, 1, 24.0, 202),
        (SeamMode::Mid, 1, 36.0, 135),
    ];

    #[test]
    fn layer_count_is_width_over_ply() {
        let l = slice(&design());
        assert_eq!(l.layers.len(), 27);
    }

    #[test]
    fn part_counts_match_js_prototype() {
        for &(mode, segs, max_len, expect) in JS_REFERENCE {
            let mut d = design();
            d.shapes[0].seam_mode = mode;
            d.shapes[0].segs = segs;
            d.params.max_len = max_len;
            d.params.min_piece = 0.0; // JS prototype had no minimum piece length
            let got = slice(&d).part_count();
            assert_eq!(got, expect, "{mode:?} segs={segs} max_len={max_len}");
        }
    }

    #[test]
    fn default_min_piece_leaves_no_small_pieces() {
        for mode in [SeamMode::Even, SeamMode::Tangent, SeamMode::Mid] {
            for max_len in [0.0, 18.0, 24.0, 36.0] {
                let mut d = design();
                d.shapes[0].seam_mode = mode;
                d.shapes[0].segs = 4;
                d.params.max_len = max_len;
                let l = slice(&d);
                let small = l.small_pieces(d.shapes[0].t, d.params.min_piece);
                assert!(small.is_empty(), "{mode:?} max_len={max_len}: {small:?}");
            }
        }
    }

    #[test]
    fn floor_plane_trims_feet_flat() {
        let mut d = design();
        let y0 = slice(&d).bbox.y0;
        d.params.floor = Some(y0 + 1.0);
        let l = slice(&d);
        for layer in &l.layers { for pc in layer.pieces.iter() { for q in &pc.outer { assert!(q[1] >= y0 + 1.0 - 1e-6, "{q:?}"); } } }
        assert!((l.bbox.y0 - (y0 + 1.0)).abs() < 1e-9);
    }

    #[test]
    fn pieces_keep_ribbon_area() {
        // Cutting seams removes only hairline slabs, so total area per layer ~ length * thickness.
        let mut d = design();
        d.shapes[0].seam_mode = SeamMode::Tangent;
        let l = slice(&d);
        let total: f64 = l.layers[0].pieces.iter().map(|p| p.area()).sum();
        assert!((total - 133.7 * 1.5).abs() < 6.0, "area {total}");
    }
}
