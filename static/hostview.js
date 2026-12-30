/* Drum Spike - the view survives closing the plugin window (DAW plugin, #983)
   In host mode the page keeps the horizontal view (the zoom and the scroll position in seconds) and the vertical scroll of the lanes in the
   app settings (host_view) of the document, and puts them back when the plugin window opens again. In the plugin the settings file is in the
   folder of the document; the value also names the project folder, so the view of one document is never put on another. With no stored value
   the page keeps its default view. With the mode off nothing runs and nothing is stored. */
"use strict";

const HV = {
  sid: null,      // the project that HV.doc and HV.want belong to
  doc: "",        // its folder: the name of the document in the stored value
  want: null,     // the stored view while the timeline is too short for it (the DAW rows arrive after the first load)
  put: "",        // the view as the restore set it: any other view means that the user (or a follow) moved it
  saved: "",      // the last value written (or found): only a change is written
  wrote: 0,       // when, to write rarely while the DAW plays
  busy: false,
};
const HV_MS = 300, HV_PLAY_MS = 3000;

HV.now = () => ({ doc: HV.doc, t0: S.view.t0, t1: S.view.t1, top: document.getElementById("lanesScroll").scrollTop });
HV.span = () => `${S.view.t0},${S.view.t1}`;

HV.apply = function () {
  const w = HV.want;
  setView(w.t0, w.t1);
  document.getElementById("lanesScroll").scrollTop = w.top;
  HV.put = HV.span();
  if (maxDur() >= w.t1 - 1e-6) { HV.want = null; HV.saved = JSON.stringify(HV.now()); }
};

/* A project is shown for the first time: read the view stored for it. */
HV.open = async function () {
  const sid = S.sid;
  const doc = (await B.projectGet(sid)).folder;
  const v = ((await B.appSettingsGet()) || {}).host_view;
  if (sid !== S.sid || !S.loaded) return;   // another load came between: the next tick asks again
  HV.sid = sid; HV.doc = doc; HV.want = null;
  if (v && v.doc === doc && Number.isFinite(v.t0) && Number.isFinite(v.t1) && v.t1 > v.t0 && Number.isFinite(v.top)) { HV.want = v; HV.apply(); }
  else HV.saved = JSON.stringify(HV.now());   // the default view is not stored: only a change of it
};

HV.tick = async function () {
  if (HV.busy || !S.sid || !S.loaded || !S.order.length) return;
  HV.busy = true;
  try {
    if (S.sid !== HV.sid) await HV.open();
    else if (HV.want && HV.span() === HV.put) {
      if (maxDur() >= HV.want.t1 - 1e-6) HV.apply();
    } else {
      HV.want = null;
      const value = HV.now(), text = JSON.stringify(value);
      if (text !== HV.saved && !(S.playing && Date.now() - HV.wrote < HV_PLAY_MS)) {
        HV.saved = text; HV.wrote = Date.now();
        await B.appSettingsSet("host_view", value);
      }
    }
  } catch (e) { /* the view is a convenience: the page works without it */ }
  HV.busy = false;
};

/* boot calls this after the first load of the project. */
HV.init = function () {
  if (!hostMode()) return Promise.resolve();
  setInterval(HV.tick, HV_MS);
  return HV.tick();
};
