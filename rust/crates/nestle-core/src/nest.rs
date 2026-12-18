//! Nesting result types shared by every nester backend, plus an independent geometric validator.

use crate::layers::{ring_area, BBox, Layers, Piece};
use crate::model::Params;
use crate::Pt;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

/// A piece placed on a sheet. World position = `R(rot_deg) * p + (tx, ty)` in sheet coordinates (inches,
/// origin at the sheet corner, margin already included).
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    pub layer: usize,
    /// Index into `layers[layer].pieces`.
    pub piece: usize,
    pub rot_deg: f64,
    pub tx: f64,
    pub ty: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SheetLayout {
    pub items: Vec<Placement>,
    /// Extent of used material along the sheet length (x), margin excluded.
    pub used_len: f64,
}

#[derive(Debug, Clone, Default)]
pub struct NestResult {
    pub sheets: Vec<SheetLayout>,
    /// Pieces that could not be placed on any sheet: (layer, piece index).
    pub unplaced: Vec<(usize, usize)>,
}

impl NestResult {
    /// Sheets needed as a fraction: full sheets plus how far along the last one the parts reach.
    pub fn fractional_sheets(&self, p: &Params) -> f64 {
        match self.sheets.last() {
            None => 0.0,
            Some(last) => (self.sheets.len() - 1) as f64 + (last.used_len / (p.sheet_w - 2.0 * p.margin)).min(1.0),
        }
    }
    pub fn part_count(&self) -> usize { self.sheets.iter().map(|s| s.items.len()).sum() }
}

pub fn rotate(p: Pt, deg: f64) -> Pt {
    let (s, c) = deg.to_radians().sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

impl Placement {
    /// Outer ring of the placed piece in sheet coordinates.
    pub fn outer(&self, layers: &Layers) -> Vec<Pt> {
        let pc = &layers.layers[self.layer].pieces[self.piece];
        self.transform(&pc.outer)
    }
    pub fn holes(&self, layers: &Layers) -> Vec<Vec<Pt>> {
        let pc = &layers.layers[self.layer].pieces[self.piece];
        pc.holes.iter().map(|h| self.transform(h)).collect()
    }
    pub fn transform(&self, ring: &[Pt]) -> Vec<Pt> {
        ring.iter().map(|&p| { let r = rotate(p, self.rot_deg); [r[0] + self.tx, r[1] + self.ty] }).collect()
    }
}

/// Allowed rotation angles for the `rot` parameter ("0", "180", "90", "45", "15").
pub fn rotation_set(rot: &str) -> Vec<f64> {
    let step = match rot { "0" => return vec![0.0], "180" => return vec![0.0, 180.0], "90" => 90.0, "45" => 45.0, "15" => 15.0, _ => return vec![0.0, 180.0] };
    (0..(360.0 / step) as usize).map(|i| i as f64 * step).collect()
}

#[derive(Debug, Default)]
pub struct Validation {
    pub out_of_bounds: usize,
    pub overlapping_pairs: usize,
    /// Closest approach between two parts (inches) among pairs whose bounding boxes are near each other.
    pub min_gap: f64,
}

impl Validation {
    pub fn ok(&self) -> bool { self.out_of_bounds == 0 && self.overlapping_pairs == 0 }
}

/// Check every sheet: parts inside the margin box, no two parts overlapping.
pub fn validate(layers: &Layers, r: &NestResult, p: &Params) -> Validation {
    let mut v = Validation { min_gap: f64::INFINITY, ..Default::default() };
    let (x0, y0, x1, y1) = (p.margin - 1e-3, p.margin - 1e-3, p.sheet_w - p.margin + 1e-3, p.sheet_h - p.margin + 1e-3);
    for sh in &r.sheets {
        let rings: Vec<(Vec<Pt>, BBox)> = sh.items.iter().map(|it| { let o = it.outer(layers); let b = BBox::of(o.iter()); (o, b) }).collect();
        for (_, b) in &rings {
            if b.x0 < x0 || b.y0 < y0 || b.x1 > x1 || b.y1 > y1 { v.out_of_bounds += 1; }
        }
        for i in 0..rings.len() {
            for j in i + 1..rings.len() {
                let (a, b) = (&rings[i].1, &rings[j].1);
                let gap_x = (a.x0 - b.x1).max(b.x0 - a.x1);
                let gap_y = (a.y0 - b.y1).max(b.y0 - a.y1);
                if gap_x.max(gap_y) > p.spacing + 0.5 { continue; }
                let inter = rings[i].0.overlay(&rings[j].0, OverlayRule::Intersect, FillRule::NonZero);
                let area: f64 = inter.iter().map(|s| ring_area(&s[0]).abs()).sum();
                if area > 1e-3 { v.overlapping_pairs += 1; } else { v.min_gap = v.min_gap.min(ring_distance(&rings[i].0, &rings[j].0)); }
            }
        }
    }
    v
}

fn seg_dist(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// Minimum distance between two non-overlapping rings (attained at a vertex of one and an edge of the other).
pub fn ring_distance(a: &[Pt], b: &[Pt]) -> f64 {
    let mut best = f64::INFINITY;
    for (r, q) in [(a, b), (b, a)] {
        for &p in r {
            for i in 0..q.len() { best = best.min(seg_dist(p, q[i], q[(i + 1) % q.len()])); }
        }
    }
    best
}

/// Total ring-area of all pieces (for density statistics).
pub fn pieces_area(pieces: impl Iterator<Item = Piece>) -> f64 { pieces.map(|p| p.area()).sum() }
