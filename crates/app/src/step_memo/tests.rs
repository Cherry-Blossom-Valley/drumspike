use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use drumspike_core::detect::tom_bleed::SourceKind;
use drumspike_core::io::{WavFormat, WavSpec, encode_wav};
use drumspike_core::project::{add_track, build_source, new_project, save_project};
use drumspike_core::role::Role;
use drumspike_core::rules::TomPairRule;
use serde_json::{Value, json};

use super::*;
use crate::{Service, ServiceConfig};

const SR: u32 = 48_000;

/// Hits every 0.5 s from `first`: a decaying tone of `hz`.
fn drum(first: f64, hz: f64, level: f64) -> Vec<f32> {
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 4 * SR as usize];
    let mut at = first;
    while at + 0.3 < 4.0 {
        let i0 = (at * srf) as usize;
        for k in 0..(0.25 * srf) as usize {
            let t = k as f64 / srf;
            let env = (t / 0.0005).min(1.0) * (-t / 0.05).exp();
            x[i0 + k] += (level * env * (std::f64::consts::TAU * hz * t).sin()) as f32;
        }
        at += 0.5;
    }
    x
}

fn dec(samples: Vec<f32>, sr: u32) -> Arc<Decoded> {
    Arc::new(Decoded { sr, samples })
}

fn reused(memo: &StepMemo) -> usize {
    memo.reused.load(Ordering::SeqCst)
}

/// `call` with every variant runs the pass again; `base` again is answered from the store.
type Variant<'a> = (&'a str, &'a dyn Fn(&StepMemo));

fn check_keys(base: impl Fn(&StepMemo), variants: &[Variant]) {
    let memo = StepMemo::default();
    base(&memo);
    for (name, call) in variants {
        call(&memo);
        assert_eq!(reused(&memo), 0, "{name} is not in the key");
    }
    base(&memo);
    assert_eq!(reused(&memo), 1, "the same pass is not run again");
}

#[test]
fn a_re_detection_is_kept_for_the_same_arguments_only() {
    let x = dec(drum(0.25, 120.0, 0.7), SR);
    let same = dec(x.samples.clone(), SR);
    let mut other = x.samples.clone();
    other[100] += 1e-3;
    let other = dec(other, SR);
    let rate = dec(x.samples.clone(), 44_100);
    let p = OnsetParams::for_role(Role::Tom);
    let mut p2 = p.clone();
    p2.delta *= 1.5;
    let rules = RuleSet::default();
    let doubt = RuleSet {
        tom_pair: TomPairRule::Doubt,
        ..RuleSet::default()
    };
    let research = ResearchOverrides::default();
    let soft_db = ResearchOverrides {
        a1_soft_db: Some(20.0),
        ..ResearchOverrides::default()
    };
    let run =
        |m: &StepMemo, soft, d: &Arc<Decoded>, p: &OnsetParams, ex: &[usize], r: &RuleSet, o: &ResearchOverrides| {
            let out = m.onsets(soft, d, p, ex, r, o).unwrap();
            assert!(!out.1.is_empty(), "the pass finds candidates");
        };
    check_keys(
        |m| run(m, false, &x, &p, &[], &rules, &research),
        &[
            ("the soft pass", &|m| run(m, true, &x, &p, &[], &rules, &research)),
            ("a sample", &|m| run(m, false, &other, &p, &[], &rules, &research)),
            ("the rate", &|m| run(m, false, &rate, &p, &[], &rules, &research)),
            ("a parameter", &|m| run(m, false, &x, &p2, &[], &rules, &research)),
            ("the exclusion", &|m| run(m, false, &x, &p, &[0], &rules, &research)),
            ("the rules", &|m| run(m, false, &x, &p, &[], &doubt, &research)),
            ("the research numbers", &|m| {
                run(m, false, &x, &p, &[], &rules, &soft_db);
            }),
        ],
    );
    // the signal counts, not the decode that holds it
    let memo = StepMemo::default();
    run(&memo, false, &x, &p, &[], &rules, &research);
    run(&memo, false, &same, &p, &[], &rules, &research);
    assert_eq!(reused(&memo), 1);
}

#[test]
fn a_tom_bleed_measure_is_kept_for_the_same_arguments_only() {
    let a = dec(drum(0.25, 120.0, 0.7), SR);
    let b = dec(drum(0.4, 90.0, 0.6), SR);
    let k = dec(drum(0.1, 60.0, 0.8), SR);
    let p = TomBleedParams::default();
    let p2 = TomBleedParams {
        winner_margin_db: p.winner_margin_db + 1.0,
        ..p.clone()
    };
    // (drum of the first tom, its hit, the source's kind and hit, the source's signal)
    let run = |m: &StepMemo, drum: &str, at: i64, kind, src_at: i64, src: &Arc<Decoded>, sr, p: &TomBleedParams| {
        let source = SourceMic {
            kind,
            signal: &src.samples,
            hits: vec![src_at],
        };
        let toms = [
            (
                TomMic {
                    drum: drum.into(),
                    signal: &a.samples,
                    hits: vec![at],
                },
                &a,
            ),
            (
                TomMic {
                    drum: "tom2".into(),
                    signal: &b.samples,
                    hits: vec![19_200],
                },
                &b,
            ),
        ];
        m.tom_bleed(&toms, &[(source, src)], sr, p).unwrap();
    };
    let kick = SourceKind::Kick;
    check_keys(
        |m| run(m, "tom1", 12_000, kick, 4800, &k, SR, &p),
        &[
            ("the drum", &|m| run(m, "tom3", 12_000, kick, 4800, &k, SR, &p)),
            ("a hit", &|m| run(m, "tom1", 12_001, kick, 4800, &k, SR, &p)),
            ("the source kind", &|m| {
                run(m, "tom1", 12_000, SourceKind::Snare, 4800, &k, SR, &p);
            }),
            ("a source hit", &|m| run(m, "tom1", 12_000, kick, 4801, &k, SR, &p)),
            ("the source signal", &|m| run(m, "tom1", 12_000, kick, 4800, &b, SR, &p)),
            ("the rate", &|m| run(m, "tom1", 12_000, kick, 4800, &k, 44_100, &p)),
            ("a parameter", &|m| run(m, "tom1", 12_000, kick, 4800, &k, SR, &p2)),
        ],
    );
}

#[test]
fn a_tom_pair_measure_is_kept_for_the_same_arguments_only() {
    let a = dec(drum(0.25, 120.0, 0.7), SR);
    let b = dec(drum(0.25, 90.0, 0.1), SR);
    let p = TomBleedParams::default();
    let p2 = TomBleedParams {
        winner_margin_db: p.winner_margin_db + 1.0,
        ..p.clone()
    };
    #[derive(Clone, Copy)]
    struct V<'a> {
        drum: &'a str,
        time: f64,
        output: bool,
        target: bool,
        guarded: bool,
    }
    let v = V {
        drum: "tom2",
        time: 0.25,
        output: true,
        target: true,
        guarded: true,
    };
    let run = |m: &StepMemo, v: V, second: &Arc<Decoded>, sr, p: &TomBleedParams| {
        let (t1, yes) = ([0.25], [true]);
        let (time, output, target) = ([v.time], [v.output], [v.target]);
        let mics = [
            (
                PairMic {
                    drum: "tom1",
                    signal: &a.samples,
                    times: &t1,
                    output: &yes,
                    target: &yes,
                    guarded: true,
                },
                &a,
            ),
            (
                PairMic {
                    drum: v.drum,
                    signal: &second.samples,
                    times: &time,
                    output: &output,
                    target: &target,
                    guarded: v.guarded,
                },
                second,
            ),
        ];
        m.tom_pairs(&mics, sr, p);
    };
    check_keys(
        |m| run(m, v, &b, SR, &p),
        &[
            ("the drum", &|m| run(m, V { drum: "tom3", ..v }, &b, SR, &p)),
            ("a time", &|m| run(m, V { time: 0.251, ..v }, &b, SR, &p)),
            ("the output", &|m| run(m, V { output: false, ..v }, &b, SR, &p)),
            ("the target", &|m| run(m, V { target: false, ..v }, &b, SR, &p)),
            ("the guard", &|m| run(m, V { guarded: false, ..v }, &b, SR, &p)),
            ("the signal", &|m| run(m, v, &a, SR, &p)),
            ("the rate", &|m| run(m, v, &b, 44_100, &p)),
            ("a parameter", &|m| run(m, v, &b, SR, &p2)),
        ],
    );
}

#[test]
fn the_store_stays_within_its_bytes_and_drops_the_oldest_first() {
    let memo = StepMemo::default();
    let third = BUDGET_BYTES / 3;
    for i in 0..3u8 {
        memo.put([i; 32], third, Arc::new(i));
    }
    assert_eq!(memo.get::<u8>(&[0; 32]), Some(0), "used again: now the newest");
    memo.put([3; 32], third, Arc::new(3u8));
    assert_eq!(memo.get::<u8>(&[1; 32]), None, "the oldest left");
    assert_eq!(memo.get::<u8>(&[0; 32]), Some(0));
    assert_eq!(memo.get::<u8>(&[2; 32]), Some(2));
    assert_eq!(memo.get::<u8>(&[3; 32]), Some(3));
    memo.put([4; 32], BUDGET_BYTES + 1, Arc::new(4u8));
    assert_eq!(memo.get::<u8>(&[4; 32]), None, "larger than the budget: not kept");
}

/// The digest does not depend on the threads and sees every chunk.
#[test]
fn a_signal_digest_sees_the_last_chunk() {
    let mut x = vec![0.0f32; 5 * CHUNK + 7];
    let before = signal_digest(&x, SR);
    assert_eq!(signal_digest(&x, SR), before);
    *x.last_mut().unwrap() = 1.0;
    assert_ne!(signal_digest(&x, SR), before);
    assert_ne!(signal_digest(&x[..x.len() - 1], SR), before);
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

/// A service with an open project of two toms, a kick, a snare and a hat.
fn session(root: &Path) -> (Service, String) {
    let svc = Service::new(ServiceConfig::default());
    let mut p = new_project(root, "Kit").unwrap();
    save_project(&mut p).unwrap();
    let op = svc.inner.registry.register(p);
    let sid = lock(&op).sid.clone();
    for (name, role, x) in [
        ("kick", "kick", drum(0.25, 60.0, 0.8)),
        ("snare top", "snare", drum(0.5, 190.0, 0.7)),
        ("tom1", "tom", drum(0.35, 120.0, 0.7)),
        ("tom2", "tom", drum(0.15, 90.0, 0.6)),
        ("hat", "hat", drum(0.45, 7000.0, 0.5)),
    ] {
        let wav: PathBuf = root.join(format!("{name}.wav"));
        write(&wav, &x);
        let mut g = lock(&op);
        let rec = build_source(&wav, &g.project.dir, "referenced").unwrap();
        add_track(&mut g.project, name, Some(rec), role, 36, Some("average")).unwrap();
        g.paths.insert(name.into(), Some(wav));
        g.status.insert(name.into(), drumspike_core::project::SourceStatus::Ok);
        g.mark_dirty();
    }
    (svc, sid)
}

fn analyse(svc: &Service, sid: &str) -> Value {
    svc.analyze_start(sid, None, None, None).unwrap();
    let t0 = Instant::now();
    loop {
        let st = svc.analyze_status(sid);
        if st["state"] == "done" {
            return st;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "the job does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The job answer and, per track, the hits and the detector record after a job, the hat removed and a second job.
fn removal(tag: &str, off: bool) -> (Value, usize) {
    let root = std::env::temp_dir().join(format!("ds_stepmemo_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let (svc, sid) = session(&root);
    svc.inner.step_memo.off.store(off, Ordering::SeqCst);
    analyse(&svc, &sid);
    svc.tracks_remove(&sid, &["hat".into()], false).unwrap();
    let job = analyse(&svc, &sid);
    let op = svc.inner.registry.get(&sid).unwrap();
    let tracks: Vec<Value> = ["kick", "snare top", "tom1", "tom2"]
        .iter()
        .map(|n| {
            let events = svc.events_get(&sid, n).unwrap()["events"].clone();
            let record = lock(&op).track(n).unwrap().extra.get("detector").cloned();
            json!({"track": n, "events": events, "detector": record})
        })
        .collect();
    let n = reused(&svc.inner.step_memo);
    std::fs::remove_dir_all(&root).unwrap();
    (
        json!({"state": job["state"], "tracks": job["tracks"], "stored": tracks}),
        n,
    )
}

#[test]
fn a_job_after_a_removed_hat_reuses_the_step_passes_with_the_same_result() {
    let (kept, reused) = removal("kept", false);
    let (fresh, none) = removal("fresh", true);
    assert!(reused > 0, "the second job takes no kept pass");
    assert_eq!(none, 0);
    assert_eq!(kept, fresh);
}

#[test]
fn a_flam_measure_is_kept_for_the_same_arguments_only() {
    let x = dec(drum(0.25, 190.0, 0.7), SR);
    let mut other = x.samples.clone();
    other[100] += 1e-3;
    let other = dec(other, SR);
    let rate = dec(x.samples.clone(), 44_100);
    let p = FlamParams::default();
    let p2 = FlamParams {
        rise_db: p.rise_db + 1.0,
        ..p
    };
    let pass = FlamPass {
        late_db: Some(-6.0),
        share: Some(0.0),
        strokes: Vec::new(),
    };
    let rule = RefineRule::CURRENT;
    // the pass is kept on a miss, as the step does
    let run = |m: &StepMemo, d: &Arc<Decoded>, hits: &[f64], p: &FlamParams, version, rule| {
        let key = m.flam_key(d, hits, p, version, rule);
        if m.flam_pass(&key).is_none() {
            m.keep_flam_pass(key, &pass);
        }
    };
    check_keys(
        |m| run(m, &x, &[0.25], &p, 2, rule),
        &[
            ("a sample", &|m| run(m, &other, &[0.25], &p, 2, rule)),
            ("the rate", &|m| run(m, &rate, &[0.25], &p, 2, rule)),
            ("a hit", &|m| run(m, &x, &[0.250_000_1], &p, 2, rule)),
            ("a removed hit", &|m| run(m, &x, &[], &p, 2, rule)),
            ("a parameter", &|m| run(m, &x, &[0.25], &p2, 2, rule)),
            ("the version", &|m| run(m, &x, &[0.25], &p, 1, rule)),
            ("the refine rule", &|m| {
                run(m, &x, &[0.25], &p, 2, RefineRule::Reference);
            }),
        ],
    );
    let kept = FlamSource {
        gain: Some(-20.0),
        bleed: vec![true],
    };
    let source = |m: &StepMemo, hits: &[f64], src: &Arc<Decoded>| {
        let key = m.flam_source_key(&m.flam_key(&x, hits, &p, 2, rule), src);
        if m.flam_source(&key).is_none() {
            m.keep_flam_source(key, &kept);
        }
    };
    check_keys(
        |m| source(m, &[0.25], &other),
        &[
            ("the source's signal", &|m| source(m, &[0.25], &x)),
            ("the source's rate", &|m| source(m, &[0.25], &rate)),
            ("the target's pass", &|m| source(m, &[0.26], &other)),
        ],
    );
}

/// A drum stroke at `at` seconds: a tone of `hz` (40 ms decay) and noise (`decay` s), at `db`.
fn stroke(x: &mut [f32], seed: &mut u64, at: f64, hz: f64, decay: f64, db: f64) {
    let i0 = (at * f64::from(SR)).round() as usize;
    let g = 10f64.powf(db / 20.0);
    for k in 0..SR as usize / 4 {
        let mut uniform = || {
            *seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((*seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        let (u, v) = (uniform(), uniform());
        let noise = (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos() * 0.6;
        let t = k as f64 / f64::from(SR);
        let body = (std::f64::consts::TAU * hz * t).sin() * (-t / 0.04).exp();
        if let Some(out) = x.get_mut(i0 + k) {
            *out += (g * (body + noise * (-t / decay).exp()) / 1.6) as f32;
        }
    }
}

/// The snare's flam hits and record after a job, the hat removed and a second job; with the count of kept results.
fn flam_removal(tag: &str, off: bool) -> (Value, usize) {
    let root = std::env::temp_dir().join(format!("ds_stepmemo_flam_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let svc = Service::new(ServiceConfig::default());
    let mut p = new_project(&root, "Kit").unwrap();
    save_project(&mut p).unwrap();
    let op = svc.inner.registry.register(p);
    let sid = lock(&op).sid.clone();
    let mut seed = 3;
    let mut snare = vec![0.0f32; 12 * SR as usize];
    for i in 0..10 {
        let t = 1.0 + f64::from(i);
        if i % 3 == 2 {
            // a close pair: the model keeps the first stroke only
            stroke(&mut snare, &mut seed, t, 190.0, 0.008, -8.0);
            stroke(&mut snare, &mut seed, t + 0.03, 190.0, 0.06, -6.0);
        } else {
            stroke(&mut snare, &mut seed, t, 190.0, 0.06, -6.0);
        }
    }
    let mut kick = vec![0.0f32; 12 * SR as usize];
    let mut hat = vec![0.0f32; 12 * SR as usize];
    for i in 0..20 {
        stroke(&mut kick, &mut seed, 1.25 + 0.5 * f64::from(i), 60.0, 0.02, -6.0);
        stroke(&mut hat, &mut seed, 1.4 + 0.5 * f64::from(i), 7000.0, 0.01, -10.0);
    }
    for (name, role, x) in [
        ("kick", "kick", kick),
        ("snare top", "snare", snare),
        ("hat", "hat", hat),
    ] {
        let wav: PathBuf = root.join(format!("{name}.wav"));
        write(&wav, &x);
        let mut g = lock(&op);
        let rec = build_source(&wav, &g.project.dir, "referenced").unwrap();
        add_track(&mut g.project, name, Some(rec), role, 36, Some("average")).unwrap();
        g.paths.insert(name.into(), Some(wav));
        g.status.insert(name.into(), drumspike_core::project::SourceStatus::Ok);
        g.mark_dirty();
    }
    svc.inner.step_memo.off.store(off, Ordering::SeqCst);
    analyse(&svc, &sid);
    svc.tracks_remove(&sid, &["hat".into()], false).unwrap();
    analyse(&svc, &sid);
    let events = svc.events_get(&sid, "snare top").unwrap()["events"].clone();
    let record = lock(&op).track("snare top").unwrap().extra.get("detector").cloned();
    let n = reused(&svc.inner.step_memo);
    std::fs::remove_dir_all(&root).unwrap();
    (json!({"events": events, "detector": record}), n)
}

#[test]
fn a_job_after_a_removed_source_finds_the_same_flams_from_the_kept_measures() {
    let (kept, reused) = flam_removal("kept", false);
    let (fresh, none) = flam_removal("fresh", true);
    assert_eq!(none, 0);
    assert!(kept["detector"]["flam"]["added"].as_u64().unwrap() > 0, "{kept}");
    // the pass of the snare and what the kick says of it
    assert!(reused >= 2, "{reused}");
    assert_eq!(kept, fresh);
}
