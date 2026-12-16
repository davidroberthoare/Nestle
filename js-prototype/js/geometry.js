// Geometry: profile shapes (ribbons / solids / holes), Clipper wrappers, seam placement, layer slicing.
// Model: a bent-lamination table is ONE side profile extruded across the table width. The profile is cut
// from plywood once per layer (layers = width / ply). Units are inches; Clipper works in integer
// thousandths of an inch (scale S).
(function (g) {
  const S = 1000;
  const C = g.ClipperLib;

  const toC = (p) => p.map((q) => ({ X: Math.round(q[0] * S), Y: Math.round(q[1] * S) }));
  const fromC = (p) => p.map((q) => [q.X / S, q.Y / S]);

  function area(p) {
    let a = 0;
    for (let i = 0; i < p.length; i++) {
      const j = (i + 1) % p.length;
      a += p[i][0] * p[j][1] - p[j][0] * p[i][1];
    }
    return a / 2;
  }

  // ---------- centerline generation ----------
  // Closed uniform Catmull-Rom through the control points.
  function catmullClosed(pts, n = 14) {
    const m = pts.length;
    if (m < 3) return pts.slice();
    const out = [];
    for (let i = 0; i < m; i++) cr(out, pts[(i - 1 + m) % m], pts[i], pts[(i + 1) % m], pts[(i + 2) % m], n);
    return out;
  }
  // Open Catmull-Rom (end points duplicated as phantom neighbours).
  function catmullOpen(pts, n = 14) {
    const m = pts.length;
    if (m < 3) return pts.slice();
    const out = [];
    for (let i = 0; i < m - 1; i++) cr(out, pts[Math.max(i - 1, 0)], pts[i], pts[i + 1], pts[Math.min(i + 2, m - 1)], n);
    out.push(pts[m - 1]);
    return out;
  }
  function cr(out, p0, p1, p2, p3, n) {
    for (let k = 0; k < n; k++) {
      const t = k / n, t2 = t * t, t3 = t2 * t;
      const f = (a, b, c, d) => 0.5 * (2 * b + (-a + c) * t + (2 * a - 5 * b + 4 * c - d) * t2 + (-a + 3 * b - 3 * c + d) * t3);
      out.push([f(p0[0], p1[0], p2[0], p3[0]), f(p0[1], p1[1], p2[1], p3[1])]);
    }
  }

  // Polyline with every interior vertex replaced by a tangent arc of radius r (clamped so arcs never
  // overrun their neighbours). This is the "straight runs + constant bend radius" look of bent ply.
  function rounded(pts, r, closed) {
    const m = pts.length;
    if (m < 3 || !(r > 0)) return pts.slice();
    const isR = (j) => closed || (j > 0 && j < m - 1);
    const out = [];
    for (let i = 0; i < m; i++) {
      const B = pts[i];
      if (!isR(i)) { out.push(B); continue; }
      const ia = (i - 1 + m) % m, ic = (i + 1) % m;
      const A = pts[ia], Cc = pts[ic];
      const ux = A[0] - B[0], uy = A[1] - B[1], vx = Cc[0] - B[0], vy = Cc[1] - B[1];
      const lu = Math.hypot(ux, uy), lv = Math.hypot(vx, vy);
      if (lu < 1e-9 || lv < 1e-9) { out.push(B); continue; }
      const u = [ux / lu, uy / lu], v = [vx / lv, vy / lv];
      const th = Math.acos(Math.max(-1, Math.min(1, u[0] * v[0] + u[1] * v[1])));
      if (th > Math.PI - 1e-3 || th < 1e-3) { out.push(B); continue; }
      const tn = Math.tan(th / 2);
      const d = Math.min(r / tn, isR(ia) ? lu / 2 : lu, isR(ic) ? lv / 2 : lv);
      const rr = d * tn;
      const T1 = [B[0] + u[0] * d, B[1] + u[1] * d];
      const T2 = [B[0] + v[0] * d, B[1] + v[1] * d];
      const bx = u[0] + v[0], by = u[1] + v[1], bl = Math.hypot(bx, by);
      const cd = rr / Math.sin(th / 2);
      const c = [B[0] + (bx / bl) * cd, B[1] + (by / bl) * cd];
      const a1 = Math.atan2(T1[1] - c[1], T1[0] - c[0]), a2 = Math.atan2(T2[1] - c[1], T2[0] - c[0]);
      let da = a2 - a1;
      while (da > Math.PI) da -= 2 * Math.PI;
      while (da < -Math.PI) da += 2 * Math.PI;
      const steps = Math.max(2, Math.ceil(Math.abs(da) / (Math.PI / 24)));
      for (let k = 0; k <= steps; k++) { const a = a1 + (da * k) / steps; out.push([c[0] + rr * Math.cos(a), c[1] + rr * Math.sin(a)]); }
    }
    return out;
  }

  const isClosed = (s) => s.kind !== 'ribbon' || !!s.closed;
  const minPts = (s) => (s.kind === 'ribbon' ? 2 : 3);

  // Flattened centerline (ribbons) or boundary (solids/holes).
  function shapePoly(s) {
    const closed = isClosed(s);
    if (s.mode === 'spline') return closed ? catmullClosed(s.pts) : catmullOpen(s.pts);
    if (s.mode === 'rounded') return rounded(s.pts, s.radius, closed);
    return s.pts.slice();
  }

  const positive = (path) => (C.Clipper.Orientation(path) ? path : path.slice().reverse());

  // Ribbon = centerline offset by t/2 each side. Returns Clipper Paths (outer rings + hole rings).
  function ribbonPaths(s) {
    const sharp = s.mode === 'sharp';
    const co = new C.ClipperOffset(sharp ? 4 : 2, 2);
    const et = s.closed ? C.EndType.etClosedLine : s.cap === 'round' ? C.EndType.etOpenRound : C.EndType.etOpenButt;
    co.AddPath(toC(shapePoly(s)), sharp ? C.JoinType.jtMiter : C.JoinType.jtRound, et);
    const sol = new C.Paths();
    co.Execute(sol, (Math.max(s.t, 0.01) / 2) * S);
    return sol;
  }
  const regionPaths = (s) => (s.kind === 'ribbon' ? ribbonPaths(s) : [positive(toC(shapePoly(s)))]);

  // Float polygons of a shape's outline (for drawing, hit-tests, bbox).
  const outlineOf = (s) => (s.kind === 'ribbon' ? ribbonPaths(s).map(fromC) : [shapePoly(s)]);

  function bbox(paths) {
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const p of paths) for (const q of p) {
      if (q[0] < x0) x0 = q[0]; if (q[0] > x1) x1 = q[0];
      if (q[1] < y0) y0 = q[1]; if (q[1] > y1) y1 = q[1];
    }
    return { x0, y0, x1, y1, w: x1 - x0, h: y1 - y0 };
  }

  function pathLength(s) {
    const p = shapePoly(s), n = isClosed(s) ? p.length : p.length - 1;
    let L = 0;
    for (let i = 0; i < n; i++) { const a = p[i], b = p[(i + 1) % p.length]; L += Math.hypot(b[0] - a[0], b[1] - a[1]); }
    return L;
  }

  // ---------- seams ----------
  // Seams are butt joints perpendicular to the ribbon centerline, placed by arc length.
  //   seamMode 'even'    : s.segs equal-length pieces
  //   seamMode 'tangent' : at both ends of every bend  -> straight strips + separate bend pieces
  //   seamMode 'mid'     : in the middle of every straight run -> one bend (plus stubs) per piece
  // P.maxLen (>0) then splits any piece longer than that. Layers are staggered: layer i shifts its
  // seams by (i % P.stagger) steps (a fraction of a segment in 'even', P.stagDist inches otherwise).
  function pathInfo(s) {
    const poly = shapePoly(s), m = poly.length, closed = !!s.closed, ne = closed ? m : m - 1;
    const cum = [0];
    for (let i = 0; i < ne; i++) { const a = poly[i], b = poly[(i + 1) % m]; cum.push(cum[i] + Math.hypot(b[0] - a[0], b[1] - a[1])); }
    return { poly, m, closed, ne, cum, L: cum[ne] };
  }
  // Arc-length intervals [s0,s1] where the centerline turns (bends); sharp corners give s0 == s1.
  function bendsOf(info) {
    const { poly, m, closed, ne, cum } = info, out = [];
    let cur = null;
    for (let i = 0; i < m; i++) {
      if (!closed && (i === 0 || i === m - 1)) { if (cur) { out.push(cur); cur = null; } continue; }
      const a = poly[(i - 1 + m) % m], b = poly[i], c = poly[(i + 1) % m];
      const t = Math.abs(Math.atan2((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]), (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1])));
      if (t > 0.01) { if (!cur) cur = [cum[i], cum[i]]; else cur[1] = cum[i]; } else if (cur) { out.push(cur); cur = null; }
    }
    if (cur) out.push(cur);
    return out;
  }
  function basePositions(s, info) {
    const { L, closed } = info;
    if (s.seamMode === 'tangent' || s.seamMode === 'mid') {
      const bd = bendsOf(info), pos = [];
      if (s.seamMode === 'tangent') { for (const b of bd) { pos.push(b[0]); if (b[1] - b[0] > 1e-6) pos.push(b[1]); } return pos; }
      const edges = [];
      if (closed) { if (bd.length) for (let i = 0; i < bd.length; i++) edges.push([bd[i][1], i + 1 < bd.length ? bd[i + 1][0] : bd[0][0] + L]); }
      else { let p = 0; for (const b of bd) { edges.push([p, b[0]]); p = b[1]; } edges.push([p, L]); }
      for (const e of edges) if (e[1] - e[0] > 0.5) pos.push(((e[0] + e[1]) / 2) % L);
      return pos;
    }
    const n = Math.round(s.segs || 1);
    if (n <= 1) return [];
    const pos = [];
    for (let k = closed ? 0 : 1; k < n; k++) pos.push((k * L) / n);
    return pos;
  }
  function seamDistances(s, ph, P) {
    if (s.kind !== 'ribbon') return [];
    const info = pathInfo(s), { L, closed } = info;
    if (!(L > 0)) return [];
    const per = Math.max(1, Math.round(P.stagger || 1));
    const even = s.seamMode !== 'tangent' && s.seamMode !== 'mid';
    const segLen = L / Math.max(1, Math.round(s.segs || 1));
    const shift = even ? (ph / per) * segLen : ph * (P.stagDist || 0);
    let pos = basePositions(s, info).map((d) => d + shift);
    pos = closed ? pos.map((d) => ((d % L) + L) % L) : pos.filter((d) => d > 1e-6 && d < L - 1e-6);
    pos.sort((a, b) => a - b);
    const maxLen = P.maxLen || 0;
    if (maxLen > 0) {
      const bounds = closed ? (pos.length ? [...pos, pos[0] + L] : [0, L]) : [0, ...pos, L];
      const extra = [];
      for (let i = 0; i + 1 < bounds.length; i++) {
        const gap = bounds[i + 1] - bounds[i], k = Math.ceil(gap / maxLen - 1e-9);
        for (let j = 1; j < k; j++) extra.push(bounds[i] + (gap * j) / k);
      }
      if (closed && !pos.length && extra.length) extra.unshift(0);
      pos = pos.concat(extra.map((d) => (closed ? d % L : d))).sort((a, b) => a - b);
    }
    return pos;
  }
  function seamMarks(s, ph, P) {
    const ds = seamDistances(s, ph, P);
    if (!ds.length) return [];
    const { poly, m, ne, cum } = pathInfo(s), out = [];
    for (const d of ds) {
      let i = 0;
      while (i < ne - 1 && cum[i + 1] <= d) i++;
      const a = poly[i], b = poly[(i + 1) % m], len = cum[i + 1] - cum[i];
      if (len < 1e-9) continue;
      const t = (d - cum[i]) / len, tau = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
      out.push({ p: [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], tau, nrm: [-tau[1], tau[0]], h: s.t / 2 });
    }
    return out;
  }
  function slabPath(mk) {
    const h = mk.h + 0.06, e = 0.002, { p, tau, nrm } = mk;
    const c = (a, b) => [p[0] + nrm[0] * h * a + tau[0] * e * b, p[1] + nrm[1] * h * a + tau[1] * e * b];
    return positive(toC([c(-1, -1), c(1, -1), c(1, 1), c(-1, 1)]));
  }

  // ---------- boolean helpers ----------
  function exec(subj, clip, type, out) {
    const c = new C.Clipper();
    if (subj.length) c.AddPaths(subj, C.PolyType.ptSubject, true);
    if (clip.length) c.AddPaths(clip, C.PolyType.ptClip, true);
    c.Execute(type, out, C.PolyFillType.pftNonZero, C.PolyFillType.pftNonZero);
    return out;
  }

  // PolyTree -> [{outer, holes}] (islands inside holes become their own pieces)
  function treeToPieces(tree) {
    const out = [];
    const walk = (node) => {
      for (const ch of node.Childs()) {
        if (!ch.IsHole()) {
          out.push({ outer: fromC(ch.Contour()), holes: ch.Childs().map((h) => fromC(h.Contour())) });
          for (const h of ch.Childs()) walk(h);
        }
      }
    };
    walk(tree);
    return out;
  }

  // Material present in one layer: union(ribbons + solids) - holes - seam slabs.
  function regionAt(active, ph, P) {
    let acc = [];
    const cuts = [];
    for (const s of active) {
      if (s.kind === 'hole') cuts.push(positive(toC(shapePoly(s))));
      else {
        acc = exec(acc, regionPaths(s), C.ClipType.ctUnion, new C.Paths());
        for (const mk of seamMarks(s, ph, P)) cuts.push(slabPath(mk));
      }
    }
    if (!acc.length) return [];
    const tree = new C.PolyTree();
    exec(acc, cuts, cuts.length ? C.ClipType.ctDifference : C.ClipType.ctUnion, tree);
    return treeToPieces(tree).filter((p) => Math.abs(area(p.outer)) > 0.05);
  }

  // Offset every ring of a piece (outer grows, holes shrink) by delta inches.
  function offsetPiece(piece, delta) {
    const co = new C.ClipperOffset(2, 0.25 * 0.001 * S);
    co.AddPaths([positive(toC(piece.outer)), ...piece.holes.map((h) => toC(h))], C.JoinType.jtRound, C.EndType.etClosedPolygon);
    const sol = new C.Paths();
    co.Execute(sol, delta * S);
    return sol.map(fromC);
  }

  // Build every layer's parts. layers = ceil(width / ply). Seam phase cycles with period P.stagger.
  function slice(shapes, P) {
    const n = Math.max(1, Math.ceil(P.width / P.ply - 1e-9));
    const per = Math.max(1, Math.round(P.stagger || 1));
    const ok = shapes.filter((s) => s.pts.length >= minPts(s));
    const solids = ok.filter((s) => s.kind !== 'hole');
    const bb = solids.length ? bbox(solids.flatMap(outlineOf)) : { x0: 0, x1: 0, y0: 0, y1: 0, w: 0, h: 0 };
    const cache = new Map(), layers = [];
    for (let i = 0; i < n; i++) {
      const z = (i + 0.5) * P.ply;
      const active = ok.filter((s) => z >= s.z0 && (s.z1 == null || z < s.z1));
      const ph = i % per;
      const key = active.map((s) => s.id).join(',') + '|' + ph;
      let pieces = cache.get(key);
      if (!pieces) { pieces = regionAt(active, ph, P); cache.set(key, pieces); }
      layers.push({ index: i, z, pieces });
    }
    return { layers, bb, per };
  }

  g.T = Object.assign(g.T || {}, {
    toC, fromC, area, shapePoly, outlineOf, bbox, pathLength, seamMarks, regionAt, offsetPiece, slice, isClosed, minPts,
  });
})(typeof window !== 'undefined' ? window : globalThis);
