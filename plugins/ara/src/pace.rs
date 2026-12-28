//! #959: how long the worker waits for another message before it starts a round. The default,
//! [`QUIET`], makes one round of a burst of requests. A host that asks for one source, waits for
//! its result and then asks for the next pays that time once per source; for such a host the wait
//! is [`SHORT`]. A pure state machine over the history of the requests and rounds: the caller gives
//! the time.

use std::time::{Duration, Instant};

/// The default quiet time (the first rounds, and after every sign of a burst).
pub(crate) const QUIET: Duration = Duration::from_millis(250);
/// The quiet time for a serial requester. The requests of a burst come from a loop of the host,
/// some microseconds to a few milliseconds apart: 25 ms still joins them, with room for the
/// scheduler, and is a tenth of the default.
pub(crate) const SHORT: Duration = Duration::from_millis(25);
/// So many serial rounds in a row come before the first short wait: one lone request is what
/// every single action in a DAW looks like, and proves nothing.
const SERIAL_ROUNDS: u32 = 2;
/// A request this long after the last request (or the end of its round) starts a new history.
const PAUSE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct Pace {
    /// Host requests for a source without a result since the last round started.
    pending: u32,
    /// Serial rounds in a row.
    serial: u32,
    /// A round runs and its result is not visible to the host yet.
    running: bool,
    /// The round that runs started for exactly one request and saw no other since.
    candidate: bool,
    /// The last request, or the end of the last round that had one.
    last: Option<Instant>,
}

impl Pace {
    /// The host asked for a source that has no result.
    pub(crate) fn request(&mut self, now: Instant) {
        if self.last.is_some_and(|t| now.saturating_duration_since(t) > PAUSE) {
            self.serial = 0;
            self.pending = 0;
        }
        self.pending = self.pending.saturating_add(1);
        // a second request before a round took the first, or a request before the result of the
        // round was there: the host does not wait for results
        if self.pending > 1 || self.running {
            self.serial = 0;
            self.candidate = false;
        }
        self.last = Some(now);
    }

    /// The quiet time now, with `waiting` sources queued for the analysis.
    pub(crate) fn quiet(&self, waiting: usize) -> Duration {
        if self.pending == 1 && waiting == 1 && self.serial >= SERIAL_ROUNDS {
            SHORT
        } else {
            QUIET
        }
    }

    /// A round starts over `targets` sources. A round that no request asked for (a change, a
    /// removal, a read of a host that does not ask) does not count, for or against.
    pub(crate) fn round_start(&mut self, targets: usize) {
        self.running = true;
        self.candidate = self.pending == 1 && targets == 1;
        if self.pending > 0 && !self.candidate {
            self.serial = 0;
        }
        self.pending = 0;
    }

    /// The result of the round is visible to the host (or the round ended without one). A second
    /// call for the same round does nothing.
    pub(crate) fn round_done(&mut self, now: Instant) {
        if !std::mem::take(&mut self.running) {
            return;
        }
        if std::mem::take(&mut self.candidate) {
            self.serial = self.serial.saturating_add(1);
            self.last = Some(now);
        }
    }

    /// The round did not run (it waits for a job of the page): start again from the default.
    pub(crate) fn reset(&mut self) {
        *self = Pace::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// One request, its round (100 ms) and 1 ms until the host asks again. Returns the wait used.
    fn serial_round(p: &mut Pace, t: &mut Instant) -> Duration {
        p.request(*t);
        let quiet = p.quiet(1);
        *t += quiet;
        p.round_start(1);
        *t += ms(100);
        p.round_done(*t);
        *t += ms(1);
        quiet
    }

    fn short_history() -> (Pace, Instant) {
        let (mut p, mut t) = (Pace::default(), Instant::now());
        for _ in 0..3 {
            serial_round(&mut p, &mut t);
        }
        (p, t)
    }

    #[test]
    fn a_serial_requester_waits_short_from_the_third_round() {
        let (mut p, mut t) = (Pace::default(), Instant::now());
        let waits: Vec<Duration> = (0..5).map(|_| serial_round(&mut p, &mut t)).collect();
        assert_eq!(waits, [QUIET, QUIET, SHORT, SHORT, SHORT]);
    }

    #[test]
    fn a_burst_keeps_the_default() {
        let (mut p, mut t) = (Pace::default(), Instant::now());
        for _ in 0..4 {
            for i in 0..8 {
                p.request(t);
                t += ms(40);
                if i > 0 {
                    assert_eq!(p.quiet(i + 1), QUIET);
                }
            }
            p.round_start(8);
            t += ms(100);
            p.round_done(t);
        }
        p.request(t);
        assert_eq!(p.quiet(1), QUIET, "a round of a burst is no serial round");
    }

    #[test]
    fn a_second_request_in_the_short_wait_goes_back_to_the_default() {
        let (mut p, t) = short_history();
        p.request(t);
        assert_eq!(p.quiet(1), SHORT);
        p.request(t + ms(5));
        assert_eq!(p.quiet(2), QUIET);
        p.round_start(2);
        p.round_done(t + ms(400));
        let mut t = t + ms(401);
        assert_eq!(serial_round(&mut p, &mut t), QUIET);
        assert_eq!(serial_round(&mut p, &mut t), QUIET);
        assert_eq!(
            serial_round(&mut p, &mut t),
            SHORT,
            "serial again after two serial rounds"
        );
    }

    #[test]
    fn a_request_while_a_round_runs_goes_back_to_the_default() {
        let (mut p, t) = short_history();
        p.request(t);
        p.round_start(1);
        p.request(t + ms(50));
        p.round_done(t + ms(100));
        assert_eq!(p.quiet(1), QUIET);
    }

    #[test]
    fn a_request_after_the_result_is_visible_is_serial() {
        let (mut p, t) = short_history();
        p.request(t);
        p.round_start(1);
        p.round_done(t + ms(100)); // the publication
        p.request(t + ms(101));
        p.round_done(t + ms(110)); // the end of the round: nothing more
        assert_eq!(p.quiet(1), SHORT);
    }

    #[test]
    fn a_pause_goes_back_to_the_default() {
        let (mut p, t) = short_history();
        p.request(t + PAUSE + ms(1));
        assert_eq!(p.quiet(1), QUIET);
    }

    #[test]
    fn work_without_a_request_waits_the_default_and_does_not_count() {
        let (mut p, t) = short_history();
        assert_eq!(p.quiet(1), QUIET, "a source that was only read");
        p.round_start(1);
        p.round_done(t + ms(100));
        p.request(t + ms(101));
        assert_eq!(p.quiet(1), SHORT);
        assert_eq!(p.quiet(2), QUIET, "another source waits without a request");
    }

    #[test]
    fn a_reset_goes_back_to_the_default() {
        let (mut p, t) = short_history();
        p.reset();
        p.request(t);
        assert_eq!(p.quiet(1), QUIET);
    }
}
