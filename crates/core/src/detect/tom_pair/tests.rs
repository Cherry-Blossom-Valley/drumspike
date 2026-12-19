use super::*;

const SR: u32 = 48_000;
/// The spacing of the generated cases (s): one case's decay never reaches the next one's window.
const GAP: f64 = 0.7;

/// A drum-like hit: a pitch sweep from twice `freq` down to `freq` and a stick click (the noise is the same at every
/// hit, so a bleed copy is a scaled copy of its source).
fn burst(x: &mut [f32], at: usize, amp: f32, freq: f64) {
    let mut phase = 0.0f64;
    let mut s = 99u64;
    for i in 0..(SR as usize / 5) {
        let k = at + i;
        if k >= x.len() {
            break;
        }
        let t = i as f64 / f64::from(SR);
        phase += 2.0 * std::f64::consts::PI * freq * (1.0 + (-t / 0.02).exp()) / f64::from(SR);
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let noise = ((s >> 33) as f64 / (1u64 << 31) as f64) * 2.0 - 1.0;
        let env = (t / 0.0005).min(1.0) * (-t / 0.08).exp();
        x[k] += amp * (phase.sin() * env + 0.5 * noise * (-t / 0.002).exp()) as f32;
    }
}

fn amp_of_db(db: f64) -> f32 {
    10f64.powf(-db / 20.0) as f32
}

/// The two mics of a shared pair, `A` (140 Hz) and `B` (110 Hz). Every stroke on one drum reaches the other mic
/// `BASE_BLEED_DB` down and 1 ms later; a noise floor keeps both out of digital silence.
const BASE_BLEED_DB: f64 = 20.0;

struct Pair {
    x: [Vec<f32>; 2],
    /// Per mic: the hit times (s) a detector lists.
    times: [Vec<f64>; 2],
    /// The next free time (s).
    next: f64,
}

impl Pair {
    /// A pair with 12 loud own strokes per mic (the strong hits that give the medians).
    fn new() -> Pair {
        let n = SR as usize * 40;
        let mut p = Pair {
            x: [vec![0.0; n], vec![0.0; n]],
            times: [Vec::new(), Vec::new()],
            next: 0.5,
        };
        for i in 0..12 {
            let d = i % 2;
            let t = p.take();
            p.stroke(d, t, 0.5, true);
        }
        p
    }

    fn take(&mut self) -> f64 {
        let t = self.next;
        self.next += GAP;
        t
    }

    /// A real stroke of drum `d` at `t` with amplitude `a`: its own mic, and the base bleed on the other one. `list`:
    /// the detector lists the own hit.
    fn stroke(&mut self, d: usize, t: f64, a: f32, list: bool) {
        let at = (t * f64::from(SR)) as usize;
        let freq = [140.0, 110.0][d];
        burst(&mut self.x[d], at, a, freq);
        burst(&mut self.x[1 - d], at + 48, a * amp_of_db(BASE_BLEED_DB), freq);
        if list {
            self.times[d].push(t);
        }
    }

    /// A bleed copy: a loud stroke (0.5) on drum 0 whose copy on mic 1 is `g` dB under mic 1's loud strokes. The copy
    /// is listed as a hit of mic 1; its time is returned.
    fn bleed_copy(&mut self, g: f64) -> f64 {
        let t = self.take();
        let at = (t * f64::from(SR)) as usize;
        burst(&mut self.x[0], at, 0.5, 140.0);
        self.times[0].push(t);
        burst(&mut self.x[1], at + 48, 0.5 * amp_of_db(g), 140.0);
        self.times[1].push(t + 0.001);
        t + 0.001
    }

    /// A soft real stroke on mic 1, `s` dB under its loud strokes, under a loud stroke of drum 0 (its bleed on mic 1
    /// is the base bleed). Both are listed; the time of the soft one is returned.
    fn soft_stroke(&mut self, s: f64) -> f64 {
        let t = self.take();
        self.stroke(0, t, 0.5, true);
        self.stroke(1, t + 0.0005, 0.5 * amp_of_db(s), true);
        t + 0.0005
    }

    /// A double stroke: both drums loud, drum 1 `gap_ms` after drum 0. Both listed; the times of both are returned.
    fn double(&mut self, gap_ms: f64) -> (f64, f64) {
        let t = self.take();
        self.stroke(0, t, 0.5, true);
        self.stroke(1, t + gap_ms / 1000.0, 0.5, true);
        (t, t + gap_ms / 1000.0)
    }

    /// A roll: eight strokes alternating between the drums `step_ms` apart at amplitude `a`. All listed; the times
    /// per mic are returned.
    fn roll(&mut self, step_ms: f64, a: f32) -> Vec<(usize, f64)> {
        let t0 = self.take();
        let out: Vec<(usize, f64)> = (0..8)
            .map(|i| (i % 2, t0 + f64::from(i as u32) * step_ms / 1000.0))
            .collect();
        for &(d, t) in &out {
            self.stroke(d, t, a, true);
        }
        self.next += 8.0 * step_ms / 1000.0;
        out
    }

    /// The marks of the pair rule with `limit_db`; `times[m][j]` order is the order of `self.times`.
    fn marks(&self, limit_db: f64) -> Vec<Vec<bool>> {
        let (out, tgt): (Vec<Vec<bool>>, Vec<Vec<bool>>) = self
            .times
            .iter()
            .map(|t| (vec![true; t.len()], vec![true; t.len()]))
            .unzip();
        let mics: Vec<DoubtMic> = (0..2)
            .map(|m| DoubtMic {
                signal: &self.x[m],
                times: &self.times[m],
                output: &out[m],
                target: &tgt[m],
            })
            .collect();
        pair_doubts_at(&mics, &[(0, 1)], SR, &TomBleedParams::default(), limit_db)
    }

    /// Is the hit of mic `m` at time `t` marked?
    fn is_marked(&self, marks: &[Vec<bool>], m: usize, t: f64) -> bool {
        let j = self.times[m]
            .iter()
            .position(|&x| (x - t).abs() < 1e-9)
            .expect("a listed hit");
        marks[m][j]
    }
}

#[test]
fn a_planted_bleed_copy_is_marked_and_a_soft_real_stroke_and_a_double_stroke_are_not() {
    let mut p = Pair::new();
    let copy = p.bleed_copy(20.0);
    let soft = p.soft_stroke(6.0);
    let (d0, d1) = p.double(2.0);
    let m = p.marks(PAIR_DOMINANCE_DB);
    assert!(p.is_marked(&m, 1, copy), "the bleed copy 20 dB under is doubtful");
    assert!(!p.is_marked(&m, 1, soft), "a soft real stroke 6 dB under is no bleed");
    assert!(!p.is_marked(&m, 0, d0) && !p.is_marked(&m, 1, d1), "a double stroke");
    // the loud own strokes that give the medians are never marked
    assert_eq!(m[0].iter().filter(|&&b| b).count(), 0, "mic 0 holds loud strokes only");
}

#[test]
fn a_hit_the_partner_does_not_dominate_stays_unmarked_whatever_the_limit() {
    // the rule needs a pair; without one nothing is marked
    let mut p = Pair::new();
    p.bleed_copy(20.0);
    let (out, tgt): (Vec<Vec<bool>>, Vec<Vec<bool>>) = p
        .times
        .iter()
        .map(|t| (vec![true; t.len()], vec![true; t.len()]))
        .unzip();
    let mics: Vec<DoubtMic> = (0..2)
        .map(|m| DoubtMic {
            signal: &p.x[m],
            times: &p.times[m],
            output: &out[m],
            target: &tgt[m],
        })
        .collect();
    let none = pair_doubts(&mics, &[], SR, &TomBleedParams::default());
    assert!(none.iter().flatten().all(|&b| !b), "no pair, no mark");
    assert!(
        pair_doubts(&mics, &[(0, 1)], 0, &TomBleedParams::default())
            .iter()
            .flatten()
            .all(|&b| !b)
    );
}

#[test]
fn an_edited_hit_a_hit_out_of_the_output_and_a_mic_without_a_median_are_not_marked() {
    let mut p = Pair::new();
    let copy = p.bleed_copy(20.0);
    let j = p.times[1].iter().position(|&x| (x - copy).abs() < 1e-9).unwrap();
    let on = |v: &Vec<f64>| vec![true; v.len()];
    let (out0, out1) = (on(&p.times[0]), on(&p.times[1]));
    let mut tgt1 = on(&p.times[1]);
    tgt1[j] = false; // an edited hit
    let tgt0 = on(&p.times[0]);
    let build = |out1: &'_ [bool], tgt1: &'_ [bool]| -> Vec<Vec<bool>> {
        let mics = [
            DoubtMic {
                signal: &p.x[0],
                times: &p.times[0],
                output: &out0,
                target: &tgt0,
            },
            DoubtMic {
                signal: &p.x[1],
                times: &p.times[1],
                output: out1,
                target: tgt1,
            },
        ];
        pair_doubts(&mics, &[(0, 1)], SR, &TomBleedParams::default())
    };
    assert!(
        build(&out1, &on(&p.times[1]))[1][j],
        "the copy is marked when it is a target"
    );
    assert!(!build(&out1, &tgt1)[1][j], "an edited hit stays");
    let mut out1_cut = out1.clone();
    out1_cut[j] = false;
    assert!(
        !build(&out1_cut, &on(&p.times[1]))[1][j],
        "a hit out of the output stays"
    );
    // a mic with fewer than five strong hits has no median: no marks from or against it
    let few = Pair {
        x: [p.x[0].clone(), p.x[1].clone()],
        times: [p.times[0][..3].to_vec(), p.times[1].clone()],
        next: 0.0,
    };
    let m = few.marks(PAIR_DOMINANCE_DB);
    assert!(
        m.iter().flatten().all(|&b| !b),
        "no median on mic 0, so no pair verdict"
    );
}

/// The generated cases of `docs/measure/tom-pair.md`. Run with `--nocapture` for the tables.
struct Cases {
    p: Pair,
    bleed: Vec<(f64, f64)>,
    soft: Vec<(f64, f64)>,
    doubles: Vec<(f64, f64)>,
    rolls: Vec<(usize, f64)>,
}

fn cases() -> Cases {
    let mut p = Pair::new();
    let bleed: Vec<(f64, f64)> = (3..=15)
        .map(|k| f64::from(k * 2))
        .map(|g| (g, p.bleed_copy(g)))
        .collect();
    let soft: Vec<(f64, f64)> = (0..=10)
        .map(|k| f64::from(k * 2))
        .map(|s| (s, p.soft_stroke(s)))
        .collect();
    let mut doubles = Vec::new();
    for g in [0.0, 1.0, 2.0, 3.0] {
        let (_, t1) = p.double(g);
        doubles.push((g, t1));
    }
    let mut rolls = Vec::new();
    for (step, a) in [(40.0, 0.5f32), (60.0, 0.3), (90.0, 0.5)] {
        rolls.extend(p.roll(step, a));
    }
    Cases {
        p,
        bleed,
        soft,
        doubles,
        rolls,
    }
}

#[test]
fn the_generated_cases_sweep_the_limit_and_show_its_error_on_both_sides() {
    let c = cases();
    println!(
        "limit | bleed copies marked (g 6..30 dB, 13) | soft real strokes marked (s 0..20 dB, 11) | doubles marked (4) | roll hits marked (24)"
    );
    for limit in [4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 20.0] {
        let m = c.p.marks(limit);
        let b = c.bleed.iter().filter(|&&(_, t)| c.p.is_marked(&m, 1, t)).count();
        let s = c.soft.iter().filter(|&&(_, t)| c.p.is_marked(&m, 1, t)).count();
        let d = c.doubles.iter().filter(|&&(_, t)| c.p.is_marked(&m, 1, t)).count();
        let r = c.rolls.iter().filter(|&&(mic, t)| c.p.is_marked(&m, mic, t)).count();
        println!("{limit:>5} | {b:>2} | {s:>2} | {d} | {r}");
    }
    let m = c.p.marks(PAIR_DOMINANCE_DB);
    println!("limit {PAIR_DOMINANCE_DB} dB, per case:");
    for &(g, t) in &c.bleed {
        println!("  bleed copy {g:>4.0} dB under: marked {}", c.p.is_marked(&m, 1, t));
    }
    for &(s, t) in &c.soft {
        println!(
            "  soft real stroke {s:>4.0} dB under: marked {}",
            c.p.is_marked(&m, 1, t)
        );
    }
    for &(g, t) in &c.doubles {
        println!("  double stroke {g} ms: marked {}", c.p.is_marked(&m, 1, t));
    }
    // the limit holds what the report says. The measured boundary lies a little off the limit, because the weaker
    // mic's window peak carries the base bleed and the medians come from strokes with their own bleed: a bleed copy
    // is marked from 1 dB over the limit (grid step 2 dB: from 12 dB), a soft real stroke from 3 dB over it (from
    // 14 dB). Both offsets are the error on each side that the report states.
    for &(g, t) in &c.bleed {
        assert_eq!(
            c.p.is_marked(&m, 1, t),
            g >= PAIR_DOMINANCE_DB + 1.0,
            "bleed copy {g} dB under"
        );
    }
    for &(s, t) in &c.soft {
        assert_eq!(
            c.p.is_marked(&m, 1, t),
            s >= PAIR_DOMINANCE_DB + 3.0,
            "soft real stroke {s} dB under"
        );
    }
    assert!(
        c.doubles.iter().all(|&(_, t)| !c.p.is_marked(&m, 1, t)),
        "double strokes"
    );
    assert!(c.rolls.iter().all(|&(mic, t)| !c.p.is_marked(&m, mic, t)), "roll hits");
}
