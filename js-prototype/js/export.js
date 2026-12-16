// SVG and DXF export of nested sheets. Units: inches. Y is up in the model.
(function (g) {
  const T = g.T;
  const GAP = 6;

  function placed(item) {
    const mv = (p) => [p[0] + item.x, p[1] + item.y];
    return { outer: item.outer.map(mv), holes: item.holes.map((r) => r.map(mv)) };
  }

  function svg(sheets, P) {
    const H = P.sheetH, W = P.sheetW;
    const totalH = sheets.length * (H + GAP) - GAP;
    const d = (ring, oy) => 'M' + ring.map((p) => `${p[0].toFixed(4)},${(oy + H - p[1]).toFixed(4)}`).join('L') + 'Z';
    let body = '';
    sheets.forEach((sh, i) => {
      const oy = i * (H + GAP);
      body += `<g id="sheet${i + 1}">\n<rect x="0" y="${oy}" width="${W}" height="${H}" fill="none" stroke="#999" stroke-width="0.03" id="sheet-outline-${i + 1}"/>\n`;
      for (const it of sh.items) {
        const p = placed(it);
        body += `<path class="cut" data-layer="${it.layer + 1}" fill="none" stroke="#000" stroke-width="0.02" d="${[p.outer, ...p.holes].map((r) => d(r, oy)).join(' ')}"/>\n`;
      }
      body += '</g>\n';
    });
    return `<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns="http://www.w3.org/2000/svg" width="${W}in" height="${totalH}in" viewBox="0 0 ${W} ${totalH}">\n${body}</svg>\n`;
  }

  // Minimal R12 ASCII DXF (POLYLINE/VERTEX) -- widely accepted by CAM software.
  function dxf(sheets, P, only) {
    const L = [];
    const w = (c, v) => L.push(String(c), String(v));
    w(0, 'SECTION'); w(2, 'HEADER'); w(9, '$ACADVER'); w(1, 'AC1009'); w(9, '$INSUNITS'); w(70, 1); w(0, 'ENDSEC');
    w(0, 'SECTION'); w(2, 'TABLES');
    w(0, 'TABLE'); w(2, 'LTYPE'); w(70, 1); w(0, 'LTYPE'); w(2, 'CONTINUOUS'); w(70, 0); w(3, 'Solid line'); w(72, 65); w(73, 0); w(40, 0); w(0, 'ENDTAB');
    w(0, 'TABLE'); w(2, 'LAYER'); w(70, 2);
    w(0, 'LAYER'); w(2, 'CUT'); w(70, 0); w(62, 7); w(6, 'CONTINUOUS');
    w(0, 'LAYER'); w(2, 'SHEET'); w(70, 0); w(62, 5); w(6, 'CONTINUOUS');
    w(0, 'ENDTAB'); w(0, 'ENDSEC');
    w(0, 'SECTION'); w(2, 'ENTITIES');
    const poly = (ring, layer, ox) => {
      w(0, 'POLYLINE'); w(8, layer); w(66, 1); w(10, 0); w(20, 0); w(30, 0); w(70, 1);
      for (const p of ring) { w(0, 'VERTEX'); w(8, layer); w(10, (p[0] + ox).toFixed(5)); w(20, p[1].toFixed(5)); w(30, 0); }
      w(0, 'SEQEND'); w(8, layer);
    };
    sheets.forEach((sh, i) => {
      if (only != null && only !== i) return;
      const ox = only != null ? 0 : i * (P.sheetW + GAP);
      poly([[0, 0], [P.sheetW, 0], [P.sheetW, P.sheetH], [0, P.sheetH]], 'SHEET', ox);
      for (const it of sh.items) { const p = placed(it); poly(p.outer, 'CUT', ox); for (const h of p.holes) poly(h, 'CUT', ox); }
    });
    w(0, 'ENDSEC'); w(0, 'EOF');
    return L.join('\n') + '\n';
  }

  function download(name, text, type) {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([text], { type: type || 'text/plain' }));
    a.download = name;
    document.body.appendChild(a); a.click(); a.remove();
  }

  g.T = Object.assign(g.T || {}, { svg, dxf, download, placed });
})(typeof window !== 'undefined' ? window : globalThis);
