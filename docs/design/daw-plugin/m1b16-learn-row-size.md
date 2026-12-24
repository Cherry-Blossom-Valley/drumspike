# M1b16: smaller Learn answers on a DAW track, Re-analyze Selection reads the copies

Ticket #610, follow-up of #587 (`m1b14-learn-row.md`) and #607 (`m1b15-learn-row-followup.md`, sections 2.1 and 3.1).
Base commit 3d4adf3. This note is phase 1: design and measures, no product code. The standalone app does not change.

Role models: Melodyne and Auto-Align 2. An action in the editor feels immediate. The user sees no change except speed.

Measures come from throwaway code that is not in any commit (release build, synthetic signals only). Setup "8 x 4":
8 DAW tracks of 4 audio files, 161 hits per file, 63 copied examples on each of the 24 peer files (the setup of #607).

## 0. Findings in five lines

1. The vectors are the size problem: one `learn` object of a peer file is 141 176 bytes, 141 099 of them in `learn.row`.
2. The vectors are NOT the time problem. On 8 x 4 one action (mark and 3 copies) takes 72 to 80 ms in the service. One undo of
   the 4 files takes 3 ms. On one row of 4 files with 3001 hits each the action takes 1779 ms, 1.7 s of it is the pick.
3. So the gain of Part A is memory and transfer, not a faster pick: the answers of one action go from 451 KB to about 32 KB,
   `tracks_get` from 3.4 MB to 43 KB, one undo step in the page from about 0.8 MB to a few KB.
4. Recommended: option a (light entries on the wire, vectors kept in the service for the life of the open project). Section 3.
5. Part B: the kept candidates cover the range in every measured case, but a whole-file pick must NOT be stored over the range
   run. Judge only the new hits of the range. Section 6.

## 1. Part A, question 1: which answers carry `learn.row` today

The `learn` object of a track is stored in `tr.extra["learn"]` and every answer copies it whole (`learn_json`,
`crates/app/src/learn.rs`). The sizes below are on a peer file of 8 x 4 (JSON bytes of the answer).

| Answer | Where in the code | Bytes | Of it `learn.row` |
|---|---|---|---|
| `track_learn_mark` on a file with copies | `learn.rs`, `learn_json` after `learn_edit` | 148 042 | 141 099 |
| `track_learn_flip` | `learn_edit` | 147 855 | 141 099 |
| `track_learn_remove` | `learn_edit` | 147 766 | 141 099 |
| `track_learn_forget_at` | `learn.rs:1241` | 141 227 | 141 099 |
| `track_learn_adopt`, also the refusal | `learn.rs:1529` and `learn_edit` | 147 780 | 141 099 |
| `track_learn_set`, `track_learn_set_events` | `learn_edit`, the object as sent | about 148 000 | 141 099 |
| `track_learn_forget` | the row is removed | small | 0 |
| `tracks_get`, all 32 files | `public_track` (`registry.rs`), called from `commands.rs:255` | 3 405 552 | 24 x 141 099 |
| `tracks_remove`, answer `tracks` and `snapshot` | `tracks.rs:881` and the full record | 3.4 MB with copies | the same |
| `project_open`, `project_get` | summary without tracks | 11 421 | 0 |
| `track_learn_scores`, `events_get`, `events_set`, `events_edit`, `analyze_status` | no `learn` key | 9 596, 6 463, 13, small, 2 395 | 0 |

The origin file of a mark holds no `row` (its answer is small). Any file that holds copies carries 141 KB. In a real session
every file can be both: a user marks on clips of different files, and each file then holds copies of the others (up to 3 x 141 KB).

One action on a row of 4 files calls 1 mark and 3 adopts. The four answers together are 451 375 bytes (8 x 4, action on the
origin) or 458 001 bytes (action on a file that holds copies). On the dense row (3001 hits per file) they are 837 399 bytes,
because the hits of each file (about 120 KB) come with the answer as well.

What the page reads of `learn.row` (all in `static/learn.js` and `static/analysis.js`):

| Reader | Field read |
|---|---|
| `lnRowCopies` (Learn section, "late" line of Re-analyze Selection) | `fps.length` of each entry (a count) |
| `lnRowGaps` (the "does not follow" hint) | `id`, `from`, `kind`, `at` |
| `lnRowUnused` (recipe hint) | the length of each vector in `fps` (`v.length !== want`) |

The page never reads one number of a vector and never reads `atk`. So `fps` and `atk` are dead weight on the wire.
Other readers of the vectors are in Rust only: `Foreign::of` (`learn_score.rs:443`), `check_learn`, the pick, the attack gate.

## 2. Part A, question 2: where the page keeps the vectors for undo

- `S.tracks[name].learn` is the answer object (`lnApply`, `learn.js:177`). It holds the vectors.
- `lnStep` (`learn.js:190`) makes one undo step with `before` and `after`, each a whole `learn` object, plus the hits before and
  after. An action on a row is one group step with one such step per file: 4 files, 8 `learn` objects.
- The undo stack holds at most 300 steps (`pushUndo`, `edit.js:102`). Measure in a JS engine: a parsed `learn` object with 63
  copies uses 99 KB of heap. One group step of 4 files therefore holds up to 0.8 MB. 300 such steps are 240 MB.
- Undo and redo (`lnApplyOp`, `learn.js:715`) call `track_learn_set` with the stored `learn` and the hits: request 450 129 bytes
  for 4 files on 8 x 4. The service validates it (`check_learn`) and stores it.
- `lnSetLearn` (filter on or off, threshold, Auto) sends the whole page `learn` object back (`learn.js:704`). A threshold drag
  release uploads 141 KB for a number.
- The Remove Track step (`trkdel`) holds the snapshot of the full record, so it holds the vectors too.

## 3. Part A, question 3: options

Measured before the change (release build, service only, no page or IPC time):

| What | 8 x 4 | One row, 3001 hits per file |
|---|---|---|
| mark (own file) | 18 ms | 432 ms |
| copy to one peer (`adopt`) | 18 to 21 ms | 447 to 452 ms |
| one action (mark and 3 copies) | 72 to 80 ms | 1779 ms |
| one undo (4 x `track_learn_set_events`) | 3 ms | 21 ms |
| one redo | 2 to 3 ms | not measured |
| `tracks_get` all files | 5.5 ms | not measured |
| `project_save` | 43 to 48 ms | not measured |
| parse of one 141 KB answer in the page engine | 0.4 ms | |
| parse of the 3.4 MB `tracks_get` in the page engine | 9 ms | |

The pick is the time (about 410 ms for 3000 hits, `m1b15` 1.4). The vectors cost about 1 ms per answer in the page and some
IPC copy time. The time gain of Part A is therefore small, about 5 to 15 ms per action and about 10 ms per project load on 8 x 4.
I could not measure the web view IPC (no plugin run in this phase). The real gain is memory and the size of every transfer.
A faster action needs a faster pick of the peers (they run one after the other, 450 ms each). That is not in this ticket.

### Option a: light entries on the wire, vectors in the service (recommended)

Rule. The service sends `learn.row` entries without `fps` and `atk`. An entry on the wire is
`{id, from, kind, at, n, dim, ref}`: `n` the number of vectors, `dim` the length of the first vector, `ref` a content id. The
service keeps the full entries in a store of the open project: `ref` (SHA-256 of the canonical full entry, first 32 hex
digits) to the full entry `{id, from, kind, fps, atk, at}`. The store is a field of `OpenProject` (`registry.rs`). It is not
in the document and not in the project file.

- Making the wire form: `LearnStore::light` (`crates/app/src/learn_wire.rs`). It adds each full entry to the store (if
  absent) and writes the light entry. It leaves a `learn` object without `row` as it is, byte for byte. It is called at
  `learn_json` (3 places), `public_track` (`tracks_get`) and the snapshot of `tracks_remove`.
- Reading it back: `LearnStore::expand`. A light entry (`ref`, no `fps`) is replaced by the stored full entry. The
  full entry is rebuilt from the store only, so the bytes are the stored ones, whatever the page did to numbers. If `id`, `from`,
  `kind`, `at`, `n` or `dim` of the light entry differ from the stored entry, the call is a 400 (the page changed the entry: it must send
  `fps`). An unknown `ref` is a 409 "the copies of this step are not in the service any more", nothing is stored. An entry
  WITH `fps` is accepted as today (agent, old page, test injection) and stored as sent. It is called at
  `track_learn_set_events` (before `check_learn`) and at `tracks_restore` (before the record is read).
- Undo and redo are `track_learn_set_events` with the `learn` of the step: light entries. The service swaps in the stored
  entries and stores the object. No audio is read, no vector is measured. This is the hard rule.
- Many peers share one entry. Peers of one origin with the same recipe hold equal vectors (measured: equal on 8 x 4). The
  content id is then equal and the store holds the entry once. 8 x 4 needs 8 entries, 1.1 MB, not 3.4 MB.
- The store grows by about 2.2 KB per copied example. It has no eviction while the project is open, because the undo stack of
  the page may need an old entry at any time. 10 000 examples are 22 MB.

Bytes after the change (the real answers of 8 x 4 with the two fields taken out and `n`, `dim`, `ref` put in; the real code
adds the hash time):

| What | Before | After |
|---|---|---|
| `learn` of a peer file | 141 176 | 1 067 |
| mark answer on a file with copies | 148 042 | 7 933 (6 404 of them are the hits) |
| the 4 answers of one action, 8 x 4 | 451 375 | about 32 000 |
| undo request of 4 files, 8 x 4 | 450 129 | about 4 000 plus the hits |
| `tracks_get`, 32 files | 3 405 552 | 42 937 |
| page heap for one group step of 4 files | about 0.8 MB | a few KB plus the hits |
| project file | 6 435 220 | 6 435 220 (the file keeps the vectors) |

Size of the change: Rust about 160 lines (a new module `learn_wire.rs` of about 110 lines, the field and 8 call sites
50 lines), JS about 10 lines (`lnRowCopies` reads `n`, `lnRowUnused` reads `dim`, both with the old form as fallback), docs
about 8 lines, tests about 260 lines.

The hash costs time: about 0.7 ms per entry on this machine (the serialise of one entry is 0.45 ms, the hash less). `tracks_get`
of 8 x 4 hashes 24 entries, so about 17 ms more in the service. Phase 2 measures it and may keep the content id in a cache
beside the entry. The saving in transfer is larger than that cost.

Byte equality after undo. The project is saved from the document in the service. The document is unchanged by option a: the
full entries stay in `tr.extra`. An undo stores the stored full entry, so the document is the one before the action. Measure
today: the file after "action, undo, save" equals the file before, except the `modified` stamp. Two saves with no change in
between also differ in that one key. So the test compares the file with the `modified` key taken out (the same rule for before
and after). `clean_if_saved` (`registry.rs`) compares the open document with the saved document, so an undo back to the saved
state still clears the dirty flag.

### Option b: the page keeps vectors only in the undo step

The answers are small (the same bytes as option a). The undo step needs the vectors, so before each action the page fetches the
`learn` of every file of the row with a new read command (about 450 KB for 4 files), and an undo sends them back. The upload of
an undo stays 450 KB, the stack memory stays 0.8 MB a step, and there is a new command. Size: about 90 lines JS, 30 lines Rust.
It does not solve the problem it was made for. Not recommended.

### Option c: each vector once per DAW track in the project file

Peers refer to the origin: an entry `{id, from, kind, at, same_as}` without `fps`; the vectors stay on the origin file. Measured
file sizes: 6 435 220 bytes now, 398 932 without any copy, so about 1 527 724 with one copy of the vectors per DAW track.
Effects:

- Project format: a new entry shape in `learn.row`. The pick, the analysis job, the re-pick and Re-analyze read `learn` from
  one track only (`Foreign::of(learn)`); a peer then needs the origin track too. About 8 call sites change. About 250 lines.
- An old app that opens the file reads an entry without `fps`. `Foreign::of` leaves it out without an error, so a peer loses its
  copies silently. A later `check_learn` (any Learn command on the file) says "every `row` entry needs `fps`". That is a silent
  loss in the old app, so a format version bump would be needed.
- Byte equal after undo holds only while the origin still holds the vectors. A Remove Example on the origin, then an undo on the
  peer, then an undo on the origin: the order of the undo steps decides. It needs extra rules.
- It does not shrink answers or the undo step unless it is combined with a.
- It saves 4.9 MB of disk on this extreme project and about 0 ms of time (a save is 48 ms).

Not recommended now. It can follow as its own ticket if the project file size is a problem. The store of option a does not
conflict with it.

### Recommendation: option a

For option a, the four questions of the brief:

- OLD page, new answer. The page of main reads `fps` only to count (`lnRowCopies`) and to compare lengths (`lnRowUnused`). With
  light entries it counts 0 copies: the "late" line after Re-analyze Selection and the recipe hint do not show. The "does not
  follow" hint (`id`, `from`, `kind`, `at`) works. An undo sends back the light entries and works. Nothing is lost. The page is
  in the plugin bundle, so an old page with a new service happens only with a stale browser tab on the bridge.
- The agent API. `track_learn_*` answers and `tracks_get` show light entries (`n`, `dim`, `ref`, no `fps`, no `atk`). The
  documentation (`docs/agent-api.md`, the Learn paragraph) and the registry descriptions of `track_learn_adopt` and
  `track_learn_set` get one sentence. `track_learn_set` takes light entries (resolved) and full entries (as today). An agent
  that builds a `learn` object from `tracks_get` works. No agent needs the vectors: they are a derived measure. No new MCP tool.
- Project closed. The store is a field of the open project, so it goes with it. The page loads the project again after an open
  (`loadProject` empties the undo stack, `session.js:163`), so no step refers to a store that is gone.
- Save as. The same open project stays under the same session id (`lifecycle.rs`), so the store and every step stay valid.
- Service restart (plugin unload and restore). The store is empty and the page is loaded again, with empty undo stacks. If a
  page ever sent an old `ref`, the answer is the 409 above and the step stays on its stack (the page of #587 leaves a refused
  step in place, `lnApplyOp` with `wait`). A hand test with a stale step is in the test list.
- A ref is also valid after Remove Track: the removed record keeps light entries, and its undo reads the store.

## 4. Part A, question 4: standalone

Without host mode no file has `learn.row`. `LearnStore::light` and `LearnStore::expand` return a `learn` object without `row` as it is.
No answer of the standalone app changes by one byte. The new code is not called with a `row`. Twin tests that pin it:

- `crates/app/tests/learn_row.rs::a_file_without_copies_is_unchanged_and_adopting_leaves_the_origin_alone`
- `crates/app/src/learn/tests.rs` and `crates/app/tests/learn.rs` with no expected value changed
- `tests/e2e_app/test_host_learn_row.py::test_the_standalone_twin_marks_one_track_with_one_plain_undo_step_and_never_calls_adopt`
  and `::test_the_standalone_message_of_a_mark_is_the_old_one`
- `tests/e2e_app/test_learn_guard.py` and `tests/e2e_app/test_learn.py`
- `tools/identity.py` golden part: 0 items differ (run in phase 2)
- new twin in phase 2: `a_learn_answer_without_copies_is_the_stored_object_byte_for_byte` (section 5)

## 5. Part A, question 5: tests of phase 2, each with its red fault

| Test | Red when |
|---|---|
| `crates/app/tests/learn_wire.rs::an_answer_on_the_8_by_4_project_carries_no_vectors_and_stays_under_its_size_bound` | The pin of the size. Bounds: a mark answer on a file with copies at most 16 KB, the 4 answers of one action at most 64 KB, `tracks_get` at most 100 KB. Fault `wire-off`: the strip is skipped, the answer is 148 KB. |
| `...::undo_and_redo_give_the_project_bytes_of_the_first_time` | Save, action (mark and 3 copies), the page-shaped undo with the light `before` objects, save: the file with the `modified` key taken out equals the first one. Redo: equals the file after the action. The origin audio is hidden (the file is renamed) while undo and redo run, so a rebuild of vectors would fail. Fault `measure-on-undo`: undo measures the vectors again. |
| `...::an_unknown_ref_is_refused_and_nothing_is_stored` | A 409 and the `learn` of the file is byte equal before and after. Fault: the unknown entry is dropped and the rest stored. |
| `...::a_light_entry_that_the_page_changed_is_refused` | A 400 when `kind`, `id`, `from` or `at` differ from the stored entry. Fault: the page's value wins. |
| `...::an_entry_with_vectors_is_still_accepted_and_stored_as_sent` | Agent and old page. Fault: the service refuses full entries. |
| `...::the_store_belongs_to_the_open_project` | After close and open the old `ref` gives 409; after save as it still works. Fault: a global store. |
| `...::the_wire_form_of_every_track_expands_to_the_stored_object` | `learn_from_wire(learn_for_wire(l)) == l` for all 32 files of 8 x 4. Fault: `n` or `dim` wrong, or a key order change. |
| `...::a_removed_track_with_copies_comes_back_with_its_vectors` | `tracks_remove` with a snapshot, then `tracks_restore`: the record is equal. Fault: the snapshot is light and the restore does not expand. |
| `...::a_learn_answer_without_copies_is_the_stored_object_byte_for_byte` | The standalone twin: mark, remove, flip, set, `tracks_get` on a file with marks only. Fault: the wire function re-orders keys or adds `n`. |
| `tests/e2e_app/test_host_learn_row.py::test_the_page_holds_no_vectors_and_one_undo_restores_the_copies` | The page object has no `fps`; the JSON of the undo step is under 10 KB; after undo and redo the service holds 63 vectors again. Fault: the page keeps `fps`. |
| `...::test_the_copies_count_and_the_recipe_hint_read_the_light_entry` | The count in the Learn section is 63 and the recipe hint shows for a wrong `dim`. Fault: the reader still uses `fps.length`. |
| `...::test_the_standalone_twin_has_no_light_entry` | A plain page never sees `ref`. Fault: the strip runs without `row`. |

`tests/e2e_app/test_host_learn_row.py` line 529 injects `row` with `fps` into the page. It stays valid (the old form is read).

## 6. Part B: Re-analyze Selection on a file with copies

### 6.1 Do the kept candidates cover the range

Code path today (`crates/app/src/reanalyze.rs`):

1. The range run detects again on the slice `[t0 - 0.1 s, t1 + 0.1 s]` (`analyze_prepared_cands`) and keeps the hits inside the range.
2. Rule 5 judges each new hit by the example TIMES of the file only (`example_times`, 30 ms). It reads no score.
   The copies hold vectors and no times (`learn.row`, `Foreign`), so they never take part.

The normal Learn pick (`learn_refilter_plan`, `histogram.rs:455`) works from `kept_detection`, the candidate file
`Analysis/<track>/candidates.bin`. That file holds EVERY candidate of the whole audio (each record has a `kept` flag and a gate;
`candidates.rs`). Its key is the source, the mix and the detector chain, not the sensitivity (`candidates_key`). So after any
whole-file analysis the kept candidates cover every time of the file, for every sensitivity.

Measure: 2 files, 80 kicks, 80 bleed hits, quiet ghost hits and noise. Six ranges (3 s, 1.8 s, 2.5 s, 1.9 s, 3 s, 3.2 s) on a file that holds copies,
five combinations of the sensitivity of the analysis and of the range run (50 and 50, 20 and 20, 120 and 120, 50 then 120, 120
then 20). Each range hit is compared with the hits of the normal pick at the current params (`track_repick`, not stored):

| Count | Result |
|---|---|
| range hits checked | 106 + 100 + 144 + 144 + 100 = 594 |
| equal to a pick hit within 1 microsecond | 594 |
| within 1 ms but not equal, or with no pick hit | 0 |
| pick hits in the range that the range run lacks | 0 |
| range hits with a kept candidate within 30 ms | 594 |

So on the synthetic signal the answer is yes, in every case. I could not measure it on real audio (internal data only). Two cases
are named where the proof does not hold, and the status line of #607 stays for them (and only for them):

- A. No kept detection: `Analysis/<track>/candidates.bin` is missing or stale (a relinked or changed source that was not
  analysed again). `pick_inputs` answers 409. A range run still works (it detects on the slice). All new hits are unjudged.
- B. A new hit with no pick hit within 1 microsecond (the slice sees a flux or weak-flux limit that the whole file does not,
  for example a very short range at a quiet passage). Measured 0 times, but possible on real audio. That hit is unjudged.

### 6.2 What Re-analyze Selection stores then

Only the range changes. The whole-file pick is NOT stored, for this measure: with the analysis at sensitivity 120 and the
current params at 20, a whole-file merge (`refilter_merge`) would drop 352 hits OUTSIDE the six ranges (they have no pick hit
at the current params). `refilter_merge` then also dropped a stored hit that had no pick hit (changed by #902). Both broke the rule that
hits outside stay byte equal and that no hit is lost silently.

The rule (phase 2):

1. Range run as today gives `picked` (hits inside the range; edited hits merged by `keep_edited`).
2. If the file holds copies and `pick_runs(learn)` (the filter is on, or the Add line is on): compute the plan of the normal
   pick over the list `outside + picked` (`learn_refilter_plan` takes the list as an argument; about 15 lines moved, no change
   of arithmetic). The plan is not stored.
3. For each hit of `picked` that is not edited: find the pick hit of the same stroke (#902: the same time, else the
   nearest free one within 20 ms). Take its `filtered` flag
   (set or cleared). The `learned` flag is taken only for a hit that rule 5 marks (own times), as today.
4. A hit with no pick hit keeps the flags of rule 5 and is counted in `unjudged`.
5. Hits outside the range, edited hits and hits the user placed are copied as they are (the same code as today). The Learn
   pick never adds a hit here: no `forced` hit and no Add-rule hit is stored by Re-analyze Selection. `n_new` is the count of
   the range run, as today.
6. The answer gets `judged` (hits judged by the pick), `out` (of them filtered) and `unjudged`. These keys exist only when step
   2 ran. The standalone answer has no new key.
7. Hits that Learn takes out stay in the document, grey (`filtered`). Learn never removes a hit.

Cost: one pick of the file after the range run. Measure: 432 ms for a file of 3001 hits (the same pick as a mark). A file with
copies thus needs about 0.4 s more for Re-analyze Selection on a dense file. Phase 2 measures it on this change.
Risk to check in phase 2: `reanalyze_selection` holds the store guard (`begin_write`), and `pick_inputs` calls `check_idle`,
which answers busy while `jobs.storing`. The plan must run with a variant that skips that one check, because this caller holds
the guard. A test of the whole path finds a 409 at once if it is missed.

### 6.3 The guard of #607

Today a Re-analyze Selection of the own file asks the Keep dialog only when edited hits are in the range (the existing guard
of the own file). The Learn guard (`lnGuard`, the limit of #607) runs after a Learn step. A Re-analyze Selection is the user's
own action on that file, it changes only the range the user selected, and the filtered hits stay in the document. My reading:
no new dialog and no refusal. The page tells the result in the status line: "N of M new hits are out by the Learn marks of this
audio file" when `out` is above 0, and the old line "N new hits ... not judged by the copies" only when `unjudged` is above 0
(cases A and B). This asks least often and loses no hit: a hit that is out is grey and comes back with the rule. The #607 line
moves from "the file holds copies" to "the service says `unjudged`".

### 6.4 Undo

One step. `runReanalyzeSelection` pushes one step `reanalyze` with the hits before and after (`analysis.js`). The flags are
part of the hits, so the undo gives the old hits byte for byte. The `learn` objects do not change, so nothing else is in the step.

### 6.5 Standalone

Step 2 runs only when the `learn` object holds `row` (host mode makes it). A file without copies takes the code of today:
rule 5 only, no pick, no new key. The twin tests: the existing `tests/e2e_app/test_host_learn_row.py::test_the_standalone_re_analyze_selection_message_is_the_old_one`
and `crates/app/tests/reanalyze.rs` (4 tests, no expected value changed), and the new `a_range_run_on_a_file_without_copies_runs_no_pick` below.
The host test `test_re_analyze_selection_on_a_file_with_copies_says_how_many_new_hits_the_copies_did_not_judge` changes its
expected line (it is a host test).

### 6.6 Tests of phase 2

| Test | Red when |
|---|---|
| `crates/app/tests/learn_row.rs::a_range_run_on_a_file_with_copies_judges_the_new_hits_by_the_copies` | A file of kicks and bleed hits, the rule "bleed out" copied from another file. After the run the bleed hits of the range are `filtered`. Fault `no-judge`: they are not. |
| `...::the_hits_outside_the_range_stay_byte_equal_when_the_copies_judge` | The analysis at sensitivity 120, the run at 20: the hits outside equal the list before. Fault `whole-file-merge`: the plan is stored, outside hits change (352 in the measure). |
| `...::edited_and_placed_hits_in_the_range_are_never_taken_out` | Keep edited on; an edited hit on a bleed spot keeps its flags. Fault: the copies filter it. |
| `...::a_new_hit_that_the_pick_lacks_stays_and_is_counted_unjudged` | The candidate file is removed (case A): all new hits stay, `unjudged` equals `n_new`, rule 5 flags apply. Fault: the hits are dropped as `refilter_merge` does. |
| `...::the_answer_counts_judged_out_and_unjudged` | The three counts add up to the range hits; the keys are absent without copies. Fault: a count off by the edited hits. |
| `...::a_range_run_on_a_file_without_copies_runs_no_pick` | Standalone twin: the answer has no new key and the hits equal the ones of rule 5 (same list as the test at base). Fault: the pick runs without `row`. |
| `...::a_range_run_while_the_store_guard_is_held_can_plan` | The path of 6.2 does not answer 409 busy. Fault: the plan uses the checked entry. |
| `tests/e2e_app/test_host_learn_row.py::test_re_analyze_selection_on_a_file_with_copies_is_one_undo_step_with_the_old_bytes` | The hit list after undo equals the list before, one undo step. Fault: the flags are a second step. |
| `...::test_the_status_line_says_how_many_new_hits_the_copies_took_out` | The line names `out` of `n_new`. Fault: the old "not judged" line shows. |
| `...::test_the_unjudged_line_shows_only_when_the_service_says_so` | No line when `unjudged` is 0. Fault: the page still tests `lnRowCopies`. |
| `...::test_the_standalone_re_analyze_selection_message_is_the_old_one` | Existing, unchanged. |

## 7. Gate mapped to tests (phase 2)

| Gate line | Test |
|---|---|
| Design note accepted | this note |
| A test per point that fails for its named reason | sections 5 and 6.6 |
| Undo test that compares the project bytes | `learn_wire.rs::undo_and_redo_give_the_project_bytes_of_the_first_time` |
| Size pin | `learn_wire.rs::an_answer_on_the_8_by_4_project_carries_no_vectors_and_stays_under_its_size_bound` |
| `tools/identity.py` golden part | 0 items differ |
| `cargo test --workspace --no-fail-fast`, clippy `--all-targets`, `uv run pytest -q`, `plugins/ara/check.sh all` | once before hand-back; only `standalone-diff` may fail in the last |
| No system drag, event, panel or pasteboard in any stage | the tests above use none |

## 8. Readings I took (for the coordinator)

1. The time gain of Part A is small (5 to 15 ms per action on 8 x 4). I kept the aim (speed) and name the pick of the peers as
   the real time. Option a is chosen for memory and transfer, with one more reading: a faster action needs its own ticket.
2. The undo bytes are compared with the `modified` key taken out. Two plain saves already differ in that key.
3. A light entry whose `id`, `from`, `kind` or `at` differ from the store is a 400, not a silent merge.
4. Re-analyze Selection judges only; it adds no hit. The pick is never stored whole.
5. No new dialog for Re-analyze Selection; the own-file guard stays as it is.
6. `dim` is the length of the first vector. An agent-made object with mixed lengths in one entry is read by the service as
   before; the page hint is then a count only.

## 9. What I could not measure

- The web view IPC and the page time of one action in the plugin (no plugin run, the owner may use a DAW).
- The time of the hash in `tracks_get` (estimated 17 ms for 24 entries; phase 2 measures).
- Case B of 6.1 on real audio, and the pick time on a real dense file with room noise.
- The redo, `tracks_get` and save times on the dense row.

## 10. Rulings of the coordinator (phase 2) and what was built

- R1: option a is built. Options b and c are not built. Option c stays above as "not now", with its numbers.
- R2, unknown `ref`: a 409, nothing stored, no partial store (`an_unknown_ref_is_refused_and_nothing_is_stored`). The page keeps the step
  on its stack and shows one line: "Undo is not possible for this step: the Learn data of the DAW track is no longer in memory"
  (`test_an_undo_after_the_service_forgot_the_copies_says_so_and_keeps_the_step`). For a group the line replaces the generic one.
- R2, bound of the store: the store drops no entry while the project is open, because the page's undo stack may need any entry and the
  service cannot know which. It never drops an entry that a stored `learn` refers to. Measured on 8 x 4: 8 entries, 1 128 776 bytes at
  the start; after 50 actions 89 entries, 4 522 909 bytes. The 50 actions here are the worst case: each marks a bleed hit inside the
  range of the first mark, so the copy of that mark changes and is stored again (about 70 KB an action). The test bound is 8 MB. A
  closed project frees the store.
- R2, who gets full entries: answers are light for everyone in host mode. A full entry that is sent in is accepted and stored as sent
  (`an_entry_with_vectors_is_still_accepted_and_stored_as_sent`). `docs/agent-api.md` says so.
- R2, standalone: without `learn.row` every answer is the stored object byte for byte
  (`a_learn_answer_without_copies_is_the_stored_object_byte_for_byte`). No expected value of a standalone test changed.
- R3: built as section 6.2. No new dialog. The line of #607 shows only when `unjudged` is above 0.
- R4: `pick_inputs_with(.., idle_check)` and `learn_refilter_plan_on(.., hits)` skip the one `check_idle` because the caller holds the
  store guard (test `a_range_run_while_the_store_guard_is_held_can_plan`). Lock order, outer to inner: the store guard of the
  project (`begin_write`, held by `reanalyze_selection`), then the project mutex (`lock(&op)`, taken in short parts, never held
  across the plan), then the mutex of the copy store (a leaf: `light` and `expand` take no other lock). The plan takes the project
  mutex itself and no store guard, so no lock is taken twice.
- R5: the slow pick is not in this ticket. The numbers of section 3 stay as measured: one action on a row of 4 files with 3001
  hits each takes 1779 ms, 432 ms for the mark and about 450 ms for each copy.
- The plugin command list (`ALLOWED` in `plugins/ara/src/editor.rs`) needs no new entry: no new command was added.

### Measures after the change (the same code as section 3, release build)

| What | 8 x 4 before | 8 x 4 after |
|---|---|---|
| `learn` of a peer file | 141 176 B | 1 083 B |
| mark answer on a file with copies | 148 042 B | 7 949 B (6 404 B are hits) |
| the 4 answers of one action | 451 375 B | 31 219 B |
| undo request, 4 files | 450 129 B | 29 850 B (hits included) |
| `tracks_get`, 32 files | 3 405 552 B, 5.5 ms | 43 320 B, 14.8 ms (the hash costs about 9 ms) |
| one action (mark and 3 copies) | 72 to 80 ms | 73 to 81 ms |
| one undo, one redo | 3 ms, 2 to 3 ms | 4 ms, 4 ms |
| project file | 6 435 220 B | 6 435 252 B (the vectors stay in the file) |

On the dense row (3001 hits per file) the 4 answers of one action are 420 099 B (before: 837 399 B); the action takes 1777 ms (before: 1779 ms).
The times do not change, as predicted. The gain is memory and transfer. The 3 ms of the page engine for a 3.4 MB parse and the 0.8 MB heap of
one undo step are gone with the vectors; the web view IPC was not measured.

## 11. Review round 1 (head 43cc600): what changed

- **F1, the plugin archive (data loss, fixed).** The plugin keeps a document archive beyond one life of the service. `settings_of`
  (`plugins/ara/src/service.rs`) read `tracks_get`, and `learn` is a setting, so the archive kept LIGHT entries. After a reload of
  the DAW session the new service has an empty store, so a light entry named a store that was not there. Fix: the service has
  `Service::tracks_get_full` (not a command, so the page and the agent API cannot reach it). It is `tracks_get` with every `learn.row`
  expanded from the store. `settings_of` uses it. Everything that the plugin keeps beyond one life of the service holds FULL
  entries. The archive size for this field is back to the size of main: 141 176 bytes for each file with 63 copies, 3.4 MB for the
  24 peer files of 8 x 4. That is accepted.
  Places of `plugins/ara` that read an answer of the service (the lines are of head 43cc600):
  - `service.rs:884` (`without_role_noops`): reads `role`, `role_source` of `tracks_get`: safe, no `learn`.
  - `service.rs:1004` and `service.rs:1530`: `tracks_remove` with a snapshot, then `tracks_restore` of the same row in the same call
    (the new record, else the old row back). The store of that service holds the entries (the snapshot made them light), and
    nothing is kept across a restart: safe.
  - `service.rs:1092`: reads `role` and `note` of `tracks_get`: safe.
  - `service.rs:1567`: reads `status`, `role`, `note` of `tracks_get`: safe.
  - `service.rs` `restore` and the first-round overlay: they lay the archive over a record with `overlay_settings`. With full
    entries from the archive of this build this is safe. Fixed: the defence below.
  - `settings_of`: fixed (`tracks_get_full`). Its callers (`lib.rs:913, 927, 937, 1006, 3409`) keep the map in the document.
  - `prepare.rs:1119`: `tracks_get` for the follower refresh and the notes: no `learn`, safe.
- **F1, the defence on restore.** An archive entry of `learn.row` without vectors (a light entry that an earlier build wrote) is no
  copy. `overlay_settings_report` leaves it out, the track is made without that copy, and the log row `doc_restored` carries
  `dropped_copies` (`<track>: <mark id> of <origin file>`). Nothing else of the track is lost. The page shows the "does not follow"
  hint for that audio file, because the origin still holds the mark. Tests in the plugin crate:
  `an_archive_keeps_the_copies_with_their_vectors_and_a_new_service_restores_them` (red with `DS_ARA_ARCHIVE_FAULT=light`, the
  archive keeps the answer of `tracks_get` as it is) and `a_light_entry_in_an_archive_drops_only_that_copy_and_the_report_names_it`.
  No stage of `check.py` was extended: a stage that stores and restores an archive in a new process would need more than about 80
  lines. The two unit tests make a new service from the stored settings, which is the same step.
- **F2.** `tracks_restore` checks a restored `learn` that holds a `row` with `check_learn`, after the expand. A hand-made entry
  `{id, from, kind}` is a 400 and nothing is stored (`a_restored_entry_without_vectors_is_refused_and_nothing_is_stored`).
- **F3.** The test `a_flag_that_an_own_forget_example_set_is_not_cleared_by_the_copies` builds a pair of hits 22 ms apart, an own
  Forget example on the second one, so rule 5 takes the first one out by its example time. It is green without a change of the code:
  the pick of the copies takes that hit out too. The code stays as it is. I could not build a case on a synthetic file in which the
  plan calls a hit good that rule 5 took out by an example time.
- **F4.** When `unjudged` and `out` are both above 0 the line shows both counts.
- **F5.** The changed-entry test also covers `dim` and a missing `ref`. The rule of the counts: edited hits are not judged and
  not counted, so `judged + unjudged` is `n_new` minus the edited hits of the range
  (`the_answer_counts_judged_out_and_unjudged`, with one edited hit in the range).
- **F6.** The content id hashes the numbers directly (`feed`, about 35 lines), with no JSON text. Equal content gives an equal
  id. `tracks_get` of 8 x 4 takes 5.0 ms (it was 14.8 ms in the first version, 5.5 ms on main).
- **Behaviour change in host mode.** An undo or a redo of a plain step whose `learn` holds light copies now waits for the service
  (`lnApplyOp` answers its promise, as inside a group). A refused one leaves the step on its stack. A step without light copies,
  and every standalone step, answers nothing, as before.
