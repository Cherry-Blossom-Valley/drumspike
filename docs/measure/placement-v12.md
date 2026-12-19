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
2. From that answer, walk back over the samples of the stroke to its foot. This is the walk of the first-motion back-track:
   the threshold is 33 dB under the stroke's peak and 6 dB over the floor, and a run of 0.5 ms under it ends the walk. It
   reaches 40 ms (`REACH_BACK_S`) instead of 10 ms. The floor is read from the 60 ms that end 40 ms before the answer, so the
   stroke itself does not set it. The walk stops at the midpoint to the previous hit. A walk that finds no end within the
   reach (a busy context), or a stroke under the silence limit, leaves the first answer.
   The walk also stops at a separate earlier event (verify finding 1): going back, the 5 ms envelope falls and then rises
   by more than 3 dB; the dip between is the end of the walk. A weak event 12, 18 or 24 ms ahead of the hit is not crossed,
   and one long loud stroke is still walked to its start (tests in `crates/core/src/refine/tests.rs`).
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

## Not yet shown (the coordinator's lines, and the owner's other host)

- (a) the same coarse time lines on the internal real session: under 2 % moved at +3, +5 and +10 ms, no line worse than
  version 10;
- (b) on the unchanged real excerpts, rule 12 equals rule 10 for 99.5 % of the hits or more per role (the tool line "rule 10
  vs this rule, unchanged audio" through the full analysis, without `--skip-delay`);
- (c) before version 12 can become the default: no row worse on the hand-placed rows, identity on the reference corpus.

Open (verify finding 2): on the real session the toms stay late after rule 12 (moved by 1 or more at +5 ms: kick 1.5 %,
snare 9.7 %, tom 31.6 %). The cause is not stated: no real audio on this host, and the generated strokes have no slow tom
attack. The coordinator's rerun on the version with finding 1 and 3 fixed comes first.

A risk to watch in (b): a stroke with a long quiet lead-in noise or a bleed that the 40 ms walk crosses. The walk is bounded by
the threshold (peak and floor) and by the midpoint to the previous hit, as version 10's is, but it reaches four times as far.
