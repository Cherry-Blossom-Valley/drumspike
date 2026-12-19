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
//! 2. From that answer, walk back over the samples of the stroke to its foot: the same walk as the first-motion
//!    back-track (a run of [`FM_GAP_S`] under the threshold ends it), but reaching [`REACH_BACK_S`] instead of
//!    [`FM_SPAN_S`](super::walk::FM_SPAN_S). The threshold is the back-track's: 33 dB under the peak, and 6 dB over the
//!    floor, which is read before the reach, not inside the stroke.
//! 3. Version 10 again from [`BACK_S`] before that foot: a start the rule meets on every unchanged track (the
//!    detector's own coarse time lies 5 to 16 ms before the answer).
//!
//!    The walk may pass only what belongs to this stroke (#789 finding): the envelope of one stroke rises to its peak
//!    and falls to its foot. When, going back, it falls and then rises again by more than [`RIPPLE_DB`], that rise is
//!    another event (bleed, a grace note) and the stroke ends at the dip between them: the first answer stands.
//!
//! Version 12 contains version 11: the track's offset and hum are removed first ([`refine_backward`]).
//!
//! The result is the earlier of the two answers: this rule never moves a hit later than version 10 does. For a hit
//! whose coarse time was typical the foot is the answer of version 10 itself and the second run gives it again.

use super::Refined;
use super::max_abs;
use super::reference::RefineWindow;
use super::track::{RefineRule, refine_rule_peak};
use super::baseline::track_baseline_removed;
use super::walk::{FM_FLOOR_DB, FM_FLOOR_S, FM_FLOOR_SKIP_S, FM_GAP_S, FM_PEAK_S, floor_before, samples, walk_foot};
use crate::pyops::py_int;

/// How far before the foot of the stroke the second run of version 10 starts (seconds). The measured earliness of the
/// detector's own coarse time on generated strokes is 5.1 to 15.6 ms (median 10.9 ms; `docs/measure/placement-v12.md`).
pub(crate) const BACK_S: f64 = 0.010;

/// How far back from the answer of the first run the walk to the foot reaches (seconds): a coarse time up to this
/// much later than the stroke's start still gives the stroke's own foot. Version 10's walk reaches 10 ms.
pub(crate) const REACH_BACK_S: f64 = 0.040;

/// The envelope of the stroke is the maximum of `|x|` in a window of this length (seconds), read every [`STEP_S`].
const ENV_S: f64 = FM_PEAK_S;
/// The step of the envelope scan (seconds).
const STEP_S: f64 = 0.001;
/// The ripple the envelope of one stroke may have (dB). The window [`ENV_S`] of 5 ms holds, for a sine of frequency
/// `f`, at least `sin(pi f ENV_S)` of its amplitude: 3 dB for 50 Hz, the lowest fundamental of a drum. A fall and a
/// rise of the envelope beyond this is not the ripple of one stroke.
pub(crate) const RIPPLE_DB: f64 = 3.0;

/// Whether the envelope of `x`, read from `s` back to `foot`, falls and then rises again by more than [`RIPPLE_DB`]:
/// a separate event lies between `foot` and `s`. A climb at the start (`s` lies after the stroke's peak) is the stroke.
fn has_separate_event(x: &[f32], s: i64, foot: i64, srf: f64) -> bool {
    let half = samples(ENV_S / 2.0, srf).max(1);
    let step = samples(STEP_S, srf).max(1);
    let ratio = 10f64.powf(RIPPLE_DB / 20.0);
    let mut top = 0.0f64; // the highest envelope so far
    let mut dip = f64::INFINITY; // the lowest envelope since `top`
    let mut p = s;
    while p >= foot {
        let e = f64::from(max_abs(x, p - half, p + half));        if e >= top {
            top = e;
            dip = e;
        } else if e < dip {
            dip = e;
        } else if dip * ratio <= top && e > dip * ratio {
            return true;
        }
        p -= step;
    }
    false
}

/// The foot of the stroke that the first run's answer `s` lies on, or `None` when the walk finds no end within
/// [`REACH_BACK_S`] (a busy context: the first answer stands) or the stroke is under the silence limit. The floor is
/// read from the 60 ms that end [`REACH_BACK_S`] before `s` (less the skip of the back-track), so that the stroke itself
/// does not set the floor.
fn stroke_foot(x: &[f32], s: i64, sr: u32, prev_mid: Option<i64>, next_mid: Option<i64>, peak_db: f64) -> Option<i64> {
    let srf = f64::from(sr);
    let n = x.len() as i64;
    if s <= 0 || s >= n {
        return None;
    }
    let mut pe = (s + samples(FM_PEAK_S, srf)).min(n);
    if let Some(m) = next_mid {
        pe = pe.min(m);
    }
    let pk = f64::from(max_abs(x, s, pe));
    if pk < 1e-4 {
        return None;
    }
    let mut lo = (s - samples(REACH_BACK_S, srf)).max(0);
    let mut from = s - samples(REACH_BACK_S + FM_FLOOR_S, srf);
    if let Some(m) = prev_mid {
        lo = lo.max(m);
        from = from.max(m);
    }
    // the floor window ends where the reach begins: `floor_before` skips FM_FLOOR_SKIP_S before the point it is given
    let floor = floor_before(x, s - samples(REACH_BACK_S - FM_FLOOR_SKIP_S, srf), from, srf);
    let thr = (pk * 10f64.powf(-peak_db / 20.0)).max(floor * 10f64.powf(FM_FLOOR_DB / 20.0));
    let gap = samples(FM_GAP_S, srf).max(1);
    match walk_foot(x, s, lo, thr, gap) {
        (foot, true) if foot < s && !has_separate_event(x, s, foot, srf) => Some(foot),
        _ => None,
    }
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
    match track_baseline_removed(x, sr) {
        Some(xc) => refine_backward_on(&xc, t0, sr, neighbors, win, peak_db),
        None => refine_backward_on(x, t0, sr, neighbors, win, peak_db),
    }
}

/// The reach of version 12 on a track whose baseline is removed already: [`RefineRule::Symmetric`] from the coarse
/// time, then again from [`BACK_S`] before the foot of the stroke that its answer lies on; the earlier answer stands.
/// `rise` and the steps are those of the run that gave the answer.
#[must_use]
pub(crate) fn refine_backward_on(
    x: &[f32],
    t0: f64,
    sr: u32,
    neighbors: &[f64],
    win: RefineWindow,
    peak_db: f64,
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
    let Some(foot) = stroke_foot(x, s, sr, prev.map(mid), next.map(mid), peak_db) else {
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
    // the second run reaches beyond the foot: what it passes must belong to the stroke as well
    let end = (second.t * srf).round() as i64;    if second.t < first.t && !has_separate_event(x, s, end.min(foot), srf) {
        second
    } else {
        first
    }
}
