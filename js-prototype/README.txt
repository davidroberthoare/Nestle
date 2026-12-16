Bent-lamination table planner (proof of concept) - no build step.
Open index.html in a browser (works from file://). Everything is in inches.

Model: the table is ONE side profile (a folded ribbon of constant wall thickness, plus optional solids/trims)
cut from plywood once per layer and stacked across the table width. layers = width / ply.

Flow: draw/edit the profile (Profile view) -> 1. Slice (Layers / Stack views) -> 2. Nest (Sheets view) -> SVG / DXF export.
Seam optimizer: tries even / at-bend-tangent / mid-straight-run seam layouts (with max piece lengths), nests each,
ranks by fractional sheet count, and applies the best. Click any row to apply a different layout.

Seams are butt joints perpendicular to the ribbon, placed by arc length; layer i shifts its seams by (i % stagger) steps.
Libraries: Clipper 1.x (js/vendor/clipper.js, bundled). Nesting is a simple raster bottom-left fill (js/nest.js).
Files: js/geometry.js (ribbons, seams, slicing), js/nest.js, js/export.js, js/ui.js.
