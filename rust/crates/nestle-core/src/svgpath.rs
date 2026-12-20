//! Minimal SVG reader: pulls `<path>`, `<polyline>` and `<polygon>` elements out of a file and flattens them
//! into polylines. Transforms are ignored; y is flipped (SVG is y-down).

use crate::Pt;

#[derive(Debug, Clone)]
pub struct SvgPoly {
    pub pts: Vec<Pt>,
    pub closed: bool,
}

#[derive(Debug, Clone)]
pub struct SvgImport {
    /// Subpaths in user units, y flipped to point up.
    pub polys: Vec<SvgPoly>,
    /// Inches per user unit guessed from the root `width` / `viewBox` (None if the file has no units).
    pub guess_in_per_unit: Option<f64>,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        let before_ok = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = tag[at + name.len()..].trim_start();
        if before_ok && rest.starts_with('=') {
            let rest = rest[1..].trim_start();
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                let end = rest[1..].find(q)?;
                return Some(&rest[1..1 + end]);
            }
        }
        from = at + name.len();
    }
    None
}

fn unit_in(s: &str) -> Option<(f64, f64)> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
    let v: f64 = s[..split].trim().parse().ok()?;
    let f = match s[split..].trim() { "in" => 1.0, "mm" => 1.0 / 25.4, "cm" => 1.0 / 2.54, "pt" => 1.0 / 72.0, "pc" => 1.0 / 6.0, "px" | "" => 1.0 / 96.0, _ => return None };
    Some((v, f))
}

pub fn parse_svg(text: &str) -> SvgImport {
    let mut out = SvgImport { polys: vec![], guess_in_per_unit: None };
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        let name: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        match name.as_str() {
            "svg" if out.guess_in_per_unit.is_none() => {
                if let Some((w, f)) = attr(tag, "width").and_then(unit_in) {
                    let vb: Vec<f64> = attr(tag, "viewBox").map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
                    // only trust it when the width carries a real unit or a viewBox maps it
                    let has_unit = attr(tag, "width").is_some_and(|w| w.trim().ends_with(|c: char| c.is_ascii_alphabetic()));
                    if vb.len() == 4 && vb[2] > 0.0 && has_unit { out.guess_in_per_unit = Some(w * f / vb[2]); }
                    else if has_unit { out.guess_in_per_unit = Some(f); }
                }
            }
            "path" => if let Some(d) = attr(tag, "d") { out.polys.extend(flatten_path(d)); },
            "polyline" | "polygon" => if let Some(p) = attr(tag, "points") {
                let n: Vec<f64> = p.split(|c: char| c == ',' || c.is_whitespace()).filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect();
                let pts: Vec<Pt> = n.chunks_exact(2).map(|c| [c[0], -c[1]]).collect();
                if pts.len() >= 2 { out.polys.push(SvgPoly { pts, closed: name == "polygon" }); }
            },
            _ => {}
        }
        rest = &rest[end..];
    }
    out
}

struct Lex<'a> { b: &'a [u8], i: usize }
impl Lex<'_> {
    fn skip(&mut self) { while self.i < self.b.len() && (self.b[self.i].is_ascii_whitespace() || self.b[self.i] == b',') { self.i += 1; } }
    fn cmd(&mut self) -> Option<u8> { self.skip(); let c = *self.b.get(self.i)?; if c.is_ascii_alphabetic() { self.i += 1; Some(c) } else { None } }
    fn more(&mut self) -> bool { self.skip(); self.b.get(self.i).is_some_and(|c| !c.is_ascii_alphabetic()) }
    fn num(&mut self) -> Option<f64> {
        self.skip();
        let s = self.i;
        if matches!(self.b.get(self.i), Some(b'+' | b'-')) { self.i += 1; }
        let mut dot = false;
        while let Some(&c) = self.b.get(self.i) {
            if c.is_ascii_digit() { self.i += 1; } else if c == b'.' && !dot { dot = true; self.i += 1; } else { break; }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            let save = self.i;
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) { self.i += 1; }
            if self.b.get(self.i).is_some_and(|c| c.is_ascii_digit()) { while self.b.get(self.i).is_some_and(|c| c.is_ascii_digit()) { self.i += 1; } } else { self.i = save; }
        }
        std::str::from_utf8(&self.b[s..self.i]).ok()?.parse().ok()
    }
    /// Arc flags may be written without separators ("a1 1 0 00.5.5").
    fn flag(&mut self) -> Option<bool> { self.skip(); let c = *self.b.get(self.i)?; self.i += 1; Some(c == b'1') }
}

fn cubic(out: &mut Vec<Pt>, p0: Pt, p1: Pt, p2: Pt, p3: Pt) {
    let n = 24;
    for k in 1..=n {
        let t = k as f64 / n as f64;
        let u = 1.0 - t;
        let f = |i: usize| u * u * u * p0[i] + 3.0 * u * u * t * p1[i] + 3.0 * u * t * t * p2[i] + t * t * t * p3[i];
        out.push([f(0), f(1)]);
    }
}

#[allow(clippy::too_many_arguments)]
fn arc(out: &mut Vec<Pt>, p0: Pt, mut rx: f64, mut ry: f64, phi_deg: f64, large: bool, sweep: bool, p1: Pt) {
    if (p0[0] - p1[0]).abs() < 1e-12 && (p0[1] - p1[1]).abs() < 1e-12 { return; }
    rx = rx.abs(); ry = ry.abs();
    if rx < 1e-12 || ry < 1e-12 { out.push(p1); return; }
    let phi = phi_deg.to_radians();
    let (cp, sp) = (phi.cos(), phi.sin());
    let (dx, dy) = ((p0[0] - p1[0]) / 2.0, (p0[1] - p1[1]) / 2.0);
    let (x1, y1) = (cp * dx + sp * dy, -sp * dx + cp * dy);
    let lam = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if lam > 1.0 { let s = lam.sqrt(); rx *= s; ry *= s; }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let co = (if large == sweep { -1.0 } else { 1.0 }) * (num / den).max(0.0).sqrt();
    let (cxp, cyp) = (co * rx * y1 / ry, -co * ry * x1 / rx);
    let (cx, cy) = (cp * cxp - sp * cyp + (p0[0] + p1[0]) / 2.0, sp * cxp + cp * cyp + (p0[1] + p1[1]) / 2.0);
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let th1 = ang(1.0, 0.0, (x1 - cxp) / rx, (y1 - cyp) / ry);
    let mut dth = ang((x1 - cxp) / rx, (y1 - cyp) / ry, (-x1 - cxp) / rx, (-y1 - cyp) / ry);
    if !sweep && dth > 0.0 { dth -= 2.0 * std::f64::consts::PI; }
    if sweep && dth < 0.0 { dth += 2.0 * std::f64::consts::PI; }
    let n = ((dth.abs() / (std::f64::consts::PI / 32.0)).ceil() as usize).max(2);
    for k in 1..=n {
        let t = th1 + dth * k as f64 / n as f64;
        let (ex, ey) = (rx * t.cos(), ry * t.sin());
        out.push([cp * ex - sp * ey + cx, sp * ex + cp * ey + cy]);
    }
    *out.last_mut().unwrap() = p1;
}

/// Flatten an SVG path `d` string into polylines (one per subpath). y is flipped.
pub fn flatten_path(d: &str) -> Vec<SvgPoly> {
    let mut lx = Lex { b: d.as_bytes(), i: 0 };
    let mut polys: Vec<SvgPoly> = vec![];
    let mut cur: Vec<Pt> = vec![];
    let (mut pos, mut start) = ([0.0, 0.0], [0.0, 0.0]);
    let (mut lastc, mut lastq): (Option<Pt>, Option<Pt>) = (None, None);
    let mut cmd = b'M';
    let flush = |cur: &mut Vec<Pt>, closed: bool, polys: &mut Vec<SvgPoly>| {
        if cur.len() >= 2 { polys.push(SvgPoly { pts: std::mem::take(cur), closed }); } else { cur.clear(); }
    };
    while lx.i < lx.b.len() {
        if let Some(c) = lx.cmd() { cmd = c; } else if !lx.more() { break; }
        let rel = cmd.is_ascii_lowercase();
        let up = cmd.to_ascii_uppercase();
        let o = if rel { pos } else { [0.0, 0.0] };
        macro_rules! n { () => { match lx.num() { Some(v) => v, None => return polys } } }
        let (mut nc, mut nq) = (None, None);
        match up {
            b'Z' => {
                if cur.len() >= 2 {
                    // drop a duplicated end point
                    if let (Some(f), Some(l)) = (cur.first().copied(), cur.last().copied()) { if (f[0] - l[0]).abs() < 1e-9 && (f[1] - l[1]).abs() < 1e-9 { cur.pop(); } }
                    flush(&mut cur, true, &mut polys);
                }
                pos = start;
                cmd = b'M' + if rel { 32 } else { 0 };
                cur.clear();
                lastc = None; lastq = None;
                continue;
            }
            b'M' => {
                let p = [o[0] + n!(), o[1] + n!()];
                flush(&mut cur, false, &mut polys);
                cur.push(p); pos = p; start = p;
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => { let p = [o[0] + n!(), o[1] + n!()]; if cur.is_empty() { cur.push(pos); } cur.push(p); pos = p; }
            b'H' => { let p = [o[0] + n!(), pos[1]]; if cur.is_empty() { cur.push(pos); } cur.push(p); pos = p; }
            b'V' => { let p = [pos[0], o[1] + n!()]; if cur.is_empty() { cur.push(pos); } cur.push(p); pos = p; }
            b'C' | b'S' => {
                let c1 = if up == b'C' { [o[0] + n!(), o[1] + n!()] } else { lastc.map_or(pos, |c| [2.0 * pos[0] - c[0], 2.0 * pos[1] - c[1]]) };
                let c2 = [o[0] + n!(), o[1] + n!()];
                let p = [o[0] + n!(), o[1] + n!()];
                if cur.is_empty() { cur.push(pos); }
                cubic(&mut cur, pos, c1, c2, p);
                nc = Some(c2); pos = p;
            }
            b'Q' | b'T' => {
                let q = if up == b'Q' { [o[0] + n!(), o[1] + n!()] } else { lastq.map_or(pos, |c| [2.0 * pos[0] - c[0], 2.0 * pos[1] - c[1]]) };
                let p = [o[0] + n!(), o[1] + n!()];
                let c1 = [pos[0] + 2.0 / 3.0 * (q[0] - pos[0]), pos[1] + 2.0 / 3.0 * (q[1] - pos[1])];
                let c2 = [p[0] + 2.0 / 3.0 * (q[0] - p[0]), p[1] + 2.0 / 3.0 * (q[1] - p[1])];
                if cur.is_empty() { cur.push(pos); }
                cubic(&mut cur, pos, c1, c2, p);
                nq = Some(q); pos = p;
            }
            b'A' => {
                let (rx, ry, rot) = (n!(), n!(), n!());
                let (Some(large), Some(sweep)) = (lx.flag(), lx.flag()) else { return polys };
                let p = [o[0] + n!(), o[1] + n!()];
                if cur.is_empty() { cur.push(pos); }
                arc(&mut cur, pos, rx, ry, rot, large, sweep, p);
                pos = p;
            }
            _ => break,
        }
        lastc = nc; lastq = nq;
    }
    flush(&mut cur, false, &mut polys);
    for p in polys.iter_mut() { for q in p.pts.iter_mut() { q[1] = -q[1]; } }
    polys
}

/// Ramer–Douglas–Peucker simplification (open polyline; closed rings should pass `closed` so the seam is kept).
pub fn simplify(pts: &[Pt], tol: f64) -> Vec<Pt> {
    if pts.len() < 3 { return pts.to_vec(); }
    let mut keep = vec![false; pts.len()];
    keep[0] = true; *keep.last_mut().unwrap() = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (pts[a], pts[b]);
        let (dx, dy) = (pb[0] - pa[0], pb[1] - pa[1]);
        let l = dx.hypot(dy);
        let (mut best, mut bi) = (0.0, a);
        for i in a + 1..b {
            let d = if l < 1e-12 { (pts[i][0] - pa[0]).hypot(pts[i][1] - pa[1]) } else { ((pts[i][0] - pa[0]) * dy - (pts[i][1] - pa[1]) * dx).abs() / l };
            if d > best { best = d; bi = i; }
        }
        if best > tol { keep[bi] = true; stack.push((a, bi)); stack.push((bi, b)); }
    }
    pts.iter().zip(keep).filter(|x| x.1).map(|x| *x.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_lines_close_and_flip() {
        let p = flatten_path("M0 0 l10 0 v5 h-10 z");
        assert_eq!(p.len(), 1);
        assert!(p[0].closed);
        assert_eq!(p[0].pts, vec![[0.0, 0.0], [10.0, 0.0], [10.0, -5.0], [0.0, -5.0]]);
    }

    #[test]
    fn arc_and_curve_end_where_told() {
        let p = flatten_path("M0,0 A5 5 0 0 1 10 0 C12 0 14 2 14 4");
        let last = *p[0].pts.last().unwrap();
        assert!((last[0] - 14.0).abs() < 1e-9 && (last[1] + 4.0).abs() < 1e-9);
        // half circle of radius 5 reaches height 5 (flipped: sweep=1 goes through y>0 in svg => y<0 after flip)
        let ext = p[0].pts.iter().map(|q| q[1].abs()).fold(0.0, f64::max);
        assert!((ext - 5.0).abs() < 0.05, "{ext}");
    }

    #[test]
    fn units_from_header() {
        let s = parse_svg(r#"<svg width="100mm" height="50mm" viewBox="0 0 200 100"><path d="M0 0 L200 0"/></svg>"#);
        assert!((s.guess_in_per_unit.unwrap() - 100.0 / 25.4 / 200.0).abs() < 1e-9);
        assert_eq!(s.polys.len(), 1);
    }
}
