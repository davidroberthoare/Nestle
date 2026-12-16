# tablelam (Rust)

Bent-lamination table planner (ported from an earlier JS prototype, still in git history before the "Remove JS prototype" commit).

```
crates/tablelam-core   design model (reads the JS prototype's JSON), ribbon geometry, seams, layer slicing, SVG export, nest validator
crates/tablelam-nest   sparrow-based nester: one long strip is packed, cut into sheets at low-waste x positions keeping its placements, then spillover is squeezed into gaps of earlier sheets (`fill.rs`, exact-checked) and the last sheet is consolidated; also the auto optimizer
crates/tablelam-cli    `tablelam slice|nest|optimize` command line
crates/tablelam-app    egui desktop app: `cargo run --release -p tablelam-app`
testdata/fold.json     the "folded plank" example (same JSON the JS tool saves)
```

```bash
cargo test                      # includes parity tests against part counts from the JS prototype
cargo build --release
./target/release/tablelam nest testdata/fold.json --seam-mode tangent --max-len 18 --rot 90 --time 30 -o out/fold.svg
```

Notes
- `sparrow` is pulled from GitHub (MIT), pinned to a commit in `crates/tablelam-nest/Cargo.toml`.
- `min_piece` (default 6") stops seam stagger / max-length splitting from creating stub pieces.
- `nest` always runs an independent validation (bounds, overlaps, min gap) on the result.

## Scenarios

A design file can hold several named **scenarios** of the same shape (`scenarios` + `activeScenario` in the JSON). A scenario stores the settings that may differ between runs (sheet/ply parameters, seam layout incl. manual seams, Auto flags, nesting options) and, once nested, the result: every part's placement plus summary stats. The profile geometry is shared.

- The tab strip under the top bar switches scenarios; the Scenarios view compares them (sheets, parts, distinct shapes, grouped, verified, time, notes).
- The active scenario is live: editing a setting updates it and marks its result stale (`*`); nesting stores the result in it. The first run creates "Scenario 1" automatically. Use Duplicate / ＋ New to branch before trying something else.
- Editing the profile itself makes saved layouts "shape changed" (they can't be redrawn, but their stats stay); re-run them.
- Headless test hooks for the app: `--open f.json --scenario N --new-scenario --none-auto --name X --run --secs N --save out.json --view scenarios --shot out.png`.
