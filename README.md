# Nestle

A small hobby utility for designing bent-lamination ("tablelam") coffee tables.

You draw one 2-D side profile (a ribbon of constant thickness). Nestle splits it into plywood pieces, then nests and lays them out on sheets with as little waste as it can. It can also try settings automatically and save named scenarios to compare.

**Work in progress.** It is rough and changing.

Code is in [`rust/`](rust/) (egui app plus a CLI). To run it:

```
cd rust
cargo run --release -p tablelam-app
```
