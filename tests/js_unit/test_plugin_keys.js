/* js_unit: the key state that the plugin page posts to the key monitor (#726, plugins/ara/src/editor/keys.js). The
   plugin's monitor lets a key go on to the DAW when no command of the page has it in host mode and no text field or
   dialog of the page has the focus. The page publishes the keys it uses (the table of host mode) and a capture flag. */
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const KEYS_JS = path.resolve(__dirname, "..", "..", "plugins", "ara", "src", "editor", "keys.js");

function setup(env, { active = null, modal = false } = {}) {
  const sb = env.sandbox;
  sb.window.addEventListener = () => {};
  sb.window.__DS_HOST_MODE__ = true;
  sb.setInterval = () => 0;
  sb.document.activeElement = active;
  sb.document.querySelector = () => (modal ? {} : null);
  env.load("state.js");
  env.get("B").hostMode = true;
  env.load("keymap.js");
  sb.DSKeys = sb.window.DSKeys;
  vm.runInContext(fs.readFileSync(KEYS_JS, "utf8"), sb, { filename: "keys.js" });
  return sb.window.__DS_KEYS__;
}

exports.tests = {
  async "the page publishes the keys of its commands in host mode, not the keys of a host-owned command"(env) {
    const k = setup(env);
    const combos = k.hostCombos();
    assert.ok(Array.isArray(combos) && combos.length > 20, "a table of keys");
    for (const key of ["Cmd+Z", "Shift+Cmd+Z", "Y", "Tab", "Control+Z"]) assert.ok(combos.includes(key), key + " is the page's");
    // Control reads as Cmd (DSKeys.find), a numpad key as its main key
    // Cmd+S is Save: the host owns it in host mode, so the DAW has the key
    assert.ok(!combos.includes("Cmd+S"), "Save is the host's in host mode");
    assert.ok(!combos.includes("Q"), "no command has Q");
  },

  async "the capture flag is set while a text field has the focus or a dialog is open"(env) {
    assert.equal(setup(env).capture(), false);
  },

  async "a text field has the focus: capture is true"(env) {
    const k = setup(env, { active: { tagName: "INPUT", type: "text" } });
    assert.equal(k.capture(), true);
  },

  async "a button has the focus: capture is false"(env) {
    const k = setup(env, { active: { tagName: "BUTTON" } });
    assert.equal(k.capture(), false);
  },

  async "a dialog is open: capture is true"(env) {
    const k = setup(env, { modal: true });
    assert.equal(k.capture(), true);
  },

  async "publish posts one numbered state and posts again only when it changed"(env) {
    const k = setup(env);
    const posts = [];
    env.sandbox.fetch = (url, opt) => { posts.push({ url, body: JSON.parse(opt.body) }); return Promise.resolve({}); };
    k.publish();
    await env.settle();
    k.publish();
    await env.settle();
    assert.equal(posts.length, 1, "no change, no second post");
    assert.equal(posts[0].url, "/__ds/keys");
    assert.equal(posts[0].body.seq, 1);
    assert.equal(posts[0].body.capture, false);
    assert.ok(posts[0].body.combos.includes("Cmd+Z"));
    env.sandbox.document.activeElement = { tagName: "TEXTAREA" };
    k.publish();
    await env.settle();
    assert.equal(posts.length, 2);
    assert.equal(posts[1].body.seq, 2);
    assert.equal(posts[1].body.capture, true);
  },
};
