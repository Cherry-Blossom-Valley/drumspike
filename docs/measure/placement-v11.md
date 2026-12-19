# Measure: placement rule version 11, the local baseline removed (#785)

Version 11 is version 10 run on a signal whose local baseline is removed. It is NOT the default: version 10 stays the rule
of a new analysis, and its code path and golden rows are unchanged. Version 11 is reached by its number (`parity refine`
job `"rule": 11`, `DRUMSPIKE_REFINE_RULE=11` or `baseline`, `--rule 11` of the invariance tool). A project records the
version it was analysed with.

## The defect

Every level the walk reads (the floor of the 60 ms before the hit, the threshold 33 dB under the peak, the strict foot) is
read from zero as `|x|`. A line that stands off zero (a DC offset) or drifts (hum, a slow wave) moves those levels, and a
hit lands on another sample. On the generated kick strokes of the invariance tool, rule version 10 moves 60 % of the hits
for a DC offset of 1 % of the peak and 78 % for 50 Hz hum at 2 % of the peak.

## The rule

1. Place the hit as version 10 does. Its position is the anchor `h` of the stroke's start.
2. Estimate the baseline from the line before the anchor: the window from 2.5 ms to 0.5 ms before `h`. The line there is the
   Theil-Sen line (the median of the slopes of all sample pairs, then the median of what is left): robust to a flicker, one
   model for an offset, a slope and a slow wave, and a polarity-flipped copy gets the negated line exactly.
3. Subtract it. After `h` the baseline stays at its value at `h`. Before the window, over the stretch the floor reads, it is the
   median of each 1 ms block.
4. Run version 10 again on the corrected copy (the region of 0.1 s either side of the coarse time).
5. The baseline counts only when it is larger than its own error: its largest value over the window and at the anchor
   must exceed 4 standard errors of the fit (from the median absolute deviation of the window). A line of white noise, or of zeros,
   has no baseline, and the placement is then version 10's to the sample.

Why the window holds no part of the stroke: the anchor is the foot of the version 10 walk. The walk ends on a gap of at least
`FM_GAP_S` (0.5 ms) under its threshold, 33 dB under the peak, so by the rule's own definition the stretch before the anchor is
the line, and the window stops that gap short of it. A median moves only when more than half of the window is stroke, and a
swing that wide would have moved the anchor. No filter runs over the stroke: a kick's low-frequency attack at and after the
anchor is not touched, only the line's level and slope before it. For a signal with no baseline the placement change is 0
samples (the test `version_11_leaves_a_stroke_with_no_baseline_where_version_10_puts_it` compares the bits).

## The numbers

Run (rule named in the first output line):

    cargo build --release -p drumspike-devtools
    uv run --no-project --with numpy,soundfile python tools/placement_invariance.py --synthetic --per 40 --rule 11 \
        --bounds tools/placement_invariance.bounds.json

Generated kick strokes of `tests/helpers.py`, seed 7, 40 hits, share of hits moved by 1 / 2 / 5 samples or more, early
and late apart (1 or more):

| line | version 10: moved / 2+ / 5+ | version 11: moved / 2+ / 5+ | version 11 early / late |
|---|---|---|---|
| DC offset 1 % of the peak | 60.0 / 17.5 / 2.5 | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 |
| 50 Hz hum 2 % of the peak | 77.5 / 27.5 / 5.0 | 2.5 / 0.0 / 0.0 | 2.5 / 0.0 |
| white noise 50 dB under the peak | 32.5 / 0.0 / 0.0 | 32.5 / 0.0 / 0.0 | 7.5 / 25.0 |
| gain +6 dB | 7.5 / 2.5 / 0.0 | 7.5 / 2.5 / 0.0 | 7.5 / 0.0 |
| gain -12 dB, polarity flip, coarse time -3, -1, +1, +3 ms | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 |
| 96 kHz resample | 37.5 / 10.0 / 0.0 | 37.5 / 10.0 / 0.0 | 32.5 / 5.0 |

The delay line (12 delays, 42 hits each) is exact at every delay under both versions, early and late 0.

The target of the ticket (under 5 % moved by 1 sample or more for DC and hum) is met on this corpus: 0.0 % and 2.5 %. On 200
hits (`--per 200`, same seed) version 10 gives 56.5 % and 71.0 %, version 11 gives 0.0 % and 4.5 %; the noise, gain, resample
and coarse-time lines are equal to version 10 line by line. Hum is the line near the target: what is left is the curvature
of the 50 Hz wave over the 0.5 to 2.5 ms between the window and the anchor, which a line cannot follow.

What was tried and what was kept, in order, so that the values are not read as fitted to the lines:

- A line through two half-window medians over 3 ms to 1 ms: DC 0.0 %, hum 10.0 %, noise 35.0 % (worse than version 10,
  by noise in the extrapolation).
- The Theil-Sen line over the same window: hum 10.0 %, noise 37.5 %.
- The window 2.5 ms to 0.5 ms (the gap the walk already requires) and the significance test of 3 standard errors: hum 2.5 %,
  noise 32.5 % but one noise-only hit moved by 2 samples (version 10: none). The test let that hit through by chance
  (3 in 1000 per test); the test was moved to 4 standard errors (6 in 100000), the usual reason being the count of
  hits in a track, not a value that suits a line. That one change was made after seeing this hit and is the only one of its kind.
  The result is the one in the table.

## What is not measured here

The real stems (kick, snare, tom of the internal sessions) and ENST are on the owner's other host. Before version 11 becomes
the default rule: "no row worse" on the confirmed hand-placed rows and ENST per-item identity or better. The tom role,
where the line is a slow wave, is the case to watch: the baseline there is a line through a wave that the rule used to read
as the line itself. This page makes no claim about it. `tools/identity.py compare` for version 10 was not run on this host
(it needs `~/.config/drumspike/identity.toml`); version 10 is unchanged by construction (only `line_level`'s visibility
changed) and by its golden rows (1 to 10, both margins, the walk and its trace), which did not change.

## Tests

`crates/core/src/refine/tests.rs`: a DC offset of 1 % moves some strokes under version 10 and none under version 11 (the
same test proves it can fail); hum moves fewer than a quarter as many strokes; a stroke on a line of zeros is placed on
the same bits by versions 10 and 11, and its flipped copy on the same sample; the version is reachable by number and is not
`CURRENT`. The golden of the rules holds a row for version 11. `tests/test_placement_invariance.py`: version 11 meets its
bounds section `synthetic_rule11`, and version 10 (the removal switched off) exceeds it on the DC and hum lines, and only
those; the tool picks the section by the rule it runs and prints the rule version.
