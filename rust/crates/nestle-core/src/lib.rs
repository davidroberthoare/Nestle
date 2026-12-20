//! nestle-core: bent-lamination table planner engine.
//!
//! A table is one side profile (a ribbon of constant wall thickness) cut once per plywood layer and
//! stacked across the table width. This crate turns a [`model::Design`] into per-layer pieces
//! ([`layers::slice`]), nests them onto sheets, and exports SVG / DXF.

pub mod centerline;
pub mod export;
pub mod layers;
pub mod model;
pub mod nest;
pub mod scenario;
pub mod svgpath;

pub type Pt = [f64; 2];
