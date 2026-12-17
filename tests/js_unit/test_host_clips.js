/* js_unit: #723, the clips of a DAW row in the lane. HT.apply keeps the region name of a clip when the payload
   carries one (static/wave.js draws it as the name tag of the clip); a payload without names (plugins/ara/src/rows.rs
   sends none yet) draws the borders only, and the same rows twice change nothing. */
"use strict";

const assert = require("node:assert/strict");

const PAYLOAD = { gen: 1, song_end: 12.0, gone: [], rows: [
  { id: "q1", name: "Drums", srcs: ["a", "b"], clips: [
    { src: "a", a: 0.0, b: 3.0, s: 0.0, k: 1.0, name: "Verse take 3" },
    { src: "b", a: 1.0, b: 3.0, s: 10.0, k: 1.0 },
    { src: "a", a: 0.0, b: 1.0, s: 11.0, k: 1.0, name: "" }] }] };

function load(env) {
  env.load("state.js");
  env.get("B").hostMode = true;   // the page in a DAW: HT.on() needs the mode and the rows
  env.load("hosttime.js");
}

exports.tests = {
  async "HT.apply keeps the region name of a clip and drops an empty one"(env) {
    load(env);
    assert.equal(env.get("HT").apply(PAYLOAD), true);
    const clips = env.get("HT").view[0].clips;
    assert.equal(clips.length, 3);
    assert.equal(clips[0].name, "Verse take 3");
    assert.equal(clips[1].name, undefined, "no name in the payload: the borders draw alone");
    assert.equal(clips[2].name, undefined, "an empty name is no name");
    assert.deepEqual([clips[0].src, clips[0].a, clips[0].b, clips[0].s, clips[0].k], ["a", 0.0, 3.0, 0.0, 1.0], "the clip stays as it was");
  },

  async "the same rows twice change nothing, with and without names"(env) {
    load(env);
    assert.equal(env.get("HT").apply(PAYLOAD), true);
    assert.equal(env.get("HT").apply(PAYLOAD), false, "the same rows twice");
    const unnamed = JSON.parse(JSON.stringify(PAYLOAD));
    for (const c of unnamed.rows[0].clips) delete c.name;
    assert.equal(env.get("HT").apply(unnamed), true, "names gone: the rows changed");
    assert.equal(env.get("HT").apply(unnamed), false);
  },

  async "HT.clips hands the names to the lane of the row"(env) {
    load(env);
    env.get("HT").apply(PAYLOAD);
    const clips = env.get("HT").clips("a");
    assert.equal(clips[0].name, "Verse take 3");
    assert.deepEqual([...env.get("HT").clips("no-such-track")], [], "no such track: no clips (S is empty here)");
  },
};
