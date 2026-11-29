# M1b15: follow-up points of the Learn rule on a DAW track

Ticket #607, follow-up of #587 (`m1b14-learn-row.md`). Base commit dd9956d. This note decides the design first and holds the
measures that decide the scope. The code follows in phase 2. The standalone app does not change.

Role models: Melodyne and Auto-Align 2. An action on one item never damages another item silently. The user sees one clear line
and has one button.

## 1. Part A: the check before the copy (point 1)

### 1.1 The rule in five lines

1. Before `track_learn_adopt` stores a copy on a peer audio file, the service runs the pick of that peer with the new rule in memory (a dry run).
2. It uses the ONE guard rule of today: the step takes out (or adds) more than `max(10, 25 % of the live hits before)` hits.
3. Over the limit, and no `force`: the service stores nothing on the peer and answers `refused` with the counts. The own file is not affected.
4. The page shows one line per refused peer ("audio file 2 of 3 of Drums: not applied, the rule would take out 100 of 101 hits") and one button, "Apply anyway".
5. "Apply anyway" is the same command with `force: true`, one undo step. A refused peer shows in the "does not follow" hint, so the state is visible later too.

### 1.2 What the guard does today (question 1)

- Where: the PAGE. `static/learn.js`: `lnGuardLimit` (`max(10, 0.25 * liveBefore)`), `lnGuardCuts`, `lnGuardAdds`, `lnGuard`, `lnGuardAll`.
- When: AFTER the step. The service has already stored the new rule and the new hits. The dialog offers Keep or Undo.
- Its input: the counts of the answer. The service makes them in `learn_refilter` (`crates/app/src/learn.rs`): `out_counts` before and after, `add_out_counts` writes `learn_out_before`, `learn_out_after`, `hits`, `hits_before`.
- The limit for cuts: `learn_out_after - learn_out_before > max(10, 0.25 * (hits_before - learn_out_before))`. The limit for adds: `hits - hits_before > max(10, 0.25 * hits_before)`.

The peer check uses the same numbers and the same two tests. It needs no second limit. One change makes the rule single:

- The limit moves to the service: `guard_limit(live_before)` in `learn.rs`, and every Learn answer carries `guard_limit`.
- `lnGuardLimit` reads `r.guard_limit` and keeps the old formula only as the fallback for an answer without it.
- A twin test pins that both give the same number for 0, 10, 40, 41, 400, 3000 live hits.

### 1.3 Where the dry run goes (question 2)

Inside `track_learn_adopt`. The service decides. The page only shows.

- A new argument `force` (default false). A page that forgets the check cannot damage a peer: without `force` the service refuses by itself.
- The pick reads the rule from the project (`learn_of_track` in `learn_refilter_track`, `crates/app/src/histogram.rs`). Phase 2 splits that function in two: `learn_refilter_plan(sid, name, learn)` computes the merged hits for a given `learn` and stores nothing; `learn_refilter_track` calls it and stores. Roughly 40 lines moved, no change of arithmetic.
- `adopt` then does: measure the vectors on the origin, build the new `learn` of the peer in memory, call the plan, compare the counts with the limit. Over the limit and no `force`: answer `{refused: true, adopted: 0, would_out, hits, hits_before, guard_limit, from, track}`, nothing stored, `mark_dirty` not called. Else store the `learn`, then store the planned hits.
- The answer of a stored copy is as today, plus `forced: true` when the force was needed. A refusal is an answer, not an error (a 400 would break the group of steps of the page).
- Redo and the replay of an undo group do not call `adopt`. They call `track_learn_set_events` with the stored `learn` and hits of each step (`lnApplyOp`, `static/learn.js`). That call runs no pick and no check. It gives the same result as the first time, byte for byte, also for a forced peer, because the snapshot holds the copies and the hits. No force state needs to be stored.
- A refused peer has no step in the group. One undo takes back the steps that exist.
- The refusal answer has these keys: `refused: true`, `adopted: 0`, `from`, `learn`, `track`, `routed`, the counts of the unchanged file (`learn_out_before`, `learn_out_after`, `hits`, `hits_before`, `guard_limit`, `guard_limit_adds`), and either `would_out`, `would_add`, `would_hits` (over the limit) or `unchecked: true` and `reason` (the dry run could not run).
- The check fails closed. When the dry run cannot run (no kept detection, an analysis running, the audio offline) and there is no `force`, nothing is stored on the peer and the answer is `refused` with `unchecked` and the `reason`. With `force` the behaviour of main stays (the rule is stored, the hits follow at the next pick, `filter_error` says why).
- When the tom step cannot run (the peer is offline, or is not a target of the rule, or its hits do not read as typed hits), `tom_bleed::plan_hits` answers `None` and `learn_refilter_plan` (`crates/app/src/histogram.rs`) keeps `marked` empty: the check then counts the merged hits, as before this ticket.
- For a tom close mic the dry run counts the hits as the store leaves them: the plan runs the tom bleed step on a copy of the merged hits (`tom_bleed::plan_hits`, which shares `decide`, `marks_of` and `mark_hits` with the stored step), reads the stored hits of the other tom mics and writes nothing. A refusal on a tom peer therefore stores nothing on any track. The stored step keeps its arithmetic.
- An OLD page (the page of main, which does not know `refused`) takes the refusal as a copy of nothing: it applies the unchanged `learn` of the answer, pushes a step that changes nothing and prints "audio file 2: 0 of N hits" for that file. The refusal answer therefore carries the counts of the file as it is (`learn_out_before` = `learn_out_after`, `hits` = `hits_before`, no `filter`), so that line is true. It shows no success text with a wrong count. A test pins these fields.
- The force is the argument of ONE call (`force: true`). It is no setting and no stored flag, and there is no "do not ask again". "Apply anyway" in the hint acts only on the refused files that the line shows at the click, never on a file the user did not see in it.
- The Tauri wrapper `track_learn_adopt` (`apps/desktop/src-tauri/src/learn.rs`) takes `force` as an optional argument, because the registry test needs every row argument as a wrapper parameter. The list of commands that the plugin page may call (`ALLOWED`, `plugins/ara/src/editor.rs`) is by command name and needs no new entry.
- `guard_limit` (cuts) and `guard_limit_adds` are new keys of every Learn answer. They are additive: no standalone test changes an expected value.

### 1.4 Cost (question 3)

Release build, two synthetic files of 10 min with 3001 hits each, same machine as the #587 numbers:

| Part | Time |
|---|---|
| Learn mark on the origin (pick included) | 417 ms |
| Copy to the peer (`adopt`) | 475 ms |
| `adopt` with nothing to copy (pick only) | 412 ms |
| Pick, merge and store on the peer (`track_learn_set`, 3 runs) | 410 to 415 ms |
| Scores only, no pick (`track_learn_scores`) | 6 ms |
| Store of the hits (`events_set`) | 9 ms |

The pick is 410 ms. The store is 9 ms. A dry run that is a separate pass before the copy would double the copy to about 890 ms. It does not need to be separate. The copy already computes the pick, and then stores it. Phase 2 computes the pick once, in memory, checks it, and stores that result. The copy time stays about 475 ms. A refusal costs the same time and stores nothing. "Apply anyway" runs the whole step again (about 475 ms). That is rare and has one user action in front of it, so no cache is built.

### 1.5 Does Learn This need the same check (question 4)

Yes, by the same function. No second path is needed.

- With the filter ON, a "this" example takes out hits that are not like it. With the filter OFF, it can add hits. The guard of today already has both tests (cuts and adds).
- Measured on the dense check of #587 (100 kicks and 100 thumps in file a; file b holds only thumps or only kicks), Learn This of one kick on file a, copied to b:

| Peer holds | Filter | Hits of b before and after | Out of b |
|---|---|---|---|
| thumps only | off | 100 and 100 | 0 |
| thumps only | on | 100 and 100 | 0 |
| kicks only | off | 101 and 101 | 0 |
| kicks only | on | 101 and 101 | 0 |

- For reference, the Forget case on the same kit: kicks-only peer, 100 of 101 hits out.

So on this kit a "this" example does not damage a peer. The numbers cannot show a large ADD: a synthetic peer has no missed candidates. The dry run reads both counts anyway, so the add case is covered by the same limit with no extra code. Phase 2 tests the add path with a planted file (section 1.7).

### 1.6 Edge cases (question 5)

Each reading is the one that is safest for the user's data and asks least often.

| Case | Reading |
|---|---|
| Peer with 0 hits | `live_before` is 0, the limit is 10, nothing can go out. The copy is stored. No ask. |
| Peer under about 40 hits | The floor of 10 hits rules, not the ratio. A peer with 12 hits asks only when 11 or more go out. At most 10 hits are lost without an ask, and one undo gets them back. No separate minimum count. |
| Edited and user-placed hits | They are never taken out by the score (`EDITED_REACH`). They count in `y` (live hits), as in the guard of today. One rule. The message says "x more of y hits". |
| The number `x` | The change of this step: `learn_out_after - learn_out_before`. The text says "the rule would take out x more of y hits" when `learn_out_before` is not 0. |
| A later "Apply" from the hint | The same command, so the same check. It refuses again with the same line and "Apply anyway". The page keeps no state of the refusal. After a reload the dry run gives the numbers again. |
| Flip on the origin | The copy is stale. The hint shows. "Apply" runs `adopt`, which takes back the old copy and stores the new one. Same check. If the flip makes the rule take out more than the limit, it refuses. |
| A second mark after a forced one | The force is not stored. The new mark is a new step with its own count: it is measured against the hits that are in the peer NOW, so the hits the forced rule took out do not count again. In practice the second mark asks only when it takes out more than the limit on its own. This is the reading that asks least often and does not widen a force. |
| A copy that only takes back a stale copy | Same check on the adds side (hits come back). |
| Several marks at once (Apply with many ids) | One dry run for the pair (peer, origin). A refusal holds all ids of that pair. |
| The own file | Not checked. The user marked it on purpose. The guard after the step stays as today. |

### 1.7 Standalone (question 6)

Without host mode no file has peers: `lnPeers` is empty, `track_learn_adopt` is never called, and `force` exists only on that command. Nothing runs that is new. The twin tests that pin it:

- `tests/e2e_app/test_host_learn_row.py::test_the_standalone_twin_marks_one_track_with_one_plain_undo_step_and_never_calls_adopt` (the call list has no `track_learn_adopt`)
- `tests/e2e_app/test_host_learn_row.py::test_the_standalone_message_of_a_mark_is_the_old_one`
- `crates/app/tests/learn_row.rs::a_file_without_copies_is_unchanged_and_adopting_leaves_the_origin_alone`
- `tests/e2e_app/test_host_learn_row.py::test_the_standalone_twin_has_no_refusal_and_no_force` and `::test_the_standalone_guard_dialog_has_its_two_buttons`
- `crates/app/src/learn/tests.rs`, `crates/app/tests/learn.rs` and `tests/e2e_app/test_learn_guard.py` without a changed expected value. The only existing tests that changed are the ones listed in section 8. `tools/identity.py` on the `golden` part: 0 items differ.

One existing host test changes its expected value, because the feature it pins now refuses: `a_rule_of_another_instrument_is_visible_in_the_guard_counts_and_one_undo_brings_the_hits_back` calls `adopt` on a kicks-only peer. It asserts the refusal (nothing stored) and then repeats with `force`. This is a host test, not a standalone one. The other host tests of #587 that store a copy call `track_learn_adopt_with(.., true)`: their copies take out half of a file, which the check refuses without force. Their expected values are unchanged.

### 1.8 Tests of phase 2, each with its fault (question 7)

| Test | Red when |
|---|---|
| `crates/app/tests/learn_row.rs::adopt_refuses_a_peer_of_another_instrument_and_stores_nothing` | The dry run is skipped (fault `no-dry-run`): the peer holds a copy and 100 hits are out. Also checks that the learn and the hits of the peer are byte-equal before and after, and that the own file is unchanged. |
| `...::adopt_with_force_applies_the_refused_copy_in_one_step` | `force` is ignored: it refuses again. Or it is read as always true: the test above goes red. |
| `...::the_limit_is_the_guard_limit_for_cuts_and_adds` | The service uses another number: a peer at limit (10 out of 40) passes, one more (11 of 40) refuses; the same for 41 live hits (limit 10.25) and an add of 11. |
| `...::a_dry_run_equals_the_stored_pick` | The plan and the store differ: the hits stored after an allowed copy are byte-equal to the plan the check used. Fault: the check runs on the old learn. |
| `...::a_peer_with_no_hits_and_a_small_peer_are_not_refused_below_the_floor` | The ratio is used without the floor: a peer of 12 hits refuses at 4 out. |
| `...::edited_hits_are_never_out_and_count_in_the_live_total` | Edited hits are left out of `y` or taken out. |
| `...::redo_and_undo_replay_give_the_same_bytes_without_a_new_check` | Redo calls the check or `adopt`: counted by the call list; also the hits of a forced peer are byte-equal after undo and redo. |
| `...::a_second_mark_after_a_forced_one_is_measured_against_the_current_hits` | The second mark counts the hits that the first force took out again: it refuses although it takes out 2 hits. |
| `...::a_learn_this_that_adds_many_hits_to_a_peer_is_refused` | Planted file with many missed candidates: the adds side is not read. |
| `tests/e2e_app/test_host_learn_row.py::test_a_refused_peer_shows_one_line_and_apply_anyway_is_one_undo_step` | The line lacks the file or the counts; the button is missing; "Apply anyway" makes two undo steps. |
| `tests/e2e_app/test_host_learn_row.py::test_a_page_that_sends_no_force_cannot_damage_a_peer` | The page test sends `adopt` without `force` through the backend and the hits of the peer stay as they were. |
| `tests/e2e_app/test_host_learn_row.py::test_a_refused_peer_shows_in_the_does_not_follow_hint_also_after_the_page_forgot_the_refusal` | The hint is not shown for a refused peer. |
| `tests/e2e_app/test_host_learn_row.py::test_the_guard_limit_of_the_page_is_the_one_of_the_answer` | The page keeps its own formula and a changed `guard_limit` has no effect. |

### 1.9 One question for the own file and the refused files

A Forget on bleed takes out about half of the hits of the own file and of a file of the same instrument. The own file then asks (the guard) and the peer is refused. The user gets one question:

- When the guard asks for the own file AND one or more files were refused in the same action, one dialog lists the own file and each refused file with its count. Buttons: "Keep on all audio files" (first, default), "Keep on this audio file only", "Undo".
- "Keep on all audio files" sends `force` for exactly the refused files and the mark ids of this action. The result stays ONE undo step: the group of the action is extended when it is still the top of the undo stack and nothing was undone (`S.redo` is empty). If not, the forced copies are a step of their own, "Apply Learn Marks".
- "Keep on this audio file only" is Keep as before: the refusal line stays with "Apply anyway".
- When only a peer is over the limit, there is no dialog, only the line with "Apply anyway".
- The standalone dialog and its two buttons ("Keep", "Undo") are unchanged.
- The default button (the primary one, which Enter takes) is the same choice as in the dialog of one file: "Undo". "Keep on all audio files" is the first button in reading order, not the default.
- A refusal that a second ask turns into a stored copy (both marks of a file together fit under the limit) is a step and an answer of THIS action: it joins the group, the counts per audio file and the guard see it, the file is not listed as refused and the message names it. `lnRefuse` pushes no undo step; it answers `{rr, text}` for a refusal (the answer of the last call) or `{rr, stored}`. The page does not ask a second time with the ids that the refusing call already carried.
- The dialog function is not awaited by the action: an error in it goes to the status line.
- The page keeps one refusal per file and origin, with the union of the refused mark ids. After a second refused mark the count comes from the service again (the sum of two counts is not exact when the marks take out the same hits). "Apply anyway" sends only the ids of the refusal entry. The memory is cleared when a project loads (`lnReset`).

## 2. Part B: measures that decide the scope

All numbers are from throwaway code that is not committed: release build, synthetic signals, 63 copied examples per file as in #587.

### 2.1 Point 2: size

Setup: 8 DAW tracks of 4 audio files each (32 files of 80 kicks and 80 thumps, 161 hits). On the first file of each track 63 examples; each is copied to the 3 peers.

| What | Bytes |
|---|---|
| One Learn answer (`adopt`) | 147 722 |
| of that, the `learn` object | 141 176 |
| of that, the hits | 6 388 |
| One undo step (learn and hits, before and after) | 153 956 |
| A mark answer on a file that holds copies | 147 997 |
| The `tracks_get` answer of the whole project | 3 405 553 |
| The project file (24 files hold copies) | 6 435 358 |

One example costs about 2 240 bytes. At 63 examples one answer stays under 300 KB. It passes 300 KB at the cap: 64 examples of each kind give about 287 KB of `learn` alone, and a dense peer of 3000 hits adds about 120 KB of hits (40 bytes a hit). So one answer is about 400 KB at the cap on a dense file. The `tracks_get` answer is the bigger problem: 3.4 MB for 8 tracks.

Decision (coordinator ruling R3): NO code for point 2 in this ticket. The numbers stay here. The idea of leaving the vectors out of answers and undo snapshots (`row` entries as `{id, from, kind, at, n}`) is NOT accepted in this ticket, because an undo must give back the old bytes without a new measure of the vectors. It becomes its own ticket. The estimate for that ticket, from the numbers above: one answer about 12 KB, one undo step about 25 KB, `tracks_get` about 0.25 MB. The project file stays 6.4 MB for this extreme project (data on disk, loaded once).

A smaller step that does not help enough: rounding the vectors to 4 decimals saves about a quarter and needs the decision proof of point 3 again. Not proposed.

### 2.2 Point 3: copied vector against cached frame vector

Setup: the dense kit of #587, two files with the same audio. File a holds the own marks (the score reads the cached frame vector of a candidate near the example). File b holds only the copies (the copy was measured again at the example time). Same audio, same centring (`Centre::APP`, the track mean), so the only difference is the vector. Two sizes: 1200 candidates (400 kicks and 400 thumps) and 3002 candidates (10 min).

| Kit | Candidates | Max difference of a score | Hit decisions that differ | Flags that differ in the stored hits |
|---|---|---|---|---|
| 400 + 400 | 1200 | 0.00000 | 0 | 0 |
| 1500 + 1500 | 3002 | 0.00000 | 0 | 0 |

The count is 0. On the synthetic kit the vectors are the same: `candidate_features` anchors every time at the nearest peak (`anchor`), so an example time and a frame time near it give one vector. Point 3 needs no code on this evidence (coordinator ruling R4: no code, the numbers and the limit stay in this note). The note records the limit: a synthetic kit has clean peaks. Section 3.3 gives the check on real sessions, with the same count printed.

## 3. Part C: points 4, 5, 6

### 3.1 Point 4: Re-analyze Selection and the recipe length

Re-analyze Selection (`crates/app/src/reanalyze.rs`, rule 5) judges new hits by example TIMES only (`example_times`, a "this" within 30 ms is learned, a "not" within 30 ms is filtered). It reads no score, for own marks too. So the copies, which hold vectors and no times, cannot join it. Two options:

- A (NOT in this ticket, coordinator ruling R5): after the range pick, the service marks the new hits with the normal Learn pick of the file. It changes what Re-analyze stores, so it goes to the follow-up ticket.
- B (built here): after Re-analyze Selection on a file that holds copies, the status line adds "N new hits in the range were not judged by the copies of this audio file". It shows only when the file holds copies (host mode) and N is above 0. The standalone page never shows it. About 3 lines of JS (`runReanalyzeSelection`, `static/analysis.js`).

A change of the recipe length (`method`): `Foreign::of` leaves out a vector whose length is not `recipe.len()`. Built here, in the page: `lnRowUnused(track)` counts the copy vectors whose length is not the length of the recipe of the file (`LN_RECIPE_LEN` in `static/learn.js`: 191 for `patch-2`, 83 for `mfcc-2`; the test `the_recipe_lengths_of_the_page_table_are_the_recipes` keeps the table equal to the recipes). `lnRowNote` shows the hint (wording in 3.2). It needs no service key, so the stored `learn` object gets no derived key. The hint has no button, because "Apply" would copy nothing new.

### 3.2 Point 5: wording of the hint

Same words as today: "audio file" and "DAW track". One cause per line.

| Cause | New wording |
|---|---|
| A file joined later | "audio file 2 of 3 of Drums has no copy of the Learn marks of this DAW track yet" |
| An example was removed on the origin | "audio file 2 of 3 of Drums still holds a copy of an example that was removed from audio file 1" |
| An example changed kind (Flip) | "audio file 2 of 3 of Drums holds the old kind of an example of audio file 1" |
| The copy was refused | "audio file 2 of 3 of Drums: not applied, the rule would take out 100 of 101 hits" (the button: "Apply anyway") |
| The file could not be checked | "audio file 2 of 3 of Drums: not applied, the audio file could not be checked (reason)" (the button: "Apply anyway") |
| The recipe changed | "audio file 2 of 3 of Drums holds copies that its recipe cannot use" |

With several files and causes, the line counts them: "2 audio files of Drums do not follow its Learn marks" and the title (tooltip) names each file and cause. The button stays "Apply". For a refused peer the button of the line is "Apply anyway". The cause comes from `lnRowGaps`: `ids` not empty and no copy of that origin is "joined later"; a copy whose mark is gone is "removed"; the same id with another kind is "flip". A refusal is kept in memory of the page until the user acts.

### 3.3 Point 6: the check on real sessions

I do not run it on internal data. The command for the coordinator (an ignored test, a measure, not a gate stage; smoke-tested on a synthetic project):

`DRUMSPIKE_ROW_PROJECT=<a project folder> DRUMSPIKE_ROW_FILES=<track1,track2,...> DRUMSPIKE_ROW_LABELS=<labels.json> cargo test -p drumspike-app --release --test learn_row -- --ignored --nocapture real_row`

What it does: it needs three variables (the project folder, the tracks of one DAW track with the origin first, and a JSON file of labelled hit times per track) and fails with a message when one is missing, when a named track is not in the project, or when it checks fewer than two audio files. It opens its own copy in a temp folder. It marks the first labelled hit of the first file as Learn This and its first unlabelled hit as Forget This (bleed), then copies the rule to each other file without `force`, and prints only aggregates:

- per audio file (numbered, no name): hits, hits out before and after, applied or refused, `x` of `y`, the limit, and the milliseconds of the dry run or the step;
- for a refused file, what `force` would take out;
- the count of out hits that lie within 20 ms of a labelled hit (wrongly removed hits), per audio file;
- the number of audio files checked, applied and refused.

The comparison of the cached frame vector with the copied vector (point 3) is NOT in `real_row`: it needs the same audio twice in one project. The synthetic count of 2.2 stays the only number for point 3.

It writes nothing into the project folder it was given. The note, the test and the printout hold no session name and no path.

## 4. What this ticket does NOT do

- No new threshold and no new weight. The limit of the guard is the one number, now read from the service.
- No change of what "similar" means; no rule version.
- No row object and no change of the project format (the copies stay in `learn.row`).
- No change in `crates/core`, no detection or export change.
- No persistent force. No check of the own file. No automatic catch-up of a file that joins later.
- Nothing outside host mode in the page.

## 5. Open questions with my reading

1. A refusal is an answer, not an error. Reading: answer, so the group of steps goes on with the other peers.
2. The message counts the change of this step (`x more`), not the total. Reading: the change, as the guard does.
3. The force is not stored. Reading: no store, the next mark is measured against the current hits and asks only when it is large.
4. One limit for cuts and adds, read from the service. Reading: yes, no second rule.
5. Size: no code here (R3). Reading in the note: the fix is its own ticket, because an undo must give back the old bytes without a new measure.
6. Point 3 needs no code on the synthetic kit. Reading: the real-session count of 3.3 may re-open it.

## 6. Cannot be measured here

- The add side of a peer check with a real peer (missed candidates): the synthetic kit has none.
- Cached against copied vectors on real audio: internal data only.
- The time of a dry run on a real 10 min track with room noise: the synthetic kit has clean peaks.

## 7. Rulings of the coordinator (phase 2)

- R1: Part A is accepted as written, with all readings (a refusal is an answer, "x more of y", the force is not stored, one limit from the service, the own file is not checked, the floor of 10).
- R2: an old page shows a true count for a refused file (1.3); the force is one call only; "Apply anyway" acts only on the refused files of the line; `guard_limit` is additive.
- R3: point 2 has no code in this ticket. The size fix is its own ticket (no rebuild of vectors on undo).
- R4: point 3 has no code. The numbers and the limit stay in 2.2.
- R5: point 4 is option B only (the status line after Re-analyze Selection) plus the recipe hint. Option A goes to the follow-up ticket.
- R6: the wording table of 3.2 is built. Each line is under about 90 characters where the names allow.
- R7: `real_row` is built as an ignored measure (3.3). It fails on a missing variable or on 0 files, and it never writes into the project folder.

## 8. What phase 2 changed in existing tests

- `crates/app/tests/learn_row.rs`: the calls of `track_learn_adopt` that mean "store the copy" in the #587 tests now call `track_learn_adopt_with(..., true)`. Their expected values are unchanged, because the same-instrument copies of those tests take out half of a file (more than the guard allows), which the new check refuses without force. `a_rule_of_another_instrument_is_visible_in_the_guard_counts_and_one_undo_brings_the_hits_back` asserts the refusal first, then repeats with force.
- `tests/e2e_app/test_host_learn_row.py`: two assertions on the wording of the hint changed (R6): the file that joins later, and the hint after Remove Example.

## 9. Limits

- A store error after the learn is stored (the hits are not stored) is the behaviour of main: the answer has `filter_error` and the learn stays.
- There is no lock between the dry run and the store. A write between them (an edit of the peer) is the same race as in main between the learn change and its re-pick.

## 10. Tests of fix round 1

- `crates/app/tests/tom_bleed.rs`: `a_copy_to_a_tom_peer_is_checked_after_the_tom_bleed_step`, `a_refusal_on_a_tom_peer_stores_nothing_on_any_track`, `a_stale_bleed_mark_that_the_step_clears_does_not_hide_the_hits_from_the_check`.
- `crates/app/tests/learn_row.rs`: `a_peer_that_cannot_be_checked_is_refused_and_stores_nothing`.
- `tests/e2e_app/test_host_learn_row.py`: `test_one_dialog_for_the_own_file_and_the_refused_file_and_keep_on_all_is_one_undo_step`, `test_keep_on_this_audio_file_only_leaves_the_refused_file_and_the_line`, `test_when_only_the_peer_is_over_the_limit_there_is_no_dialog_only_the_line`, `test_the_standalone_guard_dialog_has_its_two_buttons`, `test_two_refused_marks_make_one_line_and_the_button_applies_what_the_line_says`, `test_a_refusal_does_not_survive_the_load_of_another_project`, `test_a_peer_that_cannot_be_checked_shows_that_in_the_line`.
