# M692: deletes after a page job, the same audio again, a stale list (#692)

Three paths, read from the code (no DAW saw them). Each has a unit test that fails without the fix; the stage
`doc-deletes-page` runs them and its fault run turns each fix off.

## Path 1: a delete after a re-analyze of the page

Before: the `detected` list of a track was written only by rounds and restores. After a re-analyze or a changed detection
setting in the page the track held hits that the list did not know. A delete of such a hit was no delete for `deletes_of`,
and the next round gave the hit back.

Now: the editor notes the tracks of a job the page starts (`analyze_start`: its tracks, none named means all;
`reanalyze_selection`: one track and its range). When the job ends (the status answers `done`, the late watcher records it, or
the selection answers) the worker takes the ended jobs before the next sync and `DocService::page_job_ended` sets the list of
each track to the times of its events. A selection replaces only the part of the list inside its range. Fault
`DS_ARA_DELETES_FAULT=no-job-list`. Unit test `a_delete_after_a_page_re_analyze_holds_in_the_next_round`.

Design decision: a hit the user keeps or placed before a job with "keep my edits" is in the new list too, so it counts as
detected. That is harmless: a round removes a hit at a delete only if the round detected it, and never one the user placed.

## Path 2: the same audio again

Before: a content update of the host (undo of an audio edit, a relink to the same samples) and a Retry ended the deletes of a
source without a look at the samples.

Now: the snapshot of a source has `content`, the hash of the samples of its cached WAV. A new generation with the same hash
keeps the deletes; another hash, length or rate ends them as before. The list remembers the hash it was made on
(`detected_on`); a Retry keeps the deletes when the hash is that one. A source without a known hash behaves as before.
Fault `DS_ARA_DELETES_FAULT=no-hash`. Unit tests `a_content_update_with_the_same_samples_keeps_the_deletes_and_other_samples_end_them`
and `a_retry_of_a_track_with_the_same_samples_keeps_its_deletes`.

## Path 3: an edit on a stale list

Before: `events_edit` names a hit by index. After a round or a restore changed the list and before the page read it again, a
delete, move or velocity change could hit another hit.

Now: the plugin counts its changes of a hit list (`PageHandle::mark_lists_changed`, called where a round publishes a
changed list and where a restore ends) and the reads of the page (`events_get`; the count is taken before the read). An
`events_edit` with an op that has an index, on a track changed after the page read it, answers 409 ("nothing was
changed"), writes a `stale_edit_refused` row and sends `plugin-reload`, so the page reads the lists again. An op that only
adds a hit has no index and runs. The core edit command is not changed: the check lives in the plugin's editor, so the
standalone app is not touched. Fault `DS_ARA_EDITOR_FAULT=no-stale-list`. Unit test
`an_edit_by_index_on_a_list_a_round_changed_is_refused_until_the_page_reads_again`.

## Not done

- No DAW and no real page saw these paths. The page driver stages do not send an edit on a stale list.
- A page that reads a list with a command other than `events_get` (no such page path exists today) would stay stale until its
  next `events_get`.
