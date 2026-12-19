//! The cycle (loop) range of the DAW (M1b19, #817): what the host transport says of its loop, in song seconds, and the two
//! calls that set it from the page. The design is `docs/design/daw-plugin/m1b19-cycle.md`.
//!
//! - **Show.** The CLAP transport of a process call carries the loop on its own flag and the range in beats and in
//!   seconds. The VST3 wrapper gives beats only (seconds stay 0). [`range_of`] takes the seconds when the host gave a
//!   range in seconds, else the beats through the tempo map of the ARA musical context ([`seconds_of_quarter`]). No
//!   loop flag, no range, or beats with no tempo map: no range, so no band. The audio thread only stores the raw words
//!   (`transport::note`); this file runs on the request thread of the poll.
//! - **Set.** [`plan`] decides the two calls of the ARA playback controller (`requestSetCycleRange`, then
//!   `requestEnableCycle(true)`). The calls run on the main thread, through the queue of `playback.rs`. The band shows
//!   what the host reports back, never what the page asked for.

use crate::playback::{bound_time, unavailable_text, Call, Fault as PbFault, Kind, Offer, Plan};
use crate::transport::{Looping, SEC_FIXED};
use drumspike_core::tempo::TempoMap;
use serde_json::{json, Value};

/// The shortest loop the page may ask for, in seconds.
pub const MIN_CYCLE_S: f64 = 0.001;

/// The text when the page asks for a loop with no usable range.
pub const NO_RANGE_TEXT: &str = "the page sent no usable time range: the loop of the host is not changed";

/// The fault runs of the check (`DS_ARA_CYCLE_FAULT`, `switches.json`); a delivery build reads none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fault {
    /// The request sends the end of the range where the host expects the duration.
    pub inexact: bool,
    /// The beats of the host become seconds at a flat 120 BPM, whatever the tempo map says.
    pub flat_tempo: bool,
    /// The band shows although the loop of the host is off.
    pub ignore_active: bool,
    /// The quarter at song 0 of the host timeline is taken as 0.
    pub no_offset: bool,
}

impl Fault {
    #[must_use]
    pub fn read() -> Fault {
        match crate::test_switch("DS_ARA_CYCLE_FAULT").as_deref() {
            Ok("inexact") => Fault {
                inexact: true,
                ..Fault::default()
            },
            Ok("flat-tempo") => Fault {
                flat_tempo: true,
                ..Fault::default()
            },
            Ok("ignore-active") => Fault {
                ignore_active: true,
                ..Fault::default()
            },
            Ok("no-offset") => Fault {
                no_offset: true,
                ..Fault::default()
            },
            _ => Fault::default(),
        }
    }
}

/// The song time of a quarter position under the tempo map: the start tempo from song 0, one tempo after each step.
/// A quarter before 0 runs on at the start tempo.
#[must_use]
pub fn seconds_of_quarter(map: &TempoMap, q: f64) -> f64 {
    if q <= 0.0 {
        return q * 60.0 / map.bpm;
    }
    let (mut t, mut bpm, mut rest) = (0.0, map.bpm, q);
    for s in &map.steps {
        let section_q = (s.t - t) * bpm / 60.0;
        if rest <= section_q {
            return t + rest * 60.0 / bpm;
        }
        rest -= section_q;
        t = s.t;
        bpm = s.bpm;
    }
    t + rest * 60.0 / bpm
}

/// The loop range of the host in song seconds `(start, end)`, or `None` (no band).
#[must_use]
pub fn range_of(l: Looping, map: Option<&TempoMap>, q0: f64, fault: Fault) -> Option<(f64, f64)> {
    if !l.active && !fault.ignore_active {
        return None;
    }
    let (a, b) = if let Some((s, e)) = l.seconds {
        (s as f64 / SEC_FIXED, e as f64 / SEC_FIXED)
    } else {
        let (s, e) = l.beats?;
        let flat = TempoMap::default();
        let m = if fault.flat_tempo { Some(&flat) } else { map };
        let m = m?;
        let q0 = if fault.no_offset { 0.0 } else { q0 };
        // the beats of the host are its quarter positions; the map counts from the quarter at song 0
        (
            seconds_of_quarter(m, s as f64 / SEC_FIXED - q0),
            seconds_of_quarter(m, e as f64 / SEC_FIXED - q0),
        )
    };
    // the band lies on the song: a loop that ends before song 0 has none; a start before 0 is cut at 0
    (a.is_finite() && b.is_finite() && b > a + 1e-6 && b > 0.0).then(|| (a.max(0.0), b))
}

/// The message to the page: `{cycle: {active, t0, t1}}`. No range: `active` false and no times.
#[must_use]
pub fn message(range: Option<(f64, f64)>) -> Value {
    match range {
        Some((a, b)) => json!({"cycle": {"active": true, "t0": a, "t1": b}}),
        None => json!({"cycle": {"active": false}}),
    }
}

/// Decide the request of the page: set the loop range of the host to `[t0, t1]` (song seconds) and switch the loop on.
/// Pure: no host call, no thread.
#[must_use]
pub fn plan(t0: Option<f64>, t1: Option<f64>, offer: Offer, host_name: &str, pb: PbFault, fault: Fault) -> Plan {
    if !offer.has(Kind::Cycle) {
        return Plan::Refuse(unavailable_text(host_name, offer, Kind::Cycle, pb));
    }
    if pb.skip {
        return Plan::Send {
            calls: Vec::new(),
            song_s: None,
        };
    }
    let (Some(a), Some(b)) = (
        t0.and_then(|t| bound_time(t, None)),
        t1.and_then(|t| bound_time(t, None)),
    ) else {
        return Plan::Refuse(NO_RANGE_TEXT.to_string());
    };
    if b - a < MIN_CYCLE_S {
        return Plan::Refuse(NO_RANGE_TEXT.to_string());
    }
    // ARA gives the range as a start and a duration
    let dur = if fault.inexact { b } else { b - a };
    Plan::Send {
        calls: vec![Call::SetCycleRange(a, dur), Call::EnableCycle(true)],
        song_s: Some(a),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drumspike_core::tempo::TempoStep;

    const FIX: f64 = SEC_FIXED;

    /// 120 BPM for 10 s (20 quarters), then 100 BPM: the map of the test host with `--musical tempo`.
    fn two_tempos() -> TempoMap {
        TempoMap {
            bpm: 120.0,
            steps: vec![TempoStep { t: 10.0, bpm: 100.0 }],
            ..TempoMap::default()
        }
    }

    fn beats(a: f64, b: f64, active: bool) -> Looping {
        Looping {
            active,
            beats: Some(((a * FIX) as i64, (b * FIX) as i64)),
            seconds: None,
        }
    }

    #[test]
    fn quarters_convert_to_song_seconds_over_a_tempo_change() {
        let m = two_tempos();
        assert!((seconds_of_quarter(&m, 0.0)).abs() < 1e-12);
        assert!(
            (seconds_of_quarter(&m, 10.0) - 5.0).abs() < 1e-12,
            "120 BPM: two quarters a second"
        );
        assert!((seconds_of_quarter(&m, 20.0) - 10.0).abs() < 1e-12, "the step");
        // 6 2/3 quarters after the step at 100 BPM (0.6 s each) are 4 s
        assert!((seconds_of_quarter(&m, 20.0 + 20.0 / 3.0) - 14.0).abs() < 1e-9);
        assert!(
            (seconds_of_quarter(&m, -2.0) + 1.0).abs() < 1e-12,
            "before song 0 at the start tempo"
        );
        // a flat map: the same call
        assert!((seconds_of_quarter(&TempoMap::default(), 8.0) - 4.0).abs() < 1e-12);
    }

    #[test]
    fn the_band_lies_at_the_song_times_of_the_host_over_a_tempo_change() {
        let m = two_tempos();
        // the host loops quarter 16 to 26 2/3: song 8 s to 14 s (the tempo changes at 10 s)
        let r = range_of(beats(16.0, 20.0 + 20.0 / 3.0, true), Some(&m), 0.0, Fault::default()).unwrap();
        assert!((r.0 - 8.0).abs() < 1e-9 && (r.1 - 14.0).abs() < 1e-9, "{r:?}");
        // the flat-tempo fault puts the end at 13.33 s: the unit test names the rule
        let f = Fault {
            flat_tempo: true,
            ..Fault::default()
        };
        let r = range_of(beats(16.0, 20.0 + 20.0 / 3.0, true), Some(&m), 0.0, f).unwrap();
        assert!((r.1 - 14.0).abs() > 0.5, "the fault is visible: {r:?}");
    }

    #[test]
    fn no_band_when_the_loop_is_off_has_no_range_or_has_no_tempo_map() {
        let m = two_tempos();
        assert_eq!(
            range_of(beats(16.0, 24.0, false), Some(&m), 0.0, Fault::default()),
            None,
            "loop off"
        );
        assert_eq!(
            range_of(beats(16.0, 24.0, true), None, 0.0, Fault::default()),
            None,
            "beats and no tempo map"
        );
        assert_eq!(
            range_of(beats(8.0, 8.0, true), Some(&m), 0.0, Fault::default()),
            None,
            "an empty range"
        );
        assert_eq!(
            range_of(beats(9.0, 8.0, true), Some(&m), 0.0, Fault::default()),
            None,
            "an end before the start"
        );
        assert_eq!(
            range_of(Looping::default(), Some(&m), 0.0, Fault::default()),
            None,
            "no loop words at all"
        );
        assert_eq!(
            range_of(beats(-8.0, -2.0, true), Some(&m), 0.0, Fault::default()),
            None,
            "all before song 0"
        );
        let off = Fault {
            ignore_active: true,
            ..Fault::default()
        };
        assert!(
            range_of(beats(16.0, 24.0, false), Some(&m), 0.0, off).is_some(),
            "the fault shows a band for an off loop"
        );
        // a start before song 0 is cut at 0
        let r = range_of(beats(-2.0, 8.0, true), Some(&m), 0.0, Fault::default()).unwrap();
        assert_eq!(r.0, 0.0);
    }

    #[test]
    fn a_host_whose_quarter_at_song_zero_is_not_zero_is_counted_from_that_quarter() {
        // the ARA entries of such a host: song 0 s = quarter 4, 10 s = quarter 24, 40 s = quarter 74 (the tempos of two_tempos)
        let c = crate::tempo_ara::tempo_from_ara(
            &[
                crate::tempo_ara::Entry { t: 0.0, q: 4.0 },
                crate::tempo_ara::Entry { t: 10.0, q: 24.0 },
                crate::tempo_ara::Entry { t: 40.0, q: 74.0 },
            ],
            &[],
        )
        .unwrap();
        assert_eq!(c.q0, 4.0);
        // the host loops its quarters 20 to 30 2/3: song 8 s to 14 s
        let r = range_of(
            beats(20.0, 24.0 + 20.0 / 3.0, true),
            Some(&c.map),
            c.q0,
            Fault::default(),
        )
        .unwrap();
        assert!((r.0 - 8.0).abs() < 1e-9 && (r.1 - 14.0).abs() < 1e-9, "{r:?}");
        // a section that lies before song 0 does not move q0: the quarter at 0 is inside the section that holds it
        let c = crate::tempo_ara::tempo_from_ara(
            &[
                crate::tempo_ara::Entry { t: -4.0, q: -8.0 },
                crate::tempo_ara::Entry { t: 6.0, q: 12.0 },
            ],
            &[],
        )
        .unwrap();
        assert_eq!(c.q0, 0.0);
    }

    #[test]
    fn newest_cycle_request_wins_like_a_locate() {
        assert_eq!(
            crate::playback::Queue::superseded(&[Kind::Cycle, Kind::Locate, Kind::Cycle]),
            vec![true, false, false]
        );
    }

    #[test]
    fn a_range_in_seconds_needs_no_tempo_map_and_wins_over_the_beats() {
        let l = Looping {
            active: true,
            beats: Some(((100.0 * FIX) as i64, (200.0 * FIX) as i64)),
            seconds: Some(((3.0 * FIX) as i64, (5.5 * FIX) as i64)),
        };
        assert_eq!(range_of(l, None, 0.0, Fault::default()), Some((3.0, 5.5)));
    }

    #[test]
    fn the_message_names_the_range_or_the_end_of_it() {
        assert_eq!(message(Some((1.5, 2.5)))["cycle"]["t1"], 2.5);
        assert_eq!(message(None), json!({"cycle": {"active": false}}));
    }

    const FULL: Offer = Offer {
        start: true,
        stop: true,
        position: true,
        cycle_range: true,
        cycle_enable: true,
    };

    #[test]
    fn the_request_sends_the_range_as_a_start_and_a_duration_then_switches_the_loop_on() {
        let p = plan(Some(3.2), Some(5.1), FULL, "H", PbFault::default(), Fault::default());
        let Plan::Send { calls, song_s } = p else {
            panic!("must send")
        };
        assert_eq!(song_s, Some(3.2));
        assert_eq!(calls.len(), 2);
        assert!(matches!(calls[0], Call::SetCycleRange(a, d) if a == 3.2 && (d - (5.1 - 3.2)).abs() < 1e-12));
        assert_eq!(calls[1], Call::EnableCycle(true));
        // the fault run sends the end as the duration
        let f = Fault {
            inexact: true,
            ..Fault::default()
        };
        let Plan::Send { calls, .. } = plan(Some(3.2), Some(5.1), FULL, "H", PbFault::default(), f) else {
            panic!("must send")
        };
        assert!(matches!(calls[0], Call::SetCycleRange(_, d) if d == 5.1));
    }

    #[test]
    fn a_host_without_the_two_calls_is_refused_with_one_line_that_names_the_host() {
        for offer in [
            Offer::default(),
            Offer {
                cycle_range: false,
                ..FULL
            },
            Offer {
                cycle_enable: false,
                ..FULL
            },
            Offer {
                cycle_range: false,
                cycle_enable: false,
                ..FULL
            },
        ] {
            let Plan::Refuse(t) = plan(
                Some(1.0),
                Some(2.0),
                offer,
                "LUNA",
                PbFault::default(),
                Fault::default(),
            ) else {
                panic!("must refuse {offer:?}")
            };
            assert!(t.contains("LUNA") && t.len() < 90, "{t}");
        }
        let Plan::Refuse(t) = plan(
            Some(1.0),
            Some(2.0),
            Offer {
                cycle_range: false,
                cycle_enable: false,
                ..FULL
            },
            "LUNA",
            PbFault::default(),
            Fault::default(),
        ) else {
            panic!()
        };
        assert!(t.contains("loop"), "the line says what is missing: {t}");
    }

    #[test]
    fn a_range_that_is_empty_or_no_number_is_refused_before_the_host_is_called() {
        for (a, b) in [
            (Some(2.0), Some(2.0)),
            (Some(3.0), Some(2.0)),
            (Some(f64::NAN), Some(2.0)),
            (None, Some(2.0)),
            (Some(1.0), Some(1e12)),
            (Some(1.0), Some(1.0005)),
        ] {
            assert_eq!(
                plan(a, b, FULL, "H", PbFault::default(), Fault::default()),
                Plan::Refuse(NO_RANGE_TEXT.to_string()),
                "{a:?} {b:?}"
            );
        }
    }

    #[test]
    fn the_audio_thread_stores_the_loop_words_and_the_reader_gets_them_back() {
        use crate::transport::{note, read, reset_for_test, TEST_LOCK};
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        let mut process: clap_sys::process::clap_process = unsafe { std::mem::zeroed() };
        let mut t: clap_sys::events::clap_event_transport = unsafe { std::mem::zeroed() };
        let tp: *mut clap_sys::events::clap_event_transport = &mut t;
        unsafe {
            (*tp).flags = clap_sys::events::CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
                | clap_sys::events::CLAP_TRANSPORT_HAS_BEATS_TIMELINE
                | clap_sys::events::CLAP_TRANSPORT_IS_LOOP_ACTIVE;
            (*tp).loop_start_beats = (16.0 * FIX) as i64;
            (*tp).loop_end_beats = (24.0 * FIX) as i64;
        }
        // the VST3 wrapper: seconds stay 0
        process.transport = tp;
        process.frames_count = 64;
        unsafe { note(&process, 48000.0, 7) };
        let s = read().expect("stored");
        assert!(s.looping.active);
        assert_eq!(s.looping.seconds, None, "an empty range in seconds is no range");
        assert_eq!(s.looping.beats, Some(((16.0 * FIX) as i64, (24.0 * FIX) as i64)));
        let r = range_of(s.looping, Some(&two_tempos()), 0.0, Fault::default()).unwrap();
        assert!((r.0 - 8.0).abs() < 1e-9 && r.1 > 10.0, "{r:?}");
        // the loop goes off: the next call says so
        unsafe { (*tp).flags &= !clap_sys::events::CLAP_TRANSPORT_IS_LOOP_ACTIVE };
        unsafe { note(&process, 48000.0, 7) };
        assert!(!read().unwrap().looping.active);
        reset_for_test();
    }
}
