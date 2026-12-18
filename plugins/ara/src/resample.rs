//! Band-limited sample rate conversion for the playback renderer (#666). A source whose rate differs from the
//! session rate is converted once, off the audio thread, into a new buffer at the session rate; the audio thread
//! then reads it like a source at the session rate. The design is in `docs/design/daw-plugin/m666-render-rate.md`.
//!
//! The method is a Kaiser-windowed sinc, evaluated per output sample from a polyphase table. The filter is
//! symmetric and the kernel is centred on the exact input position of each output sample, so the conversion has
//! no delay: output sample `n` is the signal at input time `n * rin / rout`. The cutoff is 0.96 of the lower
//! Nyquist frequency; at a lower output rate it removes what the new rate cannot hold before the samples are
//! picked. Outside the source the signal is zero.

/// Zero crossings of the sinc on each side of the centre, counted at the cutoff.
const CROSSINGS: f64 = 40.0;
/// Kaiser beta: about 90 dB of stop band attenuation.
const BETA: f64 = 9.0;
/// Cutoff as a part of the lower Nyquist frequency.
const CUTOFF: f64 = 0.96;
/// Most phases of an exact table; a ratio with more phases uses [`APPROX_PHASES`] and linear interpolation.
const MAX_EXACT_PHASES: u64 = 4096;
const APPROX_PHASES: usize = 2048;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Modified Bessel function of order 0 (power series).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0f64, 1.0f64);
    let q = x * x / 4.0;
    for k in 1..60 {
        term *= q / (f64::from(k) * f64::from(k));
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// The filter weights of one phase: `2 * half` taps for the input samples `i0 - half + 1 ..= i0 + half` when the
/// output sample lies `frac` (0 <= frac < 1) after sample `i0`. `g` is the cutoff in cycles per input sample times 2.
fn weights(frac: f64, half: usize, g: f64, i0b: f64) -> Vec<f64> {
    let mut w: Vec<f64> = (0..2 * half)
        .map(|k| {
            let t = frac + (half as f64 - 1.0) - k as f64;
            let x = std::f64::consts::PI * g * t;
            let s = if x.abs() < 1e-12 { 1.0 } else { x.sin() / x };
            let u = t / half as f64;
            let win = if u.abs() >= 1.0 {
                0.0
            } else {
                bessel_i0(BETA * (1.0 - u * u).sqrt()) / i0b
            };
            g * s * win
        })
        .collect();
    let sum: f64 = w.iter().sum();
    if sum.abs() > 1e-12 {
        for v in &mut w {
            *v /= sum; // the gain at 0 Hz is exactly 1 in every phase
        }
    }
    w
}

/// The number of samples [`convert`] makes from `n` samples.
pub fn out_len(n: usize, rin: f64, rout: f64) -> usize {
    (n as f64 * rout / rin).round() as usize
}

/// Convert `src` from `rin` to `rout` Hz. Allocates; never call it from the audio thread. Returns a copy when the
/// rates are equal, and an empty vector for a rate that is not a finite positive number.
pub fn convert(src: &[f32], rin: f64, rout: f64) -> Vec<f32> {
    if !(rin.is_finite() && rout.is_finite() && rin > 0.0 && rout > 0.0) {
        return Vec::new();
    }
    if (rin - rout).abs() < 1e-9 {
        return src.to_vec();
    }
    let n_out = out_len(src.len(), rin, rout);
    let g = CUTOFF * (rout / rin).min(1.0);
    let half = (CROSSINGS / g).ceil() as usize;
    let i0b = bessel_i0(BETA);
    // exact rational positions when both rates are whole numbers with a small reduced ratio
    let whole = |r: f64| (r - r.round()).abs() < 1e-9 && r >= 1.0;
    let exact = if whole(rin) && whole(rout) {
        let (ri, ro) = (rin.round() as u64, rout.round() as u64);
        let d = gcd(ri, ro);
        let (m, l) = (ri / d, ro / d); // output n is at input n * m / l
        (l <= MAX_EXACT_PHASES).then_some((m, l))
    } else {
        None
    };
    let rows = match exact {
        Some((_, l)) => l as usize,
        None => APPROX_PHASES + 1,
    };
    let table: Vec<Vec<f64>> = (0..rows)
        .map(|p| {
            let frac = match exact {
                Some((_, l)) => p as f64 / l as f64,
                None => p as f64 / APPROX_PHASES as f64,
            };
            weights(frac, half, g, i0b)
        })
        .collect();
    let len = src.len() as i64;
    let mut out = Vec::with_capacity(n_out);
    let dot = |w: &[f64], i0: i64| -> f64 {
        let first = i0 - half as i64 + 1;
        if first >= 0 && first + 2 * half as i64 <= len {
            src[first as usize..first as usize + 2 * half]
                .iter()
                .zip(w)
                .map(|(s, w)| f64::from(*s) * w)
                .sum()
        } else {
            let mut acc = 0.0;
            for (k, w) in w.iter().enumerate() {
                let j = first + k as i64;
                if j >= 0 && j < len {
                    acc += f64::from(src[j as usize]) * w;
                }
            }
            acc
        }
    };
    for n in 0..n_out as u64 {
        let v = match exact {
            Some((m, l)) => {
                let num = n * m;
                dot(&table[(num % l) as usize], (num / l) as i64)
            }
            None => {
                let pos = n as f64 * rin / rout;
                let i0 = pos.floor();
                let f = (pos - i0) * APPROX_PHASES as f64;
                let p = (f.floor() as usize).min(APPROX_PHASES - 1);
                let a = f - p as f64;
                let (w0, w1) = (&table[p], &table[p + 1]);
                (1.0 - a) * dot(w0, i0 as i64) + a * dot(w1, i0 as i64)
            }
        };
        out.push(v as f32);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: f64, hz: f64, amp: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (amp * (2.0 * std::f64::consts::PI * hz * i as f64 / rate).sin()) as f32)
            .collect()
    }

    /// RMS of the middle of a signal (the edges hold the filter ramp).
    fn rms_mid(x: &[f32]) -> f64 {
        let a = x.len() / 4;
        let b = x.len() - a;
        (x[a..b].iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / (b - a) as f64).sqrt()
    }

    fn db(r: f64) -> f64 {
        20.0 * r.log10()
    }

    #[test]
    fn equal_rates_copy_the_samples() {
        let x = tone(48_000.0, 1000.0, 0.5, 1000);
        assert_eq!(convert(&x, 48_000.0, 48_000.0), x);
    }

    #[test]
    fn the_length_follows_the_ratio() {
        assert_eq!(convert(&vec![0.0; 96_000], 96_000.0, 48_000.0).len(), 48_000);
        assert_eq!(convert(&vec![0.0; 44_100], 44_100.0, 48_000.0).len(), 48_000);
        assert_eq!(convert(&vec![0.0; 48_000], 48_000.0, 44_100.0).len(), 44_100);
        assert!(convert(&[1.0], 0.0, 48_000.0).is_empty());
    }

    #[test]
    fn a_tone_keeps_its_level_and_phase() {
        for (rin, rout) in [
            (96_000.0, 48_000.0),
            (44_100.0, 48_000.0),
            (48_000.0, 44_100.0),
            (48_000.0, 96_000.0),
        ] {
            let x = tone(rin, 1000.0, 0.5, rin as usize);
            let y = convert(&x, rin, rout);
            let want = tone(rout, 1000.0, 0.5, y.len());
            let err = (rms_mid(&y) / rms_mid(&want)).log10() * 20.0;
            assert!(err.abs() < 0.01, "{rin} -> {rout}: level {err} dB");
            // no delay: the samples follow the sine itself
            let a = y.len() / 4;
            let worst = (a..y.len() - a).map(|i| (y[i] - want[i]).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{rin} -> {rout}: worst difference {worst}");
        }
    }

    #[test]
    fn content_above_the_new_nyquist_frequency_is_removed() {
        // 30 kHz at 96 kHz would fold to 18 kHz at 48 kHz without a filter
        let x = tone(96_000.0, 30_000.0, 0.5, 96_000);
        let y = convert(&x, 96_000.0, 48_000.0);
        assert!(db(rms_mid(&y) / (0.5 / 2f64.sqrt())) < -80.0);
        // a tone of 20 kHz in the pass band stays
        let x = tone(96_000.0, 20_000.0, 0.5, 96_000);
        let y = convert(&x, 96_000.0, 48_000.0);
        assert!(db(rms_mid(&y) / (0.5 / 2f64.sqrt())).abs() < 0.05);
    }

    #[test]
    fn a_rate_that_is_not_a_small_ratio_uses_the_interpolated_table() {
        let x = tone(44_100.0, 1000.0, 0.5, 44_100);
        let y = convert(&x, 44_100.0, 47_952.5);
        let want = tone(47_952.5, 1000.0, 0.5, y.len());
        let a = y.len() / 4;
        let worst = (a..y.len() - a).map(|i| (y[i] - want[i]).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-3, "worst difference {worst}");
    }

    #[test]
    fn a_constant_stays_constant_and_the_edges_fade_to_zero() {
        let y = convert(&vec![0.5; 9600], 96_000.0, 48_000.0);
        assert!((y[2400] - 0.5).abs() < 1e-6);
        assert!(y[0] < 0.4 && y[0] > 0.0, "start {}", y[0]);
    }
}
