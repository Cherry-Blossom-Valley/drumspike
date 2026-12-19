use std::sync::atomic::Ordering;

use super::edge::{EdgeTail, edge_foot};
use super::reach::refine_reach;
use super::reference::{convolve_same, hilbert_env, log_envelope};
use super::track::refine_first_motion_peak;
use super::walk::{
    BackTune, FM_SPAN_S, FM_STRICT_MAX_S, FootCap, FootTune, LEAD_IN, Overrun, first_motion_peak, first_motion_traced,
    floor_before, foot_strict, samples,
};
use super::*;
use crate::velocity::{VelocityMap, velocity_map};

const SR: u32 = 48_000;
const W: RefineWindow = RefineWindow::DEFAULT;

/// `tests/helpers.kick_hit`: pitch sweep 125 -> 55 Hz, attack ramp, exponential decay.
fn kick_hit(n: usize, attack_ms: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(n);
    let mut cum = 0.0;
    for i in 0..n {
        let t = i as f64 / f64::from(SR);
        let f = 55.0 + 70.0 * (-t / 0.03).exp();
        cum += f;
        let ph = 2.0 * std::f64::consts::PI * cum / f64::from(SR);
        let env = (t / (attack_ms / 1000.0)).min(1.0) * (-t / 0.12).exp();
        out.push(ph.sin() * env);
    }
    out
}

fn track(onsets: &[(f64, f64)], dur: f64) -> Vec<f32> {
    let mut x = vec![0.0f64; (dur * f64::from(SR)) as usize];
    for &(t, db) in onsets {
        let i = (t * f64::from(SR)).round() as usize;
        let h = kick_hit((0.4 * f64::from(SR)) as usize, 0.5);
        let g = 10f64.powf(db / 20.0);
        for (k, v) in h.iter().enumerate() {
            if i + k < x.len() {
                x[i + k] += v * g;
            }
        }
    }
    x.iter().map(|&v| v as f32).collect()
}

#[test]
fn log_envelope_is_20_log10_of_the_smoothed_envelope() {
    // silence: 20 * log10(0 + 1e-9) = -180 dB in every sample
    assert!(log_envelope(&[0.0; 16], 3).iter().all(|&v| v == 20.0 * 1e-9f64.log10()));
    assert!(log_envelope(&[], 1).is_empty());
    // a cosine of amplitude 0.5 over whole periods: a flat envelope of 0.5 (-6.02 dB)
    let n = 480;
    let seg: Vec<f64> = (0..n)
        .map(|i| 0.5 * (2.0 * std::f64::consts::PI * 10.0 * i as f64 / n as f64).cos())
        .collect();
    let flat = 20.0 * (0.5f64 + 1e-9).log10();
    let e1 = log_envelope(&seg, 1);
    assert_eq!(e1.len(), n);
    assert!(e1.iter().all(|v| (v - flat).abs() < 1e-8));
    // k_sm = 3: np.convolve(mode="same") pads with zeros, so the first and the last
    // value average two of three envelope samples; the rest stay flat
    let e3 = log_envelope(&seg, 3);
    assert_eq!(e3.len(), n);
    let edge = 20.0 * (0.5f64 * 2.0 / 3.0 + 1e-9).log10();
    assert!((e3[0] - edge).abs() < 1e-8 && (e3[n - 1] - edge).abs() < 1e-8);
    assert!(e3[1..n - 1].iter().all(|v| (v - flat).abs() < 1e-8));
    // the same as the steps written out
    let env = hilbert_env(&seg);
    let sm = convolve_same(&env, &[1.0 / 3.0; 3]);
    let want: Vec<f64> = sm.iter().map(|v| 20.0 * (v + 1e-9).log10()).collect();
    assert_eq!(e3, want);
}

#[test]
fn hilbert_env_of_a_cosine_is_flat_and_of_silence_is_zero() {
    let n = 480;
    let seg: Vec<f64> = (0..n)
        .map(|i| (2.0 * std::f64::consts::PI * 10.0 * i as f64 / n as f64).cos())
        .collect();
    let env = hilbert_env(&seg);
    assert_eq!(env.len(), n);
    for v in &env {
        assert!((v - 1.0).abs() < 1e-9, "{v}");
    }
    assert!(hilbert_env(&[0.0; 9]).iter().all(|&v| v == 0.0));
    assert!(hilbert_env(&[]).is_empty());
    // odd length: the h mask covers 1..=(n-1)/2
    let odd: Vec<f64> = (0..101)
        .map(|i| (2.0 * std::f64::consts::PI * 3.0 * f64::from(i) / 101.0).cos())
        .collect();
    for v in hilbert_env(&odd) {
        assert!((v - 1.0).abs() < 1e-9, "{v}");
    }
}

#[test]
fn convolve_same_matches_numpy_centering() {
    // np.convolve(np.arange(1, 4), np.ones(2) / 2, "same") == [0.5, 1.5, 2.5]
    assert_eq!(convolve_same(&[1.0, 2.0, 3.0], &[0.5, 0.5]), vec![0.5, 1.5, 2.5]);
    // kernel 3: [1*0+... ] np.convolve([1,2,3,4], [1,1,1], "same") == [3, 6, 9, 7]
    assert_eq!(
        convolve_same(&[1.0, 2.0, 3.0, 4.0], &[1.0; 3]),
        vec![3.0, 6.0, 9.0, 7.0]
    );
    // kernel longer than the signal: numpy swaps and returns len(kernel) values
    // np.convolve([1,2], [1,1,1], "same") == [1, 3, 3]
    assert_eq!(convolve_same(&[1.0, 2.0], &[1.0; 3]), vec![1.0, 3.0, 3.0]);
    // 8 samples, kernel 9 (the 48 kHz smoothing on the shortest cut): 9 values, offset 3
    let out = convolve_same(&[1.0; 8], &[1.0; 9]);
    assert_eq!(out, vec![4.0, 5.0, 6.0, 7.0, 8.0, 8.0, 7.0, 6.0, 5.0]);
    assert!(convolve_same(&[], &[1.0]).is_empty());
}

#[test]
fn refine_finds_the_attack_of_an_isolated_hit() {
    let x = track(&[(0.5, -3.0)], 1.5);
    let (t, rise) = refine_sr(&x, 0.5 + 0.003, SR, &[], W);
    let i = (t * f64::from(SR)).round() as i64;
    // the 25 % rule lands inside the 0.5 ms attack ramp of the sine sweep
    assert!((24_000..=24_048).contains(&i), "refined to {i}");
    assert!(rise.unwrap() > 6.0, "{rise:?}");
    // the result is a sample index over sr
    assert_eq!(t, i as f64 / f64::from(SR));
}

#[test]
fn refine_returns_t0_for_silence_and_short_cuts() {
    let x = vec![0.0f32; SR as usize];
    let (t, rise) = refine_sr(&x, 0.5, SR, &[], W);
    assert_eq!(t, 0.5);
    assert!(rise.is_some(), "silence has an envelope, the 25 % rule bails out");
    assert_eq!(
        refine_sr(&x[..5], 0.0, SR, &[], W),
        (0.0, None),
        "cut shorter than 8 samples"
    );
    assert_eq!(refine_sr(&x, -5.0, SR, &[], W), (-5.0, None), "t0 before the file");
    assert_eq!(refine_sr(&x, 5.0, SR, &[], W), (5.0, None), "t0 after the file");
}

#[test]
fn neighbours_clip_the_search_window() {
    // two hits 25 ms apart: the second refines to its own attack, not the first one
    let x = track(&[(0.5, -3.0), (0.525, -3.0)], 1.5);
    let (t2, _) = refine_sr(&x, 0.525 + 0.002, SR, &[0.5 + 0.002], W);
    assert!((t2 - 0.525).abs() < 0.0005, "{t2}");
    // an empty window (neighbours at the same time on both sides) returns t0
    assert_eq!(
        refine_sr(&x, 0.525_000_1, SR, &[0.525_000_05, 0.525_000_15], W),
        (0.525_000_1, None)
    );
    // refine_track passes the previous and the next coarse hit
    let r = refine_track(&x, SR, &[0.502, 0.527], W);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0], refine_sr(&x, 0.502, SR, &[0.527], W));
    assert_eq!(r[1], refine_sr(&x, 0.527, SR, &[0.502], W));
}

#[test]
fn the_window_reaches_an_attack_12_ms_after_t0() {
    // the detector is early: an attack 12 ms after t0 is outside -7..+7 (and outside the
    // 10 ms reach of the 25 % rule behind the anchor) but at the end of -2..+12
    let x = track(&[(0.5, -3.0)], 1.5);
    let t0 = 0.488;
    let (t, _) = refine_sr(&x, t0, SR, &[], RefineWindow::DEFAULT);
    let i = (t * f64::from(SR)).round() as i64;
    assert!((24_000..=24_048).contains(&i), "default window: {i}");
    let (t7, _) = refine_sr(&x, t0, SR, &[], RefineWindow::SYMMETRIC_7);
    assert_eq!(t7, t0, "the phase 1 window finds nothing and gives t0 back");
    // an attack 4 ms before t0 is inside -7..+7 only
    let (t_b, _) = refine_sr(&x, 0.504, SR, &[], RefineWindow::SYMMETRIC_7);
    assert!((t_b - 0.5).abs() < 0.0005, "{t_b}");
    // the window is a parameter: lo and hi move the cut and the search range
    let w = RefineWindow {
        lo_ms: -12.0,
        hi_ms: 2.0,
    };
    let (t_w, _) = refine_sr(&x, 0.509, SR, &[], w);
    assert!((t_w - 0.5).abs() < 0.0005, "{t_w}");
    assert_eq!(RefineWindow::default(), RefineWindow::DEFAULT);
    assert_eq!((RefineWindow::DEFAULT.lo_ms, RefineWindow::DEFAULT.hi_ms), (-2.0, 12.0));
    // refine_track passes the window on
    assert_eq!(
        refine_track(&x, SR, &[t0], RefineWindow::SYMMETRIC_7)[0],
        (t7, refine_sr(&x, t0, SR, &[], RefineWindow::SYMMETRIC_7).1)
    );
}

#[test]
fn a_window_without_a_rise_looks_after_its_end_or_keeps_t0() {
    // a decaying tail with no attack in reach: the envelope never rises, t0 stays
    let x = track(&[(0.5, -3.0)], 1.5);
    let (t, rise) = refine_sr(&x, 0.65, SR, &[], RefineWindow::DEFAULT);
    assert_eq!(t, 0.65);
    assert!(rise.is_some_and(|r| r <= 0.0), "{rise:?}");
    // the same tail with an attack 4 ms after the window end: the 25 % rule from the
    // last sample of the search range finds it
    let y = track(&[(0.5, -3.0), (0.666, -3.0)], 1.5);
    let (t2, _) = refine_sr(&y, 0.65, SR, &[], RefineWindow::DEFAULT);
    assert!((t2 - 0.666).abs() < 0.0005, "{t2}");
}

/// `x` plus white noise at `db` dBFS peak (a fixed seed): a real floor, above the 1e-4
/// silence limit of the 25 % rule.
fn noisy(x: &[f32], db: f64) -> Vec<f32> {
    let g = 10f64.powf(db / 20.0);
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    x.iter()
        .map(|&v| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let u = (s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            (f64::from(v) + g * u) as f32
        })
        .collect()
}

fn sample(t: f64) -> i64 {
    (t * f64::from(SR)).round() as i64
}

#[test]
fn rule_versions_and_the_reference_rule() {
    assert_eq!(RefineRule::default(), RefineRule::Reference);
    assert_eq!(
        (
            RefineRule::Reference.version(),
            RefineRule::Reach.version(),
            RefineRule::FirstMotion.version(),
            RefineRule::Foot.version(),
            RefineRule::FootCapped.version(),
            RefineRule::Edge.version(),
            RefineRule::Visible.version(),
            RefineRule::Line.version(),
            RefineRule::Departure.version(),
            RefineRule::Symmetric.version(),
            RefineRule::Baseline.version(),
            RefineRule::Backward.version()
        ),
        (1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12)
    );
    for r in [
        RefineRule::Reference,
        RefineRule::Reach,
        RefineRule::FirstMotion,
        RefineRule::Foot,
        RefineRule::FootCapped,
        RefineRule::Edge,
        RefineRule::Visible,
        RefineRule::Line,
        RefineRule::Departure,
        RefineRule::Symmetric,
        RefineRule::Baseline,
        RefineRule::Backward,
    ] {
        assert_eq!(RefineRule::from_version(u64::from(r.version())), Some(r));
    }
    assert_eq!(RefineRule::from_version(0), None);
    assert_eq!(RefineRule::from_version(13), None);
    assert_eq!(RefineRule::CURRENT, RefineRule::Symmetric);
    // the reference rule is refine_sr, step Kept, on every kind of window
    let x = noisy(&track(&[(0.5, -3.0)], 1.5), -70.0);
    for t0 in [0.486, 0.497, 0.503, 0.65, 2.0] {
        let (t, rise) = refine_sr(&x, t0, SR, &[], W);
        let r = refine_rule(&x, t0, SR, &[], W, RefineRule::Reference);
        assert_eq!(
            (r.t, r.rise, r.step, r.back),
            (t, rise, ReachStep::Kept, BackStep::Off),
            "{t0}"
        );
        // version 2 has no back-track; version 3 is version 2 with it
        let two = refine_rule(&x, t0, SR, &[], W, RefineRule::Reach);
        let three = refine_rule(&x, t0, SR, &[], W, RefineRule::FirstMotion);
        assert_eq!(two.back, BackStep::Off);
        assert_eq!((three.rise, three.step), (two.rise, two.step), "{t0}");
        assert!(three.t <= two.t && three.back != BackStep::Off, "{t0}: {three:?}");
    }
}

#[test]
fn reach_finds_the_attack_the_reference_window_misses() {
    // M3: the DSP frame 17 ms before the attack; the rule window ends 10 ms after an anchor on
    // the floor, so the reference reports a floor sample, 10 ms or more early
    let x = noisy(&track(&[(0.5, -3.0)], 1.5), -70.0);
    let t0 = 0.483;
    let (t1, _) = refine_sr(&x, t0, SR, &[], W);
    assert!(
        sample(t1) < 24_000 - 480,
        "the reference is on the floor: {}",
        sample(t1)
    );
    let r = refine_reach(&x, t0, SR, &[], W);
    assert_eq!(r.step, ReachStep::Reached);
    assert!((24_000..=24_048).contains(&sample(r.t)), "{}", sample(r.t));
    assert!(r.rise.unwrap() > 6.0, "{:?}", r.rise);
    // an attack 19 ms after t0 is still in reach; the same hit refined from near its attack is the same
    let r18 = refine_reach(&x, 0.481, SR, &[], W);
    assert_eq!(r18.step, ReachStep::Reached);
    assert_eq!(r18.t, refine_reach(&x, 0.498, SR, &[], W).t);
    // digital silence: the reference gives t0 back, the reach finds the attack
    let y = track(&[(0.5, -3.0)], 1.5);
    assert_eq!(refine_sr(&y, t0, SR, &[], W).0, t0);
    let ry = refine_reach(&y, t0, SR, &[], W);
    assert_eq!(ry.step, ReachStep::Reached);
    assert!((24_000..=24_048).contains(&sample(ry.t)), "{}", sample(ry.t));
    // a hit the reference window holds is the reference's, bit for bit
    for t0 in [0.497, 0.503, 0.488] {
        let r = refine_reach(&x, t0, SR, &[], W);
        assert_eq!((r.t, r.rise, r.step), {
            let (t, rise) = refine_sr(&x, t0, SR, &[], W);
            (t, rise, ReachStep::Kept)
        });
    }
}

#[test]
fn reach_never_passes_the_midpoint_to_the_next_hit() {
    // the next coarse hit 20 ms after t0: the reach ends at the midpoint (t0 + 10 ms), before
    // the attack at t0 + 17 ms, so the reference stands
    let x = noisy(&track(&[(0.5, -3.0)], 1.5), -70.0);
    let t0 = 0.483;
    let r = refine_reach(&x, t0, SR, &[t0 + 0.020], W);
    assert_eq!(r.step, ReachStep::Kept);
    assert_eq!(r.t, refine_sr(&x, t0, SR, &[t0 + 0.020], W).0);
    // with the next hit 40 ms away the attack is in reach again
    assert_eq!(refine_reach(&x, t0, SR, &[t0 + 0.040], W).step, ReachStep::Reached);
    // a decaying tail without a rise: the reference gives t0 back and nothing follows within
    // 20 ms: t0 stays, flagged
    let r2 = refine_reach(&x, 0.65, SR, &[], W);
    assert_eq!((r2.t, r2.rise, r2.step), {
        let (t, rise) = refine_sr(&x, 0.65, SR, &[], W);
        (t, rise, ReachStep::Unresolved)
    });
    assert_eq!(r2.t, 0.65);
}

#[test]
fn a_window_that_ends_inside_the_attack_keeps_the_reference() {
    // the verifier's case: a floor ripple 9 ms before the onset takes the anchor, so the rule
    // window ends 1 ms into the attack, which starts with a soft click 3 ms before the body.
    // The reference crosses at the click (right); the reach sees only the floor before the
    // window's last millisecond and the body after it. The attack's foot is the click, at the
    // reference's crossing: the reference stands (not the body, 3 ms later)
    let on = 24_000usize;
    let mut buf = vec![0.0f64; SR as usize];
    let tone = |k: usize| (2.0 * std::f64::consts::PI * 2000.0 * k as f64 / f64::from(SR)).sin();
    for k in 0..48 {
        buf[on - 510 + k] += 0.0028 * tone(k); // the ripple, -51 dB, 10.6 ms before the onset
    }
    for k in 0..144 {
        buf[on + k] += 0.02 * tone(k); // the click, -34 dB, 3 ms
    }
    let body = kick_hit((0.4 * f64::from(SR)) as usize, 0.3);
    for (k, v) in body.iter().enumerate() {
        buf[on + 144 + k] += 0.7 * v;
    }
    let x = noisy(&buf.iter().map(|&v| v as f32).collect::<Vec<_>>(), -60.0);
    let t0 = (on as f64 - 600.0) / f64::from(SR);
    let (t1, rise) = refine_sr(&x, t0, SR, &[], W);
    assert!((sample(t1) - on as i64).abs() <= 12, "the reference: {}", sample(t1));
    let r = refine_reach(&x, t0, SR, &[], W);
    assert_eq!((r.t, r.rise, r.step), (t1, rise, ReachStep::Kept));
}

#[test]
fn a_slow_attack_is_not_a_tail() {
    // a tom 100 ms after a quiet hit: its attack swells for 6 ms, sags 1.6 dB and then jumps to
    // the body. The reference's window starts in the swell, its crossing lies before the
    // anchor and falls into a trough: the shape of a tail, but the 5 ms before the window rise
    // (TAIL_RISE_DB). The swell is the tom's own: no coarse time moves the hit later
    let ms = |v: f64| v * 1e-3 * f64::from(SR);
    let env = |k: f64| {
        if k < ms(6.0) {
            0.32 * k / ms(6.0)
        } else if k < ms(8.5) {
            0.32 - 0.1 * (k - ms(6.0)) / ms(2.5)
        } else if k < ms(9.0) {
            0.22 + 0.68 * (k - ms(8.5)) / ms(0.5)
        } else {
            0.9 * (-(k - ms(9.0)) / ms(150.0)).exp()
        }
    };
    let mut buf = vec![0.0f64; SR as usize];
    for (on, g) in [(14_400usize, 0.05), (19_200, 1.0)] {
        for k in 0..(0.3 * f64::from(SR)) as usize {
            let ph = 2.0 * std::f64::consts::PI * 1000.0 * k as f64 / f64::from(SR);
            buf[on + k] += g * env(k as f64) * ph.sin();
        }
    }
    let x = noisy(&buf.iter().map(|&v| v as f32).collect::<Vec<_>>(), -70.0);
    let nb = [0.3];
    // the coarse times whose window holds the attack (earlier ones miss it: the reach's case)
    for k in 0..23 {
        let t0 = 0.390 + f64::from(k) * 0.001;
        let r = refine_reach(&x, t0, SR, &nb, W);
        assert_eq!(
            (r.t, r.step),
            (refine_sr(&x, t0, SR, &nb, W).0, ReachStep::Kept),
            "{t0}"
        );
    }
}

#[test]
fn a_window_past_the_attack_is_no_tail() {
    // a coarse time 8 to 12 ms late: the reference's window starts in the hit's decay, before a
    // dip and a second stroke. The 5 ms before the window are louder than the window (the hit's
    // own attack): no tail, the reference stands (the kit's SoCal Toms#276)
    let ms = |v: f64| v * 1e-3 * f64::from(SR);
    let env = |k: f64| {
        if k < ms(0.5) {
            0.9 * k / ms(0.5)
        } else if k < ms(8.0) {
            0.1 + 0.8 * (-(k - ms(0.5)) / ms(3.0)).exp()
        } else if k < ms(9.0) {
            0.1 + 0.4 * (k - ms(8.0)) / ms(1.0)
        } else {
            0.5 * (-(k - ms(9.0)) / ms(60.0)).exp()
        }
    };
    let on = 24_000usize;
    let mut buf = vec![0.0f64; SR as usize];
    for k in 0..(0.3 * f64::from(SR)) as usize {
        buf[on + k] += env(k as f64) * (2.0 * std::f64::consts::PI * 1000.0 * k as f64 / f64::from(SR)).sin();
    }
    let x = noisy(&buf.iter().map(|&v| v as f32).collect::<Vec<_>>(), -70.0);
    let nb = [0.4];
    for k in 0..5 {
        let t0 = 0.508 + f64::from(k) * 0.001;
        let r = refine_reach(&x, t0, SR, &nb, W);
        assert_eq!(
            (r.t, r.step),
            (refine_sr(&x, t0, SR, &nb, W).0, ReachStep::Kept),
            "{t0}"
        );
    }
}

#[test]
fn a_quieter_event_before_the_hit_stays_its_onset() {
    // a grace note 15 dB under the hit, 12 ms before it: the window holds a rise, so the
    // reference's onset (the grace) stays (a flam is a detection matter, not the reach's)
    let x = noisy(&track(&[(0.488, -18.0), (0.5, -3.0)], 1.5), -70.0);
    let t0 = 0.487;
    let (t, rise) = refine_sr(&x, t0, SR, &[], W);
    assert!((23_424..=23_472).contains(&sample(t)), "the grace: {}", sample(t));
    let r = refine_reach(&x, t0, SR, &[], W);
    assert_eq!((r.t, r.rise, r.step), (t, rise, ReachStep::Kept));
}

#[test]
fn the_tail_fix_starts_the_rule_after_the_previous_tail() {
    // C1: a snare roll at 75 ms (the P4-11b kit's snare: a 190 Hz tone decaying in 70 ms and
    // noise decaying in 110 ms, sharp onsets); the tail of the first hit is above 25 % of the
    // second when the rule window opens
    let mut buf = vec![0.0f64; SR as usize];
    let mut s: u64 = 12345;
    for onset in [0.300, 0.375] {
        let i0 = (onset * f64::from(SR)) as usize;
        for k in 0..(0.4 * f64::from(SR)) as usize {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let u = (s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            let t = k as f64 / f64::from(SR);
            let tone = (0.7 + 2.0 * std::f64::consts::PI * 190.0 * t).sin() * (-t / 0.07).exp();
            buf[i0 + k] += 0.4 * tone + 0.5 * u * (-t / 0.11).exp();
        }
    }
    let x: Vec<f32> = buf.iter().map(|&v| v as f32).collect();
    let onset = 18_000; // 0.375 s
    let t0 = 0.369;
    let (t1, _) = refine_sr(&x, t0, SR, &[0.296], W);
    assert!(
        sample(t1) < onset - 20,
        "the reference is on the tail: {}",
        sample(t1) - onset
    );
    let r = refine_reach(&x, t0, SR, &[0.296], W);
    assert_eq!(r.step, ReachStep::Tail);
    assert!(r.t > t1 && (sample(r.t) - onset).abs() <= 24, "{}", sample(r.t) - onset);
    // the first hit (silence before it) is the reference's
    let r0 = refine_reach(&x, 0.296, SR, &[t0], W);
    assert_eq!((r0.t, r0.step), (refine_sr(&x, 0.296, SR, &[t0], W).0, ReachStep::Kept));
    // the tail must belong to an earlier coarse hit within TAIL_PREV_S: without one (the first
    // burst taken as the hit's own body) or with it 400 ms away, the reference stands
    for nb in [vec![], vec![t0 - 0.4]] {
        let k = refine_reach(&x, t0, SR, &nb, W);
        assert_eq!(
            (k.t, k.step),
            (refine_sr(&x, t0, SR, &nb, W).0, ReachStep::Kept),
            "{nb:?}"
        );
    }
    // refine_track_rule passes the neighbours: the same as one call per hit
    let rr = refine_track_rule(&x, SR, &[0.296, t0], W, RefineRule::Reach);
    assert_eq!(rr, vec![r0, r]);
    let rf = refine_track_rule(&x, SR, &[0.296, t0], W, RefineRule::Reference);
    assert_eq!(
        rf.iter().map(|r| (r.t, r.rise)).collect::<Vec<_>>(),
        refine_track(&x, SR, &[0.296, t0], W)
    );
}

#[test]
fn the_reach_rule_stays_in_the_signal_everywhere() {
    // every coarse time on a 1 ms grid over a busy track (hits 30 to 70 ms apart over a loud
    // floor), at the file's edges and outside it: no panic, a time inside the file, and the
    // reference's result wherever the reach does not act
    let mut on = vec![];
    let mut t: f64 = 0.004;
    while t < 0.9 {
        on.push((t, -3.0 - 20.0 * ((t * 37.0).sin().abs())));
        t += 0.03 + 0.04 * ((t * 11.0).cos().abs());
    }
    let x = noisy(&track(&on, 1.0), -30.0);
    let mut steps = std::collections::HashMap::new();
    for i in -5..1010 {
        let t0 = f64::from(i) / 1000.0;
        for nb in [vec![], vec![t0 - 0.03, t0 + 0.03]] {
            let r = refine_reach(&x, t0, SR, &nb, W);
            let (t1, rise1) = refine_sr(&x, t0, SR, &nb, W);
            *steps.entry(format!("{:?}", r.step)).or_insert(0) += 1;
            assert!(r.t.is_finite(), "{t0}");
            if (0.0..1.0).contains(&t0) {
                assert!((0.0..1.0).contains(&r.t), "{t0}: {r:?}");
            }
            match r.step {
                ReachStep::Kept => assert_eq!((r.t, r.rise), (t1, rise1), "{t0}"),
                // no attack found where the window missed one: the coarse time stays
                ReachStep::Unresolved => assert_eq!((r.t, r.rise), (t0, rise1), "{t0}"),
                // a fix only moves a hit later, and not beyond the reach and its rule window
                _ => assert!(r.t > t1 && r.t < t0 + 0.035, "{t0}: {r:?} against {t1}"),
            }
        }
    }
    // the track exercises every step
    for k in ["Kept", "Reached", "Tail", "Unresolved"] {
        assert!(steps.get(k).is_some_and(|&n| n > 0), "{k}: {steps:?}");
    }
}

// ---------------------------------------------------------------- P4-12 stage 2: the back-track

/// A hit at `at` (samples): a 180 Hz sine with a linear attack of `ramp` samples (0: a sharp
/// start at full level, phase 0.7 rad) and a 60 ms decay, peak `amp`.
fn shot(x: &mut [f32], at: usize, ramp: usize, amp: f64) {
    for k in 0..(0.3 * f64::from(SR)) as usize {
        if at + k >= x.len() {
            break;
        }
        let t = k as f64 / f64::from(SR);
        let env = if ramp == 0 {
            1.0
        } else {
            ((k + 1) as f64 / ramp as f64).min(1.0)
        };
        let v = amp * env * (-t / 0.06).exp() * (2.0 * std::f64::consts::PI * 180.0 * t + 0.7).sin();
        x[at + k] += v as f32;
    }
}

/// A sine of `amp` and `f` Hz in `[from, to)`.
fn tone(x: &mut [f32], from: usize, to: usize, f: f64, amp: f64) {
    for (k, v) in x[from..to].iter_mut().enumerate() {
        *v += (amp * (2.0 * std::f64::consts::PI * f * k as f64 / f64::from(SR)).sin()) as f32;
    }
}

#[test]
fn the_back_track_walks_a_slow_attack_back_to_its_foot() {
    // a 3 ms linear attack: version 2 puts the hit near its 25 % point, about 0.75 ms late
    let on = 24_000;
    let mut x = vec![0.0f32; 48_000];
    shot(&mut x, on, 144, 0.8);
    let x = noisy(&x, -90.0);
    let two = refine_reach(&x, 0.497, SR, &[], W);
    assert!(sample(two.t) - on as i64 > 20, "version 2 sits in the ramp: {two:?}");
    let (foot, step) = first_motion(&x, sample(two.t), SR, 0.497, None, None);
    assert_eq!(step, BackStep::Moved);
    // -33 dB of the peak on a linear ramp is 2 % of it: 3 samples after the start
    assert!((0..=6).contains(&(foot - on as i64)), "{foot} against {on}");
    let three = refine_first_motion(&x, 0.497, SR, &[], W);
    assert_eq!(
        (sample(three.t), three.back, three.rise),
        (foot, BackStep::Moved, two.rise)
    );
    // the spans are in time: at 96 kHz the same hit lands as close in milliseconds
    let mut y = vec![0.0f32; 96_000];
    let mut v = vec![0.0f32; 48_000];
    shot(&mut v, on, 144, 0.8);
    for (k, s) in v.iter().enumerate() {
        y[2 * k] = *s;
        y[2 * k + 1] = *s;
    }
    let (f96, st96) = first_motion(&y, sample(two.t) * 2, 96_000, 0.497, None, None);
    assert_eq!(st96, BackStep::Moved);
    assert!((0..=12).contains(&(f96 - 2 * on as i64)), "{f96}");
}

#[test]
fn a_sharp_start_stays_also_when_band_limited() {
    // a sharp start at an integer sample: the foot is that sample
    let on = 24_000usize;
    let mut x = vec![0.0f32; 48_000];
    shot(&mut x, on, 0, 0.5);
    assert_eq!(
        first_motion(&x, on as i64, SR, 0.497, None, None),
        (on as i64, BackStep::Kept)
    );
    // half a sample later through a windowed sinc (the band-limited ripple before the start is
    // -21 dB one sample before it and above -33 dB for 3 samples): the foot stays within one
    // sample of the start, the 2-tap mean nulls the ripple
    let half = 32i64;
    let h: Vec<f64> = (-half..=half)
        .map(|k| {
            let u = k as f64 - 0.5;
            let sinc = (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u);
            let w = 0.5 + 0.5 * (std::f64::consts::PI * k as f64 / (half + 1) as f64).cos();
            sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    let y: Vec<f32> = (0..x.len() as i64)
        .map(|i| {
            let mut a = 0.0;
            for (j, hv) in h.iter().enumerate() {
                let k = i - (j as i64 - half);
                if (0..x.len() as i64).contains(&k) {
                    a += f64::from(x[k as usize]) * hv / sum;
                }
            }
            a as f32
        })
        .collect();
    assert!(y[on - 1].abs() > 0.5 * 0.05, "the ripple is there: {}", y[on - 1]);
    let (foot, _) = first_motion(&y, on as i64 + 1, SR, 0.497, None, None);
    assert!((on as i64 - 1..=on as i64 + 1).contains(&foot), "{foot}");
}

#[test]
fn the_foot_rule_stops_on_the_last_floor_level_sample() {
    // #101: a uniform floor of amplitude A and a hit with a sharp start or a raised-cosine start. The
    // foot is the sample before the first sample that leaves the floor (|x| > A), at each rate.
    const A: f64 = 0.0017;
    for (sr, ramp) in [(44_100u32, 0usize), (48_000, 0), (48_000, 24), (96_000, 48)] {
        let on = (0.3 * f64::from(sr)) as usize;
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut x: Vec<f32> = (0..sr as usize / 2)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (A * ((seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0)) as f32
            })
            .collect();
        for k in 0..(0.1 * f64::from(sr)) as usize {
            let t = k as f64 / f64::from(sr);
            let env = if k >= ramp {
                1.0
            } else {
                0.5 - 0.5 * (std::f64::consts::PI * k as f64 / ramp as f64).cos()
            };
            let v = 0.8 * env * (-t / 0.06).exp() * (2.0 * std::f64::consts::PI * 180.0 * t + 0.7).sin();
            x[on + k] += v as f32;
        }
        let truth = x
            .iter()
            .position(|v| f64::from(v.abs()) > A)
            .expect("the hit leaves the floor") as i64
            - 1;
        let t0 = on as f64 / f64::from(sr) - 0.006;
        let r = refine_rule_peak(&x, t0, sr, &[], W, RefineRule::Foot, FM_PEAK_DB);
        assert_eq!(
            (r.t * f64::from(sr)).round() as i64,
            truth,
            "rate {sr}, ramp {ramp}: {r:?}"
        );
        assert_eq!(r.back, BackStep::Moved, "rate {sr}, ramp {ramp}");
    }
}

/// The sample-bound walk with the peak margin `peak_db`, and the foot taken strict ([`foot_strict`], capped by `tune`)
/// when `tune` is `Some`.
fn first_motion_mid_rule(
    x: &[f32],
    s: i64,
    sr: u32,
    prev_mid: Option<i64>,
    next_mid: Option<i64>,
    peak_db: f64,
    tune: Option<FootTune>,
) -> (i64, BackStep) {
    first_motion_traced(
        x,
        s,
        sr,
        prev_mid,
        next_mid,
        BackTune {
            peak_db,
            tune,
            edge: None,
            fallback: None,
        },
    )
    .0
}

#[test]
fn the_strict_foot_moves_at_most_the_guard_before_the_version_3_foot() {
    // #101 guard: a shoulder of `len` samples at 0.0112 (between the floor and the threshold) just
    // before the attack. The strict foot takes the shoulder's start: 17 samples before the version 3
    // foot for a 16-sample shoulder (more than FM_STRICT_MAX_S at 48 kHz, so the version 3 foot stays),
    // and 5 samples for a 4-sample shoulder (within the guard, so the strict foot is kept).
    let n = 24_000usize;
    let s = 12_000i64;
    let d = s - 64;
    let rise = |len: i64| {
        let mut x = vec![0.0f32; n];
        for v in &mut x[(d - len) as usize..d as usize] {
            *v = 0.0112;
        }
        for v in &mut x[d as usize..(s + 300) as usize] {
            *v = 1.0;
        }
        x
    };
    let x = rise(16);
    assert_eq!(
        first_motion_mid_rule(&x, s, SR, None, None, FM_PEAK_DB, None),
        (d, BackStep::Moved)
    );
    assert_eq!(foot_strict(&x, d, s - 480, 0.0), d - 17);
    assert!(samples(FM_STRICT_MAX_S, f64::from(SR)) < 17);
    assert_eq!(
        first_motion_mid_rule(&x, s, SR, None, None, FM_PEAK_DB, Some(FootTune::V4)),
        (d, BackStep::Moved),
        "the guard keeps the version 3 foot"
    );
    let x = rise(4);
    assert_eq!(
        first_motion_mid_rule(&x, s, SR, None, None, FM_PEAK_DB, Some(FootTune::V4)),
        (d - 5, BackStep::Moved),
        "a strict move within the guard is kept"
    );
}

#[test]
fn the_version_5_cap_keeps_or_clamps_a_move_beyond_three_samples() {
    // #127: the same 16-sample shoulder as the version 4 guard test. The strict foot is 17 samples before
    // the version 3 foot, beyond the 3-sample cap: the version 5 foot moves to the cap (clamp), the keep
    // variant keeps the version 3 foot.
    let n = 24_000usize;
    let s = 12_000i64;
    let d = s - 64;
    let mut x = vec![0.0f32; n];
    for v in &mut x[(d - 16) as usize..d as usize] {
        *v = 0.0112;
    }
    for v in &mut x[d as usize..(s + 300) as usize] {
        *v = 1.0;
    }
    let keep = FootTune {
        overrun: Overrun::Keep,
        ..FootTune::V5
    };
    assert_eq!(
        first_motion_mid_rule(&x, s, SR, None, None, FM_PEAK_DB, Some(FootTune::V5)),
        (d - 3, BackStep::Moved),
        "clamp: three samples before the version 3 foot"
    );
    assert_eq!(
        first_motion_mid_rule(&x, s, SR, None, None, FM_PEAK_DB, Some(keep)),
        (d, BackStep::Moved),
        "keep: the version 3 foot"
    );
    assert_eq!(FootTune::V5.cap, FootCap::Samples(3));
    assert_eq!(FootTune::V4.cap, FootCap::Seconds(FM_STRICT_MAX_S));
}

#[test]
fn a_noise_floor_raises_the_threshold() {
    // a 3 ms attack under a floor 30 dB below the peak (above the 33 dB threshold): the floor
    // term stops the walk in the attack instead of letting it run through the noise
    let on = 24_000usize;
    let mut x = vec![0.0f32; 48_000];
    shot(&mut x, on, 144, 1.0);
    let x = noisy(&x, -30.0);
    let s = on as i64 + 60;
    let (foot, step) = first_motion(&x, s, SR, 0.497, None, None);
    assert_eq!(step, BackStep::Moved, "{foot}");
    // the floor's median block maximum is about -31 dB: 6 dB over it is about 6 % of the peak
    assert!((0..=24).contains(&(foot - on as i64)), "{foot} against {on}");
    assert!(foot < s - 30, "it moved: {foot}");
    assert!(floor_before(&x, s, s - 2400, f64::from(SR)) > 0.02);
    assert_eq!(floor_before(&x, s, s - 90, f64::from(SR)), 0.0, "no full block");
    // the median of the block maxima, the blocks counted back from 12 ms before the hit: one loud
    // block (a bleed burst) does not move it; with an even count the two middle ones average
    let mut b = vec![0.0f32; 48 * 18];
    for (k, lv) in [0.1f32, 0.9, 0.3, 0.2, 0.5].iter().enumerate() {
        b[48 * k + 7] = *lv;
    }
    let end = 48 * 5 + 576;
    assert!((floor_before(&b, i64::from(end), 0, f64::from(SR)) - 0.3).abs() < 1e-6);
    assert!(
        (floor_before(&b, i64::from(end), 48, f64::from(SR)) - 0.4).abs() < 1e-6,
        "0.9, 0.3, 0.2, 0.5"
    );
}

#[test]
fn a_walk_that_reaches_its_bound_keeps_the_time() {
    // a bleed tone 15 dB under the hit for the 12 ms before it, the floor before that silent: the
    // run never ends within 10 ms, so the version 2 time stays (a busy context)
    let on = 24_000usize;
    let mut x = vec![0.0f32; 48_000];
    tone(&mut x, on - 576, on, 900.0, 0.18);
    shot(&mut x, on, 0, 1.0);
    assert_eq!(
        first_motion(&x, on as i64, SR, 0.497, None, None),
        (on as i64, BackStep::Busy)
    );
    // the midpoint to the previous coarse hit bounds the walk as well: a tone of 3 ms before the
    // hit ends inside 10 ms, but a previous hit 4 ms before cuts the walk at 2 ms
    let mut y = vec![0.0f32; 48_000];
    tone(&mut y, on - 144, on, 900.0, 0.18);
    shot(&mut y, on, 0, 1.0);
    let (foot, step) = first_motion(&y, on as i64, SR, 0.5, None, None);
    assert_eq!(step, BackStep::Moved);
    assert!((on as i64 - 150..on as i64 - 130).contains(&foot), "{foot}");
    assert_eq!(
        first_motion(&y, on as i64, SR, 0.5, Some(0.496), None),
        (on as i64, BackStep::Busy)
    );
    // the next coarse hit clips the peak window: a peak right after that midpoint is not this hit's
    let mut z = vec![0.0f32; 48_000];
    shot(&mut z, on, 144, 0.01);
    shot(&mut z, on + 100, 0, 1.0);
    let (fz, sz) = first_motion(&z, on as i64 + 72, SR, 0.5, None, Some(0.5 + 2.0 * 80.0 / 48_000.0));
    assert_eq!(sz, BackStep::Moved);
    assert!((on as i64..on as i64 + 8).contains(&fz), "{fz}");
}

#[test]
fn the_walk_span_is_in_time_at_every_rate() {
    // 96 kHz: a tone 3 dB under the hit joined to it for 7 ms (672 samples, more than a span
    // counted in 48 kHz samples) is crossed; for 12 ms (1152 samples) the walk reaches its 10 ms
    // bound (960 samples) and the time stays
    let sr = 96_000u32;
    let on = 48_000usize;
    for (len, want) in [(672usize, BackStep::Moved), (1152, BackStep::Busy)] {
        let mut x = vec![0.0f32; 96_000];
        for (k, v) in x[on - len..on].iter_mut().enumerate() {
            *v = (0.7 * (2.0 * std::f64::consts::PI * 900.0 * k as f64 / f64::from(sr)).sin()) as f32;
        }
        for k in 0..(0.3 * f64::from(sr)) as usize {
            let t = k as f64 / f64::from(sr);
            x[on + k] += ((-t / 0.06).exp() * (2.0 * std::f64::consts::PI * 180.0 * t + 0.7).sin()) as f32;
        }
        let (foot, step) = first_motion(&x, on as i64, sr, 0.497, None, None);
        assert_eq!(step, want, "{len}");
        if want == BackStep::Moved {
            assert!(
                (on as i64 - len as i64..on as i64 - len as i64 + 8).contains(&foot),
                "{foot}"
            );
        } else {
            assert_eq!(foot, on as i64);
        }
    }
}

#[test]
fn the_floor_window_ends_at_the_midpoint_to_the_previous_hit() {
    // a loud earlier event (a 25 ms burst, 20 dB under the hit) that ends 25 ms before the hit; the
    // previous coarse hit 25 ms before it puts the midpoint after the burst: the floor before the hit
    // is silent and the walk reaches the foot of a 3 ms attack; without that bound the burst is
    // half the floor window and the threshold stops the walk high in the attack
    let on = 24_000usize;
    let mut x = vec![0.0f32; 48_000];
    tone(&mut x, on - 2400, on - 1200, 900.0, 0.1);
    shot(&mut x, on, 144, 1.0);
    let t0 = on as f64 / f64::from(SR);
    let (foot, step) = first_motion(&x, on as i64 + 60, SR, t0, Some(t0 - 0.025), None);
    assert_eq!(step, BackStep::Moved);
    assert!((0..=6).contains(&(foot - on as i64)), "{foot}");
    let (high, _) = first_motion(&x, on as i64 + 60, SR, t0, None, None);
    assert!(high - on as i64 > 15, "the burst raises the floor: {high}");
}

#[test]
fn a_long_walk_crosses_only_the_hits_own_body() {
    // 7 ms of a tone joined to the hit: 20 dB under it is a separate earlier event (the time
    // stays); 3 dB under it is the hit's own body, version 2 sat late on it (the walk is taken)
    let on = 24_000usize;
    for (amp, want) in [(0.1, BackStep::Separate), (0.7, BackStep::Moved)] {
        let mut x = vec![0.0f32; 48_000];
        tone(&mut x, on - 336, on, 900.0, amp);
        shot(&mut x, on, 0, 1.0);
        let (foot, step) = first_motion(&x, on as i64, SR, 0.497, None, None);
        assert_eq!(step, want, "{amp}");
        if want == BackStep::Moved {
            assert!((on as i64 - 340..on as i64 - 330).contains(&foot), "{foot}");
        } else {
            assert_eq!(foot, on as i64);
        }
    }
}

#[test]
fn the_back_track_keeps_silence_and_the_edges() {
    let x = vec![0.0f32; 4800];
    assert_eq!(first_motion(&x, 2400, SR, 0.05, None, None), (2400, BackStep::Kept));
    let mut y = vec![0.0f32; 4800];
    shot(&mut y, 0, 0, 0.5);
    assert_eq!(first_motion(&y, 0, SR, 0.0, None, None), (0, BackStep::Kept));
    assert_eq!(first_motion(&y, 4800, SR, 0.1, None, None), (4800, BackStep::Kept));
    assert_eq!(first_motion(&y, 9000, SR, 0.2, None, None), (9000, BackStep::Kept));
    // a hit 2 samples into the file: the walk ends at the file's start
    let mut z = vec![0.0f32; 4800];
    shot(&mut z, 2, 48, 0.5);
    let (f, st) = first_motion(&z, 30, SR, 0.0, None, None);
    assert!((0..=30).contains(&f) && st != BackStep::Separate, "{f} {st:?}");
}

#[test]
fn the_first_motion_rule_stays_in_the_signal_everywhere() {
    // every coarse time on a 1 ms grid over a busy track: no panic, never later than version 2,
    // never more than the span earlier, rise and reach step as version 2, and every step taken
    let mut on = vec![];
    let mut t: f64 = 0.004;
    while t < 0.9 {
        on.push((t, -3.0 - 20.0 * ((t * 37.0).sin().abs())));
        t += 0.03 + 0.04 * ((t * 11.0).cos().abs());
    }
    // and a 12 ms bleed tone before every third hit
    let mut x = noisy(&track(&on, 1.0), -45.0);
    for &(t, _) in on.iter().step_by(3) {
        let at = sample(t) as usize;
        if at > 576 {
            tone(&mut x, at - 576, at, 900.0, 0.4);
        }
    }
    let mut steps = std::collections::HashMap::new();
    for i in -5..1010 {
        let t0 = f64::from(i) / 1000.0;
        for nb in [vec![], vec![t0 - 0.03, t0 + 0.03]] {
            let two = refine_reach(&x, t0, SR, &nb, W);
            let r = refine_first_motion(&x, t0, SR, &nb, W);
            *steps.entry(format!("{:?}", r.back)).or_insert(0) += 1;
            assert!(r.t.is_finite(), "{t0}");
            assert_eq!((r.rise, r.step), (two.rise, two.step), "{t0}");
            assert!(
                r.t <= two.t && r.t >= two.t - FM_SPAN_S - 1e-9,
                "{t0}: {r:?} against {two:?}"
            );
            if r.back != BackStep::Moved {
                assert_eq!(r.t, two.t, "{t0}");
            }
        }
    }
    // (a busy context and a separate event have their own tests above)
    for k in ["Moved", "Kept"] {
        assert!(steps.get(k).is_some_and(|&n| n > 0), "{k}: {steps:?}");
    }
}

#[test]
fn recompute_velocities_keeps_times_and_rise() {
    let x = track(&[(0.5, -6.0), (1.0, -40.0)], 1.5);
    let mut hits = vec![
        Hit {
            t: 0.5,
            v: 1,
            rise: Some(12.5),
        },
        Hit {
            t: 1.0,
            v: 1,
            rise: None,
        },
    ];
    recompute_velocities(&x, SR, &mut hits, &VelocityMap::default());
    assert_eq!(hits[0].t, 0.5);
    assert_eq!(hits[0].rise, Some(12.5));
    assert_eq!(hits[1].rise, None);
    assert_eq!(hits[0].v, velocity_map(&x, SR, &[0.5], &VelocityMap::default())[0]);
    assert!(hits[0].v > 100 && hits[1].v <= 25, "{hits:?}");
}

#[test]
fn the_back_track_with_sample_bounds_equals_the_one_with_hit_times() {
    // P4-13 stage B: `first_motion_mid` takes the midpoints as samples; `first_motion` computes them from the times
    let on = 24_000;
    let mut x = vec![0.0f32; 48_000];
    shot(&mut x, on, 144, 0.8);
    let x = noisy(&x, -90.0);
    let s = on as i64 + 40;
    for (prev, next) in [
        (None, None),
        (Some(0.49), None),
        (Some(0.4995), Some(0.5004)),
        (None, Some(0.5001)),
    ] {
        let pm = prev.map(|p: f64| ((p + 0.5) / 2.0 * f64::from(SR)) as i64);
        let nm = next.map(|n: f64| ((0.5 + n) / 2.0 * f64::from(SR)) as i64);
        assert_eq!(
            first_motion(&x, s, SR, 0.5, prev, next),
            first_motion_mid(&x, s, SR, pm, nm)
        );
    }
    // a bound at the dip keeps the walk out of an earlier stroke
    let (foot, _) = first_motion_mid(&x, s, SR, Some(on as i64 + 20), None);
    assert!(foot >= on as i64 + 20, "{foot}");
}

/// P4-31: a hit with a lead-in 31 dB under its peak for the 3 ms before it: the walk at 33 dB under the peak (shipped)
/// crosses the lead-in, the walk at 29 dB stops at the hit.
fn lead_in_hit() -> (Vec<f32>, usize) {
    let on = 24_000usize;
    let mut x = vec![0.0f32; 48_000];
    tone(&mut x, on - 144, on, 900.0, 0.028);
    shot(&mut x, on, 0, 1.0);
    (x, on)
}

#[test]
fn a_lower_peak_margin_stops_the_walk_later() {
    let (x, on) = lead_in_hit();
    let s = on as i64;
    let (foot, step) = first_motion(&x, s, SR, 0.5, None, None);
    assert_eq!(step, BackStep::Moved);
    assert!(foot < on as i64 - 100, "the shipped walk crosses the lead-in: {foot}");
    assert_eq!(first_motion_peak(&x, s, SR, 0.5, None, None, FM_PEAK_DB), (foot, step));
    // the track entry points pass the margin on; the default margin is the shipped rule
    let w = RefineWindow::DEFAULT;
    for rule in [RefineRule::Reference, RefineRule::Reach, RefineRule::FirstMotion] {
        assert_eq!(
            refine_rule_peak(&x, 0.5, SR, &[], w, rule, FM_PEAK_DB),
            refine_rule(&x, 0.5, SR, &[], w, rule),
            "{rule:?}"
        );
    }
    let shipped = refine_first_motion(&x, 0.5, SR, &[], w);
    let kick = refine_first_motion_peak(&x, 0.5, SR, &[], w, FM_PEAK_DB);
    assert_eq!(kick, shipped);
    assert_eq!(
        (kick.rise, kick.step),
        (shipped.rise, shipped.step),
        "only the back-track differs"
    );
    let coarse = [0.5, 0.9];
    let a = refine_track_rule(&x, SR, &coarse, w, RefineRule::FirstMotion);
    assert_eq!(
        refine_track_rule_peak(&x, SR, &coarse, w, RefineRule::FirstMotion, FM_PEAK_DB),
        a
    );
    let b = refine_track_rule_peak(&x, SR, &coarse, w, RefineRule::FirstMotion, FM_PEAK_DB);
    assert_eq!(b[0].t, kick.t);
    assert_eq!(b.len(), a.len());
}

// ---------------------------------------------------------------- #239: a hit sits off its first sample

/// A uniform noise floor of amplitude `a`, `n` samples long.
fn floor_of(n: usize, a: f64) -> Vec<f32> {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    (0..n)
        .map(|_| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (a * ((seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0)) as f32
        })
        .collect()
}

/// Adds a decaying sine of `hz` and peak `amp` from sample `from` with a raised-cosine start of `ramp` samples.
fn swing(x: &mut [f32], from: usize, ramp: usize, amp: f64, hz: f64) {
    for k in 0..(0.1 * f64::from(SR)) as usize {
        let t = k as f64 / f64::from(SR);
        let env = if k >= ramp {
            1.0
        } else {
            0.5 - 0.5 * (std::f64::consts::PI * k as f64 / ramp as f64).cos()
        };
        x[from + k] += (amp * env * (-t / 0.06).exp() * (2.0 * std::f64::consts::PI * hz * t + 0.7).sin()) as f32;
    }
}

/// The refined sample of the hit at `on` (the coarse time is 6 ms before it) under the current rule.
fn refined_sample(x: &[f32], on: usize) -> i64 {
    let t0 = on as f64 / f64::from(SR) - 0.006;
    let r = refine_rule_peak(x, t0, SR, &[], W, RefineRule::CURRENT, FM_PEAK_DB);
    (r.t * f64::from(SR)).round() as i64
}

#[test]
fn a_small_first_bump_before_the_main_swing_is_not_the_hits_start() {
    // a bump at 6 times the floor, then the main swing 1 ms later: version 6 puts the hit at the swing's steep edge
    // (#293, #294); versions 3 to 5 with the #239 lead-in put it at the bump
    const A: f64 = 0.0017;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    swing(&mut x, on, 24, 0.01, 1000.0);
    swing(&mut x, on + 48, 0, 0.8, 180.0);
    let dep = x
        .iter()
        .position(|v| f64::from(v.abs()) > 2.0 * A)
        .expect("the hit leaves the floor") as i64;
    assert!(
        dep >= on as i64 && dep < on as i64 + 48,
        "the bump leaves the floor: {dep}"
    );
    let off = refined_sample(&x, on) - (on as i64 + 48);
    assert!((-1..=1).contains(&off), "{off} samples from the swing's hard start");
}

#[test]
fn a_rise_longer_than_the_lead_in_bound_is_not_joined() {
    // the same bump 3 ms before the swing (twice the 1.5 ms bound): a separate earlier event, the hit stays at the swing
    const A: f64 = 0.0017;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    swing(&mut x, on, 24, 0.01, 1000.0);
    swing(&mut x, on + 144, 0, 0.8, 180.0);
    let off = refined_sample(&x, on) - on as i64;
    assert!(off > 100, "{off} samples after the bump");
}

#[test]
fn the_trace_shows_the_walk_and_its_lead_in() {
    const A: f64 = 0.0017;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    swing(&mut x, on, 24, 0.01, 1000.0);
    swing(&mut x, on + 48, 0, 0.8, 180.0);
    let tr = first_motion_trace(&x, on as i64 + 60, SR, None, None).expect("a walk");
    assert_eq!(tr.lead, tr.foot, "the lead-in is off: {tr:?}");
    assert!(tr.floor > 0.0 && tr.thr > tr.floor * 2.0, "{tr:?}");
    assert_eq!(
        first_motion_mid(&x, on as i64 + 60, SR, None, None).0,
        tr.lead,
        "the trace is the walk"
    );
    assert_eq!(first_motion_trace(&vec![0.0; 100], 50, SR, None, None), None);
}

#[test]
fn a_hit_is_not_found_before_the_first_sample_over_the_floor() {
    // a floor that is quiet in the last 3 ms before the hit (a gate closing, a fade), louder before it:
    // the hit starts at the first sample over the quiet floor, not 0.25 ms or more before it
    const A: f64 = 0.0017;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    x[on - 144..on].copy_from_slice(&floor_of(144, A / 4.0));
    swing(&mut x, on, 24, 0.8, 180.0);
    let dep = (on - 144 + x[on - 144..].iter().position(|v| f64::from(v.abs()) > A / 4.0).unwrap()) as i64;
    let off = refined_sample(&x, on) - dep;
    // version 6: the steep edge of the 0.5 ms raised-cosine rise lies a few samples after the first sample over the floor
    assert!(
        (-12..=8).contains(&off),
        "{off} samples from the first sample over the quiet floor"
    );
}

#[test]
fn the_lead_in_is_off_for_the_product() {
    // #293, #294: the lead-in joined the bleed before snare hits; no product path turns it on. It is a
    // process-wide flag, so this test does not touch it: the default is off, and a bump 1 ms before the swing is not
    // joined (the first bump test above places the hit at the swing)
    assert!(!LEAD_IN.load(Ordering::Relaxed));
}

#[test]
fn a_hard_attack_over_a_noise_floor_is_never_placed_before_its_onset() {
    // #271: a swing that starts at full level (no ramp), over a noise floor, at whole and at half-sample positions.
    // A half-sample delay of a band-limited hard start has a sinc pre-ringing: a ripple at nearly the Nyquist
    // frequency that grows toward the onset. The lead-in must not join it (it did, 14.5 samples early).
    // The walk alone reads the two-tap level one sample early (a noise floor gives -1 too): that stays.
    let on = 24_000;
    for floor in [0.0f64, 4e-5, 1e-3] {
        for half in [false, true] {
            let mut x = floor_of(48_000, floor.max(1e-9));
            let mut hit = vec![0.0f32; 48_000];
            swing(&mut hit, on, 0, 0.5, 180.0);
            if half {
                // the hit delayed by half a sample: a Hann-windowed sinc of 32 samples each side
                let h: Vec<f64> = (-32..=32)
                    .map(|j| {
                        let u = f64::from(j) - 0.5;
                        let w = 0.5 + 0.5 * (std::f64::consts::PI * f64::from(j) / 33.0).cos();
                        w * (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u)
                    })
                    .collect();
                let src = hit.clone();
                for (n, y) in hit.iter_mut().enumerate().take(on + 100).skip(on - 40) {
                    *y = h
                        .iter()
                        .enumerate()
                        .map(|(k, c)| c * f64::from(src[(n + 32 - k).min(src.len() - 1)]))
                        .sum::<f64>() as f32;
                }
            }
            for (a, b) in x.iter_mut().zip(&hit) {
                *a += *b;
            }
            let off = refined_sample(&x, on) - on as i64;
            // the walk alone (floor 0, no lead-in) reads the sinc ripple 3 samples early; the lead-in adds none
            let limit = if half { -3 } else { -1 };
            assert!(
                off >= limit,
                "floor {floor} half {half}: placed {} samples before the onset",
                -off
            );
        }
    }
}

// ---------------------------------------------------------------- #293, #294: the steep edge (version 6)

/// A slow drift of `amp` over `len` samples from `from` (a straight ramp): the head moving before the stroke.
fn drift(x: &mut [f32], from: usize, len: usize, amp: f64) {
    for k in 0..len {
        x[from + k] += (amp * k as f64 / len as f64) as f32;
    }
}

#[test]
fn a_slow_drift_before_a_snare_attack_is_not_the_hit() {
    // the owner's #294 shape: a drift to 10 % of the peak over 1 ms, then the hard swing; the hit sits at the swing
    const A: f64 = 0.0017;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    drift(&mut x, on, 48, -0.06);
    swing(&mut x, on + 48, 0, 0.6, 180.0);
    let off = refined_sample(&x, on) - (on as i64 + 48);
    assert!((-2..=1).contains(&off), "{off} samples from the swing's hard start");
}

#[test]
fn bleed_before_a_hit_is_not_the_hit() {
    // a 900 Hz bleed burst at 3 % for 2 ms, then the attack: the walk reaches into the bleed, the edge is the attack
    let on = 24_000;
    let mut x = floor_of(48_000, 0.0005);
    tone(&mut x, on - 96, on, 900.0, 0.03);
    swing(&mut x, on, 0, 0.8, 180.0);
    let off = refined_sample(&x, on) - on as i64;
    assert!((-2..=1).contains(&off), "{off} samples from the attack");
}

#[test]
fn a_slow_attack_without_a_steep_edge_keeps_the_walks_foot() {
    // a 2 ms raised-cosine rise (no edge before the level passes EDGE_TOP_DB): versions 6 and 7 keep the version 3
    // foot; version 8 (#338) takes its strict foot, at most 3 samples before it (the last floor-level sample, as on a
    // sharp start the 2-tap walk foot sits one sample into the attack)
    const A: f64 = 0.0017;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    swing(&mut x, on, 96, 0.5, 120.0);
    let t0 = on as f64 / f64::from(SR) - 0.006;
    let at = |rule| (refine_rule_peak(&x, t0, SR, &[], W, rule, FM_PEAK_DB).t * f64::from(SR)).round() as i64;
    let v3 = at(RefineRule::FirstMotion);
    assert_eq!(at(RefineRule::Edge), v3, "version 6 keeps the version 3 foot");
    assert_eq!(at(RefineRule::Visible), v3, "version 7 keeps the version 3 foot");
    let v8 = at(RefineRule::Line);
    assert!(
        (v3 - 3..v3).contains(&v8),
        "version 8: the strict foot, up to 3 samples before {v3}: {v8}"
    );
}

#[test]
fn a_hard_attack_keeps_its_first_sample_under_version_6() {
    let on = 24_000;
    for floor in [1e-9f64, 1e-4, 1e-3] {
        let mut x = floor_of(48_000, floor);
        swing(&mut x, on, 0, 0.5, 180.0);
        let off = refined_sample(&x, on) - on as i64;
        assert!((-1..=0).contains(&off), "floor {floor}: {off} samples from the onset");
    }
}

#[test]
fn edge_foot_finds_the_first_steep_rise_and_nothing_else() {
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    // a drift to 0.1 over 200 samples, then a step to 1.0 over 3 samples at 1200
    drift(&mut x, 1_000, 200, 0.1);
    for (k, v) in [0.4f32, 0.8, 1.0].iter().enumerate() {
        x[1_200 + k] = *v;
    }
    for v in &mut x[1_203..1_400] {
        *v = 1.0;
    }
    let foot = edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Noise);
    assert!((1_198..=1_200).contains(&foot), "the edge's foot: {foot}");
    // no edge: a straight rise to the peak
    let mut y = vec![0.0f32; 2_000];
    drift(&mut y, 1_000, 300, 1.0);
    assert_eq!(edge_foot(&y, 1_000, 1_400, srf, EdgeTail::Noise), 1_000);
    // nothing after the foot: silence
    assert_eq!(edge_foot(&vec![0.0f32; 100], 10, 90, srf, EdgeTail::Noise), 10);
    assert_eq!(edge_foot(&x, 1_399, 1_400, srf, EdgeTail::Noise), 1_399);
}

#[test]
fn a_ripple_inside_a_soft_hit_is_not_its_edge() {
    // #293 follow-up (the owner's panels 6 and 12): a soft hit that starts as a 2 kHz wobble at 4 % for 2.5 ms, then a
    // swing at 10 %: the wobble is the hit's body (its level is 8 dB under the swing), so the hit stays at the wobble's
    // start; a sharp ripple of the wobble is no edge
    const A: f64 = 0.0005;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    tone(&mut x, on, on + 120, 2000.0, 0.04);
    swing(&mut x, on + 120, 0, 0.1, 180.0);
    let off = refined_sample(&x, on) - on as i64;
    assert!((-2..=3).contains(&off), "{off} samples from the wobble's start");
}

#[test]
fn the_edge_foot_sits_on_the_first_sample_off_the_line() {
    // a kick-like start: 2 samples at a quarter of the rise, then the half-rise steps; the foot is the last sample on
    // the line before the first quarter step (the owner's kick call: 1 to 2 samples before the half-step foot)
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    // need = 1.0 * 10^(-18/20) = 0.126 over w = 5 samples: step (half) = 0.0126 per sample, a quarter = 0.0063
    let ramp = [0.007f32, 0.015, 0.05, 0.12, 0.3, 0.6, 0.9, 1.0];
    for (k, v) in ramp.iter().enumerate() {
        x[1_200 + k] = *v;
    }
    for v in &mut x[1_208..1_400] {
        *v = 1.0;
    }
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Noise),
        1_199,
        "the last sample on the line"
    );
}

#[test]
fn a_steep_attack_whose_walk_foot_lies_inside_the_rise_sits_on_the_last_line_sample() {
    // the owner's kick (#293): the line, then 0.05, 0.25, 0.6, 0.8 of the peak in four samples. The walk's first
    // sample over its threshold is the second rising sample; the edge search starts a window before it and puts the
    // hit on the last sample of the line
    const A: f64 = 0.0002;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    for (k, v) in [0.0125f32, 0.0625, 0.15, 0.2].iter().enumerate() {
        x[on + k] = *v;
    }
    swing(&mut x, on + 4, 0, 0.25, 150.0);
    let off = refined_sample(&x, on) - on as i64;
    assert!((-1..=0).contains(&off), "{off} samples from the first rising sample");
}

#[test]
fn version_7_puts_a_kick_on_the_last_visible_line_sample() {
    // #321: a kick on a digitally silent line whose first two steps stay under 2 % of the peak (0.002 and 0.005), then
    // the visible rise. Version 6 judged the steps against the line noise (none here) and walked onto them, 2 samples
    // before the last sample that looks like the line; version 7 judges them against the hit's peak
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    for (k, v) in [0.002f32, 0.005, 0.05, 0.25, 0.6, 0.8, 1.0].iter().enumerate() {
        x[1_199 + k] = *v;
    }
    for v in &mut x[1_206..1_400] {
        *v = 1.0;
    }
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Noise),
        1_198,
        "version 6: on the invisible first step"
    );
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Visible),
        1_200,
        "version 7: the last sample that looks like the line"
    );
}

#[test]
fn version_7_takes_a_short_drift_and_leaves_a_long_offset_to_version_6() {
    // #321: a snare-like drift of 5 samples off a flat line before the steep rise is taken whole (the hit sits on the
    // line before it); a tom line that stands at an offset on the stroke's side for longer than VIS_TAIL_MAX_S never
    // reaches the line in the walk, and version 6's walk decides (the Sessions A and B toms: a walk to the offset's
    // zero crossing put them up to 1 ms early)
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    for (k, v) in [0.03f32, 0.04, 0.045, 0.05, 0.055, 0.3, 0.6, 1.0].iter().enumerate() {
        x[1_195 + k] = *v;
    }
    for v in &mut x[1_203..1_400] {
        *v = 1.0;
    }
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Visible),
        1_194,
        "the line sample before the drift"
    );
    let mut y = vec![0.0f32; 2_000];
    for v in &mut y[800..1_200] {
        *v = 0.05;
    }
    for (k, v) in [0.3f32, 0.6, 1.0].iter().enumerate() {
        y[1_200 + k] = *v;
    }
    for v in &mut y[1_203..1_400] {
        *v = 1.0;
    }
    let v6 = edge_foot(&y, 1_195, 1_400, srf, EdgeTail::Noise);
    assert_eq!(
        edge_foot(&y, 1_195, 1_400, srf, EdgeTail::Visible),
        v6,
        "a long offset: version 6's walk"
    );
    assert_eq!(v6, 1_199);
}

#[test]
fn version_8_measures_visibility_from_the_line_not_from_zero() {
    // #338: a kick line at 1.95 % of the peak that rises by 0.08 % per sample over the last five samples before the
    // attack (the slow wave after the previous stroke), then the visible rise. Version 7 reads "off the line" from zero,
    // so the line samples over 2 % pass as the hit's drift and the walk goes down the line, 4 samples before the first
    // motion; version 8 reads the distance from the line's level and puts the hit on the last line sample
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    for v in &mut x[800..1_196] {
        *v = 0.0195;
    }
    for (k, v) in [0.0195f32, 0.0203, 0.0211, 0.0219, 0.0227].iter().enumerate() {
        x[1_196 + k] = *v;
    }
    for (k, v) in [0.05f32, 0.25, 0.6, 0.8, 1.0].iter().enumerate() {
        x[1_201 + k] = *v;
    }
    for v in &mut x[1_206..1_400] {
        *v = 1.0;
    }
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Visible),
        1_196,
        "version 7: down the line to the first sample under 2 %"
    );
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Line),
        1_200,
        "version 8: the last sample on the line"
    );
}

#[test]
fn version_8_puts_a_stroke_without_a_steep_edge_on_the_last_line_sample() {
    // #338: a snare stroke whose attack rises steadily (under 18 dB per 0.1 ms, so no edge counts) after a first step
    // of 3 % of the peak. The walk's 2-tap mean halves that first step and reads it as the line, so version 7 sits one
    // sample into the attack; version 8 takes the strict foot, the last floor-level sample before the attack leaves
    // the floor
    const A: f64 = 0.0005;
    let on = 24_000;
    let mut x = floor_of(48_000, A);
    for k in 0..50 {
        x[on + k] = 0.03 + 0.0194 * k as f32;
    }
    for v in &mut x[on + 50..on + 400] {
        *v = 1.0;
    }
    let t0 = on as f64 / f64::from(SR) - 0.006;
    let at =
        |rule| (refine_rule_peak(&x, t0, SR, &[], W, rule, FM_PEAK_DB).t * f64::from(SR)).round() as i64 - on as i64;
    assert_eq!(at(RefineRule::Visible), 1, "version 7: one sample into the attack");
    assert_eq!(at(RefineRule::Line), -1, "version 8: the last sample on the line");
}

// ---------------------------------------------------------------- #351: placement version 9

#[test]
fn version_9_walks_back_over_a_swing_of_the_other_sign() {
    // (a) #351: a snare-like stroke: the line, then a dip of 7 % and a rise of 15 % over 10 samples, a zero
    // crossing of two samples, then the steep negative edge. Version 8 follows the edge's sign only and stops at
    // the crossing, after the swing; version 9 walks over the swing of either sign and sits on the last line
    // sample before the dip
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    for (k, v) in [-0.03f32, -0.05, -0.06, -0.07, -0.04, 0.0, 0.05, 0.1, 0.15]
        .iter()
        .enumerate()
    {
        x[1_200 + k] = *v;
    }
    // the zero crossing between the swing and the edge: two samples on the line
    x[1_209] = 0.0;
    x[1_210] = 0.0;
    for (k, v) in [-0.3f32, -0.6, -1.0].iter().enumerate() {
        x[1_211 + k] = *v;
    }
    for v in &mut x[1_214..1_400] {
        *v = -1.0;
    }
    let v8 = edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Line);
    assert!(v8 > 1_203, "version 8: after the swing: {v8}");
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Departure),
        1_199,
        "version 9: the last line sample before the dip"
    );
}

#[test]
fn version_9_walks_back_over_a_positive_half_cycle_before_a_kick_edge() {
    // (b) #351: a kick-like stroke: the line, then a positive half cycle of 20 % of the peak over 8 samples,
    // then the steep negative edge. The bump's rise is the first edge the search counts, so version 8 already
    // sits on the last line sample before the bump; version 9 keeps it there
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    for (k, v) in [0.05f32, 0.1, 0.15, 0.2, 0.2, 0.15, 0.1, 0.05, 0.0].iter().enumerate() {
        x[1_200 + k] = *v;
    }
    for (k, v) in [-0.3f32, -0.6, -1.0].iter().enumerate() {
        x[1_209 + k] = *v;
    }
    for v in &mut x[1_212..1_400] {
        *v = -1.0;
    }
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Line),
        1_199,
        "version 8: its current value, the last line sample before the bump"
    );
    assert_eq!(
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Departure),
        1_199,
        "version 9: the last line sample before the bump"
    );
}

#[test]
fn version_9_keeps_the_slow_wave_line_of_a_tom() {
    // (c) #351: a line that is a slow wave of 10 % of the peak at 1 kHz (the Sessions A and B toms): the wave is
    // the line itself, so version 9 decides as version 8 does, at every phase of the wave against the stroke
    let srf = f64::from(SR);
    for shift in [0usize, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44] {
        let mut x = vec![0.0f32; 4_000];
        for (i, v) in x.iter_mut().enumerate() {
            *v = (0.1 * (2.0 * std::f64::consts::PI * 1_000.0 * i as f64 / srf).sin()) as f32;
        }
        let on = 2_400 + shift;
        for (k, v) in [-0.4f32, -0.8, -1.0].iter().enumerate() {
            x[on + k] = *v;
        }
        for v in &mut x[on + 3..3_000] {
            *v = -1.0;
        }
        assert_eq!(
            edge_foot(&x, 2_000, 2_600, srf, EdgeTail::Departure),
            edge_foot(&x, 2_000, 2_600, srf, EdgeTail::Line),
            "the wave is the line itself, phase shift {shift}"
        );
    }
}

#[test]
fn version_9_places_a_stroke_with_a_preswing_on_the_last_line_sample() {
    // #351 through the whole rule: the same stroke as the walk-back test above, analysed from a coarse time
    // 6 ms before it. Version 8 sits after the swing; version 9 on the last line sample before the dip
    let mut x = vec![0.0f32; 4_000];
    for (k, v) in [-0.03f32, -0.05, -0.06, -0.07, -0.04, 0.0, 0.05, 0.1, 0.15]
        .iter()
        .enumerate()
    {
        x[2_400 + k] = *v;
    }
    x[2_409] = 0.0;
    x[2_410] = 0.0;
    for (k, v) in [-0.3f32, -0.6, -1.0].iter().enumerate() {
        x[2_411 + k] = *v;
    }
    for v in &mut x[2_414..3_000] {
        *v = -1.0;
    }
    let t0 = 2_400_f64 / f64::from(SR) - 0.006;
    let at = |rule| (refine_rule_peak(&x, t0, SR, &[], W, rule, FM_PEAK_DB).t * f64::from(SR)).round() as i64 - 2_400;
    let v8 = at(RefineRule::Line);
    assert!(v8 > 3, "version 8: after the swing: {v8}");
    assert_eq!(
        at(RefineRule::Departure),
        -1,
        "version 9: the last line sample before the dip"
    );
}

#[test]
fn version_9_does_not_take_a_flicker_that_is_separated_from_the_edge_as_the_first_motion() {
    // #351 verify (Session E snare 93 of the staged excerpts): a 2-sample flicker at about 2.6 % of
    // the peak, then 5 samples within the run's band, then the swing into the edge. The flicker is
    // no first motion: it does not run into the edge (the run's band separates it). The walk refuses
    // the run before it and version 8's walk-back decides, on the line right before the swing — not
    // 5 or more samples early, before the flicker
    let srf = f64::from(SR);
    let mut x = vec![0.0f32; 2_000];
    x[1_200] = -0.06;
    x[1_201] = -0.055;
    x[1_202] = -0.015;
    x[1_203] = -0.005;
    // 1_204..1_208 stay on the line (the run's band separates flicker and swing)
    x[1_209] = -0.03;
    x[1_210] = -0.3;
    x[1_211] = -1.0;
    for v in &mut x[1_212..1_400] {
        *v = -1.0;
    }
    let v9 = edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Departure);
    assert_eq!(
        v9,
        edge_foot(&x, 1_000, 1_400, srf, EdgeTail::Line),
        "version 8 decides"
    );
    assert!(v9 > 1_203, "not before the flicker: {v9}");
}

// ---------------------------------------------------------------- #344: the placement evidence

/// A hit at `at` standing on a line: the samples before `at` hold `line`, plus white noise of
/// `noise` amplitude when it is over 0 (one seeded xorshift draw per sample); from `at` the
/// [`shot`] attack with the rise `ramp` to the peak `amp`.
fn line_hit(at: usize, line: f64, noise: f64, ramp: usize, amp: f64) -> Vec<f32> {
    let mut x = vec![0.0f32; 48_000];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    for v in &mut x[..at] {
        if noise > 0.0 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *v = (line + noise * ((seed as f64 / u64::MAX as f64) * 2.0 - 1.0)) as f32;
        } else {
            *v = line as f32;
        }
    }
    for k in 0..(0.3 * f64::from(SR)) as usize {
        if at + k >= x.len() {
            break;
        }
        let t = k as f64 / f64::from(SR);
        let env = ((k + 1) as f64 / ramp as f64).min(1.0) * (-t / 0.06).exp();
        x[at + k] += (amp * env * (2.0 * std::f64::consts::PI * 180.0 * t + 0.7).sin()) as f32;
    }
    x
}

#[test]
fn placement_diag_of_a_clean_line_reports_the_edge_and_no_noise_or_slope() {
    let at = 24_000;
    let x = line_hit(at, 0.002, 0.0, 2, 0.5);
    let d = placement_diag(&x, SR, at as i64);
    assert!(d.edge, "{d:?}");
    assert!(d.line_noise < 0.01, "{d:?}");
    assert!(d.line_slope.abs() < 0.005, "{d:?}");
}

#[test]
fn placement_diag_reports_the_noise_of_a_line_that_is_two_percent_noise() {
    // the noise amplitude is 2 % of the 0.5 peak times sqrt(3): its standard deviation, the
    // measure of `line_noise`, is the 2 % of the peak
    let at = 24_000;
    let x = line_hit(at, 0.002, 0.02 * 0.5 * 3.0f64.sqrt(), 2, 0.5);
    let d = placement_diag(&x, SR, at as i64);
    assert!(d.edge, "{d:?}");
    assert!(d.line_noise > 0.01, "{d:?}");
    assert!((d.line_noise - 0.02).abs() < 0.005, "{d:?}");
}

#[test]
fn placement_diag_reports_no_edge_for_a_slow_attack() {
    // a 5 ms rise to the peak: under 18 dB per 0.1 ms at every step, so no edge counts and the
    // placement falls back to the walk's foot
    let at = 24_000;
    let x = line_hit(at, 0.002, 0.0, 240, 0.5);
    let d = placement_diag(&x, SR, at as i64);
    assert!(!d.edge, "{d:?}");
}

// ---------------------------------------------------------------- #444: placement version 10

/// One generated stroke of #444 as a function of time (seconds from the edge's start): a line with a slow wobble, a
/// pre-swing of `dip` (a share of the peak, one raised-cosine lobe `width` long that ends `gap` before the edge), the
/// edge (a raised-cosine rise over `rise`) and a decaying body. The same function is sampled at every rate.
#[derive(Clone, Copy)]
struct Stroke {
    sign: f64,
    dip: f64,
    width: f64,
    gap: f64,
    rise: f64,
    hz: f64,
}

impl Stroke {
    fn at(&self, t: f64) -> f64 {
        use std::f64::consts::PI;
        let line = 0.003 * (2.0 * PI * 180.0 * t + 0.4).sin() + 0.001_5 * (2.0 * PI * 2_300.0 * t + 1.1).sin();
        let swing = if t > -self.gap - self.width && t < -self.gap {
            let u = (t + self.gap + self.width) / self.width;
            -self.dip * (0.5 - 0.5 * (2.0 * PI * u).cos())
        } else {
            0.0
        };
        let body = if t <= 0.0 {
            0.0
        } else if t < self.rise {
            0.5 - 0.5 * (PI * t / self.rise).cos()
        } else {
            let u = t - self.rise;
            (-u / 0.03).exp() * (2.0 * PI * self.hz * u).cos()
        };
        self.sign * (line + swing + body)
    }
}

/// The strokes of the #444 tests: both signs, pre-swings of 3 to 8 % of the peak, 150 to 400 us wide, 0 to 180 us
/// before the edge.
fn strokes_444() -> Vec<Stroke> {
    let mut v = Vec::new();
    for (n, &gap) in [0.0, 40e-6, 80e-6, 110e-6, 150e-6, 180e-6].iter().enumerate() {
        for (m, &dip) in [0.03, 0.045, 0.06, 0.08].iter().enumerate() {
            v.push(Stroke {
                sign: if (n + m) % 2 == 0 { 1.0 } else { -1.0 },
                dip,
                width: 150e-6 + 62.5e-6 * ((n * 4 + m) % 5) as f64,
                gap,
                rise: 60e-6 + 20e-6 * (m as f64),
                hz: 180.0 + 35.0 * n as f64,
            });
        }
    }
    v
}

/// The strokes sampled at `sr`, one every 0.25 s from 0.2 s (the edge starts at a time that is a whole sample at
/// 48 and 96 kHz), and the edge times.
fn sampled_444(sr: u32) -> (Vec<f32>, Vec<f64>) {
    let strokes = strokes_444();
    let srf = f64::from(sr);
    let n = ((0.2 + 0.25 * strokes.len() as f64 + 0.2) * srf) as usize;
    let mut x = vec![0.0f32; n];
    let mut on = Vec::new();
    for (k, s) in strokes.iter().enumerate() {
        let te = 0.2 + 0.25 * k as f64;
        on.push(te);
        let a = ((te - 0.1) * srf) as usize;
        let b = ((te + 0.14) * srf) as usize;
        for (i, v) in x.iter_mut().enumerate().take(b).skip(a) {
            *v = s.at(i as f64 / srf - te) as f32;
        }
    }
    (x, on)
}

/// The refined times of the strokes under `rule` (the coarse time is 3 ms before the edge).
fn placed_444(x: &[f32], on: &[f64], sr: u32, rule: RefineRule) -> Vec<f64> {
    on.iter()
        .map(|&te| refine_rule(x, te - 0.003, sr, &[], W, rule).t)
        .collect()
}

/// 240 strokes on a noisy line whose pre-swing opens near the visibility band (1.8 to 4.2 % of the peak), one every
/// 50 ms: the strokes where the line's level decides, and the edge times.
fn near_band_444() -> (Vec<f32>, Vec<f64>) {
    let srf = f64::from(SR);
    let count = 240usize;
    let mut x = vec![0.0f32; ((0.4 + 0.05 * count as f64) * srf) as usize];
    let mut on = Vec::new();
    for k in 0..count {
        let s = Stroke {
            sign: if k % 2 == 0 { 1.0 } else { -1.0 },
            dip: 0.018 + 0.000_1 * k as f64,
            width: 200e-6 + 20e-6 * (k % 9) as f64,
            gap: 20e-6 * (k % 4) as f64,
            rise: 60e-6 + 20e-6 * (k % 3) as f64,
            hz: 200.0,
        };
        let te = 0.2 + 0.05 * k as f64;
        on.push(te);
        let a = ((te - 0.02) * srf) as usize;
        let b = ((te + 0.028) * srf) as usize;
        for (i, v) in x.iter_mut().enumerate().take(b).skip(a) {
            *v = s.at(i as f64 / srf - te) as f32;
        }
    }
    (noisy(&x, -46.0), on)
}

/// How many strokes of [`near_band_444`] land on another sample when the audio is flipped.
fn flip_moves_444(rule: RefineRule) -> usize {
    let (x, on) = near_band_444();
    let flipped: Vec<f32> = x.iter().map(|v| -v).collect();
    let a = placed_444(&x, &on, SR, rule);
    let b = placed_444(&flipped, &on, SR, rule);
    a.iter().zip(&b).filter(|(u, v)| u != v).count()
}

/// The strokes of [`strokes_444`] whose 48 and 96 kHz positions differ by more than one 48 kHz sample.
fn rate_moves_444(rule: RefineRule) -> Vec<f64> {
    let (x48, on) = sampled_444(48_000);
    let (x96, _) = sampled_444(96_000);
    let a = placed_444(&x48, &on, 48_000, rule);
    let b = placed_444(&x96, &on, 96_000, rule);
    a.iter()
        .zip(&b)
        .map(|(u, v)| (u - v) * 48_000.0)
        .filter(|d| d.abs() > 1.0)
        .collect()
}

#[test]
fn a_stroke_and_its_flipped_copy_land_on_the_same_sample() {
    // #444 (1): the line's level is the true median, so `x` and `-x` place every stroke alike. The same strokes
    // under version 9 (the upper median of an even count) prove that the test can fail
    assert_eq!(flip_moves_444(RefineRule::CURRENT), 0);
    assert!(
        flip_moves_444(RefineRule::Departure) > 0,
        "the strokes do not reach the line level"
    );
}

#[test]
fn a_stroke_lands_on_the_same_time_at_48_and_96_khz() {
    // #444 (2): the counts of samples follow the rate, so the same stroke sampled at 96 kHz lands within one
    // 48 kHz sample of its 48 kHz position. Version 9 counted 96 kHz samples with the 48 kHz numbers: a stretch of
    // line between a pre-swing and the edge was long enough there and too short at 48 kHz
    let moved = rate_moves_444(RefineRule::CURRENT);
    assert!(moved.is_empty(), "48 against 96 kHz, in 48 kHz samples: {moved:?}");
    assert!(
        !rate_moves_444(RefineRule::Departure).is_empty(),
        "the strokes do not reach the counts"
    );
    // some of the strokes are placed before their pre-swing: the walk-back, not only the edge, is under test
    let (x48, on) = sampled_444(48_000);
    let early = placed_444(&x48, &on, 48_000, RefineRule::CURRENT)
        .iter()
        .zip(&on)
        .filter(|(t, te)| (*te - *t) * 48_000.0 > 5.0)
        .count();
    assert!(early > 0, "no stroke is placed before its pre-swing");
}

#[test]
fn version_9_stays_reachable_and_is_not_the_current_rule() {
    // #444 (3): a project analysed with version 9 re-picks with version 9 (the record's number), with the old
    // line level and the old counts: its results on the #351 strokes stay pinned by the tests above and by the
    // golden's row 9, and the two defects that version 10 removes are still there
    assert_eq!(RefineRule::from_version(9), Some(RefineRule::Departure));
    assert_eq!(RefineRule::Departure.version(), 9);
    assert_ne!(RefineRule::CURRENT, RefineRule::Departure);
    assert!(flip_moves_444(RefineRule::Departure) > 0);
    assert!(!rate_moves_444(RefineRule::Departure).is_empty());
    // at 48 kHz the counts of version 10 are the counts of version 9
    for n in [1, 3, 4, 10] {
        assert_eq!(super::edge::at_rate(n, 48_000.0), n);
        assert_eq!(super::edge::at_rate(n, 96_000.0), 2 * n);
    }
    assert_eq!(super::edge::at_rate(3, 44_100.0), 3);
    assert_eq!(super::edge::at_rate(1, 8_000.0), 1, "never under one sample");
}

/// #616: a dense track refines on the rayon pool and gives the serial values bit for bit, a small one stays on the
/// calling thread (the split moved the timing of the page's row re-pick on a track of a few hits).
#[test]
fn the_parallel_refinement_equals_the_serial_one_and_a_small_track_stays_serial() {
    assert!(!super::track::runs_parallel(super::track::PARALLEL_MIN_HITS - 1));
    assert!(super::track::runs_parallel(super::track::PARALLEL_MIN_HITS));
    let n = super::track::PARALLEL_MIN_HITS + 44;
    let mut x = vec![0f32; SR as usize * 50];
    let mut seed = 12345u64;
    let mut coarse = Vec::new();
    for k in 0..n {
        let at = 0.1 + 0.15 * k as f64 + 0.0013 * f64::from((k % 5) as u32);
        let hit = kick_hit(6000, 0.5 + f64::from((k % 4) as u32));
        let a = (at * f64::from(SR)) as usize;
        for (i, v) in hit.iter().enumerate() {
            x[a + i] += (v * (0.2 + 0.03 * f64::from((k % 7) as u32))) as f32;
        }
        coarse.push(at + 0.0009 * f64::from((k % 3) as u32));
    }
    for v in &mut x {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *v += (((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.004) as f32;
    }
    for rule in [
        RefineRule::CURRENT,
        RefineRule::Reference,
        RefineRule::Reach,
        RefineRule::FirstMotion,
    ] {
        let a = super::track::refine_hits(&x, SR, &coarse, W, rule, FM_PEAK_DB, false);
        let b = super::track::refine_hits(&x, SR, &coarse, W, rule, FM_PEAK_DB, true);
        assert_eq!(a.len(), b.len());
        for (i, (p, q)) in a.iter().zip(&b).enumerate() {
            assert_eq!(p.t.to_bits(), q.t.to_bits(), "{rule:?} hit {i}");
            assert_eq!(p.rise.map(f64::to_bits), q.rise.map(f64::to_bits), "{rule:?} hit {i}");
            assert_eq!((p.step, p.back), (q.step, q.back), "{rule:?} hit {i}");
        }
    }
}

/// #785: kick strokes of several attacks and levels, each alone on a line of zeros; a stroke is `(signal, peak)`.
fn strokes_785() -> Vec<(Vec<f32>, f64)> {
    let mut v = Vec::new();
    for attack in [0.3, 0.6, 1.0, 1.5, 2.0] {
        for db in [-12.0, -6.0, -3.0] {
            let h = kick_hit((0.4 * f64::from(SR)) as usize, attack);
            let g = 10f64.powf(db / 20.0);
            let mut x = vec![0.0f32; SR as usize];
            let at = (0.5 * f64::from(SR)) as usize;
            for (k, s) in h.iter().enumerate() {
                x[at + k] = (s * g) as f32;
            }
            v.push((x, g));
        }
    }
    v
}

/// How many placements of [`strokes_785`] differ by a sample or more once `change` is applied to the signal (the
/// coarse time is a little before the stroke, at three offsets).
fn moved_785(rule: RefineRule, change: impl Fn(&[f32], f64) -> Vec<f32>) -> usize {
    let mut moved = 0;
    for (x, peak) in strokes_785() {
        let y = change(&x, peak);
        for coarse in [0.4975, 0.499, 0.5005] {
            let a = refine_rule(&x, coarse, SR, &[], W, rule).t;
            let b = refine_rule(&y, coarse, SR, &[], W, rule).t;
            if ((a - b) * f64::from(SR)).abs() >= 0.5 {
                moved += 1;
            }
        }
    }
    moved
}

// The two tests of the first form (a single stroke on an offset, a single stroke on hum) pinned a per-hit estimate that
// no longer exists; the track tests below (an offset of the whole track, a hum of the whole track) cover them.

#[test]
fn version_11_leaves_a_stroke_with_no_baseline_where_version_10_puts_it() {
    // #785: the baseline of a line of zeros is 0. A flipped copy keeps its sample too
    for (x, _) in strokes_785() {
        for coarse in [0.4975, 0.499, 0.5005] {
            let a = refine_rule(&x, coarse, SR, &[], W, RefineRule::Symmetric);
            let b = refine_rule(&x, coarse, SR, &[], W, RefineRule::Baseline);
            assert_eq!(a.t.to_bits(), b.t.to_bits(), "coarse {coarse}");
        }
    }
    let flip = |x: &[f32], _: f64| x.iter().map(|v| -v).collect::<Vec<f32>>();
    assert_eq!(moved_785(RefineRule::Baseline, flip), 0);
}

/// #785: a track of `n` strokes 0.45 s apart (kick-like, the 55 Hz body of a kick drum at a random phase each), under
/// `line` (a noise floor), every sample `line(i)` added.
fn track_785(n: usize, line: impl Fn(usize) -> f64) -> Vec<f32> {
    let mut x = vec![0.0f32; (0.9 * n as f64 * f64::from(SR)) as usize + SR as usize];
    for (k, &at) in strokes_at_785(n).iter().enumerate() {
        // another attack and level for every stroke, as on a played kit
        let h = kick_hit((0.4 * f64::from(SR)) as usize, 0.4 + 0.17 * (k % 7) as f64);
        let g = 0.2 + 0.07 * (k % 5) as f64;
        let at = (at * f64::from(SR)) as usize;
        for (j, s) in h.iter().enumerate() {
            x[at + j] += (s * g) as f32;
        }
    }
    x.iter().enumerate().map(|(i, v)| v + line(i) as f32).collect()
}

/// The onsets (seconds) of the strokes of [`track_785`]: 0.55 s to 0.97 s apart, never on a grid.
fn strokes_at_785(n: usize) -> Vec<f64> {
    let mut t = 0.5;
    (0..n)
        .map(|k| {
            let at = t;
            t += 0.55 + 0.07 * ((k * 5) % 7) as f64;
            at
        })
        .collect()
}

/// A deterministic noise, standard deviation `sd` (a linear congruential generator, summed to a bell).
fn noise_785(sd: f64) -> impl Fn(usize) -> f64 {
    move |i| {
        const A: u64 = 6_364_136_223_846_793_005;
        const C: u64 = 1_442_695_040_888_963_407;
        let mut s = (i as u64).wrapping_mul(A).wrapping_add(C);
        let mut t = 0.0;
        for _ in 0..12 {
            s = s.wrapping_mul(A).wrapping_add(C);
            t += (s >> 33) as f64 / f64::from(1u32 << 31);
        }
        (t - 6.0) * sd
    }
}

#[test]
fn a_track_without_an_offset_and_without_hum_has_no_baseline_and_is_placed_as_version_10() {
    // #785 (verify of the first form): bleed, a noise floor and the tails of the strokes are signal, not a baseline.
    // Nothing is subtracted, so version 11 is version 10 to the bit on every hit
    for sd in [0.0, 0.0005, 0.003] {
        let x = track_785(30, noise_785(sd));
        assert!(track_baseline_removed(&x, SR).is_none(), "noise {sd}");
        let coarse: Vec<f64> = strokes_at_785(30).iter().map(|t| t - 0.0025).collect();
        let a = refine_track_rule(&x, SR, &coarse, W, RefineRule::Symmetric);
        let b = refine_track_rule(&x, SR, &coarse, W, RefineRule::Baseline);
        for (p, q) in a.iter().zip(&b) {
            assert_eq!(p.t.to_bits(), q.t.to_bits(), "noise {sd}");
        }
    }
}

#[test]
fn an_offset_of_the_whole_track_is_removed_and_the_hits_do_not_move() {
    // #785: 1 % of the peak on every sample of the track, measured through the full track entry point
    let clean = track_785(30, |_| 0.0);
    let coarse: Vec<f64> = strokes_at_785(30).iter().map(|t| t - 0.0025).collect();
    let dc = track_785(30, |_| 0.005);
    let base = refine_track_rule(&clean, SR, &coarse, W, RefineRule::Baseline);
    let v10 = refine_track_rule(&dc, SR, &coarse, W, RefineRule::Symmetric);
    let v11 = refine_track_rule(&dc, SR, &coarse, W, RefineRule::Baseline);
    let moved = |r: &[Refined]| {
        r.iter()
            .zip(&base)
            .filter(|(p, q)| ((p.t - q.t) * f64::from(SR)).abs() >= 0.5)
            .count()
    };
    assert!(moved(&v10) > 3, "version 10 does not move: {}", moved(&v10));
    assert!(moved(&v11) * 20 < 30, "version 11 moved {} of 30", moved(&v11));
}

#[test]
fn a_hum_of_the_whole_track_is_found_at_50_and_at_60_hz() {
    // #785: the mains frequency is tried both ways; a stem with neither has no baseline
    let clean = track_785(30, |_| 0.0);
    for f in [50.0, 60.0] {
        let hum = track_785(30, |i| {
            0.004 * (2.0 * std::f64::consts::PI * f * i as f64 / f64::from(SR)).sin()
        });
        let removed = track_baseline_removed(&hum, SR).expect("a hum is a baseline");
        let left = removed
            .iter()
            .zip(&clean)
            .map(|(a, b)| f64::from(a - b).abs())
            .fold(0.0, f64::max);
        assert!(left < 0.0005, "{f} Hz: {left} is left of 0.004");
    }
}

#[test]
fn version_11_is_reachable_by_number_and_is_not_the_current_rule() {
    // #785: version 10 stays the rule of a new analysis; a project records 11 only when it was analysed with it
    assert_eq!(RefineRule::from_version(11), Some(RefineRule::Baseline));
    assert_eq!(RefineRule::Baseline.version(), 11);
    assert_ne!(RefineRule::CURRENT, RefineRule::Baseline);
    assert_eq!(RefineRule::CURRENT.version(), 10);
}

#[test]
fn version_12_places_a_stroke_the_same_from_a_late_coarse_time() {
    // #789: the answer is a property of the audio. A coarse time 3, 5, 10 and 15 ms after the stroke's start gives the
    // sample of a coarse time before it; version 10 ends on a later feature of the stroke from 10 ms on
    let mut v10_late = 0;
    for (x, _) in strokes_785() {
        let at = refine_rule(&x, 0.4975, SR, &[], W, RefineRule::Backward).t;
        for late in [0.503, 0.505, 0.510, 0.515] {
            let b = refine_rule(&x, late, SR, &[], W, RefineRule::Backward).t;
            // one sample is the start dependence of the rule's own walk (version 10 has it too, from any start)
            let off = (b - at) * f64::from(SR);
            assert!(off.abs() < 1.5, "coarse {late}: {off} samples");
            let a = refine_rule(&x, late, SR, &[], W, RefineRule::Symmetric).t;
            if ((a - at) * f64::from(SR)).abs() >= 1.5 {
                v10_late += 1;
            }
        }
    }
    assert!(
        v10_late >= 10,
        "version 10 is late on {v10_late} of 60 only: the test has no fault to catch"
    );
}

#[test]
fn version_12_is_version_10_from_a_coarse_time_before_the_stroke_and_never_later() {
    // #789: a coarse time 0 to 16 ms before the stroke (the detector's own) gives version 10's answer, bit for bit;
    // a later one never gives a later answer than version 10
    for (x, _) in strokes_785() {
        for early in [0.4975, 0.494, 0.490, 0.486, 0.484] {
            let a = refine_rule(&x, early, SR, &[], W, RefineRule::Symmetric).t;
            let b = refine_rule(&x, early, SR, &[], W, RefineRule::Backward).t;
            assert_eq!(a.to_bits(), b.to_bits(), "coarse {early}");
        }
        for late in [0.5005, 0.503, 0.510, 0.520] {
            let a = refine_rule(&x, late, SR, &[], W, RefineRule::Symmetric).t;
            let b = refine_rule(&x, late, SR, &[], W, RefineRule::Backward).t;
            assert!(b <= a, "coarse {late}: {b} after {a}");
        }
    }
}

#[test]
fn version_12_keeps_a_neighbour_on_its_side() {
    // #789: the previous hit lies between the start of the second run and the coarse time: the first answer stands
    let (x, _) = &strokes_785()[7];
    let near = [0.495];
    let a = refine_rule(x, 0.510, SR, &near, W, RefineRule::Symmetric).t;
    let b = refine_rule(x, 0.510, SR, &near, W, RefineRule::Backward).t;
    assert!(b <= a);
}

/// #789: a stroke from `strokes_785` with a weaker event `before_ms` ahead of the stroke, `event_db` under its peak, on a
/// bed `bed_db` under the peak between them (the dip). The event is a short decaying burst.
fn with_earlier_event(x: &[f32], peak: f64, before_ms: f64, event_db: f64, bed_db: f64) -> Vec<f32> {
    let sr = f64::from(SR);
    let on = (0.5 * sr) as usize;
    let at = on - (before_ms / 1000.0 * sr) as usize;
    let mut y = x.to_vec();
    // the burst's own peak (a decaying 200 Hz sine, tau 2 ms, reaches 0.58 of its scale) stands at `event_db`
    let ev = peak * 10f64.powf(event_db / 20.0) / 0.58;
    let bed = peak * 10f64.powf(bed_db / 20.0);
    for k in 0..(0.012 * sr) as usize {
        let t = k as f64 / sr;
        y[at + k] += (ev * (-t / 0.002).exp() * (2.0 * std::f64::consts::PI * 200.0 * t).sin()) as f32;
    }
    let from = at + (0.006 * sr) as usize;
    for (i, v) in y.iter_mut().enumerate().take(on).skip(from) {
        let t = i as f64 / sr;
        *v += (bed * (2.0 * std::f64::consts::PI * 311.0 * t).sin()) as f32;
    }
    y
}

#[test]
fn version_12_does_not_walk_into_an_earlier_event() {
    // #789 finding 1: an event 12 to 24 ms ahead, 13 to 17 dB under the stroke, the audio between 21 to 23 dB under:
    // the answer stays on the stroke, from an early and from a late coarse time
    let mut checked = 0;
    for (x, peak) in strokes_785().into_iter().filter(|(_, p)| *p > 0.4) {
        for (ms, ev, bed) in [(12.0, -13.0, -21.0), (18.0, -15.0, -22.0), (24.0, -17.0, -23.0)] {
            let y = with_earlier_event(&x, peak, ms, ev, bed);
            for coarse in [0.503, 0.506] {
                let a = refine_rule(&y, coarse, SR, &[], W, RefineRule::Symmetric).t;
                let b = refine_rule(&y, coarse, SR, &[], W, RefineRule::Backward).t;
                let ahead = ((a - b) * f64::from(SR)).abs();
                assert!(
                    b > 0.5 - (ms - 3.0) / 1000.0,
                    "{ms} ms, coarse {coarse}: the answer {b} is on the earlier event"
                );
                assert!(b <= a, "{ms} ms, coarse {coarse}: later than version 10");
                let _ = ahead;
                checked += 1;
            }
        }
    }
    assert!(checked > 0);
}

#[test]
fn version_12_walks_a_long_loud_stroke_to_its_start() {
    // #789 finding 1: one long loud stroke, the coarse time 12 ms inside it: the answer is its start
    for (x, _) in strokes_785() {
        let at = refine_rule(&x, 0.4975, SR, &[], W, RefineRule::Backward).t;
        let b = refine_rule(&x, 0.512, SR, &[], W, RefineRule::Backward).t;
        assert!(
            ((b - at) * f64::from(SR)).abs() < 1.5,
            "{} samples",
            (b - at) * f64::from(SR)
        );
    }
}

#[test]
fn version_12_keeps_a_detector_hit_within_half_a_frame_step() {
    use super::backward::DETECTOR_LATE_S;
    use crate::refine::track::refine_hits;
    // #802: the detector is never later than half a step of its grid, so a correction that needs more is another event;
    // a click can be late by any amount and keeps the full reach
    let (mut limited, mut corrected) = (0, 0);
    // fast strokes, and slow ones whose peak comes late (#789): there the first answer lies on the tail
    let mut strokes: Vec<Vec<f32>> = strokes_785().into_iter().map(|(x, _)| x).collect();
    for hz in [60.0, 90.0, 120.0] {
        strokes.extend([3.0, 5.0, 8.0].map(|rise| slow_stroke(hz, rise, -15.0)));
    }
    strokes.push(slow_stroke(120.0, 2.0, -6.0)); // 4.8 ms late it is corrected from 10.9 to 0.2 ms after the start
    for x in strokes {
        let place = |coarse: f64, rule| refine_hits(&x, SR, &[coarse], W, rule, 33.0, false)[0].t;
        let click = |coarse: f64| refine_rule(&x, coarse, SR, &[], W, RefineRule::Backward).t;
        for coarse in [0.4975, 0.499, 0.501, 0.503, 0.5048, 0.506, 0.509, 0.512] {
            let (hit, free) = (place(coarse, RefineRule::Backward), click(coarse));
            if free >= coarse - DETECTOR_LATE_S {
                assert_eq!(
                    hit.to_bits(),
                    free.to_bits(),
                    "coarse {coarse}: inside the limit both paths agree"
                );
                corrected += usize::from(free < place(coarse, RefineRule::Baseline));
            } else if free < place(coarse, RefineRule::Baseline) {
                assert_eq!(
                    hit.to_bits(),
                    place(coarse, RefineRule::Baseline).to_bits(),
                    "coarse {coarse}: past the limit the first answer stands"
                );
                limited += 1;
            }
        }
    }
    assert!(
        limited > 0 && corrected > 0,
        "both cases occur: {limited} limited, {corrected} corrected"
    );
}

#[test]
fn version_12_contains_version_11_on_a_track_with_an_offset() {
    use crate::refine::track::refine_hits;
    // #789 finding 3: the track's offset is removed before the reach, as in version 11 (not only the late coarse time)
    let mut v11_moves = 0;
    for (x, _) in strokes_785() {
        let y: Vec<f32> = x.iter().map(|v| v + 0.01).collect();
        for coarse in [0.4975, 0.499] {
            let c = refine_hits(&y, SR, &[coarse], W, RefineRule::Backward, 33.0, false)[0].t;
            let b11 = refine_hits(&y, SR, &[coarse], W, RefineRule::Baseline, 33.0, false)[0].t;
            let clean = refine_hits(&x, SR, &[coarse], W, RefineRule::Backward, 33.0, false)[0].t;
            // from a coarse time before the stroke version 12 is version 11 itself
            assert_eq!(
                c.to_bits(),
                b11.to_bits(),
                "coarse {coarse}: version 12 is not version 11"
            );
            if ((refine_hits(&y, SR, &[coarse], W, RefineRule::Symmetric, 33.0, false)[0].t - clean) * f64::from(SR))
                .abs()
                >= 0.5
            {
                v11_moves += 1;
            }
        }
    }
    assert!(
        v11_moves > 0,
        "version 10 is not moved by the offset: no fault to catch"
    );
}

/// #789 finding 4: a slow stroke whose first answer can fall on its tail. The body is a sine of `hz` that rises linearly
/// over `rise_ms` to its peak and decays with tau 40 ms; the ring of a hit before (a decaying 70 Hz sine, tau 60 ms,
/// `ring_db` under the peak) is the floor. The stroke starts at 0.5 s.
fn slow_stroke(hz: f64, rise_ms: f64, ring_db: f64) -> Vec<f32> {
    let sr = f64::from(SR);
    let n = (1.0 * sr) as usize;
    let on = 0.5;
    let ring = 10f64.powf(ring_db / 20.0) * 0.5;
    let mut x = vec![0.0f32; n];
    for (i, v) in x.iter_mut().enumerate() {
        let t = i as f64 / sr;
        let mut s = 0.0;
        if t < on {
            s += ring * (-(t + 0.1) / 0.06).exp() * (2.0 * std::f64::consts::PI * 70.0 * t).sin();
        } else {
            let u = t - on;
            let rise = rise_ms / 1000.0;
            let env = if u < rise { u / rise } else { (-(u - rise) / 0.04).exp() };
            s += ring * (-(u + 0.1) / 0.06).exp() * (2.0 * std::f64::consts::PI * 70.0 * t).sin();
            s += 0.5 * env * (2.0 * std::f64::consts::PI * hz * u).sin();
        }
        *v = s as f32;
    }
    x
}

#[test]
fn version_12_places_a_slow_stroke_the_same_when_the_first_answer_lies_on_its_tail() {
    // #789 finding 1 and 4: the peak lies 3 to 8 ms after the start, the body is 60 to 120 Hz, the ring of a hit before
    // is the floor (10 to 20 dB under the peak); the coarse time is 3, 5 and 10 ms late
    let (mut v10_late, mut v12_late, mut total) = (0, 0, 0);
    for hz in [60.0, 90.0, 120.0] {
        for rise in [3.0, 5.0, 8.0] {
            for ring in [-10.0, -15.0, -20.0] {
                let x = slow_stroke(hz, rise, ring);
                let at = refine_rule(&x, 0.4975, SR, &[], W, RefineRule::Backward).t;
                for late in [0.503, 0.505, 0.510] {
                    total += 1;
                    let a = refine_rule(&x, late, SR, &[], W, RefineRule::Symmetric).t;
                    let b = refine_rule(&x, late, SR, &[], W, RefineRule::Backward).t;
                    // 5 samples (0.1 ms) is the start dependence of version 10's own walk on a slow body (one case:
                    // 4 samples, the same from every late coarse time); the lateness of the tail is milliseconds
                    if ((a - at) * f64::from(SR)).abs() >= 5.0 {
                        v10_late += 1;
                    }
                    if ((b - at) * f64::from(SR)).abs() >= 5.0 {
                        v12_late += 1;
                    }
                }
            }
        }
    }
    assert!(
        v10_late * 4 >= total,
        "version 10 is late on {v10_late} of {total} only: no fault to catch"
    );
    assert_eq!(
        v12_late, 0,
        "version 12 is late on {v12_late} of {total} (version 10: {v10_late})"
    );
}

#[test]
fn version_12_does_not_land_on_a_weaker_event_after_a_quiet_stretch() {
    // #789 finding 2: a quiet stretch and a weak event 25 dB under the stroke, 14 ms ahead of it: the second run may
    // reach it; its 5 ms peak is far under the hit's own, so the first answer stands
    let mut checked = 0;
    for (x, peak) in strokes_785().into_iter().filter(|(_, p)| *p > 0.4) {
        let y = with_earlier_event(&x, peak, 14.0, -25.0, -60.0);
        let a = refine_rule(&y, 0.4975, SR, &[], W, RefineRule::Symmetric).t;
        let b = refine_rule(&y, 0.4975, SR, &[], W, RefineRule::Backward).t;
        assert_eq!(a.to_bits(), b.to_bits(), "moved {} samples", (a - b) * f64::from(SR));
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn version_12_does_not_land_on_a_weak_event_that_rises_slowly_out_of_a_quiet_stretch() {
    // #789 finding 2: the weak event (15 dB under the stroke) rises over 6 ms, so the first 2.5 ms that a scan which
    // ends at the event's own start reads are 40 dB under the stroke: the scan saw no rise. A quiet stretch (60 dB
    // under) lies between the event and the stroke. The first answer stands.
    let sr = f64::from(SR);
    let mut checked = 0;
    for (x, peak) in strokes_785().into_iter().filter(|(_, p)| *p > 0.4) {
        let mut y = x.clone();
        let weak = ((0.5 - 0.0155) * sr) as usize; // 15.5 ms ahead of the stroke
        for k in 0..(0.012 * sr) as usize {
            let t = k as f64 / sr;
            let env = if t < 0.006 {
                t / 0.006
            } else {
                (-(t - 0.006) / 0.003).exp()
            };
            y[weak + k] += (peak * 0.178 * env * (2.0 * std::f64::consts::PI * 150.0 * t).sin()) as f32;
        }
        let a = refine_rule(&y, 0.4975, SR, &[], W, RefineRule::Symmetric).t;
        let b = refine_rule(&y, 0.4975, SR, &[], W, RefineRule::Backward).t;
        assert_eq!(a.to_bits(), b.to_bits(), "moved {} samples", (a - b) * sr);
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn the_baseline_of_a_track_is_estimated_once_for_versions_11_and_12() {
    use crate::refine::{TrackRule, baseline_runs};
    // #789 finding 3: 200 hits, 1 estimate per track, through the analysis path, the prepared rule (snap, flam)
    let (x, _) = &strokes_785()[3];
    // a track with an offset has a baseline; the content is new for the cache of the corrected track
    let mut y: Vec<f32> = x.iter().map(|v| v + 0.0137).collect();
    y.extend(std::iter::repeat_n(0.0137f32, 7));
    let coarse: Vec<f64> = (0..200).map(|i| 0.05 + 0.004 * f64::from(i)).collect();
    for rule in [RefineRule::Baseline, RefineRule::Backward] {
        let mut z = y.clone();
        z.push(rule.version() as f32 * 1e-6); // another content per rule: the cache of an earlier call does not count
        let before = baseline_runs();
        let _ = crate::refine::track::refine_hits(&z, SR, &coarse, W, rule, 33.0, false);
        assert_eq!(baseline_runs() - before, 1, "{rule:?}: analysis path");
        let mut z2 = z.clone();
        z2.push(3e-6);
        let before = baseline_runs();
        let tr = TrackRule::new(&z2, SR, rule);
        for &t in &coarse {
            let _ = tr.refine(&z2, t, SR, &[], W, 33.0);
        }
        assert_eq!(baseline_runs() - before, 1, "{rule:?}: prepared rule");
        // #800: a bare one-hit call keeps no estimate (the cache per thread is gone); a caller that places one hit per
        // call (Learn This) holds a TrackRule instead, see the app test of Learn This
        let mut z3 = z2.clone();
        z3.push(5e-6);
        let before = baseline_runs();
        for &t in coarse.iter().take(3) {
            let _ = refine_rule(&z3, t, SR, &[], W, rule);
        }
        assert_eq!(
            baseline_runs() - before,
            3,
            "{rule:?}: a bare call estimates, and keeps nothing"
        );
    }
}

#[test]
fn no_corrected_track_outlives_its_caller_on_8_threads() {
    use crate::refine::corrected_track;
    use std::sync::Arc;
    // #800 finding 2: the process holds no corrected copy of a track once its callers are done, whatever the number of
    // worker threads (the cache per thread kept two copies on each thread for the life of the thread)
    let weak: Vec<std::sync::Weak<[f32]>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..8)
            .map(|k| {
                s.spawn(move || {
                    // a track of 30 strokes with its own offset: long enough to have a baseline
                    let off = 0.0137 + 0.001 * k as f64;
                    let y = track_785(30, move |i| off + noise_785(0.0005)(i));
                    corrected_track(&y, SR).map(|a| Arc::downgrade(&a))
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(weak.len(), 8, "every track has an offset, so every call made a copy");
    assert!(weak.iter().all(|w| w.upgrade().is_none()), "a copy is still held");
}

#[test]
fn version_12_is_reachable_by_number_and_is_not_the_current_rule() {
    // #789: version 10 stays the rule of a new analysis
    assert_eq!(RefineRule::from_version(12), Some(RefineRule::Backward));
    assert_eq!(RefineRule::Backward.version(), 12);
    assert_ne!(RefineRule::CURRENT, RefineRule::Backward);
}
