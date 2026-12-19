/* Drum Spike v2 — util (refactor plan step 5.1, R9 A1)
   The small page helpers with no state: $, fmt, dScale, the note names (NOTE_NAMES,
   nameFromNote, noteFromName) and the in-page confirm askConfirm. Moved verbatim from
   app.js. Plain script (no build step), loaded right after state.js, so every later
   script can use them at load time. The names stay top-level bindings (page globals). */
"use strict";

const $ = s => document.querySelector(s);
const fmt = (t, d=3) => t.toFixed(d);
/* "1 hit", "2 hits": the count with its word. Every text of the page with a count that can be 1 uses it. */
const countOf = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
const dScale = m => m === 1 ? 40 : 1;   // wheel line-mode deltas → px

/* ---------------- note names (octave floor(n/12)-2 → kick 36 = C1) ---------------- */
const NOTE_NAMES = ["C","C#","D","D#","E","F","F#","G","G#","A","A#","B"];
function nameFromNote(n){ return `${NOTE_NAMES[n%12]}${Math.floor(n/12)-2}`; }
function noteFromName(s){
  const m = /^([A-Ga-g])(#|b)?(-?\d+)$/.exec(s.trim());
  if(!m) return null;
  const base = {C:0,D:2,E:4,F:5,G:7,A:9,B:11}[m[1].toUpperCase()];
  return base + (m[2]==="#"?1:m[2]==="b"?-1:0) + 12*(parseInt(m[3])+2);
}
/* ---------------- in-page confirm (replaces window.confirm for project prompts) ---------------- */
/* #691: one button order in every dialog: Cancel on the left, the other choices in the middle, the primary choice on the
   right. The callers list their buttons in any order; the order is made here, so no dialog can differ. A destructive
   primary (a cls "danger", or an act that deletes, removes or discards) is red. */
const CONFIRM_DESTRUCTIVE = /^(delete|remove|discard|drop|erase)/;
function confirmButtonOrder(buttons) {
  const rank = b => b.act === "cancel" ? 0 : /\bprimary\b/.test(b.cls || "") ? 2 : 1;
  return buttons.map((b, i) => ({ b, i })).sort((x, y) => rank(x.b) - rank(y.b) || x.i - y.i).map(x => x.b);
}
function confirmIsDanger(b) { return /\bdanger\b/.test(b.cls || "") || (/\bprimary\b/.test(b.cls || "") && CONFIRM_DESTRUCTIVE.test(b.act || "")); }
function askConfirm(o) {
  return new Promise(resolve => {
    const m = $("#confirmModal"); $("#confirmTitle").textContent = o.title || "Confirm"; $("#confirmMsg").textContent = o.msg || "";
    const acts = $("#confirmActions"); acts.innerHTML = "";
    for (const b of confirmButtonOrder(o.buttons)) {
      const btn = document.createElement("button"); btn.className = "btn" + (b.cls ? " " + b.cls : ""); btn.textContent = b.label; btn.dataset.act = b.act;
      if (confirmIsDanger(b)) { btn.dataset.danger = "1"; btn.style.cssText = "background:var(--danger);border-color:var(--danger);color:#fff"; }   // style.css is not edited here (#691): the colour is the page's own --red
      btn.onclick = () => { m.classList.add("hidden"); resolve(b.act); };
      acts.appendChild(btn);
    }
    m.classList.remove("hidden");
  });
}
