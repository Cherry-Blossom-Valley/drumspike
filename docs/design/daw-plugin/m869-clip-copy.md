# M869: a duplicated clip and its own hits

Ticket #869, umbrella #503 (the DAW plugin program). Base commit 3d4adf3. This note is a design only. No code changes.
A fact that we did not measure says so. Line numbers are of the base commit.

Question: what must happen when the user duplicates a clip in the DAW, then edits the hits or the Learn rule of one copy?

## 1. What happens today

### 1.1 The clone call

- The host calls `dc_cloneAudioModification` for a copy that must be independent (`plugins/ara/src/lib.rs:7019`).
- The plugin copies only `seq`, the creation index of the source (`lib.rs:7026`). The struct `Modification` has no other field (`lib.rs:574`).
- `dc_createAudioModification` does the same from the source (`lib.rs:7007`).
- `dc_updateAudioModificationProperties` does nothing (`lib.rs:5610`). The plugin never reads the name or the persistent ID of a modification.
- A playback region takes `seq` from its modification (`lib.rs:7120`, `lib.rs:7126`). So a clone and its original lead to the SAME source state.

### 1.2 Where hits, edits and Learn live

- One analysis per audio source. A source with no role is analysed as the whole file, and a clip only selects a slice (`plugins/ara/src/service.rs:2907`, #845).
- Hits, hit edits and the Learn rule belong to the project TRACK of that source (`track` in `ArchiveSource`, `plugins/ara/src/state.rs:21`; Learn in `m1b14-learn-row.md`). They are not per clip and not per modification.
- A copy of a clip is a second slice of the same source. Edit a hit in the copy and the same hit moves in the original. Mark Forget This in the copy and the original loses the hits too.

### 1.3 Archive and restore

- The archive holds sources only: persistent ID, name, notes, track, settings (`state.rs:165`, `state.rs:21`). It holds no modification and no region.
- The restore finds the archived source by persistent ID, then by name (`lib.rs:7571`, called from the restore at `lib.rs:8036`).
- `dc_storeObjectsToArchive` and `dc_restoreObjectsFromArchive` are at `lib.rs:7698` and `lib.rs:8286`.
- After a reopen the host creates new modifications and regions by itself. They all lead to the restored source. So a clone cannot lose or keep own data today. It has none.
- `m686-restore.md` and `document-data.md` describe the restore. Neither names a modification.

### 1.4 Content readers

- Modification reader: `source_notes` gives the notes of the whole source (`lib.rs:5642`, `lib.rs:6877`). The reader finds the source by `modification_source` (`lib.rs:6955`).
- Region reader: `region_notes_of` gives the hits inside the slice of the region, placed in song time (`lib.rs:5682`, `lib.rs:6894`).
- Two regions of two clones with the same slice give the same notes at two song positions. For a drum copy this is the wanted result.

### 1.5 Export and drag

- The export takes the live regions of each source and cuts the hits of the source by each slice (`lib.rs:2553`, `plugins/ara/src/deliver.rs:65`).
- A clone adds one more region of the same source. Its notes are the same hits at its own song position. The edit rule of the first clone shows in the second one.

### 1.6 Learn rows and the page

- A row is one DAW track. It holds the clips of every region on that sequence (`plugins/ara/src/rows.rs:77`, `rows.rs:88`). A clip names its source key, not its modification.
- A Learn rule acts on every audio FILE of the row (`m1b14-learn-row.md`, `m1b15-learn-row-followup.md`). A clone is no second file. It has no rule of its own to copy.
- The page shows no sign that two clips share a source.

### 1.7 What Melodyne does

- The Celemony page for Logic Pro says that a copied region can be edited "individually and independently of the source region". It says that an alias, a clone and a loop repetition keep content identical to the original. URL: https://helpcenter.celemony.com/M5/doc/melodyneStudio5/en/M5tour_LogicARA_SpurenClips?env=logic
- So independence is a choice of the host and of the kind of copy, not one fixed rule. For the ARA call: a host that wants an independent copy calls `cloneAudioModification`. A host that wants an alias adds a second region to the SAME modification.
- The page above does not say how Melodyne stores the edits in the archive. Not found.
- The search summaries for Cubase ("Convert to Real Copy") and Reaper (a duplicated track) were not checked on the Celemony pages for this note. Not found.

## 2. Option A: per-modification hit overrides on top of the shared analysis

### 2.1 Idea

The source analysis stays shared. A modification gets an optional layer of its own. Nothing is stored until the user edits a clone (copy on write).

### 2.2 Data model

- `Modification` gets a stable key (the persistent ID of the modification, with a counter as fallback) and an optional `own: Option<ModTrack>`.
- `ModTrack` is a second project track on the SAME audio file: copy of the events, the settings and the Learn object of the source track at the time of the first edit.
- Open point (not measured): can the service hold two tracks on one audio file? The page and the group undo assume one track per file (`m1b14-learn-row.md` section 2). Question 1 below.
- Hits of a clone come from `own` when it exists, else from the source track.

### 2.3 Archive format and old sessions

- New optional top-level field `modifications`: a list of `{persistent_id, source, track, events, settings}`. Read leniently, skipped when empty, version stays 1. This is the rule of `document-data.md` section 2.
- Old archive: the field is absent. Every modification restores as shared. The old session opens as before.
- Newer archive in an older plugin: the field is ignored. The clone shows the shared hits. The own hits are lost on the next store by the old plugin. State this as a known limit.
- A restore must match a new modification to an archived one by persistent ID. A host that gives no ID (not measured for any host) falls back to shared.

### 2.4 Content reader

- `modification_source` returns the modification, then the track (own or shared). `source_notes` and `region_notes_of` read the notes of that track.
- The notes of the track are held per source today (`notes` in `SourceState`, `lib.rs:6877`). They must move to a per-track holder. This is the largest code change.
- After an edit of a clone, the plugin must tell the host that the content of that modification changed (the ARA content-change notice). Today it does this per source.

### 2.5 Export and drag

- The export asks for the hits per region. It must pick the track of the modification of the region, not of the source (`lib.rs:2553`, `deliver.rs:65`).
- Rule for the export file name and the per-track export: a clone with own hits is a second track of the DAW track. Open point: one file per clone, or merged by DAW track as today (`m1c4-export-per-track.md`).

### 2.6 Learn

- A Learn rule on a clone with `own` acts on `own` only. Without `own`, the first Learn action first makes `own` (copy on write), then applies.
- The row rule of `m1b14` counts files. A clone with `own` is a peer file of its row. The adopt and the dry-run check of `m1b15` apply to it unchanged, if the service sees it as a track.
- "Try another Learn on a copy" works: the user marks on the copy, the original stays.

### 2.7 Page UI

- A clone with own hits needs a sign and a way back: a small badge "own hits" and one action "Use hits of the original again" (drops `own`, one undo step).
- Every selection, undo and Learn command must name the track it acts on. This reaches the page code (`static/learn.js`, `static/edit.js`, `static/backend.js`).
- The page text must stay short (owner rule of 2026-12-12: less text). The badge is an icon with a tooltip.

### 2.8 Cost

L. A per-track holder of notes in the plugin, a second track on one file in the service, an archive field, a restore match, export and page changes, plus new stages.

### 2.9 Risks

- A second track on one file may break the rule "one track per audio file" in the service, the cache, and the preparation (the prepared files in `m1c1-delivery.md`). Not measured.
- The restore match by modification ID can fail on a host that changes the ID. The own hits would then hang on no clone, or on the wrong one. This is data loss for the user. It needs a visible refusal row.
- The clone may be created before the source analysis ends. The copy must wait for the analysis, then copy.
- More state means more races with the page and the worker (the many fixes of F-notes for restore and repair show the cost).

## 3. Option B: keep sharing, show it

### 3.1 Idea

A clone and its original keep one set of hits and one Learn rule. The page tells the user. No data change.

### 3.2 Data model

None. The plugin counts, per source, the live regions and the live modifications.

### 3.3 Archive format and old sessions

No change. An old archive and a new archive are the same.

### 3.4 Content reader

No change. The note count of a clone and its original are the same hits in two slices.

### 3.5 Export and drag

No change. A duplicate clip exports the same hits at its own song position. This is the wanted result for a repeated drum part.

### 3.6 Learn

No change. A rule acts on the file, so it acts on every copy. The m1b14 row rule already says so for files of one DAW track.

### 3.7 Page UI

- A clip with a shared source gets a small icon with the tooltip "shared with N clips". N is the count of other live regions of the source.
- A hit edit or a Learn action on a shared clip needs no extra dialog. The icon is the whole message.
- The plugin sends the count in the row clips: one new optional key `shared` in `{src, a, b, s, k}` (`rows.rs:77`). Clips of one source in other rows count too.
- Not built: a way to separate. A user who wants other hits for a copy renders or consolidates the copy to a new audio file in the DAW. The plugin then sees a second source with its own analysis. This is a known workflow in every DAW.

### 3.8 Cost

S. One new key in the rows answer, one icon in the page, one tooltip text, one unit test and one stage.

### 3.9 Risks

- A user may expect Melodyne-like independence and be surprised. The icon reduces this, it does not remove it.
- The icon can add noise in a dense arrangement (a loop of 64 copies). Rule: show it on a clip only when the clip is in the selected row, or on hover. Question 3.
- N counts regions, not modifications. An alias and a clone look the same. The tooltip must not claim a difference.

## 4. The pick

Pick B now. Keep A as a later ticket, with a smaller form (section 4.3).

### 4.1 Reasons

1. A drum-trigger workflow repeats audio. A user copies a bar or a fill, and wants the same hits there. Sharing gives exactly that, and the user fixes a hit once.
2. The risk of A is data loss at the restore and a second track on one file. The gain is a rare wish.
3. B is S. A is L and touches the service, the archive, the export and the page.
4. B changes no data. The standalone app and old sessions stay untouched (rule: the standalone stays independent).
5. The real wish "try another Learn on a copy" has a cheap path today: render the copy to a new file. It has a cost for the user, but no loss.

### 4.2 What B must still do well

- The icon is visible where a user edits a clip, and gives N.
- The first Forget This on a shared clip must name the effect. Reuse the status line of `m1b14` section 3: "applies to N clips".

### 4.3 When to build A

Build A if the user tests show that users ask for it often. The smaller form of A: "Make this clip independent" as an explicit action. It makes `own` only on the user's command. There is no copy on write by surprise, and a clone with no own hits stays shared. This needs the answer to question 1 first.

## 5. The ara-host stage `modification-clone`

The stage proves the pick: a clone shares, an edit is seen in the other clip, and the sign has the right count.

Scenario (same host driver as `content-region`, `plugins/ara/check.py:969`):

1. The host loads one source with a drum file, creates a modification and a region, and waits for the analysis.
2. The host calls `cloneAudioModification` and creates a second region on the clone, at another song position.
3. The page-side driver edits one hit on the first clip (a move of one hit by a fixed number of samples).
4. The host reads the notes of both regions through the region readers, and the notes of both modifications.

Pass when:

- both readers give the same hits in source time, with the moved hit in both;
- the sample difference of the two clips is exactly the difference of their song positions;
- the rows answer gives `shared: 1` for both clips (one other clip);
- after a store, a restore in a new process and a clone again, the moved hit is still in both.

Fault run (switch `DS_ARA_CLONE_FAULT=split`, a new value in `switches.json`): the clone gets a copy of the notes at clone time. The stage must fail on the second read, because the moved hit is only in one clip. This keeps a later "silent copy" from passing. A grep cannot prove the stage fires. Plant the fault and read the FAIL.

A second part to add when A is built: an edit on a clone with `own` leaves the original unchanged.

## 6. Open questions for the coordinator

1. Can the service hold two project tracks on one audio file? Pick: measure it in a spike before any A work. It decides the cost of A.
2. Is "shared with N clips" enough, or must the page give a way to separate? Pick: the icon only now. The way to separate is "render to a new file" in the DAW.
3. Where does the icon show? Pick: on every clip in the selected row, and on hover for other rows. This keeps a dense arrangement quiet.
4. Does an alias (a second region on the SAME modification) look the same as a clone? Pick: yes. N counts regions of the source. The tooltip does not name a difference. We have no measure of which hosts make which.
5. Does a host give a persistent ID for a modification? Pick: not measured, so A must not depend on it. A needs this fact before it starts.
6. Should the export name a clone differently? Pick: no. A clone exports as any second clip of the DAW track does today.
7. Open the A ticket now or wait? Pick: wait. Open it after user tests show a need, and after question 1 is measured.
