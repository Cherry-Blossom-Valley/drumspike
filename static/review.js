/* Drum Spike v2 — hit review (refactor plan step 5.2, R9 A2)
   Tab event navigation, the review queue of doubtful hits (#150, RQ) and the other mics under the selected
   hit (#157, MX). Moved verbatim from app.js. Plain script (no build step), loaded after files.js and
   before app.js. The names stay top-level bindings (page globals). */
"use strict";

/* ---------------- event navigation (Tab) ---------------- */
function allEventsSorted(trackFilter) {
  const out = [];
  for (const name of S.order) {
    if (trackFilter && name !== trackFilter) continue;
    if (hostHidden(name)) continue;   // #562: Tab does not stop on a hit of a track that the DAW hides (nothing with the mode off)
    const clips = HT.clips(name);
    if (clips) {   // #555: a DAW track is one row: the hits of all its sources in the order of the song (a merged source is hidden and is not walked by itself)
      for (const r of HT.hitRefs(clips, S.events, -Infinity, Infinity)) out.push({t: r.t, track: r.src, index: r.i});
      continue;
    }
    const evs = S.events[name] || [];
    for (let i=0;i<evs.length;i++) out.push({t: evs[i].t, track: name, index: i});
  }
  out.sort((a,b)=>a.t-b.t);
  return out;
}
function gotoEvent(dir, forceGlobal) {
  const trackFilter = (!forceGlobal && S.selTrack) ? S.selTrack : null;
  const all = allEventsSorted(trackFilter);
  if (!all.length) { setMsg(trackFilter ? `no events on ${trackFilter}` : "no events"); return; }
  // jump anchor is ALWAYS the playhead; the selection only tie-breaks simultaneous
  // hits when it sits exactly at the playhead (the normal state right after a jump).
  // Ties are ordered by POSITION IN THE SORTED LIST (D1) — matching the sort order,
  // not an alphabetical key that disagrees with it.
  let refT = S.playhead, refPos = -1;
  if (S.sel && (!trackFilter || HT.homeFor(S.sel.track) === trackFilter)) {   // #555: a hit of any source of the row
    const k = all.findIndex(p => p.track === S.sel.track && p.index === S.sel.index);
    if (k >= 0 && Math.abs(all[k].t - S.playhead) < 1e-9) refPos = k;
  }
  // #175: the "Tab moves to" setting. "all found hits" visits the deactivated hits too; the default
  // ("active hits only") skips them and the grey hits of the Learn filter (P4-6c).
  const allHits = SETTINGS().ui.tabMode === "all";
  const grey = p => !allHits && (lnGreyHit(p.track, S.events[p.track][p.index]) || hgIsCut(S.events[p.track][p.index]));
  let target = null;
  if (dir > 0) {
    for (let i=0; i<all.length; i++) {
      const p = all[i];
      if (p.t > refT + 1e-9 || (p.t === refT && i > refPos)) { if (!grey(p)) { target = p; break; } }
    }
    if (!target) { setMsg(trackFilter ? `end of ${trackFilter} events` : "no next event"); return; }
  } else {
    for (let i=all.length-1; i>=0; i--) {
      const p = all[i];
      if (p.t < refT - 1e-9 || (p.t === refT && i < refPos)) { if (!grey(p)) { target = p; break; } }
    }
    if (!target) { setMsg(trackFilter ? `start of ${trackFilter} events` : "no previous event"); return; }
  }
  S.sel = {track: target.track, index: target.index};
  selectHitTrack(target.track, true);   // #829: the Inspector shows the track of the hit; its row scrolls into view
  S.playhead = HT.on() && HT.fault !== "snap-song" ? target.t : snapSample(target.t, target.track);   // snap-song: the fault run (the old rule)   // #555: a song time is not snapped to the grid of one source: the compare above finds the same hit again
  centerOn(S.playhead);
  updateStatus();   // the status bar: "track: hit n/N"; the info line has the rest
  if (SETTINGS().ui.auditionTab && !S.playing) audition(false, { track: target.track, t: target.t });   // P4-40d: Audition on Tab
}

/* ---------------- review queue (#150) ----------------
   D steps through the doubtful hits of all tracks, lowest confidence first; Shift+D steps back. The service rates the
   page's hits (track_confidence, crates/app/src/confidence.rs: a hit under 0.5 is doubtful); the page asks again only
   for a track whose hits changed since its last answer. The info line shows the reasons of a selected doubtful hit. */
var RQ = { sig: {}, rate: {}, at: new WeakMap() };   // per track: the signature and the ratings of the last answer; hit -> {key, r}
function rqKey(e) { return `${e.t}|${e.added ? 1 : 0}|${e.orig}|${e.cut ? 1 : 0}|${e.bleed ? 1 : 0}|${e.filtered ? 1 : 0}`; }
function rqTraining() { return SETTINGS().training === true; }   // #343: Training Mode; absent = off, so #343 may merge first
async function rqRatings(n) {
  const evs = S.events[n] || [], sig = `${rqTraining() ? "t" : ""}:${evs.map(rqKey).join(",")}`;   // #344: the flag in the signature asks again when the setting flips
  if (RQ.sig[n] !== sig) {
    const gone = answerGone(), r = await B.confidence(S.sid, n, evs, rqTraining());
    if (await gone()) return [];
    RQ.sig[n] = sig; RQ.rate[n] = r.confidence;
  }
  evs.forEach((e, i) => RQ.at.set(e, { key: rqKey(e), r: RQ.rate[n][i] }));
  return RQ.rate[n];
}
async function rqQueue() {   // [{track, e, c}], lowest confidence first; ties by time, then by track order
  const q = [];
  for (const n of S.order) {
    if (!S.tracks[n] || S.tracks[n].follows || !(S.events[n] || []).length || hostDawHidden(n)) continue;   // #562: not a hidden track; a follower's hits are its source's; #555: a merged source is walked with its DAW track
    const rs = await rqRatings(n);
    S.events[n].forEach((e, i) => { if (rs[i] && rs[i].doubt && !rqIsOk(n, e) && (!HT.on() || HT.songTime(n, e.t) !== null)) q.push({ track: n, e, c: rs[i].c }); });   // #555: a hit in no clip is not in the song
  }
  return q.sort((a, b) => a.c - b.c || a.e.t - b.e.t || S.order.indexOf(a.track) - S.order.indexOf(b.track));
}
async function reviewStep(dir) {   // Hits > Next Doubtful Hit (dir 1), Previous Doubtful Hit (dir -1)
  if (!S.sid) return;
  let q;
  const gone = answerGone();
  try { q = await rqQueue(); } catch (err) { if (!await gone()) setMsg(`review queue: ${errText(err)}`, "error"); return; }
  if (await gone()) return;
  if (!q.length) { setMsg("no doubtful hits"); return; }
  const cur = S.sel && (S.events[S.sel.track] || [])[S.sel.index];
  const at = cur ? q.findIndex(p => p.e === cur) : -1;   // the selected hit's place; a hit out of the queue starts it again
  const i = at < 0 ? (dir > 0 ? 0 : q.length - 1) : at + dir;
  if (i >= q.length) { setMsg("no more doubtful hits"); return; }
  if (i < 0) { setMsg("no earlier doubtful hits"); return; }
  rqSelect(q[i]);
  setMsg(`doubtful hit ${i + 1} of ${q.length}`);
}
function rqSelect(p) {   // select a queue item, put the playhead on it and scroll to it
  S.sel = { track: p.track, index: S.events[p.track].indexOf(p.e) };
  selectHitTrack(p.track, true);   // #829
  S.playhead = HT.on() ? HT.songTime(p.track, p.e.t) : snapSample(p.e.t, p.track);   // #555: the playhead is song time, not snapped
  centerOn(S.playhead);
  updateStatus();
}
/* #697: the look and the counter. A doubtful hit that no one confirmed draws dashed with a hollow diamond (wave.js, rqState);
   Y (reviewOk) confirms the selected one and selects the next. #706: a confirmation is the hit's own mark `reviewed` (the service's
   `review` op), so it is saved with the project and the plugin's document data; a move, a velocity edit or a restore takes it off
   (edit.rs), and the undo's `was` brings it back. #713: one confirmation is one undo step (edit.js, type "review"). It changes no detection result and no exported byte.
   The ratings come from the same service answer as the queue; a track with unrated hits is asked once from the draw. */
RQ.busy = {}; RQ.cool = {}; RQ.timer = 0;
function rqIsOk(n, e) { return e.reviewed === true; }
function rqState(n, e) {   // "doubt" (to review), "ok" (confirmed), "" (sure), null (not rated yet: the draw asks the service)
  const a = RQ.at.get(e);
  if (!a || a.key !== rqKey(e)) return null;
  return a.r && a.r.doubt ? (rqIsOk(n, e) ? "ok" : "doubt") : "";
}
function rqPrime(n) {   // rate the hits of a track once, then draw them and count again
  if (RQ.busy[n] || (RQ.cool[n] || 0) > performance.now() || !S.sid || !B.confidence) return;
  RQ.busy[n] = true;
  const sid = S.sid;
  rqRatings(n).then(() => {
    if (sid !== S.sid) return;
    drawHits(HT.on() ? HT.homeFor(n) : n);
    rqCountSoon();
  }, () => { RQ.cool[n] = performance.now() + 5000; }).finally(() => { RQ.busy[n] = false; });
}
function rqCount() {   // {done, total} of the doubtful hits of the rated tracks (the queue's rules)
  let done = 0, total = 0;
  for (const n of S.order) {
    if (!S.tracks[n] || S.tracks[n].follows || hostDawHidden(n)) continue;
    for (const e of S.events[n] || []) {
      if (rqState(n, e) === null) { rqPrime(n); break; }
      const st = rqState(n, e);
      if (st && (!HT.on() || HT.songTime(n, e.t) !== null)) { total++; if (st === "ok") done++; }
    }
  }
  return { done, total };
}
function rqCountSoon() {   // debounced: the counter in the status bar, "3 / 12"
  if (RQ.timer) return;
  RQ.timer = setTimeout(() => {
    RQ.timer = 0;
    const el = document.getElementById("stReview"); if (!el) return;
    const c = S.sid ? rqCount() : { done: 0, total: 0 };
    el.classList.toggle("hidden", !c.total || c.done === c.total);   // #762: shown only while doubtful hits are open
    el.classList.remove("done");
    el.textContent = c.total ? `${c.done} / ${c.total}` : "";
    el.title = rqCounterTip(c);
    rqOkShow();
    if (S.sel) { HT.doubtFit(); if (hostMode()) HT.infoTip(); }   // the counter's width moved the strip's room
  }, 120);
}
/* #828: the review with the mouse alone (a DAW may keep D and Y for itself). The counter is a button: a click is D, Shift+click is Shift+D.
   The check right of it is Y; it shows only while a doubtful hit that no one confirmed is selected. Both call the functions of the keys. */
function rqCounterTip(c) {
  const open = c.total - c.done;
  const counts = c.total ? ` ${c.done} of ${c.total} doubtful ${c.total === 1 ? "hit" : "hits"} reviewed, ${open} still open.` : "";
  return `Next doubtful hit (D). Shift+click: the previous one (Shift+D).${counts}`;
}
function rqOkShow() {   // the check shows for a selected doubtful hit that is not confirmed, and in no other state
  const b = document.getElementById("stReviewOk"); if (!b) return;
  const e = S.sid && S.sel && (S.events[S.sel.track] || [])[S.sel.index];
  const on = !!e && rqState(S.sel.track, e) === "doubt";
  if (b.classList.contains("hidden") === on) b.classList.toggle("hidden", !on);
}
function rqButtonsInit() {
  const keepFocus = el => {   // a click must not take the key focus from the lanes: D, Y and Space still work after it
    el.addEventListener("mousedown", ev => ev.preventDefault());
    el.addEventListener("click", () => { if (document.activeElement === el) el.blur(); });
  };
  const cnt = document.getElementById("stReview"), ok = document.getElementById("stReviewOk");
  if (cnt) { keepFocus(cnt); cnt.addEventListener("click", ev => { reviewStep(ev.shiftKey ? -1 : 1); }); }
  if (ok) { keepFocus(ok); ok.addEventListener("click", () => { reviewOk(); }); }
}
if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", rqButtonsInit); else rqButtonsInit();
async function reviewOk() {   // Y: the selected doubtful hit is reviewed; the next doubtful hit is selected (without a doubtful selection: the first)
  if (!S.sid) return;
  let q;
  const gone = answerGone();
  try { q = await rqQueue(); } catch (err) { if (!await gone()) setMsg(`review queue: ${errText(err)}`, "error"); return; }
  if (await gone()) return;
  const cur = S.sel && (S.events[S.sel.track] || [])[S.sel.index];
  const at = cur ? q.findIndex(p => p.e === cur) : -1;
  if (at >= 0) {
    if (trainingOn()) await confirmHit();   // #354: Training Mode also logs the review
    const trk = q[at].track, id = cur.id, t = cur.t;
    if (followerLocked(trk)) return;
    const done = await edCall(trk, evs => {
      const j = edIndex(evs, id);
      if (j < 0 || evs[j].reviewed) return null;   // #713: a second Y before the first answer makes no second step
      return { ops: [{ op: "review", index: j, reviewed: true }], sel: id, step: { type: "review", track: trk, id, t } };
    });
    if (!done) return;
    drawHits(HT.on() ? HT.homeFor(q[at].track) : q[at].track);
    q = await rqQueue();
    if (await gone()) return;
  }
  rqCountSoon();
  const nx = at >= 0 ? (q[at] || q[0]) : q[0];   // the one after the confirmed hit, else the first left
  if (!nx) { setMsg(at >= 0 ? "all doubtful hits reviewed" : "no doubtful hits"); return; }
  rqSelect(nx);
}
function rqRated(e) {   // the current rating of a doubtful hit, else null
  const a = e && RQ.at.get(e);
  return a && a.key === rqKey(e) && a.r && a.r.doubt ? a.r : null;
}
function rqWhy(e) {   // #821: the info line text of a doubtful hit, the reasons in plain words (the service sends at most two), else ""
  const r = rqRated(e);
  return r ? r.why.join("; ") : "";
}
function rqConf(e) {   // #821: the confidence of a doubtful hit, for the tooltip: "confidence 0.42", else ""
  const r = rqRated(e);
  return r ? `confidence ${r.c.toFixed(2)}` : "";
}

/* ---------------- other mics under the selected hit (#157) ----------------
   View > Other Mics Under Hit (key O): a panel under the lanes with one small waveform lane per other track, for the
   window of the selected hit (the hit time +-50 ms); the hit time is the centre line. The window is one bridge read per
   track (B.samples); the page keeps no PCM of its own. The panel shows only with a selected hit, and it follows every
   selection, because updateStatus calls mxRefresh. A generation counter drops the reads that a newer selection passed. */
const MX = { on: false, gen: 0 };
const MX_HALF = 0.05, MX_W = 240, MX_H = 40;
function mxToggle() {
  MX.on = !MX.on;
  if (B.appSettingsSet) B.appSettingsSet("other_mics", MX.on).catch(e => setMsg(`settings: ${errText(e)}`));
  mxApply();
  setMsg(`Other mics ${MX.on ? "shown" : "hidden"}`);
}
function mxApply() {   // after a toggle or the settings load: the panel shows or hides, the menu state follows
  document.body.classList.toggle("mxOn", MX.on);
  mxRefresh();
  if (window.DSShell && DSShell.sync) DSShell.sync();
}
function mxRefresh() {   // the panel: one row per other track, filled from the window of the selected hit
  const panel = $("#micsPanel"), sel = S.sel;
  const e = MX.on && sel && (S.events[sel.track] || [])[sel.index];
  panel.classList.toggle("hidden", !e);
  const gen = ++MX.gen;
  if (!e) { panel.replaceChildren(); return; }
  const names = S.order.filter(n => n !== sel.track && S.tracks[n]);
  panel.replaceChildren(...names.map(n => {
    const row = document.createElement("div"), head = document.createElement("span"), label = document.createElement("span"), gain = document.createElement("span"), c = document.createElement("canvas");
    row.className = "mxRow"; row.dataset.name = n;
    head.className = "mxHead";
    label.className = "mxName"; label.textContent = trackLabel(n);
    gain.className = "mxGain";   // the normalisation gain of the lane, set by mxDraw
    head.append(label, gain);
    c.className = "mxCan"; c.width = MX_W; c.height = MX_H;
    row.append(head, c);
    return row;
  }));
  const sid = S.sid;
  for (const n of names) {
    const sr = S.peaks[n] && S.peaks[n].sr;
    if (!sr) continue;   // no peaks: no sample rate, the row stays empty
    const a = Math.max(0, Math.round((e.t - MX_HALF) * sr)), b = Math.round((e.t + MX_HALF) * sr);
    B.samples(sid, n, a, b).then(r => {
      if (MX.gen !== gen || S.sid !== sid) return;   // a newer selection, or another project: drop the read
      const c = panel.querySelector(`.mxRow[data-name="${CSS.escape(n)}"] canvas`);
      if (c) {
        let peak = 0;   // the lane scales to its own peak: a bleed-level signal still reads
        for (let i = 0; i < r.data.length; i++) { const v = Math.abs(r.data[i]); if (v > peak) peak = v; }
        const db = peak > 1e-6 ? `+${(20 * Math.log10(1 / peak)).toFixed(0)} dB` : "−∞ dB";
        const g = panel.querySelector(`.mxRow[data-name="${CSS.escape(n)}"] .mxGain`);
        if (g) g.textContent = db;
        mxDraw(c, r, (e.t * sr - r.start) / r.data.length, trackColor(n), peak);
      }
    }, () => {});
  }
}
function mxDraw(canvas, r, hitAt, color, peak) {   // r: {start, data} of the window; hitAt: the hit's place in the window (0 to 1); peak: the normalisation peak (1 = full scale)
  const ctx = canvas.getContext("2d"), W = canvas.width, H = canvas.height, d = r.data, n = d.length;
  const k = peak > 0 ? 1 / peak : 0;   // samples of a quiet lane reach the full lane height
  ctx.clearRect(0, 0, W, H);
  ctx.fillStyle = "rgba(0,0,0,0.22)"; ctx.fillRect(0, 0, W, H);
  ctx.fillStyle = color;
  for (let x = 0; x < W; x++) {   // the min and the max of the samples of one pixel column
    const i0 = Math.floor(x * n / W), i1 = Math.max(i0 + 1, Math.floor((x + 1) * n / W));
    let lo = 1, hi = -1;
    for (let i = i0; i < i1 && i < n; i++) { if (d[i] < lo) lo = d[i]; if (d[i] > hi) hi = d[i]; }
    if (hi < lo) continue;
    const y0 = (1 - hi * k) * H / 2, y1 = (1 - lo * k) * H / 2;
    ctx.fillRect(x, y0, 1, Math.max(1, y1 - y0));
  }
  ctx.fillStyle = "#ffd24d";   // the hit time
  ctx.fillRect(Math.round(hitAt * W), 0, 1, H);
}
