/* Drum Spike v2 — Inspector (refactor plan step 5.2, R9 A2)
   The params panel (the Detection, Velocity, Timing, Learn, Output and Layer sections: buildParamsPanel, the
   steppers), the Inspector itself (INS, setInspector, syncInspector, the counts, flags and source lines), the track
   height (P3-14c) and the collapsible sections with the Inspector width (P4-25, setupInspector). Moved verbatim
   from app.js. Plain script (no build step), loaded after status.js and before app.js. The names stay top-level
   bindings (page globals). */
"use strict";

/* ---------------- params panel: the Detection, Timing, Velocity and Output sections of the Inspector (P3-14a;
   before that a drawer under the lane) ---------------- */
function insSecHTML(id, title, body) {   // P4-25: a collapsible section of the Inspector (state: INSSEC, insSecApply)
  return `<section class="insSec" data-sec="${id}"><button type="button" class="insSecHead" aria-expanded="false"><span class="insTri" aria-hidden="true"></span><span class="insSecTitle">${title}</span><span class="insSum"></span></button><div class="insSecBody">${body}</div></section>`;
}
/* P4-25 (owner): the native spin buttons of a number field did not work and were hard to hit and to read on the dark panel.
   Every number field of the panel gets a minus and a plus button (20 px wide) and Up/Down keys (Shift: x10), with the
   field's own step, min and max; each step ends in a "change" event, so the field's handler runs as for a typed value. */
function insStep(inp, dir, mult) {
  const step = (parseFloat(inp.step) || 1) * (mult || 1), min = inp.min === "" ? -Infinity : +inp.min, max = inp.max === "" ? Infinity : +inp.max;
  const cur = parseFloat(inp.value), base = Number.isFinite(cur) ? cur : (max < 0 ? max : Math.min(Math.max(0, min), max));
  let v = Number.isFinite(cur) ? base + dir * step : base;   // an empty field (no cut) starts at its first sensible value
  v = Math.max(min, Math.min(max, Math.round(v * 1e6) / 1e6));
  if (inp.disabled || String(v) === inp.value) return;
  inp.value = String(v);
  inp.dispatchEvent(new Event("input", { bubbles: true })); inp.dispatchEvent(new Event("change", { bubbles: true }));
}
function insSteppers(div) {
  for (const inp of div.querySelectorAll("input[type=number]")) {
    const w = document.createElement("span"); w.className = "stepper";
    inp.parentNode.insertBefore(w, inp);
    const mk = (dir, glyph, label) => { const b = document.createElement("button"); b.type = "button"; b.className = dir > 0 ? "stepBtn stepUp" : "stepBtn stepDn"; b.textContent = glyph; b.tabIndex = -1; b.setAttribute("aria-label", label);
      b.onclick = ev => insStep(inp, dir, ev.shiftKey ? 10 : 1); return b; };
    w.append(mk(-1, "\u2212", "Decrease"), inp, mk(1, "+", "Increase"));
    inp.addEventListener("keydown", ev => {
      if (ev.key !== "ArrowUp" && ev.key !== "ArrowDown") return;
      ev.preventDefault(); ev.stopPropagation(); insStep(inp, ev.key === "ArrowUp" ? 1 : -1, ev.shiftKey ? 10 : 1);
    });
  }
}
function buildParamsPanel(div, name, p) {
  const t = S.tracks[name];
  const info = txt => ` <span class="pinfo" title="${hostWords(txt)}">ⓘ</span>`;
  const sec = insSecHTML;
  div.innerHTML = `
    <div class="pbody">
      <div class="prow pNoteRow">
        <label>MIDI note ${info("MIDI note of every hit: kick C1, snare D1, toms C2 and lower by number, hat D#1, crash C#2.")}</label>
        <div class="pctl"><input type="number" class="pNoteNum" min="0" max="127" value="${t.note}" style="width:70px" title="${nameFromNote(t.note)}" aria-label="MIDI note (the name is in the tooltip)"></div>
      </div>
      ${sec("detection", "Detection", `
      <div class="prow">
        <label class="hgHead">Sensitivity ${info("Higher: quieter hits are found, with more crosstalk. Lower: only clear attacks. The hits follow at once.")}<span class="phint hgSensCount"></span></label>
        <div class="pctl pctlWide hgCol">
          <div class="hgWrap hgSensWrap" title="Every possible hit of this track by its strength.">
            <canvas class="hgCanvas hgSensCanvas"></canvas>
          </div>
          <div class="hgMarkRow"><button type="button" class="hgGapBtn hidden" aria-label="Snap into the gap"></button></div>
          <div class="hgSliderRow"><input type="range" class="pSens hgRange" min="0" max="150" value="50" title="Sensitivity: the threshold line of the histogram"></div>
          <span class="phint pSensVal hidden"></span>
        </div>
      </div>
      <div class="prow pSensNoteRow hidden"><label></label><div class="pctl"><span class="phint pSensNote"></span></div></div>
      <div class="pactions">
        <button class="btn primary bReanalyze" title="Re-run detection on this track. Edited hits (magenta) are offered to be kept.">↻ Re-analyze</button>
      </div>
      `)}
      ${sec("velocity", "Velocity", `
      <div class="prow hgLoudRow">
        <div class="pctl pctlWide hgCol">
          <div class="hgWrap hgLoudWrap">
            <canvas class="hgCanvas hgLoudCanvas"></canvas>
          </div>
        </div>
      </div>
      <div class="prow pVelRow">
        <label>Velocity range ${info("Velocity 20 at the first level, 127 at the second, in between by dB. Default -40 to -6.")}</label>
        <div class="pctl"><input type="number" class="pVLo" value="${p.vel_lo_db}" step="1" title="Level in dBFS at and below which a hit gets velocity 20"><span class="punit">to</span><input type="number" class="pVHi" value="${p.vel_hi_db}" step="1" title="Level in dBFS at and above which a hit gets velocity 127"><span class="punit">dBFS</span></div>
      </div>
      `)}
      ${sec("learn", "Learn", `
      <div class="prow lnRow">
        <label>Examples ${info("Drag a range or click a hit, then Learn This (K) or Forget This (Shift+K). Filter greys unlike hits.")}</label>
        <div class="pctl pctlWide lnCol">
          <span class="phint lnCount"></span>
          <span class="phint lnHintMsg hidden"></span>
          <div class="lnBtns"><button class="btn mini lnThis" title="Learn This (K): the selected range or hit is a good example">Learn This</button><button class="btn mini lnNot" title="Forget This (Shift+K): an unwanted hit or a ghost note to drop">Forget This</button><button class="btn mini lnForgetThis" title="Remove Example (Option+K): removes the Learn example at the selected hit or range, or the selected mark">Remove Example</button><button class="btn mini lnForget" title="Forget Examples of Track: removes every example of the track (Undo brings them back)">Forget All</button><label class="lnFilter" title="Hits unlike the examples go grey: Tab skips them and they leave MIDI, spikes and the click. Forget This (Shift+K) turns it on."><input type="checkbox" class="lnFilterBox"> Filter</label></div>
          <details class="lnList"><summary>Marks</summary><div class="lnRows"></div></details>
        </div>
      </div>
      `)}
      ${sec("advanced", "Advanced", `
      <div class="insAdvSlot insAdvTop"></div>
      <div class="prow">
        <label>Hits from ${info("Own: this track finds its hits. Follow: take the hits of another track. Velocities stay from this signal.")}</label>
        <div class="pctl"><select class="pFollow"></select></div>
      </div>
      <div class="prow">
        <label>Detection method ${info("The built-in detection or an installed plug-in for this role and rate. Applies on the next re-analyze.")}</label>
        <div class="pctl"><select class="pDetector" title="The detection method of this track"><option value="">Built-in</option></select></div>
      </div>
      <div class="prow pDetectorNoteRow hidden"><label></label><div class="pctl"><span class="phint pDetectorNote"></span></div></div>
      <div class="prow">
        <label>Minimum gap ${info("Closer detections merge into one (the earlier wins). Raise it for doubles, lower it for rolls. Default 20 ms.")}</label>
        <div class="pctl"><input type="number" class="pGap" min="1" max="500" value="${p.min_gap_ms}"><span class="punit">ms</span></div>
      </div>
      <div class="prow">
        <label>Snap to attack ${info("Moves each hit to the first sample over 25% of the local peak: the stick impact. Leave it on.")}</label>
        <div class="pctl"><input type="checkbox" class="pRefine" ${p.refine?"checked":""}></div>
      </div>
      ${p.refine !== false ? `<div class="prow">
        <label>Snap range before ${info("Search start before the first estimate, in ms. Default -2. Applies on the next re-analyze.")}</label>
        <div class="pctl"><input type="number" class="pRefineLo" step="1" value="${Number.isFinite(p.refine_lo_ms) ? p.refine_lo_ms : -2}"><span class="punit">ms</span></div>
      </div>
      <div class="prow">
        <label>Snap range after ${info("Search end after the first estimate, in ms. Default 12. Applies on the next re-analyze.")}</label>
        <div class="pctl"><input type="number" class="pRefineHi" step="1" value="${Number.isFinite(p.refine_hi_ms) ? p.refine_hi_ms : 12}"><span class="punit">ms</span></div>
      </div>` : ""}
      ${t.role === "snare" ? `<div class="prow">
        <label>Split flams ${info("On: the second stroke of a flam is its own hit, unless another mic explains it as crosstalk.")}</label>
        <div class="pctl"><input type="checkbox" class="pFlam" ${p.flam_split !== false ? "checked" : ""}></div>
      </div>` : ""}
      <div class="prow">
        <label>Loudness cut ${info("Hits below this dBFS level go grey and leave MIDI, spikes and exports. Empty: no cut.")}</label>
        <div class="pctl"><input type="number" class="pVCut" value="${Number.isFinite(p.vel_cut_db) ? p.vel_cut_db : ""}" step="1" max="0" placeholder="off"><span class="punit">dBFS</span></div>
      </div>
      <div class="prow">
        <label>Shift all hits ${info("Shifts every hit of this track by a fixed number of samples: positive is later. Compensates a latency offset.")}</label>
        <div class="pctl"><input type="number" class="pShift" value="${Math.round(p.shift_samples||0)}" step="1" min="-100000" max="100000"><span class="punit">samples</span></div>
      </div>
      <div class="prow lnScoreRow hidden">
        <label>Scores ${info("Scores of the possible hits. Solid: pass the Sensitivity. Outlined: under it. Drag the red line: the threshold.")}</label>
        <div class="pctl pctlWide lnCol">
          <canvas class="lnHist" height="60" title="Scores of the possible hits. Solid: pass the Sensitivity. Outlined: under it. Drag the red line: the threshold."></canvas>
          <div class="lnHistRow"><span class="lnHistInfo"></span><a href="#" class="lnAuto" title="The automatic threshold from the scores">Auto</a></div>
        </div>
      </div>
      <div class="insAdvTitle">Mix</div>
      <div class="insAdvTitle">Layer</div>
      ${lyHTML()}
      <div class="insAdvTitle">Track file</div>
      <div class="insAdvSlot insAdvFile"></div>
      `)}
    </div>`;
  const sens = div.querySelector(".pSens");
  const cur = Array.isArray(p.thresholds) && p.thresholds.length === 5 ? p.thresholds : SENS.BASE;
  const sensVal = div.querySelector(".pSensVal");
  const showSens = v => { sensVal.textContent = sensReadout(v); };
  // P3-18: the slider stands at the stored sensitivity, else at the value of the stored thresholds (the readout of
  // P3-14a divided by 0.32 and showed 66 with the default thresholds; the defaults are 50)
  sens.value = Number.isFinite(p.sensitivity) ? Math.round(p.sensitivity) : Math.round(sensOf(cur));
  showSens(+sens.value);
  const noteRow = div.querySelector(".pSensNoteRow"), note = div.querySelector(".pSensNote");
  const showNote = () => { const txt = weakSignalText(p.weak_signal); note.textContent = txt; noteRow.classList.toggle("hidden", !txt); };
  showNote();
  sens.oninput = () => {
    p.thresholds = sensThresholds(+sens.value);
    p.sensitivity = +sens.value;
    delete p.weak_signal;   // the note of the last analysis is stale once the user sets the sensitivity
    showSens(+sens.value); showNote();
    hgSensInput(name, p);   // P4-3: the histogram colours and the live re-pick
  };
  sens.onchange = () => hgSensCommit(name, p);   // P4-3: let go: the re-pick is stored (one undo step)
  // P3-18: the follow of this track: own detection or one of the other tracks
  const follow = div.querySelector(".pFollow");
  const own = document.createElement("option"); own.value = ""; own.textContent = "own detection"; follow.appendChild(own);
  const mine = followFiles(name);   // #914: no file of the same DAW track leads it
  for (const n of S.order) {
    if (n === name || mine.includes(n)) continue;
    const o = document.createElement("option"); o.value = n; o.textContent = `follow ${trackLabel(n)}`; follow.appendChild(o);   // names are data
  }
  follow.value = t.follows && S.tracks[t.follows] ? t.follows : "";
  follow.onchange = () => setTrackFollow(name, follow.value || null);
  // #387: the Detector select (a follower has no own detection: no select, no note)
  const detSel = div.querySelector(".pDetector");
  if (t.follows) { detSel.closest(".prow").classList.add("hidden"); div.querySelector(".pDetectorNoteRow").classList.add("hidden"); }
  else {
    detSel.onchange = async () => {
      const id = detSel.value;
      if (!id) { rowDetection(name, "detector", "builtin"); setDetectorNote(name, ""); return; }
      const list = await pluginsInstalled();
      const pl = pluginFor(list, id);
      if (!pl) { detSel.value = trackDetectorParam(name) === id ? id : ""; return; }
      if (pl.accepted !== true) { plAskLicence(name, id, detSel); return; }   // the licence dialog before the first use
      rowDetection(name, "detector", id);
      setDetectorNote(name, id);
    };
    setDetectorFill(name);   // async: the installed plugins that support role and rate
  }
  if (t.follows) {   // the detection settings are not used for a follower
    for (const sel of [".pSens", ".pGap", ".pRefine", ".pRefineLo", ".pRefineHi", ".pFlam"]) { const el = div.querySelector(sel); if (el) el.disabled = true; }
    noteRow.classList.remove("hidden"); note.textContent = `follows ${trackLabel(t.follows)}: the hits are derived from it, the detection settings are not used`;
  }
  // #674: the page keeps no state "a detection change waits for a re-analyze", so the sentence is the tooltip of the Detection group, not a line that always shows
  div.querySelector('.insSec[data-sec="detection"] .insSecHead').title = t.follows ? "Re-analyze derives the hits from the followed track again" : "Sensitivity applies at once; the settings in Advanced apply on the next re-analyze";
  div.querySelector(".pGap").onchange = ev => rowDetection(name, "min_gap_ms", +ev.target.value);
  div.querySelector(".pRefine").onchange = ev => rowDetection(name, "refine", ev.target.checked);
  // #232: the refine window is stored at once (track_params_set, one undo step), so an agent and
  // the app see the same number (tracks_get), and Undo brings the old window back
  // the fields exist only while Refine to attack is on (a missing field threw here and cut the panel's setup short)
  const refLo = div.querySelector(".pRefineLo"), refHi = div.querySelector(".pRefineHi");
  if (refLo) refLo.onchange = ev => paramsFieldCommit(name, "refine_lo_ms", Math.round(+ev.target.value || 0));
  if (refHi) refHi.onchange = ev => paramsFieldCommit(name, "refine_hi_ms", Math.round(+ev.target.value || 0));
  const flam = div.querySelector(".pFlam");   // P4-13 stage B: snare tracks only; the track param flam_split (absent = on)
  if (flam) { flam.title = "Applies on the next re-analyze"; flam.onchange = ev => rowDetection(name, "flam_split", ev.target.checked); }
  div.querySelector(".pShift").onchange = ev => {   // P4-9: the service shifts the hits (track_shift_set); the page shows the result
    const nv = Math.max(-100000, Math.min(100000, Math.round(+ev.target.value||0)));
    ev.target.value = nv;
    if (followerLocked(name)) { ev.target.value = shiftNow(name); return; }   // P3-18
    shSerial(() => hgSerial(name, async () => {   // one after the other: the old value is the one the last call stored
      try {
        if (nv === shiftNow(name)) return;
        const ov = shiftNow(name);
        const others = HT.srcsOf(name).filter(o => o !== name && S.tracks[o] && shiftNow(o) !== nv);   // #555: the other files of a DAW track shift by the same value, in the same undo step
        if (!others.length) {
          if (!await shiftApply(name, nv)) return;
          pushUndo({ type: "shift", track: name, from: ov, to: nv });
        } else if (!await rowShift([name, ...others], nv)) return;
        setMsg(`shifted all hits of ${trackLabel(name)} by ${nv-ov} samples`);
      } finally {
        const f = document.querySelector("#insParams .pShift");
        if (SH.pending <= 1 && f && INS.name === name) f.value = shiftNow(name);   // 1: this call itself
        insSumRefresh();
      }
    }));
  };
  // P4-3: the number fields and the handles of the loudness histogram set the same floor and ceiling
  div.querySelector(".pVLo").onchange = ev => hgVelCommit(name, p, +ev.target.value, p.vel_hi_db, hgCutOf(p));
  div.querySelector(".pVHi").onchange = ev => hgVelCommit(name, p, p.vel_lo_db, +ev.target.value, hgCutOf(p));
  div.querySelector(".pVCut").onchange = ev => {   // empty: no cut
    const txt = ev.target.value.trim();
    hgVelCommit(name, p, p.vel_lo_db, p.vel_hi_db, txt === "" ? null : Math.min(0, +txt));
  };
  const noteNum = div.querySelector(".pNoteNum");   // #758: one note input, the number; the name is its tooltip
  noteNum.onchange = () => { const n = Math.max(0, Math.min(127, +noteNum.value)), was = t.note; t.note = n; noteNum.value = n; noteNum.title = nameFromNote(n); saveMetaNote(name, was); refreshHeadNote(name); };
  const reBtn = div.querySelector(".bReanalyze");
  const reTip = reBtn.title;
  // #688: a detection setting that changed since the last run puts a dot on Re-analyze (the sentence about it is the tooltip; the panel keeps no longer-lived state)
  div.addEventListener("change", ev => {   // #699: the detection settings sit in the section Detection and in the fold Advanced
    if (!ev.target.closest(".pSens, .pGap, .pRefine, .pRefineLo, .pRefineHi, .pFlam, .pDetector")) return;
    reBtn.classList.add("stale"); reBtn.title = `${reTip} A setting changed: it applies on the next run.`;
  });
  reBtn.onclick = () => { reBtn.classList.remove("stale"); reBtn.title = reTip; startAnalysis(HT.srcsOf(name).filter(o => S.tracks[o])); };   // #904: every audio file of the DAW track
  insSteppers(div);   // P4-25
  hgAttach(div, name, p);   // P4-3
  lnBuildRow(div, name);   // P4-6a
  lyAttach(div, name);   // P4-7a
}

function rowDetection(name, key, value) {   // #904: a setting that applies at the next analysis, in the page only, for every audio file of the DAW track
  for (const o of HT.srcsOf(name)) {
    const t = S.tracks[o];
    if (t && !t.follows) (t.params || (t.params = defaultParams(t.role)))[key] = value;
  }
}
async function saveMetaNote(name, was) {
  const others = HT.srcsOf(name).filter(o => o !== name && S.tracks[o]);
  if (others.length) return rowNote([name, ...others], S.tracks[name].note, was);
  const gone = answerGone();
  try {
    await B.setNote(S.sid, name, S.tracks[name].note);
    if (await gone()) return;
    setDirtyState(true);
  }
  catch(e) { if (!await gone()) setMsg(`note failed: ${e.message}`, "error"); }
}
function rowNote(names, note, was) {   // #904: the note of every audio file of a DAW row (names[0]: the shown one, `was` its note before): all files or none, one undo step
  return shSerial(async () => {
    const sid = S.sid, gone = answerGone(), steps = [];
    for (const n of names) {
      if (sid !== S.sid) return;   // #921
      const before = n === names[0] ? was : S.tracks[n].note;
      try { await rowRetry(() => B.setNote(sid, n, note), sid); }
      catch (e) {
        if (sid !== S.sid) return;
        const stuck = [];
        for (const s of steps.slice().reverse()) if (!await noteApplyOp(s, true)) stuck.unshift(s);
        if (!stuck.some(s => s.track === names[0])) { S.tracks[names[0]].note = was; refreshHeadNote(names[0]); }
        if (INS.name === names[0]) syncInspector(true);
        if (stuck.length) pushGroup("Set MIDI Note", stuck);
        setMsg(stuck.length ? `Only a part changed: ${stuck.map(s => lnFileText(s.track)).join(", ")}. Use Undo to take it back.` : `Nothing changed: ${lnFileText(n)} refused the change.`, "error");
        return;
      }
      if (await gone()) return;
      steps.push({ type: "note", sid, track: n, before, after: note });
      S.tracks[n].note = note; refreshHeadNote(n);
    }
    pushGroup("Set MIDI Note", steps);
    setDirtyState(true);
  });
}
function refreshHeadNote(name) { refreshHeadRole(name); }   // P3-14a; P3-18: the follow text is on the same line

/* ---------------- Inspector (P3-14a; ux-daw-reference.md 3.4: the left zone, Cubase model) ----------------
   The zone shows the selected track (S.selTrack): name (editable), colour, role and note, source file and state (with
   Relink when offline), hit counts, the detection parameters (buildParamsPanel: the controls of the old params drawer)
   and the volume and pan of P3-16 (the same setTrackMix as the header). View > Show Inspector (Option+I) toggles it;
   the state is an app setting (<home>/settings.json, key "inspector"). Everything here writes the DOM from event
   handlers; no frame reads it, and the ResizeObserver of P3-14d gives the lanes their new width. */
const INS = { name: null };
function setInspector(on, save) {
  hostFitTouch("inspector");
  S.inspector = !!on;
  $("#inspector").classList.toggle("hidden", !S.inspector);
  const ib = $("#inspectorBtn"); if (ib) { ib.classList.toggle("on", S.inspector); ib.setAttribute("aria-pressed", S.inspector ? "true" : "false"); }   // P4-25: the toolbar button follows (menu, key, button all end here)
  if (S.inspector && HG.name) hgLoad();   // P4-3: the histograms load only while the Inspector shows
  if (save !== false && B.appSettingsSet) B.appSettingsSet("inspector", S.inspector).catch(e => setMsg(`settings: ${errText(e)}`));
  DSShell.sync();
}
function toggleInspector() { setInspector(!S.inspector); setMsg(S.inspector ? "Inspector shown" : "Inspector hidden"); }
/* ---------------- track height (P3-14c; ux-daw-reference.md 3.4 row "Track height", 3.2 View > Track Height) ----------------
   Three heights for every track: the wave lane takes the extra height, the spike lane stays. The choice is an app setting
   (<home>/settings.json, key "track_height"). setTrackHeight writes two CSS variables; the lanes and the header follow by
   CSS, the ResizeObserver of P3-14d measures the new heights (GEO.waveH, GEO.spikeH are in sizeKey), and the next frame
   sizes the canvases and draws. No frame reads layout. Taller and Shorter (Cmd+Down, Cmd+Up; Cubase Zoom In/Out Tracks)
   step through the list; Small, Medium and Large are radio items. */
const TRACK_HEIGHTS = { small: { spike: 34, wave: 56 }, medium: { spike: 34, wave: 120 }, large: { spike: 34, wave: 240 } };
const HEIGHT_ORDER = ["small", "medium", "large"];
/* #689: a DAW strip under HOST_STRIP_H (state.js) is so low that the small height (34 + 56 px) fits one row only; the strip gives the small height its own, lower lanes so two rows fit
   at 900 x 180. Host mode only (HOST_FIT.strip is false with the mode off). */
const STRIP_LANES = { spike: 16, wave: 34 };
const COMPACT_LANES = { spike: 10, wave: 17 };   // #999: with the border a row of 28 px (host mode only)
function baseHeights(name) {
  return hostMode() && HOST_FIT.strip && name === "small" ? STRIP_LANES : TRACK_HEIGHTS[name] || TRACK_HEIGHTS.medium;
}
function laneHeights() {
  const h = baseHeights(S.trackHeight);
  if (HT.compact) return COMPACT_LANES;   // #999
  if (HT.low) return HT.low;   // #974
  return HT.waveFill > h.wave ? { spike: h.spike, wave: HT.waveFill } : h;   // #652: in a DAW the rows may fill the panel (HT.fill; 0 with the mode off)
}
function setTrackHeight(name, save) {
  if (!TRACK_HEIGHTS[name]) return false;
  hostFitTouch("trackHeight");
  S.trackHeight = name;
  const h = baseHeights(name), st = document.documentElement.style;
  st.setProperty("--spike-h", `${h.spike}px`); st.setProperty("--wave-h", `${h.wave}px`);
  st.setProperty("--tart-size", name === "large" ? "65px" : "54px");   // #9: the header drawing scales with the height
  HT.fillReset();   // #652, #974: the fill and the lowered rows are measured again after the new height (the observer of the geometry)
  if (HT.compact) HT.setLanes(COMPACT_LANES.spike, COMPACT_LANES.wave);   // #999: compact rows stay as they are under a new Track Height
  if (Object.keys(S.rowH).length) setRowHeights(S.rowH);   // #167: the factors follow the new global height (the zoom scales every lane)
  $("#lanesScroll").dataset.height = name;
  if (save !== false && B.appSettingsSet) B.appSettingsSet("track_height", name).catch(e => setMsg(`settings: ${errText(e)}`));
  DSShell.sync();
  return true;
}
function chooseTrackHeight(name) { if (setTrackHeight(name)) setMsg(`track height: ${trackLabel(name)}`); }   // View > Track Height > Small, Medium, Large
function stepTrackHeight(dir) {   // Taller (+1) and Shorter (-1)
  const i = HEIGHT_ORDER.indexOf(S.trackHeight) + dir;
  if (i < 0 || i >= HEIGHT_ORDER.length) { setMsg(`track height: ${S.trackHeight} is the ${dir > 0 ? "largest" : "smallest"}`); return; }
  chooseTrackHeight(HEIGHT_ORDER[i]);
}
function syncInspector(force) {   // after a change of the selected track (updateStatus) or new rows (buildTrackDOM)
  const name = S.selTrack && S.tracks[S.selTrack] ? S.selTrack : null;
  if (!force && name === INS.name) return;
  INS.name = name;
  $("#insEmpty").classList.toggle("hidden", !!name);
  $("#insBody").classList.toggle("hidden", !name);
  if (!name) { insAdvHome(); $("#insParams").textContent = ""; return; }
  const t = S.tracks[name];
  const nm = $("#insName"), shown = t.display_name || name;   // #558: a host shows the name of its track; the key stays the name
  const typed = document.activeElement === nm && nm.dataset.name === name && nm.value !== nm.dataset.shown;   // #889: the user is typing a name: a refresh of the same track (the end of an analysis) keeps the text
  if (!typed) nm.value = shown;
  nm.dataset.name = name; nm.dataset.shown = shown;
  if (hostMode()) { nm.readOnly = true; nm.title = "Track name: the host names the tracks"; const tip = trackLabelTip(name); if (tip !== trackLabel(name)) nm.title += `\n${tip.split("\n")[1]}`; }   // #539; #772: the DAW track when the name is a clip name
  $("#insColor").style.background = t.color || "#888";
  insCounts(); insSource(); insRoleControls();
  t.params = t.params || {};
  for (const [k, v] of Object.entries(defaultParams(t.role))) if (t.params[k] === undefined) t.params[k] = v;   // a track that holds only a shift (track_shift_set) has no floor or ceiling
  insAdvHome();   // the file rows leave the panel before the panel is rebuilt
  buildParamsPanel($("#insParams"), name, t.params);
  insAdvFill();   // #699: the hit counts, the file and its state sit in the fold Advanced
  insHostNote();   // #652, #699: the MIDI note next to the role (in a DAW and in the app)
  $("#insParams .bReanalyze").disabled = analysisRunning;
  insFlags();
  if (hostMode()) hdInspectorSync();   // #577: Save as default and Reset to default for the role of the row (host mode only)
  insSecApply();   // P4-25: open state per section, summaries
}
/* #652 finding 3: the role and the note of a track are set in one place, the section Track (open, first). The controls of the note are built
   with the panel (their handlers stay): they move into a row of the section Track after the panel is built. #699: in the app too. */
function insHostNote() {
  const ctl = document.querySelector("#insParams .pNoteNum");
  if (!ctl) return;
  let row = document.getElementById("insHostNoteRow");
  if (!row) {
    row = document.createElement("div"); row.className = "insRow"; row.id = "insHostNoteRow";
    row.innerHTML = '<span class="insLab">Note</span><span class="insVal"></span>';
    const at = document.getElementById("insRoleRow");
    at.after(row);
  }
  const val = row.querySelector(".insVal"), pctl = ctl.closest(".pctl"), old = pctl.closest(".prow");
  val.textContent = ""; val.appendChild(pctl); old.classList.add("hidden");
}
/* #699: the rows that are built once in index.html (the hit counts, the file and its state) sit in the fold Advanced while a track is shown and in #insAdvHome
   otherwise, so the panel rebuild does not destroy them (the same as the mix box). */
function insAdvFill() {
  const top = document.querySelector("#insParams .insAdvTop"), file = document.querySelector("#insParams .insAdvFile"), home = $("#insAdvHome");
  if (!top || !file || !home) return;
  for (const id of ["insHitsRow", "insFlagRow"]) top.appendChild($("#" + id));
  for (const id of ["insFileRow", "insStateRow"]) file.appendChild($("#" + id));
}
function insAdvHome() {
  const home = $("#insAdvHome"); if (!home) return;
  for (const id of ["insHitsRow", "insFlagRow", "insFileRow", "insStateRow"]) { const el = $("#" + id); if (el && el.parentNode !== home) home.appendChild(el); }
}
/* The header text of a row ("other · C1 (36)") opens role and note: the track is selected, the Inspector shows, the section Track is open, the role has the focus. */
function hostOpenRole(name) {
  setSelTrack(name);
  if (!S.inspector) setInspector(true, false);   // a switch of the page, not a saved setting
  if (!INSSEC.open.track) { INSSEC.open.track = true; insStoreSet("dsg_ins_sec", INSSEC.open); insSecApply(); }
  const sel = document.getElementById("insRoleSel");
  if (sel) { sel.scrollIntoView({ block: "nearest" }); sel.focus({ preventScroll: true }); }
}
function insCounts() {
  const evs = hostMode() && HT.on() && HT.rowHits(INS.name) ? HT.rowHits(INS.name).map(h => h.ev) : S.events[INS.name] || [], man = evs.filter(isManual).length;   // #652: in a DAW the hits of the DAW track (HT.rowHits)
  $("#insDetected").textContent = String(evs.length - man);
  $("#insEdited").textContent = String(man);
  insFlags(evs);
  insSumRefresh();
}
/* P4-24: what the automatic rules did to this track: bleed hits out of the output (an edited or restored one is back in);
   P4-13 stage B: flam hits added; P4-10 stage 5: quiet kick hits added. Only the non-zero parts;
   nothing when all are zero. */
function insFlags(evs) {
  const row = document.querySelector("#inspector .insFlagRow"); if (!row) return;
  evs = evs || S.events[INS.name] || [];
  const out = evs.filter(e => e.bleed && !isManual(e) && !e.edited).length,
    flams = evs.filter(e => e.flam && !e.cut && !e.filtered).length,   // only flam hits in the output
    kicks = evs.filter(e => e.rescue && !e.cut && !e.filtered).length,   // only rescue hits in the output
    quietRole = S.tracks[INS.name] && S.tracks[INS.name].role === "snare" ? "Snare" : "Kick";   // P4-10 stage 7
  const parts = [];
  if (out) parts.push(`Crosstalk rules: ${out} ${out === 1 ? "hit" : "hits"} out of the output`);
  if (flams) parts.push(`Flams: ${flams} ${flams === 1 ? "hit" : "hits"} added`);
  if (kicks) parts.push(`${quietRole}: ${kicks} quiet ${kicks === 1 ? "hit" : "hits"} added`);
  const el = row.querySelector(".insFlags");
  el.textContent = parts.join(" · ");
  el.title = "Crosstalk hits are grey and leave MIDI and exports. Flam hits: second strokes of flams on a snare. Quiet hits: hits the onset detector found.";
  row.classList.toggle("hidden", !parts.length);
}
function insSource() {   // the state now; the file after one round trip (the public track record carries no path)
  const name = INS.name, t = S.tracks[name], st = $("#insState"), f = $("#insFile");
  st.textContent = t.offline ? `offline (${t.status})` : (t.source_mode || "copied");
  st.classList.toggle("offline", !!t.offline); $("#insRelink").classList.toggle("hidden", !t.offline); insSumRefresh();
  f.textContent = "…"; f.title = "";
  if (hostMode()) { f.textContent = ""; return; }   // #845: the host owns the files (the row is hidden): no cache path in the page, not even in a tooltip
  B.projectGet(S.sid).then(p => {
    if (INS.name !== name) return;
    const src = p && p.tracks && p.tracks[name] ? p.tracks[name].source : null, path = src ? (src.path || src.relative || "") : "";
    f.textContent = path ? path.replace(/^.*\//, "") : "(no file)"; f.title = path; insSumRefresh();
  }).catch(() => { if (INS.name === name) f.textContent = "?"; });
}
/* ---------------- P4-25: collapsible sections and the width of the Inspector ----------------
   The open state is kept per section (not per track) and the width in localStorage (keys dsg_ins_sec, dsg_ins_w), each read
   and written inside try/catch: without storage the defaults stand. A closed header shows a short muted summary. */
/* #699: the sections of a normal session are open (Track: role and note; Detection: Sensitivity; Velocity; Learn); everything rare is in the one fold Advanced (closed). */
const INS_SEC_ORDER = ["track", "detection", "velocity", "learn", "advanced"];
const INS_SEC_DEFAULT = { track: true, detection: true, velocity: true, learn: true, advanced: false };
const INS_W = { def: 320, min: 260, max: 480 };
const INSSEC = { open: { ...INS_SEC_DEFAULT } };
function insStoreGet(key) { try { return JSON.parse(localStorage.getItem(key)); } catch (e) { return null; } }
function insStoreSet(key, v) { try { localStorage.setItem(key, JSON.stringify(v)); } catch (e) { /* no storage: the state lasts until the next start */ } }
function insSecLoad() {
  const o = insStoreGet("dsg_ins_sec");
  if (o && typeof o === "object") for (const k of INS_SEC_ORDER) if (typeof o[k] === "boolean") INSSEC.open[k] = o[k];
}
function insSums() {
  const n = INS.name, t = S.tracks[n]; if (!t) return {};
  const p = t.params || {};
  const sh = Math.round(p.shift_samples || 0), c = lnCounts(lnLearn(lnTarget(n)));
  const num = v => Number.isFinite(+v) ? String(Math.round(+v * 10) / 10) : "?";
  const sens = Number.isFinite(p.sensitivity) ? Math.round(p.sensitivity) : Math.round(sensOf(Array.isArray(p.thresholds) && p.thresholds.length === 5 ? p.thresholds : SENS.BASE));
  return {
    track: `${nameFromNote(t.note)} (${t.note})`,   // #699: the role is the control of the row; the note is the short summary
    detection: t.follows ? `follows ${trackLabel(t.follows)}` : `sens ${sens}`,
    velocity: `${num(p.vel_lo_db)} to ${num(p.vel_hi_db)} dB`,
    learn: c.this || c.not ? `${c.this} this · ${c.not} not` : "no marks",
    advanced: [sh ? `shift ${sh > 0 ? "+" : ""}${sh} samples` : "",
      t.layer ? `${String((t.layer.source && (t.layer.source.path || t.layer.source.relative)) || "").split("/").pop()}${t.layer.on === false ? " · off" : ""}${t.layer.level_db ? ` · ${num(t.layer.level_db)} dB` : ""}` : ""].filter(Boolean).join(" · "),   // P4-7a: the layer file
  };
}
function insSumRefresh() {
  if (!INS.name) return;
  const sums = insSums();
  for (const sec of document.querySelectorAll("#inspector .insSec")) {
    const el = sec.querySelector(".insSum"); if (el) el.textContent = sums[sec.dataset.sec] || "";
  }
}
function insSecApply() {   // after a rebuild or a change of the state: aria-expanded, the class, the summaries
  for (const sec of document.querySelectorAll("#inspector .insSec")) {
    const on = !!INSSEC.open[sec.dataset.sec];
    sec.classList.toggle("open", on);
    sec.querySelector(".insSecHead").setAttribute("aria-expanded", on ? "true" : "false");
  }
  insSumRefresh();
}
function insSecToggle(id, all) {
  const on = !INSSEC.open[id];
  if (all) for (const k of INS_SEC_ORDER) INSSEC.open[k] = on; else INSSEC.open[id] = on;
  insStoreSet("dsg_ins_sec", INSSEC.open);
  insSecApply();
  if (on) { hgDraw(); if (INS.name && INSSEC.open.advanced) { lnHistDraw(INS.name); lyViewDraw(INS.name); } }   // a canvas in a closed section had no size
}
function insWidthSet(w, save) {
  w = Math.max(INS_W.min, Math.min(INS_W.max, Math.round(+w) || INS_W.def));
  $("#inspector").style.width = w + "px";
  if (save) insStoreSet("dsg_ins_w", w);
  return w;
}
function setupInspectorLayout() {   // once, at boot
  insSecLoad();
  const ins = $("#inspector");
  ins.addEventListener("click", ev => {
    const h = ev.target.closest(".insSecHead"); if (!h || !ins.contains(h)) return;
    insSecToggle(h.parentNode.dataset.sec, ev.altKey);
  });
  ins.addEventListener("keydown", ev => { if ((ev.key === "Enter" || ev.key === " ") && ev.target.closest(".insSecHead")) ev.stopPropagation(); });   // the button keeps Enter and Space (not play)
  ins.addEventListener("input", insSumRefresh);
  ins.addEventListener("change", () => setTimeout(insSumRefresh, 0));
  const w0 = insStoreGet("dsg_ins_w");
  insWidthSet(Number.isFinite(w0) ? w0 : INS_W.def, false);
  const hd = $("#insHandle");
  let drag = null;
  hd.addEventListener("pointerdown", ev => { drag = { x: ev.clientX, w: ins.getBoundingClientRect().width }; hd.setPointerCapture(ev.pointerId); hd.classList.add("drag"); ev.preventDefault(); });
  hd.addEventListener("pointermove", ev => { if (drag) insWidthSet(drag.w + ev.clientX - drag.x, false); });
  const end = ev => { if (!drag) return; drag = null; hd.classList.remove("drag"); insWidthSet(ins.getBoundingClientRect().width, true); };
  hd.addEventListener("pointerup", end); hd.addEventListener("pointercancel", end);
  hd.addEventListener("dblclick", () => insWidthSet(INS_W.def, true));
}
function setupInspector() {   // once, at boot: the name field, the Relink button and the mix controls
  setupInspectorLayout();
  const nm = $("#insName");
  nm.addEventListener("keydown", ev => {
    ev.stopPropagation();   // the page's shortcuts must not run while the user types
    if (ev.key === "Enter") { ev.preventDefault(); nm.blur(); }
    else if (ev.key === "Escape") { ev.preventDefault(); nm.value = nm.dataset.shown || nm.dataset.name || ""; nm.blur(); }
  });
  nm.addEventListener("blur", async () => {
    const from = nm.dataset.name;
    const shown = nm.dataset.shown || from;   // #558: the field holds the shown name; only a change of it renames the track
    if (from && nm.value.trim() !== shown && !(await renameTrack(from, nm.value)) && INS.name === from) nm.value = shown;
  });
  $("#insRelink").onclick = () => { if (INS.name) relinkTrack(INS.name); };
  $("#insRoleSel").onchange = ev => {   // 0.9.1: the role of the selected track
    const name = INS.name, role = ev.target.value;
    if (!name || S.tracks[name] && S.tracks[name].role === role) return;
    setTrackRole(name, role).then(ok => { if (!ok && INS.name === name) ev.target.value = S.tracks[name] ? S.tracks[name].role : ev.target.value; });
  };
  $("#insNoteOfferBtn").onclick = () => {   // 0.9.1: the note offer of a role change
    const o = INS.offer; if (!o) return;
    setTrackRole(o.name, o.role, { note: o.suggest_note, source: o.role_source });
  };
  $("#inspectorBtn").onclick = () => toggleInspector();   // P4-25: the toolbar button, the same as View > Show Inspector
}
