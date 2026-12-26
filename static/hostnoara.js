/* Drum Spike - the page of a plugin that has no ARA document (DAW plugin, #747)
   A DAW can load the plugin as a plain effect: no ARA document, no clip, nothing to analyse. The plugin knows this (the editor of an
   instance with no document answers plugin_host_states with mode "no-ara", plugins/ara/src/editor.rs unbound_states). This file only
   shows it: one short line with an icon in the empty area, the how-to per DAW in its tooltip, and no Add Tracks, Analyze or Export
   control and no drag handle, which cannot work here. Nothing runs with the host mode off, and a states answer with no mode changes nothing: the standalone
   page has no new element, no new style and no new text. The CSS is in this file (one style element, made only in the mode). */
"use strict";

const NOA = { on: false, logic: false, line: null, watch: null, style: null };
/* The commands that need tracks (ids of static/keymap.js). In the mode the panel does not list them, and their keys and menu events say the line
   instead of calling the service (noaraRefuses). */
const NOA_REFUSED = ["analyze_all", "analyze_track", "reanalyze_selection", "export", "export_again", "export_selected",
  "learn_this", "learn_not", "learn_forget_this", "learn_filter", "learn_forget", "review_next", "review_prev"];
const NOA_LABEL = "No ARA: insert as ARA extension";
const NOA_LABEL_LOGIC = "No ARA: open Logic with Rosetta";
const NOA_HOWTO_LOGIC = [
  "Logic Pro runs plugins out of process on Apple silicon, and there ARA does not work.",
  "ARA needs Rosetta: Get Info of Logic Pro > Open using Rosetta.",
  "Then insert Drum Spike ARA (ARA) on the audio track.",
].join("\n");
const NOA_HOWTO = [
  "The DAW loaded Drum Spike as a plain effect. Drum Spike needs ARA to read your audio clips, so it has nothing to show here.",
  "Load it as the ARA plugin of an audio track or clip:",
  "LUNA: load it as the ARA plugin of the audio track.",
  "Studio One: select the audio event and add Drum Spike as its ARA extension.",
  "Cubase: select the audio event, then Audio > Extensions > Drum Spike.",
  "REAPER: add it as track FX or item FX with ARA on (Preferences > Plug-ins > ARA).",
  "Logic Pro: insert \"Drum Spike ARA (ARA)\" on the audio track (under Rosetta on Apple silicon).",
  "Pro Tools: not supported yet; use the Drum Spike app.",
].join("\n");
const NOA_CSS = `
body.noara #addTracksBtn, body.noara #analyzeAllBtn, body.noara #exportAllBtn, body.noara #exportAllBtn + .sep, body.noara #dlvBar, body.noara #dlvBar + .sep,
body.noara #hstLine, body.noara #hostIntro,
body.noara #lanesScroll .empty-state.hostEmpty { display: none !important; }
#noAraLine { display: flex; align-items: center; justify-content: center; gap: 8px; padding: 28px 24px; box-sizing: border-box; max-width: 100%;
  color: var(--dim); font-size: 14px; line-height: 1.5; text-align: center; cursor: help; }
#noAraLine .noAraIcon { flex: 0 0 auto; display: inline-flex; }
#noAraLine .noAraText { min-width: 0; overflow-wrap: anywhere; }
body.hostLow #noAraLine { padding: 12px 24px; }`;

/* Called with every states answer of the plugin (HST.take is wrapped below): only mode "no-ara" does anything. */
NOA.see = function (p) {
  if (!hostMode() || !p || typeof p !== "object") return;
  const logic = p.mode === "no-ara" && p.outOfProcess === true;
  if (p.mode === "no-ara" && !NOA.on) { NOA.logic = logic; NOA.set(true); }
  else if (p.mode !== "no-ara" && NOA.on) NOA.set(false);
  else if (NOA.on && logic !== NOA.logic) { NOA.logic = logic; if (NOA.line) { NOA.line.remove(); NOA.line = null; } NOA.place(); }
};

NOA.make = function () {
  const el = document.createElement("div");
  el.id = "noAraLine"; el.setAttribute("role", "status"); el.tabIndex = 0;
  const label = NOA.logic ? NOA_LABEL_LOGIC : NOA_LABEL, howto = NOA.logic ? NOA_HOWTO_LOGIC : NOA_HOWTO;
  el.title = howto; el.setAttribute("aria-label", `${label}. ${howto.split("\n")[0]}`);
  const ic = document.createElement("span"); ic.className = "noAraIcon"; ic.setAttribute("aria-hidden", "true");
  ic.innerHTML = '<svg width="18" height="18" viewBox="0 0 18 18"><circle cx="9" cy="9" r="7.5" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M9 8v5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/><circle cx="9" cy="5.3" r="1" fill="currentColor"/></svg>';
  const tx = document.createElement("span"); tx.className = "noAraText"; tx.textContent = label;
  el.append(ic, tx);
  return el;
};

NOA.place = function () {
  const scroll = document.getElementById("lanesScroll");
  if (!NOA.on || !scroll) return;
  if (!NOA.line) NOA.line = NOA.make();
  if (NOA.line.parentNode !== scroll || scroll.firstChild !== NOA.line) scroll.insertBefore(NOA.line, scroll.firstChild);   // the page may clear and draw the lanes again
};

NOA.set = function (on) {
  NOA.on = on;
  document.body.classList.toggle("noara", on);
  if (on) {
    if (!NOA.style) { NOA.style = document.createElement("style"); NOA.style.id = "noAraStyle"; NOA.style.textContent = NOA_CSS; document.head.appendChild(NOA.style); }
    NOA.place();
    const scroll = document.getElementById("lanesScroll");
    if (scroll && !NOA.watch) { NOA.watch = new MutationObserver(() => NOA.place()); NOA.watch.observe(scroll, { childList: true }); }
  } else {
    if (NOA.watch) { NOA.watch.disconnect(); NOA.watch = null; }
    if (NOA.line) NOA.line.remove();
    if (NOA.style) { NOA.style.remove(); NOA.style = null; }
  }
};

/* True when the page is in the no-ARA mode and the command needs tracks (the panel then drops the item). */
function noaraHides(id) { return NOA.on && NOA_REFUSED.includes(id); }
/* A key or a menu event of such a command: the status line shows the line text and the caller returns, no command runs. */
function noaraRefuses(id) {
  if (!noaraHides(id)) return false;
  setMsg(NOA.logic ? NOA_LABEL_LOGIC : NOA_LABEL);
  return true;
}

if (typeof HST !== "undefined") {
  const take = HST.take;
  HST.take = function (p) { NOA.see(p); return take.call(HST, p); };
}
