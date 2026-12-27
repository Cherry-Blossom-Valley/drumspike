/* js_unit: DSAgent.exportAll (#954). The window holds the project lock, so the agent exports through
   the page: the helper runs the window's Export All (export.js exportNow) and answers its result. It
   refuses while the Export dialog is open or an export runs, and it gives the busy flag back after a
   failure. Also: every helper name the endpoint passes on (window_relay.rs) is a helper of DSAgent. */
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const ROOT = path.resolve(__dirname, "..", "..");

function load(globals) {
  const win = {};
  vm.runInNewContext(fs.readFileSync(path.join(ROOT, "static", "agent.js"), "utf8"), {
    window: win, $: () => null, document: {}, console, ...globals,
  });
  return win.DSAgent;
}

function env(over) {
  const EX = { open: false, busy: false, done: 0, ...over };
  const asked = [], said = [];
  const DSAgent = load({
    S: { sid: "p" }, EX, exAgainBusy: false,
    exportNow: async (o) => { asked.push({ o, busy: EX.busy }); if (o.dest === "/no") throw new Error("no folder"); return { midi: 2 }; },
    hideProgress: () => {}, setMsg: (m) => said.push(m), errText: (e) => e.message,
  });
  return { EX, asked, said, DSAgent };
}

const tests = {
  async export_all_runs_the_windows_export_and_answers_its_result() {
    const e = env();
    assert.equal((await e.DSAgent.exportAll()).midi, 2);
    assert.equal(e.asked.length, 1);
    assert.equal(e.asked[0].busy, true);
    assert.equal(e.EX.busy, false);
  },
  async export_all_refuses_while_the_dialog_is_open_or_an_export_runs() {
    for (const over of [{ open: true }, { busy: true }]) {
      const e = env(over);
      await assert.rejects(() => e.DSAgent.exportAll());
      assert.equal(e.asked.length, 0);
    }
  },
  async a_failed_export_is_shown_and_frees_the_window() {
    const e = env();
    await assert.rejects(() => e.DSAgent.exportAll({ dest: "/no" }), /no folder/);
    assert.equal(e.EX.busy, false);
    assert.match(e.said[0], /Export failed/);
  },
  async every_endpoint_helper_is_a_helper_of_the_page() {
    const relay = fs.readFileSync(path.join(ROOT, "crates", "app", "src", "window_relay.rs"), "utf8");
    const names = [...relay.split("pub const FUNCTIONS")[1].split("= [")[1].split("];")[0].matchAll(/"(\w+)"/g)].map(m => m[1]);
    assert.ok(names.length > 10);
    const DSAgent = env().DSAgent;
    for (const n of names) assert.equal(typeof DSAgent[n], "function", n);
  },
};

module.exports = { tests };
