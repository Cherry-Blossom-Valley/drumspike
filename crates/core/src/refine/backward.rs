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
//! The result is the earlier of the two answers: this rule never moves a hit later than version 10 does. For a hit
//! whose coarse time was typical the foot is the answer of version 10 itself and the second run gives it again.

use super::Refined;
use super::max_abs;
use super::reference::RefineWindow;
use super::track::{RefineRule, refine_rule_peak};
use super::walk::{FM_FLOOR_DB, FM_FLOOR_S, FM_FLOOR_SKIP_S, FM_GAP_S, FM_PEAK_S, floor_before, samples, walk_foot};
use crate::pyops::py_int;

/// How far before the foot of the stroke the second run of version 10 starts (seconds). The measured earliness of the
/// detector's own coarse time on generated strokes is 5.1 to 15.6 ms (median 10.9 ms; `docs/measure/placement-v12.md`).
pub(crate) const BACK_S: f64 = 0.010;

/// How far back from the answer of the first run the walk to the foot reaches (seconds): a coarse time up to this
/// much later than the stroke's start still gives the stroke's own foot. Version 10's walk reaches 10 ms.
pub(crate) const REACH_BACK_S: f64 = 0.040;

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
        (foot, true) if foot < s => Some(foot),
        _ => None,
    }
}

/// Version 12: [`RefineRule::Symmetric`] from the coarse time, then again from [`BACK_S`] before the foot of the stroke
/// that its answer lies on; the earlier answer stands. `rise` and the steps are those of the run that gave the answer.
#[must_use]
pub(crate) fn refine_backward(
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
    if second.t < first.t { second } else { first }
}
