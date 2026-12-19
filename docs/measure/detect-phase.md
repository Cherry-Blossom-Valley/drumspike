# Detection and the frame grid phase (#790)

The detector looks at a 10 ms frame grid. A hit that moves by a part of a frame changes the one-frame
spectrum and the split of its flux over two frames. Two hard decisions can then flip for a weak hit: the
shape-similarity rescue (the spectrum of one frame against the loud-hit template) and the peak test (one frame
of flux against the moving median, which a loud stroke 50 ms before lifts).

## The switch

`DRUMSPIKE_DETECT_PHASE_RULE=1` (read once at the edge, `RuleSet::phase`; unset is version 0, the shipped
detector, byte-identical). With 1:

- Shape and level of the rescue are taken over the frames `i..=i+2` together: the filtered magnitudes are summed
  in linear units, then the same log and L2 norm as before. The level is the energy of the span. Both sides of
  every limit are measured the same way (a level is compared with the reference quantile of the same measure; the
  template is the median of shapes of the same kind), so `gate_db`, `sim_gate_db`, `template_db` and `sim_min`
  keep their value. No limit was tuned.
- The peak test passes a frame when the flux of it and of one neighbour together is at least the sum of the two
  medians plus `delta`. `delta` keeps its scale because both sides gain the same second frame. Every frame that
  passes the one-frame test still passes; the frame of a peak is picked as before.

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
on: that corpus has no weak stroke near a limit, so it shows no change. The loss shows on real stems; the figures
are in the ticket (aggregates only).
