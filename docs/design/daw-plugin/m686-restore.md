# A restore changes only what it names (#686)

Base commit ac6924f. The standalone app does not change.

## Defect

A user deletes hits on a track. A second DAW track gets Drum Spike ARA, and the DAW restores the stored archive of that
track into the same document. The archive is older. It holds the edited source and the sources of the new track.
After the restore:

- the edited source has the old hit list again (the deleted hits return);
- the live sources that the archive does not name leave the project (the page then fails with "400: unknown track");
- the next round analyses them again, with no kept deletes.

## Cause

`dc_restoreObjectsFromArchive` (`plugins/ara/src/lib.rs`) took the host filter as `_filter` and never read it. Two
places then treated the archive as the whole project:

1. `restore_archive` restored every live source that the archive names, also a source that has a result and that the
   user edited after the document was restored.
2. `DocService::restore` (`plugins/ara/src/service.rs`) closed the project, wrote a NEW project document that held only
   the restored tracks, and replaced `tracks`, `snaps` and `detected`. A live track that the archive did not name left
   the project. `restore_archive` replaced the maps `events`, `settings` and `kept_seq` of the document in the same way.

## What LUNA passes

Not known. The report of the real run has one `archive_restore` row per call (two calls, 16499 bytes each) and no
row for the filter. This change adds a `restore_filter` row with `filtered`, `document_data`, the count of named
sources, `mapped`, `live_project`, `restored` and `kept_live`. The next hand check in LUNA shows the answer. The rule
below is right for both a NULL filter and a filter.

## Rule

1. A NULL filter, or a struct too short to hold the list of source IDs, names everything the archive holds (the rule of
   ARA).
2. A filter names the audio sources by ID (`audioSourceArchiveIDs`, mapped by `audioSourceCurrentIDs` when given). A
   source that no filter entry names is not restored. A filter with `documentData` false does not restore the document
   data (document ID, export settings, markers, row heights, tempo map).
3. A source that is live in the project (it has a track) keeps its state. The archive does not replace it, also when
   the filter names it. A live track holds the work of the user or of a round, and an archive is older by definition.
   This is the decision of this ticket: "A restore of a stored archive never replaces newer work of the user."
4. No live source leaves the project. When the project has a live track, `restore_project` calls
   `DocService::restore_merge`. It reads the project document that the close saved, writes the restored tracks over
   the tracks of the same name (or adds them), and keeps every other track, its snapshot and its detected list. The
   maps of the document are merged the same way.
5. A project with a live track keeps its document ID and folder (the stored ID is not taken).
6. A restore at session load has no live source (no track yet). It takes the old path (`DocService::restore`): the
   existing restore stages pass unchanged.

The DAW often restores the same archive twice in a row (two `archive_restore` rows in the real run). The first call
sets the tracks of the new sources. The second call finds them live and keeps them, so it is a no-op.

## Open point

With no filter the document data of an older archive (markers, row heights, tempo map, export settings) replaced newer
values of a live document (the rule "the restore wins" of #568 R1). #693 closes this: a project with live tracks keeps
its document data (`m693-restore-safety.md`, path 3); the session-load restore is unchanged.

## Fault and tests

- `DS_ARA_RESTORE_FAULT=ignore-filter`: the way before (no filter read, no live rule, full replacement).
- `DS_ARA_SCENARIO=hand-edit`: after the first round the plugin edits the first track as the page does: the first hit
  is deleted, the second moves by 37 ms, a hit is added. The host mode `restore-live` (`ara-host`) then adds a source
  and restores an older archive of sources A and C, with a filter or with a NULL filter. It stores the archive of the
  document before and after the restore.
- Stage `doc-restore-live`: A keeps the three edits (deleted, moved, added) and all its events, B stays in the
  project with the same events, C has the events of the archive. Both for a filter that names A and C and for no
  filter. It also runs three unit tests: the filter is read (`a_restore_filter_names_its_sources_and_a_null_filter_names_all`),
  the live track keeps its edits with a control that shows the defect
  (`a_restore_into_a_project_with_live_tracks_keeps_the_live_track_and_its_edits`), and a merge that names no track
  changes nothing.
- Stage `doc-restore-live-fault`: with the fault the stage fails and names the returned hit, the moved hit that is
  back, the added hit that is gone and the live source that left the project.
