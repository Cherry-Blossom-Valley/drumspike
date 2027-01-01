/* Drum Spike - the page in a DAW shows song time (DAW plugin M1b8, #555)
   In host mode the timeline of the page is the song time of the DAW. One row of the page is one DAW track (one region sequence of ARA):
   the plugin gives the rows as {id, name, srcs, clips: [{src, a, b, s, k}]} (the shell command plugin_host_regions and the page event
   plugin-regions; plugins/ara/src/rows.rs). A clip says: the slice [a, b) of the source `src` (seconds) lies in the song from `s`,
   stretched by `k`. A hit with source time t has song time s + (t - a) * k (the formula of to_song of the export); a point at song time
   x in a clip has source time a + (x - s) / k. The design is docs/design/daw-plugin/m1b8-song-time.md. In short:
   - Display only. The project, the events, the undo steps and every call of the backend keep SOURCE time; only the drawing and the
     input convert, through this file. Nothing here writes a hit time.
   - A row is drawn by the DOM row of its home source (the first source of the row that is not the home of an earlier row). The DOM rows
     of the other sources of the row are hidden (.hostMerged) and skipped by every key that moves the selection, as the rows that the
     DAW hides are (hostHidden, #562).
   - With the mode off, or with no rows (a host with no regions), HT.on() is false and every guarded path of the page is the path of today.
   The functions are pure (they read S only for the tracks that exist); the test driver of the plugin (src/editor/driver.js) replaces
   some of them to make the fault runs of the check (DS_ARA_SONG_FAULT). */
"use strict";

const HT = {
  rows: [],          // the rows as the plugin gave them
  gen: 0,            // the change counter of the plugin (per document: `doc` names it, a new one starts again)
  doc: "",
  fault: "",         // the fault runs of the check (DS_ARA_SONG_FAULT, set by the test driver of the plugin, never in a delivery build): leak (the mode is on without the host-mode switch), source-x (hits at source time), no-cut-start (the mapping ignores a, where a clip starts in its source), home-only (a row draws and edits its first source only), store-song (an added hit is stored with its song time), selected-track (the follow maps through the first clip of the selected row)
  view: [],          // [{row, home, srcs, clips}] for the rows that have a home source in this project
  homeOf: new Map(), // source key -> its entry (the row it is the home of)
  inRow: new Map(),  // source key -> the first entry that holds it (home or not)
  merged: new Set(), // sources that are in a row and the home of none: their DOM rows are hidden
  dropped: 0,        // rows that no DOM row can show (every source of the row is the home of an earlier row)
};

HT.on = () => (hostMode() || HT.fault === "leak") && HT.view.length > 0;

/* Take the answer of plugin_host_regions or the payload of plugin-regions. Returns true when the rows changed. */
HT.apply = function (p) {
  if (!p || typeof p !== "object" || !Array.isArray(p.rows)) return false;
  if (typeof p.doc === "string" && p.doc !== HT.doc) { HT.doc = p.doc; HT.gen = 0; }   // a new document of the plugin counts its changes from 0 again
  if (Number.isFinite(p.gen) && p.gen < HT.gen) return false;   // an older message of this document
  const fin = Number.isFinite;
  const rows = [];
  for (const r of p.rows) {
    if (!r || typeof r.id !== "string" || !Array.isArray(r.srcs) || !Array.isArray(r.clips)) continue;
    const clips = r.clips.filter(c => c && typeof c.src === "string" && fin(c.a) && fin(c.b) && fin(c.s) && fin(c.k) && c.b > c.a && c.k > 0)
      .map(c => ({ src: c.src, a: c.a, b: c.b, s: c.s, k: c.k, name: typeof c.name === "string" && c.name ? c.name : undefined }));   // #723, #725: the region name when the payload has one (the DAW clip name, plugins/ara/src/rows.rs; absent: the borders draw alone)
    // #725: the colour of the DAW track, `#rrggbb`; anything else is no colour (the row looks as without a DAW colour)
    const colour = typeof r.colour === "string" && /^#[0-9a-f]{6}$/i.test(r.colour) ? r.colour.toLowerCase() : undefined;
    rows.push({ id: r.id, name: typeof r.name === "string" ? r.name : r.id, srcs: r.srcs.filter(x => typeof x === "string"), clips, colour });
  }
  if (Number.isFinite(p.gen)) HT.gen = p.gen;
  const same = JSON.stringify(rows) === JSON.stringify(HT.rows);
  HT.rows = rows;
  HT.rebuild();
  return !same;
};

/* The rows for the tracks that this project has. A source is the home of one row only. */
HT.rebuild = function () {
  const have = n => typeof S === "undefined" || !S.tracks || !Object.keys(S.tracks).length || !!S.tracks[n];
  HT.view = []; HT.homeOf = new Map(); HT.inRow = new Map(); HT.merged = new Set(); HT.dropped = 0;
  for (const row of HT.rows) {
    const srcs = row.srcs.filter(have), clips = row.clips.filter(c => have(c.src));
    if (!srcs.length) continue;
    const home = srcs.find(n => !HT.homeOf.has(n));
    if (home === undefined) { HT.dropped++; continue; }
    const e = { row, id: row.id, name: row.name, home, srcs, clips };
    HT.view.push(e);
    HT.homeOf.set(home, e);
    for (const n of srcs) if (!HT.inRow.has(n)) HT.inRow.set(n, e);
  }
  for (const n of HT.inRow.keys()) if (!HT.homeOf.has(n)) HT.merged.add(n);
};

/* The clips that the lane of the DOM row `name` draws. A source that no row holds (a round has not made its row yet) is one clip with the
   identity mapping. A hidden (merged) source has none. null when the mode is off: the caller keeps the old code. */
HT.clips = function (name) {
  if (!HT.on()) return null;
  const e = HT.homeOf.get(name);
  if (e) return HT.fault === "home-only" ? e.clips.filter(c => c.src === name) : e.clips;
  if (HT.merged.has(name)) return [];
  const t = typeof S !== "undefined" && S.tracks && S.tracks[name];
  return t ? [{ src: name, a: 0, b: t.duration || 0, s: 0, k: 1 }] : [];
};
HT.isMerged = name => HT.on() && HT.merged.has(name);
/* The sources of the row of the DOM row `name`: where a setting of the row goes (the row owns role, note, parameters and mix). */
HT.srcsOf = name => { const e = HT.on() && HT.fault !== "no-fan-out" && HT.homeOf.get(name); return e ? e.srcs : [name]; };   // no-fan-out: the fault run (a setting reaches the first source only)
/* The DOM row (the home source) that draws the source `src`, for a click that names a source (a hit, the DAW selection). */
HT.homeFor = src => { const e = HT.on() && HT.inRow.get(src); return e ? e.home : src; };
/* #587: the place of a source among the audio files of its DAW track, by the song position of its first clip: {n, of}; null with the mode off or for no row. */
HT.place = src => {
  const e = HT.on() && HT.inRow.get(src);
  if (!e) return null;
  const first = n => e.clips.reduce((m, c) => (c.src === n ? Math.min(m, c.s) : m), Infinity);
  const order = e.srcs.slice().sort((a, b) => first(a) - first(b) || e.srcs.indexOf(a) - e.srcs.indexOf(b));
  return { n: order.indexOf(src) + 1, of: order.length };
};
/* The name of the DAW track of a source (the row it is in), for the texts of the page; null with the mode off or for no row. */
HT.label = src => { const e = HT.on() && HT.inRow.get(src); return e ? e.name : null; };
/* #772: the name of the DAW track of a source when the label is the name of its clips (the DAW track name gave no role); null otherwise. */
HT.dawName = src => { const e = HT.on() && HT.inRow.get(src); return e && e.row && e.row.daw_name || null; };

HT.toSong = (c, t) => c.s + (t - (HT.fault === "no-cut-start" ? 0 : c.a)) * c.k;
HT.songLen = c => (c.b - c.a) * c.k;
/* A point at song time x in the clips: {t, clip} of the LAST clip that holds it (a later clip lies over an earlier one), or null. */
HT.toSource = function (clips, x) {
  for (let i = clips.length - 1; i >= 0; i--) {
    const c = clips[i];
    if (x >= c.s && x < c.s + HT.songLen(c)) return { t: c.a + (x - c.s) / c.k, clip: c };
  }
  return null;
};
/* The end of the last clip in the song, 0 with no rows. */
HT.songEnd = () => HT.view.reduce((m, e) => e.clips.reduce((m2, c) => Math.max(m2, c.s + HT.songLen(c)), m), 0);

/* The hits of the clips of a DOM row inside the song window [t0, t1]: [{src, i, t, clip}] with t the song time. `skip` is the dragged hit
   {track, index} of the page (hitDrag): hitsIn() keeps it in order, so it is passed on for its own source. */
HT.hitRefs = function (clips, events, t0, t1, skip) {
  const out = [];
  for (const c of clips) {
    const evs = events[c.src];
    if (!evs || !evs.length) continue;
    const a = Math.max(c.a, c.a + (t0 - c.s) / c.k), b = Math.min(c.b, c.a + (t1 - c.s) / c.k);
    if (!(b >= a)) continue;
    const sk = skip && skip.track === c.src ? skip.index : -1;
    for (const i of hitsIn(evs, a, b, sk)) {
      const t = evs[i].t;
      if (t < c.a || t >= c.b) continue;   // [a, b) of the clip
      out.push({ src: c.src, i, t: HT.fault === "source-x" ? t : HT.toSong(c, t), clip: c });
    }
  }
  return out;
};
/* A time of a source kept inside the clip that holds `from` (the nudge and the add stay in their clip): to is returned as it is when the mode is off or no
   clip holds `from`. The last sample of a clip is b - 1/sr. */
HT.clampTo = function (src, from, to) {
  if (!HT.on()) return to;
  const sr = (S.tracks[src] && S.tracks[src].sr) || 48000;
  for (const e of HT.view) for (const c of e.clips) if (c.src === src && from >= c.a && from < c.b) return Math.max(c.a, Math.min(to, c.b - 1 / sr));
  return to;
};
HT.clampInto = function (c, t, sr) { return Math.max(c.a, Math.min(t, c.b - 1 / (sr || 48000))); };
/* The song range of a range [t0, t1] of one source: through the first clip of any row that holds t0; null when none does. */
HT.songRange = function (src, t0, t1) {
  for (const e of HT.view) for (const c of e.clips) if (c.src === src && t0 >= c.a && t0 < c.b) return [HT.toSong(c, t0), HT.toSong(c, Math.min(t1, c.b))];
  return null;
};
/* The song time of a hit of a source: through the first clip (in the order of the song) of any row that holds it; null when no clip does. */
HT.songTime = function (src, t) {
  for (const e of HT.view) for (const c of e.clips) if (c.src === src && t >= c.a && t < c.b) return HT.toSong(c, t);
  return null;
};
/* Times of one source each ({src: [t, ...]}) in the song: the ghosts of the Sensitivity drag. */
HT.mapTimes = function (clips, bySrc) {
  const out = [];
  for (const c of clips) for (const t of bySrc[c.src] || []) if (t >= c.a && t < c.b) out.push(HT.toSong(c, t));
  return out;
};
/* The number of hits that the clips of the row hold. */
HT.hitCount = function (name, events) {
  const clips = HT.clips(name);
  let n = 0;
  if (clips) for (const c of clips) for (const e of events[c.src] || []) if (e.t >= c.a && e.t < c.b) n++;
  return n;
};
/* #652 finding 2 and 6: the hits of the clips of the DAW track that the source `src` is in, each once, in song order: [{src, i, ev, t}] with t the song time;
   null with the mode off or for a source that no row holds. This is the one rule of every hit count and hit number of the page in a DAW: a hit that lies
   in no clip of its DAW track is not played in the song and is not counted (HT.outsideCount says how many there are). */
HT.rowHits = function (src) {
  const e = HT.on() && HT.inRow.get(src);
  if (!e) return null;
  const seen = new Set(), out = [];
  for (const c of e.clips) {
    const evs = S.events[c.src] || [];
    for (let i = 0; i < evs.length; i++) {
      const t = evs[i].t;
      if (t < c.a || t >= c.b) continue;
      const k = c.src + "\u0000" + i;
      if (seen.has(k)) continue;
      seen.add(k);
      out.push({ src: c.src, i, ev: evs[i], t: HT.toSong(c, t) });
    }
  }
  return out.sort((x, y) => x.t - y.t || e.srcs.indexOf(x.src) - e.srcs.indexOf(y.src) || x.i - y.i);
};
/* The number of a hit among the hits of its DAW track and their count: {n, of}; null when the hit is in no clip (or the mode is off). */
HT.number = function (src, index) {
  const l = HT.rowHits(src);
  if (!l) return null;
  const k = l.findIndex(h => h.src === src && h.i === index);
  return k < 0 ? null : { n: k + 1, of: l.length };
};
HT.countText = n => `${n} ${n === 1 ? "hit" : "hits"}`;
/* #652 finding 6: the count of hits of a DAW track is in its row header ("320 hits"), next to the name. */
HT.paintCounts = function () {
  if (typeof document === "undefined" || !hostMode()) return;
  for (const row of document.querySelectorAll(".track")) {
    const n = row.dataset.name, e = HT.on() && HT.homeOf.get(n), tn = row.querySelector(".tname");
    if (!tn) continue;
    let el = tn.querySelector(".hostCount");
    const l = e ? HT.rowHits(n) : null, text = l && l.length ? HT.countText(l.length) : "";
    if (!el && !text) continue;
    if (!el) { el = document.createElement("span"); el.className = "hostCount"; el.title = "The hits of this DAW track that lie in its clips"; tn.appendChild(el); }
    if (el.textContent !== text) el.textContent = text;
    if (S.tracks[n] && typeof hostNoteTip === "function") hostNoteTip(row, S.tracks[n]);   // #689: the count is shown in the tooltip of the role line
  }
};
/* The hits of the sources of the rows that no clip of THEIR row shows: they stay stored, and the page counts them. */
HT.outsideCount = function () {
  let n = 0;
  for (const e of HT.view) for (const src of e.srcs) {
    const cl = e.clips.filter(c => c.src === src);
    for (const ev of S.events[src] || []) if (!cl.some(c => ev.t >= c.a && ev.t < c.b)) n++;
  }
  return n;
};
/* The status line: one short text, none at zero. */
HT.noteOutside = function () {
  if (typeof document === "undefined") return;
  let el = document.getElementById("hostOutsideNote");
  const n = HT.on() ? HT.outsideCount() : 0, d = HT.on() ? HT.dropped : 0;
  if (!n && !d) { if (el) el.remove(); return; }
  if (!el) { el = document.createElement("span"); el.id = "hostOutsideNote"; el.style.color = "#8a93a3"; const st = document.getElementById("stSel"); st.parentNode.insertBefore(el, st.nextSibling); }
  el.textContent = [n ? `${n} ${n === 1 ? "hit" : "hits"} outside every clip` : "", d ? `${d} DAW ${d === 1 ? "track" : "tracks"} not shown` : ""].filter(Boolean).join(" · ");
  el.title = el.textContent + ". Hits that lie outside every clip of their DAW track are kept but not shown, and they are not in the files of the export. A DAW track that has no row of its own (its source is the first source of an earlier track) is counted too";   // #707: the tooltip starts with the text, so a shortened note stays readable
  // #704: a separator only between two visible parts; the one before the first is the CSS of the note, and only after a visible #stSel
};
/* #652 finding 1: the info line of a selected hit in a DAW. The first values are the song position: the bar (when the host gave a tempo map: the
   bars and beats of the DAW) and the song seconds; the position in the audio file follows with the label "In file", and the sample field is the
   sample in the file. A hit outside every clip is not played in the song: "not in the song", no bar. The fields are made here, in host mode only. */
HT.infoFields = function () {
  let bars = document.getElementById("ilBarsF");
  if (bars) return bars;
  const time = document.getElementById("ilTime").parentNode;
  bars = document.createElement("span"); bars.className = "ilf"; bars.id = "ilBarsF";
  bars.innerHTML = '<i>Bar</i><b id="ilBars" title="Bars and beats of the DAW at the song position of the hit (bar| beat| ticks, 960 ticks per beat)"></b>';
  time.parentNode.insertBefore(bars, time);
  const file = document.createElement("span"); file.className = "ilf"; file.id = "ilFileF";
  file.innerHTML = '<i>In file</i><b id="ilFile" title="The time of the hit in its audio file"></b>';
  time.parentNode.insertBefore(file, time.nextSibling);
  const lab = document.querySelector("#ilSample").parentNode.querySelector("i");
  if (lab) lab.textContent = "File sample";
  return bars;
};
HT.drawInfo = function (src, e) {
  const ilSet = (id, text) => { const el = document.getElementById(id); if (el.textContent !== text) el.textContent = text; };
  const bars = HT.infoFields(), file = document.getElementById("ilFileF"), song = HT.on() ? HT.songTime(src, e.t) : null;
  const bb = song !== null && TM.map && TM.host;
  bars.classList.toggle("hidden", !bb); file.classList.toggle("hidden", !HT.on());
  if (bb) ilSet("ilBars", counterBarsBeats(song).replace(/\s+/g, " "));
  ilSet("ilTime", !HT.on() ? `${fmt(e.t, 6)} s` : song === null ? "not in the song" : `${fmt(song, 6)} s`);
  if (HT.on()) ilSet("ilFile", `${fmt(e.t, 6)} s`);
};
/* #828: the reason of a doubtful hit stands after Velocity in the strip, as in the standalone app. A text is shown whole or not at all: when the line
   is wider than its box with the field, the field gets ilNoFit (display none) and the tooltip of the line keeps the reason (HT.infoTip). */
HT.doubtFit = function () {
  const f = document.getElementById("ilDoubtF"), box = document.getElementById("infoLine");
  if (!f || !box) return;
  f.classList.remove("ilNoFit");
  if (f.classList.contains("hidden")) { if (!hostMode() && box.title) box.title = ""; return; }   // #828: a sure hit has no reason to keep in the tooltip
  const fr = f.getBoundingClientRect(), br = box.getBoundingClientRect(), pad = parseFloat(getComputedStyle(box).paddingRight) || 0;
  const cut = f.offsetWidth === 0 || fr.right > br.right - pad + 0.5 || document.getElementById("ilFields").scrollWidth > box.clientWidth - pad;
  if (cut) f.classList.add("ilNoFit");
  if (!hostMode()) {   // standalone: the line has no tooltip of its own (a DAW strip has, HT.infoTip), so a hidden reason goes there
    const tip = cut ? `Doubt: ${document.getElementById("ilDoubt").textContent}` : "";
    if (box.title !== tip) box.title = tip;
  }
};
/* #689: the fields of the info line that the strip does not show (Track, Sample, Origin, Offset, Bar, In file, Learn, Doubt, Match) are its tooltip, one line each. */
HT.infoTip = function () {
  const box = document.getElementById("infoLine"), f = document.getElementById("ilFields");
  if (!box || !f) return;
  const lines = [];
  for (const el of f.querySelectorAll(":scope > .ilf")) {
    if (el.classList.contains("ilKeep") || el.classList.contains("hidden")) continue;
    const lab = el.querySelector("i"), inp = el.querySelector("input"), b = el.querySelector("b");
    const v = inp ? inp.value : b ? b.textContent : "";
    const conf = b && b.dataset.conf ? ` (${b.dataset.conf})` : "";   // #821: the Doubt field's confidence is in the tooltip, not in the line
    if (lab && v) lines.push(`${lab.textContent}: ${v}${conf}`);
  }
  const tip = lines.join("\n");
  if (box.title !== tip) box.title = tip;
};
/* #652 finding 4: in a DAW the rows share the free height of the panel. The wave lane of a row is as high as the Track Height says (the minimum), or higher
   when the rows are fewer than the panel holds, up to HT_FILL_MAX px (400). A row with its own height (S.rowH: the drag of its border, the Zoom Toggle) is a choice of
   the user: with any such row the fill is off. The part of a row that is not the wave lane (the spike lane, the velocity lane) is measured, not assumed.
   #974: at the small height, when the rows do not fit, both lanes get lower (down to the strip lanes, STRIP_LANES) so that as many rows as
   possible are whole; the row headers then take the one-line form of the strip (#689, the class hostLowRows of the list).
   Called after every measure of the geometry (a resize of the panel, rows that come or go, a new Track Height); true when the heights changed. */
const HT_FILL_MAX = 400;
HT.waveFill = 0;   // 0 = no fill: the lanes are as high as the Track Height says
HT.low = null;     // #974: {spike, wave} while the rows are lower than the small height
HT.compact = false;   // #999: the rows are compact. A display state: the Track Height and S.rowH stay as they are
/* #999: in a view under HOST_COMPACT_H the rows are compact when they do not all fit at the small height (a few rows still share the panel). */
HT.tooMany = function (sc, rows) {
  const small = baseHeights("small");
  return innerHeight < HOST_COMPACT_H && innerWidth >= HOST_COMPACT_MIN_W && rows.length * (small.spike + small.wave + 1) > sc.clientHeight;
};
HT.setCompact = function (on) {
  if (HT.compact === on) return false;
  HT.compact = on;
  document.body.classList.toggle("hostCompact", on);
  setRowHeights(S.rowH);   // the rows drop their own heights, or take them again
  return true;
};
/* #974: the lane heights that make the most rows whole, or null when the small height does it as well. A row is as high as its lanes or, when that
   is more (a state strip), as its header. The answer depends on the free height and the height of the headers only, never on the lane heights of now: a lowered row cannot raise itself again. */
HT.lowFit = function (sc, rows, free) {
  const nom = baseHeights("small"), floor = STRIP_LANES.wave + STRIP_LANES.spike, full = nom.wave + nom.spike;
  if (full <= floor) return null;   // the strip window: the lanes are at the floor already
  sc.classList.add("hostLowRows");   // the headers are measured in the form that the lowered rows give them
  let chrome = 0;   // the border of a row and its velocity lane
  const heads = rows.map(r => {   // the height that the header of each row needs
    const vel = r.querySelector(".velWrap"), th = r.querySelector(".thead"), pad = parseFloat(getComputedStyle(th).paddingBottom) || 0;
    chrome = Math.max(chrome, r.offsetHeight - r.querySelector(".track-row").offsetHeight + (vel ? vel.offsetHeight : 0));
    return Math.ceil(Math.max(0, ...[...th.children].filter(c => c.offsetHeight && getComputedStyle(c).position !== "absolute").map(c => c.offsetTop + c.offsetHeight + pad)));
  });
  const fit = lanes => { let sum = 0, n = 0; for (const h of heads) { sum += Math.max(lanes, h) + chrome; if (sum > free) break; n++; } return n; };   // whole rows from the top
  const whole = fit(floor);
  if (whole <= fit(full)) return null;
  let lanes = full - 1;
  while (lanes > floor && fit(lanes) < whole) lanes--;
  const spike = STRIP_LANES.spike + Math.floor((nom.spike - STRIP_LANES.spike) * Math.max(0, lanes - floor) / (full - floor));
  return { spike, wave: lanes - spike };
};
HT.fill = function () {
  if (!hostMode()) return false;
  const sc = document.getElementById("lanesScroll");
  if (!sc) return false;
  const base = baseHeights(S.trackHeight), nominal = base.wave;
  let want = 0, low = null;
  const rows = [...sc.querySelectorAll(".track")].filter(r => !r.classList.contains("hostHidden") && !r.classList.contains("hostMerged"));
  const compact = HT.tooMany(sc, rows);
  if (compact) {
    HT.fillReset();
    const changed = HT.setCompact(true);
    HT.setLanes(COMPACT_LANES.spike, COMPACT_LANES.wave);
    if (changed) invalidate(F.SIZE | F.GL | F.NEAR);
    return changed;
  }
  if (HT.setCompact(false)) {
    HT.setLanes(base.spike, nominal);
    invalidate(F.SIZE | F.GL | F.NEAR);
    return true;   // the geometry is measured again, then the rows are filled or lowered
  }
  if (!Object.keys(S.rowH || {}).length) {
    if (rows.length) {
      let free = sc.clientHeight - (parseFloat(getComputedStyle(sc).paddingBottom) || 0);   // #655: the room below the last row is not for the rows
      for (const c of sc.children) if (!c.classList.contains("track")) free -= c.offsetHeight;   // the state cards of the first open
      if (S.trackHeight === "small") low = HT.lowFit(sc, rows, free);
      let extra = 0, headDriven = false;   // headDriven: a header taller than its lanes sets the height of the row (the fill would not show)
      for (const r of rows) {
        const w = r.querySelector("canvas.wave"), tl = r.querySelector(".tlanes");
        extra += r.offsetHeight - w.clientHeight + base.spike - r.querySelector("canvas.spike").offsetHeight;   // not header driven: the row is its lanes (and its border); the spike lane as the Track Height says (#974)
        if (r.offsetHeight > tl.offsetHeight + 1) headDriven = true;
      }
      const share = Math.floor((free - extra) / rows.length);
      if (!low && !headDriven && share > nominal) want = Math.min(share, HT_FILL_MAX);
    }
  }
  if (sc.classList.contains("hostLowRows") !== !!low) sc.classList.toggle("hostLowRows", !!low);
  const was = HT.low;
  if (want === HT.waveFill && (low ? !!was && low.wave === was.wave && low.spike === was.spike : !was)) return false;
  HT.waveFill = want; HT.low = low;
  HT.setLanes(low ? low.spike : base.spike, low ? low.wave : want || nominal);
  invalidate(F.SIZE | F.GL | F.NEAR);
  return true;
};
HT.setLanes = function (spike, wave) {
  const st = document.documentElement.style;
  st.setProperty("--spike-h", `${spike}px`); st.setProperty("--wave-h", `${wave}px`);
};
HT.fillOff = function () {   // a row gets its own height: its factor is a factor of the Track Height, not of the fill
  if (!HT.waveFill && !HT.low) return;
  HT.fillReset();
  const h = baseHeights(S.trackHeight);
  HT.setLanes(h.spike, h.wave);
};
HT.fillReset = function () {   // neither filled nor lowered; the caller sets the lane heights
  HT.waveFill = 0;
  if (!HT.low) return;
  HT.low = null;
  document.getElementById("lanesScroll").classList.remove("hostLowRows");
};
/* #725: the colour of the DAW track as a small mark at the left of the name in the header of its row (the role colour stays in the strip at the edge).
   No text; a row of a DAW that gave no colour has no mark, and the standalone page never gets one. */
HT.paintColour = function (row, colour) {
  const tn = row.querySelector(".tname");
  if (!tn) return;
  let el = tn.querySelector(".dawColour");
  if (!colour) { if (el) el.remove(); return; }
  if (!el) { el = document.createElement("span"); el.className = "dawColour"; el.setAttribute("aria-hidden", "true"); tn.insertBefore(el, tn.firstChild); }
  if (el.dataset.colour !== colour) { el.dataset.colour = colour; el.style.background = colour; }
};
/* The DOM: the rows of merged sources are hidden, the header of a row shows the name of the DAW track. Called after the rows changed and
   after the page built its rows again. */
HT.paint = function () {
  if (typeof document === "undefined" || (!hostMode() && HT.fault !== "leak")) return;   // the standalone page gets no attribute and no class from here
  const on = HT.on();
  for (const row of document.querySelectorAll(".track")) {
    const n = row.dataset.name;
    row.classList.toggle("hostMerged", on && HT.merged.has(n));
    const nm = row.querySelector(".tname .tnm");
    if (nm) { const l = typeof trackLabel === "function" ? trackLabel(n) : n, tip = typeof trackLabelTip === "function" ? trackLabelTip(n) : l; if (nm.textContent !== l) nm.textContent = l; if (nm.title !== tip) nm.title = tip; }   // #772: the title names the DAW track when the label is a clip name
    const e = on && HT.homeOf.get(n);
    row.dataset.hostRow = e ? e.id : "";
    HT.paintColour(row, e ? e.row.colour : undefined);
    row.classList.toggle("hostMany", !!e && e.srcs.length > 1);
  }
  HT.paintCounts();
};

/* The page learns the rows: from the answer of the plugin after a load, and from the events. With the mode off nothing runs. */
HT.pull = function () {
  if (!hostMode() || typeof B === "undefined" || typeof B.hostRegions !== "function") return Promise.resolve(false);
  return B.hostRegions().then(p => HT.take(p), () => false);
};
HT.homes = () => HT.view.map(e => `${e.id}\n${e.home}`).join("\n");
HT.take = function (p) {
  const was = HT.homes(), changed = HT.apply(p);
  HT.paint();
  if (changed && HT.homes() !== was && typeof DLV !== "undefined" && DLV.on()) DLV.paint();   // #940: another DOM row draws a DAW track now: its drag handles move there
  if (hostMode() && typeof tmHostRefresh === "function") tmHostRefresh();   // #644: the bars of the DAW follow its tempo
  if (changed) { invalidate(F.SIZE | F.VIEW | F.GL); if (typeof updateStatus === "function") updateStatus(); }
  else HT.noteOutside();
  return changed;
};
HT.init = function () {
  if (!hostMode() || HT.ready) return;
  HT.ready = true;
  if (B.listen) B.listen("plugin-regions", p => HT.take(p)).catch(() => {});
  if (B.listen) B.listen("plugin-tempo", () => tmHostRefresh()).catch(() => {});   // #1012: a new tempo with no change of the rows
  HT.pull();
};
