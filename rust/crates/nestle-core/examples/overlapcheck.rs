use nestle_core::layers::{ribbon_outline, ring_area, slice, solid_region};
use nestle_core::model::Design;
fn main() {
    let d = Design::from_json(&std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap()).unwrap();
    let p = &d.params;
    let sum_ribbons: f64 = d.ribbons().map(|s| ribbon_outline(s).iter().map(|sh| ring_area(&sh[0]).abs() - sh[1..].iter().map(|h| ring_area(h).abs()).sum::<f64>()).sum::<f64>()).sum();
    let all: Vec<_> = d.ribbons().collect();
    let union: f64 = solid_region(&all, p).iter().map(|pc| pc.area()).sum();
    println!("ribbons: {}", all.len());
    for s in &all { println!("  {} seams={:?} mode={:?}", s.name, s.seams, s.seam_mode); }
    println!("sum of separate ribbon areas : {sum_ribbons:.3} in2");
    println!("merged (union) area          : {union:.3} in2  -> overlap counted once: {:.3} in2 shared", sum_ribbons - union);
    println!("merged solid pieces (no seams): {}", solid_region(&all, p).len());
    let l = slice(&d);
    for i in [0usize, 1] {
        let pieces = &l.layers[i].pieces;
        let a: f64 = pieces.iter().map(|pc| pc.area()).sum();
        println!("layer {i}: {} pieces, area {a:.3} (union minus hairline seam slabs; per-seam loss ~{:.3})", pieces.len(), (union - a) / 1.0);
    }
    println!("layers {} parts {}", l.layers.len(), l.part_count());
}
