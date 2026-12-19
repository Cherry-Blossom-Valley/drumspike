//! The kick-out doubt rule (#816): an outer kick hit that a tom explains gets a doubt mark.
//!
//! # Cause
//!
//! A tom stroke reaches the outer kick mic. A detector lists it there as a kick hit, but the inner kick mic of the same
//! drum, which hears the beater, has no hit at that time.
//!
//! # The rule (principle, no removal)
//!
//! An outer kick hit is doubtful when two things hold:
//!
//! 1. no inner kick mic of the same drum has a hit within [`INNER_MATCH_MS`] of it (a real kick stroke reaches both
//!    mics, soft or loud), and
//! 2. a tom hit in the output lies within [`TOM_NEAR_MS`] of it (a tom explains the hit).
//!
//! A kick and a tom together have the kick hit on both mics: rule 1 fails and the hit is not marked. With no inner mic
//! the rule says nothing. The rule reads hit times only, no signal level.
//!
//! The rule marks; it removes nothing and changes no time or velocity. Only a hit that is in the output and that the
//! caller allows (`target`: not edited by hand) is marked.
//!
//! # The limits
//!
//! Both windows come from the generated cases of `tests.rs` and `docs/measure/kick-out.md`. The coordinator's check of
//! one internal session gave the same 8 outer-only hits at 10, 20 and 30 ms, so the match window is not a sharp limit.

/// A hit of the inner mic within this time (ms) of an outer hit is the same kick stroke.
pub const INNER_MATCH_MS: f64 = 20.0;

/// A tom hit within this time (ms) of an outer hit explains it.
pub const TOM_NEAR_MS: f64 = 20.0;

/// The outer kick mic of the rule.
#[derive(Debug, Clone)]
pub struct OuterMic<'a> {
    /// The hit times (s), one entry per hit.
    pub times: &'a [f64],
    /// Per hit: it is in the output (not cut, not marked as bleed). Only these hits are marked.
    pub output: &'a [bool],
    /// Per hit: the rule may mark it (an edited hit stays).
    pub target: &'a [bool],
}

/// True when some time of the sorted `sorted` lies within `ms` of `t`.
fn has_near(sorted: &[f64], t: f64, ms: f64) -> bool {
    let w = ms / 1000.0;
    let i = sorted.partition_point(|&x| x < t - w);
    sorted.get(i).is_some_and(|&x| x <= t + w)
}

fn sorted_union(lists: &[&[f64]]) -> Vec<f64> {
    let mut v: Vec<f64> = lists.iter().flat_map(|l| l.iter().copied()).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// The doubt marks of the outer hits, one per hit. `inner`: the hit times of every inner kick mic of the same drum
/// (every listed hit, also a cut one: a soft real kick must not lose its partner to the loudness cut). `toms`: the
/// output hit times of every tom close mic. `inner_ms` and `tom_ms` are [`INNER_MATCH_MS`] and [`TOM_NEAR_MS`] in the
/// product; the cases of the report sweep them.
#[must_use]
pub fn kick_out_doubts_at(
    outer: &OuterMic,
    inner: &[&[f64]],
    toms: &[&[f64]],
    inner_ms: f64,
    tom_ms: f64,
) -> Vec<bool> {
    let n = outer.times.len();
    if inner.is_empty() {
        return vec![false; n];
    }
    let (inner, toms) = (sorted_union(inner), sorted_union(toms));
    (0..n)
        .map(|j| {
            let t = outer.times[j];
            outer.output[j] && outer.target[j] && !has_near(&inner, t, inner_ms) && has_near(&toms, t, tom_ms)
        })
        .collect()
}

/// [`kick_out_doubts_at`] with [`INNER_MATCH_MS`] and [`TOM_NEAR_MS`].
#[must_use]
pub fn kick_out_doubts(outer: &OuterMic, inner: &[&[f64]], toms: &[&[f64]]) -> Vec<bool> {
    kick_out_doubts_at(outer, inner, toms, INNER_MATCH_MS, TOM_NEAR_MS)
}

#[cfg(test)]
mod tests;
