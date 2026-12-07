# The playback renderer (#640)

The plugin track was silent in the DAW: the DAW binds the plugin as ARA playback renderer and gives it no clip audio,
and the plugin passed its (empty) input through. Since #640 the plugin renders the clips itself.

## Rule

- An instance with the playback renderer role holds the clips the host added to it. A clip is a playback region with
  the audio of its source: `start_mod`, `dur_mod` (in the source), `start_play`, `dur_play` (in the song).
- In `process` the song position of the block is the CLAP transport (`song_pos_seconds`, 2^31 per second). The
  transport must play and have a seconds timeline; else the output is silence.
- Ratio 1.0: song sample `s` of a clip (clip start `cs = round(start_play * rate)`) plays source sample
  `round(start_mod * source_rate) + (s - cs)`. The clip covers `min(dur_mod, dur_play)` seconds. A source with another
  rate than the process reads the source at `start_mod + (s - cs) / rate` (nearest sample).
- Mono source to every output channel; with more channels, channel `c` to output channel `c`, nothing to a missing one.
  Overlapping clips are summed in the order the host added them.
- An instance without the role passes its first input channels through, as before.

## Real-time safety

The audio thread reads one table through two atomic counters and a pointer (`render::Published`). No lock, no
allocation, no file read, no row. The reader thread keeps the samples of each source in an `Arc` while it writes the
cache WAV. The table is built on the host's main thread (`addPlaybackRegion`, `removePlaybackRegion`, a region update),
on the reader thread (the audio of a clip arrives) or on the worker, and swapped in; the old table is freed when the
counter shows the audio thread outside `process`. A publisher that waits more than 2 s leaks the old table.

## What is not done

No stretch algorithm: a clip that the DAW stretches plays 1:1 up to the shorter length. Part 3 of #640 (one rule for
the renderer and the song-time export, a note in the page) waits for a DAW run with the new report rows.
The samples of a source stay in memory for the life of the source (planar f32).

## Check

Stage `render` and `render-fault` of `plugins/ara/check.py`; unit tests in `src/render.rs`. See the README.
