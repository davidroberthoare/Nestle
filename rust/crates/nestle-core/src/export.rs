//! SVG export of nested sheets (DXF to follow). Units: inches, Y flipped so the model's Y is up.

use crate::layers::Layers;
use crate::model::Params;
use crate::nest::NestResult;
use crate::Pt;
use std::fmt::Write;

const GAP: f64 = 6.0;
const COLORS: [&str; 8] = ["#e6550d", "#3182bd", "#31a354", "#756bb1", "#c51b8a", "#8c6d31", "#17becf", "#636363"];

fn path_d(rings: &[Vec<Pt>], oy: f64, h: f64) -> String {
    let mut d = String::new();
    for r in rings {
        for (i, p) in r.iter().enumerate() {
            let _ = write!(d, "{}{:.4},{:.4}", if i == 0 { "M" } else { "L" }, p[0], oy + h - p[1]);
        }
        d.push('Z');
    }
    d
}

/// All sheets stacked vertically in one SVG, one `<path class="cut">` per part.
pub fn sheets_svg(layers: &Layers, r: &NestResult, p: &Params) -> String {
    let (w, h) = (p.sheet_w, p.sheet_h);
    let n = r.sheets.len().max(1);
    let total_h = n as f64 * (h + GAP) - GAP;
    let mut body = String::new();
    for (i, sh) in r.sheets.iter().enumerate() {
        let oy = i as f64 * (h + GAP);
        let _ = writeln!(body, "<g id=\"sheet{}\">\n<rect x=\"0\" y=\"{oy}\" width=\"{w}\" height=\"{h}\" fill=\"#f3e3c3\" stroke=\"#555\" stroke-width=\"0.05\"/>", i + 1);
        for it in &sh.items {
            let mut rings = vec![it.outer(layers)];
            rings.extend(it.holes(layers));
            let _ = writeln!(body, "<path class=\"cut\" data-layer=\"{}\" fill=\"{}88\" stroke=\"#000\" stroke-width=\"0.04\" d=\"{}\"/>",
                it.layer + 1, COLORS[it.layer % COLORS.len()], path_d(&rings, oy, h));
        }
        body.push_str("</g>\n");
    }
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}in\" height=\"{total_h}in\" viewBox=\"0 0 {w} {total_h}\">\n{body}</svg>\n")
}

/// Minimal R12 ASCII DXF (POLYLINE/VERTEX), widely accepted by CAM software. Layer CUT = parts, SHEET = outline.
/// `only = Some(i)` exports sheet `i` alone at the origin; otherwise sheets are laid out side by side.
pub fn sheets_dxf(layers: &Layers, r: &NestResult, p: &Params, only: Option<usize>) -> String {
    let mut l: Vec<String> = Vec::new();
    let mut w = |c: i32, v: &str| { l.push(c.to_string()); l.push(v.to_string()); };
    for (c, v) in [(0, "SECTION"), (2, "HEADER"), (9, "$ACADVER"), (1, "AC1009"), (9, "$INSUNITS"), (70, "1"), (0, "ENDSEC"), (0, "SECTION"), (2, "TABLES"),
        (0, "TABLE"), (2, "LTYPE"), (70, "1"), (0, "LTYPE"), (2, "CONTINUOUS"), (70, "0"), (3, "Solid line"), (72, "65"), (73, "0"), (40, "0"), (0, "ENDTAB"),
        (0, "TABLE"), (2, "LAYER"), (70, "2"), (0, "LAYER"), (2, "CUT"), (70, "0"), (62, "7"), (6, "CONTINUOUS"), (0, "LAYER"), (2, "SHEET"), (70, "0"), (62, "5"), (6, "CONTINUOUS"),
        (0, "ENDTAB"), (0, "ENDSEC"), (0, "SECTION"), (2, "ENTITIES")] { w(c, v); }
    let poly = |w: &mut dyn FnMut(i32, &str), ring: &[Pt], layer: &str, ox: f64| {
        for (c, v) in [(0, "POLYLINE"), (8, layer), (66, "1"), (10, "0"), (20, "0"), (30, "0"), (70, "1")] { w(c, v); }
        for q in ring { for (c, v) in [(0, "VERTEX".to_string()), (8, layer.to_string()), (10, format!("{:.5}", q[0] + ox)), (20, format!("{:.5}", q[1])), (30, "0".to_string())] { w(c, &v); } }
        w(0, "SEQEND"); w(8, layer);
    };
    for (i, sh) in r.sheets.iter().enumerate() {
        if only.is_some_and(|o| o != i) { continue; }
        let ox = if only.is_some() { 0.0 } else { i as f64 * (p.sheet_w + GAP) };
        poly(&mut w, &[[0.0, 0.0], [p.sheet_w, 0.0], [p.sheet_w, p.sheet_h], [0.0, p.sheet_h]], "SHEET", ox);
        for it in &sh.items {
            poly(&mut w, &it.outer(layers), "CUT", ox);
            for h in it.holes(layers) { poly(&mut w, &h, "CUT", ox); }
        }
    }
    w(0, "ENDSEC"); w(0, "EOF");
    l.join("\n") + "\n"
}
