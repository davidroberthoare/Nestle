// UI: profile editor, layer / stack / sheet viewers, optimizer, wiring. Plain script, no build step.
(function () {
  const T = window.T;
  const $ = (id) => document.getElementById(id);
  const cv = $('cv'), ctx = cv.getContext('2d');
  const KEY = 'tablelam2';

  const DEFAULTS = { width: 20, ply: 0.75, sheetW: 96, sheetH: 48, margin: 0.5, spacing: 0.375, res: 0.25, rot: '180', stagger: 2, stagDist: 4, maxLen: 0, snap: 0.25, maxSeg: 6 };
  const S = {
    P: { ...DEFAULTS }, shapes: [], sel: -1, view: 'draw',
    layers: null, nestRes: null, layerIdx: 0, sheetIdx: 0,
    vp: { s: 8, ox: 40, oy: 400 }, // px per inch, screen origin of world (0,0); y is up
    draft: null, mouse: [0, 0], drag: null, pan: null, nid: 1, opt: null, stats: '',
  };
  const COLORS = ['#e6550d', '#3182bd', '#31a354', '#756bb1', '#c51b8a', '#8c6d31', '#17becf', '#636363'];
  const PHASE_COLORS = ['#d00', '#08a', '#080', '#a60'];

  // ---------- shapes & examples ----------
  const mk = (name, kind, pts, o = {}) => ({
    id: S.nid++, name, kind, mode: kind === 'ribbon' ? 'rounded' : 'spline', radius: 5, t: 1.5,
    closed: false, cap: 'flat', segs: 1, seamMode: 'even', z0: 0, z1: null, ...o, pts,
  });
  const EXAMPLES = {
    fold: ['Folded plank (photo #5)', () => [
      mk('Fold', 'ribbon', [[46, 1], [0, 1], [0, 15], [44, 15], [44, 8], [14, 8]], { radius: 5, t: 1.5 }),
    ]],
    loop: ['Loop with shelf (photo #1)', () => [
      mk('Loop', 'ribbon', [[0, 0], [50, 0], [50, 16], [0, 16]], { radius: 8, t: 1.5, closed: true }),
      mk('Shelf', 'ribbon', [[2, 4], [16, 4], [32, 10], [49, 10]], { mode: 'spline', t: 1.25 }),
    ]],
    zig: ['Zig-zag legs (photo #2)', () => [
      mk('Zig-zag', 'ribbon', [[0, 0], [12, 16], [26, 4], [40, 16], [52, 0]], { mode: 'sharp', t: 1.5 }),
      mk('Floor trim', 'hole', [[-10, -10], [70, -10], [70, 0], [-10, 0]], { mode: 'sharp' }),
    ]],
  };
  for (const k of Object.keys(EXAMPLES)) { const o = document.createElement('option'); o.value = k; o.textContent = EXAMPLES[k][0]; $('exSel').appendChild(o); }
  function loadExample(k) {
    S.P = { ...DEFAULTS }; S.nid = 1;
    S.shapes = EXAMPLES[k][1]();
    S.sel = 0; S.layers = null; S.nestRes = null; S.opt = null;
    fit(); syncParams(); refreshList(); renderOpt(); renderStats(); redraw();
  }

  // ---------- params ----------
  const PNUM = ['width', 'ply', 'sheetW', 'sheetH', 'margin', 'spacing', 'res', 'stagger', 'stagDist', 'maxLen', 'snap', 'maxSeg'];
  const PINT = ['stagger', 'maxSeg'];
  function syncParams() { for (const k of PNUM) $(k).value = S.P[k]; $('rot').value = S.P.rot; }
  for (const k of PNUM) $(k).addEventListener('change', () => {
    let v = Math.max(PINT.includes(k) ? 1 : 0, +$(k).value || 0);
    if (PINT.includes(k)) v = Math.round(v);
    if (k === 'ply' || k === 'res') v = Math.max(0.01, v);
    S.P[k] = v; $(k).value = v; invalidate();
  });
  $('rot').addEventListener('change', () => { S.P.rot = $('rot').value; invalidate(); });
  function invalidate() { S.layers = null; S.nestRes = null; S.stats = ''; renderStats(); save(); redraw(); }

  // ---------- shape list / props ----------
  const esc = (t) => String(t).replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
  const KIND_ICON = { ribbon: '〰 ribbon', solid: '● solid', hole: '○ trim' };
  function refreshList() {
    const el = $('shapes'); el.innerHTML = '';
    S.shapes.forEach((s, i) => {
      const d = document.createElement('div');
      d.textContent = `${KIND_ICON[s.kind]}: ${s.name}`;
      if (i === S.sel) d.className = 'sel';
      d.onclick = () => { S.sel = i; refreshList(); redraw(); };
      el.appendChild(d);
    });
    const p = $('props'); p.innerHTML = '';
    const s = S.shapes[S.sel];
    if (!s) return;
    const opt = (v, cur, lab) => `<option value="${v}" ${cur === v ? 'selected' : ''}>${lab}</option>`;
    const rib = s.kind === 'ribbon';
    let h = `<label>Name <input type="text" data-k="name" data-t="text" value="${esc(s.name)}"></label>
      <label>Type <select data-k="kind" data-t="text">${opt('ribbon', s.kind, 'Ribbon (centerline)')}${opt('solid', s.kind, 'Solid')}${opt('hole', s.kind, 'Trim / hole')}</select></label>
      <label>Curve <select data-k="mode" data-t="text">${opt('rounded', s.mode, 'Straights + bend radius')}${opt('spline', s.mode, 'Smooth spline')}${opt('sharp', s.mode, 'Sharp corners')}</select></label>`;
    if (s.mode === 'rounded') h += `<label>Bend radius (centerline) <input type="number" data-k="radius" data-t="num" step="0.25" value="${s.radius}"></label>`;
    if (rib) {
      h += `<label>Wall thickness <input type="number" data-k="t" data-t="num" step="0.125" value="${s.t}"></label>
        <label>Closed loop <input type="checkbox" data-k="closed" data-t="chk" ${s.closed ? 'checked' : ''}></label>`;
      if (!s.closed) h += `<label>End cap <select data-k="cap" data-t="text">${opt('flat', s.cap, 'Flat (square cut)')}${opt('round', s.cap, 'Round')}</select></label>`;
      h += `<label>Seam layout <select data-k="seamMode" data-t="text">${opt('even', s.seamMode, 'Even segments')}${opt('tangent', s.seamMode, 'At bend tangents')}${opt('mid', s.seamMode, 'Mid straight runs')}</select></label>`;
      if (s.seamMode === 'even') h += `<label>Segments <input type="number" data-k="segs" data-t="int" min="1" step="1" value="${s.segs}"></label>`;
      h += `<div class="hint">Length ${T.pathLength(s).toFixed(1)}" along centerline</div>`;
    }
    h += `<label title="Position across the table width where this shape starts">From width <input type="number" data-k="z0" data-t="num" step="0.25" value="${s.z0}"></label>
      <label>To width (blank = all) <input type="number" data-k="z1" data-t="null" step="0.25" value="${s.z1 == null ? '' : s.z1}"></label>`;
    p.innerHTML = h;
    p.querySelectorAll('[data-k]').forEach((el) => {
      el.onchange = () => {
        const k = el.dataset.k, ty = el.dataset.t;
        let v;
        if (ty === 'chk') v = el.checked;
        else if (ty === 'num') v = +el.value || 0;
        else if (ty === 'int') v = Math.max(1, Math.round(+el.value || 1));
        else if (ty === 'null') v = el.value === '' ? null : +el.value;
        else v = el.value;
        s[k] = v;
        if (['kind', 'mode', 'closed', 'seamMode', 'name'].includes(k)) refreshList();
        invalidate();
      };
    });
  }
  function startShape(kind) {
    setView('draw');
    S.draft = { kind, pts: [] };
    status(kind === 'ribbon' ? 'Click centerline points. Enter / double-click to finish.' : 'Click points. Click first point / Enter / double-click to close.');
    redraw();
  }
  $('newRibbon').onclick = () => startShape('ribbon');
  $('newSolid').onclick = () => startShape('solid');
  $('newHole').onclick = () => startShape('hole');
  $('del').onclick = () => { if (S.sel >= 0) { S.shapes.splice(S.sel, 1); S.sel = Math.min(S.sel, S.shapes.length - 1); refreshList(); invalidate(); } };
  function finishDraft() {
    const d = S.draft; if (!d) return;
    const pts = d.pts.filter((p, i) => i === 0 || p[0] !== d.pts[i - 1][0] || p[1] !== d.pts[i - 1][1]);
    S.draft = null;
    if (pts.length >= (d.kind === 'ribbon' ? 2 : 3)) {
      const name = { ribbon: 'Ribbon', solid: 'Solid', hole: 'Trim' }[d.kind] + ' ' + S.nid;
      S.shapes.push(mk(name, d.kind, pts, d.kind === 'hole' ? { mode: 'sharp' } : {}));
      S.sel = S.shapes.length - 1;
    }
    status(''); refreshList(); invalidate();
  }

  // ---------- coordinate helpers ----------
  const w2s = (p) => [S.vp.ox + p[0] * S.vp.s, S.vp.oy - p[1] * S.vp.s];
  const s2w = (x, y) => [(x - S.vp.ox) / S.vp.s, (S.vp.oy - y) / S.vp.s];
  const snap = (p) => { const g = S.P.snap; return g > 0 ? [Math.round(p[0] / g) * g, Math.round(p[1] / g) * g] : p; };
  const profileBB = () => {
    const polys = S.shapes.filter((s) => s.pts.length >= T.minPts(s) && s.kind !== 'hole').flatMap(T.outlineOf);
    return polys.length ? T.bbox(polys) : { x0: -10, y0: -10, x1: 50, y1: 50, w: 60, h: 60 };
  };
  function fit(bb) {
    const w = cv.clientWidth || 800, h = cv.clientHeight || 600;
    bb = bb || profileBB();
    const s = Math.min((w - 80) / Math.max(bb.w, 1), (h - 80) / Math.max(bb.h, 1));
    S.vp.s = s; S.vp.ox = (w - bb.w * s) / 2 - bb.x0 * s; S.vp.oy = (h + bb.h * s) / 2 + bb.y0 * s;
  }

  // ---------- drawing ----------
  function resize() { const r = cv.getBoundingClientRect(); cv.width = r.width * devicePixelRatio; cv.height = r.height * devicePixelRatio; redraw(); }
  window.addEventListener('resize', resize);

  function path(poly, close = true) {
    poly.forEach((p, i) => { const q = w2s(p); i ? ctx.lineTo(q[0], q[1]) : ctx.moveTo(q[0], q[1]); });
    if (close) ctx.closePath();
  }
  function grid() {
    const w = cv.clientWidth, h = cv.clientHeight, s = S.vp.s;
    const step = s > 20 ? 1 : s > 5 ? 6 : 12;
    const a = s2w(0, h), b = s2w(w, 0);
    ctx.lineWidth = 1;
    for (let x = Math.floor(a[0] / step) * step; x <= b[0]; x += step) { ctx.strokeStyle = x % 12 === 0 ? '#bbb' : '#e4e4e4'; const sx = w2s([x, 0])[0]; ctx.beginPath(); ctx.moveTo(sx, 0); ctx.lineTo(sx, h); ctx.stroke(); }
    for (let y = Math.floor(a[1] / step) * step; y <= b[1]; y += step) { ctx.strokeStyle = y % 12 === 0 ? '#bbb' : '#e4e4e4'; const sy = w2s([0, y])[1]; ctx.beginPath(); ctx.moveTo(0, sy); ctx.lineTo(w, sy); ctx.stroke(); }
  }
  function drawPiece(piece, fill, stroke, off = [0, 0], lw = 1) {
    const mv = (r) => r.map((p) => [p[0] + off[0], p[1] + off[1]]);
    ctx.beginPath(); path(mv(piece.outer)); for (const h of piece.holes) path(mv(h));
    ctx.fillStyle = fill; ctx.fill('evenodd'); ctx.strokeStyle = stroke; ctx.lineWidth = lw; ctx.stroke();
  }

  function redraw() {
    const w = cv.clientWidth, h = cv.clientHeight;
    ctx.setTransform(devicePixelRatio, 0, 0, devicePixelRatio, 0, 0);
    ctx.clearRect(0, 0, w, h);
    $('nav').style.display = S.view === 'layers' || S.view === 'sheets' ? '' : 'none';
    if (S.view === 'draw') drawView();
    else if (S.view === 'layers') layersView();
    else if (S.view === 'stack') stackView();
    else sheetsView();
  }

  function drawView() {
    grid();
    ctx.strokeStyle = '#888'; ctx.lineWidth = 1.5;
    const o = w2s([0, 0]); ctx.beginPath(); ctx.moveTo(o[0] - 8, o[1]); ctx.lineTo(o[0] + 8, o[1]); ctx.moveTo(o[0], o[1] - 8); ctx.lineTo(o[0], o[1] + 8); ctx.stroke();
    S.shapes.forEach((s, i) => {
      if (s.pts.length < T.minPts(s)) return;
      const rings = T.outlineOf(s), hole = s.kind === 'hole', selc = i === S.sel;
      ctx.beginPath(); for (const r of rings) path(r);
      ctx.fillStyle = hole ? 'rgba(220,60,60,0.12)' : s.kind === 'ribbon' ? 'rgba(200,140,60,0.35)' : 'rgba(60,110,200,0.16)'; ctx.fill('evenodd');
      ctx.setLineDash(hole ? [6, 4] : []); ctx.lineWidth = selc ? 2.5 : 1.5; ctx.strokeStyle = hole ? '#c33' : s.kind === 'ribbon' ? '#8a5a1a' : '#25c'; ctx.stroke(); ctx.setLineDash([]);
      if (s.kind === 'ribbon') { ctx.beginPath(); path(T.shapePoly(s), !!s.closed); ctx.strokeStyle = 'rgba(0,0,0,.35)'; ctx.lineWidth = 1; ctx.setLineDash([2, 3]); ctx.stroke(); ctx.setLineDash([]); }
      if (s.kind === 'ribbon') {
        const per = Math.max(1, S.P.stagger | 0);
        for (let ph = 0; ph < Math.min(per, 4); ph++) for (const mkr of T.seamMarks(s, ph, S.P)) {
          const a = w2s([mkr.p[0] - mkr.nrm[0] * mkr.h, mkr.p[1] - mkr.nrm[1] * mkr.h]), b = w2s([mkr.p[0] + mkr.nrm[0] * mkr.h, mkr.p[1] + mkr.nrm[1] * mkr.h]);
          ctx.beginPath(); ctx.moveTo(a[0], a[1]); ctx.lineTo(b[0], b[1]); ctx.strokeStyle = PHASE_COLORS[ph]; ctx.lineWidth = 2; ctx.stroke();
        }
      }
      if (selc) {
        ctx.beginPath(); path(s.pts, T.isClosed(s)); ctx.strokeStyle = '#999'; ctx.lineWidth = 1; ctx.stroke();
        for (const p of s.pts) { const q = w2s(p); ctx.fillStyle = '#fff'; ctx.strokeStyle = '#000'; ctx.fillRect(q[0] - 4, q[1] - 4, 8, 8); ctx.strokeRect(q[0] - 4, q[1] - 4, 8, 8); }
      }
    });
    if (S.draft) {
      const pts = S.draft.pts.concat([snap(s2w(...S.mouse))]);
      ctx.beginPath(); path(pts, false); ctx.strokeStyle = S.draft.kind === 'hole' ? '#c33' : '#25c'; ctx.lineWidth = 1.5; ctx.stroke();
      ctx.fillStyle = '#25c'; for (const p of S.draft.pts) { const q = w2s(p); ctx.fillRect(q[0] - 3, q[1] - 3, 6, 6); }
    }
    const s = S.shapes[S.sel];
    if (!S.draft && s && s.pts.length > 1) { const bb = T.bbox(T.outlineOf(s)); status(`${s.name}: ${bb.w.toFixed(2)} × ${bb.h.toFixed(2)} in` + (s.kind === 'ribbon' ? `, wall ${s.t}"` : '')); }
  }

  function layersView() {
    if (!S.layers) { status('Press "1. Slice" first.'); return; }
    const L = S.layers.layers[S.layerIdx];
    grid();
    L.pieces.forEach((p, i) => drawPiece(p, COLORS[i % COLORS.length] + '66', '#000'));
    status(S.sliceMsg || '');
    $('navLabel').textContent = `Layer ${S.layerIdx + 1} / ${S.layers.layers.length}  (${(L.z - S.P.ply / 2).toFixed(2)}–${(L.z + S.P.ply / 2).toFixed(2)} in), ${L.pieces.length} piece(s)`;
  }

  // Oblique view of the whole stack: each layer is the same profile shifted back along the width axis.
  const DEPTH = [0.55, 0.38];
  function stackView() {
    if (!S.layers) { status('Press "1. Slice" first.'); return; }
    const Ls = S.layers.layers;
    for (let i = Ls.length - 1; i >= 0; i--) {
      const off = [DEPTH[0] * i * S.P.ply, DEPTH[1] * i * S.P.ply];
      const fill = `hsl(${34 + (i % 3)}, ${52 + (i % 2) * 4}%, ${66 + (i % 3) * 3}%)`;
      for (const p of Ls[i].pieces) drawPiece(p, fill, 'rgba(70,40,10,.55)', off, 0.7);
    }
    status(`${Ls.length} layers, oblique preview (front = width 0)`);
  }

  function sheetsView() {
    if (!S.nestRes) { status('Press "2. Nest" first.'); return; }
    const sh = S.nestRes.sheets[S.sheetIdx];
    if (!sh) return;
    ctx.beginPath(); path([[0, 0], [S.P.sheetW, 0], [S.P.sheetW, S.P.sheetH], [0, S.P.sheetH]]);
    ctx.fillStyle = '#f3e3c3'; ctx.fill(); ctx.strokeStyle = '#000'; ctx.lineWidth = 2; ctx.stroke();
    for (const it of sh.items) {
      const col = COLORS[it.layer % COLORS.length];
      drawPiece({ outer: it.outer, holes: it.holes }, col + '88', '#000', [it.x, it.y]);
      if (it.w * S.vp.s > 26) { const c = w2s([it.x + it.w / 2, it.y + it.h / 2]); ctx.fillStyle = '#000'; ctx.font = '11px sans-serif'; ctx.textAlign = 'center'; ctx.fillText('L' + (it.layer + 1), c[0], c[1]); }
    }
    $('navLabel').textContent = `Sheet ${S.sheetIdx + 1} / ${S.nestRes.sheets.length}  (${sh.items.length} parts)`;
  }

  function status(t) { $('status').textContent = t; }
  function setView(v) {
    S.view = v;
    for (const [id, name] of [['vDraw', 'draw'], ['vLayers', 'layers'], ['vStack', 'stack'], ['vSheets', 'sheets']]) $(id).classList.toggle('on', name === v);
    if (v === 'sheets' && S.nestRes) fit({ x0: 0, y0: 0, x1: S.P.sheetW, y1: S.P.sheetH, w: S.P.sheetW, h: S.P.sheetH });
    if (v === 'layers' && S.layers) fit(S.layers.bb.w ? S.layers.bb : null);
    if (v === 'stack' && S.layers) {
      const b = S.layers.bb, n = S.layers.layers.length * S.P.ply;
      fit({ x0: b.x0, y0: b.y0, x1: b.x1 + DEPTH[0] * n, y1: b.y1 + DEPTH[1] * n, w: b.w + DEPTH[0] * n, h: b.h + DEPTH[1] * n });
    }
    if (v === 'draw') fit();
    status(''); redraw();
  }
  $('vDraw').onclick = () => setView('draw');
  $('vLayers').onclick = () => { if (!S.layers) doSlice(); setView('layers'); };
  $('vStack').onclick = () => { if (!S.layers) doSlice(); setView('stack'); };
  $('vSheets').onclick = () => { if (!S.nestRes) doNest(); else setView('sheets'); };
  $('prev').onclick = () => nav(-1);
  $('next').onclick = () => nav(1);
  function nav(d) {
    if (S.view === 'layers' && S.layers) S.layerIdx = (S.layerIdx + d + S.layers.layers.length) % S.layers.layers.length;
    if (S.view === 'sheets' && S.nestRes) S.sheetIdx = (S.sheetIdx + d + S.nestRes.sheets.length) % S.nestRes.sheets.length;
    redraw();
  }

  // ---------- pipeline ----------
  const flatParts = (lay) => lay.layers.flatMap((l) => l.pieces.map((piece) => ({ layer: l.index, piece })));
  // Sheets needed as a fraction: full sheets + how far along the last one the parts reach (offcut matters).
  function effSheets(r) {
    if (!r.sheets.length) return 0;
    const last = r.sheets[r.sheets.length - 1].items;
    const ext = Math.max(0, ...last.map((i) => i.x + i.w)) / S.P.sheetW;
    return r.sheets.length - 1 + ext;
  }
  function doSlice() {
    const t = performance.now();
    S.layers = T.slice(S.shapes, S.P); S.nestRes = null; S.layerIdx = 0;
    const n = S.layers.layers.length, parts = S.layers.layers.reduce((a, l) => a + l.pieces.length, 0);
    S.sliceMsg = `${n} layers × ${S.P.ply}" = ${(n * S.P.ply).toFixed(2)}" wide, ${parts} parts (${Math.round(performance.now() - t)} ms)`;
    renderStats(); redraw();
  }
  async function doNest() {
    if (!S.layers) doSlice();
    const parts = flatParts(S.layers);
    if (!parts.length) { status('Nothing to nest — draw a ribbon or solid first.'); return; }
    const t = performance.now();
    S.nestRes = await T.nest(parts, S.P, (i, n) => status(`Nesting ${i}/${n}…`));
    S.sheetIdx = 0;
    setView('sheets');
    renderStats();
    status(`${parts.length} parts → ${S.nestRes.sheets.length} sheet(s) (${Math.round(performance.now() - t)} ms)`);
  }
  $('doSlice').onclick = () => { doSlice(); setView('layers'); };
  $('doNest').onclick = doNest;
  $('exSvg').onclick = () => S.nestRes ? T.download('table-sheets.svg', T.svg(S.nestRes.sheets, S.P), 'image/svg+xml') : status('Nest first.');
  $('exDxf').onclick = () => S.nestRes ? T.download('table-sheets.dxf', T.dxf(S.nestRes.sheets, S.P)) : status('Nest first.');
  $('exDxf1').onclick = () => S.nestRes ? T.download(`sheet-${S.sheetIdx + 1}.dxf`, T.dxf(S.nestRes.sheets, S.P, S.sheetIdx)) : status('Nest first.');

  function renderStats() {
    const el = $('stats');
    const lines = [];
    const lay = S.layers;
    if (!lay) { el.textContent = `Layers: ${Math.max(1, Math.ceil(S.P.width / S.P.ply - 1e-9))} (${S.P.width}" / ${S.P.ply}" ply)\nPress Slice / Nest.`; return; }
    const n = lay.layers.length, parts = flatParts(lay);
    const areas = parts.map((p) => Math.abs(T.area(p.piece.outer)));
    const dims = parts.map((p) => { const b = T.bbox([p.piece.outer]); return [Math.max(b.w, b.h), Math.min(b.w, b.h)]; });
    const total = areas.reduce((a, b) => a + b, 0);
    lines.push(`Layers: ${n} × ${S.P.ply}" = ${(n * S.P.ply).toFixed(2)}" wide`);
    lines.push(`Parts: ${parts.length} (${(parts.length / n).toFixed(1)} per layer)`);
    if (parts.length) lines.push(`Largest part: ${Math.max(...dims.map((d) => d[0])).toFixed(1)}" long, ${Math.max(...dims.map((d) => d[1])).toFixed(1)}" across`);
    lines.push(`Ply area needed: ${(total / 144).toFixed(1)} ft² (${(total / (S.P.sheetW * S.P.sheetH)).toFixed(2)} sheets)`);
    const r = S.nestRes;
    if (r) {
      lines.push(`Nested: ${r.sheets.length} sheet(s), ${(r.util * 100).toFixed(0)}% used, last sheet filled to ${Math.round(((effSheets(r) % 1) || 1) * 100)}%`);
      if (r.unplaced.length) lines.push(`⚠ ${r.unplaced.length} part(s) too big for the sheet — add seams`);
    }
    el.textContent = lines.join('\n');
  }

  // ---------- seam optimizer ----------
  const ribbons = () => S.shapes.filter((s) => s.kind === 'ribbon' && s.pts.length >= 2);
  function applyLayout(c) {
    const rb = ribbons(), Lmax = Math.max(...rb.map(T.pathLength));
    for (const s of rb) {
      s.seamMode = c.mode;
      s.segs = Math.max(1, Math.ceil((c.n * T.pathLength(s)) / Lmax - 0.01)); // longer ribbons get proportionally more segments
    }
    S.P.maxLen = c.maxLen; $('maxLen').value = c.maxLen;
  }
  async function optimize() {
    if (!ribbons().length) { status('Draw a ribbon first.'); return; }
    const keep = { P: { ...S.P }, seg: ribbons().map((s) => [s.seamMode, s.segs]) };
    const cands = [];
    for (let n = 1; n <= S.P.maxSeg; n++) cands.push({ label: `even ×${n}`, mode: 'even', n, maxLen: 0 });
    for (const m of ['tangent', 'mid']) for (const ml of [0, 36, 24, 18]) cands.push({ label: `${m}${ml ? ' ≤' + ml + '"' : ''}`, mode: m, n: 1, maxLen: ml });
    const rows = [];
    for (let i = 0; i < cands.length; i++) {
      const c = cands[i];
      status(`Optimizing ${i + 1}/${cands.length}: ${c.label}…`);
      await new Promise((r) => setTimeout(r, 0));
      applyLayout(c);
      const lay = T.slice(S.shapes, S.P), parts = flatParts(lay);
      const r = await T.nest(parts, S.P);
      const eff = effSheets(r);
      rows.push({ ...c, parts: parts.length, sheets: r.sheets.length, util: r.util, unplaced: r.unplaced.length, eff, score: r.unplaced.length * 1e4 + eff + 0.002 * parts.length });
    }
    ribbons().forEach((s, i) => { [s.seamMode, s.segs] = keep.seg[i]; });
    Object.assign(S.P, keep.P); syncParams();
    rows.sort((a, b) => a.score - b.score);
    S.opt = rows;
    renderOpt();
    useLayout(rows[0]);
    status(`Best layout: ${rows[0].label} → ${rows[0].sheets} sheet(s)`);
  }
  function useLayout(c) {
    applyLayout(c); refreshList(); invalidate(); doSlice();
    doNest();
  }
  function renderOpt() {
    const el = $('optOut');
    if (!S.opt) { el.innerHTML = ''; return; }
    el.innerHTML = `<table class="opt"><tr><th>layout</th><th>parts</th><th>sheets</th><th>fill</th></tr>${S.opt.map((r, i) =>
      `<tr class="row ${i === 0 ? 'best' : ''}" data-i="${i}"><td>${r.label}${r.unplaced ? ' ⚠' : ''}</td><td>${r.parts}</td><td>${r.eff.toFixed(2)}</td><td>${(r.util * 100).toFixed(0)}%</td></tr>`).join('')}</table>
      <div class="hint">"sheets" is fractional (last sheet counted by how far parts reach). Click a row to apply it.</div>`;
    el.querySelectorAll('tr.row').forEach((tr) => { tr.onclick = () => useLayout(S.opt[+tr.dataset.i]); });
  }
  $('opt').onclick = optimize;

  // ---------- mouse ----------
  const rel = (e) => { const r = cv.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
  function hitVertex(s, m) { return s.pts.findIndex((p) => dist(w2s(p), m) < 8); }
  function distToPoly(poly, p, closed) {
    let best = Infinity;
    const n = closed ? poly.length : poly.length - 1;
    for (let i = 0; i < n; i++) {
      const a = poly[i], b = poly[(i + 1) % poly.length];
      const l2 = (b[0] - a[0]) ** 2 + (b[1] - a[1]) ** 2 || 1;
      const t = Math.max(0, Math.min(1, ((p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1])) / l2));
      best = Math.min(best, Math.hypot(p[0] - (a[0] + t * (b[0] - a[0])), p[1] - (a[1] + t * (b[1] - a[1]))));
    }
    return best;
  }
  function hitShape(m) {
    const w = s2w(...m);
    for (let i = S.shapes.length - 1; i >= 0; i--) {
      const s = S.shapes[i], poly = T.shapePoly(s);
      if (s.kind === 'ribbon') { if (distToPoly(poly, w, !!s.closed) <= s.t / 2 + 4 / S.vp.s) return i; }
      else if (inside(poly, w)) return i;
    }
    return -1;
  }
  function inside(poly, p) {
    let c = false;
    for (let i = 0, j = poly.length - 1; i < poly.length; j = i++)
      if ((poly[i][1] > p[1]) !== (poly[j][1] > p[1]) && p[0] < ((poly[j][0] - poly[i][0]) * (p[1] - poly[i][1])) / (poly[j][1] - poly[i][1]) + poly[i][0]) c = !c;
    return c;
  }
  cv.addEventListener('contextmenu', (e) => e.preventDefault());
  cv.addEventListener('mousedown', (e) => {
    const m = rel(e);
    if (e.button === 2 || e.button === 1 || e.altKey) { S.pan = { m, ox: S.vp.ox, oy: S.vp.oy }; return; }
    if (S.view !== 'draw') return;
    if (S.draft) {
      const d = S.draft;
      if (d.kind !== 'ribbon' && d.pts.length >= 3 && dist(w2s(d.pts[0]), m) < 10) { finishDraft(); return; }
      d.pts.push(snap(s2w(...m))); redraw(); return;
    }
    const s = S.shapes[S.sel];
    if (s) {
      const vi = hitVertex(s, m);
      if (vi >= 0) {
        if (e.shiftKey && s.pts.length > T.minPts(s)) { s.pts.splice(vi, 1); invalidate(); return; }
        S.drag = { s, vi }; return;
      }
    }
    S.sel = hitShape(m); refreshList(); redraw();
  });
  window.addEventListener('mousemove', (e) => {
    const m = rel(e); S.mouse = m;
    if (S.pan) { S.vp.ox = S.pan.ox + m[0] - S.pan.m[0]; S.vp.oy = S.pan.oy + m[1] - S.pan.m[1]; redraw(); return; }
    if (S.drag) { S.drag.s.pts[S.drag.vi] = snap(s2w(...m)); S.layers = null; S.nestRes = null; redraw(); return; }
    if (S.draft) redraw();
  });
  window.addEventListener('mouseup', () => { if (S.drag) { S.drag = null; invalidate(); } S.pan = null; });
  cv.addEventListener('dblclick', (e) => {
    const m = rel(e);
    if (S.draft) { finishDraft(); return; }
    const s = S.shapes[S.sel]; if (!s || S.view !== 'draw') return;
    const n = T.isClosed(s) ? s.pts.length : s.pts.length - 1;
    let best = -1, bd = 10;
    for (let i = 0; i < n; i++) {
      const a = w2s(s.pts[i]), b = w2s(s.pts[(i + 1) % s.pts.length]);
      const l2 = (b[0] - a[0]) ** 2 + (b[1] - a[1]) ** 2 || 1;
      const t = Math.max(0, Math.min(1, ((m[0] - a[0]) * (b[0] - a[0]) + (m[1] - a[1]) * (b[1] - a[1])) / l2));
      const d = dist(m, [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
      if (d < bd) { bd = d; best = i; }
    }
    if (best >= 0) { s.pts.splice(best + 1, 0, snap(s2w(...m))); invalidate(); }
  });
  cv.addEventListener('wheel', (e) => {
    e.preventDefault();
    const m = rel(e), w = s2w(...m), f = e.deltaY < 0 ? 1.15 : 1 / 1.15;
    S.vp.s *= f; S.vp.ox = m[0] - w[0] * S.vp.s; S.vp.oy = m[1] + w[1] * S.vp.s; redraw();
  }, { passive: false });
  window.addEventListener('keydown', (e) => {
    if (['INPUT', 'SELECT'].includes(e.target.tagName)) return;
    if (e.key === 'Enter' && S.draft) finishDraft();
    if (e.key === 'Escape' && S.draft) { S.draft = null; status(''); redraw(); }
    if ((e.key === 'Delete' || e.key === 'Backspace') && !S.draft && S.view === 'draw') $('del').click();
  });

  // ---------- save / load ----------
  const snapshot = () => ({ P: S.P, shapes: S.shapes, nid: S.nid });
  function save() { try { localStorage.setItem(KEY, JSON.stringify(snapshot())); } catch (e) {} }
  function restore(o) {
    S.P = { ...DEFAULTS, ...o.P };
    S.shapes = (o.shapes || []).map((s) => ({ ...mk('x', 'solid', []), ...s, id: s.id }));
    S.nid = Math.max(o.nid || 1, ...S.shapes.map((s) => s.id + 1), 1);
    S.sel = S.shapes.length ? 0 : -1; S.layers = null; S.nestRes = null; S.opt = null;
  }
  $('save').onclick = () => T.download('table-design.json', JSON.stringify(snapshot(), null, 1), 'application/json');
  $('load').onclick = () => $('file').click();
  $('file').onchange = async (e) => { const f = e.target.files[0]; if (!f) return; restore(JSON.parse(await f.text())); syncParams(); refreshList(); renderOpt(); renderStats(); setView('draw'); };
  $('exLoad').onclick = () => { loadExample($('exSel').value); setView('draw'); };

  // ---------- boot ----------
  let saved = null;
  try { saved = JSON.parse(localStorage.getItem(KEY)); } catch (e) {}
  resize();
  if (saved && saved.shapes && saved.shapes.length) { restore(saved); fit(); syncParams(); refreshList(); renderStats(); redraw(); } else loadExample('fold');
  window.S = S; // handy for the console
})();
