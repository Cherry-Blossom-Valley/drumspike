# Measure: placement baseline on the synthetic corpus (#778)

This page records the first bounds of the invariance lines on generated strokes. They are a baseline, not a target.
No rule changed and no rule version was added: the numbers are those of rule version 10.

Run:

    cargo build --release -p drumspike-devtools
    uv run --no-project --with numpy,soundfile python tools/placement_invariance.py --synthetic --per 40 \
        --bounds tools/placement_invariance.bounds.json

`--synthetic` uses the kick strokes of `tests/helpers.py` (the signal of `tools/parity/make_corpus.py`) with varied level,
attack and phase: 40 window hits and one 20 s track of 42 hits for the delay line. It has the kick role only. No real
session is in the repo; the numbers of real stems (snare and tom included) stay internal, see
[placement-v10.md](placement-v10.md). The bounds are in the `synthetic` section of the bounds file.

Lines added by #778: the delays 37 and 173 samples (the odd counts, with 1 to 7, 100, 240 and 331), and per delay the
share of hits moved by 1 or more, 2 or more and 5 or more samples, early and late apart (`early1`, `early2`, `early5`,
`late1`, `late2`, `late5`), next to `exact` and `lost`. Each line prints its checked hit count; a line with 0 hits fails.

Measured (rule version 10, seed 7, aggregates):

| line | hits | moved / 2+ / 5+ |
|---|---|---|
| gain -12 dB, polarity flip | 40 | 0 / 0 / 0 % |
| gain +6 dB | 40 | 7.5 / 2.5 / 0 % |
| DC offset 1 % of the peak | 40 | 60.0 / 17.5 / 2.5 % |
| 50 Hz hum 2 % of the peak | 40 | 77.5 / 27.5 / 5.0 % |
| white noise 50 dB under the peak | 40 | 32.5 / 0 / 0 % |
| coarse time -3, -1, +1, +3 ms | 40 | 0 / 0 / 0 % |
| 96 kHz resample | 40 | 37.5 / 10.0 / 0 % |

| delay line (1 to 7, 37, 100, 173, 240, 331 samples) | hits | exact | lost | early or late by 1+ / 2+ / 5+ |
|---|---|---|---|---|
| each of the 12 delays | 42 | 100 % | 0 % | 0 / 0 / 0 % |

Read: on clean generated strokes the delay line is exact at every shift, and the coarse time does not matter. The DC and
hum lines move many hits: the rule reads the stroke relative to zero, an offset or a slow wave moves the level it crosses.
The generated strokes have a slow attack and a pure shape, so these shares are higher than on real stems; the baseline
guards against a change that makes them worse, it does not say which share is right.

Faults that the tests plant (`tests/test_placement_invariance.py`): a placer 3 samples late fails `exact` and `late1`
on every delay; a placer 5 samples early fails `early5`; an analyzer that loses the hits fails `lost`; a placer that moves
every hit by 3 samples exceeds the DC, hum, noise and coarse-time bounds.
