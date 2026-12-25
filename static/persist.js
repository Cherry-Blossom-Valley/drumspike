/* Drum Spike v2 — persist (R17 step 2, #55)
   The debounced event writes and the dirty tracking: saveTimers, _editSeq, eventsBody,
   pushEvents, markDirty, flushEvents, cancelEvents, the refused-write banner (evFailSet,
   evFailShow, #249 R02) and the clean check (P4-40a). Plain script (no build step), loaded
   after state.js. The functions stay top-level bindings: the e2e tests call markDirty and
   flushEvents and read saveTimers as page globals.
   persist <-> edit is circular (flushEvents waits for edIdle, edit.js calls pushEvents),
   so edIdle arrives as an injected hook: app.js wires it in boot with persistInit({ edIdle });
   edit.js owns edIdle since step 3. */
"use strict";

/* ---------------- the injected hooks ----------------
   Boot wires them (app.js); a js_unit test wires its own (tests/js_unit/). Nothing here
   reads the DOM or the backend at load time. */
const PERSIST_HOOKS = {};
function persistInit(deps) { if (deps) Object.assign(PERSIST_HOOKS, deps); }
function repickIdleHook() { return typeof PERSIST_HOOKS.repickIdle === "function" ? PERSIST_HOOKS.repickIdle() : Promise.resolve(); }
function edIdleHook() { return typeof PERSIST_HOOKS.edIdle === "function" ? PERSIST_HOOKS.edIdle() : Promise.resolve(); }

/* ---------------- #921: an answer belongs to the load that asked ----------------
   A call is made for the open project and its tracks. Take `const gone = answerGone()` before the call and ask `if (await gone()) return;`
   after every await, also in the catch: the answer of another project, or of a load that another one replaced (a removed or renamed track
   is one), is dropped: no state write, no undo step, no dirty flag, no error. A call that changes which projects or tracks there are
   (rename, remove, close) goes through projectChange: the service knows the change before the page does, so the check waits for it. */
let _change = null;
function projectChange(call) { _change = call; return call; }
function answerGone() {
  const gen = () => typeof loadGen === "function" ? loadGen() : 0, sid = S.sid, asked = gen();
  return async () => {
    if (_change) await _change.catch(() => {});
    return sid !== S.sid || asked !== gen();
  };
}

/* ---------------- the clean check ---------------- */
/* P4-40a point 2: a dirty project whose document is the saved one again is clean again. The service compares the documents
   (project_clean_check), so a step the stacks do not know about cannot fool it. It runs after the writes on their way. */
let cleanTimer = null;
function cleanCheckSoon() {
  const sid = S.sid;
  clearTimeout(cleanTimer);
  if (!sid || !B.projectCleanCheck) return;
  cleanTimer = setTimeout(async () => {
    try {
      await edIdleHook(); await Promise.all(Object.keys(saveTimers).map(pushEvents));
      if (sid !== S.sid || !S.dirty) return;
      const r = await B.projectCleanCheck(sid);
      if (sid === S.sid && r && r.dirty === false) setDirtyState(false);
    } catch (e) { /* the flag stays as it is */ }
  }, 450);
}

/* ---------------- the debounced event writes ---------------- */
/* debounced event writes (400 ms). Each pending write captures the project id and the events array
   when it is scheduled (S3-1), so a switch, open or close in the meantime cannot send one project's
   hits to another: the write still goes to its own sid and track. */
let saveTimers = {};   // track -> {sid, body, timer}
let _editSeq = 0;   // #249 R03: counts the page's edits (markDirty); a save answer applies only when no edit slipped in during the write
function eventsBody(track) {
  const t = S.tracks[track];
  for (const e of S.events[track] || []) { if (isManual(e) || e.keep === true) delete e.cut; if (isKept(e)) { delete e.bleed; delete e.filtered; } }   // P4-3, P4-14, P4-6c: an edited hit is never cut, a kept one never bleed nor filtered; #242: a hit the user keeps is never cut
  return { sr: t.sr, duration: t.duration, n_samples: t.n_samples, events: S.events[track] };
}
/* #899: the service has one writer per project: it refuses a write while another one runs. The delayed hit writes and the writes of an undo or a
   redo of a row action and the hit edits go out one after the other. A call in the queue must not wait for the queue. */
let _writing = null;   // the end of the last write on its way
const WRITE_DROPPED = Symbol("write dropped");   // #900: the answer of a write that its project no longer wants
const _waiting = new Set();   // #900: the queued writes that a discard drops: {sid, track, dropped}
function storeWrite(call, of) {   // of {sid, track}: a write of unsaved work, dropped with it
  const w = of ? { ...of, dropped: false } : null;
  if (w) _waiting.add(w);
  const send = () => w && w.dropped ? Promise.resolve(WRITE_DROPPED) : call();
  const run = _writing ? _writing.then(send) : send();
  const done = run.then(() => {}, () => {}).then(() => { _waiting.delete(w); if (_writing === done) _writing = null; });
  _writing = done;
  if (!w) return run;
  return run.then(r => w.dropped ? WRITE_DROPPED : r, e => { if (w.dropped) return WRITE_DROPPED; throw e; });   // a write that was out when it was dropped fails on the closed project: no news
}
function dropWrites(match) { for (const w of _waiting) if (match(w)) w.dropped = true; }
const ROW_TRIES = 5, ROW_BACKOFF_MS = 150;   // #623: 150, 300, 450, 600 ms: the other write of the project is a store of a few hundred ms
async function rowRetry(call, sid) {   // the project store guard answers 409 "another write ... in progress" to the later of two stores: try again, then give up
  for (let i = 1; ; i++) {
    try { return await call(); }
    catch (e) {
      if (!(e && e.status === 409 && /another write of the project/.test(e.message || "")) || i >= ROW_TRIES || sid !== S.sid) throw e;
      await new Promise(r => setTimeout(r, ROW_BACKOFF_MS * i));
    }
  }
}
function pushEvents(track) {   // the server holds the events in the open project (dirty until Save)
  const p = saveTimers[track];
  if (p) clearTimeout(p.timer);
  const sid = p ? p.sid : S.sid, body = p ? p.body : eventsBody(track);
  const sent = { ...body, events: (body.events || []).map(e => ({ ...e })) };   // #899: the hits of this moment: a write that waits in the queue holds no later drag preview
  return storeWrite(() => rowRetry(() => B.setEvents(sid, track, sent), sid), { sid, track })
    .then(r => {   // #249 R02: the payload leaves the queue only when the service acknowledged the write
      if (r === WRITE_DROPPED) return;
      if (saveTimers[track] === p) delete saveTimers[track];
      if (sid !== S.sid) return;
      return reloadFollowers(r && Array.isArray(r.followers) ? r.followers : followersOf(track))   // P3-18
        .catch(e => setMsgBg(`followers: ${errText(e)}`, "error"));   // the write is in: a failed follower refresh must not refuse the flush
    })
    .catch(e => {   // #249 R02: a refused write stays queued for Retry; the flush rejects, so the step that needed it does not run
      if (saveTimers[track] !== p) saveTimers[track] = { sid, body, timer: null };
      return evFailShow(e);
    });
}
/* #249 R02: the status line holds the refused writes with Retry and Discard until the user acts */
function evFailSet(on) {
  const el = $("#stEvFail");
  if (el.classList.contains("hidden") === on) el.classList.toggle("hidden", !on);
}
function evFailShow(e) {
  evFailSet(true);
  setMsgBg(`the edited hits did not reach the project: ${errText(e)}`, "error");
  throw e;   // the flush and the step that awaited it refuse to go on
}
function markDirty(track) {
  if (!track) return;
  _editSeq++;   // #249 R03: an edit while a save is on its way keeps the page dirty, whatever the answer carries
  setDirtyState(true);
  if (saveTimers[track]) clearTimeout(saveTimers[track].timer);
  saveTimers[track] = { sid: S.sid, body: eventsBody(track), timer: setTimeout(() => pushEvents(track).catch(() => {}), 400) };   // #249 R02: a refusal shows on the status line, it is not an unhandled rejection
}
async function flushEvents() {   /* before S.sid changes, a save, an export, an analysis: the hit edits on their way first, then the page's own writes. #249 R02: rejects while a write is refused — the caller must not run its step */
  await edIdleHook();
  await repickIdleHook();   // #903: a stored re-pick that runs or waits ends first
  await edIdleHook();
  await Promise.all(Object.keys(saveTimers).map(pushEvents));
}
function cancelEvents(sid) {   // a discarded project: its pending writes are dropped, nothing else is touched
  dropWrites(w => !sid || w.sid === sid);   // #900: also the writes that wait in the queue
  for (const [t, p] of Object.entries(saveTimers)) if (!sid || p.sid === sid) { clearTimeout(p.timer); delete saveTimers[t]; }
}

/* ---------------- the queue's interfaces (R17 step 7) ----------------
   The state of this module is saveTimers and _editSeq; everything else reads them through
   these (the plan's interface rule: no module reaches into another's state). */
function hasPendingWrite(track) { return !!saveTimers[track]; }   // is a write of this track queued?
function pendingWriteTracks() { return Object.keys(saveTimers); }   // the tracks with a queued or in-flight write
function dropQueuedWrite(track) { delete saveTimers[track]; }   // a removed track's entry goes with it
function cancelWrite(track) { dropWrites(w => w.sid === S.sid && w.track === track); if (saveTimers[track]) clearTimeout(saveTimers[track].timer); delete saveTimers[track]; }   // #899: the write of a refused action is not sent
function editSeq() { return _editSeq; }   // the counter the save answers compare (#249 R03)
