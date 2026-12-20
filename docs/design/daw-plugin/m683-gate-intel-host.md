# The plugin gate on the Intel host (#683)

Three groups of the plugin gate (`plugins/ara/check.sh`) failed on the Intel host with code that
no open change touched. This note has the result of each group on main, the cause, and the
decision. No limit of the gate changed.

## The baseline on main

Main at ac6924f, 5 runs of each group on the Intel host, one after the other under the host lock,
load 2.3 to 4.1.

| Group | Result on main | Parts that failed (runs of 5) |
|---|---|---|
| `editor-transport` | FAIL in 5 of 5 | rate 4, rate-vst3 5, follow 1, follow-vst3 2 |
| `editor-playback` | FAIL in 5 of 5 | loop 5, loop-vst3 5, play 4, play-vst3 2, stop 1, stop-vst3 1 |
| `editor-focus-fault` | FAIL in 5 of 5 | `editor-focus-fault-real` 5 |
| the lib tests of the crate | FAIL in 5 of 5 | the prepare test 5 (351 passed, 1 failed each run) |
| the prepare test alone | ok in 5 of 5 | - |

The values of the timing parts: 13.4 to 15.5 messages a second (want 15 to 40); a follow error of
52.0 to 60.7 ms in the three runs that missed (limit 50 ms); play, stop and the steps of the
locate loop 102 to 248 ms after the call where they missed (limit 100 ms).

## Group 1: the timing parts

Cause: the timers of the host of the run, not the plugin and not a limit.

A sleep of 8 ms takes 64.9 ms on the Intel host in a process of the gate (median of 200; p90
71.2 ms, max 72.1 ms, min 8.1 ms). A fresh thread per sleep gives the same (median 63.3 ms), a
plain script gives the same, and so does the lowest and the normal priority (62.9 and 64.9 ms).

The transport poll of the plugin looks every 8 ms and sends a message every 40 ms. With a look
that takes 64 ms a message goes out every 69 ms (the median of the old run): 14.5 a second, where
the design measured 22 to 24. The follow error of the page is the delivery delay, so it grows by
the same stretch. The way of a command of the page (play, stop, locate) has several such waits.

Not known: why this host stretches the timers of these processes, and whether a DAW that a user
starts by hand on this host has exact timers. The gate runs below a background job there; a
measure in a user session is open.

Decision: no limit changes, and no part of the product changes. The gate measures the timers of
its own run (25 sleeps of 8 ms, once) and prints the result. A part of the transport or playback
stage whose checks all hold, and that misses only its time limit, is not judged on a host whose
8 ms sleep takes more than 16 ms (median). It prints `skip` with the reason and the measured
value. On a host with exact timers the same miss is a FAIL, as before.

What stays a FAIL on every host:

- a playhead that does not move, a locate with no step, a message while the host is stopped;
- more messages than the upper limit, or fewer than a stretched look explains (below 8.9 a second);
- a follow error of more than the limit plus 64 ms (the most that one look adds);
- a play or stop that the host did not get, or that the page never shows;
- a position that does not come back to the page inside the step of the driver. During play
  "comes back" was "within 20 ms of the host position"; with stretched timers the page follows
  with a larger steady error, so the check looks a second time with 64 ms more. A hit only in the
  second look counts as a miss of the time limit, no hit at all is a FAIL.

The fault runs of both stages still fail for their reasons with the rule in place, on the Intel
host: `editor-transport-fault-off`, `-flood`, `-own`, `-noclose` and `editor-playback-fault-direct`,
`-skip`, `-off`, `-own`, `-norun` are all `ok` (each says that its part fails). A new line,
`editor-transport-fault-timers`, proves the rule: a miss of 10 ms is judged with a sleep of 9 ms
and not judged with one of 64 ms; a part that fails for another reason, a miss beyond the stretch
and a part that passes are judged with a sleep of 64 ms.

## Group 2: `editor-focus-fault-real`

Cause: a defect of the check. A system dialog was the app in front on the Intel host, so the
system refused the activation of the test host. The stage has a skip for that case since #670,
and the skip could not fire: the system prints the name of the front app as
`"LSDisplayName"="<name>"` on this host, and `front_app()` read only the form `"<name>" ASN`.
It returned no name. Fix: `front_app()` reads both forms. The stage then prints
`skip editor-focus-fault-real: the system refused the activation of the test host`; the judge and
the chain half of the stage still prove that the check fires.

## Group 3: the prepare test

Cause: a defect of the test
`the_poll_of_a_waiting_export_makes_no_look_while_the_books_say_preparing_and_never_hides_a_change`.
Its export with no kind in use wakes the worker. The worker thread was not marked as started, so
a real worker thread started and ran its own pass next to the pass that the test makes itself;
both wrote the temporary file of the same set. Alone the test passes, in the whole lib (more
threads, slower passes) it failed in 5 of 5 runs. Fix: the test marks the worker as started and
makes every pass itself, as the neighbour test of the export dialog does.

## Found in the first whole run: the burst tests

The first whole run of the gate with the changes (head 1f1b8fc, Intel host) gave 809 `ok`, 7
`skip` and one FAIL: `crate-test`. The unit test
`a_burst_of_region_changes_sends_few_rows_and_the_last_state_always_arrives` counted 7 messages
for 500 changes and allowed 6. The same lib passed in `crate-test-delivery` of that run and in 5
of 5 runs after it, and in the 5 baseline runs this test passed too: 1 miss in 12 runs.

Cause: a defect of the test. The gate of the page messages sends at most one message in 50 ms.
The test allowed a fixed count of 6, which holds only when the 500 changes take less than about
250 ms. In the whole lib on this host (all tests at once, a debug build) the burst took longer,
and the gate was right to send one message more. Fix: the test measures the time of its burst
and allows the first message, one for each whole gap of that time, and the waiting one after it.
Its neighbour `a_burst_of_ranges_sends_few_messages_and_the_newest_state_always_comes` had the
same fixed count and got the same rule. On a fast host the new limit is lower than 6 (4 in a run
alone here). The test still fails for a gate that holds nothing back: with a gap of 0 it says
`500 messages for 500 changes, at most 4 in the time of the burst`.

## The verify of 2026-12-14: the count of the wait

The verify ran the whole gate on Apple silicon (timers exact, head 98a0c57): 820 stages ok, 2
FAIL, both the same test, `a_burst_of_region_changes_sends_few_rows_and_the_last_state_always_arrives`
(`crate-test` and `crate-test-delivery`): `4 messages for 500 changes, at most 3 in the time of
the burst` (src/lib.rs). On main the fixed limit of 6 had passed there. Cause: a defect of the
test. It counted the messages that arrive in its `wait_gate()` after the loop, but took the limit
from the time of the loop only. On a fast host the loop is short (49 to 98 ms, limit 3) and the
wait still delivers one message more.

Fix: the limit comes from the window up to the end of `wait_gate()` — the burst plus the wait — in
both burst tests. The rule explains the whole limit: the first message at once, one for each whole
gap of the window, and the waiting one after it. The wait alone (3 gaps) keeps the limit at 5 on
every host, so a gate that holds nothing back still fails it on any host. No product code changed.

Proof on the Intel host, this note's host: 20 runs of the lib tests (gate variant), the gap-0
fault run of both burst tests, and the whole gate. The counts are in the pull request of #683.
The 20 runs on Apple silicon are owed to the verify there: the Apple silicon run of the gate has
been the part of the coordinator at every verify so far.

## What this note does not show

The 20 runs that a changed limit needs were not made: no limit changed. The result of the whole
gate with the changes is in the pull request of #683.
