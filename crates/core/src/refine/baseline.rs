//! Version 11 (#785): the local baseline is removed before the rule reads levels.
//!
//! Every level of the walk (the floor of the 60 ms before the hit, the threshold 33 dB under the peak, the strict
//! foot) and of the steep edge is read from zero, as `|x|`. A line that stands off zero (a DC offset) or drifts (hum,
//! a slow wave) therefore moves the thresholds, and a hit lands on another sample. Version 11 first places the hit as
//! version 10 does, takes that placement as the anchor of the stroke's start, estimates the baseline from the line
//! BEFORE the anchor, subtracts it, and runs version 10 again on the corrected copy.
//!
//! Where the baseline is estimated, and why that window holds no part of the stroke:
//!
//! - From [`BASE_WINDOW_S`] to [`BASE_SKIP_S`] before the anchor (2.5 ms to 0.5 ms). The anchor is the foot that the
//!   version 10 walk found. The walk ends on a gap of at least `FM_GAP_S` (0.5 ms) under its threshold, 33 dB under
//!   the peak, so by the rule's own definition the stretch just before the anchor is the line, and the window stops
//!   that gap short of it. A median moves only when more than half of the window is stroke; a swing that wide would
//!   have moved the anchor.
//! - The baseline there is the Theil-Sen line of the window (the median of the slopes of all pairs, the median of what
//!   is left): robust to a flicker, exact under a polarity flip, and a line, so that hum, a slow wave and an offset
//!   are all one model.
//! - After the anchor the baseline stays at its value at the anchor. The stroke is large there and the line must not
//!   run on into it. No filter runs over the stroke: a kick's low-frequency attack at and after the anchor is not
//!   touched, only the line's level and slope before it.
//! - Before the window, over the stretch the floor reads, the baseline is the median of each 1 ms block. That stretch
//!   is the line (it ends 2.5 ms before the anchor), so the median of a block is its offset.
//! - The baseline counts only when it is larger than its own error: its largest value over the window and at the
//!   anchor must exceed [`BASE_SIGMAS`] standard errors of the fit (from the median absolute deviation of the window).
//!   A line of white noise, or of zeros, has no baseline; the placement then is version 10's, to the sample.

use super::Refined;
use super::edge::line_level;
use super::reference::RefineWindow;
use super::track::RefineRule;
use super::track::refine_rule_peak;
use super::walk::samples;

/// The region of the track that is corrected and re-placed (seconds either side of the coarse time): the floor of the
/// walk reads 60 ms back, the walk 10 ms, the peak window 5 ms forward.
pub(crate) const BASE_REGION_S: f64 = 0.1;
/// The baseline window ends this long before the anchor: `FM_GAP_S`, the gap the walk requires under its threshold.
pub(crate) const BASE_SKIP_S: f64 = super::walk::FM_GAP_S;
/// The baseline window begins this long before the anchor (seconds).
pub(crate) const BASE_WINDOW_S: f64 = 0.0025;
/// The block of the baseline before the window (seconds).
pub(crate) const BASE_BLOCK_S: f64 = 0.001;
/// The baseline counts when it exceeds this many standard errors. A track has thousands of hits and the test reads two
/// values per hit, so the false alarm of a pure-noise line has to be rare: 3 sigma lets 3 in 1000 tests through (one
/// of 40 synthetic noise hits did and moved by 2 samples), 4 sigma 6 in 100000.
pub(crate) const BASE_SIGMAS: f64 = 4.0;

/// The baseline of the line before the anchor.
struct Baseline {
    /// Samples before this index use the block medians.
    w_lo: i64,
    /// The anchor.
    h: i64,
    /// The level at the window's centre `c`, and the slope per sample.
    level: f64,
    c: f64,
    slope: f64,
    /// The block medians before the window: (first sample, end, level).
    blocks: Vec<(i64, i64, f64)>,
}

impl Baseline {
    /// The baseline before the anchor `h`, or `None` where the window is not all on the track or the baseline does not
    /// exceed its own error.
    fn estimate(x: &[f32], a: i64, h: i64, srf: f64) -> Option<Baseline> {
        let w_lo = h - samples(BASE_WINDOW_S, srf);
        let w_hi = h - samples(BASE_SKIP_S, srf);
        if w_lo < a || w_hi - w_lo < 8 {
            return None;
        }
        let med = |from: i64, to: i64| {
            let mut v: Vec<f64> = (from..to).map(|i| f64::from(x[i as usize])).collect();
            line_level(&mut v, true)
        };
        let win: Vec<f64> = (w_lo..w_hi).map(|i| f64::from(x[i as usize])).collect();
        let mut slopes = Vec::with_capacity(win.len() * (win.len() - 1) / 2);
        for i in 0..win.len() {
            for j in i + 1..win.len() {
                slopes.push((win[j] - win[i]) / (j - i) as f64);
            }
        }
        let slope = line_level(&mut slopes, true);
        let c = (w_lo + w_hi - 1) as f64 / 2.0;
        let mut rest: Vec<f64> = win
            .iter()
            .enumerate()
            .map(|(i, v)| v - slope * ((w_lo + i as i64) as f64 - c))
            .collect();
        let level = line_level(&mut rest, true);
        // the error of the fit: the spread of what is left (1.4826 MAD), as the standard error of a level and of a
        // slope over `n` samples, taken out to the anchor
        let mut dev: Vec<f64> = rest.iter().map(|r| (r - level).abs()).collect();
        let sigma = 1.4826 * line_level(&mut dev, true);
        let n = win.len() as f64;
        let reach = h as f64 - c;
        let se = sigma * (1.0 / n + 12.0 * reach * reach / (n * n * n)).sqrt();
        let at_anchor = level + slope * reach;
        if level.abs().max(at_anchor.abs()) <= BASE_SIGMAS * se {
            return None;
        }
        let b = samples(BASE_BLOCK_S, srf).max(1);
        let mut blocks = Vec::new();
        let mut end = w_lo;
        while end > a {
            let from = (end - b).max(a);
            blocks.push((from, end, med(from, end)));
            end = from;
        }
        Some(Baseline {
            w_lo,
            h,
            level,
            c,
            slope,
            blocks,
        })
    }

    /// The corrected copy of `x[a..b]`.
    fn remove(&self, x: &[f32], a: i64, b: i64) -> Vec<f32> {
        let at_anchor = self.level + self.slope * (self.h as f64 - self.c);
        let mut out = Vec::with_capacity((b - a) as usize);
        for j in a..b {
            let base = if j >= self.h {
                at_anchor
            } else if j >= self.w_lo {
                self.level + self.slope * (j as f64 - self.c)
            } else {
                self.blocks
                    .iter()
                    .find(|&&(from, end, _)| j >= from && j < end)
                    .map_or(0.0, |&(_, _, m)| m)
            };
            out.push((f64::from(x[j as usize]) - base) as f32);
        }
        out
    }
}

/// Version 11 (#785, [`RefineRule::Baseline`]): version 10 on the signal with its local baseline removed. A hit whose
/// baseline cannot be estimated, or does not exceed its error, keeps its version 10 placement.
#[must_use]
pub(crate) fn refine_baseline(
    x: &[f32],
    t0: f64,
    sr: u32,
    neighbors: &[f64],
    win: RefineWindow,
    peak_db: f64,
) -> Refined {
    let first = refine_rule_peak(x, t0, sr, neighbors, win, RefineRule::Symmetric, peak_db);
    let srf = f64::from(sr);
    let n = x.len() as i64;
    let centre = (t0 * srf).round() as i64;
    let a = (centre - samples(BASE_REGION_S, srf)).max(0);
    let b = (centre + samples(BASE_REGION_S, srf)).min(n);
    let h = (first.t * srf).round() as i64;
    if h <= a || h >= b {
        return first;
    }
    let Some(base) = Baseline::estimate(x, a, h, srf) else {
        return first;
    };
    let xc = base.remove(x, a, b);
    let shift = a as f64 / srf;
    let nb: Vec<f64> = neighbors.iter().map(|t| t - shift).collect();
    let second = refine_rule_peak(&xc, t0 - shift, sr, &nb, win, RefineRule::Symmetric, peak_db);
    Refined {
        t: second.t + shift,
        ..second
    }
}
