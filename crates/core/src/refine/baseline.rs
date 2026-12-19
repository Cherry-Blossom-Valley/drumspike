//! Version 11 (#785): the baseline of the TRACK is removed before the rule reads levels.
//!
//! Every level of the walk (the floor of the 60 ms before the hit, the threshold 33 dB under the peak, the strict
//! foot) and of the steep edge is read from zero, as `|x|`. A line that stands off zero (a DC offset) or carries a mains
//! hum moves the thresholds, and a hit lands on another sample.
//!
//! A baseline is what is stationary over the track, not what lies before one hit. The first form of version 11 read it
//! from the 2.5 ms before each hit; on a real stem that stretch holds the tail of the hit before and the bleed of the
//! kit, which pass any test of significance and are signal, so a third of the kick hits moved on audio without any
//! offset (the verify of #785). This form estimates the baseline ONCE per track, from the quiet part of the track, and
//! only for two things that a track can have all along its length:
//!
//! - an offset: the median of the quiet samples of each block of [`BLOCK_S`];
//! - a mains hum: a narrow band at 50 or 60 Hz and its first [`HARMONICS`] harmonics, one sine and cosine pair each,
//!   fitted to the quiet samples of each block; the hum of the track is the median of the blocks (a stationary part is
//!   the same in every block, a stroke's body is not).
//!
//! The quiet part is the stretches of [`SUB_S`] whose peak is under the median peak of the track, once [`SETTLE`]
//! stretches before them were too: a stroke and the loud part of its tail are not quiet by definition, so no stroke is
//! read as a baseline and no filter runs over a stroke's low frequencies. A track so dense that it has no such stretch
//! has no estimate, and the placement is version 10's.
//!
//! A part counts only when it is larger than its own error: [`BASE_SIGMAS`] standard errors, the larger of the spread
//! of the block values and the spread of the quiet samples within a block. A stem without an offset and without hum
//! has neither; nothing is subtracted and the placement is version 10's, bit for bit.

use super::track::RefineRule;
use super::track::refine_rule_peak;
use super::{Refined, reference::RefineWindow};

/// The stretch over which the peak decides whether the line is quiet (seconds): one whole period of 50 Hz.
pub(crate) const SUB_S: f64 = 0.02;
/// The block over which an offset and a hum are estimated (seconds): long enough that a few quiet stretches fix them,
/// short enough that a slow drift of the offset is followed.
pub(crate) const BLOCK_S: f64 = 1.0;
/// The mains frequencies tried (Hz); the better fitting one is used.
pub(crate) const MAINS_HZ: [f64; 2] = [50.0, 60.0];
/// The harmonics of the mains frequency that are fitted (the first is the mains frequency itself).
pub(crate) const HARMONICS: usize = 4;
/// A part counts when it exceeds this many standard errors. A track has few parts to test (one offset, 8 hum values
/// for each of two frequencies), and 4 sigma lets 6 in 100000 tests of pure noise through.
pub(crate) const BASE_SIGMAS: f64 = 4.0;
/// The stretches under the limit that must come before a stretch for it to be quiet (100 ms).
pub(crate) const SETTLE: usize = 5;
/// A track needs this many estimated blocks to have a baseline: a shorter one has no stationary part to find.
pub(crate) const MIN_BLOCKS: usize = 4;
/// A block needs this many quiet samples to be estimated.
const MIN_QUIET: usize = 64;
/// The standard error of a median of normal values, in standard errors of their mean.
const MEDIAN_SE: f64 = 1.2533;

/// The hum of a track: the mains frequency and the cosine and sine amplitude of each harmonic.
#[derive(Clone, Copy)]
struct Hum {
    mains: f64,
    cs: [(f64, f64); HARMONICS],
}

/// The baseline of a track.
pub(crate) struct TrackBaseline {
    block: usize,
    sr: u32,
    /// The offset of each block, when the track has one.
    offsets: Option<Vec<f64>>,
    hum: Option<Hum>,
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        0.5 * (v[m - 1] + v[m])
    }
}

/// The standard error of the median of `v` (one value per block), from their own spread (1.4826 MAD); 0 for fewer
/// than two values.
fn spread_se(v: &[f64]) -> f64 {
    if v.len() < 2 {
        return 0.0;
    }
    let mut a = v.to_vec();
    let m = median(&mut a);
    let mut d: Vec<f64> = v.iter().map(|x| (x - m).abs()).collect();
    MEDIAN_SE * 1.4826 * median(&mut d) / (v.len() as f64).sqrt()
}

/// The angle (radians) of harmonic `h` of `f` Hz at sample `i`; the product is reduced in whole samples first, so that
/// the angle is exact over a long track.
fn angle(f: f64, h: usize, i: usize, sr: u32) -> f64 {
    let cycles = (f * h as f64 * i as f64) % f64::from(sr);
    2.0 * std::f64::consts::PI * cycles / f64::from(sr)
}

/// The quiet mask per stretch of [`SUB_S`]: true where the peak of the stretch is at or under the median peak.
fn quiet_stretches(x: &[f32], sub: usize) -> Vec<bool> {
    let peaks: Vec<f64> = x
        .chunks(sub)
        .map(|c| c.iter().fold(0.0f64, |m, v| m.max(f64::from(v.abs()))))
        .collect();
    let mut sorted = peaks.clone();
    let lim = median(&mut sorted);
    // a stretch is quiet when it AND the SETTLE stretches before it are under the limit: the body of a stroke does not
    // end where its peak first falls under the limit
    let mut run = 0usize;
    peaks
        .iter()
        .map(|&p| {
            run = if p <= lim { run + 1 } else { 0 };
            run > SETTLE
        })
        .collect()
}

/// A block without an estimate takes the nearest one before it (the first block, the first one after it); the median
/// of three neighbours then keeps one block with a loud tail from deciding its own offset.
fn smooth(v: &[f64]) -> Vec<f64> {
    let mut filled = v.to_vec();
    let first = filled.iter().copied().find(|o| !o.is_nan()).unwrap_or(0.0);
    let mut last = first;
    for o in &mut filled {
        if o.is_nan() {
            *o = last;
        } else {
            last = *o;
        }
    }
    (0..filled.len())
        .map(|k| {
            let mut w: Vec<f64> = filled[k.saturating_sub(1)..(k + 2).min(filled.len())].to_vec();
            median(&mut w)
        })
        .collect()
}

impl TrackBaseline {
    /// The baseline of the track, or `None` when it has no offset and no hum that exceeds its error.
    pub(crate) fn estimate(x: &[f32], sr: u32) -> Option<TrackBaseline> {
        let srf = f64::from(sr);
        let sub = ((SUB_S * srf).round() as usize).max(1);
        let block = ((BLOCK_S * srf).round() as usize).max(sub);
        if x.len() < block / 2 {
            return None;
        }
        let quiet = quiet_stretches(x, sub);
        let q = |i: usize| quiet[i / sub];
        let blocks = x.len().div_ceil(block);
        let range = |k: usize| (k * block, ((k + 1) * block).min(x.len()));
        // the offsets: the median of the quiet samples of each block
        let mut raw = vec![f64::NAN; blocks];
        for (k, o) in raw.iter_mut().enumerate() {
            let (a, b) = range(k);
            let mut v: Vec<f64> = (a..b).filter(|&i| q(i)).map(|i| f64::from(x[i])).collect();
            if v.len() >= MIN_QUIET {
                *o = median(&mut v);
            }
        }
        let mut valid: Vec<f64> = raw.iter().copied().filter(|o| !o.is_nan()).collect();
        // stationary over the track: a part that is the same in every block can only be told from a stroke's body when
        // there are blocks enough to compare
        if valid.len() < MIN_BLOCKS {
            return None;
        }
        let offsets = smooth(&raw);
        // the spread of the quiet samples around the offset of their block: the error of one block's value
        let (mut ss, mut nq) = (0.0f64, 0usize);
        for (i, &v) in x.iter().enumerate() {
            if q(i) {
                let d = f64::from(v) - offsets[i / block];
                ss += d * d;
                nq += 1;
            }
        }
        let sd = (ss / nq.max(1) as f64).sqrt();
        let per_block = nq as f64 / blocks as f64;
        let level = median(&mut valid);
        let se = spread_se(&valid).max(MEDIAN_SE * sd / (valid.len() as f64 * per_block).sqrt());
        let has_offset = level != 0.0 && level.abs() > BASE_SIGMAS * se;
        let off = |k: usize| if has_offset { offsets[k] } else { 0.0 };
        // the hum: per block, the amplitudes of the sine and cosine of each harmonic over the quiet samples
        let mut best: Option<(f64, Hum)> = None;
        for mains in MAINS_HZ {
            let mut by_block: Vec<[(f64, f64); HARMONICS]> = Vec::new();
            for k in 0..blocks {
                let (a, b) = range(k);
                let mut acc = [(0.0f64, 0.0f64); HARMONICS];
                let mut n = 0usize;
                for i in (a..b).filter(|&i| q(i)) {
                    let d = f64::from(x[i]) - off(k);
                    n += 1;
                    for (h, s) in acc.iter_mut().enumerate() {
                        let (sn, cs) = angle(mains, h + 1, i, sr).sin_cos();
                        s.0 += d * cs;
                        s.1 += d * sn;
                    }
                }
                if n >= MIN_QUIET {
                    by_block.push(acc.map(|(c, s)| (2.0 * c / n as f64, 2.0 * s / n as f64)));
                }
            }
            if by_block.len() < MIN_BLOCKS {
                continue;
            }
            // the error of one block's amplitude: the quiet spread over the root of the samples (2/n for a fit)
            let within = MEDIAN_SE * sd * (2.0 / (by_block.len() as f64 * per_block)).sqrt();
            let mut cs = [(0.0, 0.0); HARMONICS];
            let mut worst = 0.0f64;
            for h in 0..HARMONICS {
                let c: Vec<f64> = by_block.iter().map(|b| b[h].0).collect();
                let s: Vec<f64> = by_block.iter().map(|b| b[h].1).collect();
                let (mc, ms) = (median(&mut c.clone()), median(&mut s.clone()));
                cs[h] = (mc, ms);
                for (m, v) in [(mc, &c), (ms, &s)] {
                    let se = spread_se(v).max(within);
                    if m != 0.0 {
                        worst = worst.max(m.abs() / se.max(f64::MIN_POSITIVE));
                    }
                }
            }
            if best.as_ref().is_none_or(|b| worst > b.0) {
                best = Some((worst, Hum { mains, cs }));
            }
        }
        let hum = best.filter(|b| b.0 > BASE_SIGMAS).map(|b| b.1);
        if !has_offset && hum.is_none() {
            return None;
        }
        Some(TrackBaseline {
            block,
            sr,
            offsets: has_offset.then_some(offsets),
            hum,
        })
    }

    /// The corrected copy of the track: the offset and the hum subtracted.
    pub(crate) fn remove(&self, x: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(x.len());
        for (k, c) in x.chunks(self.block).enumerate() {
            let offset = self.offsets.as_ref().map_or(0.0, |o| o[k]);
            for (j, &v) in c.iter().enumerate() {
                let mut base = offset;
                if let Some(hum) = &self.hum {
                    let i = k * self.block + j;
                    for (h, &(a, b)) in hum.cs.iter().enumerate() {
                        let (s, co) = angle(hum.mains, h + 1, i, self.sr).sin_cos();
                        base += a * co + b * s;
                    }
                }
                out.push((f64::from(v) - base) as f32);
            }
        }
        out
    }
}

/// The track with its offset and its hum removed, or `None` when it has neither (the track is then used as it is).
#[must_use]
pub fn track_baseline_removed(x: &[f32], sr: u32) -> Option<Vec<f32>> {
    BASELINE_RUNS.with(|c| c.set(c.get() + 1));
    TrackBaseline::estimate(x, sr).map(|b| b.remove(x))
}

thread_local! {
    static BASELINE_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many whole-track baseline estimates the calling thread has run (#789): the counter that the tests of "one
/// baseline per track" read. An estimate costs seconds on a real track; a hit must never start one.
#[must_use]
pub fn baseline_runs() -> usize {
    BASELINE_RUNS.with(std::cell::Cell::get)
}

type Corrected = (u64, usize, u32, Option<std::sync::Arc<[f32]>>);

/// The corrected tracks of the last calls, keyed by the content of the track: a caller that places one hit per call
/// (Learn This) gets the estimate of an earlier call for the same audio.
/// The cache lives on the calling thread: a caller that places hits one by one does so on one thread, and a call on
/// another thread only estimates again (never a wrong answer).
const CORRECTED_KEPT: usize = 2;
thread_local! {
    static CORRECTED: std::cell::RefCell<Vec<Corrected>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The track with its baseline removed, or `None` when it has none: ONE estimate per track (#789). Every caller that
/// places more than one hit (the analysis, `parity refine`, the flam second strokes, the snap of added hits) takes the
/// corrected track here once and places each hit with the `..._on` entry that takes it; a caller that places one hit
/// per call gets the estimate of the earlier call for the same audio.
#[must_use]
pub fn corrected_track(x: &[f32], sr: u32) -> Option<std::sync::Arc<[f32]>> {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for v in x {
        h.write_u32(v.to_bits());
    }
    let key = (h.finish(), x.len(), sr);
    if let Some(hit) = CORRECTED.with(|c| {
        c.borrow()
            .iter()
            .find(|e| (e.0, e.1, e.2) == key)
            .map(|e| e.3.clone())
    }) {
        return hit;
    }
    let r: Option<std::sync::Arc<[f32]>> = track_baseline_removed(x, sr).map(Into::into);
    CORRECTED.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= CORRECTED_KEPT {
            c.remove(0);
        }
        c.push((key.0, key.1, key.2, r.clone()));
    });
    r
}

/// Version 11 (#785, [`RefineRule::Baseline`]) for one hit: version 10 on the track with its baseline removed. The
/// estimate reads the whole of `x`; a track-wide caller removes the baseline once and places every hit with version 10
/// (`refine_hits`).
#[must_use]
pub(crate) fn refine_baseline(
    x: &[f32],
    t0: f64,
    sr: u32,
    neighbors: &[f64],
    win: RefineWindow,
    peak_db: f64,
) -> Refined {
    match corrected_track(x, sr) {
        Some(xc) => refine_rule_peak(&xc, t0, sr, neighbors, win, RefineRule::Symmetric, peak_db),
        None => refine_rule_peak(x, t0, sr, neighbors, win, RefineRule::Symmetric, peak_db),
    }
}
