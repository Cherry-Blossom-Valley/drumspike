//! #610: the copies of Learn marks (`learn.row`) are light on the wire: no `fps`, no `atk`. The full entries stay in the
//! document and in the store of the open project, so an undo and a redo give the old bytes of the project without a new
//! measure of the audio. All signals are synthetic (a kick, a sharp click); no session of the owner is read.

mod common;

use common::*;
use drumspike_app::Service;
use drumspike_app::learn_wire::LearnStore;
use serde_json::{Value, json};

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

struct W {
    root: std::path::PathBuf,
    dir: std::path::PathBuf,
    svc: Service,
    sid: String,
    kicks: Vec<f64>,
    clicks: Vec<f64>,
    names: Vec<Vec<&'static str>>,
}

/// `tracks` DAW tracks of `files` audio files each; every file holds 80 kicks and 80 bleed clicks. The first file of
/// each DAW track holds a mark of 63 examples that the other files hold as copies (the setup of #607 / #610).
fn world(tag: &str, tracks: usize, files: usize, copies: bool) -> W {
    let (n, step, sr) = (80usize, 0.3f64, 48_000u32);
    let kicks: Vec<f64> = (0..n).map(|i| 0.25 + step * i as f64).collect();
    let clicks: Vec<f64> = (0..n).map(|i| 0.25 + step * (i as f64 + 0.5)).collect();
    let dur = kicks.last().unwrap() + 1.5;
    let root = tmp(tag);
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    let x: Vec<f32> = kick_signal(&kicks, dur, sr)
        .iter()
        .zip(click_signal(&clicks, dur, sr))
        .map(|(a, b)| a + b)
        .collect();
    let mut names = vec![];
    let mut specs = vec![];
    for t in 0..tracks {
        let mut row = vec![];
        for f in 0..files {
            let nm: &'static str = Box::leak(format!("t{t}f{f}").into_boxed_str());
            row.push(nm);
            specs.push(Spec {
                name: nm,
                role: "kick",
                note: 36,
                x: x.clone(),
                sr,
            });
        }
        names.push(row);
    }
    let dir = project(&root, "W", &specs);
    let sid = svc.project_open(&dir.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    svc.analyze_start(&sid, None, None, None).unwrap();
    wait_done(&svc, &sid);
    let w = W {
        root,
        dir,
        svc,
        sid,
        kicks,
        clicks,
        names,
    };
    if copies {
        let last = w.kicks[31] + 0.1;
        for row in &w.names {
            w.svc
                .track_learn_mark(&w.sid, row[0], "this", Some((0.0, last)), None)
                .unwrap();
            for f in &row[1..] {
                w.svc.track_learn_adopt_with(&w.sid, f, row[0], None, true).unwrap();
            }
        }
    }
    w
}

impl W {
    fn doc(&self) -> Value {
        self.svc.project_save(&self.sid).unwrap();
        let f = std::fs::read_dir(&self.dir)
            .unwrap()
            .filter_map(Result::ok)
            .find(|e| e.path().extension().is_some_and(|x| x == "drumspike"))
            .unwrap()
            .path();
        serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap()
    }
    /// The saved project file without the `modified` stamp (two saves of one state differ in that key only).
    fn file_norm(&self) -> Value {
        let mut d = self.doc();
        d.as_object_mut().unwrap().remove("modified");
        d
    }
    fn full_learn(&self, name: &str) -> Value {
        self.doc()["tracks"][name]["learn"].clone()
    }
    fn learn(&self, name: &str) -> Value {
        self.svc.tracks_get(&self.sid).unwrap()["tracks"][name]["learn"].clone()
    }
    fn events(&self, name: &str) -> Value {
        Value::Array(
            self.svc.events_get(&self.sid, name).unwrap()["events"]
                .as_array()
                .unwrap()
                .clone(),
        )
    }
    fn hit(&self, name: &str, ts: &[f64]) -> f64 {
        self.events(name)
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["t"].as_f64().unwrap())
            .find(|t| ts.iter().any(|x| (x - t).abs() < 0.02))
            .unwrap()
    }
}

fn sz(v: &Value) -> usize {
    v.to_string().len()
}

/// The one action of the page on a row: a mark on the first file, a copy to each other file. Answers in order.
fn action(w: &W, row: &[&str], kind: &str) -> Vec<Value> {
    let h = w.hit(row[0], &w.clicks);
    let m = w.svc.track_learn_mark(&w.sid, row[0], kind, None, Some(h)).unwrap();
    let id = m["mark"]["id"].as_str().unwrap().to_string();
    let mut out = vec![m];
    for f in &row[1..] {
        out.push(
            w.svc
                .track_learn_adopt_with(&w.sid, f, row[0], Some(std::slice::from_ref(&id)), true)
                .unwrap(),
        );
    }
    out
}

#[test]
fn an_answer_on_the_8_by_4_project_carries_no_vectors_and_stays_under_its_size_bound() {
    let w = world("lw_size", 8, 4, true);
    let peer = w.names[0][1];
    // a mark on a file that holds 63 copies, and the whole list of tracks
    let m = w
        .svc
        .track_learn_mark(&w.sid, peer, "not", None, Some(w.hit(peer, &w.clicks)))
        .unwrap();
    assert!(sz(&m) <= 16 * 1024, "one mark answer: {} bytes", sz(&m));
    assert!(!m.to_string().contains("\"fps\""), "no vectors in an answer");
    assert_eq!(m["learn"]["row"][0]["n"], 63, "the page still gets the count");
    assert!(m["learn"]["row"][0]["dim"].as_u64().unwrap() > 0);
    let all: usize = action(&w, &w.names[1], "not").iter().map(sz).sum();
    assert!(all <= 64 * 1024, "the four answers of one action: {all} bytes");
    let tg = w.svc.tracks_get(&w.sid).unwrap();
    assert!(sz(&tg) <= 100 * 1024, "tracks_get of 32 files: {} bytes", sz(&tg));
    assert!(!tg.to_string().contains("\"fps\""));
    // the document still holds the vectors
    assert_eq!(w.full_learn(peer)["row"][0]["fps"].as_array().unwrap().len(), 63);
}

#[test]
fn undo_and_redo_give_the_project_bytes_of_the_first_time() {
    let w = world("lw_undo", 2, 4, true);
    let row = w.names[0].clone();
    let s0 = w.file_norm();
    let before: Vec<(Value, Value)> = row.iter().map(|n| (w.learn(n), w.events(n))).collect();
    action(&w, &row, "not");
    let s1 = w.file_norm();
    assert_ne!(s0, s1, "the action changed the project");
    let after: Vec<(Value, Value)> = row.iter().map(|n| (w.learn(n), w.events(n))).collect();
    // the origin audio goes away: a rebuild of the vectors on undo or redo would fail
    let wav = w.root.join("daw/t0f0.wav");
    let hidden = w.root.join("daw/t0f0.hidden");
    std::fs::rename(&wav, &hidden).unwrap();
    for _ in 0..2 {
        for (n, (l, e)) in row.iter().zip(&before).map(|(n, (l, e))| (n, (l, e))) {
            w.svc.track_learn_set_events(&w.sid, n, l, Some(e)).unwrap();
        }
        assert_eq!(w.file_norm(), s0, "undo: the old bytes");
        for (n, (l, e)) in row.iter().zip(&after) {
            w.svc.track_learn_set_events(&w.sid, n, l, Some(e)).unwrap();
        }
        assert_eq!(w.file_norm(), s1, "redo: the bytes of the first time");
    }
    std::fs::rename(&hidden, &wav).unwrap();
}

#[test]
fn an_unknown_ref_is_refused_and_nothing_is_stored() {
    let w = world("lw_gone", 1, 2, true);
    let b = w.names[0][1];
    let before = w.full_learn(b);
    let mut l = w.learn(b);
    l["threshold"] = json!(0.9);
    l["row"][0]["ref"] = json!("00000000000000000000000000000000");
    let e = w.svc.track_learn_set(&w.sid, b, &l).unwrap_err();
    assert_eq!(e.code, 409, "{e:?}");
    assert!(e.message.contains("no longer in memory"), "{e:?}");
    assert_eq!(w.full_learn(b), before, "nothing was stored, also not the threshold");
}

#[test]
fn a_light_entry_that_the_page_changed_is_refused() {
    let w = world("lw_changed", 1, 2, true);
    let b = w.names[0][1];
    let before = w.full_learn(b);
    for (key, v) in [
        ("kind", json!("not")),
        ("id", json!("zz")),
        ("from", json!("x")),
        ("n", json!(5)),
        ("dim", json!(7)),
    ] {
        let mut l = w.learn(b);
        l["row"][0][key] = v;
        let e = w.svc.track_learn_set(&w.sid, b, &l).unwrap_err();
        assert_eq!(e.code, 400, "{key}: {e:?}");
    }
    // a light entry with no `ref` has no vectors at all
    let mut l = w.learn(b);
    l["row"][0].as_object_mut().unwrap().remove("ref");
    assert_eq!(w.svc.track_learn_set(&w.sid, b, &l).unwrap_err().code, 400);
    let mut l = w.learn(b);
    l["row"][0]["at"][0] = json!(123.0);
    assert_eq!(w.svc.track_learn_set(&w.sid, b, &l).unwrap_err().code, 400);
    assert_eq!(w.full_learn(b), before);
}

#[test]
fn an_entry_with_vectors_is_still_accepted_and_stored_as_sent() {
    let w = world("lw_full", 1, 2, true);
    let b = w.names[0][1];
    let mut full = w.full_learn(b);
    full["threshold"] = json!(0.8);
    full["auto"] = json!(false);
    let a = w.svc.track_learn_set(&w.sid, b, &full).unwrap();
    assert!(!a.to_string().contains("\"fps\""), "the answer is light for everyone");
    assert_eq!(w.full_learn(b), full, "stored as sent");
}

#[test]
fn the_store_belongs_to_the_open_project() {
    let w = world("lw_store", 1, 2, true);
    let b = w.names[0][1];
    let light = w.learn(b);
    assert!(w.svc.learn_store_size(&w.sid).unwrap().0 >= 1);
    // save as: the same open project, the old light entries still work
    let out = w.root.join("saveas");
    std::fs::create_dir_all(&out).unwrap();
    w.svc
        .project_save_as(&w.sid, Some("Copy"), Some(out.to_str().unwrap()), false, None)
        .unwrap();
    w.svc.track_learn_set(&w.sid, b, &light).unwrap();
    // close and open again: a new project, an empty store, the old ref is gone
    w.svc.project_close(&w.sid, true).unwrap();
    let sid2 = w.svc.project_open(&out.join("Copy").display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        w.svc.learn_store_size(&sid2).unwrap().0,
        0,
        "a new open project starts empty"
    );
    assert_eq!(w.svc.track_learn_set(&sid2, b, &light).unwrap_err().code, 409);
    // a read of the list fills it again
    let again = w.svc.tracks_get(&sid2).unwrap()["tracks"][b]["learn"].clone();
    assert_eq!(again, light, "the same content gives the same ref");
    w.svc.track_learn_set(&sid2, b, &again).unwrap();
}

#[test]
fn the_wire_form_of_every_track_expands_to_the_stored_object() {
    let w = world("lw_round", 2, 4, true);
    let doc = w.doc();
    let store = LearnStore::default();
    let mut rows = 0;
    for row in &w.names {
        for n in row {
            let full = doc["tracks"][*n]["learn"].clone();
            let light = store.light(full.clone());
            assert_eq!(store.expand(&light).unwrap(), full, "{n}");
            if full.get("row").is_some() {
                rows += 1;
                assert!(light["row"][0].get("fps").is_none() && light["row"][0]["n"] == 63);
            }
            // the service shows the same object
            assert_eq!(w.learn(n), light, "{n}: the answer is the wire form");
        }
    }
    assert_eq!(rows, 6);
    assert_eq!(store.size().0, 2, "peers with equal vectors share one entry");
}

#[test]
fn a_removed_track_with_copies_comes_back_with_its_vectors() {
    let w = world("lw_restore", 1, 3, true);
    let b = w.names[0][1];
    let before = w.full_learn(b);
    let rm = w.svc.tracks_remove(&w.sid, &[b.to_string()], true).unwrap();
    assert!(!rm.to_string().contains("\"fps\""), "the snapshot holds no vectors");
    w.svc.tracks_restore(&w.sid, &rm["snapshot"]).unwrap();
    assert_eq!(w.full_learn(b), before);
}

#[test]
fn a_learn_answer_without_copies_is_the_stored_object_byte_for_byte() {
    let w = world("lw_plain", 1, 1, false);
    let a = w.names[0][0];
    let m = w
        .svc
        .track_learn_mark(&w.sid, a, "this", None, Some(w.hit(a, &w.kicks)))
        .unwrap();
    assert_eq!(m["learn"], w.full_learn(a));
    let nm = w
        .svc
        .track_learn_mark(&w.sid, a, "not", None, Some(w.hit(a, &w.clicks)))
        .unwrap();
    assert_eq!(nm["learn"], w.full_learn(a));
    let id = nm["mark"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        w.svc.track_learn_flip(&w.sid, a, &id).unwrap()["learn"],
        w.full_learn(a)
    );
    assert_eq!(w.learn(a), w.full_learn(a));
    let mut l = w.learn(a);
    l["threshold"] = json!(0.7);
    assert_eq!(w.svc.track_learn_set(&w.sid, a, &l).unwrap()["learn"], l);
    assert_eq!(
        w.svc.track_learn_remove(&w.sid, a, &id, None).unwrap()["learn"],
        w.full_learn(a)
    );
    assert!(!w.full_learn(a).to_string().contains("\"ref\""));
}

#[test]
fn the_store_after_50_actions_is_small_and_never_drops_an_entry() {
    let w = world("lw_fifty", 8, 4, true);
    let row = w.names[0].clone();
    let (n0, b0) = w.svc.learn_store_size(&w.sid).unwrap();
    // every action reads the list once (the page loads it) and marks one more hit on the first file
    let hits: Vec<f64> = w
        .events(row[0])
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["t"].as_f64().unwrap())
        .filter(|t| w.clicks.iter().any(|c| (c - t).abs() < 0.02))
        .take(50)
        .collect();
    assert_eq!(hits.len(), 50);
    for t in &hits {
        let m = w.svc.track_learn_mark(&w.sid, row[0], "not", None, Some(*t)).unwrap();
        let id = m["mark"]["id"].as_str().unwrap().to_string();
        for f in &row[1..] {
            w.svc
                .track_learn_adopt_with(&w.sid, f, row[0], Some(std::slice::from_ref(&id)), true)
                .unwrap();
        }
        w.svc.tracks_get(&w.sid).unwrap();
    }
    let (n1, b1) = w.svc.learn_store_size(&w.sid).unwrap();
    eprintln!("#610 store: {n0} entries {b0} bytes at the start; {n1} entries {b1} bytes after 50 actions");
    assert!(n1 >= n0 + 50, "an entry that an earlier step may need is never dropped");
    // each action here marks a bleed hit inside the range of the first mark, so the copy of that mark changes and is stored
    // again (about 70 KB an action): the worst case of 50 actions, 4.5 MB measured
    assert!(b1 <= 8 * 1024 * 1024, "the store after 50 actions on 8 x 4: {b1} bytes");
}

#[test]
fn a_restored_entry_without_vectors_is_refused_and_nothing_is_stored() {
    let w = world("lw_f2", 1, 2, true);
    let b = w.names[0][1];
    let rm = w.svc.tracks_remove(&w.sid, &[b.to_string()], true).unwrap();
    let mut bad = rm["snapshot"].clone();
    bad[0]["track"]["learn"]["row"] = json!([{"id": "m1", "from": w.names[0][0], "kind": "this"}]);
    let e = w.svc.tracks_restore(&w.sid, &bad).unwrap_err();
    assert_eq!(e.code, 400, "{e:?}");
    assert!(
        w.doc()["tracks"].get(b).is_none(),
        "nothing was stored: the track is still out"
    );
    // the real snapshot still restores it
    w.svc.tracks_restore(&w.sid, &rm["snapshot"]).unwrap();
    assert_eq!(w.full_learn(b)["row"][0]["fps"].as_array().unwrap().len(), 63);
}
