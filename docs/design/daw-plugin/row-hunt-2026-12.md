# Row hunt, December 2026: actions on a DAW track with several audio files

Base: branch `fix/900-row-add-keep` at c19b501. The hunt wrote tests only. No product code changed.

Later state: findings 2 to 7 are fixed (#903, #904). The first open question is decided: only the changed loudness value goes to
the other files. The text below is the state that the hunt found.

## Method

- A row with 2 and with 3 audio files in host mode, against the real service (the page tests of `tests/e2e_app`).
- Each file has its own shift, loudness range, velocity cut, refine window, minimum gap, one hand velocity and one confirmed hit.
- For each action: the stored change of every file, page state against stored state, Undo, Redo and Undo again, and the
  exported spike positions of every file against its stored hits.
- A slow write is planted as the service behaves: one writer, a second writer gets 409. A refusal is planted on the last file.
- Each check has a plant proof (`test_row_hunt_more.py`, `test_the_checks_of_the_table_fire_on_a_planted_fault`).

Test files: `test_row_hunt.py` (the table), `test_row_hunt_faults.py`, `test_row_hunt_races.py`, `test_row_hunt_more.py`,
`row_hunt_support.py`. A red test carries `xfail(strict=True)` with the reason "found by the row hunt".

## Findings, by damage

### 1. Learn This and Forget This remove hits after a change of the refine window. Standalone: yes.

Change "Refine before" or "Refine after" in the Inspector. Do not analyze again. Press K or Shift+K on a hit. The track loses
hits: with K, in the test track, up to 10 of 14 hits go. The status line says "0 hits out". The guide (chapter 11) says Learn This never
removes a detected hit. A confirmed hit can be among the lost hits. Undo brings the hits back. A re-pick with the same
settings keeps all 14 hits, and after a new analysis K keeps them too.
The status line text and the case of a confirmed hit were seen with K.

- Tests: `test_row_hunt_more.py::test_learn_this_keeps_every_hit_after_a_changed_refine_window` (K and Shift+K),
  `...::test_standalone_learn_this_keeps_every_hit_after_a_changed_refine_window`, `test_row_hunt.py` cells `learn-this` and `forget-this`.
- Cause: `learn_filter::refilter_merge` dropped each stored hit with no hit of the new pick within 1 microsecond. The
  new pick uses the new window, so its hits have other times.
- Fixed (#902): a Learn step removes only a hit that the rule before the step added and the new pick has not. The service
  finds it by a pick with the old rule under the same settings. Every other hit stays; it takes the `filtered` mark of the
  pick hit of the same stroke (within 20 ms, one pick hit for one hit). The xfail marks are gone.

### 2. A second Sensitivity release during the first store reaches one file only. Standalone: yes (display).

Release the Sensitivity slider. Release it again while the first store runs. In a row, only the first file takes the new
value; the other files keep the old value and the old hits, so their export is wrong. The page also keeps the hits of
the first release, while the store has the hits of the second one. In the standalone app the page shows the same stale
hits.

- Tests: `test_row_hunt_races.py::test_a_second_sensitivity_release_reaches_every_file_of_the_row[overlap]`,
  `...::test_standalone_a_second_sensitivity_release_shows_the_stored_hits[overlap]`.
- Cause: `static/histograms.js` line 250, `hgStored` sets `s.base = null` while the next store waits in `s.want`.
  `hgPump` then finds no other files (line 194) and does not show the answer (line 198).

### 3. Learn Filter off on a row leaves the other files filtered. Standalone: no.

Forget This on a row turns the filter on in every file. Clear the "Filter" check box. Only the first file takes its hits
back. The other files keep their hits out of MIDI and spikes, and the box shows off. The box of such a file cannot be
reached: the Inspector stays on the first file. `m1b14-learn-row.md` says that the user turns Learn off on the other file
with the box of that file, and also that this box is off for a file that holds only copies.

- Test: `test_row_hunt_more.py::test_learn_filter_off_on_a_row_brings_back_the_hits_of_every_file`.
- Cause: `static/learn.js` line 852, the box calls `lnSetLearn` (line 743) for one file.
- Same shape, not tested: the threshold, Auto and Add controls of the Learn row. Remove Example, Flip and Forget All on
  one file are a stated limit of `m1b14-learn-row.md`.

### 4. Minimum gap, Snap to attack and the Re-analyze button reach the first file only. Standalone: no.

The row owns the detection settings (`m1b8-song-time.md`, section 4). A new minimum gap or "Snap to attack" goes to the
first file only, so Analyze All detects the other files with the old values. The Re-analyze button of the Inspector
analyzes the first file only. The guide says that this button stays whole-track; for the user the row is the track.

- Tests: `test_row_hunt_more.py::test_an_advanced_setting_reaches_every_file_of_the_row`,
  `...::test_the_re_analyze_button_analyses_every_file_of_the_row`.
- Cause: `static/inspector.js` lines 193 and 194 (the settings change the params of one file), line 240
  (`startAnalysis([name])`).
- Same shape, not tested: Split flams and Detection method.

### 5. The wait before an export does not cover a row re-pick. Standalone: not tested.

While a row re-pick is between two files, `flushEvents` answers. The export dialog and the export run use this wait, so
they can hand out one file with the new hits and one with the old hits. The test checks the wait itself, not the files
that the plugin prepares.

- Test: `test_row_hunt_more.py::test_the_wait_before_an_export_covers_a_running_row_re_pick`.
- Cause: `static/persist.js` lines 109 to 112 wait for hit edits and delayed writes, not for `HG.queue` or
  `hgRepickBusy()`.

### 6. A preset compares the first file only. Standalone: no.

When the first file of a row already has the note and the settings of the preset, the preset says that it changes no
track. The other files keep their own note and settings. Their MIDI export carries the other note.

- Test: `test_row_hunt_more.py::test_a_preset_reaches_the_files_that_differ_when_the_first_one_matches`.
- Cause: `static/hostdefaults.js` line 157, `hdPlan` reads the home file only.

### 7. A refused note leaves a part of the row changed. Standalone: no.

When the service refuses the note of one file, the files before it keep the new note and there is no undo step. A note
has no undo step at all, although `m1b8-song-time.md` section 10 names the note among the one-step row changes. A real
refusal of a note is rare: this call takes no writer guard.

- Test: `test_row_hunt_faults.py::test_a_refused_last_file_leaves_no_file_changed_or_one_undo_takes_it_back[note]`.
- Cause: `static/inspector.js`, `saveMetaNote` (line 247).

## Open questions, no test

- One loudness change (floor, ceiling or cut) gives every file the first file's floor, ceiling AND cut. The own values
  of the other files are lost, until Undo. `m1b8-song-time.md` section 4 says that the velocity cut is per file; section
  10 and the code comment (#555) say that Loudness goes to every file.
- A second change during a slow row re-pick or a slow loudness write is refused with "Nothing changed". No file changes.
  For two loudness fields, the success message of the first one can replace this refusal in the status line.
- K pressed directly after Delete can answer "Select a range or a hit first", because the delete lands later and takes
  the selection. Nothing is lost.
- Undo of a shift has no retry. A concurrent write refuses it, and the step stays on the stack.
- With a planted delay between two files of a row re-pick (no writer guard), a setting changed in that gap is
  overwritten by the stored params from the start of the re-pick (`rowRepick`, `static/histograms.js`). With the writer
  guard emulated this did not happen in 36 timings, so it is not a finding.

## The table

23 actions, each with 2 and with 3 files (46 cells): Sensitivity, floor, ceiling, cut, cut off, loudness handle, refine
before, refine after, shift, MIDI note, role, preset, Learn This, Forget This, Delete, nudge, add, toggle, range delete,
range nudge, box delete, box nudge, Re-analyze Selection. 42 cells passed in the hunt. The 4 `learn-this` and
`forget-this` cells were red (finding 1, fixed in #902).

## Not covered

- Velocity stalk drag, line and free drag, the velocity menu entries, hit drag with the mouse, confirm (Y).
- Recompute velocities, "Hits from" (follow), layers and samples, Analyze All with Keep edited hits on differing files.
- The Sensitivity slider drag and "Set in gap" on the histogram; Learn threshold, Auto, Add, Remove Example, Flip,
  Forget All; the Undo History menu.
- MIDI positions were not compared (the spike export uses the same stored hits). The files that the plugin prepares for
  drag and export are outside the page tests.
- A track that the DAW deletes completely (only a clip taken off a row was tested). Project close, switch, rename
  (issue 893) and Save: the host owns these in the plugin, and no page action was found for them.
- The page does not compare `rise` (a detector diagnostic) and hit ids.
