# The older ARA archive calls (Reaper 7), #662

Reaper 7 saves the ARA data of a project with `storeDocumentToArchive`. It restores with
`beginRestoringDocumentFromArchive` (before it makes the objects) and
`endRestoringDocumentFromArchive` (after). It does not call `storeObjectsToArchive` or
`restoreObjectsFromArchive`.

Before #662 the plugin answered the three older calls with 0. The project file then held an
empty archive. After a reopen the plugin got a new document, analysed again, and every edit was lost.

Now:

- `storeDocumentToArchive` runs the store code of `storeObjectsToArchive` (no filter).
- `beginRestoringDocumentFromArchive` answers true and does nothing else. The objects do not exist yet.
- `endRestoringDocumentFromArchive` runs the restore code of `restoreObjectsFromArchive` (no filter).
- The archive format does not change. An archive of one family restores through the other.
- The report holds one row per call of both families, also when the call returns early:
  `archive_store` and `archive_restore` with `kind` (`objects` or `document`), `bytes` and `ok`.

The check: stage `doc-archive-old` (the test host saves with the older call and restores in a new
process; event lists and document id equal, no decode, the report rows present) and
`doc-archive-old-fault` (`DS_ARA_RESTORE_FAULT=old-archive-zero`: the older calls answer 0, the stage fails).

Open point: the plugin sends `notifyAudioSourceContentChanged` only. The ARA SDK says a host may
save only after `notifyAudioModificationContentChanged`. Reaper did not need it (tested). Other
hosts are not tested.

## The folder of the temporary id (#664)

Measured in Reaper 7.86: Reaper makes the audio sources first and calls `endRestoringDocumentFromArchive` later. The
plugin already copies the audio of each source into `<cache>/documents/<new id>/audio` (one `read` row per source). The
restore then switches the document to the stored id (`doc_restored`). The folder of the new temporary id stayed on disk
with its WAV copies, one more at each reopen.

Now, after a good restore that switched the id, the plugin REUSES the copies and then removes the folder:

- Each source whose WAV lies in the audio folder of the temporary id has the file moved into the audio folder of the
  stored id (same file name; an older file of an earlier session with that name is replaced, the copy is the newer one) and
  its path is updated. Reason: the audio is not read twice, and the repair of the restored track (#582) points the project
  record at a file that exists. A plain removal would leave the track offline until a new read.
- Then `<cache>/documents/<temporary id>` is removed. Guards: the id has the form the plugin makes, the path is exactly
  that folder below `documents` and a real folder (no link), and no live document of the process has the id (a document
  that holds it keeps its folder; the report row `temp_folder_kept` says so). Nothing outside that folder is touched.
- One report row `temp_folder_removed` (`doc` = the temporary id, `new_doc`, `folder`, `files_moved`, `files_removed`,
  `error`).
- Not covered: a read that is still running into the old folder when the restore ends writes a file there after the
  removal. Reaper does not do this (its reads end before the end call).

The check: stage `doc-archive-old-reopen` (the test host reads the audio before the end call, as Reaper does,
via `restore-old --read-first`; two reopens in one cache; no folder of another id below `documents/`, the copies in the
stored folder, every track repaired) and `doc-archive-old-reopen-fault` (`DS_ARA_RESTORE_FAULT=keep-temp`: the folder
stays, the check fails on it).
