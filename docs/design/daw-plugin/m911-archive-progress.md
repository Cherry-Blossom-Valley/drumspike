# #911: the progress of a store and a restore, and the analysis algorithms

## Finding

ARA lets the plugin tell the host the progress of a store and of a restore of the archive. Drum Spike did not use these two
calls.

## Archive progress: rules

- A store calls `notifyDocumentArchivingProgress`. A restore calls `notifyDocumentUnarchivingProgress`.
- The value starts at 0, ends at 1 and never decreases. A call that fails also ends at 1, so the host can close its display.
- The calls are made only inside the archive call, on the thread of the host.
- With the older calls, the first value of a restore is sent in `beginRestoringDocumentFromArchive`. The other values are
  sent in `endRestoringDocumentFromArchive`.
- Each call is made only when the host's archiving struct reaches it.
- The steps are coarse: the collected data, the encoded or decoded archive, and each audio source of a restore. The plugin
  writes the archive in one call as before.

## Analysis algorithms: no change

The plugin offers no ARA processing algorithm. The count stays 0.

Drum Spike ships one detection method, the built-in detector. So there is only one method that each user can choose today.

The page also lists detector plug-ins (`docs/design/detector-plugins.md`). A user must copy such a plug-in into its folder
by hand. The choice is made per track, and the first use needs a dialog with the licence. The ARA algorithm calls have no
place for that dialog. A host request must not start an outside program without it. So these entries are not offered to the
host. If Drum Spike ships a second method, this decision must be made again.

## How it is checked

The stages `archive-progress-store` and `archive-progress-restore` of `check.py` count the progress values in the plugin's
own test host, with the current and the older archive calls. Each has a fault run (`DS_ARA_PROGRESS_FAULT`): `no-store`,
`no-restore`. A unit test covers a host struct that ends before the calls.
