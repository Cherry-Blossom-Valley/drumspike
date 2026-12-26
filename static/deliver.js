/* Drum Spike - the handles that deliver the files to the DAW (DAW plugin M1c3, #576)
   In a DAW the plugin makes the MIDI and spike files of every DAW track in the background (plugins/ara/src/prepare.rs). This file shows them as
   drag handles (#673): three icon handles in the header of a row (MIDI, Spike, Audio spike), and ONE handle in the toolbar with a menu for the kind
   (MIDI, Merged MIDI, Spikes, Audio spikes). The page shows no state text: the state is a dot, a colour or a border; the whole text is in the tooltip
   and the aria-label. The drop hint is a banner that shows only while the user presses a ready handle and drags.
   A handle is in one state: ready (count), preparing, error: reason, or "press to prepare" (a spike kind before its first use). Only a ready
   handle drags. The plugin gives the states as the shell command plugin_deliver_state and the page event plugin-deliver.
   Everything here is behind hostMode(): with the mode off nothing runs, no element is made, nothing is focusable (the standalone page is the page of today).
   The design is docs/design/daw-plugin/m1c3-one-drag.md. */
"use strict";

const DLV = {
  st: null,          // the last payload of the plugin: {gen, rows: [{id, name, srcs, midi, spike, audio}], merged, used, hint}
  ready: false,
  poll: null,        // the timer that asks again while a handle is preparing (the page never shows a dead "preparing…")
  menuFor: null,
};
const DLV_KINDS = [["midi", "MIDI"], ["spike", "Spike"], ["audio", "Audio spike"]];   // key, full label (tooltip, menu, screen reader)
/* #673: the kinds of the one handle in the toolbar: key, the short name that the handle shows. */
const DLV_TOP = [["midi", "MIDI"], ["merged", "Merged MIDI"], ["spike", "Spikes"], ["audio", "Audio spikes"]];
const DLV_KEY = "dsHostDeliverKind";   // the choice of the kind, kept in the page storage like the other host choices (dsHostFollowSel)
const DLV_BANNER = "Drop at the session start";
const DLV_DROP_ICON = '<svg viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2 2v10M12 7H5M8.5 3.5L5 7l3.5 3.5"/></svg>';
/* #592: the icons of the three kinds in a row header (inline SVG, no image files): a note, one spike on a line, a waveform. */
const DLV_ICONS = {
  midi: '<path d="M5 11.2V3l6-1.4v8.2"/><ellipse cx="3.6" cy="11.2" rx="1.6" ry="1.2" fill="currentColor"/><ellipse cx="9.6" cy="9.8" rx="1.6" ry="1.2" fill="currentColor"/>',
  spike: '<path d="M1 11.5h5l1-9.5 1 9.5h5"/>',
  audio: '<path d="M1.5 6v2M4 4v6M6.5 2v10M9 4.5v5M11.5 3v8M13.5 6v2"/>',
};
const DLV_SVG = d => `<svg viewBox="0 0 15 14" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">${d}</svg>`;
const DLV_GRIP = '<svg viewBox="0 0 10 14" fill="currentColor"><circle cx="3" cy="3" r="1.1"/><circle cx="7" cy="3" r="1.1"/><circle cx="3" cy="7" r="1.1"/><circle cx="7" cy="7" r="1.1"/><circle cx="3" cy="11" r="1.1"/><circle cx="7" cy="11" r="1.1"/></svg>';
const DLV_CHEV = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 3.5l3 3 3-3"/></svg>';
/* R12 (#589): the files start at song position 0, so a drop at the clip puts every note late. The sentence is the same in the toolbar, the tooltips, the message of a
   drag, the dialog and the plugin's payload (plugins/ara/src/prepare.rs, `hint`): one text. */
const DLV_HINT = "Drop at the start of the session, not at the clip";
const DLV_LATE = "If the notes are late, move the clip to the start of the session";
const DLV_TEMPO = "If your DAW asks about the tempo of this MIDI, choose the current tempo map.";

DLV.fault = "";   // the fault run of the check (leak: the handles show without the mode); never set by the page itself
DLV.live = () => hostMode() || DLV.fault === "leak";
DLV.on = () => DLV.live() && DLV.ready;

/* The state of a list of states: error, then preparing, then press to prepare, then ready (the count adds up); none when no row has hits. */
DLV.agg = function (list) {
  const live = list.filter(s => s && s.state !== "none");
  if (!live.length) return { state: "none", n: 0, why: "no hits" };
  const bad = live.find(s => s.state === "error");
  if (bad) return { state: "error", n: 0, why: bad.why };
  if (live.some(s => s.state === "preparing")) return { state: "preparing", n: 0, why: "" };
  if (live.some(s => s.state === "off")) return { state: "off", n: 0, why: "press to prepare" };
  return { state: "ready", n: live.reduce((a, s) => a + s.n, 0), why: "" };
};
/* #644 finding 6: "ready 1" did not say what is ready. A ready handle says how many files are ready: "1 file ready", "3 files ready". */
DLV.ready1 = n => `${n} ${n === 1 ? "file" : "files"} ready`;
DLV.text = function (s) {
  if (s.state === "ready") return DLV.ready1(s.n);
  if (s.state === "preparing") return "preparing…";
  if (s.state === "off") return "press to prepare";
  if (s.state === "none") return "no hits";
  const w = `error: ${s.why || "could not be prepared"}`;
  return w.length > 40 ? w.slice(0, 37) + "…" : w;
};
DLV.title = function (label, s, extra) {   // no word "file" or "folder" in what the user reads (the host page test of the visible words)
  const why = s.state === "error" ? `error: ${s.why}. Press to try again` : s.state === "none" ? "no hits" : s.state === "off" ? "press to prepare (a press starts it)" : s.state === "preparing" ? "preparing: made in the background" : `${DLV.ready1(s.n)}. Drag it into your DAW with the mouse. Keyboard: use Export… (Cmd+E)`;
  return `${label}: ${why}. ${DLV_HINT}.${extra ? " " + extra : ""}`;
};

/* The rows of the plugin, for the DOM row `name`: the entry of the row that the DOM row draws (its home source), or null. */
DLV.rowFor = function (name) {
  if (!DLV.st) return null;
  if (typeof HT !== "undefined" && HT.on() && HT.merged.has(name)) return null;
  const e = typeof HT !== "undefined" && HT.on() && HT.homeOf.get(name);
  if (e) return DLV.st.rows.find(r => r.id === e.id) || null;
  return DLV.st.rows.find(r => r.srcs[0] === name) || null;
};

/* A press on an element that is a drag source: a press and a move of 4 px on a READY element starts the drag (the plugin checks the hits and gives the
   items); a press with no move on an element that says "press to prepare" or "error" runs `act` (the first use of a spike kind, or a new try).
   The listeners on the document live from the press to the mouse up, the start of the drag or the loss of the window focus, and nowhere else. */
DLV.arm = function (el, get, items, act) {
  el.addEventListener("mousedown", ev => {
    if (ev.button !== 0) return;
    ev.preventDefault(); ev.stopPropagation();
    const s = get(), x0 = ev.clientX, y0 = ev.clientY;
    if (s.state === "ready") { DLV.banner(true); }   // #673: the drop hint shows from the press on a ready handle until the end of the drag
    const off = () => { document.removeEventListener("mousemove", mv, true); document.removeEventListener("mouseup", up, true); window.removeEventListener("blur", blur); };
    const mv = e => { if (Math.hypot(e.clientX - x0, e.clientY - y0) > 4) { off(); if (s.state === "ready") { DLV.closeMenu(); DLV.drag(items()); } } };
    const blur = () => { off(); DLV.banner(false); };
    const up = () => { off(); DLV.banner(false); if (s.state === "off" || s.state === "error") { DLV.closeMenu(); act(); } };
    document.addEventListener("mousemove", mv, true); document.addEventListener("mouseup", up, true); window.addEventListener("blur", blur);
  });
};
/* The banner of the drop: an overlay (it moves no lane) that shows only while a ready handle is pressed or dragged. At rest the page has no such element. */
DLV.banner = function (on) {
  if (on) DLV.cur = 0;   // #835: a new press: no drag is current until the plugin has numbered it, so a late end of an old drag cannot take this banner
  if (on && DLV.bannerOff) DLV.bannerOff();   // a new press ends the wait of the last drag (it removes the banner: look for it after)
  let b = document.getElementById("dlvDrop");
  if (!on) { if (b) b.remove(); return; }
  if (b) return;
  b = document.createElement("div"); b.id = "dlvDrop"; b.className = "dlvDrop"; b.setAttribute("role", "status");
  b.innerHTML = `<span class="dlvDropI" aria-hidden="true">${DLV_DROP_ICON}</span>`;
  const t = document.createElement("span"); t.textContent = DLV_BANNER; b.appendChild(t);
  const tb = document.getElementById("topbar");
  b.style.top = (tb ? Math.round(tb.getBoundingClientRect().bottom) + 6 : 40) + "px";
  document.body.appendChild(b);
};
/* #679: the end of the banner after a drag. The drag call answers when the system drag STARTS (the plugin) or when it ends (the app): the page
   cannot see the drop. The banner stays until the pointer is back in the page with no button down, Escape, or 30 s. */
DLV.BANNER_MS = 30000;
DLV.bannerEnd = function () {
  if (DLV.bannerOff) DLV.bannerOff();
  if (!document.getElementById("dlvDrop")) return;
  const off = () => { document.removeEventListener("mousemove", mv, true); document.removeEventListener("keydown", key, true); clearTimeout(t); DLV.bannerOff = null; DLV.banner(false); };
  const mv = e => { if (!e.buttons) off(); };
  const key = e => { if (e.key === "Escape") off(); };
  const t = setTimeout(off, DLV.BANNER_MS);
  DLV.bannerOff = off;
  document.addEventListener("mousemove", mv, true); document.addEventListener("keydown", key, true);
};
/* #835: the end of a system drag, from the plugin (the page event plugin-drag-end: {drag, result}; result "dropped" or "cancelled"). The plugin sees the
   end of the drag session, the page cannot. The drags are numbered: the end of an old drag only goes into DLV.ends and never touches the banner of
   the drag that is current. An end that came BEFORE the answer of its drag call (a fast drop) is applied when the answer gives the number. The pointer,
   Escape and the 30 s limit of `bannerEnd` stay as the fallback (the standalone app has no such event). A "test" result (a gate run, no drop) ends nothing. */
DLV.cur = 0;
DLV.ends = new Map();   // drag number -> result, the last 16
DLV.dragEnd = function (p) {
  if (!p || typeof p !== "object" || !Number.isFinite(p.drag) || typeof p.result !== "string") return false;
  DLV.ends.set(p.drag, p.result);
  while (DLV.ends.size > 16) DLV.ends.delete(DLV.ends.keys().next().value);
  if (p.drag !== DLV.cur) return false;
  return DLV.dragEnded(p.result);
};
/* The current drag ended with `result`: the banner goes (the wait of `bannerEnd` with it), a cancelled drag says so and no "Dragged" text stays. */
DLV.dragEnded = function (result) {
  if (result !== "dropped" && result !== "cancelled") return false;
  if (DLV.bannerOff) DLV.bannerOff();
  DLV.banner(false);
  if (result === "cancelled") setMsg("Drag cancelled");
  return true;
};
/* Keyboard: Enter or Space on an element runs the press (prepare, try again); a drag is mouse only. */
DLV.keys = function (el, get, act) {
  el.addEventListener("keydown", ev => {
    if (ev.key !== "Enter" && ev.key !== " ") return;
    ev.preventDefault(); ev.stopPropagation();
    const s = get();
    if (s.state === "off" || s.state === "error") act();
    else if (s.state === "ready") setMsg("A drag needs the mouse. Keyboard: use Export… (Cmd+E) in the menu");
  });
};
/* `wants`: [{kind, row?}] that a press starts: the first use of the spike kinds, or a new try of what failed. */
DLV.act = wants => () => { wants.forEach(w => DLV.want(w.kind, w.row)); };

/* One handle element of a row header (#673): the icon of its kind and a state dot, no text. `get()` gives its state; `items()` the items of a drag; `wants` what a press starts.
   The state is the colour of the icon, the border and the dot (ready: accent and a filled dot; preparing: a ring; press to prepare: a dashed border; error: red). */
DLV.dot = () => { const d = document.createElement("span"); d.className = "dlvD"; d.setAttribute("aria-hidden", "true"); return d; };
DLV.handle = function (label, kind, get, items, extra, wants, icon) {
  const h = document.createElement("div");
  h.className = "dlvH"; h.dataset.kind = kind; h.draggable = false;
  h.setAttribute("role", "button"); h.tabIndex = 0;
  const ic = document.createElement("span"); ic.className = "dlvI"; ic.setAttribute("aria-hidden", "true");
  ic.innerHTML = DLV_SVG(DLV_ICONS[icon || kind] || "");
  h.append(ic, DLV.dot()); h.classList.add("dlvTile");
  h._paint = () => {
    const s = get();
    h.dataset.state = s.state; h.title = DLV.title(label, s, extra);
    h.setAttribute("aria-label", `${label}, ${s.state === "error" ? "error, press to retry" : DLV.text(s)}`);
  };
  const act = DLV.act(wants || [{ kind }]);
  DLV.arm(h, get, items, act);
  DLV.keys(h, get, act);
  return h;
};

DLV.want = async function (kind, row) {
  try { DLV.take(await B.deliverWant(kind, row)); } catch (e) { setMsg(`could not start the preparation: ${errText(e)}`, "error"); }
};

/* The drag: the plugin checks that every item is ready for the CURRENT hits; a refused take is not an error of the user (the state says
   why and the page asks again by itself). The files exist already: nothing is made at the press. */
DLV.drag = async function (items) {
  if (!items.length) { DLV.banner(false); return; }
  let files;
  try { files = (await B.deliverTake(items)).files; }
  catch (e) { DLV.banner(false); setMsg(`drag refused: ${errText(e)}`, "error"); DLV.pull(); return; }
  return DLV.dragFiles(files);
};
/* The drag of files that are taken. The banner outlives the answer of the drag call (#679): see `DLV.bannerEnd`. */
DLV.dragFiles = function (files) {
  const n = `${files.length} item${files.length === 1 ? "" : "s"}`;
  setMsg(`Dragging ${n}: ${DLV_HINT.charAt(0).toLowerCase() + DLV_HINT.slice(1)}`);   // R12: the hint shows at the START of the drag, before the system drag runs
  DLV.cur = 0;
  return B.dragFiles(files).then(r => {
    // the plugin numbers the drag (#835); the app answers when the drag is over and gives no number
    DLV.cur = r && Number.isFinite(r.drag) ? r.drag : 0;
    const end = DLV.cur && DLV.ends.get(DLV.cur);
    if (end === "cancelled") { DLV.dragEnded(end); return "ok"; }   // the drag ended before its answer came: no "Dragged" text for a cancelled drag
    if (end === "dropped") DLV.dragEnded(end); else DLV.bannerEnd();
    setMsg(`Dragged ${n}. ${DLV_LATE}`); return "ok";
  })
    .catch(e => { DLV.banner(false); setMsg(`drag failed: ${errText(e)}`, "error"); return String(e && e.message || e); });
};

/* A small menu of handles (the collapsed header, the narrow toolbar). An entry is a drag source itself: a press and a move on a ready entry starts the
   drag, a press on "press to prepare" or "error" starts the work. Its listeners on the document are removed when the menu closes. */
DLV.closeMenu = function () {
  const m = document.getElementById("dlvMenu");
  if (DLV.menuOff) { DLV.menuOff(); DLV.menuOff = null; }
  if (m) m.remove();
};
DLV.menu = function (anchor, entries) {
  DLV.closeMenu();
  const m = document.createElement("div"); m.id = "dlvMenu"; m.className = "dlvMenu"; m.setAttribute("role", "menu");
  for (const en of entries) {
    const it = document.createElement("div"); it.className = "dlvItem"; it.setAttribute("role", "menuitem"); it.tabIndex = 0;
    const s = en.get();
    it.dataset.state = s.state; it.dataset.kind = en.kind;
    it.textContent = `${en.label}: ${DLV.text(s)}`;
    it.setAttribute("aria-label", `${en.label}, ${s.state === "error" ? "error, press to retry" : DLV.text(s)}`);
    it.title = DLV.title(en.label, s, "");
    const act = DLV.act(en.wants);
    DLV.arm(it, en.get, en.items, act);
    DLV.keys(it, en.get, () => { DLV.closeMenu(); act(); });
    m.appendChild(it);
  }
  document.body.appendChild(m);
  const b = anchor.getBoundingClientRect();
  m.style.left = Math.max(0, Math.min(b.left, innerWidth - m.offsetWidth)) + "px";
  m.style.top = Math.max(0, Math.min(b.bottom, innerHeight - m.offsetHeight)) + "px";
  const away = ev => { if (!m.contains(ev.target) && ev.target !== anchor) DLV.closeMenu(); };
  const esc = ev => { if (ev.key === "Escape") DLV.closeMenu(); };
  document.addEventListener("mousedown", away, true); document.addEventListener("keydown", esc, true);
  DLV.menuOff = () => { document.removeEventListener("mousedown", away, true); document.removeEventListener("keydown", esc, true); };
  const first = m.querySelector(".dlvItem"); if (first) first.focus();
};

DLV.rowItems = (row, kinds) => kinds.map(k => ({ row: row.id, kind: k }));
DLV.rowsOf = () => (DLV.st ? DLV.st.rows : []);
/* Only a low row has no room for the icons (they stand under the name and the count). A narrow header is found by measuring (DLV.paint). */
DLV.collapsed = function () {
  const lanes = document.getElementById("lanesScroll");
  return !!(lanes && lanes.dataset.height === "small");
};

/* The strip of one row header: three icon handles; when they do not fit, one icon handle and a menu of the three.
   #836: the form is not decided once. A rebuild of the rows measures the strips while loadProject is still running (the saved row heights, and with them
   the room that the role drawing leaves, come after its awaits), so the first form can be the wrong one for the final layout. The strip is therefore
   watched (DLV.watch, a ResizeObserver): when its box changes, DLV.fit gives it the form that fits now, in place (the same element, so the box stays). */
DLV.strip = function (rowEl, name, narrow) {
  const th = rowEl.querySelector(".thead");
  let old = th.querySelector(".tdel"); if (old) old.remove();
  if (!DLV.rowFor(name)) return;
  const strip = document.createElement("div"); strip.className = "tdel";
  DLV.fill(strip, name, narrow);
  th.appendChild(strip);
  strip._hs.forEach(h => h._paint());
  return strip;
};
/* Fill `strip` (empty or not) with the handles of the row `name`: three handles, or the one handle and the menu button. */
DLV.fill = function (strip, name, narrow) {
  const row = DLV.rowFor(name);
  strip.textContent = ""; strip.classList.remove("collapsed");
  if (!row) { strip._hs = []; strip._form = "none"; return strip; }
  const cur = () => DLV.rowFor(name) || row;
  const get = k => () => { const r = DLV.rowFor(name); return r ? r[k] : { state: "none", n: 0, why: "" }; };
  const hs = DLV_KINDS.map(([k, label]) => DLV.handle(label, k, get(k), () => DLV.rowItems(cur(), [k]), k === "midi" ? DLV_TEMPO : "", [{ kind: k, row: row.id }]));
  if (narrow || DLV.collapsed()) {
    // one handle (the first kind that is ready, MIDI then Spike) and a small menu with the three; no visible text
    const pick = () => ["midi", "spike", "audio"].find(k => cur()[k].state === "ready") || "midi";
    const one = DLV.handle("Drag", "one", () => cur()[pick()], () => DLV.rowItems(cur(), [pick()]), "", [{ kind: "midi", row: row.id }], "midi");
    one._icon = one.querySelector(".dlvI");
    const paint = one._paint;
    one._paint = () => { one._icon.innerHTML = DLV_SVG(DLV_ICONS[pick()]); paint(); };
    const more = document.createElement("button"); more.className = "dlvM"; more.type = "button";
    more.title = "The three kinds of this DAW track"; more.setAttribute("aria-label", "The three kinds of this DAW track"); more.setAttribute("aria-haspopup", "menu");
    more.innerHTML = DLV_CHEV;
    more.onclick = ev => {
      const r = cur();
      DLV.menu(more, DLV_KINDS.map(([k, label]) => ({ kind: k, label, get: () => cur()[k], items: () => DLV.rowItems(cur(), [k]), wants: [{ kind: k, row: r.id }] })));
      ev.stopPropagation();
    };
    strip.classList.add("collapsed");
    strip.append(one, more); strip._hs = [one]; strip._form = "one";
  } else { strip.append(...hs); strip._hs = hs; strip._form = "three"; }
  return strip;
};
/* The form that fits the strip as it is laid out NOW: the three handles when their width fits the box, else one handle and the menu. A strip that
   was too narrow for the three remembers the width that they need (`_need`), so a wider box gives them back without a second guess. */
DLV.fit = function (strip) {
  const rowEl = strip.closest(".track"), name = rowEl && rowEl.dataset.name;
  if (!name || !DLV.rowFor(name)) return false;
  const was = strip._form;
  if (DLV.collapsed()) { if (was !== "one") DLV.fill(strip, name, true); }
  else if (!(was === "one" && strip._need && strip.clientWidth < strip._need)) {
    if (was !== "three") DLV.fill(strip, name, false);
    if (strip.scrollWidth > strip.clientWidth + 1) { strip._need = strip.scrollWidth; DLV.fill(strip, name, true); }
  }
  if (strip._form !== was) strip._hs.forEach(h => h._paint());
  return strip._form !== was;
};
DLV.watch = function () {
  if (typeof ResizeObserver !== "function") return;
  if (!DLV.ro) {
    DLV.ro = new ResizeObserver(entries => {
      for (const en of entries) {
        const s = en.target, w = Math.round(en.contentRect.width);
        if (!s.isConnected || s._w === w) continue;   // the first notice of a strip, or a change of its height only: nothing to decide
        s._w = w;
        DLV.fit(s);
      }
    });
  }
  DLV.ro.disconnect();
  document.querySelectorAll("#lanesScroll .tdel").forEach(s => { s._w = Math.round(s.getBoundingClientRect().width); DLV.ro.observe(s); });
};

/* The toolbar (#673): ONE handle with the name of the chosen kind, a state dot and a chevron that opens the menu of the kinds. */
DLV.kind = function () {
  let k = DLV.pick;
  if (!k) { try { k = window.localStorage.getItem(DLV_KEY); } catch (e) { /* no storage: the choice lasts for this page */ } }
  if (!DLV_TOP.some(([x]) => x === k)) k = "midi";
  if (k === "merged" && DLV.rowsOf().length < 2) k = "midi";   // #652: with one DAW track the merged MIDI is the file of MIDI
  return k;
};
DLV.setKind = function (k) {
  DLV.pick = k;
  try { window.localStorage.setItem(DLV_KEY, k); } catch (e) { /* no storage */ }
  DLV.repaint();
};
DLV.topDef = function (k) {
  const rows = () => DLV.rowsOf();
  const aggK = x => () => DLV.agg(rows().map(r => r[x]));
  const itemsK = x => () => rows().filter(r => r[x].state !== "none" && r[x].state !== "off").map(r => ({ row: r.id, kind: x }));
  const name = DLV_TOP.find(([x]) => x === k)[1];
  if (k === "merged") return { kind: k, name, label: `${name} for all DAW tracks`, get: () => (DLV.st ? DLV.st.merged : { state: "preparing", n: 0, why: "" }), items: () => [{ row: "", kind: "merged" }], extra: "One MIDI track with all drums. " + DLV_TEMPO, wants: [{ kind: "merged" }] };
  return { kind: k, name, label: `${name} for all DAW tracks`, get: aggK(k), items: itemsK(k), extra: k === "midi" ? DLV_TEMPO : "", wants: [{ kind: k }] };
};
DLV.bar = function () {
  let bar = document.getElementById("dlvBar"); if (bar) bar.remove();
  DLV.closeMenu();
  const anchor = document.getElementById("exportAllBtn");
  if (!anchor) return;
  bar = document.createElement("span"); bar.id = "dlvBar"; bar.className = "dlvBar";
  const def = () => DLV.topDef(DLV.kind());
  const h = document.createElement("div");
  h.className = "dlvH dlvTop"; h.draggable = false; h.setAttribute("role", "button"); h.tabIndex = 0;
  const g = document.createElement("span"); g.className = "dlvG"; g.setAttribute("aria-hidden", "true"); g.innerHTML = DLV_GRIP;
  const lb = document.createElement("span"); lb.className = "dlvL";
  h.append(g, lb, DLV.dot());
  const chev = document.createElement("button"); chev.className = "dlvC"; chev.type = "button"; chev.innerHTML = DLV_CHEV;
  chev.title = "Choose what the handle delivers"; chev.setAttribute("aria-label", "Choose what the handle delivers"); chev.setAttribute("aria-haspopup", "menu"); chev.setAttribute("aria-expanded", "false");
  h._paint = () => {
    const d = def(), s = d.get();
    h.dataset.kind = d.kind; h.dataset.state = s.state; lb.textContent = d.name;
    h.title = DLV.title(d.label, s, [d.extra, DLV.hintText()].filter(Boolean).join(" "));
    h.setAttribute("aria-label", `${d.label}, ${s.state === "error" ? "error, press to retry" : DLV.text(s)}`);
  };
  const live = () => def();
  DLV.arm(h, () => live().get(), () => live().items(), () => DLV.act(live().wants)());
  DLV.keys(h, () => live().get(), () => DLV.act(live().wants)());
  chev.onclick = ev => { DLV.kindMenu(chev); ev.stopPropagation(); };
  bar._hs = [h]; bar._chev = chev;
  bar.append(h, chev);
  anchor.after(bar);
};
/* The menu of the kinds: a choice, not a drag source. "Merged MIDI" is offered with two or more DAW tracks. */
DLV.kindMenu = function (anchor) {
  if (document.getElementById("dlvMenu")) { DLV.closeMenu(); anchor.setAttribute("aria-expanded", "false"); return; }
  DLV.closeMenu();
  const m = document.createElement("div"); m.id = "dlvMenu"; m.className = "dlvMenu dlvKinds"; m.setAttribute("role", "menu");
  const cur = DLV.kind();
  for (const [k, name] of DLV_TOP) {
    if (k === "merged" && DLV.rowsOf().length < 2) continue;
    const it = document.createElement("div"); it.className = "dlvKind"; it.setAttribute("role", "menuitemradio"); it.tabIndex = 0;
    it.dataset.kind = k; it.textContent = name; it.setAttribute("aria-checked", k === cur ? "true" : "false");
    const pick = () => { DLV.closeMenu(); anchor.setAttribute("aria-expanded", "false"); DLV.setKind(k); };
    it.addEventListener("click", pick);
    it.addEventListener("keydown", ev => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); ev.stopPropagation(); pick(); } });
    m.appendChild(it);
  }
  document.body.appendChild(m);
  anchor.setAttribute("aria-expanded", "true");
  const b = anchor.getBoundingClientRect();
  m.style.left = Math.max(0, Math.min(b.right - m.offsetWidth, innerWidth - m.offsetWidth)) + "px";
  m.style.top = Math.max(0, Math.min(b.bottom + 2, innerHeight - m.offsetHeight)) + "px";
  const away = ev => { if (!m.contains(ev.target) && !anchor.contains(ev.target)) { DLV.closeMenu(); anchor.setAttribute("aria-expanded", "false"); } };
  const esc = ev => { if (ev.key === "Escape") { DLV.closeMenu(); anchor.setAttribute("aria-expanded", "false"); anchor.focus(); } };
  document.addEventListener("mousedown", away, true); document.addEventListener("keydown", esc, true);
  DLV.menuOff = () => { document.removeEventListener("mousedown", away, true); document.removeEventListener("keydown", esc, true); };
  const first = m.querySelector(`.dlvKind[aria-checked="true"]`) || m.querySelector(".dlvKind"); if (first) first.focus();
};

/* The sentence about DAW tracks that have no handle in their header goes into the tooltip of the toolbar handle (#673). */
DLV.hintText = function () {
  const dropped = typeof HT !== "undefined" && HT.on() ? HT.dropped : 0;
  return dropped ? `${dropped} DAW track${dropped === 1 ? " has" : "s have"} no handle in the header: use the handle in the top bar` : "";
};

DLV.paint = function () {
  if (!DLV.live() || !DLV.ready) return;
  const made = [];
  document.querySelectorAll("#lanesScroll .track").forEach(el => { const s = DLV.strip(el, el.dataset.name); if (s && !s.classList.contains("collapsed")) made.push([el, s]); });
  // #592: the tiles have a fixed width, so only the width of the header decides the fit. A strip that is wider than its place (a narrow header)
  // becomes the one handle with the menu. All strips are made first and measured in one pass (one layout, not one per row).
  made.filter(([, s]) => s.scrollWidth > s.clientWidth + 1).forEach(([el, s]) => { s._need = s.scrollWidth; DLV.strip(el, el.dataset.name, true)._need = s._need; });
  DLV.watch();   // #836: the layout may still change (the rows get their saved heights after this): the strips look again when their box changes
  DLV.bar();
  DLV.repaint();
};
DLV.repaint = function () {
  document.querySelectorAll("#lanesScroll .tdel").forEach(s => (s._hs || []).forEach(h => h._paint()));
  const bar = document.getElementById("dlvBar");
  if (bar) (bar._hs || []).forEach(h => h._paint());
};

DLV.take = function (p) {
  if (!p || typeof p !== "object" || !Array.isArray(p.rows)) return false;
  if (DLV.st && Number.isFinite(p.gen) && p.gen < DLV.st.gen && p.gen !== 0) return false;
  const first = !DLV.st;
  const sig = r => r.map(x => `${x.id}:${x.srcs.join(",")}`).join("|");   // #940: the audio files of a row too (HT.take paints again for a new home row)
  const shape = !first && sig(DLV.st.rows) !== sig(p.rows);
  DLV.st = p;
  if (first || shape) DLV.paint(); else DLV.repaint();
  if (typeof EX !== "undefined" && EX.open && hostMode()) { exRender(); if (first || shape) exInfo(); }   // #589: the open dialog follows the states (the tiles; the replace count when the tracks change)
  DLV.schedule();
  return true;
};
/* A handle that is preparing is asked about again every 1.5 s: the page never shows a dead "preparing…" when an event got lost. */
DLV.schedule = function () {
  clearTimeout(DLV.poll); DLV.poll = null;
  const busy = DLV.st && (DLV.st.rows.some(r => ["midi", "spike", "audio"].some(k => r[k].state === "preparing")) || DLV.st.merged.state === "preparing");
  if (busy) DLV.poll = setTimeout(() => DLV.pull(), 1500);
};
DLV.pull = function () {
  if (!hostMode() || typeof B.deliverState !== "function") return Promise.resolve(false);
  return B.deliverState().then(p => DLV.take(p), () => false);
};
DLV.init = function () {
  if (!hostMode() || DLV.ready) return;
  DLV.ready = true;
  if (B.listen) B.listen("plugin-deliver", p => DLV.take(p)).catch(() => {});
  if (B.listen) B.listen("plugin-drag-end", p => DLV.dragEnd(p)).catch(() => {});   // #835
  const lanes = document.getElementById("lanesScroll");
  if (lanes) new MutationObserver(() => { if (!DLV.busyPaint) { DLV.busyPaint = true; queueMicrotask(() => { DLV.busyPaint = false; DLV.paint(); }); } }).observe(lanes, { childList: true });
  window.addEventListener("resize", () => DLV.paint());
  DLV.pull();
};
