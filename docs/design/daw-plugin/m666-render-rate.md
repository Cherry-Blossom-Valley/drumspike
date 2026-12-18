# The playback renderer at another sample rate (#666)

A 96 kHz file in a 48 kHz project played at the right position and length, but as every second sample with no
filter: content above 24 kHz folded into the audible band. Since #666 the renderer converts such a source with a
band-limited filter before it plays it.

## Method

- `plugins/ara/src/resample.rs`: a Kaiser-windowed sinc (beta 9, about 90 dB stop band), 40 zero crossings per side
  counted at the cutoff. The cutoff is 0.96 of the lower of the two Nyquist frequencies. The filter weights are made
  once per phase and each phase is normalised to gain 1 at 0 Hz.
- Whole-number rates with a reduced ratio of at most 4096 phases (96000 to 48000, 44100 to 48000, 88200 to 48000)
  use an exact polyphase table: output sample `n` lies at input position `n * rin / rout` with no rounding. Other
  rates use 2048 phases and linear interpolation between two phases.
- Outside the source the signal is zero. The converted length is `round(frames * rout / rin)`.

## Where it runs

The conversion runs in `RenderInstance::rebuild`, on the host's main thread, the reader thread or the worker, never
on the audio thread. The rate is the CLAP process rate. The host calls `activate` with it, and `activate` builds the
table again, so a clip added before the activation is converted then. A converted copy is cached per source audio
and rate and freed when no clip of the renderer uses the source. The table that the audio thread reads holds the
converted audio with its rate set to the process rate, so the audio thread takes the same exact path as for a source
at the session rate: no filter, no allocation, no lock. A file at the session rate is not converted and plays byte
for byte as before.

## Position, length and delay

The kernel is symmetric and centred on the input position of each output sample. The conversion has no delay and
needs no compensation: converted sample `k` is the signal at time `k / rout`. A clip starts at
`round(start_play * rate)`, reads from `round(start_mod * rate)` in the converted audio and lasts
`round(min(dur_mod, dur_play) * rate)`, as for a source at the session rate. The check measures the first sample and
the length of each clip and finds them exact. Detection, hit positions and every file that leaves the plugin (MIDI,
spikes, audio spikes, the cache WAV) use the original samples and are not touched.

## Cost

- Memory: one converted copy of each source with another rate, `frames * channels * 4 * rout / rin` bytes (a
  5 minute stereo 96 kHz source: 115 MB at 48 kHz). The original stays in memory for the cache file and the analysis.
- Time: about `2 * 40 / g` multiply-adds per output sample (168 for 96 kHz to 48 kHz), in f64. A five minute stereo
  file takes some seconds on the thread that builds the table. The host's main thread waits for it when the first
  clip of such a source is added after the activation.

## Limits

- The table is built for one process rate. A host that changes the rate calls `activate` again, which converts again.
- The pass band ends near 0.9 of the lower Nyquist frequency (the transition band is about 3 kHz wide at 48 kHz).
  Content between the end of the pass band and the Nyquist frequency is attenuated.
- A clip that the DAW stretches still plays 1:1 (see `m640-render.md`).

## Check

Stage `render-rate` plays a 96 kHz and a 44.1 kHz tone file in a 48 kHz session through `ara-host render --dump
--no-compare` and measures the dump: tone level within 0.1 dB, the folded copy of the 30 kHz tone and everything but
the tones at least 60 dB down, position and length exact. The fault run `render-rate-fault` sets
`DS_ARA_RENDER_FAULT=nearest` (no conversion) and both files must fail.
