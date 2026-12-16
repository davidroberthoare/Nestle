// Raster-based irregular nesting with lattice packing for repeated parts.
// Parts are inflated by half the spacing and rasterised to a grid. Layers of a laminated table are
// mostly identical pieces, so for each group of identical pieces we find the tightest repeating
// offset (a 2-D lattice: each copy nests into the previous like spoons), pick the best rotation,
// and tile it across the sheet. Leftovers fall back to bottom-left first-fit.
(function (g) {
  const T = g.T;

  const rotPt = (p, a) => { const c = Math.cos(a), s = Math.sin(a); return [p[0] * c - p[1] * s, p[0] * s + p[1] * c]; };

  // Rotate a piece and translate so its outer bbox min is (0,0).
  function orient(piece, deg) {
    const a = (deg * Math.PI) / 180;
    const o = piece.outer.map((p) => rotPt(p, a));
    const h = piece.holes.map((r) => r.map((p) => rotPt(p, a)));
    const bb = T.bbox([o]);
    const mv = (p) => [p[0] - bb.x0, p[1] - bb.y0];
    return { outer: o.map(mv), holes: h.map((r) => r.map(mv)), w: bb.w, h: bb.h };
  }

  // Even-odd scanline raster of rings -> rows of [startCell, endCellExclusive] runs.
  function raster(rings, res, rows) {
    const out = Array.from({ length: rows }, () => []);
    for (let j = 0; j < rows; j++) {
      const y = (j + 0.5) * res, xs = [];
      for (const r of rings) {
        for (let i = 0; i < r.length; i++) {
          const a = r[i], b = r[(i + 1) % r.length];
          if ((a[1] <= y && b[1] > y) || (b[1] <= y && a[1] > y)) xs.push(a[0] + ((y - a[1]) / (b[1] - a[1])) * (b[0] - a[0]));
        }
      }
      xs.sort((p, q) => p - q);
      for (let k = 0; k + 1 < xs.length; k += 2) {
        const a = Math.ceil(xs[k] / res - 0.5), b = Math.ceil(xs[k + 1] / res - 0.5);
        if (b > a) out[j].push([a, b]);
      }
    }
    return out;
  }

  function makeMask(piece, deg, spacing, res) {
    const o = orient(piece, deg);
    const pad = spacing / 2 + res * 0.5; // conservative: half-spacing plus half a cell
    const rings = T.offsetPiece(o, pad); // outer grows, holes shrink
    const bb = T.bbox(rings);
    const sh = rings.map((r) => r.map((p) => [p[0] - bb.x0, p[1] - bb.y0]));
    const w = Math.ceil(bb.w / res) + 1, h = Math.ceil(bb.h / res) + 1;
    return { rows: raster(sh, res, h), w, h, pad, piece: o, deg };
  }

  // ---------- lattice search ----------
  // Do mask m at (0,0) and a copy at (dx,dy) overlap?
  function overlap(m, dx, dy) {
    if (dx >= m.w || -dx >= m.w || dy >= m.h || -dy >= m.h) return false;
    const j0 = Math.max(0, dy), j1 = Math.min(m.h, m.h + dy);
    for (let j = j0; j < j1; j++) {
      const ra = m.rows[j], rb = m.rows[j - dy];
      let p = 0, q = 0;
      while (p < ra.length && q < rb.length) {
        const a0 = ra[p][0], a1 = ra[p][1], b0 = rb[q][0] + dx, b1 = rb[q][1] + dx;
        if (a1 <= b0) p++; else if (b1 <= a0) q++; else return true;
      }
    }
    return false;
  }

  // Every copy at a*v1 + b*v2 (b in -2..2) must clear the origin copy.
  function latticeValid(m, v1, v2) {
    const len = Math.max(1, Math.hypot(v1[0], v1[1]));
    const A = Math.ceil((2 * m.w + 2 * m.h) / len) + 2;
    for (let b = -2; b <= 2; b++) for (let a = -A; a <= A; a++) {
      if (!a && !b) continue;
      if (overlap(m, a * v1[0] + b * v2[0], a * v1[1] + b * v2[1])) return false;
    }
    return true;
  }

  // Densest-ish lattice {v1, v2, cell} (integer cell vectors) so copies never overlap.
  function findLattice(m) {
    const { w, h } = m;
    let filled = 0;
    for (const r of m.rows) for (const [a, b] of r) filled += b - a;
    const c1 = [];
    for (let dy = 0; dy <= h; dy++) for (let dx = -w; dx <= w; dx++) {
      if (dy === 0 && dx <= 0) continue;
      if (overlap(m, dx, dy) || overlap(m, 2 * dx, 2 * dy) || overlap(m, 3 * dx, 3 * dy)) continue;
      c1.push([dx, dy, Math.hypot(dx, dy)]);
    }
    c1.sort((a, b) => a[2] - b[2]);
    const pick = [];
    for (const c of c1) {
      if (pick.length >= 5) break;
      if (pick.some((p) => Math.abs(p[0] * c[1] - p[1] * c[0]) < 0.2 * p[2] * c[2] && p[0] * c[0] + p[1] * c[1] > 0)) continue;
      pick.push(c);
    }
    let best = null;
    for (const [ax, ay] of pick) {
      let b2 = null;
      for (let dy = -2 * h; dy <= 2 * h; dy++) for (let dx = -2 * w; dx <= 2 * w; dx++) {
        const cr = ax * dy - ay * dx;
        if (cr < filled || (b2 && cr >= b2.cell) || (best && cr >= best.cell)) continue;
        if (latticeValid(m, [ax, ay], [dx, dy])) b2 = { v1: [ax, ay], v2: [dx, dy], cell: cr };
      }
      if (b2 && (!best || b2.cell < best.cell)) best = b2;
    }
    return best;
  }

  function latticeSites(L, m, GW, GH, ox, oy) {
    const l1 = Math.hypot(...L.v1), l2 = Math.hypot(...L.v2);
    const N = Math.ceil((GW + GH) / Math.max(1, Math.min(l1, l2))) + 2;
    const out = [];
    for (let b = -N; b <= N; b++) for (let a = -N; a <= N; a++) {
      const x = ox + a * L.v1[0] + b * L.v2[0], y = oy + a * L.v1[1] + b * L.v2[1];
      if (x >= 0 && y >= 0 && x <= GW - m.w && y <= GH - m.h) out.push([x, y]);
    }
    out.sort((p, q) => p[0] - q[0] || p[1] - q[1]);
    return out;
  }

  // Rank lattice origins (sheet corners x phase offsets inside one lattice cell) by how many copies fit.
  function rankOrigins(L, m, GW, GH, keep) {
    const cand = [], K = 6;
    const corners = [[0, 0], [GW - m.w, 0], [0, GH - m.h], [GW - m.w, GH - m.h]];
    for (const [cx, cy] of corners) for (let i = 0; i < K; i++) for (let j = 0; j < K; j++) {
      const ox = Math.round(cx + (i / K) * L.v1[0] + (j / K) * L.v2[0]), oy = Math.round(cy + (i / K) * L.v1[1] + (j / K) * L.v2[1]);
      cand.push({ o: [ox, oy], n: latticeSites(L, m, GW, GH, ox, oy).length });
    }
    cand.sort((a, b) => b.n - a.n);
    const out = [], seen = new Set();
    for (const c of cand) { const k = c.n; if (seen.has(k) && out.length >= 2) continue; seen.add(k); out.push(c); if (out.length >= keep) break; }
    return out;
  }

  class Sheet {
    constructor(P, res) {
      this.pad = spacingPad(P, res);
      this.GW = Math.ceil((P.sheetW - 2 * P.margin + 2 * this.pad) / res);
      this.GH = Math.ceil((P.sheetH - 2 * P.margin + 2 * this.pad) / res);
      this.occ = new Uint8Array(this.GW * this.GH);
      this.sat = new Int32Array((this.GW + 1) * (this.GH + 1));
      this.dirty = false;
      this.items = [];
      this.fail = new Set(); // shape signatures known not to fit (occupancy only grows)
    }
    rebuildSat() {
      const { GW, GH, occ, sat } = this, W1 = GW + 1;
      for (let y = 0; y < GH; y++) {
        let row = 0;
        for (let x = 0; x < GW; x++) { row += occ[y * GW + x]; sat[(y + 1) * W1 + x + 1] = sat[y * W1 + x + 1] + row; }
      }
      this.dirty = false;
    }
    boxEmpty(x, y, w, h) {
      const W1 = this.GW + 1, s = this.sat;
      return s[(y + h) * W1 + x + w] - s[y * W1 + x + w] - s[(y + h) * W1 + x] + s[y * W1 + x] === 0;
    }
    fits(m, gx, gy) {
      if (!this.dirty && this.boxEmpty(gx, gy, m.w, m.h)) return true;
      const GW = this.GW;
      for (let j = 0; j < m.h; j++) {
        const base = (gy + j) * GW + gx;
        for (const [a, b] of m.rows[j]) for (let x = a; x < b; x++) if (this.occ[base + x]) return false;
      }
      return true;
    }
    // Scan columns left->right, rows bottom->top; first fit wins.
    find(m) {
      const { GW, GH } = this;
      if (m.w > GW || m.h > GH) return null;
      for (let gx = 0; gx <= GW - m.w; gx++) for (let gy = 0; gy <= GH - m.h; gy++) if (this.fits(m, gx, gy)) return { gx, gy };
      return null;
    }
    put(m, gx, gy, lazy) {
      for (let j = 0; j < m.h; j++) for (const [a, b] of m.rows[j]) for (let x = a; x < b; x++) this.occ[(gy + j) * this.GW + gx + x] = 1;
      if (lazy) this.dirty = true; else this.rebuildSat();
    }
    // Free lattice sites for this sheet's current occupancy, trying the given origins (+ first-fit spot).
    latticeFree(L, m, origins, limit) {
      const { GW, GH } = this;
      const first = this.find(m);
      const os = first ? origins.concat([[first.gx, first.gy]]) : origins;
      let best = [];
      for (const [ox, oy] of os) {
        const free = latticeSites(L, m, GW, GH, ox, oy).filter(([x, y]) => this.fits(m, x, y));
        if (free.length > best.length) best = free;
      }
      return best.slice(0, limit);
    }
  }
  const spacingPad = (P, res) => P.spacing / 2 + res * 0.5;

  const ROT = {
    '0': [0], '180': [0, 180], '90': [0, 90, 180, 270],
    '45': [0, 45, 90, 135, 180, 225, 270, 315],
    '15': Array.from({ length: 24 }, (_, i) => i * 15),
  };
  const latCache = new Map(); // geometry+angle+grid -> lattice (null = none)

  // parts: [{layer, piece}] -> {sheets:[{items:[{layer,outer,holes,x,y}]}], unplaced, util}
  async function nest(parts, P, onProgress) {
    const res = P.res;
    const angles = ROT[P.rot] || [0];
    const sheets = [], unplaced = [];
    let used = 0, done = 0, lastYield = performance.now();
    const total = parts.length;
    const tick = async () => {
      if (!onProgress) return;
      onProgress(done, total);
      const t = performance.now();
      if (t - lastYield > 30) { await new Promise((r) => setTimeout(r, 0)); lastYield = performance.now(); }
    };

    // Group identical pieces.
    const groups = new Map();
    for (const p of parts) {
      const a = Math.abs(T.area(p.piece.outer)), bbp = T.bbox([p.piece.outer]);
      let hsh = 0;
      for (const ring of [p.piece.outer, ...p.piece.holes]) for (const q of ring) hsh = (Math.imul(hsh, 31) + Math.round(q[0] * 1000) * 7 + Math.round(q[1] * 1000)) | 0;
      const sig = [a.toFixed(3), p.piece.outer.length, p.piece.holes.length, bbp.w.toFixed(3), bbp.h.toFixed(3), hsh].join('|');
      let gr = groups.get(sig);
      if (!gr) groups.set(sig, (gr = { sig, a, piece: p.piece, parts: [] }));
      gr.parts.push(p);
    }
    const order = [...groups.values()].sort((x, y) => y.a * y.parts.length - x.a * x.parts.length || y.a - x.a);

    const commit = (sh, m, gx, gy, part, area, lazy) => {
      sh.put(m, gx, gy, lazy);
      const o = m.piece;
      sh.items.push({ layer: part.layer, outer: o.outer, holes: o.holes, w: o.w, h: o.h, x: P.margin + gx * res, y: P.margin + gy * res, deg: m.deg });
      used += area; done++;
    };

    for (const gr of order) {
      const masks = angles.map((d) => makeMask(gr.piece, d, P.spacing, res));
      const pending = gr.parts.slice();

      // Pick the rotation whose lattice holds the most copies on an empty sheet.
      let lat = null;
      if (pending.length >= 3) {
        const probe = new Sheet(P, res);
        for (const m of masks) {
          if (m.w > probe.GW || m.h > probe.GH) continue;
          const key = `${gr.sig}|${m.deg}|${res}|${P.spacing}`;
          let L = latCache.get(key);
          if (L === undefined) { L = findLattice(m); latCache.set(key, L); }
          if (!L) continue;
          const ranked = rankOrigins(L, m, probe.GW, probe.GH, 6), cap = ranked.length ? ranked[0].n : 0;
          if (!lat || cap > lat.cap || (cap === lat.cap && L.cell < lat.L.cell)) lat = { L, m, cap, origins: ranked.map((r) => r.o) };
        }
        if (lat && lat.cap < 2) lat = null;
      }
      const latPlace = async (sh) => {
        if (!lat || !pending.length) return;
        const free = sh.latticeFree(lat.L, lat.m, lat.origins, pending.length);
        for (const [x, y] of free) commit(sh, lat.m, x, y, pending.pop(), gr.a, true);
        if (free.length) { sh.rebuildSat(); await tick(); }
      };

      for (const sh of sheets) await latPlace(sh);

      // Leftovers: first-fit (all rotations) into existing sheets, else open new ones.
      while (pending.length) {
        const part = pending[pending.length - 1];
        let placed = false;
        for (let si = 0; si < sheets.length && !placed; si++) {
          const sh = sheets[si];
          if (sh.fail.has(gr.sig)) continue;
          let best = null;
          for (const m of masks) {
            const pos = sh.find(m);
            if (pos && (!best || pos.gx + m.w < best.pos.gx + best.m.w || (pos.gx + m.w === best.pos.gx + best.m.w && pos.gy < best.pos.gy))) best = { m, pos };
          }
          if (best) { pending.pop(); commit(sh, best.m, best.pos.gx, best.pos.gy, part, gr.a); placed = true; await tick(); }
          else sh.fail.add(gr.sig);
        }
        if (placed) continue;
        const ns = new Sheet(P, res);
        const before = pending.length;
        await latPlace(ns);
        if (pending.length === before) {
          let best = null;
          for (const m of masks) {
            const pos = ns.find(m);
            if (pos && (!best || pos.gx + m.w < best.pos.gx + best.m.w)) best = { m, pos };
          }
          if (!best) { // too big for any empty sheet
            done += pending.length; unplaced.push(...pending.splice(0).map((p) => ({ ...p, a: gr.a }))); break;
          }
          pending.pop(); commit(ns, best.m, best.pos.gx, best.pos.gy, part, gr.a);
        }
        sheets.push(ns);
        await tick();
      }
    }
    if (onProgress) onProgress(total, total);
    const util = sheets.length ? used / (sheets.length * P.sheetW * P.sheetH) : 0;
    return { sheets: sheets.map((s) => ({ items: s.items })), unplaced, util, usedArea: used };
  }

  g.T = Object.assign(g.T || {}, { nest, orient });
})(typeof window !== 'undefined' ? window : globalThis);
