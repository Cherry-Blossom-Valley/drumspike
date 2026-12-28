use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use drumspike_core::io::{WavFormat, WavSpec, encode_wav};
use drumspike_core::project::{add_track, build_source, new_project, save_project};
use serde_json::{Value, json};

use super::*;
use crate::Service;

const SR: u32 = 48_000;

/// Hits every 0.5 s from `first`: a decaying tone of `hz` with some noise of `noise` on it.
fn drum(first: f64, hz: f64, noise: f64, secs: f64) -> Vec<f32> {
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; (secs * srf) as usize];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut at = first;
    while at + 0.3 < secs {
        let i0 = (at * srf) as usize;
        for k in 0..(0.25 * srf) as usize {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let white = (seed as f64 / u64::MAX as f64) * 2.0 - 1.0;
            let t = k as f64 / srf;
            let env = (t / 0.0005).min(1.0) * (-t / 0.05).exp();
            x[i0 + k] += (0.7 * env * ((std::f64::consts::TAU * hz * t).sin() + noise * white)) as f32;
        }
        at += 0.5;
    }
    x
}

fn write(path: &Path, x: &[f32]) {
    let spec = WavSpec {
        sample_rate: SR,
        channels: 1,
        format: WavFormat::Float32,
        extensible: false,
        channel_mask: 0,
    };
    std::fs::write(path, encode_wav(&spec, x, None)).unwrap();
}

/// The kit: name, role, signal.
fn kit() -> [(&'static str, &'static str, Vec<f32>); 4] {
    [
        ("kick", "kick", drum(0.25, 60.0, 0.02, 4.0)),
        ("snare top", "snare", drum(0.5, 190.0, 0.6, 4.0)),
        ("tom1", "tom", drum(0.35, 120.0, 0.05, 4.0)),
        ("hat", "hat", drum(0.45, 7000.0, 1.0, 4.0)),
    ]
}

/// An empty folder for one test.
fn folder(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ds_detcache_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Add the kit track `i` to the open project (its WAV in `root`).
fn add(svc: &Service, sid: &str, root: &Path, i: usize) {
    let (name, role, x) = kit()[i].clone();
    let wav = root.join(format!("{name}.wav"));
    write(&wav, &x);
    let op = svc.inner.registry.get(sid).unwrap();
    let mut g = lock(&op);
    let rec = build_source(&wav, &g.project.dir, "referenced").unwrap();
    add_track(&mut g.project, name, Some(rec), role, 36, Some("average")).unwrap();
    g.paths.insert(name.into(), Some(wav));
    g.status.insert(name.into(), drumspike_core::project::SourceStatus::Ok);
    g.mark_dirty();
}

/// A service with an open project of the first `n` kit tracks.
fn open(root: &Path, n: usize) -> (Service, String) {
    let svc = Service::new(ServiceConfig::default());
    let mut p = new_project(root, "Kit").unwrap();
    save_project(&mut p).unwrap();
    let op = svc.inner.registry.register(p);
    let sid = lock(&op).sid.clone();
    for i in 0..n {
        add(&svc, &sid, root, i);
    }
    (svc, sid)
}

/// Analyse `tracks` (all of them when empty), wait, and answer the job.
fn analyse(svc: &Service, sid: &str) -> Value {
    svc.analyze_start(sid, None, None, None).unwrap();
    let t0 = Instant::now();
    loop {
        let st = svc.analyze_status(sid);
        if st["state"] == "done" {
            for (name, t) in st["tracks"].as_object().unwrap() {
                assert_eq!(t["state"], "done", "{name}: {t}");
            }
            return st;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "the job does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn reused(svc: &Service) -> usize {
    svc.inner.detections.reused.load(Ordering::SeqCst)
}

fn events(svc: &Service, sid: &str, name: &str) -> Value {
    svc.events_get(sid, name).unwrap()["events"].clone()
}

/// How many of the two tracks of the project a second job answers from the store after `change`.
fn reused_after(tag: &str, change: impl FnOnce(&Service, &str, &Path)) -> usize {
    let root = folder(tag);
    let (svc, sid) = open(&root, 2);
    analyse(&svc, &sid);
    assert_eq!(reused(&svc), 0, "the first job detects every track");
    change(&svc, &sid, &root);
    analyse(&svc, &sid);
    let n = reused(&svc);
    std::fs::remove_dir_all(&root).unwrap();
    n
}

#[test]
fn an_unchanged_track_is_not_detected_again() {
    let root = folder("same");
    let (svc, sid) = open(&root, 2);
    analyse(&svc, &sid);
    let before = [events(&svc, &sid, "kick"), events(&svc, &sid, "snare top")];
    assert!(before.iter().all(|e| !e.as_array().unwrap().is_empty()));
    analyse(&svc, &sid);
    assert_eq!(reused(&svc), 2);
    assert_eq!([events(&svc, &sid, "kick"), events(&svc, &sid, "snare top")], before);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_unsaved_parameter_change_detects_the_track_again() {
    for (tag, params) in [
        ("shift", json!({"shift_samples": 48})),
        ("sens", json!({"sensitivity": 110})),
        ("gap", json!({"min_gap_ms": 30})),
    ] {
        let n = reused_after(tag, |svc, sid, _| {
            svc.track_params_set(sid, "kick", params.as_object().unwrap(), false)
                .unwrap();
        });
        assert_eq!(n, 1, "{tag}: only the snare is reused");
    }
}

#[test]
fn a_relinked_file_detects_the_track_again() {
    let n = reused_after("relink", |svc, sid, root| {
        let other = root.join("other.wav");
        write(&other, &drum(0.4, 60.0, 0.02, 4.0));
        svc.project_relink(sid, "kick", other.to_str().unwrap(), true).unwrap();
    });
    assert_eq!(n, 1);
}

#[test]
fn new_content_at_the_same_path_detects_the_track_again() {
    let n = reused_after("content", |_, _, root| {
        // the same name and the same size
        write(&root.join("kick.wav"), &drum(0.4, 60.0, 0.02, 4.0));
    });
    assert_eq!(n, 1);
}

#[test]
fn a_role_change_detects_the_track_again() {
    let n = reused_after("role", |svc, sid, _| {
        svc.track_set_role(sid, "kick", "tom", None, None, None, None).unwrap();
    });
    assert_eq!(n, 1);
}

#[test]
fn a_learn_change_detects_the_track_again() {
    let n = reused_after("learn", |svc, sid, _| {
        let op = svc.inner.registry.get(sid).unwrap();
        let mut g = lock(&op);
        let tr = g.track_mut("kick").unwrap();
        tr.extra.insert("learn".into(), json!({"on": false}));
    });
    assert_eq!(n, 1);
}

/// The tracks come one at a time with an analysis after each, and every answer and the saved tracks are the ones of
/// a run that detects every track in every job.
#[test]
fn rounds_with_reuse_give_what_rounds_without_it_give() {
    let run = |tag: &str, off: bool| {
        let root = folder(tag);
        let (svc, sid) = open(&root, 0);
        svc.inner.detections.off.store(off, Ordering::SeqCst);
        let mut answers = Vec::new();
        for i in 0..kit().len() {
            add(&svc, &sid, &root, i);
            answers.push(analyse(&svc, &sid));
        }
        svc.project_save(&sid).unwrap();
        let op = svc.inner.registry.get(&sid).unwrap();
        let tracks: Vec<Value> = {
            let g = lock(&op);
            kit()
                .iter()
                .map(|(name, ..)| {
                    let mut t =
                        serde_json::to_value(g.project.doc.tracks().find(|(n, _)| n == name).unwrap().1).unwrap();
                    t.as_object_mut().unwrap().remove("source"); // the folder and the times differ
                    t
                })
                .collect()
        };
        let n = reused(&svc);
        std::fs::remove_dir_all(&root).unwrap();
        (answers, tracks, n)
    };
    let with = run("rounds-on", false);
    let without = run("rounds-off", true);
    assert_eq!(with.2, 6, "rounds 2 to 4 reuse 1, 2 and 3 tracks");
    assert_eq!(without.2, 0);
    assert_eq!(with.0, without.0, "the job answers");
    assert_eq!(with.1, without.1, "the saved tracks");
}

#[test]
fn the_store_stays_within_its_budget_and_drops_the_oldest() {
    let cache = DetectionCache::default();
    let hits = BUDGET_BYTES / size_of::<Hit>() / 2;
    let entry = || Detection {
        analysis: Analysis {
            events: Vec::with_capacity(hits),
            branches: Default::default(),
            roll: Vec::new(),
            learn_out: Vec::new(),
            learned: Vec::new(),
        },
        record: Value::Null,
        dsp: DspKept {
            cands: Vec::new(),
            params: drumspike_core::detect::onset::OnsetParams::for_role(drumspike_core::detect::onset::Role::Kick),
            weak_limit: 0.0,
        },
    };
    let key = |i: u8| input(&[f32::from(i)], SR, &[]);
    cache.put(key(1), entry());
    cache.put(key(2), entry());
    assert!(
        cache.get(&key(1)).is_none(),
        "two halves and the allowance are over the budget"
    );
    assert!(cache.get(&key(2)).is_some());
}

#[test]
fn the_key_changes_with_each_input() {
    let base = input(&[0.0, 1.0], SR, &["kick", "ffmpeg"]);
    for other in [
        input(&[0.0, 0.5], SR, &["kick", "ffmpeg"]),
        input(&[0.0, 1.0], 44_100, &["kick", "ffmpeg"]),
        input(&[0.0, 1.0], SR, &["kickf", "fmpeg"]),
        input(&[0.0, 1.0, 0.0], SR, &["kick", "ffmpeg"]),
    ] {
        assert_ne!(other, base);
    }
    let cfg = ServiceConfig::default();
    let params = AnalyzeParams::default();
    let rule = AnalyzeParams {
        rule: drumspike_core::refine::RefineRule::Reference,
        ..AnalyzeParams::default()
    };
    assert_ne!(key(&base, &params, &cfg), key(&base, &rule, &cfg));
}
