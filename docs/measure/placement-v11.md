# Measure: placement rule version 11, the baseline of the track removed (#785)

Version 11 is version 10 run on a track whose offset and mains hum are removed. It is NOT the default: version 10 stays the rule
of a new analysis, and its code path and golden rows are unchanged. Version 11 is reached by its number (`parity refine`
job `"rule": 11`, `DRUMSPIKE_REFINE_RULE=11` or `baseline`, `--rule 11` of the invariance tool). A project records the
version it was analysed with.

## The defect

Every level the walk reads (the floor of the 60 ms before the hit, the threshold 33 dB under the peak, the strict foot) is
read from zero as `|x|`. A line that stands off zero (a DC offset) or carries a mains hum moves those levels, and a hit lands
on another sample. On the generated kick tracks of the invariance tool, rule version 10 moves 53 % of the hits for a DC offset
of 1 % of the peak on every sample and 65 % for 50 Hz hum at 2 % of the peak.

## Why the first form of version 11 failed (verify of #785)

The first form read the baseline from the 2.5 ms before each hit. On a real stem that stretch holds the tail of the hit before
and the bleed of the kit. It passes a test of significance, but it is signal of the kit, not a baseline: on unchanged real audio
version 11 moved 30 % of the kick hits and 48 % of the tom hits, and the target was not met on the real session. The generated
strokes have silence there, so the synthetic lines could not show it. That form is removed.

## The rule

A baseline is what is stationary over the TRACK, not what lies before one hit. It is estimated once per track, before any hit is
placed (`crates/core/src/refine/baseline.rs`):

1. The quiet part of the track: the stretches of 20 ms (one period of 50 Hz) whose peak is under the median peak of the track and
   that follow 100 ms of such stretches. A stroke and the loud part of its tail are not quiet by definition, so no stroke is read
   as a baseline and no filter runs over a stroke's low frequencies (a kick's attack is untouched).
2. An offset: the median of the quiet samples of each block of 1 s (a median of three neighbouring blocks, so one loud block does
   not decide).
3. A hum: for 50 and for 60 Hz, the sine and cosine amplitudes of the mains frequency and its first 3 harmonics over the quiet
   samples of each block. The hum of the track is the median of the blocks, because a stationary part is the same in every block
   and a stroke's body is not. The better fitting mains frequency is used.
4. A part counts only when it is larger than its own error: 4 standard errors, the larger of the spread of the block values
   (1.4826 times the MAD, over the root of the block count) and the spread of the quiet samples within a block. A track of fewer
   than 4 estimated blocks has none: there is no stationary part to find in it.
5. Nothing counts: the track is used as it is, and the placement is version 10's to the bit. Something counts: it is subtracted
   from the whole track, and every hit is placed by version 10 on the corrected copy.

The track entry points (`refine_track_rule`, the analysis, `parity refine`) remove the baseline once. A single-hit entry
(`refine_rule` with rule 11) reads the whole of the signal it is given and does the same, so a re-pick on a whole track agrees
with the analysis; it costs one pass over the track per call.

Known limit: a stationary tone that is not hum cannot be told from hum. A kick body at exactly 50 or 60 Hz repeated on a grid at
one phase is such a tone. The estimate only reads quiet stretches, which keeps the tails out, but this case is not excluded by
principle and is the thing to watch on real stems. A mains hum whose phase drifts across the track (the mains frequency is not
exactly 50 Hz) is not stationary in this sense and is not removed.

## The numbers

Run (rule named in the first output line):

    cargo build --release -p drumspike-devtools
    uv run --no-project --with numpy,soundfile python tools/placement_invariance.py --synthetic --per 40 --rule 11 \
        --bounds tools/placement_invariance.bounds.json

Generated kick strokes of `tests/helpers.py`, seed 7. The track lines run the FULL track analysis (`service_tool core-analyze`) on
3 generated tracks of 20 s (81 hits, irregular gaps, another attack and phase for every stroke), with the offset or the hum added
to EVERY sample. Share of hits moved by 1 sample or more, early and late apart:

| line | version 10: moved / 2+ / 5+ | version 11: moved / 2+ / 5+ | version 11 early / late |
|---|---|---|---|
| track DC offset 1 % of the peak | 53.1 / 34.6 / 3.7 | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 |
| track 50 Hz hum 2 % of the peak | 65.4 / 54.3 / 25.9 | 1.2 / 1.2 / 0.0 | 1.2 / 0.0 |
| rule 10 against rule 11, unchanged audio | - | 0.0 / 0.0 / 0.0 | 0.0 / 0.0 |

The target of the ticket (under 5 % moved by 1 sample or more for DC and hum) is met on this corpus: 0.0 % and 1.2 %.

The window lines (40 hits cut from generated tracks, one batched file per line) for gain, polarity, noise, coarse time and
resample are version 10's lines to the digit under version 11, because their audio has no offset and no hum and the track is then
placed by version 10 itself (white noise 50 dB under the peak 32.5 %, gain +6 dB 7.5 %, 96 kHz resample 37.5 %; the others 0).
The two window lines of the offset and the hum (an offset added to one excerpt between zero guards) are not run for rule 11: a
baseline is a property of the track, and a per-excerpt offset is not what a stationary estimate sees. The delay line (the full
track analysis, 12 delays) is exact at every delay under both versions, early and late 0.

No value was fitted to a line: the quiet part is the median of the track's own stretch peaks, the 4 standard errors are the test
of the first form, and the 4-block minimum is the least count with which a spread across blocks can be read. The synthetic
tracks were made irregular after the first run found that a stroke repeated on a grid at one phase is a steady tone (the known
limit above); that is a change of the corpus to a played kit, not a value.

## What is not measured here

The real stems and ENST are on another host and were not reachable from the host of this change. The conditions of the verify of
#785 are therefore NOT shown here and must be measured with the data:

- (a) on the unchanged real excerpts, rule 11 equals rule 10 for 99.5 % of the hits or more per role;
- (b) the offset and the hum, applied to the whole stem and measured through the full track analysis (the track lines of the tool,
  without `--skip-delay`), under 5 % moved on the real session;
- (c) no line worse than version 10, noise and coarse time included (by construction they equal version 10's wherever the track
  has no baseline);
- (d) the fault runs as now (`tests/test_placement_invariance.py`).

The tool prints the track lines with `--rule 11` on real stems without `--skip-delay`, and the line "rule 10 vs this rule,
unchanged audio" is condition (a) through the full analysis. Before version 11 becomes the default rule: "no row worse" on the
confirmed hand-placed rows and ENST per-item identity or better. `tools/identity.py compare` for version 10 was not run on this
host (it needs `~/.config/drumspike/identity.toml`); version 10 is unchanged by construction (its code is not touched) and by
its golden rows (1 to 10, both margins, the walk and its trace), which did not change.

## Tests

`crates/core/src/refine/tests.rs`: a track without an offset and without hum (clean, and over two noise floors) has no baseline
and every hit is placed on the same bits by versions 10 and 11; an offset of the whole track moves many hits under version 10 and
almost none under version 11 (the test proves it can fail); a hum is found and removed at 50 and at 60 Hz; a stroke on a line of
zeros is placed on the same bits by versions 10 and 11, and its flipped copy on the same sample; the version is reachable by
number and is not `CURRENT`. The golden of the rules holds a row for version 11; it equals the row of version 10, because no
track of the golden corpus has an offset or a hum. `tests/test_placement_invariance.py`: version 11 meets its bounds section
`synthetic_rule11` (window lines and track lines), and version 10 (the removal switched off) exceeds it on the track offset and the
track hum line, and only those; the tool picks the section by the rule it runs and prints the rule version.

Two tests of the first form (a single stroke on an offset, a single stroke on hum) pinned a per-hit estimate that no longer exists
and are deleted; the track tests above cover the same invariants on a track.
