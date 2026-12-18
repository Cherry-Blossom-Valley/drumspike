/* Drum Spike v2 — state (R17 step 1, #55)
   The state object S, the playhead accessor PH (P4-1), the global settings and the
   dirty-state flag. Plain script (no build step), loaded first. The e2e tests and shell.js
   read these as globals; S is on window from day one. The settings functions still call
   back into app.js globals (the shared global scope; the explicit init(deps) wiring comes
   with the later steps of the plan). */
"use strict";

/* ---------------- state ---------------- */
const S = {
  sid: localStorage.getItem("dsg_sid") || null,
  tracks: {},
  order: [],
  view: { t0: 0, t1: 10 },
  events: {},          // name -> [{t, v}]
  peaks: {}, peakErr: {},
  samplesCache: {},
  peakAmp: {},
  snap: true,          // playhead snaps to the nearest hit when clicked close (10px/30ms)
  selTrack: null,      // track context: header click → Tab navigates this track
  followMode: "smooth",// smooth | page | off
  followHold: false,   // user pan/zoom during playback pauses following until next play
  followResumeAt: null,// P4-wf10: an edit during playback suspended the follow; the song time at which it resumes
  sel: null,           // {track, index}
  loaded: 0,           // generation of the last finished loadProject (0 while one runs)
  playing: false,
  playStartPos: 0,
  playReturn: null,    // #207: the play-and-return key that started this play (the next Space or the same key stops and returns)
  muted: {}, solo: {}, clicks: {},
  follow: true,
  drag: null,
  theadW: 230,
  name: "", dirty: false,   // the open project's name and unsaved-changes flag (P0-8)
  exportAgain: false,   // P4-31: the project keeps an export shape (File > Export Again; greyed before the first)
  inspector: true,     // P3-14a: View > Show Inspector; an app setting (<home>/settings.json), read at boot
  ampZoom: 1,   // P3-20a: View > Waveform Zoom (1x to 64x), a display gain of the wave lanes; a view setting
  nudgeValue: "1smp",   // P3-20a: Edit > Nudge Value (1smp, 10smp, 100smp, 1ms, 10ms); a view setting
  rowH: {}, zoomTall: false,   // P4-27: wave lane heights of single rows (the Zoom Toggle), and the app setting zoom_toggle_tall
  trackHeight: "medium",   // P3-14c: View > Track Height (small, medium, large) of every track; an app setting, read at boot
  overviewOn: true,   // #169: View > Show Overview; the app setting overview, read at boot
  zoomOwn: [],   // #169: the engineer's zoom presets [{name, span}] (span in seconds); the app setting zoom_presets, read at boot
};
/* P4-1: S.playhead. While the compositor moves the playhead (block "compositor playhead"), it reads the position that
   the animation shows now, so every reader (follow, counters, tests, the self-test) sees the drawn playhead between the
   page's ticks. A write is a move by the user (ruler, lane click, Tab, Enter, a test): while playing, the next tick
   seeks the transport to it (P3-5b), and the write asks for that tick.
   P4-1b: while playing, a write of the value the playhead has (PH.v, or the last value the getter gave, PH.r) is no
   move: `S.playhead = Math.min(S.playhead, maxDur())` (loadProject) and the like must not seek. */
const PH = { v: 0, r: NaN, user: false };
Object.defineProperty(S, "playhead", { enumerable: true,
  get() { if ((CP.anim || SP.on) && !PH.user) return (PH.r = cpPos(performance.now())); PH.r = NaN; return PH.v; },   // P4-1b fix: PH.r only while the compositor moves it
  set(x) { if (S.playing && (x === PH.v || x === PH.r)) return; PH.v = x; PH.user = true; if (S.playing) requestFrame(); } });

/* ---------------- global settings ---------------- */
let _settings = null;
function SETTINGS() {
  if (!_settings) {
    let s = {};
    try { s = JSON.parse(localStorage.getItem("dsg_settings") || "{}"); } catch(e) {}
    const def = { click: { enabled: true, volume: 0.22,
      pitches: Object.assign({}, ROLE_DEFAULT_CLICK) } };
    s.click = Object.assign(def.click, s.click || {});
    s.click.pitches = Object.assign({}, def.click.pitches, s.click.pitches || {});
    s.ui = Object.assign({ infoLine: true, counter: "seconds", auditionTab: false, suspendFollowOnEdit: false, stopReturnToStart: false, tabMode: "active", training: false }, s.ui || {});   // P3-14b: the info line is shown; the main counter shows seconds; P4-wf10: Transport > Suspend Follow when Editing; #436: Transport > Stop Returns to Start; #175: Tab moves to active hits only
    if (!["samples", "barsbeats", "timecode"].includes(s.ui.counter)) s.ui.counter = "seconds";   // #149: Bars|Beats and Timecode counters too
    // one-time migration: the per-track 🔈 click became a global one — default it ON
    if (!localStorage.getItem("dsg_settings_v2")) {
      s.click.enabled = true;
      localStorage.setItem("dsg_settings_v2", "1");
    }
    _settings = s;
  }
  return _settings;
}
function saveSettings() { localStorage.setItem("dsg_settings", JSON.stringify(SETTINGS())); appClicksSoon(); }

/* dirty state (P0-8): a dot in the window title and next to the project name while the open
   project has unsaved changes; the server's flag is the truth (B.projectGet) */
function setDirtyState(dirty) {
  S.dirty = !!dirty;
  const mark = S.dirty && !hostMode();   // #575: in a DAW the session of the DAW is the only save: no unsaved dot, no mark in the title (S.dirty itself stays)
  $("#dirtyDot").classList.toggle("hidden", !mark);
  document.title = (mark ? "● " : "") + (S.name || "Drum Spike") + (S.name ? " - Drum Spike" : "");
  if (typeof DSShell !== "undefined") DSShell.sync();   // P4-26: the native window title follows the name and the unsaved flag
}

async function loadViewSettings() {   // at boot: the saved state of the Inspector, the key preset and the track height (the defaults stay when there are none)
  try {
    const st = await B.appSettingsGet();
    if (st && typeof st.inspector === "boolean") setInspector(st.inspector, false);
    if (st && typeof st.key_preset === "string") setKeyPreset(st.key_preset, false);   // P3-13c
    if (st && TRACK_HEIGHTS[st.track_height]) setTrackHeight(st.track_height, false);   // P3-14c
    if (st && AMP_STEPS.includes(st.amp_zoom)) setAmpZoom(st.amp_zoom, false);   // P3-20a
    if (st && typeof st.zoom_toggle_tall === "boolean") setZoomTall(st.zoom_toggle_tall, false);   // P4-27
    if (st && NUDGE_VALUES[st.nudge_value]) setNudgeValue(st.nudge_value, false);   // P3-20a
    for (const k of Object.keys(TM_SETTING)) if (st && typeof st[TM_SETTING[k]] === "boolean") TM.ui[k] = st[TM_SETTING[k]];   // P4-8
    if (st && typeof st.velocity_lane === "boolean") { VL.on = st.velocity_lane; vlApply(); }   // P4-40f
    if (st && typeof st.velocity_lane_height === "number" && st.velocity_lane_height >= VL_H_MIN && st.velocity_lane_height <= VL_H_MAX) VL.h = Math.round(st.velocity_lane_height);   // #208
    if (st && typeof st.other_mics === "boolean") { MX.on = st.other_mics; mxApply(); }   // #157
    if (st && typeof st.overview === "boolean") setOverview(st.overview, false);   // #169
    if (st && Array.isArray(st.zoom_presets)) {   // #169: a damaged entry is left out
      S.zoomOwn = st.zoom_presets.filter(p => p && typeof p.name === "string" && p.name.trim() && Number(p.span) > 0)
        .map(p => ({ name: p.name.trim().slice(0, OWN_ZOOM_NAME_MAX), span: Number(p.span) }));
      renderZoomOwn();
      if (window.DSShell && DSShell.sync) DSShell.sync();
    }
    tmColors();
  } catch (e) { /* no settings */ }
}

/* The lane colour of a role (`role_color` in crates/app/src/roles.rs; #559: here, with the other shared helpers that session.js, tracks.js, wave.js, velocity.js, review.js and app.js all call). A track record without a colour (a project that the DAW plugin made, a restored track) draws in the colour of its role: the lane code appends an alpha to it ("#8a93a6" + "0d"), and "undefined0d" is no colour, so the 2D context would keep its last fill style and paint the lane in the colour of the last hit (magenta for a hand-added one, yellow for the selected one). */
const ROLE_COLORS = { kick: "#e05555", snare: "#e0a13c", tom: "#57b8e0", hat: "#9be055", cymbal: "#c9a0e0", other: "#8a93a6" };
/* The colour of a track for drawing: its own when it is 6 hex digits, else the colour of its role. Every draw site calls this, so a lane never builds "undefined0d" and never keeps the last fill style of the canvas. */
function trackColor(name) { const t = S.tracks[name]; return t && /^#[0-9a-f]{6}$/i.test(t.color || "") ? t.color : ROLE_COLORS[t && t.role] || ROLE_COLORS.other; }
function trackColors(tracks) { for (const t of Object.values(tracks || {})) if (t && !/^#[0-9a-f]{6}$/i.test(t.color || "")) { t.color = ROLE_COLORS[t.role] || ROLE_COLORS.other; t.colorFromRole = true; } }
/* #575: the ONE label helper. The label of a track is the name the DAW shows (`display_name`, #558), else its key. Every text
   that names a track for the user (progress, info line, export dialog, menus, undo labels, status texts, tooltips) calls this;
   a key goes only into a command, a data attribute or a lookup. Only the plugin sets `display_name`, so the standalone page
   shows the key everywhere, as before. */
function trackLabel(key) { const t = typeof S !== "undefined" && S.tracks && S.tracks[key], l = typeof HT !== "undefined" && HT.label(key); return l || t && t.display_name || key; }   // #555: in a DAW the name of the DAW track (the row)
/* A text that already holds keys (an answer of the service: "Snare Top: 12 hits ..."): in host mode each key that differs from its
   label becomes the label, in one pass; a label that is already in the text stays (the alternation holds the labels first). With
   the mode off the text is returned as it is. */
function trackText(text) {
  if (!hostMode() || typeof text !== "string" || !text) return text;
  const map = new Map();
  let differs = false;
  for (const k of Object.keys(S.tracks || {})) { const l = trackLabel(k); if (l !== k) differs = true; map.set(l, l); map.set(k, l); }   // every key is in: the longest name wins ("Kick In" before "Kick")
  if (!differs) return text;
  const re = new RegExp([...map.keys()].sort((a, b) => b.length - a.length).map(x => x.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|"), "g");
  return text.replace(re, m => map.get(m));
}
/* ---------------- host mode (DAW plugin P2, #509) ----------------
   In a DAW the host owns the files, the transport and the tempo. The plugin shell sets
   window.__DS_HOST_MODE__ before the page loads; backend.js turns it into the one flag
   B.hostMode on the transport backend, and hostMode() is the one place that reads it. The
   desktop app never sets the flag, so the mode is off and the standalone page is unchanged
   (owner rule 2026-11-14). While the mode is on, the commands the host owns are absent from
   the menus (shell.js) and the keys (keymap.js), and the play, stop and locate of the page
   go to the host transport (B.hostTransport, static/transport.js). */
const HOST_OWNED = ["new", "open", "open_recent", "recent_clear", "close", "save", "save_as", "add_tracks", "import_old", "consolidate", "import_tempo_map", "detect_tempo"];

/* #539: the command groups that are absent in host mode: the host plays the audio, owns the window,
   the files and the track set, and there is no agent. THE one list: the menu items and the keys
   (menu: the ids of static/keymap.js, so hostOwned() hides them in the menu, the key table and the
   shortcut list), the page functions that call the service (commands: the names of the service
   commands that no page call may reach in host mode; the e2e test counts them through a spy on the one
   invoke), the controls (controls: CSS selectors, hidden by hostApply(); the ids stay in the page) and
   the short text that names the host (say: what the status line shows when a key or a flow of the
   group is used). With the mode off nothing here is read: the standalone page is the page of today.
   Not in a group, because they work through the plugin: Analyze All, Analyze Selected Track,
   Re-analyze Selection, the role of a track, every hit edit, Learn, tempo reads, zoom, follow, undo, and (#560) the
   Export dialog with its MIDI and spike files, its folder choice and its drag tiles (static/export.js). The group "files" keeps what
   still has no meaning in a DAW: Export Again, the rename, the markers and the sampler offset of the export, and the layer and
   calibration controls (#579: the audio-spike types Audio and Both work in a DAW, in song time). */
const HOST_ABSENT = [
  { group: "audio", say: "the host plays the audio",
    menu: ["click", "mute_track", "solo_track", "reset_mix", "half_speed"],   // #559: the host has no half speed (a play request carries no speed)
    commands: ["transport_play", "transport_stop", "transport_seek", "transport_status", "transport_mix", "transport_clicks",
      "transport_master", "track_set_mix", "outputs_list", "output_select"],
    controls: ["#clickBtn", ".master", "#insMixBox", ".tctl", ".meter", "#setCat-audio", "#setCat-audition",
      "#setCat-pitches", "#setAudio", "#setAudition", "#setPitchCat"] },
  { group: "process", say: "the host owns the window",
    menu: ["quit", "about"],
    commands: ["quit_app", "open_paths_take", "about_info", "about_third_party", "open_link"],
    controls: ["#aboutModal"] },
  { group: "files", say: "the host owns the files",
    menu: ["export_again", "rename"],
    commands: ["export_markers_set", "export_compensate_set", "export_midi", "export_spikes", "export_layer", "sampler_calibration_midi",
      "project_rename"],
    controls: [".lyRender", ".smCal", "#insFileRow", "#insStateRow", "#exportModal .exHostOff"] },
  { group: "agent", say: "the host runs no agent or training",
    menu: ["training_mode", "confirm_hit"],
    commands: ["window_call_next", "window_call_result", "agent_skill_status", "agent_skill_install", "feedback_send",
      "training_status", "training_hand_placed"],
    controls: ["#feedbackBtn", "#fbModal", "#setCat-agent", "#setAgentSkill", "#stTraining"] },
  { group: "tracks", say: "the host owns the tracks",
    menu: ["tracks_remove"],
    commands: ["tracks_add", "tracks_remove", "tracks_restore", "tracks_reorder", "track_rename", "tracks_scan"],
    controls: ["#addTracksBtn", "#tracksModal", "#insRelink"] },
];
function hostMode() { return typeof B !== "undefined" && !!B.hostMode; }   // B is a top-level const: no window.B
function hostOwned(id) { return hostMode() && (HOST_OWNED.includes(id) || HOST_ABSENT.some(g => g.menu.includes(id))); }
/* The few texts of the page that name an absent command in the middle of a sentence (a tooltip of the Inspector). In host
   mode they say it without the absent name; with the mode off the text is the text of today. */
const HOST_WORDS = [["spikes, Export All, the click and a follower", "spikes and a follower"]];
function hostWords(text) { return hostMode() ? HOST_WORDS.reduce((t, [from, to]) => t.split(from).join(to), text) : text; }
/* A flow of a group was used (a key, a call by name, a control that is hidden): true when the group is absent, with the
   text that names the host on the status line. The caller returns at once. */
function hostAbsent(group) {
  if (!hostMode()) return false;
  const g = HOST_ABSENT.find(x => x.group === group);
  setMsg(g ? g.say : "the host owns this");
  return true;
}
/* #644: in a DAW the info line sits in the status bar (one slim row instead of two; the standalone page keeps its own row). The element and its ids stay,
   so status.js writes to it as before; style.css (body.host #statusbar #infoLine) gives it the place. */
function hostPlaceInfoLine(on) {
  const bar = document.getElementById("statusbar"), il = document.getElementById("infoLine");
  if (!bar || !il) return;
  if (on && il.parentNode !== bar) bar.insertBefore(il, bar.querySelector(".spacer"));
  else if (!on && il.parentNode === bar) document.getElementById("overviewWrap").before(il);
}
/* The page of the host mode: one class on <body> (the layout of the low and wide window, style.css) and one rule that
   hides the controls of the list. Idempotent; the mode off removes both again. */
function hostApply() {
  const on = hostMode();
  document.body.classList.toggle("host", on);
  let st = document.getElementById("hostStyle");
  hostPlaceInfoLine(on);
  for (const id of ["ilIndex", "ilTime", "ilVel"]) { const f = document.getElementById(id); if (f && f.closest(".ilf")) f.closest(".ilf").classList.toggle("ilKeep", on); }   // #689: the three fields of a hit in a DAW (style.css hides the others)
  const ab = document.getElementById("auditionTabBtn");   // #740: in a DAW Audition on Tab has no Settings entry; the tooltip says what the plugin does
  if (!on) {
    if (st) st.remove();
    const e0 = document.getElementById("exportAllBtn");
    if (e0 && e0.dataset.title0) { e0.title = e0.dataset.title0; delete e0.dataset.title0; }
    if (ab && ab.dataset.title0) { ab.title = ab.dataset.title0; delete ab.dataset.title0; }
    return;
  }
  if (ab) { if (!ab.dataset.title0) ab.dataset.title0 = ab.title; ab.title = "Transport > Audition on Tab (U turns it on and off): Tab plays the hit it steps to through the plugin while the DAW stands still"; }
  if (!st) { st = document.createElement("style"); st.id = "hostStyle"; document.head.appendChild(st); }
  st.textContent = HOST_ABSENT.map(g => g.controls).flat().map(c => `body.host ${c}`).join(",\n") + " { display: none !important; }";
  const eb = document.getElementById("exportAllBtn");   // #560: the tooltip of the Export button says no "file" in a DAW (the tooltip test names the words)
  if (eb) { if (!eb.dataset.title0) eb.dataset.title0 = eb.title; eb.title = "Export… (Cmd+E): choose what to export (MIDI, spike WAV) and where"; }
}

/* #575: the first-open chip and the message after a change of the audio. Both exist in host mode only.
   The line names the step of the five steps of the help that the user is at (#644) ("DAW" section of help.js) and goes away after the first action of the user (a click or a
   key in the page); the service settings keep that it went (`host_intro_done`), so the next opening of the editor of the document does not show it.
   A key or a click of the DAW does not reach this page. */
/* #644: the chip names the step the user is at, not always the first one: no track yet = step 1, tracks with no hit yet = step 2 (the analysis),
   hits = step 3 (check them; the rest of the path follows in one clause). #674: the status line shows the chip "Step N of 5" only; the full
   sentence of the step is its tooltip. */
const HOST_INTRO_STEPS = [
  { n: 1, title: "Step 1 of 5: put the plugin on the drum clips. The page shows the tracks that have the plugin; select one in your DAW. Help shows all five steps." },
  { n: 2, title: "Step 2 of 5: wait for the analysis. The page says when the hits are ready. Help shows all five steps." },
  { n: 3, title: "Step 3 of 5: check the hits and correct them. Then set the note and the role of each track and drag the MIDI or the spikes into the DAW. Help shows all five steps." },
];
function hostIntroStep() {
  const order = typeof S !== "undefined" && S.order || [];
  if (!order.length) return HOST_INTRO_STEPS[0];
  return HOST_INTRO_STEPS[order.some(n => ((S.events || {})[n] || []).length > 0) ? 2 : 1];
}
/* #744: the chip is an icon, not a text to read: step 1 an info mark (put the plugin on the clips), step 2 a turning ring (busy: the analysis), step 3 a check
   (ready: the hits). data-step says which; the sentence of the step is the tooltip and the aria-label. */
const HOST_INTRO_ICONS = {
  1: '<svg viewBox="0 0 14 14" width="14" height="14" aria-hidden="true"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M7 6.2v3.6" stroke="currentColor" stroke-width="1.4"/><circle cx="7" cy="4.4" r=".9" fill="currentColor"/></svg>',
  2: '<svg viewBox="0 0 14 14" width="14" height="14" aria-hidden="true"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.4" stroke-dasharray="20 15" class="spin"/></svg>',
  3: '<svg viewBox="0 0 14 14" width="14" height="14" aria-hidden="true"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M4.3 7.2l2 2 3.5-4" fill="none" stroke="currentColor" stroke-width="1.4"/></svg>',
};
function hostIntroPaint(el) {
  const st = hostIntroStep();
  if (el.dataset.step !== String(st.n)) { el.dataset.step = String(st.n); el.innerHTML = HOST_INTRO_ICONS[st.n]; }
  if (el.title !== st.title) { el.title = st.title; el.setAttribute("aria-label", st.title); }
}
/* #644: the rows of the DAW and their hits arrive after the chip is made, so the chip is set again while it is shown (updateStatus calls this after a
   load, an analysis and an edit of hits): step 1 -> 2 -> 3 with no reload. A chip that the first action removed has no element and stays away. */
function hostIntroRefresh() {
  const el = hostMode() ? document.getElementById("hostIntro") : null;
  if (el) hostIntroPaint(el);
}
async function hostIntroInit() {
  if (!hostMode() || document.getElementById("hostIntro")) return;
  let done = false;
  try { const st = await B.appSettingsGet(); done = !!(st && st.host_intro_done); } catch (e) { /* no settings: the chip shows */ }
  if (done || document.getElementById("hostIntro")) return;
  const el = document.createElement("button");
  el.type = "button"; el.id = "hostIntro"; el.tabIndex = -1;   // a key is a first action and removes the chip, so it is no stop of the Tab order
  hostIntroPaint(el);
  document.getElementById("statusbar").appendChild(el);   // the right end of the status line
  const gone = ev => {
    if (ev && ev.type === "pointerdown" && el.contains(ev.target)) return;   // #744: the icon inside the chip is a target too   // a press on the chip: its click below ends it (the chip must live until the click)
    document.removeEventListener("pointerdown", gone, true); document.removeEventListener("keydown", gone, true);
    el.remove();
    try { B.appSettingsSet("host_intro_done", true).catch(() => {}); } catch (e) { /* not kept */ }
  };
  el.onclick = () => { gone(); if (window.DSHelp) DSHelp.open("daw"); };   // a press is a first action too: the chip goes and the help opens at the DAW steps
  document.addEventListener("pointerdown", gone, true); document.addEventListener("keydown", gone, true);
}
/* The DAW changed the audio of some tracks and the plugin analysed them again: the shell script of the plugin calls this once the page has
   loaded the project again, with the keys of those tracks. One status message says what happened and what is kept. The hits the user
   added, moved or edited stay (the rule of the plugin); a hit the user deleted can come back (open point of #538). */
function hostAudioChanged(keys) {
  if (!hostMode() || !Array.isArray(keys)) return;
  const names = [...new Set(keys)].filter(k => S.tracks[k]).map(trackLabel);
  if (!names.length) return;
  const list = names.length > 3 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more tracks` : names.join(", ");
  setMsg(`The DAW changed the audio of ${list}. The hits were detected again. The hits you added, moved or edited are kept.`);
}

/* #539: a low and wide window. In LUNA the editor is a strip below the timeline, 300 to 400 px high and the full width,
   so under HOST_LOW_H the page gives the lanes the room: the Inspector and the Overview step back and the tracks take the
   small height. These are the page's own switches without saving, so the saved settings stay as the user made them;
   when the window grows again the page puts back what it changed, unless the user has changed it since. The class
   hostLow on <body> compacts the empty state (style.css, host mode only). */
const HOST_LOW_H = 520;
/* #689: under HOST_STRIP_H (a strip of 180 points in LUNA) the small height gets lower lanes (STRIP_LANES, inspector.js) and the header strips are one line, so two rows are whole. */
const HOST_STRIP_H = 260;
const HOST_FIT = { low: false, strip: false, mem: null, busy: false, touched: {} };
function hostFitTouch(what) { if (hostMode() && HOST_FIT.low && !HOST_FIT.busy) HOST_FIT.touched[what] = true; }   // the user changed it while the window was low
function hostFit() {
  if (!hostMode()) return;
  const low = innerHeight < HOST_LOW_H, strip = innerHeight < HOST_STRIP_H;
  document.body.classList.toggle("hostLow", low);
  document.body.classList.toggle("hostStrip", strip);
  if (strip !== HOST_FIT.strip) {   // #689: the lane heights of the small height change; the page sizes them again
    HOST_FIT.strip = strip; HOST_FIT.busy = true;
    if (S.trackHeight === "small") setTrackHeight("small", false);
    HOST_FIT.busy = false;
    invalidate(F.SIZE | F.VIEW);
  }
  if (low === HOST_FIT.low) return;
  HOST_FIT.low = low;
  if (low) {
    HOST_FIT.mem = { inspector: S.inspector, trackHeight: S.trackHeight, overview: S.overviewOn }; HOST_FIT.touched = {};
    HOST_FIT.busy = true;
    if (S.inspector) setInspector(false, false);
    if (S.trackHeight !== "small") setTrackHeight("small", false);
    if (S.overviewOn) setOverview(false, false);
    HOST_FIT.busy = false;
  } else if (HOST_FIT.mem) {
    const m = HOST_FIT.mem; HOST_FIT.mem = null;
    const t = HOST_FIT.touched; HOST_FIT.touched = {};   // what the user changed while the window was low stays as the user left it
    if (m.inspector && !S.inspector && !t.inspector) setInspector(true, false);
    if (m.trackHeight !== "small" && S.trackHeight === "small" && !t.trackHeight) setTrackHeight(m.trackHeight, false);
    if (m.overview && !S.overviewOn && !t.overview) setOverview(true, false);
  }
  invalidate(F.SIZE | F.VIEW);
}

/* ---------------- the public names on window ----------------
   The e2e tests (page.evaluate) and shell.js read S, PH and the settings functions by name;
   S is on window from day one (R17 plan). The function declarations above are already
   properties of window; the two consts are not, so they go on explicitly. */
window.S = S;
window.PH = PH;
