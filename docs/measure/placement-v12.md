# Measure: placement rule version 12, the answer does not depend on a late coarse time (#789)

Version 12 is version 10 with a second run that starts from the foot of the stroke. It is NOT the default: version 10 stays
the rule of a new analysis, and versions 10 and 11 and their golden rows are unchanged. Version 12 is reached by its number
(`parity refine` job `"rule": 12`, `DRUMSPIKE_REFINE_RULE=12` or `backward`, `--rule 12` of the invariance tool). A project
records the version it was analysed with.

## The defect

Version 10 starts at the detector's coarse time and reaches back a fixed distance (10 ms for the walk to the foot, 20 ms
after the coarse time for the attack). A coarse time that lies after the stroke's start makes the search end on a later
feature of the stroke, and the hit is placed late. Measured on the internal real session with the tool line "coarse time" of
`tools/placement_invariance.py` (aggregates, by the coordinator): a coarse time 3 ms later moves 35.5 % of the hits by 1
sample or more, almost all later; 3 ms earlier moves 1.2 %.

## Step 1: how late the coarse time is (generated strokes)

Measured on the three generated kick tracks of the tool (`tests/helpers.py`, seed 7, 82 hits, 20 s each), DSP detector, rule
version 10: coarse time minus placed time.

| | ms |
| --- | --- |
| earliest (coarse before the placed time) | -15.6 |
| 10th percentile | -14.5 |
| median | -10.9 |
| 90th percentile | -6.5 |
| 99th percentile | -5.4 |
| latest | -5.1 |

On generated strokes the detector's coarse time is never late: it lies 5.1 to 15.6 ms before the placed time. A coarse time
that is late (the real session, measured by the coordinator) is a larger error than the generated strokes show, so the reach is
not read off this table alone. The table gives the lower end: a start 10 ms before the stroke's foot (`BACK_S`) lies inside
the range that the detector produces on every unchanged track, so a hit that was placed from a typical coarse time is placed
from the same kind of start again.

The tool lines "coarse time +5 ms" and "+10 ms" (a coarse time that far after the placed time) give version 10 on the
generated kick hits: 0.0 % and 100.0 % moved by 1 sample or more. The first form of version 12 (a second run from 10 ms before
the first answer) left 2 of 40 hits at 21 and 11 ms late on the +10 line: a second run that starts inside the stroke gives
the same late answer again. A second run from 20 and 30 ms before the answer moved every hit early on the offset, hum and
noise lines (the quiet stretch before a stroke is not silent there and the rule found a first motion in it). Both forms are
removed. The reach has to come from the stroke, not from a fixed multiple of the answer.

## The rule

(`crates/core/src/refine/backward.rs`)

1. Version 10 from the coarse time. Its answer lies on the stroke, late or not.
2. The stroke that the first answer lies on is read from its ENVELOPE (maximum of `|x|` in 5 ms, every 1 ms), going back
   from the answer for at most 40 ms (`REACH_BACK_S`). The peak, the floor and the foot are properties of the stroke, not
   of the point where the first answer lies (verify round 3, finding 1):
   - the peak is the highest envelope on the way back, or the 5 ms peak after the answer when that is higher. The first
     version of the rule read the peak only in the 5 ms AFTER the answer. When the answer lies on the tail that is the
     level of the tail, 2 to 7 dB under the true peak, and the threshold followed it;
   - the stroke ends where the envelope has fallen 33 dB under the peak, where it falls by half or more and then stops
     falling (under 1 dB per ms: the floor, the ring of the hit before), or where it falls and rises again by more than
     3 dB (a separate event: the dip is the end);
   - the floor is read from the 60 ms BEFORE that end, so the ring of the hit before is the floor and the stroke is not.
     The first version read it from a window that ended 40 ms before the answer;
   - the foot is the first sample from that end on that is 6 dB over the floor (and the level at the end) and 33 dB under
     the peak.
   The first version walked over the rectified samples with a gap of 0.5 ms. On a slow body (60 to 120 Hz) with the
   threshold only 4 to 14 dB under the peak, the zero crossings of the body are longer than the gap, so the walk "ended at
   its start" in 56 of 62 late toms. The envelope has no zero crossings.
   The walk stops at the midpoint to the previous hit. No end within the reach (a busy context), or a stroke under the
   silence limit, leaves the first answer. A first answer that lies ON the foot is a stroke too (the second run then runs
   from 10 ms before it, as for every hit).
   The second answer must not pass a separate event (verify finding 1): the envelope scan between the two answers does not
   fall and rise by more than 3 dB. The scan reads on to 5 ms BEFORE the second answer (verify round 3, finding 2).
   Version 12 removes the track baseline first (offset and hum, as version 11 does), per hit and per track, so it contains
   version 11 (verify finding 3). Version 11 alone stays reachable.
3. Version 10 again from 10 ms (`BACK_S`) before that foot. The earlier of the two answers stands.

A neighbouring hit between the coarse time and the second start would change from previous to next, so the first answer
stands then. The rule never places a hit later than version 10. For a hit whose coarse time was typical, the foot is the first
answer, the second run starts where the detector's coarse time lies anyway, and it gives the first answer again.

The cost is one walk and one more run of version 10 per hit.

## The numbers

Run (rule named in the first output line):

    cargo build --release -p drumspike-devtools
    uv run --no-project --with numpy,soundfile python tools/placement_invariance.py --synthetic --per 40 --rule 12 \
        --bounds tools/placement_invariance.bounds.json

Generated kick strokes, share of the 40 window hits moved by 1 sample or more:

| line | version 10 | version 12 |
| --- | --- | --- |
| coarse time -3, -1, +1, +3 ms | 0.0 | 0.0 |
| coarse time +5 ms | 0.0 | 0.0 |
| coarse time +10 ms | 100.0 | 0.0 |
| every other line | the version 10 value | the same value |

The track lines (offset and hum on every sample) now hold the version 11 level: generated kicks, offset 0.0 % and hum 1.2 %
moved (rule 12 on 0533897). The delay lines are the version 10 lines. "Rule 10 vs this rule, unchanged audio" is 0.0 % on 81 hits through the full analysis. The bounds are the
section `synthetic_rule12` of `tools/placement_invariance.bounds.json`; version 10 run against them exceeds only the line
"coarse time +10 ms" (the fault run, `tests/test_placement_invariance.py`).

## Round 3 (verify of fadde6b)

Finding 1, the stroke when the first answer lies on its tail: see "The rule", step 2. Generated slow strokes (the "tail"
lines of `tools/placement_invariance.py`, `synthetic_tail_hits`): body 60 to 120 Hz, peak 3 to 8 ms after the start, the ring of
a hit before (70 Hz, tau 60 ms) 10 to 20 dB under the peak as the floor, role tom, 40 hits. Share of hits placed LATE by 1,
2, 5 samples or more against the base (coarse time at the start), `--per 40`:

| line | rule 10 late 1/2/5 | rule 12 late 1/2/5 |
| --- | --- | --- |
| tail coarse time +3 ms, tom | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 / 0.0 |
| tail coarse time +5 ms, tom | 2.5 / 0.0 / 0.0 | 0.0 / 0.0 / 0.0 |
| tail coarse time +10 ms, tom | 27.5 / 27.5 / 27.5 | 0.0 / 0.0 / 0.0 |

The bounds of `synthetic_rule12` hold these lines at 0.0 late. Rule 10 against them fails on the three tail lines and on the
kick line "coarse time +10 ms" (run: `--rule 10 --bounds-section synthetic_rule12`; exit 1, "OVER BOUND: tail coarse time +10 ms
tom late2 27.5 > 0.0"). I did not run the tail lines on fadde6b itself: I rewrote the walk first. Two causes showed in the
intermediate versions, found with a per-hit probe (rule 12 was late on 12.5 % at +10 ms, up to 20 ms): a walk that never
ended (the ring only 11 to 19 dB under the peak: no 33 dB fall, no dip), and a second answer refused by a peak criterion. The "moved" shares of the tail line at +10 ms (62 % by 2 samples or more, all EARLY) are the start dependence of
version 10's own walk (2 to 4 samples between two starts 10 ms apart); the bound is on the late share, as in the verify.

Finding 2, one tom hit that moves onto a weaker earlier event. I have no real audio, so I could not reproduce the hit. The
generated cases I built (a weak event 15 dB under the stroke after a quiet stretch) were already refused by the dip scan, so
they cannot show the fault. The cause I can state from the code: `has_separate_event` ran from the first answer down to
`min(second answer, foot)`. The envelope window is centred (5 ms), so at the second answer it holds only the first 2.5 ms of
an event that starts there. An event whose rise is slow shows no 3 dB rise in those 2.5 ms, and the stretch before it is not
read. The scan now reads 5 ms further back. A criterion on the 5 ms peak after the second answer (not more than 6 dB under the
hit's own) was built and removed: on a slow body the first 5 ms after the TRUE start are 6 to 11 dB under the peak, so it
refused the corrections the rule exists for (3 of 81 slow strokes late). The expected result of the verify ("no hit on unchanged
audio moves to an answer whose 5 ms peak is more than 6 dB under the hit's own") is NOT proven by me: the coordinator's rerun
decides.

Finding 3, one baseline per track. `corrected_track` (`crates/core/src/refine/baseline.rs`) is the one way to get the corrected
track; `TrackRule` (`track.rs`) holds it and places each hit. The analysis (`refine_hits`), `parity refine`, the flam second strokes
(`second_onsets`) and the snap of added hits (`snap_onset_with`, one rule per call) build it once. `corrected_track` also keeps
the last two corrected tracks of the calling thread, keyed by a hash of the samples, so the Learn path (one hit per call,
`placed_time`) estimates once per track on a thread. A call on another thread estimates again. The test
`the_baseline_of_a_track_is_estimated_once_for_versions_11_and_12` counts the estimates (`baseline_runs`) for 200 hits: 1 per track
for the analysis path, the prepared rule and one hit per call, rule 11 and rule 12.

Finding 4: the tail lines above.

Also changed: the golden row of version 12 (new rule, not the default). Rows 1 to 11 are byte-identical.

## The limit for detector hits (#802)

Measured on one internal real session (8 tracks, 1,579 hits, full analysis): the detector's coarse time against the placed start.

| role | hits | median | latest, rule 10 | latest, rule 12 before | latest, rule 12 now |
| --- | --- | --- | --- | --- | --- |
| kick | 798 | 5.9 ms before | 1.0 ms after | 1.5 ms after | 1.5 ms after |
| snare | 515 | 7.8 ms before | 2.0 ms after | 2.8 ms after | 2.8 ms after |
| tom | 266 | 6.5 to 6.8 ms before | 2.7 ms after | 11.4 ms after | 3.6 ms after |

**The late coarse time.** The detector works on a 10 ms frame grid and is never 5 ms late on this session. The share of hits
that stay late at +10 ms (4.8 %) is a case that the detector does not make. It needs no change of the rule.

**The doubtful toms.** Rule 12 moved 26 hits. Three of them, all toms, went 8.8 to 11.4 ms before the coarse time, onto
something 8 to 15 dB weaker: two into the noise before the stroke, one onto a separate weak event. The other 23 stay within
3.6 ms of it. So the cause is a correction that needs a detector error which does not exist.

**The limit.** For a hit of the analysis the second answer may lie at most half a frame step (5 ms, `DETECTOR_LATE_S`) before
the coarse time; else the first answer stands. The value comes from the grid, not from these hits. A click of the user, a Learn mark
and the second stroke of a flam keep the full reach: their start point can be late by more. Result on the session: the
three hits stay where rule 10 puts them, the other 23 are identical.

**What stays open.** One tom moves by 1.4 ms onto a small bump before the attack. The limit does not touch it, and the two guards tried in #800
harmed true corrections. One of the three hits is late in rule 10 too (about 7 ms); the limit does not make it better.

## Not yet shown (the coordinator's lines, and the owner's other host)

- (a) the same coarse time lines on the internal real session: under 2 % moved at +3, +5 and +10 ms, no line worse than
  version 10;
- (b) on the unchanged real excerpts, rule 12 equals rule 10 for 99.5 % of the hits or more per role (the tool line "rule 10
  vs this rule, unchanged audio" through the full analysis, without `--skip-delay`);
- (c) before version 12 can become the default: no row worse on the hand-placed rows, identity on the reference corpus.

On the real session the toms stayed late after the first rule 12 (moved by 1 or more at +5 ms: kick 1.5 %, snare 9.7 %, tom
31.6 %). The cause the coordinator found ("walk ends at its start") is the one of round 3, finding 1; the coordinator's rerun
decides.

A risk to watch in (b): a stroke with a long quiet lead-in noise or a bleed that the 40 ms walk crosses. The walk is bounded by
the threshold (peak and floor) and by the midpoint to the previous hit, as version 10's is, but it reaches four times as far.
