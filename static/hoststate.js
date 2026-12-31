/* Drum Spike - the states of the page at the first open (DAW plugin M1d4, #578)
   The design is docs/design/daw-plugin/m1d4-first-open.md. The plugin keeps ONE state per DAW track row and one for the document
   (plugins/ara/src/firstopen.rs: the shell command plugin_host_states and the page event plugin-states). This page only DRAWS them:
   - a line over the lanes (the document: no clip, waiting, reading n of m, analysing n of m, n tracks need attention, all ready), a live
     region that the screen reader says once per change;
   - a strip in the header of a track that is not done, or that has no hits; failed and offline rows have the control Retry;
   - a card in the lanes for a DAW track that has no project track yet (reading, analysing, failed before the first round);
   - Retry all on the line when more than one row needs attention.
   Nothing here guesses a state from a timer: the page asks the plugin again every second while something is not done, and draws what it
   gets. Every element is made here, in JS, and only in host mode: with the mode off hostStateInit() and every other entry point return
   at once, so the standalone page has no new element, nothing focusable and no new text (owner rule 2026-11-14). */
"use strict";

const HST = { ready: false, absent: false, st: null, gen: -1, doc: "", line: null, cards: null, poll: null, announced: "", doneAt: 0, error: "", fault: "", pulls: 0, writes: 0, lineWrites: 0, since: 0 };
const HST_POLL_MS = 1000;
const HST_SLOW_AFTER_MS = 30000;   // N1: after this long in one state with nothing in progress the poll slows down
const HST_SLOW_MS = 5000;
const HST_FADE_MS = 8000;   // the line of a finished document goes quiet after this long (its state stays in the data)

HST.fadeMs = HST_FADE_MS;   // #700: a property, so that a test can shorten the time
HST.on = () => hostMode() && HST.ready;
HST.rows = () => (HST.st && HST.st.rows) || [];
HST.docText = () => (HST.st && HST.st.doc && HST.st.doc.text) || "";
HST.hasRows = () => HST.rows().length > 0;
HST.attention = () => HST.rows().filter(r => r.retry);

/* A new answer of the plugin (the command or the event). An older one (a lower number of the same document) is dropped. An answer with
   `error` keeps the last list and shows one line. */
HST.take = function (p) {
  if (!hostMode() || !p) return false;
  if (p.error) { HST.error = String(p.error); HST.paint(); HST.schedule(); return false; }   // S2: the poll goes on, a later answer brings the list back
  if (!p.doc || !Array.isArray(p.rows)) return false;
  if (p.doc_id === HST.doc && typeof p.gen === "number" && p.gen < HST.gen) return false;
  HST.absent = false;
  HST.doc = p.doc_id; HST.gen = typeof p.gen === "number" ? p.gen : HST.gen;
  const before = HST.st && HST.st.doc ? HST.st.doc.state : "";
  const beforeText = HST.st && HST.st.doc ? HST.st.doc.text : "";
  const sig = JSON.stringify(p.rows.map(r => [r.id, r.state])) + p.doc.state;   // N1: a change of any state starts the fast poll again
  if (sig !== HST.sig) { HST.sig = sig; HST.since = performance.now(); }
  HST.st = p; HST.error = "";
  // #637: a finished document with a NEW text (the hit count after an edit) is shown again for the fade time; else the quiet line hid the new count
  if (p.doc.state === "done" && (before !== "done" || p.doc.text !== beforeText)) HST.doneAt = performance.now();
  if (p.doc.state !== "done") HST.doneAt = 0;
  HST.paint(); HST.schedule();
  return true;
};

HST.reqMs = 5000;   // #593: a request that never answers ends after this long, so the poll goes on

HST.pull = function () {
  if (!hostMode() || typeof B.hostStates !== "function") return Promise.resolve(false);
  HST.pulls++;
  let timer;
  const limit = new Promise((_, no) => { timer = setTimeout(() => no({ timeout: true }), HST.reqMs); });
  // a host that does not answer the command (an older plugin, a bridge without it): the page keeps its own texts and shows no line
  const req = B.hostStates();
  let late = false;
  // N9: an answer that comes after the limit is still used (HST.take drops it when an older one); else a slow plugin would never update the page
  Promise.resolve(req).then(p => { if (late) HST.take(p); }, () => {});
  return Promise.race([req, limit]).then(p => { clearTimeout(timer); return HST.take(p); }, e => {
    clearTimeout(timer); late = !!(e && e.timeout);
    if (!HST.st && !(e && e.timeout)) { HST.absent = true; HST.paint(); }   // a slow plugin is not an absent one
    HST.schedule();   // S2: one rejected answer, or one that never came, does not end the poll
    return false;
  });
};

/* Asked again every second while a row is not done (the plugin decides; the page only asks). A finished document is not asked again:
   a change comes as the event. */
HST.schedule = function () {
  clearTimeout(HST.poll); HST.poll = null;
  const rows = HST.rows();
  const busy = rows.some(r => r.state !== "done") || rows.length === 0 || !!HST.error;
  // N1: 1 s while something is in progress, and for the first 30 s of any state; then 5 s while the rows are empty, offline or failed
  const working = rows.some(r => ["waiting", "asking", "reading", "analysing"].includes(r.state));
  const slow = !working && performance.now() - HST.since > HST_SLOW_AFTER_MS;
  if (HST.ready && busy && !HST.absent) HST.poll = setTimeout(() => HST.pull(), slow ? HST_SLOW_MS : HST_POLL_MS);
};

HST.ensureLine = function () {
  if (HST.line && HST.line.isConnected) return HST.line;
  const bar = document.getElementById("statusbar");   // #689: the document line is a text of the status bar, not a row of its own
  if (!bar) return null;
  const el = document.createElement("div");
  el.id = "hstLine"; el.className = "hstLine";
  el.setAttribute("role", "status"); el.setAttribute("aria-live", "polite"); el.setAttribute("aria-atomic", "true");
  const text = document.createElement("span"); text.className = "hstText"; el.appendChild(text);
  bar.insertBefore(el, bar.querySelector("#infoLine") || bar.querySelector(".spacer") || null);
  HST.line = el;
  return el;
};

HST.retry = function (ids) {
  HST.since = performance.now();   // N1: a user action starts the fast poll again
  if (!hostMode() || typeof B.hostRetry !== "function" || !ids.length) return Promise.resolve(null);
  return B.hostRetry(ids).then(r => {
    const refused = (r && r.refused) || [];
    if (refused.length) setMsg(refused[0].reason || "The plugin is still working on this track.");
    return HST.pull().then(() => r);
  }, e => { setMsg(`Retry did not reach the plugin: ${errText(e)}`, "error"); return null; });
};

/* The strip or the button text is replaced only when it changed, so a screen reader hears a change once. */
function hstSet(el, text) {
  if (el.textContent !== text) { el.textContent = text; HST.writes++; }
}

HST.paintLine = function () {
  const el = HST.ensureLine();
  if (!el) return;
  const t = el.querySelector(".hstText");
  const d = HST.st && HST.st.doc;
  const text = HST.error ? HST.error : d ? d.text : "Checking the tracks of your DAW…";
  if (HST.fault === "first-announce") { t.textContent = text; HST.writes++; HST.lineWrites++; }   // the fault run: written at every poll
  else if (t.textContent !== text) { hstSet(t, text); HST.lineWrites++; }
  el.dataset.state = HST.error ? "error" : d ? d.state : "unknown";
  t.title = text;   // #943: in a narrow editor the line is an icon; this is its sentence
  // #1009: a job of the service (after a restore: the candidates of the restored tracks) locks the hits while the rows are all done:
  // the line does not say "ready" beside the progress text of that job; at its end it says so again, for the fade time
  const held = !!d && d.state === "done" && analysisRunning && !HST.error;
  if (HST.held && !held && d && d.state === "done") HST.doneAt = performance.now();
  HST.held = held;
  const quiet = held || (d && d.state === "done" && HST.doneAt && performance.now() - HST.doneAt > HST.fadeMs);
  // #700: a finished document is not asked again, so no paint came after the fade time and the line stayed (hand check 2026-12-14): the paint is timed
  clearTimeout(HST.fadeT); HST.fadeT = null;
  if (d && d.state === "done" && HST.doneAt && !quiet && !HST.error) HST.fadeT = setTimeout(() => HST.paintLine(), Math.max(0, HST.fadeMs - (performance.now() - HST.doneAt)) + 20);
  el.classList.toggle("hstQuiet", !!quiet || (HST.absent && !HST.st));
  let all = el.querySelector(".hstRetryAll");
  const need = HST.attention();
  if (need.length > 1 && !HST.error) {
    if (!all) {
      all = document.createElement("button"); all.type = "button"; all.className = "btn mini hstRetryAll"; all.textContent = "Retry all";
      all.onclick = () => HST.retry(HST.attention().map(r => r.id));
      el.appendChild(all);
    }
  } else if (all) {
    const had = document.activeElement === all;
    all.remove();
    if (had) { el.tabIndex = -1; el.focus({ preventScroll: true }); }   // N2
  }
};

/* The DOM row of a state row: the first source with a project track that is not merged into another row. */
HST.trackRow = function (r) {
  for (const k of r.srcs || []) {
    const el = document.querySelector(`#lanesScroll .track[data-name="${CSS.escape(k)}"]`);
    if (el && !el.classList.contains("hostMerged")) return el;
  }
  return null;
};

HST.stripText = function (r) { return r.text; };

HST.makeRetry = function (r) {
  const b = document.createElement("button");
  b.type = "button"; b.className = "btn mini hstRetry"; b.textContent = "Retry";
  b.setAttribute("aria-label", `Retry ${r.name}`);
  b.onclick = ev => { ev.stopPropagation(); HST.retry([r.id]); };
  return b;
};

/* #751: the strip in a row header shows the state as an icon (the sentence is its tooltip and, hidden, its text for a screen reader);
   a card in the lanes has room and keeps its sentence. */
const HST_I = (d, extra = "") => `<svg viewBox="0 0 14 14" width="14" height="14" aria-hidden="true"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.4"${extra}/>${d}</svg>`;
const HST_ICONS = {
  waiting: HST_I('<path d="M7 4v3.2l2 1.2" fill="none" stroke="currentColor" stroke-width="1.4"/>'),
  asking: HST_I('<path d="M7 4v3.2l2 1.2" fill="none" stroke="currentColor" stroke-width="1.4"/>'),
  reading: HST_I("", ' stroke-dasharray="20 15" class="spin"'),
  analysing: HST_I("", ' stroke-dasharray="20 15" class="spin"'),
  failed: HST_I('<path d="M7 4v3.6" stroke="currentColor" stroke-width="1.4"/><circle cx="7" cy="9.8" r=".9" fill="currentColor"/>'),
  offline: HST_I('<path d="M3.8 10.2l6.4-6.4" stroke="currentColor" stroke-width="1.4"/>'),
  done: HST_I('<path d="M4.3 7.2l2 2 3.5-4" fill="none" stroke="currentColor" stroke-width="1.4"/>'),
};
HST.icon = function (el, r) {
  let i = el.querySelector(":scope > .hstIcon");
  if (window.__hstIconFault) { if (i) i.remove(); return; }   // the fault run of the tests: no icon
  if (!i) { i = document.createElement("span"); i.className = "hstIcon"; i.setAttribute("aria-hidden", "true"); el.prepend(i); }
  if (i.dataset.state !== r.state) { i.dataset.state = r.state; i.innerHTML = HST_ICONS[r.state] || HST_ICONS.waiting; }
};

/* One state element (a strip or a card) for a row: the text, and Retry for a failed or offline row. */
HST.fill = function (el, r) {
  el.dataset.state = r.state; el.dataset.row = r.id;
  let t = el.querySelector(".hstRowText");
  if (!t) { t = document.createElement("span"); t.className = "hstRowText"; el.prepend(t); }
  hstSet(t, HST.stripText(r));
  if (el.classList.contains("hostState")) HST.icon(el, r);
  let b = el.querySelector(".hstRetry");
  if (r.retry && !b) el.appendChild(HST.makeRetry(r));
  else if (!r.retry && b) {
    // N2: the button that has the focus goes: the focus stays in the row strip, never falls to the body
    const had = document.activeElement === b;
    b.remove();
    if (had) { el.tabIndex = -1; el.focus({ preventScroll: true }); }
  }
  el.title = r.tip || r.text;   // #689: the strip says it short; the long explanation is the tooltip
};

HST.paintRows = function () {
  const scroll = document.getElementById("lanesScroll");
  if (!scroll) return;
  const keep = new Set();
  let cards = scroll.querySelector(":scope > .hstCards");
  for (const r of HST.rows()) {
    const row = HST.trackRow(r);
    if (row) {
      // R5: a strip only for a row that is not done, or that has no hits
      const want = r.state !== "done" || r.hits === 0;
      // #593: a track that sits in two DAW track rows has one DOM row and two state rows: one strip per state row, each with its own name and Retry
      let s = [...row.querySelectorAll(".thead .hostState")].find(e => e.dataset.row === r.id);
      if (want) {
        if (!s) { s = document.createElement("div"); s.className = "hostState"; row.querySelector(".thead").appendChild(s); }
        HST.fill(s, r); keep.add(s);
      }
      continue;
    }
    // no project track yet: a card in the lanes
    if (!cards) { cards = document.createElement("div"); cards.className = "hstCards"; scroll.appendChild(cards); }
    let c = cards.querySelector(`.hostCard[data-row="${CSS.escape(r.id)}"]`);
    if (!c) { c = document.createElement("div"); c.className = "hostCard"; cards.appendChild(c); }
    HST.fill(c, r); keep.add(c);
  }
  document.querySelectorAll("#lanesScroll .hostState, #lanesScroll .hostCard").forEach(e => {
    if (keep.has(e)) return;
    const had = e.contains(document.activeElement);
    e.remove();
    if (had) { const l = HST.ensureLine(); if (l) { l.tabIndex = -1; l.focus({ preventScroll: true }); } }   // N2
  });
  if (cards && !cards.children.length) cards.remove();
  // the cards come in the order of the DAW
  if (cards) { const order = HST.rows().map(r => r.id); [...cards.children].sort((a, b) => order.indexOf(a.dataset.row) - order.indexOf(b.dataset.row)).forEach(c => cards.appendChild(c)); }
  HT.fill();   // #974: a state strip that goes can leave a lowered row as high as it was, so no size change tells the geometry
};

/* #872: a cloned clip (a second audio modification of one source) shares the hits, the hit edits and the Learn marks of its original. The
   plugin counts the live modifications per source (row.mods, sent from 2 on); the header of the track shows ONE small icon and the tooltip
   says how many clips share. No text in the row, no control. The first hit edit or Forget This on such a track names the effect in the
   status line ("applies to 2 clips"); it says so once per track until the sharing ends. Host mode only: with the mode off nothing runs. */
const HST_SHARED_ICON = '<svg viewBox="0 0 14 14" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><rect x="1.8" y="1.8" width="7" height="7" rx="1.4"/><rect x="5.2" y="5.2" width="7" height="7" rx="1.4" fill="var(--panel)"/></svg>';
HST.told = new Set();
HST.sharedOf = function (name) {   // how many clips share the hits of the track `name`: 0 or 1 = none
  if (!hostMode() || window.__hstSharedFault) return 0;
  return HST.rows().reduce((m, r) => ((r.srcs || []).includes(name) && Number.isFinite(r.mods) ? Math.max(m, r.mods) : m), 0);
};
HST.sharedTip = n => `shared with ${n} clips`;
HST.sharedTell = function (name) {   // the status-line clause for the first edit of a shared track; "" when none or told
  const n = HST.sharedOf(name);
  if (n < 2 || HST.told.has(name)) return "";
  HST.told.add(name);
  return `applies to ${n} clips`;
};
HST.paintShared = function () {
  const want = new Map();
  for (const r of HST.rows()) {
    const row = HST.trackRow(r);
    if (row && Number.isFinite(r.mods) && r.mods >= 2) want.set(row, Math.max(want.get(row) || 0, r.mods));
  }
  for (const row of document.querySelectorAll("#lanesScroll .track")) {
    const tn = row.querySelector(".tname");
    if (!tn) continue;
    let el = tn.querySelector(".hostShared");
    const n = window.__hstSharedFault ? 0 : want.get(row) || 0;
    if (!n) { if (el) el.remove(); HST.told.delete(row.dataset.name); continue; }
    if (!el) {
      el = document.createElement("span"); el.className = "hostShared"; el.innerHTML = HST_SHARED_ICON;
      el.setAttribute("role", "img");
      tn.appendChild(el);
    }
    const tip = HST.sharedTip(n);
    if (el.title !== tip) { el.title = tip; el.setAttribute("aria-label", tip); }
  }
};

/* #935: another DAW process holds the cache of this project, so the plugin works on a copy of its own (`copy` of the states
   answer). One short note in the status bar; the tooltip says what it means. */
const HST_COPY_TEXT = "Separate copy: open in another DAW";
const HST_COPY_TIP = "Another DAW process has this project open. This window works on a separate copy, so neither one changes or deletes the audio files of the other.";
HST.paintCopy = function () {
  let el = document.getElementById("hostCopyNote");
  const bar = document.getElementById("statusbar");
  if (!bar || !(HST.st && HST.st.copy)) { if (el) el.remove(); return; }
  if (el) return;
  el = document.createElement("span"); el.id = "hostCopyNote"; el.setAttribute("role", "status");
  el.textContent = HST_COPY_TEXT; el.title = HST_COPY_TIP;
  bar.insertBefore(el, bar.querySelector("#infoLine"));
};

HST.paint = function () {
  if (!hostMode() || !HST.ready) return;
  HST.paintLine(); HST.paintCopy(); HST.paintRows(); HST.paintShared();
  const e = document.querySelector("#lanesScroll .empty-state.hostEmpty");
  if (e) hostEmptyRefresh();
};

HST.init = function () {
  if (!hostMode() || HST.ready) return;
  HST.ready = true; HST.since = performance.now();
  if (B.listen) B.listen("plugin-states", p => HST.take(p)).catch(() => {});
  HST.paintLine();
  HST.pull();
};

function hostStateInit() { HST.init(); }
