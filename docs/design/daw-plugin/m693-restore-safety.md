# A restore never loses work without notice (#693)

Base commit 799c86f. The standalone app does not change. The paths below were read from the code, not seen in a DAW.
Each has a failing check on main (the stage, or the unit test) and a fault switch that brings the old way back.

## Path 1: a restore while a round runs

Before: `restore_archive` runs on the host's thread and decides at once: no source has a track, so the restore is the
full one (it takes the stored document id, writes the document maps and replaces the project). The round, which is
already running on the worker, then publishes over the maps. The queued restore runs after it and replaces the
project, so the tracks of the round (sources the archive does not name) leave the project.

Now:

1. A running round (a source of the document is in `life.in_round`) counts like a live track for two decisions only:
   the stored document id is not taken (the round writes in this folder) and the restore is a merge.
2. A source that the archive names and that has no track yet is restored. The archive wins for it, as at a session load.
   It is marked `restore_owed` until the worker has written its track. A round that publishes meanwhile leaves such a
   source alone (notes, detected list, track) and keeps the map entries of its track.
3. The worker decides again: a project that has tracks when `Msg::Restore` runs takes the merge, also when the host's
   call decided for the full restore (`DocService::restore_after`).
4. After a merge the maps of the document are the events of the project, and the settings of the restored tracks are put
   back (the round may have published over them).

Fault: `DS_ARA_RESTORE_FAULT=ignore-round`. Stage `doc-restore-round`.

## Path 2: an edit that changes no hit

Before: `record_page_edit` returned when the events were equal. The settings of a track (role, Learn rule, mix), the
export settings, the markers, the row heights and the tempo map changed in the archive, and the host heard nothing.

Now the record tells the host in the next `notifyModelUpdates`:

- a source whose settings changed: `notifyAudioSourceContentChanged` with the flag "signal scope remains unchanged" (the
  call the plugin already uses for notes);
- the document data: `notifyDocumentDataChanged` (ARA 2.3, `ARAModelUpdateControllerInterface`). The header says: "Plug-ins
  must send this notification reliably to avoid data loss when hosts rely on it in order to optimize saving ARA data only
  when it has actually changed." A host whose interface struct ends before this member (ARA 2.0 to 2.2) cannot hear it:
  then every live source gets the source notice, because the host stores the archive of a changed source and the archive
  holds the document data too.

Not known: which of the two calls LUNA listens to. Both are sent, so a host that stores only after a change notice gets
one for every kind of edit. Melodyne and Auto-Align mark the session as changed after any edit; this is the ARA way to
say it. Fault: `DS_ARA_EDITOR_FAULT=no-settings-notice`. Stage `doc-edit-notice` (scenario `settings-edit`).

## Path 3: document data of a restore with live tracks

Rule (the reason is the one of #686 for sources): while the project has live tracks, its export settings, markers, row
heights and tempo map are newer than the archive, so a restore leaves them as they are. This holds with no filter and with
a filter that names the document data. The session-load restore (no live track) is unchanged and takes them. A running
round alone does not count here: the project is still fresh. One row `restore_kept_live_data` says it.

Fault: `DS_ARA_RESTORE_FAULT=doc-data-replaces`. Stage `doc-restore-data`.

## Path 4: a restored track with the name of a live track

Before: a source of the archive that matched a new source by name kept its stored track name. If a live track of another
source had that name, `restore_merge` wrote the restored track over it.

Now both sides use `distinct_track_name` (`name_2`, `name_3`, compared without case): the host's call renames before it
writes the maps and the source (row `restore_renamed`), and the service renames as a second guard and reports it
(`RestoreResult::renamed`; the worker gives the source the new name). The stored events are found by the stored name.

Fault: `DS_ARA_RESTORE_FAULT=same-name`. Unit test
`a_restored_track_with_the_name_of_a_live_track_of_another_source_never_replaces_it`, stage `doc-restore-guard`.

## Path 5: the close of a restore

Before: `close_project` ignored a failed save and closed with force; a job of the page was dropped with no message.

Now `DocService::ready_to_close` runs first: while a job of the page runs the restore answers 409 and the worker puts it
back in the queue (row `restore_deferred`, every 100 ms like a round); when unsaved edits cannot be saved the restore
stops with a message, the project stays open with the edits, and the report has a `restore_failed` row. Fault:
`DS_ARA_RESTORE_FAULT=force-close`. Unit tests `a_restore_never_closes_a_project_with_edits_it_cannot_save` and
`a_restore_waits_for_a_job_of_the_page_and_says_409`.

## Not done

- The project folder of a restore that takes a new document id is closed by `set_id`. That happens only when the project
  has no track and no round, so no edit can be there; it is not changed.
- A source that a round made for the archive's source under another name leaves an orphan track in the page until the
  next round; the service removes it from the document.
- No DAW saw these paths (code read only). Which of the two change calls LUNA listens to is not known: both are sent.
