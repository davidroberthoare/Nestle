//! Design file model. The JSON layout is identical to the one saved by the JS prototype.

use crate::Pt;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Params {
    /// Table width (extrusion across the plies), inches.
    pub width: f64,
    pub ply: f64,
    pub sheet_w: f64,
    pub sheet_h: f64,
    pub margin: f64,
    /// Gap between parts (include tool diameter).
    pub spacing: f64,
    /// Raster grid resolution used by the raster nester.
    pub res: f64,
    /// "0" | "180" | "90" | "45" | "15"
    pub rot: String,
    /// Seam pattern repeats every N layers.
    pub stagger: u32,
    /// Seam shift per layer step for tangent/mid layouts, inches.
    pub stag_dist: f64,
    /// Split any piece longer than this (0 = off).
    pub max_len: f64,
    /// No piece shorter than this along the centerline (0 = off). Seams that would create shorter
    /// pieces are removed or nudged.
    pub min_piece: f64,
    /// "Auto" flags: when set, the optimizer chooses the value (see [`AutoConfig`]).
    pub auto_max_len: bool,
    pub auto_rot: bool,
    pub auto_stag_dist: bool,
    pub snap: f64,
    pub max_seg: u32,
    /// Floor plane: profile y (inches) below which every ribbon is trimmed flat before slicing. `None` = off.
    pub floor: Option<f64>,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            width: 20.0, ply: 0.75, sheet_w: 96.0, sheet_h: 48.0, margin: 0.5, spacing: 0.375, res: 0.25,
            rot: "180".into(), stagger: 2, stag_dist: 4.0, max_len: 0.0, min_piece: 6.0, auto_max_len: false, auto_rot: false, auto_stag_dist: false, snap: 0.25, max_seg: 6, floor: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind { #[default] Ribbon, Solid, Hole }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode { #[default] Rounded, Spline, Sharp }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Cap { #[default] Flat, Round }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SeamMode { #[default] Even, Tangent, Mid, Manual }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shape {
    pub id: u32,
    pub name: String,
    pub kind: Kind,
    pub mode: Mode,
    /// Bend radius (centerline) for `Mode::Rounded`.
    pub radius: f64,
    /// Ribbon wall thickness.
    pub t: f64,
    pub closed: bool,
    pub cap: Cap,
    /// Even-layout segment count.
    pub segs: u32,
    pub seam_mode: SeamMode,
    /// Let the optimizer choose this ribbon's seam layout.
    pub seam_auto: bool,
    /// Manual seams: arc-length positions (inches along the centerline) for `SeamMode::Manual`.
    pub seams: Vec<f64>,
    /// Keep-out zones: arc-length intervals (start, end; inches along the centerline) where automatic
    /// layouts must not put a seam. Seams that land inside are moved to the nearest edge of the zone.
    pub no_seam: Vec<(f64, f64)>,
    /// Width range (across the table) where the shape exists.
    pub z0: f64,
    pub z1: Option<f64>,
    pub pts: Vec<Pt>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            id: 0, name: String::new(), kind: Kind::Ribbon, mode: Mode::Rounded, radius: 5.0, t: 1.5, closed: false,
            cap: Cap::Flat, segs: 1, seam_mode: SeamMode::Even, seam_auto: false, seams: vec![], no_seam: vec![], z0: 0.0, z1: None, pts: vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Design {
    #[serde(rename = "P")]
    pub params: Params,
    pub shapes: Vec<Shape>,
    pub nid: u32,
    /// Named variants of this shape (settings + saved nest results).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<crate::scenario::Scenario>,
    /// Id of the scenario the live settings are bound to.
    #[serde(rename = "activeScenario", skip_serializing_if = "Option::is_none")]
    pub active_scenario: Option<u32>,
}

impl Design {
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> { serde_json::from_str(s) }
    pub fn ribbons(&self) -> impl Iterator<Item = &Shape> {
        self.shapes.iter().filter(|s| s.kind == Kind::Ribbon && s.pts.len() >= 2)
    }
}

/// One point in the space the optimizer searches. Fields only matter if the matching "auto" flag is set.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoConfig {
    /// Seam layout + segment count for the longest auto ribbon (others scale by length).
    pub layout: (SeamMode, u32),
    pub max_len: f64,
    pub rot: String,
    pub stag_dist: f64,
}

impl AutoConfig {
    /// Starting point: the design's current manual values.
    pub fn from_design(d: &Design) -> Self {
        let r = d.ribbons().find(|s| s.seam_auto).or_else(|| d.ribbons().next());
        Self {
            layout: r.map_or((SeamMode::Even, 1), |s| (s.seam_mode, s.segs)),
            max_len: d.params.max_len,
            rot: d.params.rot.clone(),
            stag_dist: d.params.stag_dist,
        }
    }

    pub fn label(&self, d: &Design) -> String {
        let mut parts = Vec::new();
        if d.shapes.iter().any(|s| s.seam_auto) {
            parts.push(match self.layout.0 { SeamMode::Even => format!("even x{}", self.layout.1), SeamMode::Tangent => "tangent".into(), SeamMode::Mid => "mid".into(), SeamMode::Manual => "manual".into() });
        }
        if d.params.auto_max_len { parts.push(if self.max_len > 0.0 { format!("max {}\"", self.max_len) } else { "no max".into() }); }
        if d.params.auto_rot { parts.push(format!("rot {}", self.rot)); }
        if d.params.auto_stag_dist { parts.push(format!("stag {}\"", self.stag_dist)); }
        if parts.is_empty() { "manual".into() } else { parts.join(", ") }
    }
}

impl Design {
    pub fn any_auto(&self) -> bool {
        self.params.auto_max_len || self.params.auto_rot || self.params.auto_stag_dist || self.shapes.iter().any(|s| s.seam_auto && s.kind == Kind::Ribbon)
    }

    /// A copy of the design with every auto setting replaced by the values in `c`.
    pub fn resolved(&self, c: &AutoConfig) -> Design {
        let mut d = self.clone();
        if d.params.auto_max_len { d.params.max_len = c.max_len; }
        if d.params.auto_rot { d.params.rot = c.rot.clone(); }
        if d.params.auto_stag_dist { d.params.stag_dist = c.stag_dist; }
        let lens: Vec<f64> = d.shapes.iter().filter(|s| s.seam_auto && s.kind == Kind::Ribbon).map(|s| crate::centerline::PathInfo::new(s).len).collect();
        let lmax = lens.iter().cloned().fold(0.0, f64::max);
        for s in d.shapes.iter_mut().filter(|s| s.seam_auto && s.kind == Kind::Ribbon) {
            s.seam_mode = c.layout.0;
            let l = crate::centerline::PathInfo::new(s).len;
            s.segs = if lmax > 0.0 { ((c.layout.1 as f64 * l / lmax - 0.01).ceil() as u32).max(1) } else { 1 };
        }
        d
    }
}
