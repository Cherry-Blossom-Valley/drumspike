/* js_unit: the reload of the plugin page (plugins/ara/src/editor/shell.js, #952). The shell polls the events of the
   plugin before the page scripts have loaded, so a `plugin-reload` can arrive on a page that has no functions yet. The
   shell holds it until the page says that it is ready (app_ready, the last step of the page's boot). */
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const SHELL_JS = path.resolve(__dirname, "..", "..", "plugins", "ara", "src", "editor", "shell.js");

/* the shell alone, as the web view runs it before the page: a fetch that hands out the given events one poll at a time */
function setup(env) {
  const sb = env.sandbox;
  const seen = { invoked: [], loads: 0, audio: [] };
  const queue = [];
  let waiting = null;
  const json = body => ({ ok: true, headers: { get: () => "application/json" }, json: async () => body });
  sb.window.addEventListener = () => {};
  sb.window.localStorage = sb.localStorage;
  sb.document.addEventListener = () => {};
  sb.document.getElementById = () => null;
  sb.fetch = (url, opt) => {
    if (url.startsWith("/__ds/events")) return new Promise(res => { waiting = res; flush(); });
    if (url.startsWith("/__ds/invoke/")) {
      seen.invoked.push({ cmd: url.slice("/__ds/invoke/".length), args: JSON.parse(opt.body) });
      return Promise.resolve(json({}));
    }
    return new Promise(() => {});   // the transport: nothing from the host
  };
  function flush() {
    if (waiting && queue.length) { const res = waiting; waiting = null; res(json({ seq: 1, events: [queue.shift()] })); }
  }
  vm.runInContext(fs.readFileSync(SHELL_JS, "utf8"), sb, { filename: "shell.js" });
  const settle = async () => { for (let i = 0; i < 10; i++) await env.settle(); };
  return {
    seen,
    reports: () => seen.invoked.filter(c => c.cmd === "plugin_report"),
    async reload(audio) { queue.push({ event: "plugin-reload", payload: { audio } }); flush(); await settle(); },
    /* the page scripts have run: what the shell uses of the page exists */
    scripts() {
      Object.assign(sb, {
        cancelEvents() {}, async initSessions() {}, async loadProject() { seen.loads++; }, invalidate() {},
        appHostFollow() {}, setMsg() {}, hostAudioChanged(keys) { seen.audio.push([...keys]); },
        S: { sid: "s", order: [], view: { t0: 0, t1: 1 } }, F: { VIEW: 1 }, AC: {},
      });
      sb.document.getElementById = () => ({ scrollTop: 0 });
    },
    async ready() { await sb.window.__TAURI__.core.invoke("app_ready", {}); await settle(); },
  };
}

exports.tests = {
  async "a reload before the page is ready waits: no report, then one reload with the held audio"(env) {
    const p = setup(env);
    await p.reload(["a"]);
    await p.reload(["b"]);
    assert.equal(p.reports().length, 0, "no report of missing parts on a page that is not loaded");
    p.scripts();
    assert.equal(p.seen.loads, 0, "the scripts alone are not a ready page");
    await p.ready();
    assert.equal(p.seen.loads, 1, "one reload");
    assert.deepEqual(p.seen.audio, [["a", "b"]], "the audio of both events, once");
    assert.equal(p.reports().length, 0);
  },

  async "a ready page with no reload before it does not load again"(env) {
    const p = setup(env);
    p.scripts();
    await p.ready();
    assert.equal(p.seen.loads, 0);
    await p.reload([]);
    assert.equal(p.seen.loads, 1, "a later event reloads at once");
  },

  async "a loaded page with a missing function reports it"(env) {
    env.sandbox.window.__DS_TEST__ = { fault: "missing-function" };
    const p = setup(env);
    p.scripts();
    await p.ready();
    await p.reload([]);
    assert.equal(p.reports().length, 1);
    assert.deepEqual(p.reports()[0].args.missing_page_functions, ["renamedLoadProject"]);
    assert.equal(p.seen.loads, 1);
  },
};
