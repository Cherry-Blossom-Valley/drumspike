/* Drum Spike v2 — wave lanes (refactor plan step 5.2, R9 A2)
   The page side of the WebGL2 lanes (GLQ, the glue to static/lanes-gl.js), drawWave (the Canvas 2D
   path), drawSpike, the hit search (hitsIn, hitDrag), drawEventLines and the samples cache (SF).
   Moved verbatim from app.js. Plain script (no build step), loaded after markers.js and before
   app.js. The names stay top-level bindings (page globals). APP_V stays in app.js: it reads the
   ?v= of app.js's own script tag at load, and that tag is not in the DOM while this file runs. */
"use strict";

/* #717: the canvas colours that have a token in :root of style.css, read once at load (a draw never reads a
   computed style, P3-14d). --well is read again when the token changes on the page (the observer runs outside a frame). */
const WV_CSS = getComputedStyle(document.documentElement), wvTok = (n, d) => WV_CSS.getPropertyValue(n).trim() || d;
const WV_DIM = wvTok("--dim", "#7d8593"), WV_LINE = wvTok("--line", "#2c313c"), WV_TEXT = wvTok("--text", "#cdd3de");
let WV_WELL = wvTok("--well", "#11141a");
new MutationObserver(() => { WV_WELL = ""; }).observe(document.documentElement, { attributes: true, attributeFilter: ["style", "class"] });

function pickLevel(p, spp) {
  /* finest pyramid level whose bucket is not coarser than one pixel */
  const levels = Object.keys(p.levels).map(Number).sort((a,b)=>a-b);
  let best = null;
  for (const L of levels) if (L <= spp) best = L;
  return best;
}

/* ---------------- WebGL2 lanes (P3-6a, static/lanes-gl.js) ----------------
   One WebGL2 canvas (#lanesGL) lies under #lanesScroll and draws every visible wave lane at its place, one
   draw call per lane. The wave canvases above it are transparent: drawWave queues a lane (glPush),
   redrawAll draws the queue in one pass (glFlush), and the 2D side keeps the event lines. A scroll, a
   layout change (rows moved, resized, muted) repaints the GL canvas only (glRepaint). No WebGL2, a lost
   context or window.__DS_NO_GL__ / ?gl=0 leave the Canvas 2D path in drawWave. */
/* P4-26: the filled waveform (Pro Tools look): from a visible span of WAVE_FILL_S the peaks are drawn as one solid min/max
   shape in the track colour (the same peaks, no extra pass: the RMS body is not drawn); below it the look stays as it was
   (the sample window as bars or a line, the translucent envelope with the RMS body where no window is here yet). */
let WAVE_FILL_S = 0.5;
function waveFill(dur) { return dur >= WAVE_FILL_S; }
/* P4-26: GLQ.pend counts the sample window fetches on their way per lane, GLQ.exact says a lane showed its sample window in the
   last draw. A lane that showed the exact wave and waits for the window of a new view keeps the frame on screen
   (the draw is skipped) instead of showing the coarse envelope (bins of 256 samples, visible as blocks) for the frames
   between the jump and the window: with Tab held, every jump out of the cached window flashed those blocks.
   GLQ.noHold = true restores the old behaviour (the planted-fault test). */
const GLQ = { pend: {}, exact: {}, held: 0, noHold: false, noGen: false, eng: null, tried: false, off: false, all: false, q: [], warmed: new WeakSet(), box: "", fetched: {}, loadedSeq: 0, dims: false };
/* P4-1b fix round: does the placeholder (#lanesGL) take the size of the worker's frames (Chromium does)? Then spLeftCheck can
   see when it shows a full frame again. Seen once is enough; an engine that keeps the placeholder's own size never sets it. */
function glDims() {
  const e = GLQ.eng;
  if (!GLQ.dims && e && e.size_ && e.size_[0] > 1 && e.size_[0] !== 300 && e.canvas.width === e.size_[0] && e.canvas.height === e.size_[1]) GLQ.dims = true;
}
/* P3-6b: in the app the engine runs in a worker (tiles-worker.js) and the page holds no peak arrays (only the
   coarsest level for the overview) and no sample windows: tiles and windows move to the engine as bytes.
   Without a worker with WebGL2 the same engine runs in the page (LanesGL.create), still with raw tiles. The server
   keeps the arrays and the PCM of the page. */
function glMount(eng) {   // P3-14d: a scroll or a layout change repaints through the frame (GEO, invalidate(F.GL))
  const cv = eng.canvas, sc = $("#lanesScroll");
  if (GLQ.eng && GLQ.eng.canvas.parentNode) GLQ.eng.canvas.remove();
  cv.id = "lanesGL"; $("#editor").insertBefore(cv, sc);
  GLQ.eng = eng; GLQ.box = "";
}
function glEvict(key) { delete S.samplesCache[key]; invalidate(F.GL); }   // the engine dropped an old window: fetch it again when the lane needs it
function glEngine() {
  if (!GLQ.tried) {
    GLQ.tried = true;
    const no = window.__DS_NO_GL__ || /[?&]gl=0(&|$)/.test(location.search);
    const worker = !window.__DS_NO_WORKER__ && !/[?&]worker=0(&|$)/.test(location.search);
    const eng = no || !window.LanesGL ? null
      : (worker && LanesGL.remote({ url: "/tiles-worker.js?v=" + APP_V, onLost: why => glRemoteLost(why), onEvict: glEvict, onDrawn: () => { glDims(); if (SP.leaving) requestFrame(); } }))
        || LanesGL.create({ onLost: () => glDrop(), onEvict: glEvict });
    if (eng) glMount(eng);
  }
  return GLQ.off ? null : GLQ.eng;
}
function glRemoteLost(why) {   // the worker engine failed: before its first answer, try the engine in the page; later, Canvas 2D
  const eng = GLQ.eng;
  if (eng && eng.ready) { glDrop(); return; }
  const local = window.LanesGL && LanesGL.create({ onLost: () => glDrop(), onEvict: glEvict });
  if (!local) { glDrop(); return; }
  glMount(local);
  glFeed(local);
  invalidate(F.GL);
}
function glDrop() {   // context lost or a draw failed: back to Canvas 2D for good
  if (GLQ.eng) { GLQ.eng.canvas.remove(); GLQ.eng.close(); }
  GLQ.eng = null; GLQ.q = [];
  invalidate(F.VIEW);
}
/* the arrays of a track as the bytes of peaks_tile answers (u32 level, start, n, then f32 min, max, rms) */
function packTiles(p) {
  const raw = {};
  for (const [lv, L] of Object.entries(p.levels)) {
    const n = L.n, buf = new ArrayBuffer(12 + 12 * n), f = new Float32Array(buf, 12);
    new Uint32Array(buf, 0, 3).set([+lv, 0, n]);
    f.set(L.min, 0); f.set(L.max, n); f.set(L.rms || new Float32Array(n), 2 * n);
    raw[lv] = buf;
  }
  return raw;
}
/* the tiles of every track to the engine (again): after the engine in the page took over from a failed worker */
function glFeed(eng) {
  const sid = S.sid;
  for (const n of S.order) {
    if (!S.peaks[n] || !S.peaks[n].tiles || !B.peaksRaw) continue;
    B.peaksRaw(sid, n).then(raw => { if (S.sid === sid && GLQ.eng === eng) eng.addTiles(n, raw.raw); }).catch(() => null);
  }
}
/* P3-6b: the arrays of a track for the Canvas 2D path (a track in app mode keeps only the coarsest level) */
function ensureArrays(name) {
  const p = S.peaks[name];
  if (!p || !p.tiles) return Promise.resolve();
  if (!p.loading) {
    const sid = S.sid;
    p.loading = B.peaks(sid, name).then(full => { if (S.sid === sid && S.peaks[name] === p) { S.peaks[name] = full; invalidate(F.VIEW); } }, () => { p.loading = null; });
  }
  return p.loading;
}
async function setLanesGL(on) {   // test hook: switch the renderer
  GLQ.off = !on; GLQ.fetched = {};
  if (GLQ.eng) GLQ.eng.canvas.style.display = on ? "" : "none";
  if (!on) await Promise.all(S.order.map(ensureArrays));
  redrawAll();
  return !!glEngine();
}
function glPush(canvas, name) {
  if (!glEngine() || !(S.peaks[name] || HT.clips(name)) || !S.tracks[name]) return false;   // #555: a DAW track draws the peaks of its clips' sources
  GLQ.q.push({ canvas, name });
  return true;
}
function glLane(canvas, name, view) {
  // P4-2 (P4-1b verifier minor 3): the span from spanOf (to the nanosecond, as viewDur), not t1 * sr - span0, which kept the
  // float noise of the view
  const p = S.peaks[name], d = spanOf(view), span0 = view.t0 * p.sr, spanS = d * p.sr, c = S.samplesCache[name];
  const have = spanS <= 262144 && c && c.start <= span0 && c.end >= span0 + spanS && !!c.data === !B.peaksRaw;   // the app keeps the window in the engine, not in the page
  const row = canvas.closest(".track");
  const [W, H] = laneSize(canvas), dpr = GEO.dpr;   // not canvas.width: a far lane holds a 1 x 1 canvas; P3-14d: no layout read
  return { key: name, W, H, dw: Math.floor(W * dpr), dh: Math.floor(H * dpr), x: 0, y: 0,
           fade: row && row.classList.contains("muted") ? 0.35 : 1,   // the .tlanes opacity of a muted track
           fill: waveFill(d),   // P4-26: the solid min/max shape from a visible span of WAVE_FILL_S
           color: trackColor(name), peaks: B.peaksRaw ? undefined : p, amp: S.peakAmp[name] || 1, gain: S.ampZoom, span0, spanS,
           samples: have ? (c.data ? { start: c.start, data: c.data } : { start: c.start, end: c.end }) : null, want: spanS <= 262144 && !have };
}
/* #555: the lane of ONE clip of a DAW track: the part of the clip that lies in the view, at its song position. The slice [a, b) of the source
   `c.src` is drawn from the tiles and samples of that source; the lane box is narrower than the row (x is the offset in the row, in CSS px).
   null when the clip is out of the view or its source has no peaks yet. */
function glClipLane(canvas, name, view, c) {
  const p = S.peaks[c.src];
  if (!p) return null;
  const v0 = Math.max(view.t0, c.s), v1 = Math.min(view.t1, c.s + HT.songLen(c));
  if (!(v1 > v0)) return null;
  const s0 = c.a + (v0 - c.s) / c.k, s1 = c.a + (v1 - c.s) / c.k;
  const span0 = s0 * p.sr, spanS = (s1 - s0) * p.sr, cache = S.samplesCache[c.src];
  const have = spanS <= 262144 && cache && cache.start <= span0 && cache.end >= span0 + spanS && !!cache.data === !B.peaksRaw;
  const row = canvas.closest(".track");
  const [W, H] = laneSize(canvas), dpr = GEO.dpr;
  const x0 = tToX(v0, W), wpx = (v1 - v0) / viewDur() * W;
  return { key: c.src, W: wpx, H, dw: Math.max(1, Math.floor(wpx * dpr)), dh: Math.floor(H * dpr), x: 0, y: 0, off: x0,
           fade: row && row.classList.contains("muted") ? 0.35 : 1, fill: waveFill(s1 - s0), color: trackColor(name), peaks: B.peaksRaw ? undefined : p,
           amp: S.peakAmp[c.src] || 1, gain: S.ampZoom, span0, spanS,
           samples: have ? (cache.data ? { start: cache.start, data: cache.data } : { start: cache.start, end: cache.end }) : null, want: spanS <= 262144 && !have };
}
/* draw the lanes of items [{canvas, name}] at their places; false when WebGL2 is not available */
function glDraw(items) {   // P3-14d: places from GEO; the GL canvas style is written only when its box changed
  const eng = glEngine();
  if (!eng) return null;
  const cv = eng.canvas, dpr = GEO.dpr, view = S.view, cw = GEO.scW, chh = GEO.scH, box = `${GEO.scL},${GEO.scT},${cw},${chh}`;
  if (GLQ.box !== box) {
    GLQ.box = box;
    cv.style.left = GEO.scL + "px"; cv.style.top = GEO.scT + "px"; cv.style.width = cw + "px"; cv.style.height = chh + "px";
  }
  eng.size(Math.max(1, Math.round(cw * dpr)), Math.max(1, Math.round(chh * dpr)));
  const lanes = [], x = GEO.waveX, W = GEO.laneW;
  for (const it of items) {
    const g = GEO.rows[it.name];
    if (!g) continue;   // not measured yet: the observer repaints when it is
    const y = g.wave - GEO.top, H = g.waveH || GEO.waveH;
    if (!GLQ.all && (y + H < 0 || y > chh || x + W < 0 || x > cw)) continue;   // scrolled out of view
    const clips = HT.clips(it.name);
    if (clips) {   // #555: one lane for each clip of the DAW track, at its song position
      for (const c of clips) {
        const l = glClipLane(it.canvas, it.name, view, c);
        if (!l) continue;
        l.x = Math.round((x + l.off) * dpr); l.y = Math.round(y * dpr);
        l.item = it; lanes.push(l);
      }
      continue;
    }
    const l = glLane(it.canvas, it.name, view);
    l.x = Math.round(x * dpr); l.y = Math.round(y * dpr);
    l.item = it; lanes.push(l);
  }
  eng.prune(S.order);
  if (B.peaksRaw) for (const it of items) { const p = S.peaks[it.name]; if (p && !p.tiles && !eng.hasTiles(it.name)) eng.addTiles(it.name, packTiles(p)); }   // arrays of the Canvas 2D period go back to the engine
  for (const l of lanes) {
    if (!l.want || GLQ.fetched[l.key] === view) continue;   // the sample window is not here yet
    GLQ.fetched[l.key] = view;
    GLQ.pend[l.key] = (GLQ.pend[l.key] || 0) + 1;
    ensureSamples(l.key, Math.max(0, Math.floor(l.span0)), Math.ceil(l.span0 + l.spanS)).catch(() => null).then(() => {
      GLQ.pend[l.key]--;
      if (S.view === view && glEngine()) invalidate(F.GL);   // the window is here: draw the exact wave
    });
  }
  if (!GLQ.noHold && lanes.some(l => l.want && GLQ.pend[l.key] > 0 && GLQ.exact[l.key])) { GLQ.held++; return lanes; }   // P4-26: keep the exact frame until the window is here
  if (!eng.draw(lanes)) return null;
  for (const l of lanes) GLQ.exact[l.key] = !!l.samples;
  if (GLQ.loadedSeq < 0 && lanes.length) GLQ.loadedSeq = eng.stats.posted;   // the first draw with lanes after a load: the self-test waits for its answer
  return lanes;
}
function glItems() {   // every lane that WebGL2 draws, from the DOM
  const out = [];
  for (const name of S.order) {
    const row = rowOf(name);
    if (row && (S.peaks[name] || HT.clips(name)) && S.tracks[name]) out.push({ canvas: row.querySelector(".wave"), name });   // #555: a DAW track draws the peaks of its clips' sources
  }
  return out;
}
function glRepaint() {   // the lanes moved or changed on screen, not the data
  if (!glEngine()) return;
  try { glDraw(glItems()); } catch (e) { glDrop(); }
}
function glFlush() {   // the end of drawAll: draw the queued lanes, then the 2D parts
  const items = GLQ.q; GLQ.q = [];
  if (!glEngine()) return;
  let lanes;
  try { lanes = glDraw(items); } catch (e) { lanes = null; }
  if (!lanes) { glDrop(); return; }   // the lanes fall back to Canvas 2D
  for (const it of items) {
    if (it.canvas.closest(".track")._live === false) continue;   // a lane without a canvas store has no event lines to draw
    const c2 = it.canvas.getContext("2d"), [W, H] = laneSize(it.canvas);
    c2.clearRect(0, 0, W, H);
    drawEventLines(it.canvas, it.name);
    const p = S.peaks[it.name];
    if (p && !B.peaksRaw && !GLQ.warmed.has(p)) { GLQ.warmed.add(p); GLQ.eng.warm([{ key: it.name, peaks: p }]); }
  }
}
/* The pixels of a lane as the user sees it (the GL lane under the 2D canvas); tests and the self-test read this,
   because the browser clears a WebGL canvas after it showed it. Returns a promise of ImageData. */
async function laneImage(name) {
  const c = document.querySelector(`.track[data-name="${name}"] canvas.wave`), tmp = document.createElement("canvas");
  const dpr0 = window.devicePixelRatio || 1;
  tmp.width = Math.floor(c.clientWidth * dpr0); tmp.height = Math.floor(c.clientHeight * dpr0);
  const t = tmp.getContext("2d"), eng = glEngine();
  if (eng && S.peaks[name]) {
    const l = glLane(c, name, S.view), sc = $("#lanesScroll"), dpr = window.devicePixelRatio || 1;
    eng.size(Math.max(1, Math.round(sc.clientWidth * dpr)), Math.max(1, Math.round(sc.clientHeight * dpr)));
    const im = await eng.readLane(l);
    if (im) t.putImageData(new ImageData(im.data, im.width, im.height), 0, 0);
    GLQ.box = ""; glRepaint();   // the read drew the lane at the corner: put the canvas back
  }
  if (c.width > 1) t.drawImage(c, 0, 0);
  const out = t.getImageData(0, 0, tmp.width, tmp.height);
  tmp.width = 0; tmp.height = 0;
  return out;
}

function drawClipEnvelopes(ctx, W, H, name) {   // #555: the Canvas 2D waveform of a DAW track: from the arrays of the peaks (the tiles are loaded first), no sample-exact window
  const clips = HT.clips(name) || [], mid = H / 2;
  for (const c of clips) {
    const p = S.peaks[c.src];
    if (!p) continue;
    if (p.tiles) { ensureArrays(c.src); continue; }   // the arrays arrive and redraw the view
    const x0 = Math.max(0, Math.floor(tToX(c.s, W))), x1 = Math.min(W, Math.ceil(tToX(c.s + HT.songLen(c), W)));
    const level = pickLevel(p, (viewDur() / W) / c.k * p.sr) || 256, L = p.levels[level];
    if (!L) continue;
    const scale = (H * 0.45) / (S.peakAmp[c.src] || 1) * S.ampZoom;
    ctx.fillStyle = trackColor(name);
    for (let px = x0; px < x1; px++) {
      const ta = Math.max(c.a, c.a + (xToT(px, W) - c.s) / c.k), tb = Math.min(c.b, c.a + (xToT(px + 1, W) - c.s) / c.k);
      const b0 = Math.max(0, Math.floor(ta * p.sr / level)), b1 = Math.min(L.n, Math.max(b0 + 1, Math.ceil(tb * p.sr / level)));
      let mn = 1, mx = -1;
      for (let b = b0; b < b1; b++) { mn = Math.min(mn, L.min[b]); mx = Math.max(mx, L.max[b]); }
      if (mx < mn) continue;
      ctx.fillRect(px, mid - mx * scale, 1, Math.max(1, (mx - mn) * scale));
    }
  }
}
function drawWave(canvas, name) {
  if (glPush(canvas, name)) return;   // P3-6a: WebGL2 draws this lane
  if (HT.on()) {   // #555: the Canvas 2D path of a DAW track (WebGL2 lost or not there): the min/max envelope of each clip at its song position, then the hits
    const c0 = canvas.getContext("2d"), [W0, H0] = laneSize(canvas);
    c0.clearRect(0, 0, W0, H0); c0.fillStyle = "#101318"; c0.fillRect(0, 0, W0, H0);
    drawClipEnvelopes(c0, W0, H0, name);
    drawEventLines(canvas, name);
    return;
  }
  const ctx = canvas.getContext("2d"), [W, H] = laneSize(canvas);
  const t = S.tracks[name], p = S.peaks[name];
  const gen = canvas._gen = (canvas._gen || 0) + 1;   // P4-26: a draw that waits for its samples is dropped when a newer draw of this lane came meanwhile
  ctx.clearRect(0,0,W,H);
  ctx.fillStyle = "#101318"; ctx.fillRect(0,0,W,H);
  if (!p) { ctx.fillStyle = WV_DIM; ctx.fillText(S.peakErr[name] ? `cannot draw this track: ${S.peakErr[name]}` : "no peaks — re-analyze", 10, 20); return; }
  if (p.tiles) { ensureArrays(name); return; }   // P3-6b: the page holds the tiles in the engine only; the 2D path loads the arrays
  const sr = p.sr, span0 = S.view.t0*sr, spanS = viewDur()*sr, span1 = span0+spanS;   // P4-1b fix: the span of viewDur
  const mid = H/2, color = trackColor(name);
  const amp = S.peakAmp[name] || 1;
  const scale = (H*0.45) / amp * S.ampZoom;   // auto-gain: track peak → 90% of half-height; P3-20a: times the amplitude zoom (the canvas clips)
  const fill = waveFill(viewDur());   // the tile path below; the sample window path (up to 262144 samples) draws the exact wave, which the GL lane shows as solid columns too
  if (spanS <= 262144) {
    ensureSamples(name, Math.max(0,Math.floor(span0)), Math.ceil(span1)).catch(() => null).then(() => {
      if (!GLQ.noGen && canvas._gen !== gen) return;   // P4-26: stale: a newer draw has cleared and drawn this lane
      const cache = S.samplesCache[name];
      if (!cache || !cache.data || cache.start > span0 || cache.end < span1) return;   // P3-14d: the GL engine took the window over meanwhile
      const i0 = Math.max(cache.start, Math.floor(span0)), i1 = Math.min(cache.end, Math.ceil(span1));
      const pxPer = W/spanS;
      if (pxPer > 3) {
        ctx.fillStyle = color;
        for (let i=i0; i<i1; i++) {
          const x = tToX(i/sr, W), y = mid - cache.data[i-cache.start]*scale;
          ctx.beginPath(); ctx.arc(x,y,1.4,0,7); ctx.fill();
        }
      }
      ctx.strokeStyle = color; ctx.lineWidth = 1; ctx.beginPath();
      for (let i=i0; i<i1; i++) {
        const x = tToX(i/sr, W), y = mid - cache.data[i-cache.start]*scale;
        i===i0 ? ctx.moveTo(x,y) : ctx.lineTo(x,y);
      }
      ctx.stroke();
      ctx.strokeStyle = "rgba(255,255,255,0.15)";
      ctx.beginPath(); ctx.moveTo(0,mid); ctx.lineTo(W,mid); ctx.stroke();
      drawEventLines(canvas, name);
    });
    return;
  }
  const level = pickLevel(p, spanS/W) || 256;
  const L = p.levels[level];
  const hasRms = Array.isArray(L.rms);
  // pass 1: peak envelope (min/max), translucent
  ctx.fillStyle = fill ? color : color + "55";   // P4-26: from WAVE_FILL_S solid, no RMS body
  for (let px=0; px<W; px++) {
    const s0 = span0 + px/W*spanS, s1 = span0 + (px+1)/W*spanS;
    let b0 = Math.max(0, Math.floor(s0/level)), b1 = Math.min(L.n, Math.ceil(s1/level));
    if (b1 <= b0) { b0 = Math.min(L.n-1, b0); b1 = b0+1; }
    let mn = 1, mx = -1;
    for (let b=b0; b<b1; b++) { mn = Math.min(mn, L.min[b]); mx = Math.max(mx, L.max[b]); }
    const y0 = mid - mx*scale, y1 = mid - mn*scale;
    ctx.fillRect(px, y0, 1, Math.max(1, y1-y0));
  }
  // pass 2: RMS body — the solid "flesh" of the waveform (Pro Tools / Logic look)
  if (hasRms && !fill) {
    ctx.fillStyle = color;
    for (let px=0; px<W; px++) {
      const s0 = span0 + px/W*spanS, s1 = span0 + (px+1)/W*spanS;
      let b0 = Math.max(0, Math.floor(s0/level)), b1 = Math.min(L.n, Math.ceil(s1/level));
      if (b1 <= b0) { b0 = Math.min(L.n-1, b0); b1 = b0+1; }
      let rms = 0;
      for (let b=b0; b<b1; b++) rms = Math.max(rms, L.rms[b]);
      const hh = rms*scale;
      if (hh > 0.3) ctx.fillRect(px, mid-hh, 1, hh*2);
    }
  }
  ctx.strokeStyle = "rgba(255,255,255,0.12)"; ctx.beginPath(); ctx.moveTo(0,mid); ctx.lineTo(W,mid); ctx.stroke();
  drawEventLines(canvas, name);
}

function drawSpike(canvas, name) {
  const ctx = canvas.getContext("2d"), [W, H] = laneSize(canvas);
  ctx.clearRect(0,0,W,H);
  ctx.fillStyle = trackColor(name) + "0d"; ctx.fillRect(0,0,W,H);
  ctx.strokeStyle = WV_LINE; ctx.beginPath(); ctx.moveTo(0,H-0.5); ctx.lineTo(W,H-0.5); ctx.stroke();
  drawEventLines(canvas, name);
}

/* P3-14d (W6): the hits of a track are sorted by time, except the one a drag moves (hitDrag) until the drag ends. The
   hits in [t0, t1] are found by a binary search: the dragged hit counts as its left neighbour's time in the search,
   so the rest stays sorted, and it is tested on its own. Returns the indices in order. */
let hitDrag = null;   // {track, index} while a hit of that track is dragged
function hitsIn(evs, t0, t1, skip) {
  const key = i => i === skip ? (i > 0 ? evs[i-1].t : -Infinity) : evs[i].t;
  let lo = 0, hi = evs.length;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (key(mid) < t0) lo = mid + 1; else hi = mid; }
  const out = [];
  for (let i = lo; i < evs.length && key(i) <= t1; i++) if (i !== skip) out.push(i);
  if (skip >= 0 && skip < evs.length && evs[skip].t >= t0 && evs[skip].t <= t1) {
    let k = 0; while (k < out.length && out[k] < skip) k++;
    out.splice(k, 0, skip);
  }
  return out;
}
function dragSkip(name) { return hitDrag && hitDrag.track === name ? hitDrag.index : -1; }
/* #716: the drag of a selected set shows its hits shifted by dt (page time); the stored hits and their order stay as they are until release.
   {dt, ids: Map source -> Set of hit ids}. The hit search widens by |dt|, so a hit that moves into the view is found. */
let setDrag = null;
const sdOff = (src, id) => setDrag && setDrag.ids.has(src) && setDrag.ids.get(src).has(id) ? setDrag.dt : 0;
/* Event lines drawn through BOTH lanes: handle in spike lane, continuation in wave lane. */
let DOUBT_COLOR = null;   // #697: read from --warn at the first draw (app.js defines CSS_TOKEN after this file)
/* #723: the frame of each clip of a DAW row: a thin border at the start and the end (song time, through HT.toSong) in both lanes,
   and in the wave lane a small name tag at the top left of the clip. The tag is a DOM span over the lane (like the velocity
   label), not canvas text: the browser cuts a long name with an ellipsis and shows the full name as its title. The payload
   carries the region name of a DAW clip when the host gave one (#725, plugins/ara/src/rows.rs): with names absent only the borders draw. The tag hides while the clip
   is narrower than the tag needs, so it never covers a hit flag or the selected hit (those live in the spike lane). */
let CLIP_LINE = null;   // the token, read at the first draw
function clipTagLayer(row) {
  let lay = row.querySelector(".clipTags");
  if (!lay) { lay = document.createElement("div"); lay.className = "clipTags"; row.querySelector(".tlanes").appendChild(lay); }
  return lay;
}
function drawClipFrame(canvas, name, clips) {
  const row = canvas.closest(".track");
  if (!clips) {   // the mode is off (or the row is no DAW track): no layer
    const lay = row && row.querySelector(".clipTags");
    if (lay) lay.remove();
    return;
  }
  if (!CLIP_LINE) CLIP_LINE = wvTok("--host", "#36c5a0");
  const ctx = canvas.getContext("2d"), [W, H] = laneSize(canvas);
  ctx.save();
  ctx.strokeStyle = CLIP_LINE; ctx.globalAlpha = 0.55; ctx.lineWidth = 1;
  ctx.beginPath();
  for (const c of clips) {
    const x0 = Math.round(tToX(c.s, W)) + 0.5, x1 = Math.round(tToX(c.s + HT.songLen(c), W)) + 0.5;
    if (x1 < 0 || x0 > W) continue;
    ctx.moveTo(x0, 0); ctx.lineTo(x0, H);
    ctx.moveTo(x1, 0); ctx.lineTo(x1, H);
  }
  ctx.stroke();
  ctx.restore();
  if (!canvas.classList.contains("wave") || !row) return;
  const lay = clipTagLayer(row);
  const top = (row.querySelector("canvas.spike") || {}).offsetHeight || 0;
  const keep = new Set();
  clips.forEach((c, i) => {
    if (!c.name) return;
    const x0 = tToX(c.s, W), w = Math.max(0, tToX(c.s + HT.songLen(c), W) - x0);
    const maxW = Math.floor(w) - 8;
    if (maxW < 12) return;   // the clip is narrower than the tag would be: the tag hides
    keep.add(String(i));
    let el = lay.querySelector(`.clipTag[data-clip="${i}"]`);
    if (!el) { el = document.createElement("span"); el.className = "clipTag"; el.dataset.clip = String(i); lay.appendChild(el); }
    const text = c.name;
    if (el.textContent !== text) { el.textContent = text; el.title = text; }   // the full name stays the title when the ellipsis cuts it
    el.style.left = `${Math.round(x0) + 4}px`;
    el.style.top = `${top + 2}px`;
    el.style.maxWidth = `${maxW}px`;
    el.style.display = "";
  });
  for (const el of [...lay.querySelectorAll(".clipTag")]) if (!keep.has(el.dataset.clip)) el.remove();
}
function drawEventLines(canvas, name) {
  const ctx = canvas.getContext("2d"), [W, H] = laneSize(canvas);
  const isSpike = canvas.classList.contains("spike");
  drawGridLines(ctx, W, H);   // P4-8: the bar and beat lines lie under the hit lines
  lnDrawBand(ctx, W, H, name);   // P4-6a: the range selection
  const color = trackColor(name), events = S.events[name] || [];
  const clips = HT.clips(name);   // #555: in a DAW the row is a DAW track: its clips (of every source of the row) lie at their song time; null otherwise
  drawClipFrame(canvas, name, clips);   // #723: the clip borders (both lanes) and the name tags (wave lane) under the hit lines
  const notOf = new Map();   // P4-6a: a hit marked "not"; P4-6c: grey when the filter took it out, else a red tint (it is exported, Tab stops on it); per source
  const lnNotOf = src => { if (!notOf.has(src)) notOf.set(src, lnLearn(src) ? lnTimes(src).not : null); return notOf.get(src); };
  const pad = 5 * viewDur() / W;   // the hits up to 5 px outside the lane: their markers (8 px wide) reach into it (P4-1: a strip shows them too)
  // Owner request 2026-10-11: a hit line in the track colour vanished over the wave of that colour (the old 2D wave
  // filled its body at 33 %, the GL wave is solid). In the wave lane the lines are the UI text grey at 60 %, with a
  // soft dark halo, so the position reads on any colour without glare (white at 85 % was too bright for the owner).
  // Manual hits stay magenta, the selected hit yellow. Three passes: the halos in one path, then the lines per colour.
  const groups = new Map();   // colour -> [x, ...]
  const doubts = [];   // #697: x of the doubtful hits that no one confirmed yet
  let unrated = null;
  let sel = null;
  const hv = hsetValid(), setXs = [];   // #698: the hits of a box selection
  const sdPad = setDrag ? Math.abs(setDrag.dt) : 0;
  const refs = clips ? HT.hitRefs(clips, S.events, S.view.t0 - pad - sdPad, S.view.t1 + pad + sdPad, hitDrag)
    : hitsIn(events, S.view.t0 - pad - sdPad, S.view.t1 + pad + sdPad, dragSkip(name)).map(i => ({ src: name, i, t: events[i].t }));   // #555: {source, index, time on the page}
  for (const h of refs) {
    const evs = S.events[h.src] || events, ev = evs[h.i], src = h.src, i = h.i;
    const x = Math.round(tToX(h.t + sdOff(src, ev.id), W)) + 0.5;
    if (x < -5 || x > W+5) continue;
    const t0 = ev.t;
    const pv = lnPreview(src, ev);   // P4-6c: a threshold drag shows the grey of the live threshold
    const evGrey = pv === null ? hgIsCut(ev) : pv || hgCutOnly(ev);
    const rq = evGrey || (S.tracks[src] || {}).follows ? "" : rqState(src, ev);   // #697
    if (rq === null) unrated = src;
    if (hv && HSET.m.has(src) && HSET.m.get(src).has(ev.id) && !(S.sel && S.sel.track===src && S.sel.index===i)) { setXs.push(x); continue; }
    if (S.sel && S.sel.track===src && S.sel.index===i) { sel = { x, i, n: evs.length, no: hitNo(src, i), grey: evGrey, doubt: rq === "doubt" }; continue; }   // #175: a selected deactivated hit keeps its state visible
    const lnNot = lnNotOf(src);
    if (rq === "doubt") { doubts.push(x); continue; }
    const notTint = !evGrey && lnNot && lnNot.length && lnNear(lnNot, t0);   // marked "not", still in the output (filter off, or an edited hit)
    const c = evGrey ? HG_GREY : notTint ? LN_NOT_TINT : (isManual(ev) || ev.edited) ? MANUAL_COLOR : (isSpike ? color : WV_TEXT);   // P4-3: a cut hit is grey; P4-6c: so is a hit the Learn filter took out; a "not" example still in the output is tinted; P4-40f: a hand velocity keeps the manual colour
    (groups.get(c) || groups.set(c, []).get(c)).push(x);
  }
  const gone = clips ? HT.mapTimes(clips, HG.ghosts) : HG.ghosts[name];   // P4-3: while the Sensitivity moves, the hits that go stay as grey lines
  if (gone && gone.length) {
    ctx.strokeStyle = "#7a818d"; ctx.lineWidth = 1.25; ctx.globalAlpha = 1; ctx.setLineDash([4, 3]); ctx.beginPath();
    for (const t of gone) { const x = Math.round(tToX(t, W)) + 0.5; if (x >= -5 && x <= W + 5) { ctx.moveTo(x, 0); ctx.lineTo(x, H); } }
    ctx.stroke(); ctx.setLineDash([]);
  }
  ctx.lineWidth = 3; ctx.strokeStyle = "#000"; ctx.globalAlpha = isSpike ? 0.5 : 0.4;
  ctx.beginPath();
  for (const xs of groups.values()) for (const x of xs) { ctx.moveTo(x, 0); ctx.lineTo(x, H); }
  for (const x of doubts) { ctx.moveTo(x, 0); ctx.lineTo(x, H); }
  if (sel) { ctx.moveTo(sel.x, 0); ctx.lineTo(sel.x, H); }
  for (const x of setXs) { ctx.moveTo(x, 0); ctx.lineTo(x, H); }
  ctx.stroke();
  ctx.lineWidth = 1; ctx.globalAlpha = isSpike ? 1 : 0.6;
  for (const [c, xs] of groups) {
    ctx.strokeStyle = c; ctx.beginPath();
    for (const x of xs) { ctx.moveTo(x, 0); ctx.lineTo(x, H); }
    ctx.stroke();
    if (isSpike) { ctx.fillStyle = c; for (const x of xs) { ctx.beginPath(); ctx.moveTo(x-4, 0); ctx.lineTo(x+4, 0); ctx.lineTo(x, 7); ctx.closePath(); ctx.fill(); } }
  }
  if (doubts.length) {   // #697: a doubtful hit is a dashed line in the warning colour and, in the spike lane, a hollow diamond: it reads at a glance, with no text
    ctx.strokeStyle = DOUBT_COLOR || (DOUBT_COLOR = CSS_TOKEN("--warn", "#e8c547")); ctx.lineWidth = 1.5; ctx.globalAlpha = 1; ctx.setLineDash([3, 3]);
    ctx.beginPath(); for (const x of doubts) { ctx.moveTo(x, 0); ctx.lineTo(x, H); } ctx.stroke();
    ctx.setLineDash([]); ctx.lineWidth = 1.5;
    if (isSpike) { ctx.beginPath(); for (const x of doubts) { ctx.moveTo(x, 0); ctx.lineTo(x + 5, 6); ctx.lineTo(x, 12); ctx.lineTo(x - 5, 6); ctx.closePath(); } ctx.stroke(); }
  }
  if (unrated) rqPrime(unrated);   // #697: hits that the review queue has not rated yet: ask once, then draw again
  if (sel) {
    ctx.globalAlpha = 1;
    if (sel.grey) {   // #175: a selected deactivated hit stays visibly deactivated: the line dashed and grey, the marker in the deactivated colour, the selection ring yellow
      ctx.strokeStyle = HG_GREY; ctx.lineWidth = 2; ctx.setLineDash([5, 4]);
      ctx.beginPath(); ctx.moveTo(sel.x, 0); ctx.lineTo(sel.x, H); ctx.stroke();
      ctx.setLineDash([]);
      if (isSpike) {
        ctx.fillStyle = HG_GREY;
        ctx.beginPath(); ctx.moveTo(sel.x-4, 0); ctx.lineTo(sel.x+4, 0); ctx.lineTo(sel.x, 7); ctx.closePath(); ctx.fill();
        ctx.strokeStyle = "#ffe066"; ctx.lineWidth = 1.5;   // the selection ring around the grey marker
        ctx.beginPath(); ctx.arc(sel.x, 3.5, 7, 0, 2 * Math.PI); ctx.stroke();
        ctx.font = "9px sans-serif";
        hitLabelPlate(ctx, `${selNo(sel)} · deactivated`, sel.x + 5, 9);
        ctx.fillStyle = WV_TEXT;
        ctx.fillText(`${selNo(sel)} · deactivated`, sel.x+5, 9);
      }
    } else {
      ctx.strokeStyle = "#ffe066"; ctx.lineWidth = 2;
      if (sel.doubt) ctx.setLineDash([3, 3]);   // #697: a selected doubtful hit keeps the doubtful shape (dashed line, diamond)
      ctx.beginPath(); ctx.moveTo(sel.x, 0); ctx.lineTo(sel.x, H); ctx.stroke();
      ctx.setLineDash([]);
      if (sel.doubt && isSpike) { ctx.strokeStyle = "#ffe066"; ctx.lineWidth = 1.5; ctx.beginPath(); ctx.moveTo(sel.x, 0); ctx.lineTo(sel.x + 5, 6); ctx.lineTo(sel.x, 12); ctx.lineTo(sel.x - 5, 6); ctx.closePath(); ctx.stroke(); }
      if (isSpike) {
        ctx.fillStyle = "#ffe066";
        ctx.beginPath(); ctx.moveTo(sel.x-4, 0); ctx.lineTo(sel.x+4, 0); ctx.lineTo(sel.x, 7); ctx.closePath(); ctx.fill();
        ctx.font = "9px sans-serif";
        hitLabelPlate(ctx, selNo(sel), sel.x + 5, 9);
        ctx.fillStyle = "#ffe066";
        ctx.fillText(selNo(sel), sel.x+5, 9);
      }
    }
  }
  if (setXs.length) {   // #698: the other hits of a box selection: yellow like the selected hit, no number
    ctx.globalAlpha = 1; ctx.strokeStyle = "#ffe066"; ctx.fillStyle = "#ffe066"; ctx.lineWidth = 2;
    ctx.beginPath(); for (const x of setXs) { ctx.moveTo(x, 0); ctx.lineTo(x, H); } ctx.stroke();
    if (isSpike) for (const x of setXs) { ctx.beginPath(); ctx.moveTo(x-4, 0); ctx.lineTo(x+4, 0); ctx.lineTo(x, 7); ctx.closePath(); ctx.fill(); }
  }
  ctx.globalAlpha = 1; ctx.lineWidth = 1;
  if (isSpike) lnDrawMarks(ctx, W, H, name);   // P4-6a: the mark bars and the example ticks over the hit lines
}

/* ---------------- samples cache ---------------- */
/* P3-6b: one window fetch per track at a time. Without this a zoom gesture started a new 1 MB fetch for each of the
   visible lanes in every frame while the earlier ones were still on their way (23 to 30 fetches of 0.8 MB with a median
   of 300 to 460 ms in one 2 s sweep, frames up to 120 ms); now a call only records the range it wants, and the running
   fetch is followed by one more for the newest range. GLQ.noCoalesce restores the old behaviour (measurements). */
const SF = {};
function windowCovers(name, start, end) {
  const cache = S.samplesCache[name], eng = glEngine();
  return !!(cache && cache.start <= start && cache.end >= end && !!cache.data === !eng);   // data in the page: Canvas 2D; none: in the engine
}
function ensureSamples(name, start, end) {
  if (windowCovers(name, start, end)) return Promise.resolve();
  if (GLQ.noCoalesce) return fetchWindow(name, start, end);
  const f = SF[name] || (SF[name] = { run: null, want: null });
  f.want = { start, end };
  if (!f.run) f.run = (async () => {
    try {
      while (f.want) {
        const w = f.want; f.want = null;
        if (!windowCovers(name, w.start, w.end)) await fetchWindow(name, w.start, w.end);
      }
    } finally { f.run = null; }
  })();
  return f.run;
}
async function fetchWindow(name, start, end) {
  const eng = glEngine(), sid = S.sid;
  const s = Math.max(0, start - 48000), e = end + 48000;
  const r = await B.samples(sid, name, s, e);
  if (S.sid !== sid) return;   // another project is open now
  if (eng && !eng.lost) {   // P3-6b: the window moves to the engine; the page keeps its range only
    S.samplesCache[name] = { start: r.start, end: r.start + r.data.length };
    eng.setWindow(name, r.start, r.data);
    return;
  }
  S.samplesCache[name] = { start: r.start, end: r.start + r.data.length, data: r.data };
  if (S.samplesCache[name].data.length > 900000) {
    const c2 = S.samplesCache[name];
    const keep0 = Math.max(c2.start, Math.floor(start) - 96000), keep1 = Math.min(c2.end, end + 96000);
    c2.data = c2.data.slice(keep0 - c2.start, keep1 - c2.start); c2.start = keep0; c2.end = keep1;
  }
}
/* #655: the flag of the selected hit in the lane says the number of the status line (in a DAW: the rule of the DAW track, hitNo), a hit that is in no clip says "-". */
function hitLabelPlate(ctx, text, x, y) {   // #689: the number of the selected hit sits on a plate in the lane colour, so the line of the next hit does not strike it through
  const w = Math.ceil(ctx.measureText(text).width);
  ctx.globalAlpha = 1; ctx.fillStyle = WV_WELL || (WV_WELL = wvTok("--well", "#11141a")); ctx.fillRect(x - 2, y - 9, w + 4, 12);   // the --well token (#717); the literal is only the fallback
}
function selNo(sel) { return sel.no === undefined ? `${sel.i + 1}/${sel.n}` : sel.no === "not in the song" ? "-" : sel.no; }
