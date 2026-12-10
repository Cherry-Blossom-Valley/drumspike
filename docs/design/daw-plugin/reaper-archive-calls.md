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
