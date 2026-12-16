//! The result shown in the Sheets view: either fresh from the optimizer or restored from a saved scenario.

use crate::canvas::{self, Tri};
use tablelam_core::layers::{slice, BBox, Layers};
use tablelam_core::model::Design;
use tablelam_core::nest::{validate, NestResult, Validation};
use tablelam_core::scenario::{SavedResult, SavedRow, Stats};
use tablelam_core::Pt;
use tablelam_nest::optimize::OptResult;

pub struct SheetGeo { pub tri: Tri, pub rings: Vec<Vec<Pt>>, pub layer: usize }

pub struct RowView { pub label: String, pub parts: usize, pub screen: f64, pub final_sheets: Option<f64>, pub grouped_sheets: Option<f64>, pub best: bool }

pub struct Solved {
    /// The design that was nested (all "auto" settings resolved).
    pub design: Design,
    pub layers: Layers,
    pub nest: NestResult,
    pub grouped: bool,
    pub label: String,
    pub rows: Vec<RowView>,
    pub geo: Vec<Vec<SheetGeo>>,
    pub validation: Validation,
    /// Settings were edited after this result was computed.
    pub stale: bool,
    pub secs: f32,
}

fn build_geo(layers: &Layers, nest: &NestResult) -> Vec<Vec<SheetGeo>> {
    nest.sheets.iter().map(|sh| sh.items.iter().map(|it| {
        let outer = it.outer(layers);
        let holes = it.holes(layers);
        let tri = canvas::tessellate(&outer, &holes);
        let mut rings = vec![outer];
        rings.extend(holes);
        SheetGeo { tri, rings, layer: it.layer }
    }).collect()).collect()
}

impl Solved {
    pub fn from_opt(res: OptResult, secs: f32) -> Self {
        let geo = build_geo(&res.layers, &res.nest);
        let validation = validate(&res.layers, &res.nest, &res.design.params);
        let rows = res.rows.iter().map(|r| RowView {
            label: r.label.clone(), parts: r.parts, screen: r.est_sheets, final_sheets: r.final_sheets, grouped_sheets: r.grouped_sheets, best: r.cfg == res.best,
        }).collect();
        let label = format!("{}{}", res.best.label(&res.design), if res.grouped { ", grouped" } else { "" });
        Solved { design: res.design, layers: res.layers, nest: res.nest, grouped: res.grouped, label, rows, geo, validation, stale: false, secs }
    }

    /// Rebuild from a saved result against the live shape. None if the shape was edited since (placements no longer apply).
    pub fn from_saved(saved: &SavedResult, live: &Design) -> Option<Self> {
        if saved.geom_hash != tablelam_core::scenario::geom_hash(live) { return None; }
        let design = saved.resolved_design(live);
        let layers = slice(&design);
        let margin = design.params.margin;
        let nest = saved.nest_result(|items| {
            items.iter().map(|pl| BBox::of(pl.outer(&layers).iter()).x1).fold(margin, f64::max) - margin
        });
        let ok = nest.sheets.iter().flat_map(|s| &s.items).all(|p| layers.layers.get(p.layer).is_some_and(|l| p.piece < l.pieces.len()));
        if !ok { return None; }
        let geo = build_geo(&layers, &nest);
        let validation = validate(&layers, &nest, &design.params);
        let rows = saved.candidates.iter().map(|r| RowView { label: r.label.clone(), parts: r.parts, screen: r.screen, final_sheets: r.final_sheets, grouped_sheets: r.grouped_sheets, best: r.best }).collect();
        Some(Solved { design, layers, nest, grouped: saved.stats.grouped, label: saved.label.clone(), rows, geo, validation, stale: saved.stale, secs: saved.stats.secs })
    }

    pub fn to_saved(&self) -> SavedResult {
        let p = &self.design.params;
        let v = &self.validation;
        let stats = Stats {
            sheets: self.nest.sheets.len(),
            fractional: self.nest.fractional_sheets(p),
            parts: self.nest.part_count(),
            distinct: tablelam_nest::distinct_parts(&self.layers),
            grouped: self.grouped,
            valid: v.ok(),
            min_gap: if v.min_gap.is_finite() { v.min_gap } else { -1.0 },
            unplaced: self.nest.unplaced.len(),
            used_len: self.nest.sheets.iter().map(|s| s.used_len).collect(),
            secs: self.secs,
        };
        let rows = self.rows.iter().take(12).map(|r| SavedRow { label: r.label.clone(), parts: r.parts, screen: r.screen, final_sheets: r.final_sheets, grouped_sheets: r.grouped_sheets, best: r.best }).collect();
        let mut s = SavedResult::new(&self.design, &self.nest, stats, self.label.clone(), rows);
        s.stale = self.stale;
        s
    }
}
