//! #587: a Learn rule acts on the whole row. Two audio files of one DAW track hold the marks of each other through
//! `track_learn_adopt` (`learn.row`). All signals are synthetic (a kick, a sharp click, a snare-like burst); no session of
//! the owner is read. The standalone proofs: an empty `learn.row` takes the old path, and a track that adopts nothing keeps
//! every byte of its events.

mod common;

use common::*;
use drumspike_app::Service;
use serde_json::{Value, json};

/// The "bad" hit of the rule tests: a thump of a higher pitch sweep (180 -> 110 Hz) and a shorter decay, as the bleed of a
/// tom into a kick microphone. It is a hit for the kick role, but its shape is not the kick's.
fn click_signal(onsets: &[f64], dur: f64, sr: u32) -> Vec<f32> {
    let srf = f64::from(sr);
    let mut x = vec![0.0f64; (dur * srf) as usize];
    for &t0 in onsets {
        let i0 = (t0 * srf).round() as usize;
        let mut cum = 0.0;
        for k in 0..((0.25 * srf) as usize) {
            if i0 + k >= x.len() {
                break;
            }
            let t = k as f64 / srf;
            cum += 110.0 + 70.0 * (-t / 0.02).exp();
            let env = (t / 0.0005).min(1.0) * (-t / 0.05).exp();
            x[i0 + k] += (2.0 * std::f64::consts::PI * cum / srf).sin() * env * 0.5;
        }
    }
    x.iter().map(|&v| v as f32).collect()
}

fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

/// `n` kicks, a click between every kick: the kick onsets and the click onsets (seconds).
fn grid(n: usize, step: f64) -> (Vec<f64>, Vec<f64>) {
    let kicks: Vec<f64> = (0..n).map(|i| 0.25 + step * i as f64).collect();
    let clicks: Vec<f64> = (0..n).map(|i| 0.25 + step * (i as f64 + 0.5)).collect();
    (kicks, clicks)
}

struct Row {
    dir: std::path::PathBuf,
    svc: Service,
    sid: String,
    kicks: Vec<f64>,
    clicks: Vec<f64>,
}

/// Two files of one DAW track, "a" at `sr_a` and "b" at `sr_b`: each holds `n` kicks and `n` clicks (the files are two
/// microphones of the same drum: the same pattern, a different noise seed is not needed, the click is the bleed).
fn row(tag: &str, n: usize, step: f64, sr_a: u32, sr_b: u32, b_only: Option<bool>) -> Row {
    let root = tmp(tag);
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    let (kicks, clicks) = grid(n, step);
    let dur = kicks.last().unwrap() + 1.5;
    // `Some(true)`: only thumps, `Some(false)`: only kicks, `None`: both
    let file = |sr: u32, only: Option<bool>| {
        let c = click_signal(&clicks, dur, sr);
        let k = kick_signal(&kicks, dur, sr);
        match only {
            Some(true) => c,
            Some(false) => k,
            None => mix(&k, &c),
        }
    };
    let specs = [
        Spec {
            name: "a",
            role: "kick",
            note: 36,
            x: file(sr_a, None),
            sr: sr_a,
        },
        Spec {
            name: "b",
            role: "kick",
            note: 36,
            x: file(sr_b, b_only),
            sr: sr_b,
        },
    ];
    let dir = project(&root, "Row", &specs);
    let sid = svc.project_open(&dir.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    svc.analyze_start(&sid, None, None, None).unwrap();
    wait_done(&svc, &sid);
    Row {
        dir,
        svc,
        sid,
        kicks,
        clicks,
    }
}

fn events(r: &Row, name: &str) -> Vec<Value> {
    r.svc.events_get(&r.sid, name).unwrap()["events"]
        .as_array()
        .unwrap()
        .clone()
}

fn is_out(e: &Value) -> bool {
    e["filtered"] == true
}

fn near(e: &Value, ts: &[f64]) -> bool {
    let t = e["t"].as_f64().unwrap();
    ts.iter().any(|x| (x - t).abs() < 0.02)
}

/// The first kick and the first thump of a file as hit times, taken from the stored hits.
fn first_of(r: &Row, name: &str, ts: &[f64]) -> f64 {
    events(r, name)
        .iter()
        .find(|e| near(e, ts))
        .map(|e| e["t"].as_f64().unwrap())
        .unwrap()
}

/// Learn This on a kick and Forget This on a thump of the file `name`: the rule of the DAW track.
fn make_rule(r: &Row, name: &str) -> Value {
    r.svc
        .track_learn_mark(&r.sid, name, "this", None, Some(first_of(r, name, &r.kicks)))
        .unwrap();
    r.svc
        .track_learn_mark(&r.sid, name, "not", None, Some(first_of(r, name, &r.clicks)))
        .unwrap()
}

fn out_of(r: &Row, name: &str, ts: &[f64]) -> usize {
    events(r, name).iter().filter(|e| is_out(e) && near(e, ts)).count()
}

/// #610: the `learn` object as the project file holds it, with the full `row` entries (the answers show them light).
fn full_learn_of(r: &Row, name: &str) -> Value {
    r.svc.project_save(&r.sid).unwrap();
    let f = std::fs::read_dir(&r.dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.path().extension().is_some_and(|x| x == "drumspike"))
        .unwrap()
        .path();
    let doc: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
    doc["tracks"][name]["learn"].clone()
}

fn learn_of(r: &Row, name: &str) -> Value {
    r.svc.tracks_get(&r.sid).unwrap()["tracks"][name]["learn"].clone()
}

/// #587 / R7, same instrument: a Forget made on file a takes the same kind of hit out of file b. Hit counts per file
/// before and after; no kick of either file is lost.
#[test]
fn a_forget_on_one_file_takes_the_same_kind_of_hit_out_of_the_other_file_of_the_row() {
    let r = row("lr_same", 300, 0.2, 48_000, 48_000, None);
    let (a0, b0) = (events(&r, "a"), events(&r, "b"));
    let n = (a0.len(), b0.len());
    assert!(n.0 >= 600 && n.1 >= 600, "every kick and every thump is a hit: {n:?}");
    make_rule(&r, "a");
    assert_eq!(out_of(&r, "a", &r.clicks), 300, "file a: every thump is out");
    assert_eq!(out_of(&r, "b", &r.clicks), 0, "file b has no rule yet");
    let ad = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_eq!(ad["adopted"], 2, "{ad}");
    let (a1, b1) = (events(&r, "a"), events(&r, "b"));
    eprintln!(
        "#587 same instrument: file a {} hits, thumps out 0 -> {}; file b {} hits, thumps out 0 -> {}; kicks out {} / {}",
        a1.len(),
        out_of(&r, "a", &r.clicks),
        b1.len(),
        out_of(&r, "b", &r.clicks),
        out_of(&r, "a", &r.kicks),
        out_of(&r, "b", &r.kicks)
    );
    assert_eq!(out_of(&r, "b", &r.clicks), 300, "file b: every thump is out too");
    assert_eq!(
        (out_of(&r, "a", &r.kicks), out_of(&r, "b", &r.kicks)),
        (0, 0),
        "no kick is lost"
    );
    assert_eq!(
        (a1.len(), b1.len()),
        n,
        "a hit is marked, never dropped from the document"
    );
    // the times of every hit are the times before
    let t = |ev: &[Value]| ev.iter().map(|e| e["t"].as_f64().unwrap()).collect::<Vec<_>>();
    assert_eq!(t(&b0), t(&b1));
    // the answer carries the guard counts of the file
    assert_eq!(
        (ad["learn_out_before"].clone(), ad["learn_out_after"].clone()),
        (json!(0), json!(300))
    );
    assert_eq!(ad["hits"], n.1);
}

/// #587 / R7, two sample rates for the same instrument.
#[test]
fn the_rule_acts_on_a_file_of_another_sample_rate() {
    let r = row("lr_rates", 120, 0.2, 44_100, 48_000, None);
    let n = (events(&r, "a").len(), events(&r, "b").len());
    assert!(n.0 >= 240 && n.1 >= 240, "{n:?}");
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    eprintln!(
        "#587 44.1 kHz rule on 48 kHz file: thumps out {} of 120, kicks out {}",
        out_of(&r, "b", &r.clicks),
        out_of(&r, "b", &r.kicks)
    );
    assert_eq!(out_of(&r, "b", &r.clicks), 120);
    assert_eq!(out_of(&r, "b", &r.kicks), 0);
    // and the other way round
    let r = row("lr_rates2", 120, 0.2, 48_000, 44_100, None);
    make_rule(&r, "b");
    r.svc.track_learn_adopt_with(&r.sid, "a", "b", None, true).unwrap();
    assert_eq!((out_of(&r, "a", &r.clicks), out_of(&r, "a", &r.kicks)), (120, 0));
}

/// One rule of file a (Learn This on `this_ts`, Forget This on `not_ts`) copied to a file b that holds only `b_only`
/// (`Some(true)` thumps, `Some(false)` kicks). Returns the guard numbers of b and checks that one undo (the stored learn
/// and hits of each file, as the page's group step restores them) brings every hit of both files back, byte-equal.
fn other_instrument(tag: &str, b_only: bool, kick_is_this: bool) -> (u64, u64, bool) {
    let r = row(tag, 100, 0.3, 48_000, 48_000, Some(b_only));
    let (a0, b0) = (events(&r, "a"), events(&r, "b"));
    let (la0, lb0) = (learn_of(&r, "a"), learn_of(&r, "b"));
    let (good, bad) = if kick_is_this {
        (&r.kicks, &r.clicks)
    } else {
        (&r.clicks, &r.kicks)
    };
    r.svc
        .track_learn_mark(&r.sid, "a", "this", None, Some(first_of(&r, "a", good)))
        .unwrap();
    let m = r
        .svc
        .track_learn_mark(&r.sid, "a", "not", None, Some(first_of(&r, "a", bad)))
        .unwrap();
    // #607: without `force` the copy that would take out nearly every hit of b is refused and nothing is stored
    let mut ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    let refused = ad["refused"] == true;
    if refused {
        assert_eq!(
            (events(&r, "b"), learn_of(&r, "b")),
            (b0.clone(), lb0.clone()),
            "a refusal stores nothing"
        );
        ad = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    }
    eprintln!(
        "#587 other instrument (file b only {}): file a out {} -> {} of {}; file b out {} -> {} of {}",
        if b_only { "thumps" } else { "kicks" },
        m["learn_out_before"],
        m["learn_out_after"],
        m["hits"],
        ad["learn_out_before"],
        ad["learn_out_after"],
        ad["hits"]
    );
    // undo: each file back to the learn and the hits it had before
    r.svc
        .track_learn_set_events(&r.sid, "b", &lb0, Some(&Value::Array(b0.clone())))
        .unwrap();
    r.svc
        .track_learn_set_events(&r.sid, "a", &la0, Some(&Value::Array(a0.clone())))
        .unwrap();
    assert_eq!(events(&r, "a"), a0, "file a: byte-equal hits");
    assert_eq!(events(&r, "b"), b0, "file b: byte-equal hits");
    assert_eq!(learn_of(&r, "b"), lb0);
    (
        ad["learn_out_after"].as_u64().unwrap(),
        ad["hits"].as_u64().unwrap(),
        refused,
    )
}

/// #587 / R7, different instruments on one row: a file of kicks only and a file of thumps only get the rule of a file
/// that holds both. The guard numbers of the answer tell what the rule does to each file (printed in the report), and one
/// undo brings every hit of both files back.
#[test]
fn a_rule_of_another_instrument_is_visible_in_the_guard_counts_and_one_undo_brings_the_hits_back() {
    // thumps only, rule: kicks good, thumps out
    let (out, hits, refused) = other_instrument("lr_other_t", true, true);
    assert!(!refused, "thumps only: nothing to refuse");
    // kicks only, rule: thumps good, kicks out
    let (out2, hits2, refused2) = other_instrument("lr_other_k", false, false);
    assert!(
        refused2,
        "#607: the copy that takes out nearly every hit is refused without force"
    );
    assert!(hits >= 100 && hits2 >= 100);
    // the rule of a file that holds both takes nothing out of a file whose hits are all alike (its own mean is the pattern)
    assert_eq!(out, 0, "thumps only: nothing is taken out");
    // but it can take EVERY hit out of a file of the other instrument; the guard of the page sees it (more than max(10, 25 %))
    assert!(out2 as f64 >= 0.9 * hits2 as f64, "kicks only: {out2} of {hits2} out");
    assert!(out2 as f64 > f64::max(10.0, 0.25 * hits2 as f64));
}

/// #587 / R4: a copy of a "not" example never takes out a hit the user placed or moved in this file.
#[test]
fn an_adopted_not_example_never_takes_out_an_edited_or_added_hit() {
    let r = row("lr_edited", 60, 0.3, 48_000, 48_000, None);
    let b = events(&r, "b");
    let thump = b.iter().position(|e| near(e, &r.clicks)).unwrap();
    let other = b.iter().rposition(|e| near(e, &r.clicks)).unwrap();
    let to = b[thump]["t"].as_f64().unwrap() + 0.001;
    r.svc
        .events_edit(&r.sid, "b", &[json!({"op": "move", "index": thump, "t": to})])
        .unwrap();
    // a hit the user adds in a quiet place of file b
    let added_t = r.kicks.last().unwrap() + 1.0;
    r.svc
        .events_edit(&r.sid, "b", &[json!({"op": "add", "t": added_t})])
        .unwrap();
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let ev = events(&r, "b");
    let moved = ev
        .iter()
        .find(|e| (e["t"].as_f64().unwrap() - to).abs() < 1e-6)
        .expect("the moved hit stays");
    assert!(!is_out(moved), "an edited hit is never taken out: {moved}");
    let added = ev
        .iter()
        .find(|e| (e["t"].as_f64().unwrap() - added_t).abs() < 1e-3)
        .expect("the added hit stays");
    assert!(!is_out(added), "{added}");
    // the unedited thumps of b did go
    let t_other = b[other]["t"].as_f64().unwrap();
    assert!(is_out(
        ev.iter()
            .find(|e| (e["t"].as_f64().unwrap() - t_other).abs() < 1e-6)
            .unwrap()
    ));
}

/// #587 / R11: the command validates its inputs; a refused call changes nothing.
#[test]
fn a_refused_adopt_changes_nothing() {
    let r = row("lr_refuse", 20, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    let (la, lb) = (learn_of(&r, "a"), learn_of(&r, "b"));
    let dirty = |r: &Row| r.svc.project_get(&r.sid).unwrap()["dirty"].clone();
    let before = (events(&r, "b"), lb.clone(), dirty(&r));
    for (name, from, ids, code) in [
        ("b", "b", None, 400),
        ("b", "nope", None, 400),
        ("nope", "a", None, 400),
        ("b", "a", Some(vec!["m99".to_string()]), 400),
    ] {
        let e = r.svc.track_learn_adopt(&r.sid, name, from, ids.as_deref()).unwrap_err();
        assert_eq!(e.code, code, "{name} from {from}: {e:?}");
    }
    assert!(r.svc.track_learn_adopt("zz", "b", "a", None).is_err());
    assert_eq!((events(&r, "b"), learn_of(&r, "b"), dirty(&r)), before);
    assert_eq!(learn_of(&r, "a"), la);
    assert_eq!(lb, Value::Null);
}

/// #587: a copy that exists is skipped; the copies are a valid learn object (the page's undo stores it); Forget Examples takes them.
#[test]
fn adopt_is_repeatable_the_copies_are_a_valid_learn_object_and_go_with_forget() {
    let r = row("lr_repeat", 30, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    let first = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_eq!(first["adopted"], 2);
    let again = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_eq!(again["adopted"], 0, "a copy that exists is skipped");
    let row_entries = learn_of(&r, "b")["row"].as_array().unwrap().clone();
    assert_eq!(row_entries.len(), 2);
    assert_eq!(row_entries[0]["from"], "a");
    assert_eq!(
        learn_of(&r, "b")["on"],
        true,
        "the first Forget example turns the filter on, as on one file"
    );
    // the filter runs again after a re-analyze (the stored pick reads learn.row)
    r.svc.analyze_start(&r.sid, None, None, None).unwrap();
    wait_done(&r.svc, &r.sid);
    assert_eq!(out_of(&r, "b", &r.clicks), 30, "Re-analyze keeps the rule of the row");
    // check_learn refuses a wrong row
    let mut l = learn_of(&r, "b");
    l["row"][0]["fps"] = json!("x");
    assert!(r.svc.track_learn_set(&r.sid, "b", &l).is_err());
    // Forget Examples of Track takes the copies
    let f = r.svc.track_learn_forget(&r.sid, "b").unwrap();
    assert_eq!(f["examples"], 2);
    assert!(learn_of(&r, "b").get("row").is_none() || learn_of(&r, "b")["row"].is_null());
    assert_eq!(out_of(&r, "b", &r.clicks), 0);
}

/// #587 / R10: a project nobody adopted into takes the old path: a learn object with an empty `row` gives the scores and
/// the hits of one without the key, and adopting into the other file changes no byte of the first file's events or MIDI.
#[test]
fn a_file_without_copies_is_unchanged_and_adopting_leaves_the_origin_alone() {
    let r = row("lr_standalone", 40, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    let ev_a = events(&r, "a");
    let scores_a = r.svc.track_learn_scores(&r.sid, "a").unwrap();
    let midi_a = r.svc.export_midi_stored(&r.sid, "a", None, None, None, None).unwrap();
    // the same rule with an explicit empty row
    let mut l = learn_of(&r, "a");
    l["row"] = json!([]);
    r.svc.track_learn_set(&r.sid, "a", &l).unwrap();
    assert_eq!(events(&r, "a"), ev_a, "an empty row is the old path");
    let again = r.svc.track_learn_scores(&r.sid, "a").unwrap();
    assert_eq!(again["candidates"], scores_a["candidates"]);
    assert_eq!(again["threshold"], scores_a["threshold"]);
    // adopting into b writes only b
    let mut l = learn_of(&r, "a");
    l.as_object_mut().unwrap().remove("row");
    r.svc.track_learn_set(&r.sid, "a", &l).unwrap();
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_eq!(events(&r, "a"), ev_a, "the origin file has the same hits");
    let midi_after = r.svc.export_midi_stored(&r.sid, "a", None, None, None, None).unwrap();
    assert_eq!(midi_after["n_events"], midi_a["n_events"]);
    assert_eq!(learn_of(&r, "a")["marks"], scores_marks(&l));
}

fn scores_marks(l: &Value) -> Value {
    l["marks"].clone()
}

/// #587 / R8: the time of one Learn step on a row of two dense files of 10 minutes (run by hand in a release build:
/// `cargo test -p drumspike-app --release --test learn_row -- --ignored --nocapture`).
#[test]
#[ignore = "a measurement: two files of 10 minutes"]
fn measure_one_learn_step_on_two_dense_files_of_ten_minutes() {
    use std::time::Instant;
    let r = row("lr_ten_minutes", 1500, 0.2, 48_000, 48_000, None);
    eprintln!(
        "#587 10 min: {} + {} hits",
        events(&r, "a").len(),
        events(&r, "b").len()
    );
    r.svc
        .track_learn_mark(&r.sid, "a", "this", None, Some(first_of(&r, "a", &r.kicks)))
        .unwrap();
    let t = Instant::now();
    let m = r
        .svc
        .track_learn_mark(&r.sid, "a", "not", None, Some(first_of(&r, "a", &r.clicks)))
        .unwrap();
    let mark_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let ad = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let adopt_ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "#587 one Learn step on file a (mark): {mark_ms:.0} ms; adopt into file b: {adopt_ms:.0} ms (out {} -> {})",
        m["learn_out_after"], ad["learn_out_after"]
    );
}

/// #587: the last mark wins on a copy too: Forget This and then Learn This on the same hit of file a leave file b one example
/// of it (the "this" one), not both.
#[test]
fn a_hit_marked_again_on_the_other_file_replaces_its_copy() {
    let r = row("lr_flip", 20, 0.3, 48_000, 48_000, None);
    let t = first_of(&r, "a", &r.clicks);
    r.svc.track_learn_mark(&r.sid, "a", "not", None, Some(t)).unwrap();
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let m = r.svc.track_learn_mark(&r.sid, "a", "this", None, Some(t)).unwrap();
    assert_eq!(m["flipped"], 1, "{m}");
    let id = m["mark"]["id"].as_str().unwrap().to_string();
    r.svc
        .track_learn_adopt_with(&r.sid, "b", "a", Some(&[id]), true)
        .unwrap();
    let row_b = learn_of(&r, "b")["row"].as_array().unwrap().clone();
    assert_eq!(row_b.len(), 1, "{row_b:?}");
    assert_eq!(row_b[0]["kind"], "this");
}

/// #587 review F1: the copies survive a save and a reopen. `project_open_with` runs `migrate_learn`, which switched the
/// filter off for a file whose own "not" examples are none: a file that only holds copies lost its rule silently.
#[test]
fn the_rule_of_a_file_that_only_holds_copies_survives_save_and_reopen() {
    let r = row("lr_reopen", 40, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let (learn, ev) = (learn_of(&r, "b"), events(&r, "b"));
    assert_eq!(learn["on"], true);
    assert_eq!(out_of(&r, "b", &r.clicks), 40);
    r.svc.project_save(&r.sid).unwrap();
    r.svc.project_close(&r.sid, true).unwrap();
    let sid = r.svc.project_open_with(&r.dir.display().to_string(), false).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    let after = r.svc.tracks_get(&sid).unwrap()["tracks"]["b"]["learn"].clone();
    assert_eq!(after, learn, "the learn object of file b is as it was saved");
    assert_eq!(
        r.svc.events_get(&sid, "b").unwrap()["events"]
            .as_array()
            .unwrap()
            .clone(),
        ev,
        "and so are its hits"
    );
}

/// #587 review F2: the cap counts own examples plus copies on every path (mark, flip, adopt, check).
#[test]
fn an_own_mark_counts_the_copies_against_the_cap() {
    let r = row("lr_cap", 20, 0.3, 48_000, 48_000, None);
    let dim = drumspike_core::similarity::Recipe::Patch.len();
    let at: Vec<f64> = (0..40).map(|i| 100.0 + f64::from(i)).collect();
    let learn = json!({"on": false, "threshold": 0.5, "auto": true, "method": "patch-2",
        "marks": [{"id": "m1", "kind": "this", "t0": 100.0, "t1": 140.0, "at": at}],
        "row": [{"id": "m1", "from": "a", "kind": "this", "fps": vec![vec![0.1; dim]; 24], "atk": vec![0.0; 24]}]});
    r.svc.track_learn_set(&r.sid, "b", &learn).unwrap();
    assert_eq!(
        learn_of(&r, "b")["row"].as_array().unwrap().len(),
        1,
        "40 own + 24 copied = 64 is stored"
    );
    let t = first_of(&r, "b", &r.kicks);
    let e = r.svc.track_learn_mark(&r.sid, "b", "this", None, Some(t)).unwrap_err();
    assert!(e.message.contains("at most 64 this examples"), "{e:?}");
    assert_eq!(full_learn_of(&r, "b"), learn, "a refused mark changes nothing");
    // the other kind has room
    assert!(r.svc.track_learn_mark(&r.sid, "b", "not", None, Some(t)).is_ok());
}

/// #587 review F4: a copied "not" example counts as an earlier "not": the filter that the user switched off stays off at the
/// first own Forget This.
#[test]
fn an_own_forget_does_not_switch_a_filter_on_that_the_user_switched_off_when_copies_exist() {
    let r = row("lr_off", 20, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let mut l = learn_of(&r, "b");
    l["on"] = json!(false);
    r.svc.track_learn_set(&r.sid, "b", &l).unwrap();
    let t = first_of(&r, "b", &r.clicks);
    let m = r.svc.track_learn_mark(&r.sid, "b", "not", None, Some(t)).unwrap();
    assert_eq!(m["filter_on"], false, "{m}");
    assert_eq!(learn_of(&r, "b")["on"], false);
}

/// #587 review F5: a copy of a mark that the origin file removed goes at the next adopt (the page's Apply), also when there is
/// nothing new to copy.
#[test]
fn adopt_takes_back_the_copy_of_a_mark_that_the_origin_removed() {
    let r = row("lr_stale", 20, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_eq!(learn_of(&r, "b")["row"].as_array().unwrap().len(), 2);
    r.svc.track_learn_remove(&r.sid, "a", "m2", None).unwrap();
    assert_eq!(
        learn_of(&r, "b")["row"].as_array().unwrap().len(),
        2,
        "removing the origin's mark touches b not yet"
    );
    let ad = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_eq!(ad["adopted"], 0);
    let row_b = learn_of(&r, "b")["row"].as_array().unwrap().clone();
    assert_eq!(row_b.len(), 1, "{row_b:?}");
    assert_eq!(row_b[0]["id"], "m1");
}

/// #587 review M1: the bytes of 64 copied examples (run by hand: `cargo test -p drumspike-app --test learn_row -- --ignored --nocapture size`).
#[test]
#[ignore = "a measurement"]
fn size_of_the_copies() {
    let r = row("lr_size", 80, 0.3, 48_000, 48_000, None);
    let last = r.kicks[31] + 0.1;
    let m = r
        .svc
        .track_learn_mark(&r.sid, "a", "this", Some((0.0, last)), None)
        .unwrap();
    eprintln!(
        "#587 size: marked {} examples on a",
        m["mark"]["at"].as_array().unwrap().len()
    );
    let ad = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let with = full_learn_of(&r, "b");
    let n: usize = with["row"][0]["fps"].as_array().unwrap().len();
    let mut without = with.clone();
    without.as_object_mut().unwrap().remove("row");
    let ans_with = ad.to_string().len();
    let set = r.svc.track_learn_set(&r.sid, "b", &without).unwrap();
    let ans_without = set.to_string().len();
    r.svc.track_learn_set(&r.sid, "b", &with).unwrap();
    r.svc.project_save(&r.sid).unwrap();
    let file = |d: &std::path::Path| {
        std::fs::read_dir(d)
            .unwrap()
            .filter_map(Result::ok)
            .find(|e| e.path().extension().is_some_and(|x| x == "drumspike"))
            .map(|e| std::fs::metadata(e.path()).unwrap().len())
            .unwrap()
    };
    let f_with = file(&r.dir);
    r.svc.track_learn_set(&r.sid, "b", &without).unwrap();
    r.svc.project_save(&r.sid).unwrap();
    let f_without = file(&r.dir);
    eprintln!(
        "#587 size: {n} copied examples; learn JSON {} bytes with, {} without; one Learn answer {ans_with} with, {ans_without} without; project file {f_with} with, {f_without} without",
        with.to_string().len(),
        without.to_string().len()
    );
}

/// #587 review F7: a partial Remove Example on the origin leaves the copy valid for the rest; a later adopt with a subset of ids
/// copies the changed mark again, so file b follows the current mark and loses nothing.
#[test]
fn a_partial_remove_example_is_copied_again_with_the_next_adopt() {
    let r = row("lr_partial", 20, 0.3, 48_000, 48_000, None);
    let (t0, t1) = (r.kicks[0] - 0.05, r.kicks[2] + 0.05);
    let m = r
        .svc
        .track_learn_mark(&r.sid, "a", "this", Some((t0, t1)), None)
        .unwrap();
    let id = m["mark"]["id"].as_str().unwrap().to_string();
    let ats: Vec<f64> = m["mark"]["at"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(ats.len() >= 3, "{ats:?}");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let n_before = full_learn_of(&r, "b")["row"][0]["fps"].as_array().unwrap().len();
    r.svc.track_learn_remove(&r.sid, "a", &id, Some(ats[1])).unwrap();
    let m2 = r
        .svc
        .track_learn_mark(&r.sid, "a", "not", None, Some(first_of(&r, "a", &r.clicks)))
        .unwrap();
    let id2 = m2["mark"]["id"].as_str().unwrap().to_string();
    r.svc
        .track_learn_adopt_with(&r.sid, "b", "a", Some(std::slice::from_ref(&id2)), true)
        .unwrap();
    let row_b = full_learn_of(&r, "b")["row"].as_array().unwrap().clone();
    let copy = |i: &str| row_b.iter().find(|e| e["id"] == i).cloned();
    let old = copy(&id).expect("the copy of the changed mark is still there");
    assert_eq!(
        old["fps"].as_array().unwrap().len(),
        n_before - 1,
        "and it follows the origin: one example less"
    );
    assert!(copy(&id2).is_some(), "the new mark is copied");
}

// ---- #607: the check before the copy ----

/// File "a" holds `n_a` kicks and `n_a` thumps. File "b" holds the first `kb` kicks, the first `cb` thumps and, in the
/// kick slots after its own, `weak` kicks at a hundredth of the level (candidates under the Sensitivity).
fn peer_row(tag: &str, n_a: usize, kb: usize, cb: usize, weak: usize) -> Row {
    let root = tmp(tag);
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    let total = n_a.max(kb).max(cb);
    let (kicks, clicks) = grid(total + weak, 0.3);
    let dur = kicks.last().unwrap() + 1.5;
    let sr = 48_000;
    let a = mix(
        &kick_signal(&kicks[..n_a], dur, sr),
        &click_signal(&clicks[..n_a], dur, sr),
    );
    let mut b = mix(
        &kick_signal(&kicks[..kb], dur, sr),
        &click_signal(&clicks[..cb], dur, sr),
    );
    if weak > 0 {
        let w: Vec<f32> = kick_signal(&kicks[total..total + weak], dur, sr)
            .iter()
            .map(|v| v * 0.01)
            .collect();
        b = mix(&b, &w);
    }
    let specs = [
        Spec {
            name: "a",
            role: "kick",
            note: 36,
            x: a,
            sr,
        },
        Spec {
            name: "b",
            role: "kick",
            note: 36,
            x: b,
            sr,
        },
    ];
    let dir = project(&root, "Row", &specs);
    let sid = svc.project_open(&dir.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    svc.analyze_start(&sid, None, None, None).unwrap();
    wait_done(&svc, &sid);
    Row {
        dir,
        svc,
        sid,
        kicks: kicks[..n_a].to_vec(),
        clicks: clicks[..n_a].to_vec(),
    }
}

fn live_of(r: &Row, name: &str) -> usize {
    events(r, name)
        .iter()
        .filter(|e| e.get("cut").is_none() && e.get("bleed").is_none())
        .count()
}

/// Forget This on a thump of file a (and Learn This on a kick): the rule of the DAW track.
fn forget_rule(r: &Row) {
    make_rule(r, "a");
}

/// The other way round: Learn This on a thump, Forget This on a kick. A file of kicks only loses every hit to it.
fn swapped_rule(r: &Row) {
    r.svc
        .track_learn_mark(&r.sid, "a", "this", None, Some(first_of(r, "a", &r.clicks)))
        .unwrap();
    r.svc
        .track_learn_mark(&r.sid, "a", "not", None, Some(first_of(r, "a", &r.kicks)))
        .unwrap();
}

/// #607: a copy that takes out nearly every hit of a file of another instrument is refused, and the refusal stores
/// nothing: the learn and the hits of the peer are byte-equal, the project is not dirty, the own file is unchanged.
#[test]
fn adopt_refuses_a_peer_of_another_instrument_and_stores_nothing() {
    let r = row("m15_refuse", 100, 0.3, 48_000, 48_000, Some(false)); // b: kicks only
    swapped_rule(&r);
    r.svc.project_save(&r.sid).unwrap();
    let (la, ea) = (learn_of(&r, "a"), events(&r, "a"));
    let (lb, eb) = (learn_of(&r, "b"), events(&r, "b"));
    let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_eq!(ad["refused"], true, "{ad}");
    assert_eq!(ad["adopted"], 0);
    assert!(ad["would_out"].as_u64().unwrap() >= 90, "{ad}");
    // the answer says what is in the file now (an old page prints these counts)
    assert_eq!(
        (ad["learn_out_before"].as_u64(), ad["learn_out_after"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(ad["hits"], ad["hits_before"]);
    assert!(ad.get("filter").is_none());
    assert_eq!((events(&r, "b"), learn_of(&r, "b")), (eb, lb));
    assert_eq!((events(&r, "a"), learn_of(&r, "a")), (ea, la));
    assert_eq!(
        r.svc.project_get(&r.sid).unwrap()["dirty"],
        false,
        "a refusal does not dirty the project"
    );
}

/// #607: `force` applies the refused copy; it is the argument of one call and nothing is stored: the next call asks again.
#[test]
fn adopt_with_force_applies_the_refused_copy_in_one_step() {
    let r = row("m15_force", 100, 0.3, 48_000, 48_000, Some(false));
    swapped_rule(&r);
    let first = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert_ne!(first["refused"], true, "{first}");
    assert_eq!(first["forced"], true);
    assert!(first["adopted"].as_u64().unwrap() >= 2);
    assert!(first["learn_out_after"].as_u64().unwrap() >= 90);
    // the force is not stored: forget the copies, then the plain call refuses again
    r.svc.track_learn_forget(&r.sid, "b").unwrap();
    assert_eq!(live_of(&r, "b"), events(&r, "b").len());
    assert_eq!(events(&r, "b").iter().filter(|e| is_out(e)).count(), 0);
    let again = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_eq!(
        again["refused"], true,
        "the force of the first call is not kept: {again}"
    );
}

/// #607: the limit is the guard's: `max(10, 25 % of the hits before)`, read from the service (`guard_limit` of the answers)
/// and the same for cuts and adds. Exactly at the limit passes; one more is refused.
#[test]
fn the_limit_is_the_guard_limit_for_cuts_and_adds() {
    use drumspike_app::learn::guard_limit;
    for (live, want) in [
        (0usize, 10.0),
        (10, 10.0),
        (40, 10.0),
        (41, 10.25),
        (400, 100.0),
        (3000, 750.0),
    ] {
        assert!((guard_limit(live) - want).abs() < 1e-9, "{live}");
    }
    // 161 live hits (160 strokes and the stray end hit of the synthetic file): limit 40.25. Forget takes out the thumps of b:
    // 40 pass, 41 are refused
    for (cb, refused) in [(40usize, false), (41, true)] {
        let r = peer_row(&format!("m15_lim{cb}"), 60, 160 - cb, cb, 0);
        forget_rule(&r);
        let live = live_of(&r, "b");
        assert_eq!(live, 161, "the peer has 161 live hits");
        let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
        assert_eq!(ad["refused"] == true, refused, "{cb} thumps of 160: {ad}");
        assert_eq!(ad["guard_limit"].as_f64().unwrap(), guard_limit(161));
        assert_eq!(ad["guard_limit_adds"].as_f64().unwrap(), guard_limit(161));
        if refused {
            assert_eq!(ad["would_out"], 41);
        } else {
            assert_eq!(ad["learn_out_after"], 40);
        }
    }
}

/// #607: the hits of a copy that is allowed are the hits of the dry run: the stored hits are what a fresh pick of the same
/// learn object gives (the check did not read another rule).
#[test]
fn a_dry_run_equals_the_stored_pick() {
    let r = peer_row("m15_equal", 60, 30, 9, 0);
    forget_rule(&r);
    let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_ne!(ad["refused"], true, "{}", ad["would_out"]);
    assert!(
        ad["learn_out_after"].as_u64().unwrap() >= 9,
        "the copy took the thumps out"
    );
    let stored = events(&r, "b");
    r.svc.track_learn_set(&r.sid, "b", &learn_of(&r, "b")).unwrap();
    assert_eq!(
        events(&r, "b"),
        stored,
        "the stored hits are the pick of the learn object"
    );
    assert_eq!(ad["filter"]["events"], Value::Array(stored));
}

/// #607: a peer with no hits is never refused; under about 40 hits the floor of 10 hits rules, not the ratio.
#[test]
fn a_peer_with_no_hits_and_a_small_peer_are_not_refused_below_the_floor() {
    let r = peer_row("m15_empty", 20, 0, 0, 0);
    forget_rule(&r);
    let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_ne!(ad["refused"], true, "{}", ad["would_out"]);
    assert!(
        ad["adopted"].as_u64().unwrap() >= 2,
        "a file with no hits takes the copy"
    );
    // about 30 live hits: 25 % is 7.5, the floor is 10: 10 out pass (9 thumps and the stray end hit), 11 out are refused
    for (cb, refused) in [(9usize, false), (10, true)] {
        let r = peer_row(&format!("m15_small{cb}"), 40, 19, cb, 0);
        forget_rule(&r);
        let live = live_of(&r, "b");
        assert!((29..=33).contains(&live), "live {live}");
        let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
        assert_eq!(ad["refused"] == true, refused, "{cb} thumps of {live}: {ad}");
    }
}

/// #607: the hits the user placed are never taken out, and they count in the live hits of the limit (the rule of the guard).
#[test]
fn edited_hits_are_never_out_and_count_in_the_live_total() {
    // 29 kicks and 10 thumps: 11 out (the thumps and the stray end hit) are over the limit of 10.5 (refused) ...
    let r = peer_row("m15_ed0", 40, 29, 10, 0);
    forget_rule(&r);
    assert_eq!(
        r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap()["refused"],
        true
    );
    // ... but with 10 hits of the user in the file the live total is 51 and the limit 12.75: the same copy passes
    let r = peer_row("m15_ed1", 40, 29, 10, 0);
    let added_ts: Vec<f64> = r.clicks[15..25].to_vec();
    let ops: Vec<Value> = added_ts.iter().map(|t| json!({"op": "add", "t": t})).collect();
    r.svc.events_edit(&r.sid, "b", &ops).unwrap();
    forget_rule(&r);
    let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_ne!(ad["refused"], true, "{}", ad["would_out"]);
    assert!(
        ad["hits_before"].as_u64().unwrap() >= 50,
        "the live hits count the user's hits: {}",
        ad["hits_before"]
    );
    let ev = events(&r, "b");
    let added: Vec<&Value> = ev
        .iter()
        .filter(|e| added_ts.iter().any(|t| (e["t"].as_f64().unwrap() - t).abs() < 1e-3))
        .collect();
    assert_eq!(added.len(), 10);
    assert!(added.iter().all(|e| !is_out(e)), "an edited hit is never taken out");
}

/// #607: redo and the replay of an undo group store the snapshots of the steps: no pick and no check, the same bytes as the
/// first time, also for a forced peer.
#[test]
fn redo_and_undo_replay_give_the_same_bytes_without_a_new_check() {
    let r = row("m15_redo", 100, 0.3, 48_000, 48_000, Some(false));
    let (lb0, eb0) = (learn_of(&r, "b"), events(&r, "b"));
    swapped_rule(&r);
    assert_eq!(
        r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap()["refused"],
        true
    );
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let (lb1, eb1) = (learn_of(&r, "b"), events(&r, "b"));
    assert!(eb1.iter().filter(|e| is_out(e)).count() >= 90);
    for _ in 0..2 {
        let u = r
            .svc
            .track_learn_set_events(&r.sid, "b", &lb0, Some(&Value::Array(eb0.clone())))
            .unwrap();
        assert_ne!(u["refused"], true);
        assert_eq!(
            (events(&r, "b"), learn_of(&r, "b")),
            (eb0.clone(), lb0.clone()),
            "undo: the old bytes"
        );
        let d = r
            .svc
            .track_learn_set_events(&r.sid, "b", &lb1, Some(&Value::Array(eb1.clone())))
            .unwrap();
        assert_ne!(d["refused"], true, "a redo that is over the limit is not asked again");
        assert_eq!(
            (events(&r, "b"), learn_of(&r, "b")),
            (eb1.clone(), lb1.clone()),
            "redo: the bytes of the first time"
        );
    }
}

/// #607: the force is not kept, and a later mark is measured against the hits that are in the peer now: a second Forget on
/// a hit that the forced rule took out already takes out nothing more and is not refused.
#[test]
fn a_second_mark_after_a_forced_one_is_measured_against_the_current_hits() {
    let r = row("m15_second", 100, 0.3, 48_000, 48_000, Some(false));
    swapped_rule(&r);
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    let out0 = events(&r, "b").iter().filter(|e| is_out(e)).count();
    assert!(out0 >= 90);
    let t = first_of(&r, "a", &r.kicks[3..4]);
    let m = r.svc.track_learn_mark(&r.sid, "a", "not", None, Some(t)).unwrap();
    let id = m["mark"]["id"].as_str().unwrap().to_string();
    let ad = r
        .svc
        .track_learn_adopt(&r.sid, "b", "a", Some(std::slice::from_ref(&id)))
        .unwrap();
    assert_ne!(
        ad["refused"], true,
        "the hits that the first force took out are not counted again: {}",
        ad["would_out"]
    );
    assert!(ad["adopted"].as_u64().unwrap() >= 1);
}

/// #607: Learn This can ADD hits to a peer: a file with quiet strokes that the Sensitivity leaves out gets them all from a
/// copied example, and that is refused over the limit like a cut.
#[test]
fn a_learn_this_that_adds_many_hits_to_a_peer_is_refused() {
    let r = peer_row("m15_adds", 20, 5, 0, 40);
    let before = events(&r, "b");
    r.svc
        .track_learn_mark(&r.sid, "a", "this", None, Some(first_of(&r, "a", &r.kicks)))
        .unwrap();
    let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_eq!(ad["refused"], true, "{}", ad["would_add"]);
    assert!(ad["would_add"].as_u64().unwrap() >= 30, "{}", ad["would_add"]);
    assert_eq!(events(&r, "b"), before, "a refusal stores nothing");
    let forced = r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    assert!(
        forced["hits"].as_u64().unwrap() >= 35,
        "force brings the quiet strokes in: {}",
        forced["hits"]
    );
}

/// #607: the page tells copies that the recipe of the file cannot use (the length of a vector is not the recipe's). It
/// reads the lengths from one table, `LN_RECIPE_LEN` in `static/learn.js`; this test keeps it equal to the recipes.
#[test]
fn the_recipe_lengths_of_the_page_table_are_the_recipes() {
    use drumspike_core::similarity::Recipe;
    let js = std::fs::read_to_string(repo_root().join("static/learn.js")).unwrap();
    let line = js
        .lines()
        .find(|l| l.starts_with("const LN_RECIPE_LEN = "))
        .expect("the table is in learn.js");
    for r in [Recipe::Patch, Recipe::Mfcc] {
        let want = format!("\"{}\": {}", r.name(), r.len());
        assert!(line.contains(&want), "{want} is not in {line}");
    }
}

/// #607 / point 6: the check on real sessions. A measure for internal data, not a gate stage: it is `#[ignore]` and needs
/// `DRUMSPIKE_ROW_PROJECT` (a project folder), `DRUMSPIKE_ROW_FILES` (the tracks of one DAW track, comma separated, the first
/// is the file where the marks are made) and `DRUMSPIKE_ROW_LABELS` (a JSON file `{"<track>": [seconds...]}` of the
/// labelled hits). Run: `cargo test -p drumspike-app --release --test learn_row -- --ignored --nocapture real_row`.
/// It works on its own copy of the folder in a temp folder and writes nothing into the project. It marks the first labelled hit
/// of the first file as Learn This and its first hit without a label as Forget This (bleed), copies the rule to every other
/// file without `force`, and prints only aggregates: per audio file (numbered) the hits, the hits out, the hits out that lie
/// within 20 ms of a label (wrongly removed), applied or refused, `x` of `y`, and the time of the step. For a refused file it
/// also prints what `force` would take out. It fails when a variable is missing or when it checks no audio file.
#[test]
#[ignore = "a measure on internal data: needs DRUMSPIKE_ROW_PROJECT, DRUMSPIKE_ROW_FILES and DRUMSPIKE_ROW_LABELS"]
fn real_row() {
    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().filter_map(Result::ok) {
            let (p, q) = (e.path(), to.join(e.file_name()));
            if p.is_dir() {
                copy_tree(&p, &q);
            } else {
                std::fs::copy(&p, &q).unwrap();
            }
        }
    }
    let need = |k: &str| {
        std::env::var(k).unwrap_or_else(|_| {
            panic!("real_row needs {k}: DRUMSPIKE_ROW_PROJECT (project folder), DRUMSPIKE_ROW_FILES (tracks of one DAW track, comma separated, the first holds the marks), DRUMSPIKE_ROW_LABELS (JSON file {{\"track\": [seconds]}})")
        })
    };
    let (project, files, labels) = (
        need("DRUMSPIKE_ROW_PROJECT"),
        need("DRUMSPIKE_ROW_FILES"),
        need("DRUMSPIKE_ROW_LABELS"),
    );
    let files: Vec<String> = files
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert!(
        files.len() >= 2,
        "DRUMSPIKE_ROW_FILES must name at least two tracks (the origin and one peer)"
    );
    let labels: Value =
        serde_json::from_str(&std::fs::read_to_string(&labels).expect("the labels file is not readable"))
            .expect("the labels file is not JSON");
    let label_of = |n: &str| -> Vec<f64> {
        labels[n]
            .as_array()
            .unwrap_or_else(|| {
                panic!(
                    "the labels file has no list for audio file {}",
                    files.iter().position(|f| f == n).unwrap() + 1
                )
            })
            .iter()
            .filter_map(Value::as_f64)
            .collect()
    };
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let root = tmp("real_row");
    let _cleanup = Cleanup(root.clone()); // the temp copy goes at the end, also after a panic
    let copy = root.join("copy");
    copy_tree(std::path::Path::new(&project), &copy);
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    let sid = svc.project_open(&copy.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    let tracks = svc.tracks_get(&sid).unwrap();
    for (i, n) in files.iter().enumerate() {
        assert!(
            tracks["tracks"].get(n).is_some(),
            "audio file {} of DRUMSPIKE_ROW_FILES is not a track of the project",
            i + 1
        );
    }
    let evs = |n: &str| svc.events_get(&sid, n).unwrap()["events"].as_array().unwrap().clone();
    if files.iter().any(|n| evs(n).is_empty()) {
        svc.analyze_start(&sid, Some(files.clone()), None, None).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(1800);
        while svc.analyze_status(&sid)["state"] != "done" {
            assert!(std::time::Instant::now() < end, "the analysis did not finish");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    let stat = |n: &str| {
        let (ev, lab) = (evs(n), label_of(n));
        let live: Vec<&Value> = ev
            .iter()
            .filter(|e| e.get("cut").is_none() && e.get("bleed").is_none())
            .collect();
        let out: Vec<&&Value> = live.iter().filter(|e| is_out(e)).collect();
        let wrong = out
            .iter()
            .filter(|e| lab.iter().any(|l| (l - e["t"].as_f64().unwrap()).abs() <= 0.020))
            .count();
        (live.len(), out.len(), wrong)
    };
    let origin = &files[0];
    let (lab0, ev0) = (label_of(origin), evs(origin));
    let hit_t = |labelled: bool| {
        ev0.iter()
            .filter_map(|e| e["t"].as_f64())
            .find(|t| lab0.iter().any(|l| (l - t).abs() <= 0.020) == labelled)
            .unwrap_or_else(|| {
                panic!(
                    "audio file 1 has no hit {} a label",
                    if labelled { "with" } else { "without" }
                )
            })
    };
    svc.track_learn_mark(&sid, origin, "this", None, Some(hit_t(true)))
        .unwrap();
    let (m, ms) = ms_of_real(|| {
        svc.track_learn_mark(&sid, origin, "not", None, Some(hit_t(false)))
            .unwrap()
    });
    let s0 = stat(origin);
    eprintln!(
        "real_row audio file 1 (origin): hits {} out {} wrongly out {} (guard {} -> {} of {}), {ms:.0} ms",
        s0.0, s0.1, s0.2, m["learn_out_before"], m["learn_out_after"], m["hits"]
    );
    let mut checked = 1;
    let (mut applied, mut refused) = (0, 0);
    for (i, peer) in files.iter().enumerate().skip(1) {
        let before = stat(peer);
        let (ad, ms) = ms_of_real(|| svc.track_learn_adopt(&sid, peer, origin, None).unwrap());
        let n = i + 1;
        if ad["refused"] == true {
            refused += 1;
            eprintln!(
                "real_row audio file {n}: REFUSED, would take out {} of {} hits (limit {}), dry run {ms:.0} ms; hits {} out {}",
                ad["would_out"], ad["would_hits"], ad["guard_limit"], before.0, before.1
            );
            let f = svc.track_learn_adopt_with(&sid, peer, origin, None, true).unwrap();
            let s = stat(peer);
            eprintln!(
                "real_row audio file {n}: if forced: out {} of {}, wrongly out {} (guard {} -> {})",
                s.1, s.0, s.2, f["learn_out_before"], f["learn_out_after"]
            );
        } else {
            applied += 1;
            let s = stat(peer);
            eprintln!(
                "real_row audio file {n}: applied, hits {} out {} (before {}), wrongly out {}, step {ms:.0} ms",
                s.0, s.1, before.1, s.2
            );
        }
        checked += 1;
    }
    eprintln!("real_row: {checked} audio files checked, {applied} applied, {refused} refused");
    assert_eq!(
        applied + refused,
        files.len() - 1,
        "every peer file was either applied or refused"
    );
    assert_eq!(checked, files.len(), "real_row checked every audio file it was given");
}

fn ms_of_real<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = std::time::Instant::now();
    let r = f();
    (r, t.elapsed().as_secs_f64() * 1000.0)
}

/// #607 F5: the check fails closed. When the dry run cannot run (here the audio of the peer is offline), nothing is stored on
/// the peer without `force`: the answer is `refused` with `unchecked` and a `reason`, and the learn and the hits are
/// byte-equal.
#[test]
fn a_peer_that_cannot_be_checked_is_refused_and_stores_nothing() {
    let r = row("m15_offline", 30, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    let wav = r.dir.parent().unwrap().join("daw").join("b.wav");
    assert!(wav.exists(), "{}", wav.display());
    std::fs::rename(&wav, wav.with_extension("gone")).unwrap();
    r.svc.project_save(&r.sid).unwrap();
    let (lb, eb) = (learn_of(&r, "b"), events(&r, "b"));
    let ad = r.svc.track_learn_adopt(&r.sid, "b", "a", None).unwrap();
    assert_eq!(ad["refused"], true, "{ad}");
    assert_eq!(ad["unchecked"], true);
    assert!(ad["reason"].as_str().is_some_and(|s| !s.is_empty()), "{ad}");
    assert_eq!(ad["adopted"], 0);
    assert_eq!((learn_of(&r, "b"), events(&r, "b")), (lb, eb));
    assert_eq!(r.svc.project_get(&r.sid).unwrap()["dirty"], false);
}

// ---- #610: Re-analyze Selection reads the copies ----

/// File "b" holds the copies of the rule "kicks are good, bleed clicks are not" that file "a" made; the whole file is picked
/// again with `sens` first when it is given.
fn copies_row(tag: &str, sens: Option<f64>) -> Row {
    let r = row(tag, 40, 0.3, 48_000, 48_000, None);
    if let Some(v) = sens {
        set_sens(&r, v);
        r.svc.analyze_start(&r.sid, None, None, None).unwrap();
        wait_done(&r.svc, &r.sid);
    }
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    r
}

fn set_sens(r: &Row, v: f64) {
    let p = json!({"thresholds": drumspike_app::sensitivity::thresholds_of(v), "sensitivity": v, "min_gap_ms": 20,
        "refine": true, "shift_samples": 0, "vel_lo_db": -40, "vel_hi_db": -6});
    for n in ["a", "b"] {
        r.svc
            .track_params_set(&r.sid, n, p.as_object().unwrap(), false)
            .unwrap();
    }
}

fn in_range(e: &Value, t0: f64, t1: f64) -> bool {
    let t = e["t"].as_f64().unwrap();
    t >= t0 - 1e-9 && t <= t1 + 1e-9
}

/// The hits of the audio file that the copies judge: put the range hits back as the run before the rule left them, so the
/// range run has something to judge. Returns the list the run started from.
fn unjudged_start(r: &Row) -> Vec<Value> {
    let ev = events(r, "b");
    // the rule made the thumps grey; a hand write of the unmarked list is the state of a file the rule never reached
    let plain: Vec<Value> = ev
        .iter()
        .map(|e| {
            let mut e = e.clone();
            e.as_object_mut().unwrap().remove("filtered");
            e
        })
        .collect();
    r.svc.events_set(&r.sid, "b", &Value::Array(plain.clone())).unwrap();
    plain
}

#[test]
fn a_range_run_on_a_file_with_copies_judges_the_new_hits_by_the_copies() {
    let r = copies_row("m16_judge", None);
    unjudged_start(&r);
    let (t0, t1) = (2.0, 6.0);
    let a = r.svc.reanalyze_selection(&r.sid, "b", t0, t1, false).unwrap();
    let ev = events(&r, "b");
    let clicks_in = ev.iter().filter(|e| in_range(e, t0, t1) && near(e, &r.clicks)).count();
    let kicks_in = ev.iter().filter(|e| in_range(e, t0, t1) && near(e, &r.kicks)).count();
    assert!(clicks_in >= 8 && kicks_in >= 8);
    let out_clicks = ev
        .iter()
        .filter(|e| in_range(e, t0, t1) && near(e, &r.clicks) && is_out(e))
        .count();
    let out_kicks = ev
        .iter()
        .filter(|e| in_range(e, t0, t1) && near(e, &r.kicks) && is_out(e))
        .count();
    assert_eq!(
        out_clicks, clicks_in,
        "the copies of a Forget take the bleed hits of the range out"
    );
    assert_eq!(out_kicks, 0, "and keep the good ones");
    assert_eq!(a["out"], json!(clicks_in), "{a}");
    assert_eq!(
        a["judged"].as_u64().unwrap() + a["unjudged"].as_u64().unwrap(),
        a["n_new"].as_u64().unwrap(),
        "{a}"
    );
    assert_eq!(a["unjudged"], 0, "the kept candidates cover the range: {a}");
}

#[test]
fn the_hits_outside_the_range_stay_byte_equal_when_the_copies_judge() {
    // the file was picked at sensitivity 120, the settings say 20 now: a whole-file pick would change the hits outside
    let r = copies_row("m16_outside", Some(120.0));
    set_sens(&r, 20.0);
    let before = events(&r, "b");
    let (t0, t1) = (3.0, 5.5);
    r.svc.reanalyze_selection(&r.sid, "b", t0, t1, false).unwrap();
    let after = events(&r, "b");
    let outside = |v: &[Value]| v.iter().filter(|e| !in_range(e, t0, t1)).cloned().collect::<Vec<_>>();
    assert!(!outside(&before).is_empty());
    assert_eq!(
        outside(&after),
        outside(&before),
        "nothing outside the range moves, goes or changes a flag"
    );
}

#[test]
fn edited_hits_in_the_range_are_never_taken_out() {
    let r = copies_row("m16_edited", None);
    unjudged_start(&r);
    // a bleed hit of the range that the user edited by hand (a velocity set by hand marks it edited; its time stays)
    let list = events(&r, "b");
    let i = list
        .iter()
        .position(|e| near(e, &r.clicks) && in_range(e, 2.5, 6.0))
        .unwrap();
    let spot = list[i]["t"].as_f64().unwrap();
    r.svc
        .events_edit(
            &r.sid,
            "b",
            &[json!({"op": "velocity", "index": i, "v": 90, "edited": true})],
        )
        .unwrap();
    let a = r.svc.reanalyze_selection(&r.sid, "b", 2.0, 6.0, true).unwrap();
    let ev = events(&r, "b");
    let placed = ev
        .iter()
        .find(|e| (e["t"].as_f64().unwrap() - spot).abs() < 1e-6)
        .expect("the edited hit stays");
    assert!(!is_out(placed), "{placed}");
    assert!(a["out"].as_u64().unwrap() > 0, "the other bleed hits did go: {a}");
}

#[test]
fn a_new_hit_that_the_pick_lacks_stays_and_is_counted_unjudged() {
    let r = copies_row("m16_unjudged", None);
    unjudged_start(&r);
    // the kept candidates are gone (a changed source that was not analysed again): the pick cannot run
    std::fs::remove_file(r.dir.join("Analysis/b/candidates.bin")).unwrap();
    let n_before = events(&r, "b").iter().filter(|e| in_range(e, 2.0, 6.0)).count();
    let a = r.svc.reanalyze_selection(&r.sid, "b", 2.0, 6.0, false).unwrap();
    assert_eq!(a["judged"], 0, "{a}");
    assert_eq!(a["unjudged"], a["n_new"], "{a}");
    let n_after = events(&r, "b").iter().filter(|e| in_range(e, 2.0, 6.0)).count();
    assert_eq!(n_after as u64, a["n_new"].as_u64().unwrap());
    assert!(
        n_after >= n_before - 1,
        "no hit is lost: {n_before} before, {n_after} after"
    );
}

#[test]
fn the_answer_counts_judged_out_and_unjudged() {
    let r = copies_row("m16_counts", None);
    unjudged_start(&r);
    // the rule: edited hits are not judged and not counted, so judged + unjudged = n_new - the edited hits of the range
    let list = events(&r, "b");
    let i = list
        .iter()
        .position(|e| near(e, &r.clicks) && in_range(e, 2.0, 7.0))
        .unwrap();
    r.svc
        .events_edit(
            &r.sid,
            "b",
            &[json!({"op": "velocity", "index": i, "v": 90, "edited": true})],
        )
        .unwrap();
    let a = r.svc.reanalyze_selection(&r.sid, "b", 1.0, 8.0, true).unwrap();
    for k in ["judged", "out", "unjudged"] {
        assert!(a[k].is_u64(), "{k} in {a}");
    }
    assert!(a["out"].as_u64().unwrap() <= a["judged"].as_u64().unwrap());
    assert_eq!(
        a["judged"].as_u64().unwrap() + a["unjudged"].as_u64().unwrap() + 1,
        a["n_new"].as_u64().unwrap(),
        "{a}"
    );
    let ev = events(&r, "b");
    let edited = ev
        .iter()
        .filter(|e| in_range(e, 1.0, 8.0) && e["edited"] == true)
        .count();
    assert_eq!(edited, 1);
    assert_eq!(
        a["out"].as_u64().unwrap() as usize,
        ev.iter().filter(|e| in_range(e, 1.0, 8.0) && is_out(e)).count()
    );
}

#[test]
fn a_range_run_on_a_file_without_copies_runs_no_pick() {
    // file a holds its own marks only (the filter is on): the range run has no copies to read and answers as before
    let r = row("m16_plain", 40, 0.3, 48_000, 48_000, None);
    make_rule(&r, "a");
    let a = r.svc.reanalyze_selection(&r.sid, "a", 2.0, 6.0, false).unwrap();
    for k in ["judged", "out", "unjudged"] {
        assert!(a.get(k).is_none(), "{k} in {a}");
    }
    let ev = events(&r, "a");
    let clicks_in = ev
        .iter()
        .filter(|e| in_range(e, 2.0, 6.0) && near(e, &r.clicks))
        .count();
    let out_clicks = ev
        .iter()
        .filter(|e| in_range(e, 2.0, 6.0) && near(e, &r.clicks) && is_out(e))
        .count();
    assert!(clicks_in >= 8);
    assert!(
        out_clicks <= 1,
        "rule 5 reads the example times only; no score pick ran: {out_clicks} of {clicks_in}"
    );
}

#[test]
fn a_range_run_while_the_store_guard_is_held_can_plan() {
    // the run holds the store guard of the project; the plan must not meet its own guard (it would answer 409 busy)
    let r = copies_row("m16_guard", None);
    unjudged_start(&r);
    let a = r.svc.reanalyze_selection(&r.sid, "b", 2.0, 6.0, false).unwrap();
    assert!(a["judged"].as_u64().unwrap() > 0, "{a}");
}

/// #610 F3: file "b" holds kicks, bleed clicks and, after every fourth kick, one more click 22 ms later (the pair).
fn pair_row(tag: &str) -> (Row, Vec<f64>) {
    let (n, step, sr) = (40usize, 0.3f64, 48_000u32);
    let (kicks, clicks) = grid(n, step);
    let pairs: Vec<f64> = kicks.iter().step_by(4).map(|k| k + 0.022).collect();
    let dur = kicks.last().unwrap() + 1.5;
    let root = tmp(tag);
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    let a = mix(&kick_signal(&kicks, dur, sr), &click_signal(&clicks, dur, sr));
    let b_clicks: Vec<f64> = clicks.iter().chain(&pairs).copied().collect();
    let b = mix(&kick_signal(&kicks, dur, sr), &click_signal(&b_clicks, dur, sr));
    let specs = [
        Spec {
            name: "a",
            role: "kick",
            note: 36,
            x: a,
            sr,
        },
        Spec {
            name: "b",
            role: "kick",
            note: 36,
            x: b,
            sr,
        },
    ];
    let dir = project(&root, "Pair", &specs);
    let sid = svc.project_open(&dir.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    svc.analyze_start(&sid, None, None, None).unwrap();
    wait_done(&svc, &sid);
    (
        Row {
            dir,
            svc,
            sid,
            kicks,
            clicks,
        },
        pairs,
    )
}

/// #616: a row of FOUR audio files of one DAW track, all at 48 kHz: each holds `n` kicks and `n` clicks (the shape
/// of the dense measure of #610, small here: the same input for the byte test and the measure).
fn row4(tag: &str, n: usize, step: f64) -> Row {
    let root = tmp(tag);
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    let (kicks, clicks) = grid(n, step);
    let dur = kicks.last().unwrap() + 1.5;
    let x = mix(&kick_signal(&kicks, dur, 48_000), &click_signal(&clicks, dur, 48_000));
    let specs: Vec<Spec> = ["a", "b", "c", "d"]
        .iter()
        .map(|&name| Spec {
            name,
            role: "kick",
            note: 36,
            x: x.clone(),
            sr: 48_000,
        })
        .collect();
    let dir = project(&root, "Row", &specs);
    let sid = svc.project_open(&dir.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    svc.analyze_start(&sid, None, None, None).unwrap();
    wait_done(&svc, &sid);
    Row {
        dir,
        svc,
        sid,
        kicks,
        clicks,
    }
}

/// #616: one Learn action on the row: one Learn This on file a and one copy on each other file (the page's Apply:
/// `track_learn_mark`, then `track_learn_adopt` per peer, `force` so the measure never stops at the guard).
fn one_action(r: &Row) -> String {
    let m = r
        .svc
        .track_learn_mark(&r.sid, "a", "this", None, Some(first_of(r, "a", &r.kicks)))
        .unwrap();
    let id = m["mark"]["id"].as_str().unwrap().to_string();
    for p in ["b", "c", "d"] {
        r.svc
            .track_learn_adopt_with(&r.sid, p, "a", Some(std::slice::from_ref(&id)), true)
            .unwrap();
    }
    id
}

/// #616: the bytes of the project document after the action: the `.drumspike` JSON with the wall-clock keys
/// (`created`, `modified`) and the absolute paths of the temporary root taken out. Two builds of the same input
/// then compare byte for byte; the bytes of the serial path are the bytes that main gives.
fn project_bytes(r: &Row) -> String {
    r.svc.project_save(&r.sid).unwrap();
    let f = std::fs::read_dir(&r.dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.path().extension().is_some_and(|x| x == "drumspike"))
        .unwrap()
        .path();
    let s = String::from_utf8(std::fs::read(&f).unwrap()).unwrap();
    let root = r.dir.parent().unwrap().to_string_lossy().to_string();
    let mut v: Value = serde_json::from_str(s.replace(&root, "<root>").as_str()).unwrap();
    strip_volatile(&mut v);
    v.to_string()
}

/// #616: the keys that differ between two builds of the same project: the wall-clock times (`created`,
/// `modified`, the `mtime` of the source records).
fn strip_volatile(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.shift_remove("created");
            o.shift_remove("modified");
            o.shift_remove("mtime");
            for x in o.values_mut() {
                strip_volatile(x);
            }
        }
        Value::Array(a) => {
            for x in a {
                strip_volatile(x);
            }
        }
        _ => {}
    }
}

/// #616: one action on a row of 4 audio files gives the same project bytes as the serial path (the bytes that main
/// gives): `DRUMSPIKE_REFINE_SERIAL` keeps the one-by-one refinement of main, without it the refinements run on all
/// cores. The pick runs in both orders with the same input, so the parallel split changed no byte.
#[test]
fn one_action_on_a_row_of_4_files_leaves_the_project_bytes_of_the_serial_path() {
    unsafe { std::env::set_var("DRUMSPIKE_REFINE_SERIAL", "1") };
    let serial = row4("lr4_bytes_serial", 20, 0.3);
    let m = one_action(&serial);
    let bytes_serial = project_bytes(&serial);
    unsafe { std::env::remove_var("DRUMSPIKE_REFINE_SERIAL") };
    let parallel = row4("lr4_bytes_parallel", 20, 0.3);
    let m2 = one_action(&parallel);
    let bytes_parallel = project_bytes(&parallel);
    assert_eq!(m, m2, "the mark id is the same");
    for p in ["b", "c", "d"] {
        let row = full_learn_of(&parallel, p)["row"]
            .as_array()
            .expect("the copies exist")
            .clone();
        assert_eq!(row.len(), 1, "{p}: {row:?}");
        assert!(
            row[0]["fps"].as_array().is_some_and(|f| !f.is_empty()),
            "{p} holds vectors"
        );
    }
    assert_eq!(
        bytes_parallel, bytes_serial,
        "the project bytes of the parallel action are the serial bytes"
    );
}

/// #616: the measure of the dense row (4 audio files of 10 minutes, 3001 hits each), run by hand in a release build:
/// `cargo test -p drumspike-app --release --test learn_row measure_dense_row_of_4 -- --ignored --nocapture`.
/// The action runs once on the serial path (`DRUMSPIKE_REFINE_SERIAL`, the time of main) and once in parallel,
/// each on a fresh row of the same input, and prints both times and the ratio. The ratio is 2.0 or more on the
/// same host (measured 2026-12-05, 20 cores: 2574 ms before, 744 ms after, ratio 3.46).
#[test]
#[ignore = "a measurement: four files of 10 minutes"]
fn measure_dense_row_of_4_files_of_ten_minutes() {
    use std::time::Instant;
    unsafe { std::env::set_var("DRUMSPIKE_REFINE_SERIAL", "1") };
    let before = row4("lr4_dense_serial", 3001, 0.2);
    let t = Instant::now();
    let _ = one_action(&before);
    let before_ms = t.elapsed().as_secs_f64() * 1000.0;
    unsafe { std::env::remove_var("DRUMSPIKE_REFINE_SERIAL") };
    let after = row4("lr4_dense_parallel", 3001, 0.2);
    let t = Instant::now();
    let _ = one_action(&after);
    let after_ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "#616 one Learn action on a dense row of 4 files (3001 hits each): before {before_ms:.0} ms, after {after_ms:.0} ms, ratio {:.2}",
        before_ms / after_ms
    );
}

#[test]
fn a_flag_that_an_own_forget_example_set_is_not_cleared_by_the_copies() {
    let (r, pairs) = pair_row("m16_rule5");
    make_rule(&r, "a");
    r.svc.track_learn_adopt_with(&r.sid, "b", "a", None, true).unwrap();
    // file b holds its own Forget example on the second hit of a pair: the kick before it lies within the reach of the
    // example (rule 5 takes it out), and the copies alone call that kick good
    let pair = pairs[2];
    let list = events(&r, "b");
    let click = list
        .iter()
        .find(|e| (e["t"].as_f64().unwrap() - pair).abs() < 0.01)
        .expect("the pair click is a hit");
    let kick = list
        .iter()
        .find(|e| (e["t"].as_f64().unwrap() - (pair - 0.022)).abs() < 0.01)
        .expect("the kick before it is a hit");
    let (tc, tk) = (click["t"].as_f64().unwrap(), kick["t"].as_f64().unwrap());
    assert!(tc - tk < 0.03, "the pair lies within the reach of one example");
    r.svc.track_learn_mark(&r.sid, "b", "not", None, Some(tc)).unwrap();
    let _ = unjudged_start(&r);
    let a = r
        .svc
        .reanalyze_selection(&r.sid, "b", tk - 0.5, tc + 0.5, false)
        .unwrap();
    assert!(a["judged"].as_u64().unwrap() > 0, "{a}");
    let ev = events(&r, "b");
    let k = ev
        .iter()
        .find(|e| (e["t"].as_f64().unwrap() - tk).abs() < 1e-3)
        .unwrap();
    assert!(
        is_out(k),
        "rule 5 took the kick out by the own example time; the copies do not clear it: {k}"
    );
}
