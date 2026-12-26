"""A generic layout audit for the page: no text is cut off and no text or control overlaps another one.

AUDIT_JS is one function that runs in the page (`page.evaluate(AUDIT_JS, options)`); `audit(page)` is the Python
helper. It looks at every VISIBLE element that has its own text (labels, buttons, spans, cells, input and select values)
and every control (button, input, select, textarea), and reports:

  cut       the text is wider or higher than the box that clips it (overflow hidden or clip: scrollWidth or scrollHeight
            larger than the client size), or the text leaves a clipping ancestor or the viewport.
  ellipsis  `text-overflow: ellipsis` is on and the text is shortened, but no title (own or of an ancestor) holds the
            full text: the user cannot read it anywhere.
  overlap   the rect of one text or control cuts the rect of another one by more than 1 px, and the two are neither
            ancestor and descendant nor in different layers (a popover on top of one of them is a different layer).

  canvas-cut / canvas-overlap / canvas-line   (canvas text, recorded by CANVAS_HOOK_JS) the text leaves its canvas; it overlaps
            other text of the same canvas or a DOM text or control; a drawn line crosses it (unless a filled plate covers the line).
  wrap      a row that must stay on one line (ONE_LINE, by selector) has children on a second line.

"Visible" means: it has a box, it is not hidden or transparent, and the browser's hit test finds it (or a part of it) at
one of five points of its rect. So a page behind an open dialog is not audited, and a canvas drawing is not text.

Each finding is {kind, path, text, rects}. ALLOW is the short list of intended overlaps and cuts: a selector and the
reason. A new entry needs a reason that says why the overlap is designed; a real finding is fixed in static/."""

ALLOW = [
    # (selector, kinds, reason)
    # The list is empty on purpose. Each entry is shown to work by test_layout_no_cut.py.
]

# Rows that must stay on one line: a child on a second line is a finding (kind wrap). Selector, reason.
ONE_LINE = [
    ("#topbar", "the toolbar is one row down to 900 px"),
    ("#statusbar", "the status line is one row"),
    ("#inspector .insRow", "an Inspector row is a label and its control"),
    (".hostBar, #hostBar", "the strip of the host window"),
]

CANVAS_HOOK_JS = r"""
() => {
  if (window.__DSCV) return;
  const M = window.__DSCV = new Map();   // canvas -> { texts, lines, plates, seq }
  const rec = c => { let r = M.get(c); if (!r) { r = { texts: [], lines: [], plates: [], seq: 0 }; M.set(c, r); } return r; };
  const P = CanvasRenderingContext2D.prototype, paths = new WeakMap();
  const path = ctx => { let p = paths.get(ctx); if (!p) { p = { segs: [], cur: null, start: null }; paths.set(ctx, p); } return p; };
  const pt = (ctx, x, y) => { const m = ctx.getTransform(); return [m.a * x + m.c * y + m.e, m.b * x + m.d * y + m.f]; };
  const reset = c => { const r = M.get(c); if (r) { r.texts = []; r.lines = []; r.plates = []; } };
  const wrap = (name, fn) => { const o = P[name]; P[name] = function (...a) { try { fn(this, a); } catch (e) { /* the hook never breaks the page */ } return o.apply(this, a); }; };
  const full = (ctx, x0, y0, x1, y1) => { const c = ctx.canvas; return x0 <= 1 && y0 <= 1 && x1 >= c.width - 1 && y1 >= c.height - 1; };
  const box = (ctx, x, y, w, h) => { const a = pt(ctx, x, y), b = pt(ctx, x + w, y + h); return [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[0], b[0]), Math.max(a[1], b[1])]; };
  const text = (ctx, a) => {
    const r = rec(ctx.canvas); if (r.texts.length > 3000) return;
    const t = String(a[0]), m = ctx.measureText(t), x = a[1], y = a[2];
    const q = [pt(ctx, x - m.actualBoundingBoxLeft, y - m.actualBoundingBoxAscent), pt(ctx, x + m.actualBoundingBoxRight, y + m.actualBoundingBoxDescent)];
    const l = Math.min(q[0][0], q[1][0]), tp = Math.min(q[0][1], q[1][1]), rr = Math.max(q[0][0], q[1][0]), b = Math.max(q[0][1], q[1][1]);
    if (!t.trim() || rr - l < 0.5) return;
    r.texts.push({ text: t, l, t: tp, r: rr, b, seq: r.seq++ });
  };
  wrap('fillText', text); wrap('strokeText', text);
  wrap('clearRect', (ctx, a) => { const b = box(ctx, a[0], a[1], a[2], a[3]); if (full(ctx, ...b)) reset(ctx.canvas); });
  wrap('fillRect', (ctx, a) => {
    const b = box(ctx, a[0], a[1], a[2], a[3]), r = rec(ctx.canvas);
    if (full(ctx, ...b)) { reset(ctx.canvas); return; }
    const am = /rgba?\([^)]*,\s*([\d.]+)\)\s*$/.exec(String(ctx.fillStyle)), alpha = (am && /rgba/.test(String(ctx.fillStyle)) ? parseFloat(am[1]) : 1) * ctx.globalAlpha;
    const opaque = alpha >= 0.9;
    if (opaque && !(b[2] - b[0] <= 3 || b[3] - b[1] <= 3)) r.plates.push({ l: b[0], t: b[1], r: b[2], b: b[3], seq: r.seq++, col: String(ctx.fillStyle) });
    else if (b[2] - b[0] <= 3 || b[3] - b[1] <= 3) r.lines.push({ rect: true, l: b[0], t: b[1], r: b[2], b: b[3], w: 1, seq: r.seq++ });
  });
  wrap('beginPath', ctx => { const p = path(ctx); p.segs = []; p.cur = null; p.start = null; });
  wrap('moveTo', (ctx, a) => { const p = path(ctx); p.cur = pt(ctx, a[0], a[1]); p.start = p.cur; });
  wrap('lineTo', (ctx, a) => { const p = path(ctx), n = pt(ctx, a[0], a[1]); if (p.cur) p.segs.push([p.cur[0], p.cur[1], n[0], n[1]]); p.cur = n; if (!p.start) p.start = n; });
  wrap('rect', (ctx, a) => { const p = path(ctx), b = box(ctx, a[0], a[1], a[2], a[3]); p.segs.push([b[0], b[1], b[2], b[1]], [b[2], b[1], b[2], b[3]], [b[2], b[3], b[0], b[3]], [b[0], b[3], b[0], b[1]]); });
  wrap('stroke', ctx => { const p = path(ctx), r = rec(ctx.canvas); for (const s of p.segs) r.lines.push({ x0: s[0], y0: s[1], x1: s[2], y1: s[3], w: ctx.lineWidth, seq: r.seq++ }); });
  wrap('strokeRect', (ctx, a) => { const b = box(ctx, a[0], a[1], a[2], a[3]), r = rec(ctx.canvas), w = ctx.lineWidth;
    for (const s of [[b[0], b[1], b[2], b[1]], [b[2], b[1], b[2], b[3]], [b[2], b[3], b[0], b[3]], [b[0], b[3], b[0], b[1]]]) r.lines.push({ x0: s[0], y0: s[1], x1: s[2], y1: s[3], w, seq: r.seq++ }); });
  for (const dim of ['width', 'height']) {
    const d = Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, dim);
    Object.defineProperty(HTMLCanvasElement.prototype, dim, { get: d.get, set(v) { reset(this); d.set.call(this, v); }, configurable: true });
  }
}
"""

AUDIT_JS = r"""
(opts) => {
  const allow = opts.allow || [];
  const root = opts.root ? document.querySelector(opts.root) : document.body;
  const vw = document.documentElement.clientWidth, vh = document.documentElement.clientHeight;
  const csCache = new Map();
  const cs = e => { let c = csCache.get(e); if (!c) { c = getComputedStyle(e); csCache.set(e, c); } return c; };
  const SKIP_TAGS = new Set(['SCRIPT', 'STYLE', 'TEMPLATE', 'NOSCRIPT', 'CANVAS', 'SVG', 'OPTION', 'OPTGROUP', 'HEAD', 'META', 'LINK', 'AUDIO', 'VIDEO', 'IMG']);
  const CONTROL_TAGS = new Set(['BUTTON', 'INPUT', 'SELECT', 'TEXTAREA']);
  const inSvg = e => !!e.closest('svg');
  const norm = s => (s || '').replace(/\s+/g, ' ').trim();

  function rectOf(r) { return { l: +r.left.toFixed(1), t: +r.top.toFixed(1), r: +r.right.toFixed(1), b: +r.bottom.toFixed(1) }; }
  function inter(a, b) {
    const l = Math.max(a.l, b.l), t = Math.max(a.t, b.t), r = Math.min(a.r, b.r), bo = Math.min(a.b, b.b);
    return r > l && bo > t ? { l, t, r, b: bo } : null;
  }
  function path(e) {
    const parts = [];
    for (let n = e; n && n.nodeType === 1 && n !== document.body && parts.length < 4; n = n.parentElement) {
      let s = n.tagName.toLowerCase();
      if (n.id) { parts.unshift(s + '#' + n.id); break; }
      const c = [...n.classList].slice(0, 2).join('.');
      parts.unshift(c ? s + '.' + c : s);
    }
    return parts.join(' > ');
  }
  function hiddenByStyle(e) {
    for (let n = e; n && n.nodeType === 1; n = n.parentElement) {
      const c = cs(n);
      if (c.display === 'none' || c.visibility === 'hidden' || c.visibility === 'collapse' || +c.opacity === 0 || n.hasAttribute('hidden') || n.hasAttribute('inert')) return true;
      if (n.tagName === 'DETAILS' && !n.open) {   // the content of a closed details is not shown (it keeps a box in the tree); its summary is
        const sm = [...n.children].find(k => k.tagName === 'SUMMARY');
        if (!(sm && sm.contains(e))) return true;
      }
    }
    return false;
  }
  function ownTextNodes(e) {
    return [...e.childNodes].filter(n => n.nodeType === 3 && n.nodeValue.trim() !== '');
  }
  function textRect(e) {   // the union of the rects of the own text of the element (Range)
    let u = null;
    for (const n of ownTextNodes(e)) {
      const rg = document.createRange(); rg.selectNodeContents(n);
      for (const r of rg.getClientRects()) {
        if (r.width < 0.5 || r.height < 0.5) continue;
        const q = rectOf(r);
        u = u ? { l: Math.min(u.l, q.l), t: Math.min(u.t, q.t), r: Math.max(u.r, q.r), b: Math.max(u.b, q.b) } : q;
      }
    }
    return u;
  }
  function textOf(e) {
    if (e.tagName === 'INPUT') return norm(e.type === 'checkbox' || e.type === 'radio' || e.type === 'range' ? '' : e.value || e.placeholder);
    if (e.tagName === 'SELECT') return norm(e.selectedOptions[0] ? e.selectedOptions[0].textContent : '');
    if (e.tagName === 'TEXTAREA') return norm(e.value);
    return norm(ownTextNodes(e).map(n => n.nodeValue).join(' '));
  }
  // the clipping chain of an element: ancestors (and itself) that clip: hard (hidden, clip) and scrollers (auto, scroll)
  function clips(e) {
    const hard = [], scroll = [];
    for (let n = e; n && n.nodeType === 1; n = n.parentElement) {
      const c = cs(n), isH = o => o === 'hidden' || o === 'clip', isS = o => o === 'auto' || o === 'scroll';
      if (isH(c.overflowX) || isH(c.overflowY)) hard.push({ n, x: isH(c.overflowX), y: isH(c.overflowY) });   // per axis: "hidden auto" clips x and scrolls y
      if (isS(c.overflowX) || isS(c.overflowY)) scroll.push(n);
    }
    return { hard, scroll };
  }
  function clientBox(n) {   // the padding box of an element
    const r = n.getBoundingClientRect(), c = cs(n);
    return { l: r.left + (parseFloat(c.borderLeftWidth) || 0), t: r.top + (parseFloat(c.borderTopWidth) || 0),
             r: r.right - (parseFloat(c.borderRightWidth) || 0), b: r.bottom - (parseFloat(c.borderBottomWidth) || 0) };
  }
  function related(a, b) { return !!a && !!b && (a === b || a.contains(b) || b.contains(a)); }
  function hit(e, rect) {   // the hit test finds the element (or a relative of it) at one of five points
    const pts = [[.5, .5], [.2, .5], [.8, .5], [.5, .25], [.5, .75]];
    for (const [fx, fy] of pts) {
      const x = rect.l + (rect.r - rect.l) * fx, y = rect.t + (rect.b - rect.t) * fy;
      if (x < 0 || y < 0 || x >= vw || y >= vh) continue;
      const top = document.elementFromPoint(x, y);
      if (top && related(top, e)) return true;
    }
    return false;
  }
  function allowed(e, kind) {
    return allow.some(a => (!a.kinds || a.kinds.includes(kind)) && e.closest(a.sel));
  }
  function tipOf(e) {
    const t = [];
    for (let n = e; n && n.nodeType === 1; n = n.parentElement) { if (n.title) t.push(n.title); const a = n.getAttribute('aria-label'); if (a && n === e) t.push(a); }
    return norm(t.join(' '));
  }

  const out = [], items = [];
  let checked = 0;
  const all = [...root.querySelectorAll('*')];
  if (root !== document.body) all.unshift(root);
  for (const e of all) {
    if (SKIP_TAGS.has(e.tagName.toUpperCase()) || inSvg(e)) continue;
    if (e.tagName === 'INPUT' && (e.type === 'hidden' || e.type === 'file')) continue;
    const control = CONTROL_TAGS.has(e.tagName);
    const text = textOf(e);
    if (!control && !text) continue;
    if (e.getClientRects().length === 0 || hiddenByStyle(e)) continue;
    const box = e.getBoundingClientRect();
    if (box.width < 2 || box.height < 2) continue;
    const tr = control ? null : textRect(e);
    let rect = control ? rectOf(box) : tr;
    if (!rect) continue;
    const ck = clips(e);
    // the visible part: cut by the scrollers (their own scrolling shows the rest) and the viewport; hard clips are the check
    let vis = rect;
    for (const s of ck.scroll) { if (s === e) continue; vis = vis && inter(vis, clientBox(s)); }
    if (!vis) continue;
    vis = inter(vis, { l: 0, t: 0, r: vw, b: vh }) || null;
    const hardRects = ck.hard.filter(h => h.n !== document.body && h.n !== document.documentElement).map(h => ({ n: h.n, x: h.x, y: h.y, r: clientBox(h.n) }));
    let shown = vis;
    for (const h of hardRects) { if (!shown) break; shown = inter(shown, { l: h.x ? h.r.l : -1e9, r: h.x ? h.r.r : 1e9, t: h.y ? h.r.t : -1e9, b: h.y ? h.r.b : 1e9 }); }
    if (!shown) continue;   // fully clipped or outside: not visible
    if (!hit(e, shown)) continue;   // covered by a layer on top (a dialog, a popover) or by a sibling: not visible here
    checked++;
    const label = text || norm(e.getAttribute('aria-label') || e.title || '') || e.tagName.toLowerCase() + (e.type ? '[' + e.type + ']' : '');
    const info = { e, text: label, rect: shown, full: rect, control, hasText: !!text };
    items.push(info);
    const c = cs(e);

    // ---- CUT: the box clips its own text
    if (text && (e.tagName === 'INPUT' || e.tagName === 'SELECT' || e.tagName === 'TEXTAREA' || (e.clientWidth > 0))) {
      const ox = c.overflowX, oy = c.overflowY;
      const clipX = ox === 'hidden' || ox === 'clip', clipY = oy === 'hidden' || oy === 'clip';
      const ell = c.textOverflow === 'ellipsis';
      const wider = e.scrollWidth > e.clientWidth + 1, higher = e.scrollHeight > e.clientHeight + 1;
      if (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA') {
        if (wider && e.type !== 'number') { if (!tipOf(e).includes(text) && !allowed(e, 'cut')) out.push({ kind: 'cut', path: path(e), text, rects: { box: rectOf(box), scroll: [e.scrollWidth, e.clientWidth] } }); }
      } else if (e.tagName === 'SELECT') {
        // a select never scrolls: compare its width with the natural width of a copy that shows only the chosen option
        const cp = document.createElement('select'); cp.className = e.className;
        cp.style.cssText = 'position:absolute;visibility:hidden;width:auto;min-width:0;max-width:none;font:' + c.font + ';padding:' + c.padding + ';border:' + c.border + ';';
        cp.appendChild(new Option(text)); e.parentNode.appendChild(cp);
        const need = cp.getBoundingClientRect().width; cp.remove();
        if (need > box.width + 1 && !allowed(e, 'cut'))   // no tooltip excuse: a cut value in a list looks broken (and the Zoom tooltip holds the word 'Zoom' by chance)
          out.push({ kind: 'cut', path: path(e), text, rects: { box: rectOf(box), need: Math.round(need), has: Math.round(box.width) } });
      } else {
        if (clipX && wider) {
          if (ell) { if (!tipOf(e).includes(text.slice(0, 40)) && !allowed(e, 'ellipsis')) out.push({ kind: 'ellipsis', path: path(e), text, rects: { box: rectOf(box), scroll: [e.scrollWidth, e.clientWidth] } }); }
          else if (!allowed(e, 'cut')) out.push({ kind: 'cut', path: path(e), text, rects: { box: rectOf(box), scroll: [e.scrollWidth, e.clientWidth] } });
        }
        if (clipY && higher && !allowed(e, 'cut')) out.push({ kind: 'cut', path: path(e), text, rects: { box: rectOf(box), scrollH: [e.scrollHeight, e.clientHeight] } });
      }
    }
    // ---- CUT: the text (or control) leaves a clipping ancestor or the viewport
    const edge = [];
    for (const h of hardRects) {
      if (h.n === e || h.n === document.body || h.n === document.documentElement) continue;   // the element's own clip is the scrollWidth test above; the window is the viewport test
      // an element that clips its own text (the ellipsis of a long path) ends at its box: the part behind its own clip is the scrollWidth test above, not a cut by a parent
      const own = hardRects.find(o => o.n === e);
      const r = own ? (inter(rect, { l: own.x ? own.r.l : -1e9, r: own.x ? own.r.r : 1e9, t: own.y ? own.r.t : -1e9, b: own.y ? own.r.b : 1e9 }) || rect) : rect, k = h.r;
      if ((h.x && (r.l < k.l - 1 || r.r > k.r + 1)) || (h.y && (r.t < k.t - 1 || r.b > k.b + 1))) {
        const ell = cs(h.n).textOverflow === 'ellipsis';
        if (!ell || !tipOf(e).includes(text.slice(0, 40))) edge.push({ clip: path(h.n), rect: r, box: k });
      }
    }
    if (edge.length && !allowed(e, 'cut')) out.push({ kind: 'cut', path: path(e), text, rects: { clippedBy: edge[0].clip, text: edge[0].rect, clip: edge[0].box } });
    // the part of the text that its own clip shows (an ellipsis with its title is no cut, handled above); a text with no clip of its own is whole
    const ownClip = hardRects.find(o => o.n === e), seeRect = ownClip ? (inter(rect, { l: ownClip.x ? ownClip.r.l : -1e9, r: ownClip.x ? ownClip.r.r : 1e9, t: ownClip.y ? ownClip.r.t : -1e9, b: ownClip.y ? ownClip.r.b : 1e9 }) || null) : rect;
    if (seeRect && !ck.scroll.some(s => s !== e) && (seeRect.l < -1 || seeRect.t < -1 || seeRect.r > vw + 1 || seeRect.b > vh + 1) && !edge.length && !allowed(e, 'cut'))
      out.push({ kind: 'cut', path: path(e), text, rects: { text: rect, viewport: [vw, vh] } });
  }

  // ---- OVERLAP
  const seen = new Set();
  for (let i = 0; i < items.length; i++) {
    const a = items[i];
    for (let j = i + 1; j < items.length; j++) {
      const b = items[j];
      if (related(a.e, b.e)) continue;
      const x = inter(a.rect, b.rect);
      if (!x || x.r - x.l <= 1 || x.b - x.t <= 1) continue;
      // one layer: the top element at the middle of the shared part is one of the two (or a relative); else a popover is on top
      const top = document.elementFromPoint((x.l + x.r) / 2, (x.t + x.b) / 2);
      if (!top || !(related(top, a.e) || related(top, b.e))) continue;
      if (allowed(a.e, 'overlap') || allowed(b.e, 'overlap')) continue;
      const k = path(a.e) + '|' + path(b.e) + '|' + a.text + '|' + b.text;
      if (seen.has(k)) continue; seen.add(k);
      out.push({ kind: 'overlap', path: path(a.e) + '  X  ' + path(b.e), text: a.text.slice(0, 40) + '  X  ' + b.text.slice(0, 40), rects: { a: a.rect, b: b.rect, shared: x } });
    }
  }
  // ---- WRAP: a row that must stay on one line has no child on a second line
  for (const sel of (opts.oneLine || [])) {
    for (const row of root.querySelectorAll(sel)) {
      if (row.getClientRects().length === 0 || hiddenByStyle(row) || !hit(row, rectOf(row.getBoundingClientRect()))) continue;
      const kids = [...row.children].filter(k => { const c = cs(k); const r = k.getBoundingClientRect();
        return c.display !== 'none' && c.position !== 'absolute' && c.position !== 'fixed' && r.width > 1 && r.height > 1 && c.visibility !== 'hidden'; });
      if (kids.length < 2) continue;
      const tops = kids.map(k => k.getBoundingClientRect()), minH = Math.min(...tops.map(r => r.height));
      const first = tops[0].top;
      const low = kids.filter((k, i) => tops[i].top > first + Math.max(2, minH / 2) && tops[i].top >= tops[0].bottom - 1);
      if (low.length && !allowed(row, 'wrap')) out.push({ kind: 'wrap', path: path(row), text: norm(low[0].textContent).slice(0, 40) || low[0].tagName.toLowerCase(), rects: { row: rectOf(row.getBoundingClientRect()), wrapped: low.map(k => path(k)).slice(0, 3) } });
    }
  }

  // ---- CANVAS text (recorded by CANVAS_HOOK_JS)
  const canvasInfo = { canvases: 0, texts: 0 };
  if (window.__DSCV) {
    for (const [cv, r] of window.__DSCV) {
      if (!cv.isConnected || !root.contains(cv) || cv.getClientRects().length === 0 || hiddenByStyle(cv) || !r.texts.length || cv.width < 2) continue;
      const cr = cv.getBoundingClientRect(), sx = cr.width / cv.width, sy = cr.height / cv.height;
      const cl = q => ({ l: cr.left + q.l * sx, t: cr.top + q.t * sy, r: cr.left + q.r * sx, b: cr.top + q.b * sy });
      let clip = { l: 0, t: 0, r: vw, b: vh };   // what a scroller or a clipping parent of the canvas shows
      for (let n = cv.parentElement; n && n !== document.body && clip; n = n.parentElement) {
        const c = cs(n);
        if (c.overflowX !== 'visible' || c.overflowY !== 'visible') clip = inter(clip, clientBox(n));
      }
      if (!clip) continue;
      const texts = [];
      for (const t of r.texts) {
        const T = cl(t), mid = [(Math.max(T.l, cr.left) + Math.min(T.r, cr.right)) / 2, (Math.max(T.t, cr.top) + Math.min(T.b, cr.bottom)) / 2];
        if (T.r <= cr.left || T.l >= cr.right || T.b <= cr.top || T.t >= cr.bottom) continue;   // wholly outside: not shown
        if (mid[0] < 0 || mid[1] < 0 || mid[0] >= vw || mid[1] >= vh) continue;
        const top = document.elementFromPoint(mid[0], mid[1]);
        if (!top || !(related(top, cv) || items.some(it => related(top, it.e)))) continue;   // covered by a layer on top (not a text of the page: that is the overlap check), or scrolled out of its scroller
        const V = inter(T, clip);
        if (!V) continue;   // scrolled out or clipped away
        texts.push({ ...t, T: V, TT: T, str: t.text });
      }
      if (!texts.length) continue;
      canvasInfo.canvases++; canvasInfo.texts += texts.length;
      const cp = path(cv);
      for (let i = 0; i < texts.length; i++) {
        const a = texts[i], T = a.T, TT = a.TT, rect = { l: +T.l.toFixed(1), t: +T.t.toFixed(1), r: +T.r.toFixed(1), b: +T.b.toFixed(1) };
        if (!allowed(cv, 'canvas-cut') && (TT.l < cr.left - 0.5 || TT.r > cr.right + 0.5 || TT.t < cr.top - 0.5 || TT.b > cr.bottom + 0.5))
          out.push({ kind: 'canvas-cut', path: cp, text: a.str, rects: { text: rect, canvas: rectOf(cr) } });
        for (let j = i + 1; j < texts.length; j++) {
          const b = texts[j], x = inter(T, b.T);
          if (x && x.r - x.l > 1 && x.b - x.t > 1 && !allowed(cv, 'canvas-overlap'))
            out.push({ kind: 'canvas-overlap', path: cp, text: a.str + '  X  ' + b.str, rects: { a: rect, b: { l: +b.T.l.toFixed(1), t: +b.T.t.toFixed(1), r: +b.T.r.toFixed(1), b: +b.T.b.toFixed(1) } } });
        }
        for (const it of items) {
          if (it.e.contains(cv) || cv.contains(it.e)) continue;
          const x = inter(T, it.rect);
          if (!x || x.r - x.l <= 1 || x.b - x.t <= 1) continue;
          const tp = document.elementFromPoint((x.l + x.r) / 2, (x.t + x.b) / 2);
          if (!tp || !(related(tp, cv) || related(tp, it.e)) || allowed(cv, 'canvas-overlap') || allowed(it.e, 'canvas-overlap')) continue;
          out.push({ kind: 'canvas-overlap', path: cp + '  X  ' + path(it.e), text: a.str + '  X  ' + it.text.slice(0, 40), rects: { text: rect, dom: it.rect } });
        }
        // a drawn line through the text (the lines are in canvas pixels), unless a later plate under the text covers it
        const tl = { l: a.l, t: a.t, r: a.r, b: a.b };
        for (const ln of r.lines) {
          if (ln.w < 0.5) continue;
          const g = ln.w / 2 - 0.5, shrink = { l: tl.l - g, t: tl.t - g, r: tl.r + g, b: tl.b + g };   // the ink box, met by the stroke's own width
          if (ln.rect) { const x = inter(shrink, ln); if (!x || x.r - x.l <= 0.5 || x.b - x.t <= 0.5) continue; }   // a thin filled rect (a stalk, a bar, a tick)
          else if (!segHits(ln, shrink)) continue;
          const covered = r.plates.some(p => p.seq > ln.seq && p.seq < a.seq && p.l <= tl.l && p.r >= tl.r && p.t <= tl.t && p.b >= tl.b);
          if (covered || allowed(cv, 'canvas-line')) continue;
          out.push({ kind: 'canvas-line', path: cp, text: a.str, rects: { text: rect, line: (ln.rect ? [ln.l, ln.t, ln.r, ln.b] : [ln.x0, ln.y0, ln.x1, ln.y1]).map(v => +(v).toFixed(1)), width: ln.w } });
          break;
        }
      }
    }
  }
  function segHits(s, R) {   // a segment (or thin rect) meets the rect R: Liang-Barsky
    let t0 = 0, t1 = 1; const dx = s.x1 - s.x0, dy = s.y1 - s.y0;
    for (const [p, q] of [[-dx, s.x0 - R.l], [dx, R.r - s.x0], [-dy, s.y0 - R.t], [dy, R.b - s.y0]]) {
      if (p === 0) { if (q < 0) return false; }
      else { const u = q / p; if (p < 0) { if (u > t1) return false; if (u > t0) t0 = u; } else { if (u < t0) return false; if (u < t1) t1 = u; } }
    }
    return true;
  }
  const seenCut = new Set();
  const findings = out.filter(f => { const k = f.kind + f.path + f.text; if (seenCut.has(k)) return false; seenCut.add(k); return true; });
  return { checked, findings, viewport: [vw, vh], canvas: canvasInfo };
}
"""


def audit(page, root=None, allow=None, one_line=None):
    """Run the audit in the page: {checked, findings, viewport}. `root`: a selector to audit one subtree (the dialog).
    `allow`: [{sel, kinds, reason}], default the module's ALLOW."""
    entries = [{"sel": s, "kinds": k, "reason": r} for s, k, r in (ALLOW if allow is None else allow)]
    if one_line is None:
        one_line = ONE_LINE
        if page.evaluate("() => document.body.classList.contains('host') && innerWidth <= 700"):   # #943: there the status bar wraps, it cuts no text
            one_line = [r for r in one_line if r[0] != "#statusbar"]
    return page.evaluate(AUDIT_JS, {"root": root, "allow": entries, "oneLine": [s for s, _ in one_line]})


REACH_JS = r"""
(roots) => {
  const out = [], W = document.documentElement.clientWidth, H = document.documentElement.clientHeight;
  const shown = e => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden' && !e.closest('[hidden]');
  const name = e => e.id ? '#' + e.id : (e.parentElement && e.parentElement.id ? '#' + e.parentElement.id + ' ' : '') + '.' + [...e.classList].join('.');
  const rows = document.getElementById('lanesScroll').getBoundingClientRect();
  for (const root of roots.flatMap(s => [...document.querySelectorAll(s)])) {
    for (const e of [root, ...root.querySelectorAll('*')]) {
      if (!shown(e) || e.closest('svg')) continue;
      const r = e.getBoundingClientRect(), c = getComputedStyle(e);
      if (r.width <= 1.5 && r.height <= 1.5) continue;   // a text for a screen reader only
      if (e.closest('#lanesScroll') && (r.top >= rows.bottom || r.bottom <= rows.top)) continue;   // a row that the lanes scroll to
      const text = [...e.childNodes].filter(n => n.nodeType === 3).map(n => n.nodeValue.trim()).join(' ').trim();
      if (text && c.overflowX !== 'visible' && parseFloat(c.fontSize) > 0 && e.scrollWidth > e.clientWidth + 1)
        out.push({ kind: 'cut', path: name(e), text, rects: [e.scrollWidth, e.clientWidth] });
      if (!e.matches('button, input, select, a[href], [role="button"]')) continue;
      const x0 = r.left, x1 = r.right, y0 = r.top, y1 = r.bottom;
      if (e.closest('#lanesScroll') && (y0 < rows.top - 1 || y1 > rows.bottom + 1)) continue;   // half scrolled out: the scroll shows it
      const pts = [[.5, .5], [.2, .5], [.8, .5], [.5, .25], [.5, .75]].map(([fx, fy]) => [x0 + (x1 - x0) * fx, y0 + (y1 - y0) * fy]);
      const bad = pts.filter(([x, y]) => {
        if (x < 0 || y < 0 || x >= W || y >= H) return true;
        const t = document.elementFromPoint(x, y); return !(t && (t === e || e.contains(t) || t.contains(e)));
      });
      if (x0 < -1 || x1 > W + 1 || bad.length) out.push({ kind: 'covered', path: name(e), text: text || e.title.slice(0, 40), rects: [Math.round(x0), Math.round(y0), Math.round(x1), Math.round(y1)] });
    }
  }
  if (document.documentElement.scrollWidth > W) out.push({ kind: 'hscroll', path: 'page', text: '', rects: [document.documentElement.scrollWidth, W] });
  return out;
}
"""


def reach(page, roots):
    """What audit() does not see in a small window: audit() skips an element that is clipped away or covered, and it accepts an
    ellipsis with a tooltip. Under `roots`: no text is shortened (a tooltip is no excuse), every control is inside the window and
    not covered at five points, and the page does not scroll sideways."""
    return page.evaluate(REACH_JS, list(roots))


def arm(page):
    """Install the canvas hook and repaint every canvas (a resize of one pixel and back), so the canvas texts of the state are recorded."""
    page.evaluate(CANVAS_HOOK_JS)
    vp = page.viewport_size
    page.set_viewport_size({"width": vp["width"] + 1, "height": vp["height"]})
    page.wait_for_timeout(120)
    page.set_viewport_size(vp)
    page.wait_for_timeout(200)
    page.wait_for_function("() => !FR.raf && FR.flags === 0")


def hook(page):
    """Install the canvas hook without a repaint: a canvas text drawn from now on is recorded (a test that calls a draw function itself)."""
    page.evaluate(CANVAS_HOOK_JS)


def describe(res):
    """One readable line per finding, for the assert message."""
    lines = [f"{res['checked']} items at {res['viewport'][0]}x{res['viewport'][1]}, {len(res['findings'])} findings"]
    for f in res["findings"]:
        lines.append(f"  {f['kind']:8} {f['path']} | {f['text']!r} | {f['rects']}")
    return "\n".join(lines)
