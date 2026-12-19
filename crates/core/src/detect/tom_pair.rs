//! The tom pair doubt rule (#777 part A): a hit on one mic of a shared tom pair that the partner mic explains gets a
//! doubt mark.
//!
//! # Cause
//!
//! Two tom mics that [`super::tom_bleed::tom_bleed`] counts as one drum (a shared pair, `TomBleed::merged`) never
//! explain each other, so the weaker copy of one stroke stays a normal hit on the second mic.
//!
//! # The rule (principle, no removal)
//!
//! The level of a hit on a mic is the peak of the mic in the [`LEVEL_WINDOW_MS`] from the hit time, relative to the
//! median of that peak over the strong hits of the same mic ([`super::tom_bleed::strong_hits`]). The margin of a hit
//! against a partner mic is its relative level minus the relative level of the partner mic at the same time. When the
//! margin is [`PAIR_DOMINANCE_DB`] or more under zero, the partner is clearly dominant and the hit is doubtful. A
//! hit on both mics with a close margin (a real double stroke) is not.
//!
//! The rule marks; it removes nothing and changes no time or velocity. Only a hit that is in the output and that the
//! caller allows (`target`: not edited by hand) is marked. A mic with fewer than
//! [`TomBleedParams::min_hits`] strong hits has no median: it is neither marked nor used as a partner.
//!
//! # The limit
//!
//! [`PAIR_DOMINANCE_DB`] comes from generated cases (`tests.rs`, `docs/measure/tom-pair.md`): bleed copies at 6 to 30
//! dB, soft real strokes under a loud stroke on the partner, double strokes within 3 ms and rolls. Its error on both
//! sides is in the report.

use super::tom_bleed::{TomBleedParams, strong_hits};
use crate::dsp::{amp_db_max, median, ms_to_samples};

/// The window from the hit time over which the level of a hit is the peak (ms).
pub const LEVEL_WINDOW_MS: f64 = 20.0;

/// The limit of the rule (dB): a hit is doubtful when the partner mic is this far or farther above it, each level
/// against the strong-hit median of its own mic. Taken from the generated cases of `docs/measure/tom-pair.md`; no
/// number of a real session went into it.
pub const PAIR_DOMINANCE_DB: f64 = 10.0;

/// One tom close mic of the doubt rule.
#[derive(Debug, Clone)]
pub struct DoubtMic<'a> {
    /// The mono signal at the session rate.
    pub signal: &'a [f32],
    /// The hit times (s), one entry per hit.
    pub times: &'a [f64],
    /// Per hit: it is in the output (not cut, not marked as bleed). Only these hits give the median.
    pub output: &'a [bool],
    /// Per hit: the rule may mark it (an edited hit stays).
    pub target: &'a [bool],
}

/// The peak level (dBFS) of `x` in [`LEVEL_WINDOW_MS`] from the sample `at`; -180 for an empty window.
fn window_db(x: &[f32], at: i64, len: usize) -> f64 {
    let i0 = at.max(0) as usize;
    let i1 = (i0 + len).min(x.len());
    if i1 <= i0 {
        return -180.0;
    }
    let peak = x[i0..i1].iter().fold(0.0f64, |m, &v| m.max(f64::from(v).abs()));
    amp_db_max(peak, 1e-9)
}

/// The sample of a hit time.
fn sample_of(t: f64, sr: u32) -> i64 {
    (t * f64::from(sr)).round() as i64
}

/// The strong-hit median of a mic's window level (dBFS) over its output hits; `None` with fewer than
/// `p.min_hits` strong hits.
fn mic_median(m: &DoubtMic, sr: u32, p: &TomBleedParams) -> Option<f64> {
    let idx: Vec<usize> = (0..m.times.len()).filter(|&j| m.output[j]).collect();
    let at: Vec<i64> = idx.iter().map(|&j| sample_of(m.times[j], sr)).collect();
    let sw = (
        ms_to_samples(p.strong_window_ms.0, sr),
        ms_to_samples(p.strong_window_ms.1, sr),
    );
    let strong = strong_hits(m.signal, &at, sw, p.strong_db);
    if strong.len() < p.min_hits.max(1) {
        return None;
    }
    let len = ms_to_samples(LEVEL_WINDOW_MS, sr).max(1) as usize;
    let mut v: Vec<f64> = strong.iter().map(|&k| window_db(m.signal, at[k], len)).collect();
    median(&mut v)
}

/// The doubt marks of the shared `pairs` (indices into `mics`, either order): per mic, per hit, whether the rule marks
/// it. `limit_db` is [`PAIR_DOMINANCE_DB`] in the product; the cases of the report sweep it.
#[must_use]
pub fn pair_doubts_at(
    mics: &[DoubtMic],
    pairs: &[(usize, usize)],
    sr: u32,
    p: &TomBleedParams,
    limit_db: f64,
) -> Vec<Vec<bool>> {
    let mut marks: Vec<Vec<bool>> = mics.iter().map(|m| vec![false; m.times.len()]).collect();
    if sr == 0 {
        return marks;
    }
    let med: Vec<Option<f64>> = mics.iter().map(|m| mic_median(m, sr, p)).collect();
    let len = ms_to_samples(LEVEL_WINDOW_MS, sr).max(1) as usize;
    for &(a, b) in pairs {
        for (own, partner) in [(a, b), (b, a)] {
            let (Some(mo), Some(mp)) = (med[own], med[partner]) else {
                continue;
            };
            let m = &mics[own];
            for j in (0..m.times.len()).filter(|&j| m.output[j] && m.target[j]) {
                let at = sample_of(m.times[j], sr);
                let rel_own = window_db(m.signal, at, len) - mo;
                let rel_partner = window_db(mics[partner].signal, at, len) - mp;
                if rel_own - rel_partner <= -limit_db {
                    marks[own][j] = true;
                }
            }
        }
    }
    marks
}

/// [`pair_doubts_at`] with [`PAIR_DOMINANCE_DB`].
#[must_use]
pub fn pair_doubts(mics: &[DoubtMic], pairs: &[(usize, usize)], sr: u32, p: &TomBleedParams) -> Vec<Vec<bool>> {
    pair_doubts_at(mics, pairs, sr, p, PAIR_DOMINANCE_DB)
}

#[cfg(test)]
mod tests;
