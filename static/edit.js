/* Drum Spike v2 — edit (R17 step 3, #55)
   The edit/undo ownership: the undo stacks (S.undo/S.redo stay readable as accessors on S,
   exactly like PH), pushUndo/applyOp/undoStep, the SH serial queue (shSerial/edIdle), EDGEN
   and the events_edit machinery (adoptHits, edReload, edNow, edCall, edApplyOp, edDelete)
   with hitWas/delKeep. Plain script (no build step), loaded after persist.js. The functions
   stay top-level bindings: the e2e tests call undo/redo and read the stacks as page globals.
   edit -> persist is circular (an edit flushes the writes of other steps first), so
   pushEvents arrives as an injected hook: boot wires editInit({ pushEvents, voidHitDrag });
   voidHitDrag asks the input layer to void an in-flight hit drag when the stored hits
   replaced the page's list. markDirty has no caller here today (an edit writes through the
   service and refreshes from it; the 400 ms write stays with the steps that edit S.events
   in place). */
"use strict";

/* ---------------- the injected hooks ----------------
   Boot wires them (app.js); a js_unit test wires its own (tests/js_unit/). Nothing here
   reads the DOM or the backend at load time. */
const EDIT_HOOKS = {};
function editInit(deps) { if (deps) Object.assign(EDIT_HOOKS, deps); }
function editPushEvents(track) { return typeof EDIT_HOOKS.pushEvents === "function" ? EDIT_HOOKS.pushEvents(track) : Promise.resolve(); }
function editVoidHitDrag(name) { if (typeof EDIT_HOOKS.voidHitDrag === "function") EDIT_HOOKS.voidHitDrag(name); }

/* ---------------- the undo stacks ---------------- */
/* The stacks live here since step 3; S.undo and S.redo stay the way everyone reads and
   writes them (accessors on S, exactly like PH). The setter replaces the storage, so a
   captured array keeps its steps (trReload's keepStacks). */
let _undo = [], _redo = [];
Object.defineProperty(S, "undo", { enumerable: true,
  get() { return _undo; }, set(a) { _undo = Array.isArray(a) ? a : []; } });
Object.defineProperty(S, "redo", { enumerable: true,
  get() { return _redo; }, set(a) { _redo = Array.isArray(a) ? a : []; } });

/* ---------------- editing ---------------- */
/* P4-40a: every step has a `label` ("Delete Hit") and a `where` {track, t}: a hit edit, a Learn change and so on say what
   they did and where. The step gets both when it is pushed (a site may set them first: nudge, Learn). A move shows its
   `from` when it is undone (opWhere). Edit > Undo and Redo name the step (undoTitle), an undo reveals its place. A
   selection or a view change is no step: no pushUndo call exists for them (a test guards it). */
function undoMeta(op) {
  const hitT = (trk, id) => { const e = (S.events[trk] || []).find(x => x.id === id); return e ? e.t : null; };
  const at = (track, t) => ({ track: track || null, t: Number.isFinite(t) ? t : null });
  const set = (label, where) => { if (!op.label) op.label = label; if (!op.where) op.where = where; };
  switch (op.type) {
    case "del": set("Delete Hit", at(op.track, op.t)); break;
    case "toggle": set("Toggle Hit Active", at(op.track, op.t)); break;   // #242
    case "review": set("Confirm Doubtful Hit", at(op.track, op.t)); break;   // #713
    case "add": set("Add Hit", at(op.track, op.t)); break;
    case "move": set("Move Hit", at(op.track, op.to)); break;
    case "setv": set("Set Velocity", at(op.track, hitT(op.track, op.id))); break;
    case "setv-many": {   // P4-40f: one velocity gesture over several hits, one step
      const n = (op.list || []).length;
      set(`Set Velocity (${trackLabel(op.track)}, ${countOf(n, "hit")})`, at(op.track, n ? hitT(op.track, (op.list)[0].id) : null));
      break;
    }
    case "del-many": {   // #151: one Delete over a range selection
      const n = (op.list || []).length;
      set(`Delete Hits (${trackLabel(op.track)}, ${countOf(n, "hit")})`, at(op.track, n ? (op.list)[0].t : null));
      break;
    }
    case "move-many": {   // #151: one nudge over a range selection
      const n = (op.list || []).length;
      set(`Nudge Hits (${trackLabel(op.track)}, ${countOf(n, "hit")})`, at(op.track, n ? (op.list)[0].from : null));
      break;
    }
    case "shift": set("Shift Hits", at(op.track, null)); break;
    case "repick": set("Re-pick Hits", at(op.track, null)); break;
    case "reanalyze": set(`Re-analyze Selection (${trackLabel(op.track)}, ${fmt((op.t0), 3)} to ${fmt((op.t1), 3)} s)`, at(op.track, op.t0)); break;   // #265
    case "loud": set("Set Loudness Range", at(op.track, null)); break;
    case "learn": set("Learn Change", at(op.track, null)); break;
    case "group": { const f = op.steps[0]; undoMeta(f); set(op.label || f.label || "Edit", f.where); break; }   // #555: one step of a DAW track that holds the steps of its sources
    case "trkdel": set(`Remove Track ${trackLabel(op.name)}`, at(op.name, null)); break;
    case "note": set("Set MIDI Note", at(op.track, null)); break;   // #577: a note step of Load Preset (host mode only)
    case "role": set(`Set Role (${trackLabel(op.track)})`, at(op.track, null)); break;
    case "tempo": set(/^bar 1/.test(op.what || "") ? "Set Bar 1" : op.what ? op.what.charAt(0).toUpperCase() + op.what.slice(1) : "Tempo Map Change", at(null, null)); break;
    case "vel": {
      const name = Object.keys(op.tracks || {})[0], id = name ? Object.keys(op.tracks[name].after)[0] : null;
      set("Recompute Velocities", at(name, id === undefined ? null : hitT(name, id)));
      break;
    }
    default: set("Edit", at(null, null));
  }
  return op;
}
async function noteApplyOp(op, reverse) {   // #577: the undo and the redo of a note that Load Preset set
  if (op.sid !== S.sid) { setMsg("That project is not the open one"); return false; }
  const n = reverse ? op.before : op.after;
  const gone = answerGone();
  try { await B.setNote(op.sid, op.track, n); } catch (e) { if (!await gone()) setMsg(`Note failed: ${errText(e)}`, "error"); return false; }
  if (await gone()) return false;
  if (S.tracks[op.track]) { S.tracks[op.track].note = n; refreshHeadNote(op.track); if (INS.name === op.track) syncInspector(true); }
  setDirtyState(true);
  return true;
}
function opWhere(op, isUndo) { return op.type === "move" && isUndo ? { track: op.track, t: op.from } : (op.where || { track: null, t: null }); }
function stepText(op, isUndo) {   // "Delete Hit (s top, 12.345 s)"
  const w = opWhere(op, isUndo), parts = [];
  if (w.track) parts.push(trackLabel(w.track));   // #575
  if (w.t !== null && w.t !== undefined) {
    const st = w.track && typeof HT !== "undefined" && HT.on() ? HT.songTime(w.track, w.t) : null;   // #721: in a DAW the text names the song time of the hit, as the info line does; a hit in no clip keeps the time in the file
    parts.push(`${(st ?? w.t).toFixed(3)} s`);
  }
  return (op.label || "Edit") + (parts.length ? ` (${parts.join(", ")})` : "");
}
const UNDO_FEEDBACK_MS = 2000;   // #691: how long "Undid: ..." / "Redid: ..." stays in the status bar
function undoTitles() {   // the texts of Edit > Undo and Edit > Redo: the step each one takes, or the plain word
  const u = S.undo[S.undo.length - 1], r = S.redo[S.redo.length - 1];
  return { undoTitle: u ? `Undo ${stepText(u, true)}` : "Undo", redoTitle: r ? `Redo ${stepText(r, false)}` : "Redo" };
}
function undoShell() { if (window.DSShell && DSShell.sync) DSShell.sync(); }
function pushUndo(op) { undoMeta(op); S.undo.push(op); if (S.undo.length>300) S.undo.shift(); S.redo.length = 0; undoShell(); }
function undoReveal(op, isUndo) {   // after an undo or redo: the track is selected, the hit is selected, the view shows the place
  const w = opWhere(op, isUndo);
  if (!w.track || !S.tracks[w.track]) return;
  if (S.selTrack !== HT.homeFor(w.track)) setSelTrack(w.track);
  if (w.t === null || w.t === undefined) return;
  const evs = S.events[w.track] || [];
  let j = op.id ? evs.findIndex(e => e.id === op.id) : -1;
  if (j < 0) { let best = 0.005; evs.forEach((e, i) => { if (Math.abs(e.t - w.t) < best) { best = Math.abs(e.t - w.t); j = i; } }); }
  if (j >= 0) S.sel = { track: w.track, index: j };
  const wt = HT.on() ? HT.songTime(w.track, w.t) : w.t;   // #555: the view is song time
  if (wt !== null && (wt < S.view.t0 || wt > S.view.t1)) centerOn(wt);
  invalidateHits(w.track); updateStatus();
}
function applyOp(op, reverse, inGroup) {   // a step of the service (shift, add, del, move, setv) answers a promise: true when it was applied
  if (op.type === "group") return groupApplyOp(op, reverse);   // #555: the steps of the sources of a DAW track, one undo step
  if (op.type === "vel") { DSShell.applyVel(op, reverse); updateStatus(); return; }   // P3-4b: Recompute Velocities, all tracks in one step
  if (op.type === "learn") return lnApplyOp(op, reverse, inGroup);   // P4-6a: a Learn mark, removal, flip or Forget; #587: inside a group it answers when the service did (undefined otherwise, as before)
  if (op.type === "tempo") { tmApplyOp(op, reverse); return; }   // P4-8: a change of the tempo and meter map
  if (op.type === "loud") { hgApplyLoudOp(op, reverse); return; }   // P4-3: the loudness histogram (floor, ceiling, cut)
  if (op.type === "trkdel") return trApplyOp(op, reverse);   // P4-39a: Track > Remove Track
  if (op.type === "note") return noteApplyOp(op, reverse);   // #577: Load Preset (host mode only)
  if (op.type === "role") return roleApplyOp(op, reverse);   // 0.9.1: the role of a track (Inspector)
  if (op.type === "shift") return shiftApplyOp(op, reverse);   // P4-9: the Hitpoint shift
  if (op.type === "params") { hgApplyParamsOp(op, reverse); return; }   // #232: a stored detection setting (the refine window)
  if (op.type === "repick") { hgApplyRepickOp(op, reverse); return; }   // P4-3: a stored re-pick of the Sensitivity histogram
  if (op.type === "reanalyze") { raApplyOp(op, reverse); return; }   // #265: a Re-analyze Selection (the hits of the range)
  return edApplyOp(op, reverse);   // P4-9 stage 2: add, del, move, setv: events_edit
}
/* P4-9 stage 2 (fix round items b and c): a step moves to the other stack after the service applied it, so a refused
   undo or redo leaves the stacks as the service is. While a shift or an edit is on its way, an undo or a redo joins the
   same queue and runs after it (it takes the step that is on top then); the other waits (tm, ln, hg) still drop it with a
   message, because their own busy flags have no hook that could run it later. */
/* #555: a DAW track with several sources changes a setting of all of them as ONE undo step: the step holds the step of each source. Undo takes them back
   in the reverse order, redo does them again in order; a refused one stops the group (the stacks stay as the service is). pushGroup makes the entry; with one
   step (a standalone project, or a row with one source) it is that step itself, so the standalone undo path is the one of today. */
async function groupApplyOp(op, reverse, apply) {   // all or nothing: a refused step takes the steps before it back, so the stacks stay as the service is
  const list = reverse ? op.steps.slice().reverse() : op.steps, done = [];
  const run = async (s, rev) => { try { const r = (apply || applyOp)(s, rev, true); return r === false ? false : r && typeof r.then === "function" ? !!(await r) : true; } catch (e) { return false; } };
  const nameOf = s => trackLabel(s.track || (s.where && s.where.track) || "");
  const sid = S.sid;   // #921: not the load generation: a step of a group (a role) loads the project itself
  for (const s of list) {
    if (await run(s, reverse)) { done.push(s); continue; }
    if (sid !== S.sid) return false;
    const gone = typeof lnGoneTake === "function" && lnGoneTake();   // #610: the service no longer holds the Learn copies of this step
    const stuck = [];   // #587: a step that cannot be taken back is reported, not dropped
    for (const d of done.reverse()) if (!(await run(d, !reverse))) stuck.push(d);
    if (gone && !stuck.length) { setMsg(`${reverse ? "Undo" : "Redo"} is not possible: the Learn data is no longer in memory`, "error"); return false; }   // one clear line, nothing lost, the step stays on its stack
    setMsg(`${reverse ? "Undo" : "Redo"}: a step of ${nameOf(s)} was refused; ${stuck.length ? `${stuck.length === 1 ? "a step" : `${stuck.length} steps`} before it could not be taken back (${stuck.map(nameOf).join(", ")}): check the hits` : "the steps before it were taken back"}`, stuck.length ? "error" : undefined);
    return false;
  }
  return true;
}
function pushGroup(label, steps) {
  if (steps.length === 1 || HT.fault === "no-group") { for (const s of steps) pushUndo(s); return; }   // no-group: the fault run (one entry for each source)
  pushUndo({ type: "group", label, steps });
}
function edOwns(op) { return !!op && (op.type === "group" ? op.steps.some(edOwns) : false) || !!op && (op.type === "trkdel" || op.type === "shift" || op.type === "add" || op.type === "del" || op.type === "move" || op.type === "setv" || op.type === "setv-many" || op.type === "del-many" || op.type === "move-many" || op.type === "toggle" || op.type === "review"); }
async function undoStep(isUndo) {
  const from = isUndo ? S.undo : S.redo, to = isUndo ? S.redo : S.undo, op = from[from.length - 1];
  if (tmUndoWaits() || lnUndoWaits() || hgUndoWaits(op) || !op) return;
  const r = applyOp(op, isUndo);
  if (r && typeof r.then === "function" && !(await r)) return;   // refused: the step stays where it was
  const i = from.lastIndexOf(op);
  if (i < 0) return;   // a new edit cleared the redo stack meanwhile
  from.splice(i, 1); to.push(op);
  undoReveal(op, isUndo);
  setMsg(`${isUndo ? "Undid" : "Redid"}: ${stepText(op, isUndo)}`, "info", UNDO_FEEDBACK_MS);   // #691: the same label as Edit > Undo History, for 2 s
  undoShell(); cleanCheckSoon();
  return true;
}
function undoRedo(isUndo) {   // answers a promise: true when a step moved
  const stack = isUndo ? S.undo : S.redo;
  if (SH.pending || edOwns(stack[stack.length - 1])) return shSerial(() => undoStep(isUndo));
  return undoStep(isUndo).catch(e => { setMsg(errText(e)); return false; });
}
/* P4-40a point 4: Edit > Undo History. The steps newest first: the undone ones (grey) above, then the done ones. A click takes
   the steps back (a done one) or forward (an undone one) up to and with that row, one after the other. */
function undoHistoryRows() {
  const rows = [];
  S.redo.forEach((op, j) => rows.push({ op, redo: true, count: S.redo.length - j }));
  for (let k = S.undo.length - 1; k >= 0; k--) rows.push({ op: S.undo[k], redo: false, count: S.undo.length - k });
  return rows.slice(0, 40);
}
async function undoSteps(isUndo, count) {
  let n = 0;
  for (let tries = 0; n < count && tries < 40; tries++) {
    const stack = isUndo ? S.undo : S.redo, before = stack.length;
    if (!before) break;
    await undoRedo(isUndo);
    if (stack.length < before) { n++; tries = 0; } else await new Promise(r => setTimeout(r, 100));   // refused while a write is on its way: wait
  }
  return n;
}
function undo() { undoRedo(true); }
function redo() { undoRedo(false); }

function settleEvents(name) { return hasPendingWrite(name) ? editPushEvents(name) : Promise.resolve(); }   // the service reads the stored hits (pushEvents arrives as the injected hook)
/* P4-9 stage 2: the service calls that change the hits (a shift, a hit edit, the undo and redo of both) go through one queue
   (shSerial): one after the other, in the order the user made them; SH.pending counts the calls queued or running (a re-pick,
   a save and an export wait for it). Each call reads what it needs when it runs, not when it was asked. */
const SH = { pending: 0, chain: Promise.resolve() };
function shSerial(call) {
  SH.pending++;
  const next = SH.chain.then(call).catch(e => { setMsg(errText(e)); return false; }).finally(() => { SH.pending--; });
  SH.chain = next;
  return next;
}
async function edIdle() { while (SH.pending) await SH.chain; }   // outside the queue only (a call in the queue would wait for itself)

/* P4-9 stage 2: the hit edits (add, move, delete, velocity, and the undo and redo of them) are events_edit calls. The page asks
   (edCall with a plan made when the call runs: the ops, the ids it needs for the hits, the undo step), the service changes
   the stored hits, the page shows them (events_get) and pushes the undo step after that. A refused call changes nothing and
   makes no step. The 400 ms write (markDirty) stays for the other steps (velocity map, re-pick undo, Learn); an edit sends
   those writes first (settleEvents), a save, an export and a re-pick wait for the edits (flushEvents, edIdle).
   A hit drag shows the hit at the pointer on the page's copy and commits one move on release. */
/* #389: who makes the hit edits: "person" (the keyboard, the menu, the mouse) or "agent" (a window.DSAgent helper).
   The training record of the edit says it (`by`). The DSAgent helpers set it around their await; a queued edit that
   runs inside that window is the agent's. */
let _editBy = "person";
function setEditBy(by) { _editBy = by; }
function editBy() { return _editBy; }

const EDGEN = {};   // track -> counter: the page's list of a track was replaced by the stored hits (a drag in progress is void then)
function adoptHits(raw, old, drop, make) {   // the stored hits with page ids: the hits the call did not touch keep theirs (undo steps)
  const gone = new Set(drop || []), pool = new Map();
  for (const e of old) if (!gone.has(e.id)) { const a = pool.get(e.t); if (a) a.push(e.id); else pool.set(e.t, [e.id]); }
  const fresh = normEvents(raw), left = [];
  fresh.forEach(e => { const a = pool.get(e.t); if (a && a.length) e.id = a.shift(); else left.push(e); });
  const want = (make || []).slice();
  for (const e of left) {
    const k = want.findIndex(([t]) => Math.abs(t - e.t) < 1e-6);
    e.id = k >= 0 ? want.splice(k, 1)[0][1] : newId();
  }
  return fresh;
}
async function edReload(sid, name) {   // after a refused call: the page shows what the service holds
  try {
    if (sid !== S.sid || !S.tracks[name]) return;
    const gone = answerGone(), r = await B.events(sid, name);
    if (await gone()) return;
    S.events[name] = adoptHits(r, S.events[name] || [], [], []);
    EDGEN[name] = (EDGEN[name] || 0) + 1;
    invalidateHits(name); refreshCounts(name); updateStatus();
  } catch (e) { /* the next load shows them */ }
}
async function edNow(name, mk, before) {   // true when the service applied the plan mk() made; mk(evs) -> null (nothing to do) or {ops, drop, make, sel, step, msg}
  const sid = S.sid, gone = answerGone();
  if (!sid || !S.tracks[name]) return false;
  if (analysisRunning) { jobNote("hit edits are refused while an analysis runs"); return false; }
  if (hgRepickBusy()) { setMsg("Edit not applied: a re-pick is being stored"); return false; }
  if (LN.busy > 0) { setMsg("Edit not applied: a Learn change is running"); return false; }   // P4-6c: its answer replaces the hit list; a Learn call that still waits for the edits on their way does not refuse them (they run first)
  if (hasPendingWrite(name)) { if (before) before(); try { await settleEvents(name); } catch (e) { if (!await gone()) setMsg(`Edit: ${errText(e)}`, "error"); return false; } }   // the 400 ms writes of other steps reach the service first; #249 R02: a refused one refuses the edit
  if (await gone()) return false;
  const pl = mk(S.events[name] || []);
  if (!pl) return false;
  let r;
  const training = trainingOn() && (!!pl.step && pl.step.type !== "review" || !!pl.confirm);   // #343: a plan with an undo step is the owner's correction (a confirm too, #354); an undo or redo (no step) is not; #713: a doubtful-hit confirmation logs through its own `confirm` call
  const view = training ? trainingView(name) : null;   // #353: the view rides with the training flag
  const by = training ? editBy() : null;   // #389: person or agent, read when the call runs
  try { r = await storeWrite(() => rowRetry(() => B.eventsEdit(sid, name, pl.ops, training, view, by), sid)); }   // #900: behind the writes on their way
  catch (e) { if (await gone()) return false; setMsg(`Edit: ${errText(e)}`); await edReload(sid, name); return false; }
  if (training) trainingNote(r);
  if (await gone()) return false;
  if (pl.done) pl.done(r);   // #144: the plan reads the answer (where a snapped hit landed)
  const old = S.events[name] || [], cur = S.sel && S.sel.track === name ? (old[S.sel.index] || {}).id : undefined;
  let fresh;
  try { fresh = adoptHits(await B.events(sid, name), old, pl.drop, pl.make); }
  catch (e) { if (!await gone()) setMsg(`Edit: ${errText(e)}`); return false; }
  if (await gone()) return false;
  S.events[name] = fresh; EDGEN[name] = (EDGEN[name] || 0) + 1;
  const want = pl.sel !== undefined ? pl.sel : cur;
  if (want !== undefined) { const j = want ? fresh.findIndex(x => x.id === want) : -1; S.sel = j >= 0 ? { track: name, index: j } : null; }
  if (pl.step) pushUndo(pl.step);
  if (pl.confirm) {   // #354: the document is unchanged: no undo step, no dirty mark, a drag goes on
    invalidateHits(name); refreshCounts(name); updateStatus();
  } else {
    if (!pl.drag) editVoidHitDrag(name);   // the list was replaced: a drag in progress is void (the hook asks the input layer)
    setDirtyState(true); invalidateHits(name); refreshCounts(name); updateStatus();
  }
  if (pl.ops && pl.ops.some(op => op.op === "add" || op.op === "delete" || op.op === "move")) suspendFollowForEdit();   // P4-wf10
  const shared = !pl.confirm && pl.ops && pl.ops.length && typeof HST !== "undefined" ? HST.sharedTell(name) : "";   // #872: a clone shares the hits: the first edit says so
  if (pl.msg) setMsg(shared ? `${pl.msg} (${shared})` : pl.msg);
  else if (shared) setMsg(`${trackLabel(name)}: ${shared}`);
  reloadFollowers(Array.isArray(r && r.followers) ? r.followers : followersOf(name));
  return true;
}
function edCall(name, mk, before) { return shSerial(() => edNow(name, mk, before)); }
/* #698: one gesture over the hits of several tracks (a box selection) is ONE undo step. The jobs run one after the other in one queue
   entry; each job is an edNow call that pushes its own step; the steps of the jobs are then one group step (undo takes them back in the reverse
   order, all or nothing: groupApplyOp). One job: its step stays as it is. Answers the number of jobs the service applied.
   #892: with `nothing` the gesture itself is all or nothing: the jobs answer true (applied), false (refused) or null (nothing to do there)
   and carry `track`. After a refusal the calls before it are taken back and the answer is null. `nothing` is the message then, a function of
   the name of the refusing track. The service has one call per track, and the plugin checks each call by its track name, so the page does this. */
function edMany(label, jobs, nothing) {
  return shSerial(async () => {
    const mark = S.undo[S.undo.length - 1], redo = S.redo.slice(), gone = answerGone(); let ok = 0, refused = null;
    for (const job of jobs) {
      const r = await job();
      if (r) ok++;
      else if (nothing && r === false) { refused = job.track; break; }
    }
    if (await gone()) return null;   // #921: the stacks are not the ones of this gesture any more
    const added = S.undo.splice(S.undo.lastIndexOf(mark) + 1);   // by the last old step, not by the length: a full stack drops its oldest step on a push
    if (refused !== null) { await edTakeBack(label, added, redo, nothing(trackLabel(refused))); return null; }
    if (added.length === 1) { S.undo.push(added[0]); undoShell(); }
    else if (added.length > 1) pushUndo({ type: "group", label, steps: added });
    return ok;
  });
}
/* #892: the way back of a refused gesture, in the queue. `steps` are the steps of the calls the service applied; `redo` is the redo stack of
   before them (a gesture that changed nothing keeps it). The service can refuse the way back too: those changes stay, the page shows them and
   they stay one undo step, so Undo takes them back later. */
async function edTakeBack(label, steps, redo, msg) {
  const stuck = [], gone = answerGone();
  for (const s of steps.slice().reverse()) if (!(await edApplyOp(s, true))) stuck.unshift(s);
  if (await gone()) return;
  if (!stuck.length) {
    S.redo = redo; undoShell(); cleanCheckSoon();
    setMsg(msg, "error");
    return;
  }
  for (const s of stuck) await edReload(S.sid, s.track);
  pushUndo(stuck.length === 1 ? stuck[0] : { type: "group", label, steps: stuck });
  setMsg(`Only a part changed: ${stuck.map(s => trackLabel(s.track)).join(", ")}. Use Undo to take it back.`, "error");
}
/* #899: the way back of a refused action on a DAW row whose calls are not the hit edits (re-pick, loudness range, refine window, shift, Learn
   copies). The undo steps of these actions are no way back: most answer before the service did, and they hold the page's hits, not the stored ones.
   So the page reads what the service and itself hold before the first call (rowSnap) and writes it again after a refusal (rowBack). */
const rowCopy = x => x === undefined ? undefined : JSON.parse(JSON.stringify(x));
const rowSame = (a, b) => JSON.stringify(a) === JSON.stringify(b);
async function rowRead(sid, name) {   // the stored hits, parameters and Learn marks of one audio file
  const t = (await B.tracks(sid)).tracks[name], r = await B.events(sid, name);
  return { events: Array.isArray(r) ? r : (r && r.events) || [], params: t.params || {}, learn: t.learn || null };
}
async function rowSnap(names) {   // the writes on their way go first
  const sid = S.sid, files = [];
  for (const name of names) {
    await settleEvents(name);
    const t = S.tracks[name];
    files.push({ name, stored: await rowRead(sid, name),
      page: { events: (S.events[name] || []).map(e => ({ ...e })), params: rowCopy(t.params), learn: rowCopy(t.learn) } });
  }
  return { sid, files };
}
async function rowRestoreFile(sid, name, old) {
  const now = await rowRead(sid, name), t = S.tracks[name], p = old.params;
  if (!t.follows && !rowSame(now.learn, old.learn)) await rowRetry(() => B.learnSet(sid, name, old.learn, old.events), sid);
  else if (!t.follows && !rowSame(now.events, old.events)) await rowRetry(() => B.setEvents(sid, name, { events: old.events }), sid);
  if (rowSame(now.params, p)) return;
  if (t.follows && Number.isFinite(p.vel_lo_db)) await rowRetry(() => B.velocitySet(sid, name, p.vel_lo_db, p.vel_hi_db, p.vel_cut_db, null), sid);   // its hits are derived again
  await rowRetry(() => B.paramsSet(sid, name, p), sid);
}
function rowShow(name, page) {   // the page's copy of one file; the params object stays the same one (the Inspector holds it)
  const t = S.tracks[name];
  if (page.params) { t.params = t.params || {}; for (const k of Object.keys(t.params)) delete t.params[k]; Object.assign(t.params, rowCopy(page.params)); }
  else delete t.params;
  if (page.learn) t.learn = rowCopy(page.learn); else delete t.learn;
  S.events[name] = page.events.map(e => ({ ...e })); EDGEN[name] = (EDGEN[name] || 0) + 1;
  delete HG.ghosts[name];
  invalidateHits(name); refreshCounts(name); lnScoreDrop(name); lnRedraw(name);
}
/* After a refusal of `file`: every file as before, and a message that names it. A file that the service does not take back keeps its
   change: the page shows the stored state, and its steps are one undo step. `steps` are the steps of the calls that the service applied. */
async function rowBack(label, snap, file, steps) {
  const { sid } = snap, stuck = [];
  for (const f of snap.files) cancelWrite(f.name);   // rowSnap sent the older writes: what waits now is of the refused action
  for (const f of snap.files) {
    if (sid !== S.sid || !S.tracks[f.name]) return;
    try { await rowRestoreFile(sid, f.name, f.stored); rowShow(f.name, f.page); }
    catch (e) {
      stuck.push(f.name);
      try { const now = await rowRead(sid, f.name); rowShow(f.name, { ...now, events: adoptHits(now.events, f.page.events, [], []) }); } catch (e2) { /* the next load shows them */ }
    }
    await reloadFollowers(followersOf(f.name));
  }
  if (sid !== S.sid) return;   // #921: the last restore ran into another project
  if (snap.files.some(f => f.name === INS.name)) syncInspector(true);
  if (!pendingWriteTracks().length) evFailSet(false);
  lnInspector(); updateStatus(); setDirtyState(true); cleanCheckSoon();
  if (!stuck.length) { setMsg(`Nothing changed: ${lnFileText(file)} refused the change.`, "error"); return; }
  const left = steps.filter(s => stuck.includes(s.track));
  if (left.length) pushGroup(label, left);
  setMsg(`Only a part changed: ${stuck.map(lnFileText).join(", ")}. ${left.length ? "Use Undo to take it back." : "Check the hits."}`, "error");
}
const edIndex = (evs, id) => evs.findIndex(e => e.id === id);
function edApplyOp(op, reverse) {   // applyOp: the ops of a step, forward or back (runs in the queue)
  if (op.type === "setv-many") {   // P4-40f: one velocity gesture over several hits
    return edNow(op.track, evs => {
      const ops = [];
      for (const s of op.list || []) {
        const j = edIndex(evs, s.id);
        if (j < 0) { setMsg(`${reverse ? "Undo" : "Redo"}: the hit is not there any more`); return null; }
        ops.push({ op: "velocity", index: j, v: reverse ? s.from : s.to, edited: true, ...(reverse && s.was ? { was: s.was } : {}) });   // R05: the undo restores the hit's field presence
      }
      return { ops };
    });
  }
  if (op.type === "del-many") {   // #151: one Delete over a range selection: the undo puts every hit back as it was stored (byte-identical), the redo deletes them again
    return edNow(op.track, evs => {
      if (!reverse) {
        const ops = [];
        for (const s of op.list || []) {
          const j = edIndex(evs, s.id);
          if (j < 0) { setMsg("Redo: the hit is not there any more"); return null; }
          ops.push({ op: "delete", index: j });
        }
        return { ops, drop: (op.list || []).map(s => s.id) };
      }
      return { ops: (op.list || []).map(s => ({ op: "add", t: s.t, v: s.v, ...(s.added ? {} : { added: false }), ...(s.orig !== undefined ? { orig: s.orig } : {}), ...(s.keep ? { keep: s.keep } : {}) })),
        make: (op.list || []).map(s => [s.t, s.id]) };
    });
  }
  if (op.type === "move-many") {   // #151: one nudge over a range selection
    return edNow(op.track, evs => {
      const ops = [];
      for (const s of op.list || []) {
        const j = edIndex(evs, s.id);
        if (j < 0) { setMsg(`${reverse ? "Undo" : "Redo"}: the hit is not there any more`); return null; }
        ops.push({ op: "move", index: j, t: reverse ? s.from : s.to, ...(reverse && s.was ? { was: s.was } : {}) });   // R05
      }
      return { ops, drop: (op.list || []).map(s => s.id), make: (op.list || []).map(s => [reverse ? s.from : s.to, s.id]) };
    });
  }
  if (op.type === "toggle") {   // #242: Toggle Hit Active: forward to the step's `to`, back to the flags `was` holds
    return edNow(op.track, evs => {
      const j = edIndex(evs, op.id);
      if (j < 0) { setMsg(`${reverse ? "Undo" : "Redo"}: the hit is not there any more`); return null; }
      if (reverse) return { ops: [{ op: "toggle", index: j, keep: op.was.keep, deactivated: op.was.deactivated, was: op.was }], sel: op.id };
      return { ops: [{ op: "toggle", index: j, keep: op.to.keep, deactivated: op.to.deactivated }], sel: op.id };
    });
  }
  if (op.type === "review") {   // #713: a confirmation (Y): undo takes the mark `reviewed` off, redo sets it; the step only ever starts from "not confirmed"
    return edNow(op.track, evs => {
      const j = edIndex(evs, op.id);
      if (j < 0) { setMsg(`${reverse ? "Undo" : "Redo"}: the hit is not there any more`); return null; }
      return { ops: [{ op: "review", index: j, reviewed: !reverse }], sel: op.id };
    });
  }
  const id = op.id, label = reverse ? "Undo" : "Redo";
  const mk = evs => {
    const j = edIndex(evs, id);
    if (op.type === "add" && !reverse || op.type === "del" && reverse) {   // the hit comes back and is selected again
      const e = op.type === "add" ? { t: op.t, v: op.v } : { t: op.t, v: op.v, ...(op.added ? {} : { added: false }), ...(op.orig !== undefined ? { orig: op.orig } : {}), ...(op.keep ? { keep: op.keep } : {}) };
      return { ops: [{ op: "add", ...e }], make: [[op.t, id]], sel: id };
    }
    if (j < 0) { setMsg(`${label}: the hit is not there any more`); return null; }
    if (op.type === "add" || op.type === "del") return { ops: [{ op: "delete", index: j }], drop: [id] };
    if (op.type === "move") { const to = reverse ? op.from : op.to; return { ops: [{ op: "move", index: j, t: to, ...(reverse && op.was ? { was: op.was } : {}) }], drop: [id], make: [[to, id]] }; }
    return { ops: [{ op: "velocity", index: j, v: reverse ? op.from : op.to, edited: true, ...(reverse && op.was ? { was: op.was } : {}) }] };   // setv; R05: the undo restores the field presence, the redo marks the hit edited again (like the setv-many list branch)
  };
  return edNow(op.track, mk);
}
/* R05: the field presence of a hit before an edit (the page's copy of the reserved flags; `orig` and
   `rise` ride along as values). The undo sends it as `was` on the inverse op, so the service puts the
   hit back byte-identical (`undo(edit(doc)) == doc`): an edited flag a hand velocity or a restore
   added goes away again, a moved hit's `orig` comes back (or goes), a stripped cut, bleed or
   filtered mark returns. Every field the forward op can add or take off is in the map, also when
   the hit did not have it. */
function hitWas(e) {
  return { orig: e.orig === undefined ? null : e.orig, edited: !!e.edited, cut: !!e.cut, bleed: !!e.bleed, filtered: !!e.filtered,
    learned: !!e.learned, roll: !!e.roll, flam: !!e.flam, rescue: !!e.rescue, keep: !!e.keep, deactivated: !!e.deactivated, reviewed: !!e.reviewed, rise: e.rise !== undefined };
}
function delKeep(raw) {   // P4-40a: the stored fields of a deleted hit besides t, v, orig and added (the page's own list drops some, e.g. rise_db); the undo gives them back. #154: the stored `id` too, so the undo of a delete restores the hit byte-identically
  const out = {};
  for (const [k, v] of Object.entries(raw || {})) if (!["t", "v", "orig", "added"].includes(k)) out[k] = v;
  return Object.keys(out).length ? out : undefined;
}
function edDelete(trk, id) {   // delete the hit with this id (the key, the right-click)
  // the read of the stored hits is inside the queue: SH.pending counts the delete from the moment it is asked (edits_done waits for it)
  return shSerial(async () => {
    const gone = answerGone();
    let stored = [];   // the service's hits: the step keeps the fields of the hit as they are stored
    try {
      if (S.sid && (S.events[trk] || []).some(x => x.id === id)) { if (hasPendingWrite(trk)) await settleEvents(trk); const r = await B.events(S.sid, trk); stored = Array.isArray(r) ? r : (r && r.events) || []; }
    } catch (e) { stored = []; }
    if (await gone()) return false;
    return edNow(trk, evs => {
      const j = edIndex(evs, id);
      if (j < 0) return null;
      const e = evs[j], raw = stored.find(x => Math.abs(x.t - e.t) < 1e-9);
      return { ops: [{ op: "delete", index: j }], drop: [id], sel: null,
        step: { type: "del", track: trk, id, t: e.t, v: e.v, added: !!e.added, ...(e.orig !== undefined ? { orig: e.orig } : {}), keep: delKeep(raw) } };
    });
  });
}
/* #354: Hits > Confirm Hit (Training Mode): the selected hit is reviewed and right where it is. The request is one
   `confirm` op, the service applies nothing — the document, its dirty flag and the undo history stay as they were —
   and logs one record; the status line reads one record more (trainingNote). No undo step: there is nothing to undo. */
function confirmHit() {
  if (hostAbsent("agent")) return;   // #539: Confirm Hit is a Training Mode command
  if (!S.sel) { setMsg("No hit selected"); return; }
  const trk = S.sel.track, id = ((S.events[trk] || [])[(S.sel || {}).index] || {}).id;
  if (followerLocked(trk)) return;   // P3-18
  if (id === undefined) { setMsg("No hit selected"); return; }
  return edCall(trk, evs => {
    const j = edIndex(evs, id);
    if (j < 0) { setMsg("The hit is not there any more"); return null; }
    return { ops: [{ op: "confirm", index: j }], confirm: true, sel: id,
      msg: "hit confirmed: logged as reviewed, right where it is" };
  });
}
