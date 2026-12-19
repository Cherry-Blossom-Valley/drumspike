use super::*;

/// One generated session: an outer kick mic, an inner kick mic and one tom mic. Every case sits 1 s from the next.
struct Kit {
    outer: Vec<f64>,
    inner: Vec<f64>,
    tom: Vec<f64>,
    next: f64,
}

impl Kit {
    fn new() -> Kit {
        Kit {
            outer: Vec::new(),
            inner: Vec::new(),
            tom: Vec::new(),
            next: 1.0,
        }
    }

    fn take(&mut self) -> f64 {
        let t = self.next;
        self.next += 1.0;
        t
    }

    /// A real kick stroke: both mics list it, the outer one `lag_ms` later.
    fn kick(&mut self, lag_ms: f64) -> f64 {
        let t = self.take();
        self.inner.push(t);
        self.outer.push(t + lag_ms / 1000.0);
        t + lag_ms / 1000.0
    }

    /// A tom stroke that reaches the outer kick mic: the tom lists it, the outer mic lists a copy `lag_ms` later, the
    /// inner mic has nothing.
    fn tom_copy(&mut self, lag_ms: f64) -> f64 {
        let t = self.take();
        self.tom.push(t);
        self.outer.push(t + lag_ms / 1000.0);
        t + lag_ms / 1000.0
    }

    /// A kick and a tom at the same time: both kick mics list the kick, the tom lists its stroke `gap_ms` after.
    fn kick_and_tom(&mut self, gap_ms: f64) -> f64 {
        let t = self.kick(0.5);
        self.tom.push(t + gap_ms / 1000.0);
        t
    }

    /// An outer-only hit with no tom near (a miss of the inner mic or a stray detection).
    fn lone_outer(&mut self) -> f64 {
        let t = self.take();
        self.outer.push(t);
        t
    }

    fn marks(&self) -> Vec<bool> {
        let output = vec![true; self.outer.len()];
        let target = vec![true; self.outer.len()];
        let outer = OuterMic {
            times: &self.outer,
            output: &output,
            target: &target,
        };
        kick_out_doubts(&outer, &[&self.inner], &[&self.tom])
    }

    fn marked(&self, t: f64) -> bool {
        let i = self.outer.iter().position(|&x| (x - t).abs() < 1e-9).unwrap();
        self.marks()[i]
    }
}

#[test]
fn a_planted_tom_copy_on_the_outer_mic_is_marked_and_a_kick_with_or_without_a_tom_is_not() {
    let mut k = Kit::new();
    let copy = k.tom_copy(2.0);
    let soft = k.kick(1.0);
    let both = k.kick_and_tom(5.0);
    let lone = k.lone_outer();
    assert!(k.marked(copy), "the tom copy is doubtful");
    assert!(!k.marked(soft), "a real kick on both mics is not");
    assert!(
        !k.marked(both),
        "a kick and a tom together is not: the inner mic has the kick"
    );
    assert!(!k.marked(lone), "no tom explains a lone outer hit");
    assert_eq!(k.marks().iter().filter(|&&m| m).count(), 1);
}

#[test]
fn the_inner_mic_decides_not_the_lag_of_the_outer_mic() {
    // a real kick whose outer copy lags up to the window is still a kick; the same copy 25 ms away has no inner hit
    let mut k = Kit::new();
    let near: Vec<f64> = [0.0, 5.0, 10.0, 15.0, 19.0].iter().map(|&l| k.kick(l)).collect();
    for t in near {
        assert!(!k.marked(t));
    }
    let mut k = Kit::new();
    let t = k.take();
    k.inner.push(t);
    k.outer.push(t + 0.025);
    k.tom.push(t + 0.025);
    assert!(
        k.marked(t + 0.025),
        "outside the window the inner hit is another stroke"
    );
}

#[test]
fn a_tom_further_than_the_window_explains_nothing() {
    let mut k = Kit::new();
    let t = k.take();
    k.outer.push(t);
    k.tom.push(t + 0.030);
    assert!(!k.marked(t));
    let t = k.take();
    k.outer.push(t);
    k.tom.push(t + 0.015);
    assert!(k.marked(t));
}

#[test]
fn an_edited_hit_a_hit_out_of_the_output_and_a_session_without_an_inner_mic_are_not_marked() {
    let mut k = Kit::new();
    let copy = k.tom_copy(2.0);
    let other = k.tom_copy(2.0);
    let third = k.tom_copy(2.0);
    let output = [true, false, true];
    let target = [false, true, true];
    let outer = OuterMic {
        times: &k.outer,
        output: &output,
        target: &target,
    };
    let m = kick_out_doubts(&outer, &[&k.inner], &[&k.tom]);
    assert_eq!(m, vec![false, false, true], "edited, out of the output, plain");
    let (_, _, _) = (copy, other, third);
    // no inner mic: the rule says nothing
    let all = [true; 3];
    let outer = OuterMic {
        times: &k.outer,
        output: &all,
        target: &all,
    };
    assert_eq!(kick_out_doubts(&outer, &[], &[&k.tom]), vec![false; 3]);
    // an inner mic without hits is a mic: the outer hits have no partner
    let none: [f64; 0] = [];
    assert_eq!(kick_out_doubts(&outer, &[&none], &[&k.tom]), vec![true; 3]);
}

/// The baseline of the coordinator's session in miniature: 8 tom copies, 9 kick-and-tom hits, 30 plain kicks. Only the
/// 8 copies are marked, at 10, 20 and 30 ms alike.
#[test]
fn the_window_sweep_marks_the_same_copies_and_never_a_kick_and_tom() {
    for win in [10.0, 20.0, 30.0] {
        let mut k = Kit::new();
        let copies: Vec<f64> = (0..8).map(|i| k.tom_copy(1.0 + f64::from(i))).collect();
        let both: Vec<f64> = (0..9).map(|i| k.kick_and_tom(f64::from(i))).collect();
        let plain: Vec<f64> = (0..30).map(|_| k.kick(1.0)).collect();
        let output = vec![true; k.outer.len()];
        let outer = OuterMic {
            times: &k.outer,
            output: &output,
            target: &output,
        };
        let m = kick_out_doubts_at(&outer, &[&k.inner], &[&k.tom], win, win);
        let at = |t: f64| m[k.outer.iter().position(|&x| (x - t).abs() < 1e-9).unwrap()];
        assert!(copies.iter().all(|&t| at(t)), "window {win}: every copy marked");
        assert!(
            both.iter().chain(&plain).all(|&t| !at(t)),
            "window {win}: no kick marked"
        );
    }
}
