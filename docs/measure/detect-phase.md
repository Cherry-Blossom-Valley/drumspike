# Detection and the frame grid phase (#790)

The detector looks at a 10 ms frame grid. A hit that moves by a part of a frame changes the one-frame
spectrum and the split of its flux over two frames. Two hard decisions can then flip for a weak hit: the
shape-similarity rescue (the spectrum of one frame against the loud-hit template) and the peak test (one frame
of flux against the moving median, which a loud stroke 50 ms before lifts).

## The switch

`DRUMSPIKE_DETECT_PHASE_RULE=1` (read once at the edge, `RuleSet::phase`; unset is version 0, the shipped
detector, byte-identical). With 1 a candidate is judged on frames anchored at the hit, not at the grid:

- For a candidate at a local maximum of the grid flux, the flux is evaluated on a lattice of 9 samples within a
  quarter hop (216 samples) either side of the grid frame (the grid frame is on it). The anchor is the lattice
  frame with the largest flux; the grid frame wins a tie. The flux is the same quantity as today (a frame against
  the frame one hop before it), so `delta`, the moving median and the weak-flux limit keep their scale.
- The peak test reads the larger of the grid flux and the anchored flux against the grid median.
- Shape and level are read at the frames that today's rule reads at grid frames `i`, `i + 1` (and `i - 1` for
  the flux shape): at the anchor, the anchor plus one hop, the anchor minus one hop. With a grid anchor they ARE
  the grid frames (`frame_row` equals the spectrogram row; a unit test pins it). No limit changed: `sim_min`,
  `sim_gate_db`, `template_db`, `gate_db`.
- An earlier form that summed three grid frames blurred the shape: on 4 whole tom tracks it kept 862 hits against
  266 and added 596 with no reference onset. It was removed.

## Generated strokes (unit tests, `crates/core/src/detect/onset/tests.rs`)

Tom strokes, 16 per track: 4 loud strokes each followed 50 ms later by a weak one (12, 14, 16, 18 dB under), 4
weak strokes alone, 4 loud alone. Track 1: weak strokes of the loud shape. Track 2: weak strokes at 1.6 times the
pitch. Hit count at 16 frame phases (the track delayed by 0, 30, ..., 450 samples at 48 kHz):

| track | switch off | switch on |
|-------|------------|-----------|
| 1 | 16 15 15 15 14 16 16 16 16 16 16 16 16 16 16 16 | 16 at every phase |
| 2 | 16 16 16 16 16 16 16 15 15 15 16 15 15 16 16 16 | 16 at every phase |

The tests `the_phase_rule_counts_weak_strokes_at_every_frame_phase` (on) and
`the_frame_rule_loses_weak_strokes_at_some_frame_phase` (off, the fault run) pin this.

## The delay line

```
uv run --no-project --with numpy,soundfile python tools/placement_invariance.py MEASURE_DIR SAMPLES_ROOT \
    --per 1000 --delays 100,173,240,331 [--detect-phase]
```

`--synthetic` (generated kick strokes) gives 81 hits per delay, 100 % exact and 0 % lost, with the switch off and
on: that corpus has no weak stroke near a limit, so it shows no change. Real-stem figures are in the ticket
(aggregates only).
