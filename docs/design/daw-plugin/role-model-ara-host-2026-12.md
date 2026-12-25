# Role-model comparison in an ARA host: Melodyne, Auto-Align 2, Drum Spike

Date: 2026-12-25. This note adds measured behaviour to the page audit `role-model-audit-2026-12.md` (#741),
which used public pages only.

## Method

- Host: the `ARATestHost` of the ARA SDK examples (the host of the stage `conformance`). No DAW ran.
- Plugins: Melodyne 5.4.2 (VST3), Auto-Align 2 (VST3), Drum Spike ARA (VST3 of the gated build).
- Test cases: ContentReading, PropertyUpdates, ContentUpdates, ModificationCloning, Archiving, SplitArchives,
  DragAndDrop, PlaybackRendering, Algorithms, EditorView, AudioFileChunkSaving. 33 runs.
- Audio: the kick and hat fixtures of the check (48 kHz, mono, 3 s).
- The test host writes to the system log on macOS, not to stderr. Read it with
  `/usr/bin/log show --predicate 'process == "ARATestHost"'`. The files `out/conformance-*.log` of the stage are empty for this reason.
- Result of the runs: 32 of 33 ended with rc 0 and no assert. Auto-Align 2 failed PlaybackRendering with an
  assert of the test host (a read of audio on a render thread).

## What each plugin declares

| | Melodyne | Auto-Align 2 | Drum Spike |
|---|---|---|---|
| Content types it can analyse | notes, tempo, bar signatures, tuning, key, chords | none | notes, tempo, bar signatures |
| Time stretch | yes | no | no |
| Content-based fades | yes | yes | no |
| Audio file chunks | yes | no | no |
| Analysis algorithms | 7 (Automatic, Universal, Percussive, Percussive Pitched, Melodic, 2 polyphonic) | none | none |
| Older archive IDs it reads | 10 | 0 | 0 |
| Changes the sound | yes | yes | no (preserves the signal) |

Drum Spike is the same kind of ARA plugin as Melodyne (it analyses and gives content to the host).
Auto-Align 2 gives no content to the host. So Melodyne is the role model for the content path.

## Findings

### 1. After an analysis that the host asked for, Drum Spike does not tell the host that the content changed

- Melodyne: when the analysis ends, the host gets `notifyAudioSourceContentChanged`, then
  `notifyAudioModificationContentChanged`, `notifyPlaybackRegionContentChanged` and `notifyDocumentDataChanged`.
  This comes in every test case that starts an analysis.
- Drum Spike: the host gets the progress (started, 10 %, 50 %, completed) and no content notice. No test case
  of the 11 shows a content notice from Drum Spike.
- Cause: the plugin tells the first result only for a source that the host did not ask for
  (`m1b4-analyse-without-request.md`: "a host that asked waits for the notes").
- The ARA interface says the opposite. The progress notice is "not to trigger content reading". A host that
  asks for an analysis waits for `notifyAudioSourceContentChanged` and then reads
  `isAudioSourceContentAnalysisIncomplete`. The completion state of an analysis is part of the content.
- Effect: a host that follows the interface text does not read the notes, the tempo and the bars of Drum Spike
  after its request. A host that polls is not affected (the test host and the hosts checked so far poll).
- Ticket: #908.

### 2. Drum Spike never tells a change of the content of an audio modification or of a playback region

- Melodyne tells all three levels. The region notice carries the time range of the region in song time.
- Drum Spike gives notes for the modification and for the region (#852), and tells a change only for the source.
- The interface text: hosts "should now use playback region readers to visualize content in their arrangement".
  A host that shows the hits of a region from the region reader keeps the old hits after an edit in the page.
- Ticket: #908 (same change).

### 3. Smaller differences, no ticket

- Melodyne reports the progress of archiving and unarchiving. Drum Spike does not. The archive of Drum Spike is small.
- Melodyne offers its analysis algorithms to the host. Drum Spike offers none. The detection methods of Drum Spike
  could be offered this way. No host that uses it is known.
- Melodyne stores its analysis in audio file chunks. Drum Spike does not. Not needed for the present workflow.
- Note times: Melodyne gives a note from its start to the next note (a full line). Drum Spike gives each hit as a
  10 ms note at the hit sample. Both are valid. The hit sample is the product.
- Both role models pass the cases ModificationCloning, Archiving, SplitArchives and DragAndDrop. Drum Spike passes them too:
  a cloned modification and a restored source give the same 5 notes.

## Not covered

- The page of each plugin in a DAW (window, keys, follow). This needs a DAW run with the screen.
- Pro Tools and Logic as hosts: which of them poll and which wait for the notice is not known.
