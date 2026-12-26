/* Drum Spike - the Compare switch and the delivered state of the plugin page (DAW plugin, #745)
   As the Compare switch of Melodyne: one icon toggle in the top bar shows the hits as detected, without the hand edits, and a second press brings the edits
   back. The plugin owns the state (the shell command plugin_host_compare, plugins/ara/src/service.rs `compare_set`): with Compare on its service answers
   with the detected hits, so the lanes, the preview of a hit and the files of the delivery all follow, and the edits of the user wait in the plugin until
   Compare is off. An edit made meanwhile is refused by the plugin with a status line ("Edit: Compare shows the detected hits: switch it off to edit"), so
   no edit is lost. A new analysis of the plugin ends Compare by itself and says so.
   The second state is a small icon on the Export arrow: a check when the DAW has the last result (the last delivery was made from the hits of now), a dot when
   the page changed since, nothing before the first delivery. The plugin gives it as `delivered` in the states of the handles (plugin_deliver_state).
   With the host mode off nothing here runs: the standalone page has no new element, no new style and no new text. The CSS is in this file (one style element,
   made only in the mode). */
"use strict";

const CMP = { on: false, available: false, edits: 0, reason: "", busy: false, delivered: "none", btn: null, style: null, ready: false };
const CMP_BASE = "Compare: show the hits as detected, without your edits. Press again to see your edits (none is lost).";
const CMP_ON = "Compare is on: the lanes, the preview and the delivery show the hits as detected. Press to see your edits again. You cannot edit while it is on.";
const CMP_NEEDS = "Analyze once to compare"; // the dim state with no detected copy (#767: the copy is in the archive, so a reopened project has it)
const CMP_WHY = { busy: "the plugin is analysing" };
const CMP_AGAIN = "Compare: the plugin was analysing. Press to try again."; // #940: no event follows the end of a round, so "busy" never dims the button
const CMP_DELIVERED = {
  none: "Nothing delivered yet.",
  current: "Delivered: the DAW has the last result.",
  changed: "Changed since the last delivery: deliver again.",
};
const CMP_CSS = `
#compareBtn { position: relative; }
#compareBtn[aria-pressed="true"] { background: var(--accent); color: #fff; }
#compareBtn:disabled { opacity: .45; cursor: default; }
#exportAllBtn { position: relative; }
#exportAllBtn[data-delivered="current"]::after, #exportAllBtn[data-delivered="changed"]::after { content: ""; position: absolute; right: 1px; bottom: 1px; width: 9px; height: 9px;
  border-radius: 50%; pointer-events: none; background-repeat: no-repeat; background-position: center; background-size: 9px 9px; }
#exportAllBtn[data-delivered="current"]::after { background-color: #2f9e5f; background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'%3E%3Cpath d='M2 4.6l1.7 1.7L7 2.8' fill='none' stroke='white' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E"); }
#exportAllBtn[data-delivered="changed"]::after { background-color: #e0a030; background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'%3E%3Cpath d='M4.5 2v3' stroke='white' stroke-width='1.4' stroke-linecap='round'/%3E%3Ccircle cx='4.5' cy='6.9' r='.8' fill='white'/%3E%3C/svg%3E"); }
body.cmpOn #lanesScroll { box-shadow: inset 0 0 0 1px var(--accent); }
body.noara #compareBtn { display: none !important; }`;
const CMP_ICON = '<svg width="16" height="14" viewBox="0 0 16 14" aria-hidden="true"><circle cx="8" cy="7" r="5.6" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M8 1.4a5.6 5.6 0 0 0 0 11.2z" fill="currentColor"/></svg>';

CMP.make = function () {
  const anchor = document.getElementById("analyzeAllBtn");
  if (!anchor) return null;
  const b = document.createElement("button");
  b.id = "compareBtn"; b.className = "btn icon tgl"; b.type = "button"; b.setAttribute("aria-pressed", "false");
  b.innerHTML = CMP_ICON;
  b.addEventListener("click", () => CMP.press());
  anchor.after(b);
  return b;
};

CMP.tip = function () {
  if (CMP.on) return CMP.edits ? `${CMP_ON} ${CMP.edits} track${CMP.edits === 1 ? " has" : "s have"} edits.` : CMP_ON;
  if (!CMP.available) return CMP.reason === "busy" ? `Compare: ${CMP_WHY.busy}.` : CMP_NEEDS;
  if (CMP.reason === "busy") return CMP_AGAIN;
  return CMP.edits ? `${CMP_BASE} ${CMP.edits} track${CMP.edits === 1 ? " has" : "s have"} edits.` : CMP_BASE;
};

CMP.paint = function () {
  if (!CMP.btn) return;
  const b = CMP.btn;
  b.setAttribute("aria-pressed", CMP.on ? "true" : "false");
  b.disabled = !CMP.on && (!CMP.available || CMP.busy);
  b.title = CMP.tip();
  b.setAttribute("aria-label", CMP.on ? "Compare, on" : "Compare, off");
  document.body.classList.toggle("cmpOn", CMP.on);
  const ex = document.getElementById("exportAllBtn");
  if (ex) {
    if (ex.dataset.cmpTitle === undefined) ex.dataset.cmpTitle = ex.title;
    const d = CMP_DELIVERED[CMP.delivered] ? CMP.delivered : "none";
    ex.dataset.delivered = d;
    ex.title = `${ex.dataset.cmpTitle}\n${CMP_DELIVERED[d]}`;
  }
};

/* An answer or an event of the plugin (`plugin_host_compare`, the page event `plugin-compare`). */
CMP.apply = function (p) {
  if (!p || typeof p !== "object" || typeof p.on !== "boolean") return false;
  const was = CMP.on;
  CMP.available = !!p.available; CMP.on = p.on; CMP.edits = Number.isFinite(p.edits) ? p.edits : 0; CMP.reason = typeof p.reason === "string" ? p.reason : "";
  CMP.paint();
  return was !== CMP.on;
};

CMP.press = async function () {
  if (!hostMode() || CMP.busy || !CMP.btn || CMP.btn.disabled) return false;
  const want = !CMP.on;
  CMP.busy = true; CMP.paint();
  try {
    const a = await B.hostCompare(want);
    CMP.busy = false;
    CMP.apply(a);
    if (a && a.on === want) setMsg(want ? "Compare: the hits as detected. Your edits are kept." : "Compare is off: your edits are back.");
    else setMsg(a && a.reason === "no-detected" ? `${CMP_NEEDS}.` : `Compare: ${CMP_WHY[a && a.reason] || "not available"}`);
  } catch (e) {
    CMP.busy = false;
    setMsg(`Compare: ${errText(e)}`, "error");
  }
  CMP.paint();
  return true;
};

/* The plugin ended Compare itself (a new analysis): the page says so; the hits come back with the reload of the project. */
CMP.event = function (p) {
  const ended = CMP.on && p && p.on === false;
  CMP.apply(p);
  if (ended) setMsg("Compare is off: the plugin analysed again.");
};

CMP.delivery = function (p) {
  if (!p || typeof p !== "object" || typeof p.delivered !== "string") return;
  CMP.delivered = p.delivered;
  CMP.paint();
};

CMP.init = function () {
  if (!hostMode() || CMP.ready) return false;
  CMP.ready = true;
  if (!CMP.style) { CMP.style = document.createElement("style"); CMP.style.id = "compareStyle"; CMP.style.textContent = CMP_CSS; document.head.appendChild(CMP.style); }
  CMP.btn = CMP.make();
  CMP.paint();
  if (B.listen) B.listen("plugin-compare", p => CMP.event(p)).catch(() => {});
  if (typeof B.hostCompare === "function") B.hostCompare().then(p => CMP.apply(p), () => {});
  return true;
};

if (typeof DLV !== "undefined") {
  const take = DLV.take;
  DLV.take = function (p) { const r = take.call(DLV, p); if (r) CMP.delivery(p); return r; };
}
if (typeof hostMode === "function" && hostMode()) CMP.init();
