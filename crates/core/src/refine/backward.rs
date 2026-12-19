//! Version 12 (#789): the answer does not depend on a late coarse time.
//!
//! The rule of version 10 starts at the coarse time and reaches back a fixed distance. The detector's coarse time is
//! meant to lie before the stroke; when it lies later (a frame that ends on the body), the search ends on a later
//! feature of the stroke and the hit is placed late. The answer must be a property of the audio, not of where the
//! start point fell.
//!
//! The start point is therefore taken from the audio itself:
//!
//! 1. Version 10 from the coarse time. Its answer lies on the stroke, late or not.
//! 2. The stroke that this answer lies on is read from its ENVELOPE (the maximum of `|x|` in 5 ms, every 1 ms), going
//!    back from the answer. The peak, the floor and the foot are properties of the stroke, not of the point where the
//!    first answer lies: the answer may lie before the peak or on its tail, and the result is the same.
//!    - The peak is the highest envelope on the way back, or the 5 ms peak after the answer when that is higher.
//!    - The stroke ends where the envelope has fallen [`FM_PEAK_DB`](super::walk::FM_PEAK_DB) under that peak, or
//!      where it falls and then rises again by more than [`RIPPLE_DB`]: a separate event (bleed, a grace note, the
//!      ring of the hit before). The stroke then ends at the dip between them.
//!    - The floor is read BEFORE that end ([`floor_before`]), and the foot is the first sample from the end on that is
//!      [`FM_FLOOR_DB`] over the floor and the level at the end, and 33 dB under the peak.
//!      A walk over the rectified samples would break at the zero crossings of a slow body (60 to 120 Hz) on a
//!      threshold that is only a few dB under the peak; the envelope does not.
//! 3. Version 10 again from [`BACK_S`] before that foot: a start the rule meets on every unchanged track (the
//!    detector's own coarse time lies 5 to 16 ms before the answer).
//!
//! The second answer stands only when it is earlier and when no separate event lies between it and the first answer.
//! The ripple scan reads on to [`ENV_S`] BEFORE the second answer. A scan that stopped at the answer saw only the first
//! 2.5 ms of an event that begins there (the 5 ms window is centred), too little to see it rise out of a quiet stretch,
//! and the second run could land on a weaker earlier event (#789 finding 2). A criterion on the 5 ms peak after the
//! answer was tried and dropped: on a slow body (60 to 120 Hz, peak 3 to 8 ms after the start) the first 5 ms after the
//! TRUE start are 6 to 11 dB under the peak, so it refused the corrections it exists for.
//!
//! A hit of the analysis has one more limit (#802): the second answer may not lie more than [`DETECTOR_LATE_S`] before
//! the detector's coarse time, because the detector is never that late. A click has no such limit.
//!
//! Version 12 contains version 11: the track's offset and hum are removed first ([`refine_backward`]).
//!
//! The result is the earlier of the two answers: this rule never moves a hit later than version 10 does. For a hit
//! whose coarse time was typical the foot is the answer of version 10 itself and the second run gives it again.

use super::Refined;
use super::baseline::corrected_track;
use super::max_abs;
use super::reference::RefineWindow;
use super::track::{RefineRule, refine_rule_peak};
use super::walk::{FM_FLOOR_DB, FM_FLOOR_S, FM_PEAK_DB, FM_PEAK_S, floor_before, samples, two_tap};
use crate::detect::onset::FPS;
use crate::pyops::py_int;

/// How far before the foot of the stroke the second run of version 10 starts (seconds). The measured earliness of the
/// detector's own coarse time on generated strokes is 5.1 to 15.6 ms (median 10.9 ms; `docs/measure/placement-v12.md`).
pub(crate) const BACK_S: f64 = 0.010;

/// How late the detector's own coarse time can be (seconds): half a step of its 10 ms frame grid. Measured on one real
/// session (1,579 hits) it lies 6 to 8 ms BEFORE the placed start (median) and never more than 2.8 ms after it. A second
/// answer that lies further before the coarse time of the detector is another event, not the start of the stroke (#802).
pub(crate) const DETECTOR_LATE_S: f64 = 0.5 / FPS;

/// How far back from the answer of the first run the stroke is followed (seconds): a coarse time up to this much later
/// than the stroke's start still gives the stroke's own foot. Version 10's walk reaches 10 ms.
pub(crate) const REACH_BACK_S: f64 = 0.040;

/// The envelope of the stroke is the maximum of `|x|` in a window of this length (seconds), read every [`STEP_S`].
const ENV_S: f64 = FM_PEAK_S;
/// The step of the envelope scan (seconds).
const STEP_S: f64 = 0.001;
/// The ripple the envelope of one stroke may have (dB). The window [`ENV_S`] of 5 ms holds, for a sine of frequency
/// `f`, at least `sin(pi f ENV_S)` of its amplitude: 3 dB for 50 Hz, the lowest fundamental of a drum. A fall and a
/// rise of the envelope beyond this is not the ripple of one stroke.
pub(crate) const RIPPLE_DB: f64 = 3.0;

/// Why the walk along the envelope ended.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Stop {
    /// The envelope fell to [`FM_PEAK_DB`] under the highest value on the way.
    Fell,
    /// The envelope fell and then rose again by more than [`RIPPLE_DB`]: another event lies behind.
    Dip,
    /// The envelope fell by half or more and then stopped falling: the level of the floor (the ring of the hit before,
    /// bleed), which the stroke rose from. A fall under [`FLAT_DB_PER_STEP`] is no attack.
    Flat,
}

/// The fall of the envelope per step of [`STEP_S`] (dB) under which it is flat: 1 dB per ms. The ring of a drum
/// (tau 60 ms: 0.15 dB per ms) is far under it, the rise of any stroke (a rise to its peak in 8 ms from 20 dB under: 2.5
/// dB per ms and more) over it.
pub(crate) const FLAT_DB_PER_STEP: f64 = 1.0;

/// The envelope of `x` at `p`.
fn env(x: &[f32], p: i64, half: i64) -> f64 {
    f64::from(max_abs(x, (p - half).max(0), p + half))
}

/// The walk back along the envelope from `s` to `lo`: the highest value met, and where and why it ended (`None`: the
/// walk reached `lo`). `fall` is the linear factor under the highest value at which the stroke ends (0: never).
fn envelope_walk(x: &[f32], s: i64, lo: i64, srf: f64, fall: f64, flat: bool) -> (f64, Option<(i64, Stop, f64)>) {
    let half = samples(ENV_S / 2.0, srf).max(1);
    let step = samples(STEP_S, srf).max(1);
    let ratio = 10f64.powf(RIPPLE_DB / 20.0);
    let flat_k = 10f64.powf(-FLAT_DB_PER_STEP / 20.0);
    let mut top = 0.0f64; // the highest envelope so far
    let mut dip = f64::INFINITY; // the lowest envelope since `top`
    let mut dip_at = s;
    let mut prev = 0.0f64; // the envelope one step later
    let mut p = s;
    while p >= lo {
        let e = env(x, p, half);
        let was = prev;
        prev = e;
        if e >= top {
            top = e;
            dip = e;
            dip_at = p;
        } else if e < top * fall {
            return (top, Some((p, Stop::Fell, e)));
        } else if flat && e < top * 0.5 && e >= was * flat_k {
            return (top, Some((p, Stop::Flat, e)));
        } else if e < dip {
            dip = e;
            dip_at = p;
        } else if e > dip * ratio {
            return (top, Some((dip_at, Stop::Dip, dip)));
        }
        p -= step;
    }
    (top, None)
}

/// Whether the envelope of `x`, read from `s` back to `foot`, falls and then rises again by more than [`RIPPLE_DB`]:
/// a separate event lies between `foot` and `s`. A climb at the start (`s` lies before the stroke's peak) is the stroke.
fn has_separate_event(x: &[f32], s: i64, foot: i64, srf: f64) -> bool {
    matches!(envelope_walk(x, s, foot, srf, 0.0, false).1, Some((_, Stop::Dip, _)))
}

/// The foot of the stroke that the first run's answer `s` lies on, or `None` when the walk finds no end within
/// [`REACH_BACK_S`] (a busy context: the first answer stands), the stroke is under the silence limit, or the foot is not
/// before `s`.
fn stroke_foot(x: &[f32], s: i64, sr: u32, prev_mid: Option<i64>, next_mid: Option<i64>) -> Option<i64> {
    let srf = f64::from(sr);
    let n = x.len() as i64;
    if s <= 0 || s >= n {
        return None;
    }
    let mut pe = (s + samples(FM_PEAK_S, srf)).min(n);
    if let Some(m) = next_mid {
        pe = pe.min(m);
    }
    let mut lo = (s - samples(REACH_BACK_S, srf)).max(0);
    if let Some(m) = prev_mid {
        lo = lo.max(m);
    }
    let fall = 10f64.powf(-FM_PEAK_DB / 20.0);
    let (top, stop) = envelope_walk(x, s, lo, srf, fall, true);
    let (end, _, level) = stop?;
    let peak = top.max(f64::from(max_abs(x, s, pe)));
    if peak < 1e-4 {
        return None;
    }
    // the floor is read before the end of the stroke, not before the reach and not after the first answer
    let from = (end - samples(FM_FLOOR_S, srf)).max(prev_mid.unwrap_or(0));
    let floor = floor_before(x, end, from, srf).max(level);
    let thr = (peak * fall).max(floor * 10f64.powf(FM_FLOOR_DB / 20.0));
    // the first answer may lie ON the foot (a coarse time at the stroke's start): no sample before it is at the threshold
    Some((end.max(0)..s).find(|&i| two_tap(x, i as usize) >= thr).unwrap_or(s))
}

/// Version 12 for one hit: the baseline removal of version 11, then [`refine_backward_on`].
#[must_use]
pub(crate) fn refine_backward(
    x: &[f32],
    t0: f64,
    sr: u32,
    neighbors: &[f64],
    win: RefineWindow,
    peak_db: f64,
) -> Refined {
    match corrected_track(x, sr) {
        Some(xc) => refine_backward_on(&xc, t0, sr, neighbors, win, peak_db),
        None => refine_backward_on(x, t0, sr, neighbors, win, peak_db),
    }
}

/// The reach of version 12 on a track whose baseline is removed already: [`RefineRule::Symmetric`] from the coarse
/// time, then again from [`BACK_S`] before the foot of the stroke that its answer lies on; the earlier answer stands.
/// `rise` and the steps are those of the run that gave the answer.
#[must_use]
pub fn refine_backward_on(x: &[f32], t0: f64, sr: u32, neighbors: &[f64], win: RefineWindow, peak_db: f64) -> Refined {
    refine_backward_from(x, t0, sr, neighbors, win, peak_db, f64::NEG_INFINITY)
}

/// [`refine_backward_on`] for a coarse time of the detector: the second answer may lie up to [`DETECTOR_LATE_S`] before
/// it. A coarse time from a click of the user can be late by any amount, so that path has no such limit.
#[must_use]
pub(crate) fn refine_backward_detected(
    x: &[f32],
    t0: f64,
    sr: u32,
    neighbors: &[f64],
    win: RefineWindow,
    peak_db: f64,
) -> Refined {
    refine_backward_from(x, t0, sr, neighbors, win, peak_db, t0 - DETECTOR_LATE_S)
}

fn refine_backward_from(
    x: &[f32],
    t0: f64,
    sr: u32,
    neighbors: &[f64],
    win: RefineWindow,
    peak_db: f64,
    earliest: f64,
) -> Refined {
    let first = refine_rule_peak(x, t0, sr, neighbors, win, RefineRule::Symmetric, peak_db);
    let srf = f64::from(sr);
    let (mut prev, mut next): (Option<f64>, Option<f64>) = (None, None);
    for &nt in neighbors {
        if nt < t0 && prev.is_none_or(|p| nt > p) {
            prev = Some(nt);
        } else if nt > t0 && next.is_none_or(|q| nt < q) {
            next = Some(nt);
        }
    }
    let mid = |nt: f64| py_int(((nt + t0) / 2.0) * srf);
    let s = (first.t * srf).round() as i64;
    let Some(foot) = stroke_foot(x, s, sr, prev.map(mid), next.map(mid)) else {
        return first;
    };
    // a run keeps the neighbours of the coarse hit: its start is a point of this hit, not another hit. A neighbour
    // between the coarse time and the start would change sides (previous or next), so the first answer stands.
    let t1 = foot as f64 / srf - BACK_S;
    let (lo, hi) = (t0.min(t1), t0.max(t1));
    if neighbors.iter().any(|&n| n >= lo && n <= hi) {
        return first;
    }
    let second = refine_rule_peak(x, t1, sr, neighbors, win, RefineRule::Symmetric, peak_db);
    // the second run reaches beyond the foot: what it passes must belong to the stroke as well, and it must land on the
    // stroke itself: its 5 ms peak is not far under the 5 ms peak of the first answer
    let end = (second.t * srf).round() as i64;
    // the scan reads the envelope up to ENV_S before the second answer: the 5 ms window at the answer itself holds only
    // the first 2.5 ms of an event that starts there, too little to see it rise out of a quiet stretch (#789 finding 2)
    let reach = end.min(foot) - samples(ENV_S, srf);
    if second.t < first.t && second.t >= earliest && !has_separate_event(x, s, reach, srf) {
        second
    } else {
        first
    }
}
