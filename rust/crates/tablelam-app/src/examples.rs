//! Built-in example designs (same as the JS prototype's).

use tablelam_core::model::{Cap, Design, Kind, Mode, Params, SeamMode, Shape};

fn ribbon(id: u32, name: &str, pts: &[[f64; 2]], mode: Mode, radius: f64, t: f64, closed: bool) -> Shape {
    Shape { id, name: name.into(), kind: Kind::Ribbon, mode, radius, t, closed, cap: Cap::Flat, segs: 1, seam_mode: SeamMode::Even, seam_auto: true, pts: pts.to_vec(), ..Default::default() }
}

pub const NAMES: [&str; 3] = ["Folded plank (photo #5)", "Loop with shelf (photo #1)", "Zig-zag legs (photo #2)"];

pub fn example(i: usize) -> Design {
    let shapes = match i {
        0 => vec![ribbon(1, "Fold", &[[46.0, 1.0], [0.0, 1.0], [0.0, 15.0], [44.0, 15.0], [44.0, 8.0], [14.0, 8.0]], Mode::Rounded, 5.0, 1.5, false)],
        1 => vec![
            ribbon(1, "Loop", &[[0.0, 0.0], [50.0, 0.0], [50.0, 16.0], [0.0, 16.0]], Mode::Rounded, 8.0, 1.5, true),
            ribbon(2, "Shelf", &[[2.0, 4.0], [16.0, 4.0], [32.0, 10.0], [49.0, 10.0]], Mode::Spline, 5.0, 1.25, false),
        ],
        _ => vec![ribbon(1, "Zig-zag", &[[0.0, 0.0], [12.0, 16.0], [26.0, 4.0], [40.0, 16.0], [52.0, 0.0]], Mode::Sharp, 5.0, 1.5, false)],
    };
    let nid = shapes.len() as u32 + 1;
    Design { params: Params::default(), shapes, nid, ..Default::default() }
}
