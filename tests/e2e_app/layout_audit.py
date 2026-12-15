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

"Visible" means: it has a box, it is not hidden or transparent, and the browser's hit test finds it (or a part of it) at
one of five points of its rect. So a page behind an open dialog is not audited, and a canvas drawing is not text.

Each finding is {kind, path, text, rects}. ALLOW is the short list of intended overlaps and cuts: a selector and the
reason. A new entry needs a reason that says why the overlap is designed; a real finding is fixed in static/."""

ALLOW = [
    # (selector, kinds, reason)
    # The list is empty on purpose. Each entry is shown to work by test_layout_no_cut.py.
]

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
      } else if (e.tagName !== 'SELECT') {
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
      const r = rect, k = h.r;
      if ((h.x && (r.l < k.l - 1 || r.r > k.r + 1)) || (h.y && (r.t < k.t - 1 || r.b > k.b + 1))) {
        const ell = cs(h.n).textOverflow === 'ellipsis';
        if (!ell || !tipOf(e).includes(text.slice(0, 40))) edge.push({ clip: path(h.n), rect: r, box: k });
      }
    }
    if (edge.length && !allowed(e, 'cut')) out.push({ kind: 'cut', path: path(e), text, rects: { clippedBy: edge[0].clip, text: edge[0].rect, clip: edge[0].box } });
    if (!ck.scroll.some(s => s !== e) && (rect.l < -1 || rect.t < -1 || rect.r > vw + 1 || rect.b > vh + 1) && !edge.length && !allowed(e, 'cut'))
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
  const seenCut = new Set();
  const findings = out.filter(f => { const k = f.kind + f.path + f.text; if (seenCut.has(k)) return false; seenCut.add(k); return true; });
  return { checked, findings, viewport: [vw, vh] };
}
"""


def audit(page, root=None, allow=None):
    """Run the audit in the page: {checked, findings, viewport}. `root`: a selector to audit one subtree (the dialog).
    `allow`: [{sel, kinds, reason}], default the module's ALLOW."""
    entries = [{"sel": s, "kinds": k, "reason": r} for s, k, r in (ALLOW if allow is None else allow)]
    return page.evaluate(AUDIT_JS, {"root": root, "allow": entries})


def describe(res):
    """One readable line per finding, for the assert message."""
    lines = [f"{res['checked']} items at {res['viewport'][0]}x{res['viewport'][1]}, {len(res['findings'])} findings"]
    for f in res["findings"]:
        lines.append(f"  {f['kind']:8} {f['path']} | {f['text']!r} | {f['rects']}")
    return "\n".join(lines)
