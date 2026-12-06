# F7 (#567): a restore into an empty cache folder (the session is opened on another computer)

Status: design note (Gate line 1). No code of the plugin is changed by this note. The stages and any fix follow in this PR
after the coordinator says that main holds #568.

## What was seen

In one test run (found in #558) a restore of the document archive into an EMPTY cache folder gave the error
"track is offline (changed): relink it first" and three analysis rounds. With the cache of the storing run the same
archive gave one round and no error. An empty cache is a real case: the DAW session is opened on another computer, or the
user deleted the cache.

Since that run, #582 (F6), #586 (F6b) and #605 (F6c) changed the restore of a source whose file is not there yet (see
`f6-offline-after-readd.md`, `f6b-repair-busy.md`, `f6c-late-repair.md`). Their stages (`doc-readd` and the parts of it)
restore in a new process with a fresh cache. So part of the symptom may be fixed already. This ticket does not assume it:
the first step is a stage that states the whole Gate line 2 and shows on main what is left.

## What the cache holds

Below one cache folder (delivery build: `~/Library/Caches/DrumSpike/ARA`; the check moves it with `DS_ARA_CACHE`):

| Path | Content | Can it be made again? |
|---|---|---|
| `documents/<id>/audio/<seq>-<stem>.wav` | the audio of each source, written by the plugin when the host reads it (32-bit float) | yes, from the host's audio |
| `documents/<id>/project/` | the Drum Spike project document: one track per source, its hits (events), its settings, and for each source the record of the file (path, size, head hash) | only from the archive (the hits and settings), and the file records only from a file |
| `documents/<id>/service/` | the home of the service (its recent list) | yes |

The cache is a working copy. Nothing in it is the only copy of anything the user made that the archive does not hold too.

## What the archive holds

The ARA archive of the document (written by `storeObjectsToArchive`, read by `restoreObjectsFromArchive`; format version 1,
new fields are optional) holds: the document id, and for each source its persistent ID and name, the track name, the notes
(sample rate, sample count, regions), the `content_hash` of the samples that were read, the events of each track
(including the hand edits), the settings of each track (the hand-set role among them), and the export settings.
It holds NO audio and no path.

## What a restore needs from each

| Needs | From the archive | From the cache | From the host |
|---|---|---|---|
| the hits, the hand edits, the settings, the role | yes, all of it | no | no |
| the document id (the name of the project folder) | yes | the folder may be missing: it is made | no |
| the identity of a source (match to the host's source) | persistent ID or name | no | the source |
| the audio of a source | no | only as a copy | yes: the host's reader gives the samples again |
| the identity of the file (size, head hash) of a track | no | the file itself | the samples, once written to the cache |

So a restore into an empty cache has everything it needs for the hits and settings from the archive alone, and it needs the
host for the audio. The two arrive at different times: the restore is first; the audio comes when the host grants sample
access (in the test host: after the restore; in a real host: possibly much later).

## The expected behaviour

1. Restore, cache empty, audio not here yet: the project opens with the archived hits and settings; no decode; no error
   row; no round runs for a source that has a result in the archive. The track may not be drawable until the audio is here,
   but it shows its restored hits and says nothing that blames the user.
2. The audio arrives and the content is the same (hash, else sample count): the record of the track is pointed at the new
   file, the hits stay, no round (F6 rule 3). Result: no "offline" track.
3. The audio arrives and the content is another: one round, the hand edits are kept (the `keep` rule).
4. At most ONE round in all of this. Three rounds, as in the seen run, are a defect: each round replaces settings and
   costs minutes on a real session.

## Open points that the stage must decide (not the note)

- Does any path of main still give "offline (changed)" or more than one round with an empty cache? The candidates: a read
  that comes in several blocks of sources, each starting its own round; a restore that runs while the first round of
  another source of the same document is queued; a hand-set role that a round replaces when it reads the settings from the
  service (see `f5-restore-empty.md`, Limits).
- Does the page show an error row while the audio is not here? It must not (Gate line 3).

## Where the cache of a delivery build lies and when it is cleaned

Lies: `~/Library/Caches/DrumSpike/ARA` (the folder macOS may purge under disk pressure for a cache folder; that is one more
way to an empty cache). The delivery build reads no variable that moves it.

Cleaned: never by the plugin. It never removes a document folder, because it cannot know whether an archive still names it
(README, "Cache folder"). A user may delete a folder of a gone session. An automatic clean-up is an open point of the
session note and is NOT part of this ticket: a restore must not depend on it, which is what this ticket proves.

## Stages (plan; each with a fault run that fails for the named reason)

| Stage | Proves | Fault run (reason) |
|---|---|---|
| `doc-restore-empty-cache` | store an archive with hand edits and a hand-set role; restore in a new process with an EMPTY cache folder and the same audio from the host: the audio is read again from the host, no error row, no "offline" track, hits, hand edits and settings equal those of the archive, the markers, row heights and export settings of the archive are in the project document (F8, #626), at most one round | a run that keeps the cache of the store run must NOT be what the stage uses; the fault run drops the repair of the record (`DS_ARA_RESTORE_FAULT=no-repair`): the track stays "offline (changed)"; with it `DS_ARA_DOC_FAULT=restore-drop` makes the `document-data` line refuse (no markers, no row heights) |
| `doc-restore-empty-cache-late` | the same with audio the host cannot give yet: no error; the restored hits are there; when the audio arrives the track is complete (online, same hits, no round) | the same switch, or a switch that makes the restore wait for audio (the reason: error row or empty track) |

Both stages store and restore in a new process and need no drawn page, so they run on any host. Each is run 20 times under
load with `load_runs.sh` and the counts go in the report. No fixed sleep decides a pass.

## Limits

- Audio that is not the same (another content) is the F6 rule 4 and is not changed here.
- Two processes that share one session are not supported (README), also here.
- The page text "relink it first" comes from the app and is not changed (the standalone rule).
