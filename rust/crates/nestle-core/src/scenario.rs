//! Scenarios: named variants of one shape. A scenario stores the settings that can differ between runs
//! (sheet/ply parameters, seam layout incl. manual seams, nesting options) and, optionally, the nest result
//! it produced, so runs can be flipped between and compared. The profile geometry itself is shared.

use crate::model::{Design, Params, SeamMode, Shape};
use crate::nest::{NestResult, Placement, SheetLayout};
use serde::{Deserialize, Serialize};

/// Per-ribbon seam settings (everything about seams, none of the geometry).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct SeamCfg {
    pub id: u32,
    pub seam_mode: SeamMode,
    pub segs: u32,
    pub seam_auto: bool,
    pub seams: Vec<f64>,
    pub no_seam: Vec<(f64, f64)>,
}

/// Nesting-run options that belong to a scenario.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct NestCfg {
    pub secs: u64,
    pub finalists: usize,
    pub group: usize,
    pub group_tol: f64,
}
impl Default for NestCfg {
    fn default() -> Self { Self { secs: 20, finalists: 3, group: 4, group_tol: 0.08 } }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Stats {
    pub sheets: usize,
    /// Full sheets plus how far along the last one is used.
    pub fractional: f64,
    pub parts: usize,
    /// Number of geometrically distinct part shapes (templates to label).
    pub distinct: usize,
    pub grouped: bool,
    pub valid: bool,
    pub min_gap: f64,
    pub unplaced: usize,
    pub used_len: Vec<f64>,
    pub secs: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedRow {
    pub label: String,
    pub parts: usize,
    pub screen: f64,
    pub final_sheets: Option<f64>,
    pub grouped_sheets: Option<f64>,
    pub best: bool,
}

/// A nest result, stored compactly: the exact settings that were nested plus every part's placement.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedResult {
    /// Settings changed after this result was computed.
    pub stale: bool,
    /// Fingerprint of the shape geometry when this was computed; a mismatch means the shape was edited.
    pub geom_hash: u64,
    /// Parameters and seams with all "auto" choices resolved: what was actually nested.
    pub params: Params,
    pub seams: Vec<SeamCfg>,
    /// Human-readable summary of the chosen settings.
    pub label: String,
    pub stats: Stats,
    /// Per sheet, per part: [layer, piece, rotation (deg), tx, ty].
    pub sheets: Vec<Vec<[f64; 5]>>,
    pub candidates: Vec<SavedRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Scenario {
    pub id: u32,
    pub name: String,
    pub notes: String,
    pub params: Params,
    pub seams: Vec<SeamCfg>,
    pub nest: NestCfg,
    pub result: Option<SavedResult>,
}

/// FNV-1a over the shape geometry (not seams): detects that the profile changed under a saved result.
pub fn geom_hash(d: &Design) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |b: &[u8]| for &x in b { h ^= x as u64; h = h.wrapping_mul(0x100000001b3); };
    for s in &d.shapes {
        eat(&s.id.to_le_bytes());
        eat(&[s.kind as u8, s.mode as u8, s.closed as u8, s.cap as u8]);
        for v in [s.radius, s.t, s.z0, s.z1.unwrap_or(f64::NAN)] { eat(&v.to_bits().to_le_bytes()); }
        for p in &s.pts { eat(&p[0].to_bits().to_le_bytes()); eat(&p[1].to_bits().to_le_bytes()); }
    }
    h
}

pub fn capture_seams(d: &Design) -> Vec<SeamCfg> {
    d.shapes.iter().map(|s| SeamCfg { id: s.id, seam_mode: s.seam_mode, segs: s.segs, seam_auto: s.seam_auto, seams: s.seams.clone(), no_seam: s.no_seam.clone() }).collect()
}

pub fn apply_seams(shapes: &mut [Shape], cfg: &[SeamCfg]) {
    for s in shapes.iter_mut() {
        if let Some(c) = cfg.iter().find(|c| c.id == s.id) {
            s.seam_mode = c.seam_mode; s.segs = c.segs; s.seam_auto = c.seam_auto; s.seams = c.seams.clone(); s.no_seam = c.no_seam.clone();
        }
    }
}

impl Scenario {
    /// Copy the live design's settings into this scenario.
    pub fn capture(&mut self, d: &Design, nest: &NestCfg) {
        self.params = d.params.clone();
        self.seams = capture_seams(d);
        self.nest = nest.clone();
    }

    /// Write this scenario's settings into the live design (shape geometry is left alone).
    pub fn apply(&self, d: &mut Design) {
        d.params = self.params.clone();
        apply_seams(&mut d.shapes, &self.seams);
    }
}

impl SavedResult {
    pub fn new(resolved: &Design, nest: &NestResult, stats: Stats, label: String, candidates: Vec<SavedRow>) -> Self {
        SavedResult {
            stale: false,
            geom_hash: geom_hash(resolved),
            params: resolved.params.clone(),
            seams: capture_seams(resolved),
            label,
            stats,
            sheets: nest.sheets.iter().map(|sh| sh.items.iter().map(|p| [p.layer as f64, p.piece as f64, p.rot_deg, p.tx, p.ty]).collect()).collect(),
            candidates,
        }
    }

    /// The design that was nested: live shape geometry with this result's resolved settings applied.
    pub fn resolved_design(&self, live: &Design) -> Design {
        let mut d = live.clone();
        d.params = self.params.clone();
        apply_seams(&mut d.shapes, &self.seams);
        d.scenarios.clear();
        d
    }

    pub fn nest_result(&self, used_len: impl Fn(&[Placement]) -> f64) -> NestResult {
        let sheets = self.sheets.iter().map(|sh| {
            let items: Vec<Placement> = sh.iter().map(|a| Placement { layer: a[0] as usize, piece: a[1] as usize, rot_deg: a[2], tx: a[3], ty: a[4] }).collect();
            let used = used_len(&items);
            SheetLayout { items, used_len: used }
        }).collect();
        NestResult { sheets, unplaced: vec![] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::slice;

    fn fold() -> Design { Design::from_json(include_str!("../../../testdata/fold.json")).unwrap() }

    #[test]
    fn old_files_without_scenarios_still_load() {
        let d = fold();
        assert!(d.scenarios.is_empty() && d.active_scenario.is_none());
        let json = serde_json::to_string(&d).unwrap();
        assert!(!json.contains("scenarios") && !json.contains("activeScenario"));
    }

    #[test]
    fn scenario_with_result_round_trips_through_json() {
        let mut d = fold();
        d.shapes[0].seam_mode = SeamMode::Manual;
        d.shapes[0].seams = vec![12.0, 30.5];
        let layers = slice(&d);
        let items: Vec<Placement> = layers.layers[0].pieces.iter().enumerate().map(|(i, _)| Placement { layer: 0, piece: i, rot_deg: 0.0, tx: 1.0 + i as f64, ty: 2.0 }).collect();
        let nest = NestResult { sheets: vec![SheetLayout { items, used_len: 5.0 }], unplaced: vec![] };
        let mut sc = Scenario { id: 1, name: "manual".into(), notes: "hand placed".into(), ..Default::default() };
        sc.capture(&d, &NestCfg::default());
        sc.result = Some(SavedResult::new(&d, &nest, Stats { fractional: 1.25, sheets: 2, valid: true, ..Default::default() }, "manual".into(), vec![]));
        d.scenarios.push(sc);
        d.active_scenario = Some(1);

        let back = Design::from_json(&serde_json::to_string_pretty(&d).unwrap()).unwrap();
        let sc = &back.scenarios[0];
        assert_eq!((sc.name.as_str(), sc.notes.as_str()), ("manual", "hand placed"));
        assert_eq!(sc.seams[0].seams, vec![12.0, 30.5]);
        let r = sc.result.as_ref().unwrap();
        assert_eq!(r.geom_hash, geom_hash(&back));
        let n = r.nest_result(|_| 0.0);
        assert_eq!(n.sheets[0].items.len(), nest.sheets[0].items.len());
        assert_eq!(n.sheets[0].items[2].tx, 3.0);
        // editing the shape invalidates the fingerprint
        let mut edited = back.clone();
        edited.shapes[0].pts[1][0] += 1.0;
        assert_ne!(geom_hash(&edited), r.geom_hash);
        // settings are restored onto a design without touching geometry
        let mut other = fold();
        sc.apply(&mut other);
        assert_eq!(other.shapes[0].seam_mode, SeamMode::Manual);
        assert_eq!(other.shapes[0].pts, back.shapes[0].pts);
    }
}
