//! App icon, drawn procedurally: nested bent plywood layers on a rounded tile.

fn smooth(e0: f32, e1: f32, x: f32) -> f32 { let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }

/// Distance from (px, py) to the segment a-b.
fn seg_dist(px: f32, py: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = (((px - a[0]) * dx + (py - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((px - a[0] - t * dx).powi(2) + (py - a[1] - t * dy).powi(2)).sqrt()
}

/// Distance to the centreline of an "N": up, diagonal down, up.
fn n_dist(px: f32, py: f32) -> f32 {
    let pts = [[41.0, 30.0], [41.0, 98.0], [87.0, 30.0], [87.0, 98.0]];
    (0..3).map(|i| seg_dist(px, py, pts[i], pts[i + 1])).fold(f32::MAX, f32::min)
}

/// RGBA pixels, `size` x `size`.
pub fn rgba(size: u32) -> Vec<u8> {
    let s = size as f32 / 128.0;
    let woods = [(222, 176, 120), (196, 142, 86), (232, 192, 140), (176, 120, 70)];
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // image y grows downward; flip so the U opens upward
            let (px, py) = ((x as f32 + 0.5) / s, (size as f32 - y as f32 - 0.5) / s);
            // rounded tile
            let (qx, qy) = ((px - 64.0).abs() - (64.0 - 22.0), (py - 64.0).abs() - (64.0 - 22.0));
            let tile = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - 22.0;
            let a_tile = 1.0 - smooth(-0.7 / s, 0.7 / s, tile * s) ;
            let mut c = [38.0f32, 58.0, 78.0];
            // laminated look: concentric strokes along the same centreline, widest first
            let dn = n_dist(px, py);
            for (i, hw) in [15.0f32, 11.0, 7.0, 3.0].iter().enumerate() {
                let a = 1.0 - smooth(-0.7 / s, 0.7 / s, (dn - hw) * s);
                let w = woods[i % woods.len()];
                for k in 0..3 { c[k] = c[k] * (1.0 - a) + [w.0, w.1, w.2][k] as f32 * a; }
            }
            out.extend_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, (a_tile * 255.0) as u8]);
        }
    }
    out
}

pub fn data() -> eframe::egui::IconData { eframe::egui::IconData { rgba: rgba(256), width: 256, height: 256 } }

#[cfg(test)]
mod tests {
    #[test]
    fn dump_icon() {
        if let Ok(p) = std::env::var("NESTLE_ICON_OUT") {
            let size: u32 = std::env::var("NESTLE_ICON_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(256);
            let f = std::fs::File::create(p).unwrap();
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), size, size);
            e.set_color(png::ColorType::Rgba); e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&super::rgba(size)).unwrap();
        }
    }
}
