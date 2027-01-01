# The playback renderer (#640)

The plugin track was silent in the DAW: the DAW binds the plugin as ARA playback renderer and gives it no clip audio,
and the plugin passed its (empty) input through. Since #640 the plugin renders the clips itself.

## Rule

- An instance with the playback renderer role holds the clips the host added to it. A clip is a playback region with
  the audio of its source: `start_mod`, `dur_mod` (in the source), `start_play`, `dur_play` (in the song).
- In `process` the song position of the block is the CLAP transport (`song_pos_seconds`, 2^31 per second). The
  transport must play and have a seconds timeline; else the output is silence.
- Ratio 1.0 (#937): with `d = round((start_play - start_mod) * rate)`, source sample `j` plays at song sample `j + d`,
  the sample where the export puts a hit at `j`. The clip holds the samples with
  `start_mod <= j / rate < start_mod + min(dur_mod, dur_play)`, as the export does. A source with another rate than the
  process reads the source at `(s - d) / rate` (nearest sample). On an exact half sample offset the export alternates
  (ties to even), so there a hit can be 1 sample from its audio.
- Mono source to every output channel; with more channels, channel `c` to output channel `c`, nothing to a missing one.
  Overlapping clips are summed in the order the host added them.
- An instance without the role passes its first input channels through, as before.

## Real-time safety

The audio thread reads one table through two atomic counters and a pointer (`render::Published`). No lock, no
allocation, no file read, no row. The reader thread keeps the samples of each source in an `Arc` while it writes the
cache WAV. The table is built on the host's main thread (`addPlaybackRegion`, `removePlaybackRegion`, a region update),
on the reader thread (the audio of a clip arrives) or on the worker, and swapped in; the old table is freed when the
counter shows the audio thread outside `process`. A publisher that waits more than 2 s leaks the old table.

## Audio that is not read yet (#1018)

The samples come on a reader thread. A render that starts before the read ends (a bounce right after the load) used to
play silence for that clip. A role-model ARA plugin has the signal from the first block, so `activate` waits. It runs on
the host's main thread, before the table is built; `process` and the audio thread do not change.

- Waited for: a source of the instance's clips with samples access, not removed, not failed, no samples yet and its
  reader thread running. A failed read and a retry that is only planned are not waited for.
- The wait ends when nothing is pending, when no read moved for 500 ms, or after 2 s.
- All instances of the process share a budget of 3 s, so a project with many tracks cannot stall the host. The budget
  is whole again after 10 s without a wait.
- No lock is held while the thread sleeps. The report row `activate_wait` names the time, the reads still pending and
  the reason.

Limits: a read that takes longer than these bounds leaves the clip silent until it ends (the reader thread then builds
the table again, as before). A clip that the host adds, or samples access that it enables, after `activate` is not
waited for. No DAW was tried; the check uses the test host.

## What is not done

No stretch algorithm: a clip that the DAW stretches plays 1:1 up to the shorter length.

## One rule for the renderer, the export and the page (part 3)

The DAW run of 2026-12-07 showed `transformation_flags` 0 for every clip, also where `durationInPlaybackTime` differs
from `durationInModificationTime` (37.5 s in 49.48 s; 50.769 s in 51.269 s). The DAW export of the track matched the
source at lag 0 samples, so the DAW asks for no stretch: it draws the clip stretched, the sound is not. The rule:

- A clip without the timestretch flag is 1:1 everywhere. It covers `min(dur_mod, dur_play)` from its start. Song time
  of a hit = `start_play + (t - start_mod)`. A hit at or behind that length is not in the song: it is not exported
  (counted as in no region) and not drawn. One function, `deliver::clip_lengths`, sets both lengths to the shorter one;
  the export (`merge_regions`) and the rows of the page (`k = 1`, slice up to the shorter length) use it.
- A clip with the flag keeps the linear mapping `dur_play / dur_mod` and the old warning of the export dialog. The flag
  is kept per region (`timestretch` of the document) and is shown by `plugin_host_tempo` as `timestretch`.
- The stretched mark (M1c1, `region_stretched`: the flag or a length that differs) stays. Its text in the dialog says for
  a clip without the flag that the DAW shows it stretched and that Drum Spike plays and exports it at its own speed.
The samples of a source stay in memory for the life of the source (planar f32).

## Check

Stage `render`, `render-fault` and the three `render-early` stages (#1018) of `plugins/ara/check.py`; unit tests in `src/render.rs`. See the README.
