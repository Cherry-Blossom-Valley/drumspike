# A hit deleted by hand stays deleted (#678)

## The defect

A round of the plugin analyses all tracks of the document together, whenever the set of tracks
changes. The round uses "keep my edits" of the app, which keeps the hits the user added, moved or
edited. A hit the user deleted has no mark: the analysis finds it again and the round brings it
back, with no message. The old place of a hit that was moved more than 20 ms away came back the
same way. In a real session a track had 119 hits before a second DAW track got the plugin and 122
after: the three hits deleted by hand were back.

`m1b2-editor.md` (S6) named this as an open point with two options. This note is option (b): the
plugin remembers. Nothing in `crates/` or `static/` changes, and the standalone app keeps its own
Re-analyze behaviour.

## The rule

1. The plugin keeps, per track, a detected list: the times of the hits that the last round of the
   track gave, read after the analysis and before step 3.
2. Before a round, the user's events of each track are read. A time of the detected list with no
   hit at that time in the user's events is a delete. "At that time" is closer than 1 microsecond:
   a detected hit that nobody touched keeps its time exactly.
3. After the analysis, a hit of the result is removed again when it lies within 20 ms of a delete
   (the merge window of the app). Two kinds of hits are never removed: a hit the user placed or
   keeps (added, moved, edited, kept, deactivated), and a hit at a time that the user's events
   held before the round.
4. The new detected list is the result of the analysis plus the deletes of step 2. So a delete
   holds in every later round, also in one that does not find the hit again.
5. The detected list is stored in the ARA archive per source (`detected`, optional in both
   directions, read leniently; the archive version stays 1). A restore gives it back to the
   service, so the deletes hold after a save and a restore. An archive of an earlier plugin has no
   list: the times of the stored hits stand in, so a delete made after the restore is known and a
   delete made before the save is not.

## When a delete ends

- The user's events hold a hit at its time again. That covers an undo of the delete, and a
  Re-analyze or a changed detection setting in the page: both put the hits of their result into
  the user's events, and the plugin compares with the user's events only.
- The track is analysed again after an error: a Retry, or the next round of a track whose events
  are stale. The round is then a plain round with keep my edits.
- The audio of the source changes: a content update of the host (a new generation, another length
  or rate), or other audio after a restore.
- The track or its source leaves the document.

A follower track has the hits of its leader and no detected list.

## A known limit

The plugin does not see that the page ran a job. A hit that the last round of the plugin gave, that
a Re-analyze in the page did not give (the page analysed the track without the others), and that
the next round of the plugin finds again, is taken as a delete and removed. The track then shows
what the user saw before the round, which is the goal of the ticket; it is not the plain result of
the round.

## The report

The `job` row of a round has `deletes_kept`: per analysed track that had a detected list, the count
of hits the round removed again (0 when no delete was hit).

## The proof

Unit tests in `plugins/ara/src/service.rs`:

- `a_hit_the_user_deleted_stays_deleted_when_another_source_joins`: one hit deleted, one added,
  one moved, one velocity set; a second source joins; the events of the first track are those of
  before the round; the same after a third round.
- `a_hit_the_user_deleted_stays_deleted_after_a_restore_when_another_source_joins`: the same after
  a save and a restore into a new service. Its control restores without the detected list and
  must show the hit back.
- `a_delete_is_a_detected_time_without_a_hit_and_only_a_detected_hit_leaves_for_it` and
  `new_audio_of_a_source_ends_its_deletes`.

Stages of `check.py`: `doc-deletes` runs the two round tests; `doc-deletes-fault` runs them with
`DS_ARA_EDITOR_FAULT=drop-edits` (a plain analysis) and both must fail.

## Two hits of one track at one time

The same session held two hand-added hits of one track at the same time. The path is not in the
plugin: no round, restore, repair or candidates step of `plugins/ara` adds a hit, and the merge of
the app (`merge_edited`) keeps the user's hits as they are and makes no copy. The path is in the
page and the app:

- `static/commands.js` `addHitAt` refuses a second hit on a sample (#637) with the events the page
  holds when the key is pressed. The add itself runs later in the serial queue. A second press
  before the first add came back passes the check, and both adds reach the service.
- `crates/app/src/edit.rs` `apply_ops` adds a hit with no look at the hits that are there.

This is read from the code; it was not reproduced in a DAW. A fix belongs in `crates/` or `static/`
and is not part of this ticket.
