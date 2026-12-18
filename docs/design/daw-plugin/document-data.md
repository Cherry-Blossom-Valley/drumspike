# The document-level data of the archive (#568)

Ticket #568, umbrella #503 (the DAW plugin program), part of M1 (#510). Found in the review of #558
(two of its known limits: the document-level data is not in the archive, and an analysis that the
page started and that ends after the editor was closed is stored only at the next change). The code
places are those of the base commit `3d4adf3f` (origin/main). A fact that we did not measure says so.

Goal: a reopen of the DAW session restores what the user set in the document — the review markers,
the row heights, the export settings and (until #560) the tempo map — and the result of an analysis
that ends after the editor was closed reaches the next archive.

## 1. The list of the document-level data, and what stays meaningful in a DAW

| Data | Where it lives in the project | Stays meaningful in a DAW? |
|---|---|---|
| Export settings (`export_last`: `formats`, `midi_mode`, `compensate`) | the project document (`doc.extra`) | yes: the user's formats and MIDI mode are a choice of the document, not of the host. Stored since M1d3 (#577), field `export`; `scope`, `track`, `dest` are never stored. Nothing new here; the stages of this ticket cover it again (gate line 2 names it). |
| Review markers (`markers`) | the project document, a pass-through key (entries with a numeric `t` and an optional string `note`; extra keys carried) | yes: the review notes of the document. |
| Row heights (`row_heights`) | the project document, a pass-through key (a track name to a positive factor) | yes: a view choice of the document. The global Track height of the page is a setting of the page, not of the document, and stays out (the rule of the follow options in M1d3). |
| Tempo map (`tempo_map`) | the project document (the default map removes the key) | until #560 replaces it: the tempo of the host will replace the tempo map of the project (the exports already read the tempo of the host from the musical contexts, M1c1, and do not change). Until then the map is stored, so a reopen does not lose the user's edits of the map. When #560 lands, this field stops being written and the stored ones are dropped on the read. |

Not stored: the name of the document, the track order (the DAW owns it), the page's own view state
(zoom, scroll, follow options), the prepared files, `export-folders.json` (a file next to the
project, and its rule is #532/#579, not the archive).

## 2. The archive fields

Three new optional top-level fields of `state::ArchiveState`, exactly by the rule of M1d1/M1d3: the
version stays 1, no bump; every field is `#[serde(default)]` and skipped when empty, read leniently
(a value of another type is "none", never a failed archive); there is no `deny_unknown_fields`, so a
reader of an earlier plugin ignores them and a newer archive with more fields loads (the unknown
fields are not written back). The committed fixture `fixtures/archive-v1.ara` (an archive of M1a)
loads as before.

- `markers`: the list as the project holds it. Read leniently (anything that is no list is "none").
- `row_heights`: the map as the project holds it. Read leniently (anything that is no object is "none").
- `tempo_map`: the map of the project, only when it is not the default one (the default map removes
  the document key; an absent field restores as "keep what the document holds", which is the default
  map in a new document). Read leniently in the blob (a value of another type is "none") and
  validated on the restore.

The allow-list on the restore (the same shape as `settings` and `export` before) is the rule of
the service, so the archive never holds a field that the page could not set: a marker entry is taken
only when it is an object with a numeric `t` and an optional string `note` (the rule of
`markers_set`), a row height only when its factor is a positive finite number (the rule of
`row_heights_set`), and the `tempo_map` only when it parses as a tempo map (the same call the page
makes). One damaged entry refuses the WHOLE field — the service refuses the whole call too. On top
of the service rule the restore applies the limits of a hostile archive: an entry over 4 KiB is
refused, a list over 10 000 markers is refused whole. The limits are one rule on both sides (P3):
the record applies them too, so a list that the page set above the caps is never stored — the
restore would refuse it whole at the reopen and the markers would be lost. At the record such a
list keeps the last copy that fits and one `doc_record_over_cap` row names the field and its
count. A negative `t` is still the rule of the service alone (M2): a list with one reaches the
archive. Every refusal, and an empty or absent field, keeps what
the document holds (the copies of a live document are not wiped), and the row of a refusal names how
many entries the field carried (`count`).

The reads that feed the copies follow the same rule (`read_doc_data`): a call that fails, a value
that does not fit or a field over a limit (the caps of P3) gives `None` for that field alone —
never an empty value. The copies are overwritten only from a read that succeeded, and only when the copy is still
the value the document held when the service was read (`merge_doc_data`, the rule of
`merge_export`): a competing writer between the read and the apply wins, and a record between
`dc_restore` and the apply of the worker keeps the restored data. So a failed `markers_get`,
a field that the restore refused, a record that races the worker and a list that the page set
above the caps never wipe the document, and the next store never writes the loss.

Two rules of B1 close the window of the restore:

- Restore pending: `dc_restore` raises a per-document COUNT when it sets a copy — before the
  first copy is written (P1), so a record that runs between the copies sees it — and the
  worker lowers it after `restore_document_data`, also when a field was refused; a restore
  that sets no copy lowers it again at once. Two restores that overlap count twice, so the
  apply of the first one does not release the window of the second. While the count is up,
  the record and the round publication merge none of the three fields: the service still
  holds the values of before (for a fresh document, none), and a read of them would overwrite
  the copies with those at the next store. The check is made before the read, so a read that
  happens after the lower saw the applied values. When the project failed to open, the count
  is cleared in the error branch too, with one `restore_pending_cleared` row (P2): no later
  change of markers, row heights or tempo is stuck out of the archive with no trace — the
  copies are guarded from there by the rule of `merge_doc_data` (the copy equals the value
  the read saw).
- A field that the service refused keeps its copy until the user changes that field: the worker
  remembers, per refused field, the value the service held at the refusal (in the shape of a
  read). The record and the round keep the copy while a read still answers that value, and apply
  a read that answers something else — the change of the user — which ends the refusal. A value
  the service held before the restore (a live document) is no change of the user either.

## 3. Where the data come from and where they go

The plugin holds the three in `DocShared` (`markers`, `row_heights`, `tempo_map`) next to `export`,
with the lock order events, settings, export, markers, row_heights, tempo_map.

- Read (the same calls the page makes): `markers_get`, `row_heights_get`, `tempo_map_get` on the
  service of the document, in one reader `read_doc_data` beside `read_export`. A call that fails,
  a value that does not fit or a list above the caps (P3) gives "none" for that field alone. Read
  at every page edit
  (`record_page_edit`, F2) and at the publication of every round (S10), so a store that comes at any
  moment carries the data — while a restore is pending (the copies are set, the apply of the
  worker is not done) neither merges, and a field that the apply refused keeps its copy until a
  read answers something else (B1). The tempo map is kept only when `tempo_map_get` answers
  `default: false`.
- Store: `dc_storeObjectsToArchive` copies the three into the blob, after the events and the
  settings (the lock order above).
- Restore: `dc_restoreObjectsFromArchive` validates and sets the copies on the calling thread (an
  archive that the host stores right after the restore carries them), with the pending count
  raised before the first copy (P1), then the worker applies them
  in `restore_project` through `DocService::restore_document_data`, which calls `markers_set`,
  `row_heights_set` and `tempo_map_set` — the same calls the page makes, so a hostile archive gets
  the refusals of a hostile page, and a refused field is dropped with one `restore_refused` row;
  the worker lowers the count after the apply, and the error branch of a failed project clears it
  with one `restore_pending_cleared` row (P2).

Two rules for what a restore may bring and keep (#568, D1 and D2):

- D1, export tempo in host mode: an export never uses the tempo map that the plugin project stores
  (a restore fills it, but it is the copy of the page, not a tempo of the host). With a tempo from
  the host the export uses it. With none it uses the default map (120 BPM, 4/4). `HostTime::tempo`
  in `deliver.rs` answers the default map and never `None`, so the app does not fall back to the
  stored map. The app and the core stay as they are.
  Since #622 all three MIDI paths of the app ask `Service::export_map` (the host's map when an `ExportTime`
  object gives one, else the project's): the per-track export, the MIDI as one file (`midi_mode: single`)
  and the single-track command `export_midi`. In host mode the single-track export also puts the hits at their
  song position and names the file after the DAW track, like Export All. Without host mode nothing changes.
- D2, a restore keeps what the project on disk holds for absent fields: `DocService::restore`
  reads the project file before it writes the new one and carries over the markers, the row
  heights, the tempo map, the export settings and the compensate flag. The fields that the archive
  carries override them afterwards (`restore_document_data`, `restore_export`). The export settings
  and the compensate flag live in the same document, and the same loss would hit them, so they
  are carried too. A file that is missing or does not parse gives the empty start as before.
  Known limit: a restore cannot tell "the user removed all markers" from "the archive has no
  markers field", so markers of the project file on disk can come back in that case.
- R1, a restore that is still pending wins: after the apply, the service and the next archive hold
  the values of the archive for markers, row heights and tempo map. A write of the page in the window
  (the copies are set, the apply of the worker is not done) is replaced by the apply, and one row
  `restore_replaced_live_data` names each field where the service held another value. The record
  skips its read while the restore is pending, so it cannot put the old service values over the
  copies (fault `pending-off`: it does, and the markers are lost).

## 4. The analysis that ends after the editor was closed

Today: the page starts a job (`analyze_start` through the shell) and polls `analyze_status`; the
poll that answers `done` triggers the record (`changed_after`), so the events of the document follow
at once. When the editor closes before the job ends, no poll happens again, and the result is
recorded only at the next change (the second known limit of #558).

Now: the shell counts the jobs of the page (`PageHandle::note_page_job`, set at every start of an
analysis — `analyze_start` and `reanalyze_selection` — and cleared only when the status of the
analysis itself answers `done`; the end of a peaks build or of a copy job clears nothing). The
close of the last editor of the document (`editor_closed`) starts a watcher thread when a job may
still run: it polls the status of the job every 50 ms on its own thread (never the main thread,
never the audio thread), and when the job answers `done` it runs the same record that a status
poll of the page would have run (`record_page_edit`) AND what the page path runs after a record —
the wake of the preparation (`prep.command_done`) and the change signal (`Msg::PageSync`) — so the
events, the notes, the settings and the document data of the document follow before the next store
of the host. There is ONE watcher per document: a close while one runs starts no second one (the
running watcher polls the job of the project and covers the later close), and its end clears the
page-job hint, so a job that never ends cannot block a later watcher for ever. The watcher ends
when the job answers with something else (idle, an error, a closed registry), when the controller
is being destroyed, or after ten minutes. One row `late_job_synced` says that it ran (and whether
something changed). The watcher holds its own clone of the service, so the close of the editor
that cleared the page handle does not matter; a destroy that races the record makes the record
fail into one row, never a panic. Two editors of one document: the poll of the one that stays open
records the result as before, and a second record of the watcher is a no-op read.

## 5. Stages and fault runs

| Stage | Proves | Fault run (switch) and the reason it fails |
|---|---|---|
| unit tests in the crate (`crate` stage) | the three fields round-trip; an archive of an earlier plugin loads and writes none; a damaged field of any shape reads as "none" and the hits stay; a newer version is refused; a failed read keeps the copy and a copy changed since the read is never overwritten; a field the restore refused keeps its copy while a read answers the value of the refusal, and a change of the user is applied and ends the refusal (B1); a record between the copies of the restore cannot overwrite the fresh copy, and two restores that overlap count twice (P1); the clear of a failed restore lowers the count with one row (P2); a list above the caps is not taken at the record, the last copy that fits stays and one row names it (P3); the allow-lists refuse a whole field on one damaged entry, and the limits of a hostile archive refuse at the restore only (M2: a negative `t` is the rule of the service) | none (the fault runs of the same rules are the stages below) |
| `doc-archive-document` | the markers, row heights and tempo map of a stored archive are back in the project after a restore in a new process (the hits are still there; a marker with a negative `t` round-trips, M2); a note that is no string restores ZERO markers (the rule of `markers_set`); a damaged entry refuses its whole field; a hostile archive (an oversized entry, a list over the count cap) restores nothing with one `restore_refused` row; an archive without the fields keeps what the document holds, and a second reopen without the fields keeps the markers, row heights and tempo map the project holds (N5, D2) | `DS_ARA_DOC_FAULT=restore-drop`: the project has no markers |
| `doc-archive-document-store` | the plugin sets the document data as the page does (the scenario `doc-data:<json>` goes through `markers_set`, `row_heights_set`, `tempo_map_set`, `export_last_set`), the archive holds all four, and a new process restores them | `DS_ARA_DOC_FAULT=drop`: the archive holds none of the three |
| `doc-archive-document-read-fail` | a failed read of the document data fills and overwrites nothing (B1) | `DS_ARA_DOC_FAULT=read-fail`: the archive holds none of the three |
| `doc-archive-document-page` | the document data are set IN THE PAGE (the driver mode `doc-data-close` invokes the calls of the page) in three passes: all three with the markers last; then the row heights last with NO markers written; then the export settings last with no markers written. A change of ONE field must be in the next stored archive (the record follows every write of the project), so a pass that fails is a defect of the plugin, not of the order of the stage | `DS_ARA_DOC_FAULT=drop`: the record empties the copies, the archive holds none |
| `doc-archive-document-pending` | B1: the copies are set by a restore into a document that already has a service and the page makes ONE write in the window (the scenario `apply-after-record` holds the apply of the worker until a record ran; the row `doc_record_pending` says the record ran while pending): the restore wins: the copies stay, the apply puts them over the page's write (one row `restore_replaced_live_data` names the replaced field), the next archive holds the values of the archive, and a new process restores them (#697: the restore takes the document data unless the page changed them in this document before it; a write inside the window of the restore does not count) | `DS_ARA_DOC_FAULT=pending-off`: the record of the window reads the empty service and merges — the page's row heights stand in the archive and the markers are gone |
| `editor-late-job` | the page sets a detection setting that changes the events of the next analysis and starts a job; the host closes the editor at the report; the record of the plugin runs (`late_job_synced`, the bounded wait of the host saw it), the next archive holds the events of the job (not the ones before), and a new process restores them | `DS_ARA_DOC_FAULT=no-late-sync`: no record runs, the archive holds the events from before the job |
| `doc-tempo-delivery` | a wild tempo map sits in the project (as a restore brings one) and the exports of the page do not move in host mode: the MIDI and spike positions come from the host tempo, in song time from the session start (M1c1 sets the song time base of the host for every export command); the tempo and meter events of the exported MIDI are the default map (120 BPM, 4/4) when the host gives no tempo (D1) | `DS_ARA_DELIVERY_FAULT=stored-map`: the answer before the fix (no host tempo gives no map, the app uses the stored one): the note-ons move by tens of thousands of samples and the MIDI carries the wild tempo and meter events |
| `host-tempo-exports` | #622: a wild tempo map sits in the project; the MIDI as one file and the single-track export (`export_midi`) put every note-on within 1 sample of the song position, and carry the tempo and meter events of the test host (120 then 100 BPM, 4/4 then 3/4) or, with no host tempo, the default map | `DS_ARA_DELIVERY_FAULT=stored-map` (no host tempo) and `ignore-host-tempo` (the plugin answers no tempo at all): both files follow the wild stored map, the note-ons move by tens of thousands of samples (the run prints the largest) and the events are the stored ones |

`DS_ARA_DOC_FAULT` (kind fault) and the new values of `DS_ARA_SCENARIO` and `DS_ARA_EDITOR_MODE`
are registered in `switches.json`; the README table is made from it (`check.py write-readme`).

## 6. Standalone and scope

No change outside `plugins/ara/` and `docs/design/daw-plugin/`: the page, the app and the crates are
untouched (the three service commands exist since P4-40g and #167). The standalone app never reads
an ARA archive. The gate keeps its safety rules: no stage starts a system drag, posts a system
event, shows a real panel or writes a system pasteboard; the watcher of section 4 is a thread of
the plugin that calls the service of its own document and no host function.

## 7. Open questions

1. The page's own view state (zoom, scroll) stays out of the archive: it is not data of the
   document. If the owner wants it restored, that is another ticket with its own fields.
2. The tempo map is stored until #560. When the tempo of the host replaces the map, the field
   stops being written; an archive that still carries one is read and ignored then (one line in the
   reader, the version stays 1).
3. A host that stores the archive while the watcher of section 4 is inside its record: the record
   holds the document locks in the store order, so the store waits or sees the state before or
   after, never a mix (the same rule as the publication of a round).
