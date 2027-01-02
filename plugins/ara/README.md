# Drum Spike ARA plugin (M1a, #525; M1b1, #537; M1b2, #538; M1b5, #546; M1d1, #552; M1b10, #558; M1b12, #561; M1b13, #562; M1d1, #575)

The Drum Spike plugin for DAWs: one CLAP plugin in Rust with ARA 2 and, since M1b2, an editor window,
wrapped as one self-contained VST3 (the CLAP inside the bundle). The plugin takes the
audio sources and playback regions of the host, analyses them with the Drum Spike service
(`drumspike-app`, the same detection as the desktop app), gives the hits back to the host
as ARA notes, and keeps its state in the ARA archive of the session.

Since M1b1 the plugin holds one Drum Spike service and one project for each ARA document,
for the life of the document controller (see "The session" below).

The crate is outside the Cargo workspace members (the workspace builds without the ARA
SDK); it uses `drumspike-app` as a path dependency. The ARA 2 C API is generated with
bindgen from `$ARA_API_DIR/ARAInterface.h` (the ARA SDK 2.3.0; `check.sh deps` fetches it
into `.deps`).

## Build

One command builds the CLAP (universal: arm64 + x86_64, joined with lipo; the build fails
when `lipo -info` does not name both) and one self-contained VST3 bundle with the CLAP
inside (`.deps/build-wrapper/DrumSpikeAra.vst3/Contents/PlugIns/DrumSpikeAra.clap`; the
wrapper searches its own bundle's `PlugIns` first, so no `CLAP_PATH` is needed). Since #787 the same
build makes the Audio Unit (AUv2, for Logic Pro) from the same CLAP with clap-wrapper 0.18.0 and the Apple
AudioUnitSDK (`au/CMakeLists.txt`; type `aufx`, subtype `DsAr`, manufacturer `CBVl`; universal; ad hoc signed;
`.deps/build-au/DrumSpikeAra.component` for the gate and `.deps/delivery/DrumSpikeAra.component` for the delivery).
The wrapper writes the tag "ARA" into its AudioComponents entry. The gate stages `au-tag` and `au-conformance`
prove the tag and run the ARATestHost on it; the test host registers the component for its own process only
(`DS_ARA_AU_BUNDLE`, `patches/ara-examples-2.3.0-au-local.patch`), nothing goes into a plug-in folder, and `auval`
(which needs the system registry) is not part of the gate. The `-ipc_au` run does not exist: the ARATestHost of the
ARA SDK 2.3.0 has its IPC code switched off (`ARA_ENABLE_IPC 0`) and no `ARA_Library/IPC` folder, so there is no stage `au-conformance-ipc`. There is no `auval` stage either: it needs the system registry, so the coordinator runs `auval` by hand at install time. The commands:

    ./check.sh all        # deps, build, check
    ./check.sh build      # the bundles, both test hosts, service_tool
    ./check.sh check      # the gate: check.py all
    ./check.sh affected   # deps, build, and only the stages the change needs ("Targeted gate")

The build makes two variants of the bundle. The gate variant (`.deps/DrumSpikeAra.clap` and
`.deps/build-wrapper/DrumSpikeAra.vst3`) is built with the cargo feature `test-switches`; the
gate needs it for its fault runs. The delivery variant (`.deps/delivery/DrumSpikeAra.clap` and
`.deps/delivery/DrumSpikeAra.vst3`) is built without it. It is the same wrapper with the CLAP
that reads no test switch (see "Test switches of the check"). Only the plugin crate is built
twice; the dependencies are built once.
The delivery variant is built last, so the loose dylibs in `target/<triple>/release` are the
delivery variant too. A later installer takes the bundles from `.deps/delivery`, never from
`.deps` or `.deps/build-wrapper`.

The version of every bundle is the `version` of `Cargo.toml`. The ARA factory and the CLAP
descriptor take it at compile time. `check.sh` sets `CFBundleVersion` and
`CFBundleShortVersionString` of the CLAP, and gives it to the wrapper
(`CLAP_WRAPPER_BUNDLE_VERSION`) for the VST3.

The signature is the last step of the build. Every bundle is signed ad hoc with
`codesign --force -s -`: first the CLAP inside the VST3, then the VST3 (a later change of a
bundle file breaks the seal). `codesign --verify --deep --strict` passes on the bundle, and the
seal covers the page. A real identity and the notarization are part of M2.

`./check.sh deps` fetches the third-party parts into `.deps` (or `$DS_ARA_DEPS`): the ARA
SDK 2.3.0 API headers, the ARA examples (with `ARA_Library` and the CLAP 1.1.9 and
VST3 SDK v3.8.0_build_66 companions, patched like S1, for the independent conformance
host), clap-wrapper 0.18.0 (pinned by commit, four local patches that change AAX files only.
`patches/clap-wrapper-0.18.0-aax-short-names.patch`: #998, #1005: the AAX name list is made from the clean name
"Drum Spike" ("DrumSpike" and its short forms follow); it has no name with the word "ARA", because a host
shortens the longest name by itself where the field is narrow. CLAP, VST3 and AU names do not change.
`patches/clap-wrapper-0.18.0-aax-extension-points.patch`: optional extension points of the AAX
wrapper (`extension.h`): a build can add its own sources by a CMake variable; without them the
wrapper behaves as before.
`patches/clap-wrapper-0.18.0-aax-instantiate.patch`: optional CLAP extensions (latency, params,
state) are checked before use, and a MIDI node is used only if the description declared it, so a
plugin without them runs, also in a host without ARA.
`patches/clap-wrapper-0.18.0-aax-stopped-position.patch`: #1032: while the host is stopped, the song position is the
start of the timeline selection (the place the next play starts from). The last play position does not follow a move
of the cursor, so the playhead of the page went back after each move and Tab stayed on one hit.

`patches/clap-wrapper-0.18.0-aax-transport.patch`: #923 and #927: every
transport flag is cleared on each block and set only if its host call succeeded (the beat position
also needs the meter), and a plugin without a GUI gets no view), Apple AudioUnitSDK 1.1.0 (pinned by commit), pluginval 1.0.4 (pinned SHA-256)
and clap-validator 0.4.1, and both macOS Rust targets. Heavy: run it under the host lock.

### The registration of the Audio Unit after a hand install (#1049)

macOS keeps a registration of each Audio Unit: its version and its channel sets. macOS reads a bundle again when the
content of the `Components` folder changes. A copy of new files INTO a bundle that is already there does not change
the folder, so macOS keeps the old registration until the next login. Logic then shows the old channel sets: after an
update from a mono-only build, a stereo track listed the plugin only as "Dual Mono" and without ARA, although the new
binary reported mono and stereo.

- Hand install: move the old bundle out of the folder first, then copy the new bundle in. Do not copy over it.
- After each install read the line `Component Version` of `auval -v aufx DsAr CBVl`. It must show the version of the
  build. The line `AU VALIDATION SUCCEEDED` alone does not prove it: the binary is the new one, the registration may
  be the old one.
- The installer package is not affected: an update with a test package (a signed copy with a higher version) was
  registered at once. A bundle with a broken signature is not registered again.
- In Logic a plugin that is put on a track of an open project gets its region at the first start of playback (or
  when the project is opened again), not at the insert. It is the same for mono and stereo and for Melodyne (#1050).

### The three warnings of `auval` (#805)

`auval -v aufx DsAr CBVl` succeeds and gives three warnings. They come from clap-wrapper 0.18.0 and need no change of the
plugin:

| Warning | Cause | Why it stays |
| --- | --- | --- |
| Tail Time is not supported | the wrapper answers "no tail" for every plugin | the plugin has no tail |
| Bypass Effect is not supported | the wrapper offers it only when the CLAP has a bypass parameter; the plugin has no parameters | the DAW uses its own bypass of the insert |
| MusicDeviceMIDIEvent with type `aufx` | the wrapper makes every Audio Unit with the factory that has the MIDI calls | the plugin takes no MIDI; the type `aumf` would promise a MIDI input, and a later change of the type breaks saved projects. The gate stage `au-midi` proves the CLAP has no `clap.note-ports` extension (fault: `DS_ARA_NOTE_PORTS_FAULT`) |

A fourth warning, or another text, is new: find its cause before an install.

### ARA in Logic Pro (#805)

Logic Pro 13.0.1 on Apple silicon runs third-party Audio Units in a separate host process (`AUHostingServiceXPC`).
There, the plugin window opens and shows the page, but Logic binds no ARA document controller: the page says
"No ARA". Melodyne (ARA) behaves the same in that Logic: it runs in the same host process and stays in Transfer mode.
This is a property of the host, not of the plugin.

Under Rosetta (Get Info of Logic Pro: "Open using Rosetta", or one run with `arch -x86_64`), Logic runs the plugin in
its own process and binds ARA: the page shows the track with its role, note and hits. The first start under Rosetta
scans all Audio Units again. Checked with Logic Pro 13.0.1; save and reopen under Rosetta are not yet checked.

## Channel formats (#989)

The plugin has one main input and one main output, both mono or both stereo. A new instance is mono. The host changes
the format with the CLAP extension `clap.configurable-audio-ports`, only while the instance is not active. Every other
configuration is refused. The AAX factory info lists two versions, mono (`DsA1`) and stereo (`DsA2`).

The gate stages for it (#994). `stereo-source`: a stereo file whose two channels differ gives the same events as the mono
file that holds the mean of the two channels. `ports-stereo` (host mode `ara-host ports`): an instance with the stereo
configuration applied has a stereo input and output, and `process` gives both channels back sample for sample, with
separate buffers and in place (one buffer as input and output). `ports-mono`: a mono instance next to a stereo instance
keeps one channel, in its port info and in `process`. `ports-fault`: with `DS_ARA_PORTS_FAULT=swap` and `=drop` the same
run must fail. `ports-stereo` and `ports-mono` run on the gate CLAP and on the delivery CLAP. The pass-through copies with
`ptr::copy` and skips a channel whose input and output are the same buffer.

## The editor (M1b2)

The plugin has the CLAP extension `clap.gui` (cocoa, embedded). The editor is the Drum Spike
page (`static/`) in a `wry` web view (WKWebView) as a child of the host's view, on the real
service of the ARA document. The design, the threads and the measured results are in
`docs/design/daw-plugin/m1b2-editor.md`. In short:

- The build copies `static/` to `Contents/Resources/page` of the CLAP (the VST3 carries the
  whole CLAP in `Contents/PlugIns`, page included). The plugin finds the page from the path
  that the host gives to `clap_entry.init` (the wrapper gives the path of the embedded CLAP),
  or from the address of its own code. A scheme handler for `dspage://localhost/` serves the
  files; a Content-Security-Policy keeps every request on that scheme. There is no network.
- A host that calls `set_parent` before its view is in a window (the AU view of clap-wrapper does, from its init; #805) gets
  `true` and a key shield only (row `editor_deferred`). wry 0.57 panics on a parent with no window, so the web view is built when the
  shield arrives in a window (`viewDidMoveToWindow`, row `editor_built_on_window`). A `destroy` or a new parent before that ends the wait
  and takes the shield out. Stages `editor-no-window` and `editor-no-window-fault` (`DS_ARA_EDITOR_FAULT=immediate-build`).
- A shell script (`src/editor/shell.js`) gives the page `window.__TAURI__` and sets
  `window.__DS_HOST_MODE__`. `invoke` runs `drumspike_app::call::run` on the service of the
  document, on a thread of its own, never on the host's main thread.
- The web view is made, used and dropped on the host's main thread only. One web view lives
  as long as the plugin instance (wry 0.57 leaks a dropped web view, see the design note).
- Which hand edits survive a round: hits the user added, moved or edited, and the settings of a track
  (role, mix, params), also across a region change. A hit the user DELETED stays deleted too (#678).
  The rule: the plugin keeps, per track, the times of the hits that the last round gave (the
  detected list). A time of that list with no hit in the user's events is a delete (a hit that was
  moved away leaves a delete at its old place). After a round, a detected hit within 20 ms of a
  delete is removed again, unless the user's events held a hit at exactly that time before the
  round or the hit is one the user placed. The deletes are carried from round to round and the
  detected list is in the archive, so they hold after a save and a restore. A delete ends when the
  user's events hold a hit at its time again (an undo, a Re-analyze or a changed detection setting
  in the page puts the hits of its result into the user's events), when the track is analysed
  again after an error (Retry), and when the audio of the source changes. The `job` row of a round
  names the count of hits removed again per track (`deletes_kept`). A job of the page (a re-analyze,
  a changed detection setting) resets the list to its result, and a content update or a Retry with the same samples keeps it
  (#692). The editor refuses an edit by index on a hit list that a round or a restore changed after the page read it (409,
  the page reads the list again). The design notes are `docs/design/daw-plugin/m678-deletes.md` and `m692-page-deletes.md`.
- A round of the plugin keeps the hits the user placed in the page (the app's "keep my edits"),
  and after a round the page loads its project again (the event `plugin-reload`). The host owns
  the track set and the project files: the editor answers 403 for the commands that change them,
  for the agent skill, the feedback post and the app's own audio transport. Every command of the
  app is in exactly one class (a unit test walks the app's registry).
- Keys (M1b12, #561, #726): with the focus in the plugin view, a key that a command of the page has in host mode stays
  with the page, and so does every key while a text field or a dialog of the page has the focus. A key that no command of
  the page has (and the system keys Cmd+Q, Cmd+H, Option+Cmd+H, Cmd+M, Cmd+`, Shift+Cmd+`) goes on to the host, so the keys of
  the DAW work as long as the plugin has the focus. The page posts its keys and a focus flag to `/__ds/keys`; until it has,
  and after the editor closes, the plugin takes every key. The web view sits in a key shield; a local
  event monitor decides before the host's menu and views, and a mouse monitor gives the keys
  back to the host on a click outside the plugin. The space bar plays and
  stops the host through the page, not as a key. The design, the exception list and the evidence are in `docs/design/daw-plugin/m1b12-keys.md`.
- Selection (M1b13, #562): the page follows the selection of the DAW. The host calls `notifySelection` and `notifyHideRegionSequences`; the
  plugin maps them to the tracks of the page and sends the page event `plugin-selection` (`selection.rs`, pure rules with unit tests). The page
  selects the first selected track and scrolls it into view, marks the others, draws the time range of the host as a band that is not its own
  hit selection (the range goes from song time to source time through the regions of the first selected track; a range in no region is not
  drawn), hides the hidden tracks with one text that names how many, and takes the selection of the host only when no pointer or key action of
  the user runs. View > Follow the DAW Selection in the page menu turns it off. ARA has no call for the other direction: a click in the page
  does not change the DAW. The rules, the proof and the hand check are in `docs/design/daw-plugin/m1b13-selection.md`.
- Leftovers (M1d1, #575): the page in a DAW shows the name of the DAW track in every text (one helper, `trackLabel`), has a read-only tempo
  (the DAW gives it), no unsaved dot, an export dialog with a drop hint and a collapsed destination, a help of five steps with a first-open
  line, and one message after the DAW changed the audio of a track (the page event `plugin-reload` carries the keys of those tracks as `audio`,
  the `job` row as `audio_changed`). The rules, the list of places and the hand check are in `docs/design/daw-plugin/m1d1-leftovers.md`; the
  stage is `editor-leftovers` (fault runs `left-key`, `no-audio-reason`).
- A calm strip (#689): in a DAW the top bar does not repeat what the DAW owns. Play, stop, follow, the counters, the nudge value, snap, the zoom list, the brand icon and the dirty dot are
  hidden (they stay in the menu button and on their keys), and the Inspector toggle is hidden in a low window. The document line is a text of the status bar; with no track the lanes
  carry the one text. A selected hit shows Hit, Time and Velocity (the rest is the tooltip). A row header says "snare · D2" (the note number and the hit count are its tooltip). A track error
  has at most 40 characters after the DAW name (`firstopen::SHORT_MAX`); the long explanation is the row field `tip`. Under 260 points the small height has lower lanes, so two rows are whole at
  900 x 180; the stage `editor-geometry` measures it (part `editor-geometry-strip`, fault run `old-strip`).
- The web view uses a non-persistent data store: the page keeps no settings between two
  openings of the editor (open point: wry 0.57 cannot place a persistent store in the cache folder).

## The delivery (M1c1)

The MIDI and the spikes leave the plugin by a file drag out of the plugin window and by an export into a folder. The
design, with the reasons and the risks, is `docs/design/daw-plugin/m1c1-delivery.md`. The short form:

- Time: the export of a document is in song time. Every file starts at song position 0; each hit is at its song position
  through the playback regions of the last round (`deliver.rs` `HostTime`, which the plugin gives to the service with
  `Service::set_export_time`; the page cannot set it). A hit in no region or before song 0 is left out and counted
  (`outside_song` in the answer). A WAV has a `bext` chunk with time reference 0. The files are named after the DAW track.
- Tempo: the MIDI file has the tempo map of the host when the host gives its ARA timeline (`musical.rs`, `tempo_ara.rs`);
  else one tempo of the process call; else 120 BPM, and the page says which. The report row `musical_context` says what the
  host offered.
- Audio spikes (M1c2): the spike types Audio and Both of the dialog write `<track>_audio_spike.wav` in song time: the snippet of each hit is
  cut from the source audio and put at the song position of the hit (`export_song::song_pairs`); same length, start and time reference 0 as the
  synthetic file.
- Drag: `plugin:drag|start_drag` starts the native drag on the host's main thread, only with the left button down, for files
  in `Exports/` of the document or in a folder chosen in this editor (`deliver.rs`).
- Folder: `dialog.open` with `directory` is the sheet `plugin_pick_folder` (an open panel in directory mode on the window of
  the plugin view). The folder joins the list of this editor session and the list of the document (`export-folders.json` in the
  folder of the document, written by the plugin only, checked again at every use; M1c2). A command may write to a `dest` outside
  the document folder only when it is the default export folder of the document (`Exports/` of its project, also before it
  exists) or one of those folders (exact canonical equality, no prefix; `deliver::dest_allowed_in`).

## One drag (M1c3)

The plugin makes the files of the delivery before the user asks (design: `docs/design/daw-plugin/m1c3-one-drag.md`). A worker thread (never an
audio callback, never the main thread) looks again after each round and each edit, after 0.8 s of quiet, and writes ONE file per DAW track and kind
to `Exports/.prepared/` of the document: `<DAW track>_spike.mid` (made at once), and `<DAW track>_spike.wav` and `<DAW track>_audio_spike.wav` (made after
their first use in the session, 3 s of quiet), plus `Drums_merged.mid` (all drums on one note track). A set carries a hash of what it was made from; a
handle whose set is older than the hits now says `preparing` and is not draggable. The worker writes only in `.prepared/`; a take (the start of a drag) hard-links the prepared file into `Exports/Dragged/` under its name (numbered when another file of that name is there; nothing in `Exports/` or `Exports/Dragged/` is ever replaced or deleted).
Since #1042 an audio file of a take goes into the folder of the DAW session (`Audio Files`, else `Drum Spike`); the stages `drag-folder` and
`drag-folder-fault` prove the choice with `DS_ARA_HOST_FILES`.
The page shows three handles in each row header and four in the toolbar (`static/deliver.js`, host mode only). The shell commands are
`plugin_deliver_state` (and the page event `plugin-deliver`), `plugin_deliver_take` and `plugin_deliver_want`. `.prepared/` is bounded at 2 GiB.
A delivered file keeps its content; a new drop after an edit brings a new numbered file. Delete the old clips in the DAW before the new drop.

## States at the first open (M1d4)

The plugin keeps one state per DAW track row and one for the document, and the page only draws them (design: `docs/design/daw-plugin/m1d4-first-open.md`).
A source has a state before it has a project track: waiting for the audio, asking the DAW for it (after a Retry), reading, analysing, done (hit count), failed (the reason in
DAW words) or offline (the DAW gives no audio). The shell commands are `plugin_host_states` (and the page event `plugin-states`) and `plugin_host_retry`. A limit changes
only the shown state and never cancels work: a source that no read began for 30 s is offline, a read with no progress for 120 s is failed, an analysis longer than
10 minutes (and 3 times the audio) is failed; a late arrival brings the real state back. Retry runs only the failed rows: the service analyses only those tracks, the edits
and settings of the other tracks are not touched, a press while a job of that row is alive starts no second job, and it is no undo step. A row that is not done has no
ready drag handle. A panic in the state path answers with the last good list. The report row `state_retry` carries counts and row ids only (no name, no path).

## Cache folder

The plugin writes only below one cache folder:

    ~/Library/Caches/DrumSpike/ARA

(`DS_ARA_CACHE` overrides it in the check.) Inside it, one folder for each ARA document:

    documents/<id>/audio/<n>-<stem>.wav   the source audio the host delivers through the
                                          ARA audio access controller, one file per ARA
                                          audio source of this document
    documents/<id>/project/               the Drum Spike project of the document (one track
                                          per audio source; the host's playback regions
                                          are the segments of the track)
    documents/<id>/service/               the home folder of the service

The plugin never writes into an audio file of the session, and nothing below the user's
home outside this folder and one more: the folder of the user defaults (below). That folder is
made at the first Save of a default or a preset, never by a read.

## User defaults and presets (M1d3, #577)

    ~/Library/Application Support/DrumSpike ARA/defaults.json
    ~/Library/Application Support/DrumSpike ARA/Presets/<name>.json

The design is `docs/design/daw-plugin/m1d3-defaults.md`. Three levels: built-in values, then this file, then the session (the project of
the document and the ARA archive). The file applies to NEW tracks only; a restore never reads it, and a session opens as it was saved. It
holds per role (kick, snare, tom, hat, cymbal, other) a list of 1 to 8 MIDI notes and the detection settings (thresholds, min_gap_ms,
refine, vel_lo_db, vel_hi_db, vel_cut_db). Only `roles` is read; other parts (`follow`, `export`) are ignored and kept. Every value is
range-checked on read; a bad value gives the built-in value and one report row. A file that is a link, a folder, bigger than 256 KB or
unreadable is ignored. A file with `v` above 1 is read and never written. A Save changes one role and keeps every field it does not know;
two processes that save at once: the last writer wins for the whole file (a role saved a moment before by the other process can be lost) and a reader never sees half a file (a temporary file and a rename). A damaged file is copied to `defaults.bad.json` (up to five copies, never overwritten) before a save replaces it; when the copy fails the save writes nothing. A preset is never replaced by a name that maps to its file name, and a replace of the same name asks first.
`DS_ARA_USER_DIR` moves the folder in a gate build; a gate build without it has no folder, and a delivery build reads no variable.
Presets: `General MIDI` is built in; a file preset is `{"v":1,"name":...,"roles":{...}}` (not the kit preset format of the app).

Stages (all with a fault run): `defaults-units`, `defaults-new-track`, `defaults-hostile`, `defaults-real-path`, `defaults-writers`,
`defaults-standalone-control`, `doc-archive-export`, `doc-archive-export-store`, `editor-defaults`; the page is proved by `tests/e2e_app/test_host_defaults.py` and the standalone app by
`tests/test_standalone_plugin_files.py`. The archive keeps the export settings of the document in the optional field `export` (`formats`,
`midi_mode`, `compensate`; never a folder); the version stays 1.

Report rows of this part never hold a path: the folder is the fixed word `defaults-folder`. Rows: `defaults_invalid` (file, why, count, the
first five names of the bad fields), `defaults_path_refused`, `preset_invalid` (why, count), `restore_refused` (what, the names of the
refused export fields). They are in the privacy class "no path, no track name, no audio name".

The id registry (which keeps two live documents apart) holds for ONE process. Two processes
that open the same session file share `documents/<id>`: the plugin does not lock the folder.
A host that runs the plugin in more than one process (a plugin sandbox, two instances of the
DAW) must not open one session in both at the same time.

The plugin never removes a document folder. It cannot know whether an archive of the host
still names it. The size of a folder is about the size of the audio of its sources as 32-bit
float: 4 bytes for each sample and channel (a mono source at 48 kHz: about 11.5 MB for each
minute), plus the project (small). A user can delete a folder of a session that is gone; the
next restore of an archive that names it then starts from the stored events and the host's
audio again. An automatic clean-up rule is an open point (see the session note).

## The session

One document controller owns one `drumspike_app::Service` (made with the controller,
dropped with it) and one project folder. The id of the folder is made by the plugin once per
document and stored in the ARA archive, so a restore in a new process finds the same folder.

Hosts use two families of archive calls. `storeObjectsToArchive` and `restoreObjectsFromArchive` are the newer ones. Reaper 7
uses the older `storeDocumentToArchive`, `beginRestoringDocumentFromArchive` (answers true) and `endRestoringDocumentFromArchive`
(#662); they run the same store and restore code, and the archive is the same. The report has a row `archive_store` or
`archive_restore` (`kind` `objects` or `document`, `bytes`, `ok`) for every call. Stages: `doc-archive-old`,
`doc-archive-old-fault`, `doc-archive-old-reopen`, `doc-archive-old-reopen-fault` (#664: a reopen as Reaper does it leaves no
folder of the temporary document id; the report row is `temp_folder_removed`). See `docs/design/daw-plugin/reaper-archive-calls.md`.

- A request to analyse sources adds them as tracks to the open project. The rule: whenever
  the set of analysed tracks of a document changes (a request adds sources, a source is
  destroyed, the regions or the properties of a source change), the result of ALL tracks is
  the result of one analysis of all those tracks together, as the service gives it (the
  session steps cross bleed, ghost gate, tom bleed and flam run over the tracks of one job,
  so a job over the new tracks alone would never let a track see the other microphones).
  Every round takes a fresh snapshot of every source. Requests that arrive within 250 ms of
  each other (at most 2 s in all) are one round; the report names the number of rounds. The
  project is saved after every round. A request for a source that already has its result
  changes nothing and starts no round.
- A source is one track for its life (the key is its creation index). A round that fails or
  is cancelled leaves the tracks; the sources of that round are complete for the host (it
  must not wait for ever) and have no notes, and the next request for them runs a round
  again. The service answers a result for every track: a track it could not analyse (a WAV
  that cannot be read) is named in the `errors` of the `job` row and the round is marked
  `partial`. If that track never had events, it has none and no notes. If it had events from
  an earlier round, they STAY in the document, in the archive and as notes, and the `job` row
  names the track in `stale`: they are the events of an earlier round, never the result of
  this one. The archive stores the mark per track (an archive without it loads as not stale); a
  restored stale track needs analysis, so the next round with audio analyses it again. Its source ends without a new result (complete for the host, retried at the next
  request). A track whose audio is not here (a track restored from
  the archive, or a cached file that is not the one the reader wrote: the plugin checks the
  size against the samples it wrote) is named in `skipped`, keeps its stored events, and
  marks the round `partial` too. A source whose audio does not come is waited for 30 s after
  its request; then the round goes on without it, the `job` row names it in `late`, a
  `source_late` row is written and the round is `partial`. When the audio of that source comes
  later, a round takes it at once (the host need not ask again); a later request does the same. The `job` row lists the tracks that took part. A move of a region in playback time
  alone (not its modification range) is no change and starts no round.
- A round publishes in one step (F5, #572). The notes, the track names and the completeness of its sources, and the
  events and settings of the document, change while the two locks that a store takes (events, then settings) are held.
  A store by the host at any time (the host stores while a round publishes, or before the first round has ended) writes
  the last complete state: the document before the round or after it, never the notes of a round with the events of
  the round before. A store before the first round has ended writes the sources with no notes and no events; the
  sources then have no result (a restore treats a source with no events entry for its track so, also in an archive
  written in the window of an older build), so the next round with their audio analyses them. The store never waits for a round
  (it waits only for the publication of one, which copies notes and takes microseconds). Design note:
  `docs/design/daw-plugin/f5-restore-empty.md`.
- The notes of an earlier source can change in a later round (a bleed hit leaves the output).
  The plugin then tells the host: in `notifyModelUpdates` it calls the host's
  `notifyAudioSourceContentChanged` for exactly those sources, and serves the new notes. The first result of a source is told too,
  also to a host that asked for the analysis, and each change of the hits is told for the audio modifications and the playback
  regions of the source as well (#908, `docs/design/daw-plugin/m908-content-notices.md`).
- The grade of the notes (#1031) is `kARAContentGradeAdjusted` while an edit of the user is in force: a hit of the track
  is added, moved, edited or switched (`is_kept` of the app), or a hit of its detected list is gone (a delete, also one
  that a later round keeps away: `deletes_kept`). A follower has the grade of its leader's edits. An undone edit, or a
  new analysis that leaves none, gives `kARAContentGradeDetected`. The tempo and the bars are always detected. A change
  of the sensitivity that takes detected hits away counts as a delete; a review mark and a Learn Forget do not.
- `destroyAudioSource` removes the source from the controller's list at once; its track
  leaves the project (and its cached audio the cache) on the worker thread, and the tracks
  that are left are analysed together again.
- A restore from the archive sets the events of the document and the notes of the sources
  on the calling thread, then sends the project part to the worker: the worker may be busy
  for minutes with another document, and an archive stored in that time must carry the
  events. The worker writes the project document with the stored events and opens it. It
  decodes no audio file. The archive comes from a file the user may have edited: the stored
  document id is taken only in the form the plugin makes (16 lowercase hex digits), a track
  name only without a path separator and without `..`; anything else is replaced (a fresh id,
  a name from the source name) and the report says so. An id that another live document of
  the process holds (a session file that was copied, or opened twice) is not taken either:
  the second document keeps its own fresh id and its folder starts from the archive data. A restored track's source points at the cache path where the
  reader would write the audio; that file does not exist until the host gives the audio
  again. `project_open` and `events_get` work without it; a call that needs the audio gets
  the app's own offline answer (a crate test), and a later round skips such a track and keeps
  its stored events. An archive of M1a (version 1, no document id) restores into a fresh id;
  the archive version stays 1 (the two new fields are optional).
- Two document controllers in one process have their own service, folder, source numbering
  and file names.
- All of this runs on the plugin's worker thread. Nothing runs on the audio thread, and the
  host's main thread only reads and writes the state it needs for the ARA calls.
  `destroyDocumentController` stops the readers (each ends at the next block of 64k samples,
  so the join lasts as long as one host read call), cancels a running analysis, and then waits
  for the worker for the rest of 500 ms, counted from the start of the call. The plugin bounds
  its own work to 500 ms; the join of a reader is as long as the host's read call inside it,
  which the plugin cannot bound (a cancel that arrives before the analysis starts ends the
  round without running it); the worker owns the document through shared ownership and finishes the save on its
  own. When the host unloads the plugin library (`clap_entry.deinit`), the plugin cancels
  every running round, tells the worker to end and waits for it at most 1.5 s; the cancel
  takes effect between two tracks. A worker that is still inside one track after that stays
  behind (a thread cannot be stopped from outside), and the report says `ended: false`. A
  host that loads the library again in the same process gets a new worker.
- The reader threads and the worker thread run inside the panic guard. A panic in a reader
  ends that read as a failure and tells the worker; a panic in the worker ends the round it
  happened in (its sources end without a result) and the worker starts again. No function
  pointer of the host is unwrapped in the plugin code (the host tables are optional input).

## Analysis without a request (M1b4)

The plugin analyses a source as soon as its audio is here. The host need not call
`requestAudioSourceContentAnalysis`: LUNA does not (the finding of the first run in a real DAW).
A request still works and gives the same result, with no second round for the same audio. A
source restored with its result is not analysed again because its audio is read. The rule and
the finding are in `docs/design/daw-plugin/m1b4-analyse-without-request.md`.

The plugin also reads new samples when the host sends `updateAudioSourceContent` (signal changed)
and analyses them, and it tries a failed round again by itself (three times, then a row
`retry_gave_up`). Stages `no-request-update`, `no-request-retry`, `no-request-retry-limit`,
`no-request-cancel` and `no-request-spawn`, each with a fault run; the rules are in the design note.
Test host options: `grow --update-content <k>:<wav>`, `--linger-ms <n>`, `--cancel-read <phase>`.

The stages `source-rate-change` and `source-rate-change-fault` (#868) send `updateAudioSourceProperties` alone for the analysed hat (48000 Hz to 44100 Hz, `--update-props 3:<wav>`: access off, inside an edit cycle): the plugin reads the new audio again and analyses it, the notes in seconds stay within 1 sample of the new rate; `DS_ARA_ROUND_FAULT=ignore-update` (no new read) must be refused.

The test host has a mode for it: `ara-host <bundle> grow --files <wav>... --no-request` (the
host enables the samples access and never requests). `--request-order read-first|request-first`
and `--slow-read <k>:<ms>` make the other orders of the stages `request-order` and
`no-request-group`. The switch `DS_ARA_ROUND_FAULT=request-only` brings back the old way (a round
only on a request); the stage `no-request` then fails with "no round". The stages are
`no-request`, `request-order`, `no-request-group`, `no-request-restored` and
`editor-no-request`, each with a fault run.

The plugin has the CLAP extension `clap.state` (LUNA asks for the state of every instance and
logged "loadPreset failed" without it). The state is a small versioned blob with no project
data; load accepts an empty stream and a newer version. Stage `state`, with the fault switch
`DS_ARA_STATE_FAULT=strict`. The VST3 wrapper maps `getState` and `setState` to these two
functions; no tool in `.deps` calls them on the VST3 alone, so they also have unit tests.
The report has evidence rows of what the host sends (`view_selection`, `view_hide_sequences`,
`process_first`, `transport_seen`); the audio thread writes none of them.

## The host transport (M1b5)

The page in the editor follows the transport of the host: the playhead moves with the host, stops
with it and jumps at a locate. The plugin sets `B.hostTransport` in the shell script of the page
and feeds it. The page plays no audio. Play, stop and locate of the page go to the host (next
section).

- **Source:** the transport of the CLAP `process` call (song position in seconds, play flag). ARA
  gives a plugin no transport. In the VST3 the wrapper fills the same fields from the host.
- **Hand-over:** the audio thread stores atomics in a sequence lock (no mutex, no allocation, no
  row). The long poll `/__ds/transport` of the editor reads it.
- **Rate:** one message at a change of the state or a jump, 25 a second while the host plays, none
  while it is stopped and unchanged.
- **Mapping:** the playback regions of the last round (the ones the notes use) turn the song
  position into the source time that the page shows. Outside every region the playhead runs on
  with the offset of the nearest earlier region.
- **No transport** (no process call, or a call without one): the playhead stays, no message, no
  error row.
- **Report rows:** `transport_seen` (first process call with a transport, with its `source`),
  `transport_page_first` (first message to a page) and `transport_stale` (a playing host stopped
  its process calls).

The test host plays a transport script: `ara-host <bundle> editor --editor-mode transport
--transport script|loop|null|none [--regions-all a,d,p]`. Stages `transport-handover`,
`editor-transport`, `editor-transport-measure` and `editor-transport-none`, each with a fault run
(switch `DS_ARA_TRANSPORT_FAULT`). The design is in `docs/design/daw-plugin/m1b5-host-transport.md`.

## The page moves the host (M1b7)

Play, stop and locate in the page move the transport of the host, as the ARA editors of other
plugins do. The page time is a time of the source; the plugin turns it into a song position with
the playback regions of the last round (the inverse of the mapping of M1b5) and calls the ARA
playback controller of the host (`requestStartPlayback`, `requestStopPlayback`,
`requestSetPlaybackPosition`). The position that the host lands on comes back through the
transport follow of M1b5. The page does not move its own playhead for a play or a locate that the
host did not do.

- **Shell commands:** `plugin_host_play`, `plugin_host_stop`, `plugin_host_locate`,
  `plugin_host_cycle` (#817: the loop of the DAW, `docs/design/daw-plugin/m1b19-cycle.md`) and
  `plugin_host_offer` (not commands of the app). The shell script of the page calls them from
  `B.hostTransport.play/stop/locate/setCycle`.
- **Thread:** the calls to the host go to the main thread of the host, the thread of the document
  controller. The request thread never calls the host.
- **Several regions:** a region that holds the page time and the host position, else the first
  that holds the page time, else the one that holds the host position, else the first region.
- **No region** (no round yet, a source without a region): nothing is sent and the page says why.
- **No playback controller, or a call that is not offered:** the Play button and the ruler show
  "not available" with a text that names the host. No error row is written.
- **Order:** one queue of host requests per editor; the newest locate wins, at most 8 wait, they do
  not use the budget of the app commands, and a closed editor makes no call.
- **Selected track:** the follow and the locate use the regions of the track the page has selected
  (the shell tells the plugin), and the time of a locate is bounded.
- **A host that does nothing:** the shell shows the last host position again after 1 s.
- **Report rows:** `playback_offer` (what the host gives, at the creation of the document
  controller), `playback_request` (the first request of each kind) and `playback_unavailable` (the
  first refused request of each kind).

The test host has a playback controller: `ara-host <bundle> editor --editor-mode playback
--transport follow --playback full|ignore|partial [--snap <s>]` (without `--playback` it gives
none). Stages `playback-map`, `editor-playback`, `editor-playback-none`, `editor-playback-partial`
and `editor-playback-refused`, each with a fault run (switch `DS_ARA_PLAYBACK_FAULT`). The design
is in `docs/design/daw-plugin/m1b7-page-moves-host.md`.

## The names of the tracks (M1b10)

A DAW may give an audio source a machine name (LUNA: 32 hex characters). The page shows the name that
the user sees in the DAW. The plugin keeps the names from `createRegionSequence`,
`updateRegionSequenceProperties`, the playback region properties (`regionSequenceRef` and `name`)
and the audio source. The display name of a track is, in this order:

1. the name of the region sequence (the DAW track) of its first playback region (the lowest start
   in song time),
2. the name of that playback region,
3. the name of the audio source (the track name as it was before M1b10; a source with no playback
   region has this one).

Two tracks with one display name show a difference: the later source gets a number (`Toms (2)`).
The display name is a label. The key of a track (its hits, its files, the archive) stays what it
is: the archive has no name from the host, so an archive and the events are byte for byte the same
as without names.

- **Where the page gets it:** `display_name` in every track of the answer of `tracks_get` and
  `project_get` (the plugin adds the one key; the track key is not touched). The page shows it in the
  track header and in the Inspector name field (`static/tracks.js`, `static/inspector.js`); every
  command still sends the key.
- **A rename of the DAW track and a move of a region** to another track change the display name
  with no analysis round: the plugin tells the page to reload its project (`plugin-reload`).
- **Report rows:** `track_names` (the display names that differ from the track name, when they
  change) and `state_call` (every call of the host to `clap.state`, M1b10).
- **The role follows the DAW name (item 8):** the role guess of a new track reads the DAW name, then the
  name of the audio source, then the audio (as the scan of the app does), then `other`. A new DAW name that
  gives another role changes the role of a track whose `role_source` is not `user`, with its default note,
  and starts one round. A role set by hand is never changed. Stages `editor-roles` and `editor-roles-fault`.
- **The name of a clip when the DAW track name says nothing (#772):** LUNA calls the tracks of two imported files "Drums"; the
  playback regions (the clips) are "Kick In" and "Snare Top" (`ARAPlaybackRegionProperties.name`; the audio source has a machine name
  and the plugin does not read the audio modification name). When the name of the region sequence gives no role (`guess_role`, the
  one table above, no list of generic names; a room, bus or mix name stays) and every clip of the track has a name that gives one
  and the same role, the track shows the name of its first clip as label and as role guess (`names::clip_name`). Clips that
  disagree, a clip with no name or with no role change nothing. A role set by hand still wins. The answers of `tracks_get` and
  `project_get` carry `name_from: "clip"` and `daw_name` for such a track, the rows of song time carry `daw_name`; the page shows the DAW
  track name in the tooltip and the role hint as the icon "Aa" with a dashed frame ("from the clip name"). Stages `editor-clip-name`
  and `editor-clip-name-fault`. The standalone app has none of it.
- **The order of the DAW tracks (#795):** the DAW owns the order of the tracks. The answers of `tracks_get` and `project_get` list the tracks in the
  order of the DAW tracks (`orderIndex` of the region sequence of the first region of the source): for new tracks, for tracks restored from an
  archive (which come in the order of the sources) and after the user moves a DAW track (`updateRegionSequenceProperties`: the page reloads its
  project, no analysis round, a row `track_order` in the report). The sort is stable: two sources on one DAW track and a host that gives no
  `orderIndex` (`i32::MAX`) keep the order of the document. The document itself is not changed. In host mode the page has no row drag and the plugin
  refuses `tracks_reorder`: one owner of the order. Stages `editor-order` and `editor-order-fault` (`DS_ARA_NAMES_FAULT=no-order`). The standalone
  app keeps its row drag.
- **A restored track takes the role of its label (#797):** after a restore (`restore_with`) each restored track whose `role_source` is not `user` takes the role
  that its label gives (the DAW track name, else the clip name, #772) when that role differs from the stored one: the same path as a rename of the
  DAW track (`apply_label_role`: role, `role_source` "guess", `role_match`, the note and the colour when they were the defaults). A role the user chose
  stays, a hand-set note stays, a label that gives no role changes nothing. The restore names the sources (`RestoreResult.redetect`); the next round with their
  audio finds their hits again once (the plugin asks for it with a touch; a source whose audio is read later asks when its repair ends). A second restore of the
  saved project finds the role equal: no role change, no round. Stages `editor-restore-role` and `editor-restore-role-fault`
  (`DS_ARA_RESTORE_FAULT=no-restore-role`).
- **One name table, a role left open (#690):** the role guess is `drumspike_app::roles` (the table of the app's track scan: English, German, the
  owner's scheme `k in`, `s top`, `t1` to `t4`, `oh`); the plugin keeps no second list. A DAW name of a room, a bus or a mix (`Mix`, `Drum Bus`,
  `Snare Room`: `is_excluded_name`) gives no role and asks no audio. A word counts only whole or as a table term, so `Bass` and `Kickstart Synth`
  stay open. `tracks_get` and `project_get` carry `role_open` for each track: true when the role is `other` and no name, no audio and no hand set
  it (the page shows the row state, not a sentence). Stages `editor-roles-table` (DAW tracks Snare Top, Kick In, Tom 2, Mix) and
  `editor-roles-table-fault` (the table off: the check names `Snare Top`).
- **The restore keeps the settings of the user (N10):** the archive has an optional field `settings` for each
  source (the track record without events), so role, `role_source`, note, colour, parameters, mix, Learn, layer
  and sampler settings come back after a restore; a track the archive holds no settings for is guessed as before.
  The archive version stays 1. Stage `restore-settings` and its fault run (`restore-guess`).
- **Test host:** `--seq-names`, `--seq-of`, `--region-names` (region sequences and region names),
  and in the editor mode `names`: `--rename-seq <j>=<name>` and `--move-region <i>=<j>`.
  Stages `editor-names` (on the CLAP and on the plugin inside the VST3) and `editor-names-fault`
  (switch `DS_ARA_NAMES_FAULT`). The design is in `docs/design/daw-plugin/m1b10-track-names.md`.

## The playback renderer (#640)

The DAW binds the plugin as ARA playback renderer (report row `bind_to_document_controller`, `assigned_roles` 1).
With that role the DAW gives `process` no clip audio: the plugin plays the source audio of the clips the host added
to the instance (`addPlaybackRegion`, `removePlaybackRegion`) at their song position. The song position is the
transport of the process block (`song_pos_seconds`); the output is silent when the transport does not play or gives
no seconds. An instance without the renderer role keeps the pass-through. The design is in
`docs/design/daw-plugin/m640-render.md`.

- **Ratio 1.0 only.** Source sample = `start_mod + (song - start_play)`. A clip whose song length differs from its
  source length plays 1:1 from its start up to the shorter length; there is no stretch algorithm. The song-time
  export and the rows of the page follow the same rule (#640 part 3, `deliver::clip_lengths`): a clip WITHOUT the
  timestretch flag is 1:1 everywhere (`song = start_play + (source - start_mod)`, no scaling by `dur_play / dur_mod`),
  and a hit at or behind `min(dur_mod, dur_play)` from the clip start is not exported and not drawn. The DAW gives the
  flag 0 for every clip, also where it draws the clip stretched; the page then says that the DAW shows the clip
  stretched and that Drum Spike plays and exports it at its own speed. A clip WITH the flag keeps the linear mapping
  and the old warning. A mono source goes to every output channel, a source with more channels gives
  channel `c` to output channel `c`. Overlapping clips are summed.
- **Real time.** `process` takes no lock, allocates nothing, reads no file and writes no row. The reader thread keeps
  the samples of each source in memory (an `Arc`); the host's thread, the reader thread or the worker builds the
  table of clips and swaps it in; the old table is freed after the audio thread left `process`.
- **Report rows** (written by a worker or main thread, never by the audio thread): `region_create` and
  `region_update` (`transformation_flags`, `start_mod`, `duration_mod`, `start_play`, `duration_play` of each clip),
  `renderer_region` (`add` or `remove`, the renderer, the region, the counts added, removed and held),
  `process_input` (the number of input ports and the channels of the first block) and `process_input_peak` (the first
  non-zero input peak and its block, or `found: false` after 4096 blocks).
- **Stage `render`.** `ara-host render` binds one instance with the renderer role and one with the editor view role,
  adds two clips of a mono source and two of a stereo source, plays the song from 0 s in blocks of 997 frames and
  compares the output with the source audio sample by sample (exact f32 bits). It also checks the silence of a
  stopped transport, of one without seconds and of none, the silence over a clip the host removed, the pass-through
  of the second instance and the report rows. The fault run `render-fault` uses `DS_ARA_RENDER_FAULT=silent` and
  `=shift` (every clip one sample late): both must fail.
- **Audio not read yet (#1018).** `activate` (the host's main thread) waits for the reads of its clips' audio, so a
  render that starts at once has the signal from its first block. The wait is bounded: it ends when no read moves for
  500 ms, after 2 s, or when all instances together have waited 3 s (the budget is whole again after 10 s without a
  wait). The row `activate_wait` (`ms`, `pending`, `reason`: done, stall, cap or budget) is written only when there
  was something to wait for.
- **Stages `render-early`, `render-early-fault`, `render-early-limit` (#1018).** `ara-host render --early` does not
  wait for the read before it activates. With `--slow-read 0:400` the output is the source sample by sample and the row
  `activate_wait` exists; with `DS_ARA_RENDER_FAULT=no-wait` the same run must fail. With `--slow-read 0:8000`
  `activate` returns within its limit, the clip is silent and the run ends.
- **Hear a hit (#740, audition as in Melodyne).** With the DAW stopped, Audition Hit (A, the menu) and Audition on Tab (U, the toolbar
  button) play the hit window of the track (30 ms before to 250 ms after the hit, the range of a range selection) once through the output
  of the plugin. The page sends the shell command `plugin_host_audition` (`{track, start, end}` in the time of the audio file; `{stop: true}`
  ends the preview, `{state: true}` asks whether one sounds). The plugin cuts the window out of the audio of the track and hands it to the
  preview voice of `render.rs` (`Preview`): one more voice next to the clips, with its own first frame, length and gain. A new preview
  replaces the one that plays. The first plugin instance that processes claims it (the others stay silent), and a preview that no instance claims
  in a second is dropped. While the DAW plays the plugin mixes no preview: a request is refused with `daw-playing`, a preview that sounds ends in
  the next block, and the page says "the DAW plays: no preview" and sends nothing. There is no loop, no half speed and no layer one-shot in a DAW.
  The standalone app keeps its own audition (`static/transport.js`, `audition()` takes the host path only in host mode). Not proven: a real DAW
  (the stage uses the test host; no DAW was tried).
- **Stage `editor-audition` (#740).** Mode `audition` of the editor host with the transport `audition` (it stands still until the page's first
  report, then plays from song 0) and two sources (kick and hat, 48 kHz mono). The page auditions the selected hit and, with Audition on Tab on,
  the hit that Tab steps to; after each request the driver waits until the plugin says the preview has ended. The host keeps every sample of the
  output (`ara-host` row `audition_out`): each window is in it as the exact run of samples of the audio of its track, nothing else sounds, and while
  the host plays the output is the sum of the clips alone, the page sent no request and said so, and a request that reaches the plugin is refused.
  The fault run `editor-audition-fault` uses `DS_ARA_AUDITION_FAULT=no-voice` (no voice starts) and `=mix-while-playing`.
- **Compare and the delivered state (#745, as the Compare switch of Melodyne).** One icon in the top bar of the page (`static/hostcompare.js`) switches
  between the hits as detected and the hits with the hand edits. The state is in the plugin (`PageHandle`, `service.rs`): the shell command
  `plugin_host_compare` (`{on}` switches, `{}` asks; the answer has `available`, `on`, `tracks`, `edits`, `reason`). Each round and each job of the page
  keeps a detected copy of every track in memory (the hits of the analysis without the hits the user placed, moved or edited: `is_kept`). Compare on
  swaps the hits of the service for that copy, track by track, and the hits of the user wait in a stash; the page reads the project again, so the lanes,
  the preview (the page sends the time of the hit it shows) and the files of the delivery (`prepare.rs` reads the service) all show the detected hits.
  The archive and the notes read the stash (`compare_stash`), so a save of the DAW never takes the detected hits for the work of the user; the notes
  that the DAW gets stay those of the edited hits. Compare off puts the stash back: nothing is lost. While Compare is on the plugin refuses the commands that
  change hits (`COMPARE_REFUSED` in `editor.rs`: 409, "Compare shows the detected hits: switch it off to edit"; the page shows it as `Edit: ...`) and
  the next round ends Compare first (`RoundGuard` in `analyse`, the page event `plugin-compare`). A switch while a round or a job runs answers
  `reason: busy`; with no detected copy `reason: no-detected` (the dim button then says "Analyze once to compare"). The detected copy is in the archive (#767): the field `compare` of each source
  (`{"v": 1, "events": [...]}`, read leniently: another version or a damaged hit gives no copy) next to the hits of the user; a restore sets it again for every
  track that is not stale, so Compare works after the DAW opens the project again, with no new analysis. An archive of an earlier plugin has no field: it loads
  and Compare is dim until the next round or the next Re-analyze. The archive version stays 1. A hit that a hand edit put within 20 ms of a detected hit
  replaces it in the round, so the detected copy lacks it.
  The delivered state is `delivered` in `plugin_deliver_state` and in the page event `plugin-deliver`: `none` until the first take (drag) or export of the
  dialog, `current` while the hits are those of the last delivery (the fingerprint of the merged MIDI set, `delivery_sig`), `changed` after any change of the
  hits, the tempo or the names, and while the worker has not looked at a change yet. The page shows it as a small icon on the Export arrow (a check, a dot,
  nothing) with the sentence in its tooltip. A delivery counts when the files left the plugin (the link into `Exports/Dragged/` or the copy of the dialog);
  the plugin cannot know that the DAW took them. Compare off gives byte-identical deliveries to those before #745.
- **Stage `editor-page-analyze` (#771).** Run 1 (mode `ready`, `--archive`) analyses and stores the archive (no hand edit, no detected copy field). Run 2 (mode `page-analyze`,
  `--restore-archive --restore-first --read-after-restore`) restores it as LUNA does (sources, restore, the audio read, no request, no round): the tracks have hits and Compare is dim. The driver
  presses the real buttons of the page (Analyze All, then Re-analyze in the confirm modal) and samples the page every 100 ms. Parts: `clicked` (button, modal with Re-analyze), `status`
  (the text "Analysis queued..." is gone when the run ends, the bar is hidden), `compare` (the plugin says available and the switch of the page is enabled), `ended` (the report has `page_job_ended`
  with the tracks whose detected copy followed). Root cause (reproduced): the page set "Analysis queued..." with `setMsg` and `pollJob` never took it off when the run ended (it set a
  text only for a kept edit, a failure or a weak signal), and the plugin told the page about Compare only when the page started: a first detected copy that came from a run of the page
  stayed unknown to the switch (it now gets the event `plugin-compare`). Faults: `DS_ARA_PAGE_FAULT=no-end` (the status of the job never says done), `no-job-end` (no detected copy), `DS_ARA_COMPARE_FAULT=no-event`.
- **Stage `editor-compare-restore` (#767).** Run 1 (mode `compare`, `--archive`) analyses, edits by hand, switches Compare on and off and stores the archive; the
  stage reads that the archive holds the versioned copy. Run 2 (mode `compare-restore`, the host flag `--restore-first`: the sources are added with no request
  and the archive is restored at once, as a DAW opens a saved project, so nothing is analysed in the process) finds Compare available, Compare on shows the
  detected hits of run 1 for every track and Compare off gives the hits of the user back exactly. Run 3 restores the same archive with the field `compare`
  removed from every source (an archive of an earlier plugin): it loads, Compare is not available, the button is disabled and its tooltip is
  "Analyze once to compare". `editor-compare-restore-fault` uses `DS_ARA_COMPARE_FAULT=no-restore` (the restore drops the copy): the available part must fail.
- **Stage `editor-compare` (#745).** Mode `compare` of the editor host on the two rows of `DELIVER_ARGS`: the page edits the first source (one hit deleted, one
  moved, one added) and delivers the MIDI of every row; Compare on: the service answers with the detected hits for every track, an edit, a replace of the hits and a
  new analysis are refused with 409 and the text of Compare, the MIDI files hold the detected hits; Compare off: the hits of the user are back exactly and the MIDI
  files hold them. The delivered state is read at each step (none, current, changed, current, changed after the switch, current). The fault run
  `editor-compare-fault` uses `DS_ARA_COMPARE_FAULT` `no-swap`, `no-stash`, `no-refuse` and `no-delivered`: each must fail its part.
- **Stage `render-rate` (#666).** A source at another rate than the session is converted to the session rate with a
  windowed-sinc filter (`src/resample.rs`, design in `docs/design/daw-plugin/m666-render-rate.md`). The stage plays a
  96 kHz tone file and a 44.1 kHz tone file in a 48 kHz session, dumps the output (`ara-host render --dump
  --no-compare`) and measures it: tone level within 0.1 dB, content above the output Nyquist frequency (30 kHz in
  the 96 kHz file) and everything but the tones at least 60 dB down, first sample and length of each clip exact.
  The fault run `render-rate-fault` uses `DS_ARA_RENDER_FAULT=nearest` (no conversion): both files must fail.

## Targeted gate

A full run takes about two hours. `./check.sh affected [<ref>]` (default `origin/main`) does `deps` and
`build` as `all`, then runs only the stages that the change needs, plus the smoke list. To see the
selection without a run: `uv run python check.py select --base <ref>`. The changed files are those of
the commits since the merge base with `<ref>`, plus the changes in the working tree and the new files.

The data is one file, `gate_areas.json`: the areas of every stage, the map from paths to areas, the smoke
list and the stages that another stage needs. A new stage needs its areas there, and a new source file
or host script needs a map entry (`tests/test_plugin_gate_select.py` fails without them). The selector is
`gate_select.py`.

`affected` is allowed while you work and before a hand-back, when `select` names areas. A change of
documents only runs the smoke list.

The full gate (`./check.sh all`) is required:

- for shared code: `src/lib.rs`, `src/service.rs`, the test host `src/bin/`, `build.rs`, `Cargo.*`,
  `crates/`, `check.py`, `check.sh`, the gate data and `switches.json`;
- for a path the map does not know (the app, `static/` beyond the host scripts and the style sheets,
  and every other file);
- before every release.

In the first two cases `affected` itself runs all stages.

Every run prints `time <stage>: <seconds> s` after each stage and the ten slowest stages at the end.

## The check

`plugins/ara/check.sh check` (-> `check.py all`) runs every gate line of the ticket: the
fixture session (four tracks with bleed, roles from the names), the byte-for-byte compare
against `service_tool analyze` on the CLAP and on the plugin inside the VST3, the regions
fixture (two regions, one trimmed; the track is made from segments), the archive store /
restore with the decode counter at 0 and the committed fixture `fixtures/archive-v1.ara`,
the audio-thread check with its fault run, the file probe, pluginval (strictness 10, on both variants of the VST3) and
clap-validator, the standalone rule, and the crate and workspace trios. The stages `content-region` and `content-region-fault` (#852) read the notes of the playback regions and of the
audio modification through the content readers: the notes of a region are the hits of its clip in song time (a trimmed, a moved and a
stretched clip, within 1 sample), a time range gives the notes that intersect it, and the fault switch `DS_ARA_CONTENT_FAULT=source-time` must be refused.
The stages `content-tempo` and `content-tempo-fault` (#854) read the tempo that the detection finds in the hits (a kick part at 120 BPM, bar 1 at 0.5 s) as ARA tempo content: the tempo entries (two, a constant tempo, quarter 0 is bar 1) and one bar signature, on the source, the modification and the playback regions (song time like the notes; the stretched clip gives the same whole BPM); bar 1 within 1 ms; a source with too few hits is not available for the two types; `DS_ARA_CONTENT_FAULT=tempo-time` must be refused.
The stages `modification-clone` and `modification-clone-fault` (#872) clone an audio modification (`cloneAudioModification`, a duplicated clip) after the hand edit of the plugin and read the notes of both: the same hits, the edit in both, the two regions shifted by the song distance; the state row of the track gives 2 modifications (the page shows one icon, "shared with 2 clips"); `DS_ARA_CONTENT_FAULT=single-modification` must be refused.

The stages `region-split` and `region-split-fault` (#876) cut the one playback region of a track in two (the DAW cuts a clip): the host destroys the region and makes two regions of the same modification that meet at the split point, once between two hits and once exactly on the sample of a hit (host mode `split`). The notes of both parts together must be the same set at the same times as the notes of the whole region: no hit lost, no hit twice at the edge; the hit on the split point belongs to the part that starts at it. `DS_ARA_CONTENT_FAULT=split-edge` (the end of a clip is inclusive) must be refused.
The stages `region-resize` and `region-resize-fault` (#878) trim the one playback region in place (`updatePlaybackRegionProperties`, no destroy, no create; host mode `resize`): the start edge exactly on a hit sample, then the end edge exactly on a hit sample, then both edges between hits, then the full range again. The notes are the hits inside the half-open range `[start, end)` at the song times they had (the hit on the start edge is in, the hit on the end edge is out); the full range gives the first set again. `DS_ARA_CONTENT_FAULT=resize-edge` (the hit on the start edge is left out) must be refused.
The stages `region-alias` and `region-alias-fault` (#880) count the clips that play an overlapping range of one source (an alias or a loop; host mode `alias`): the count of the state row is the largest group of live playback regions that are connected by sharing, and the larger of it and the count of the modifications (#872). Two clips share when their ranges `[start, start + duration)` in modification time overlap by MORE than half of the shorter clip, so the few milliseconds of a crossfade between two edited clips are no sharing. Two clips of the same range give 2, a third over half of them 3, the destroys bring it back to 1 and 0, and the two parts of a split (they meet at an edge) and two clips with a crossfade of 5 ms give 1. The row field `mods` is sent only from 2 on, so a document with no overlap sends the rows as before. `DS_ARA_CONTENT_FAULT=alias-edge` (closed ranges, no half rule) must be refused.
The stages `region-alias-move` and `region-alias-move-fault` (#884) change one of two clips of a source in place (host mode `alias-move`): apart (1), its source range moved onto the other (2), trimmed to an overlap under half of it (1), trimmed back (2), moved away (1). The count is that of the ranges in modification time, so a move in song time alone does not change it. `DS_ARA_CONTENT_FAULT=alias-stale` (no new count after an update) must be refused.
The stages `region-stretch` and `region-stretch-fault` (#878) set a region in place to a playback length of 2 times and 0.5 times its modification length (host mode `stretch`). `content-region` already proves the stretch of x2 made at creation; these stages add the compression, the update of a region that exists, and the half-open edge rule of a stretched clip with both edges on a hit sample: every note at the scaled song time within 1 sample. `DS_ARA_CONTENT_FAULT=stretch-edge` (the end of the clip in song time) must be refused.
The stages `preserving` and `preserving-fault` (#866) read `isAudioModificationPreservingAudioSourceSignal` for every modification: the answer is 1, because the plugin plays its source 1:1 and never changes the sound (hosts such as Pro Tools then show the clip as not altered); `DS_ARA_CONTENT_FAULT=not-preserving` must be refused.

The stages `progress` and `progress-fault` (#867) read the `notifyAudioSourceAnalysisProgress` calls of the host for every source of the four-source fixture: Started (0), Updated values that do not fall, Completed (1.0), sent inside `notifyModelUpdates` only (never from the audio thread); a failed or cancelled analysis ends with Completed too, and a host that never calls `notifyModelUpdates` gets its analysis without progress; `DS_ARA_CONTENT_FAULT=no-completed` must be refused.
The stages `content-notice-analysis`, `content-notice-edit` and `content-notice-restore` (#908, each with a fault run) count the content notices the host gets for the source, the audio modification and the playback region: one of each after a requested analysis (`no-first-notice`), again after a hit edit (`no-edit-objects`), none after a restore (`notify-restore`).
The stages `content-grade` and `content-grade-fault` (#1031) read the grade of the notes of the source, the audio modification and the playback region before a hit edit (detected) and after it (adjusted); the tempo stays detected; `DS_ARA_GRADE_FAULT=always-detected` must be refused.
The stages `archive-progress-store` and `archive-progress-restore` (#911, each with a fault run, `DS_ARA_PROGRESS_FAULT`) count the archive progress calls the host gets, with the current and the older archive calls: from 0 to 1, never back (`docs/design/daw-plugin/m911-archive-progress.md`).
The M1b1 stages
(`doc-*`, each with a fault run) drive the host modes `grow` (sources arrive in batches, one
can be destroyed) and `docs` (two document controllers in one process): one service per
document, all tracks analysed together (a fixture whose split result differs), one round for
requests that arrive close together, the host told about changed notes, two documents apart, the document id in the archive, a destroyed
source leaves the project, the destroy of a controller during an analysis returns in under
1 s, and the home of the service (a run with `HOME` below `out/`
lists the files below it outside the cache folder: 0). The stages of the review round
(`doc-id-hostile`, `doc-same-id`, `doc-restore-busy`, `doc-retry`, `doc-rerequest`,
`doc-errors`, `doc-regions-change`, `doc-close`, `doc-panic`, `switches`, `no-unwrap`) are in
`docs/design/daw-plugin/m1b1-session.md`, each with its fault run. The ticket's "in
the ARA test host" is two hosts: the plugin's own `ara-host` drives the stages above, and
the `ARATestHost` of the ARA SDK examples - built from the S1 pattern with the S1 patch -
runs its own tests (ContentReading, PropertyUpdates, Archiving, PlaybackRendering,
EditorView) on the CLAP, on the wrapped VST3 and (#787, `au-conformance`) on the AUv2, each must exit 0. The plugin has no
editor GUI, but it implements the EditorView role interface and its playback renderer
plays the clips from memory since #640 (before that it passed audio through), so no test is skipped.

### The test window and the keyboard (#670)

The gate must not take the keyboard from a user who works at the machine, and the keys of that user must not reach a
test window. Since #670 the `editor` modes of `ara-host` open the test window quietly: the host has the activation
policy "prohibited" (no Dock icon, no menu bar, the system cannot make it the active app; an accessory app was not
enough, the system gave it the front when no other app was in front), the window is ordered front with `orderFrontRegardless` and
is never made key, and the host never calls `activateIgnoringOtherApps`. The key stages (`editor-keys`,
`editor-keys-twin`) send their events straight to the window with `[NSApp sendEvent:]`, as before; a window's first
responder does not need the window to be key, so the web view is still the first responder and the key rule is still
tested. The gate prints one line that names the mode, for example
`focus mode: quiet - the test host cannot be made the active app ...`. The sample of the focus check reads
`NSRunningApplication.currentApplication.isActive` (what the system sees), because the host's event loop takes no
AppKit event and `NSApplication.isActive` would stay false. `DS_ARA_FRONT_LOG=<file>` (diagnosis only) writes a line
at every change of the app in front.

Every `pump` of the host is a sample point: the host counts the points at which it is the active app and at which it
has a key window, and the summary row `editor_run` carries `focus_samples`, `focus_active` and `focus_key`. Every
editor run of the check fails (`FAIL editor-focus-<label>`) when `focus_active` or `focus_key` is above 0, or when
there was no sample point. The stage `editor-focus` is one key run that must have 0 and 0; its fault run
`editor-focus-fault` runs the host with `--host-activate` (the old way: a regular app that activates and makes its
window key; only the self-test of the check uses it) and must be found.

**Busy-user mode.** `DS_ARA_BUSY_USER=1 ./check.sh stage editor-keys ...` starts a helper before the stages:
`ara-host busy-user`, a process of the gate (not a user app) with one small window of its own at the lower left
corner. The helper is the active app and its window the key window, and it holds them while the stages run, so
the stages prove that they pass while "another app" has the keyboard. The gate fails at the start when the helper does
not become the active app, and ends the helper (by its PID) when the stages end. The mode is off by default: while it
runs, the helper is the active app, so the keys of a real user would go to its window. Use it when nobody types.

A newer macOS can refuse the activation of a process that a background shell started while another app is in front.
Then the helper ends, the gate names the app in front (that real app has the keyboard and plays the busy user), and the
real half of `editor-focus-fault` prints `skip` with the same reason: no test host can take the keyboard on such a host.
When the gate ends the helper (it closes the helper's stdin), the helper gives the front back to the app that had it
before (`--give-back <pid>`).

## Test switches of the check

A real host sets none of these. The list is `switches.json`: the table below is made from
it (`check.py write-readme`), the stage `switches` fails when the source uses a variable that
is not listed, when a listed variable is not used, or when this table was edited by hand, and
`check.sh` fails at the start when a fault or scenario switch is set in the caller's
environment. A normal run of the check clears every variable of the list for the programs it
starts.

The rule is a cargo feature. The fault and scenario switches are read only by a build with
the feature `test-switches`; the gate builds the plugin so. A delivery build has no such
feature and never reads them: a variable in the environment of a host cannot change the plugin.
That includes the two that weaken safety on purpose, `DS_ARA_ID_FAULT=trust` and
`DS_ARA_HOME_FAULT=1`. The code reads them only through one function (`test_switch` in
`src/lib.rs`). `switches.json` stays the one list. `check.sh build` makes the delivery variant. The stage
`delivery-switches` runs the delivery CLAP (inside the delivery VST3) with `DS_ARA_ROUND_FAULT=request-only`
and shows that it still gives the round, while the gate CLAP obeys the variable. The fault run
of that stage refuses the gate CLAP.

The report variables `DS_ARA_OUT` and `DS_ARA_CACHE` are not switches. They work in both
variants, because the hand checks in a DAW need them.

<!-- switches:begin (made from switches.json by `check.py write-readme`) -->

| Variable | Kind | Values | What it does |
| --- | --- | --- | --- |
| `DS_ARA_CACHE` | config | a folder | the cache folder the plugin writes below (default ~/Library/Caches/DrumSpike/ARA) |
| `DS_ARA_OUT` | config | a file | where the plugin writes its report, one JSON object per line |
| `DS_ARA_DEPS` | check | a folder | check.sh only: the folder of the third-party parts (default .deps) |
| `DS_ARA_FRONT_LOG` | check | a file path | check only (#670, diagnosis): the gate writes a line into this file at every change of the app in front; off by default |
| `DS_ARA_NO_DISPLAY_HOLD` | check | 1 | check only (#842): check.sh runs without its display hold (otherwise check, stage and all run under caffeinate -dis, because an editor page cannot show on a display that is off); off by default |
| `DS_ARA_DISPLAY_HELD` | check | 1 | check only (#842): set by check.sh when it started itself again under caffeinate -dis; the stage display checks it |
| `DS_ARA_DISPLAY_TEST` | check | asleep | check only (#842): the display probe of the check says the display is off, so a FAIL line shows the display note; off by default |
| `DS_ARA_BUSY_USER` | check | 1 | check only (#670, busy-user mode): the gate starts a helper process (ara-host busy-user) whose own small window is the active app and the key window while the editor stages run; the test host must still never be the active app and its key checks must still pass; off by default, because the helper takes the keyboard of a user who types at the machine |
| `DS_ARA_TESTHOST` | check | a file | check.sh only: the ARATestHost binary of the conformance stage |
| `DS_ARA_AU_BUNDLE` | check | a path of an AUv2 bundle | (#787) the test host only (the patch patches/ara-examples-2.3.0-au-local.patch): it registers the first AudioComponents entry of this bundle for its own process and uses it instead of the system registry; the plugin does not read it; unset in a normal run |
| `DS_ARA_FAULT` | fault | in-process | the analysis runs inside process on purpose, so the overrun check can fail |
| `DS_ARA_NOTE_PORTS_FAULT` | fault | input | the plugin offers a clap.note-ports extension with one input port (the stage au-midi must refuse it) |
| `DS_ARA_PORTS_FAULT` | fault | swap, drop | (#994) the pass-through gives the second channel to the first output and the first to the second (swap), or writes silence to the second output (drop), so the stages ports-stereo and ports-mono can fail |
| `DS_ARA_TABLES_FAULT` | fault | 1 | the plugin serves a document controller table with one emptied slot |
| `DS_ARA_RESTORE_FAULT` | fault | decode, newid, empty, late-events, result, no-repair, unknown-same, fail-clears-mark, keep-removed, no-late-try, no-candidates, candidates-replace, old-archive-zero, keep-temp, ignore-filter, ignore-round, doc-data-replaces, same-name, force-close, live-tracks-keep, no-restore-role, drop-running-read | drop-running-read (#805): the restore removes the folder of the temporary id under a read that still runs in it (the read fails to commit), the way before; no-restore-role (#797): a restored track does not take the role of its label (the role of the archive stays, no round finds its hits again); the restore decodes one source, ignores the stored id, drops the stored events, sets the events of the document on the worker thread, or counts a source that the archive holds with no result as done (the way before #572: it is never analysed), or (F6, #582) does not point the record of a restored track at the new cache file when its audio is read (the track stays offline (changed)), or (F6, M1) counts a content that nobody compared (no hash and no sample count in the archive) as the same audio, or (F6b, #586) a failed read of a restored track gives up its repair (the next good read repairs nothing: the track stays offline), or the track of a restored source that is destroyed before its audio was read stays in the project (the track that comes back gets a second record), or (F6c, #605) makes no late try of the repair at the end of a round or of the wait for a job of the page, or (#630) does not make the detection candidates again after the repair (the Sensitivity slider of a restored document changes no hit), or (#806) candidates-replace: the candidates are made with a full analysis whose picks are the events of the project until the end, and the hits are put back at the end (the way before: a store of the host in that window keeps the picks), or (#662) the older archive calls of Reaper 7 (storeDocumentToArchive, beginRestoringDocumentFromArchive, endRestoringDocumentFromArchive) answer 0, the way before), or (#664) the folder of the temporary document id (audio copies made before the restore) stays on disk after the restore, the way before, or (#686) the restore ignores the filter of the host and the live sources of the project: the archive replaces the project, the way before, or (#693) ignore-round: the restore does not know of a running round (the project is replaced after the round, the round publishes over the restore), doc-data-replaces: the archive replaces the export settings, markers, row heights and tempo map of a project with live tracks, same-name: a restored track takes the place of a live track of another source that has its name, force-close: the restore closes the project by force and ignores a failed save and a running job of the page); live-tracks-keep (#697): a project with live tracks keeps its document data also when the page changed none (the rule of the first #693: a session load loses them) |
| `DS_ARA_PAGE_FAULT` | fault | no-end, no-job-end | (#771) no-end: the status of the analysis never says done to the page, so the page never ends its run; no-job-end: the end of a job of the page leaves the detected copy of Compare as it was |
| `DS_ARA_SERVICE_FAULT` | fault | per-job | a new service for every job (the M1a way) |
| `DS_ARA_TRACKS_FAULT` | fault | forget | a later request forgets the earlier tracks |
| `DS_ARA_FOLDER_FAULT` | fault | shared | every document uses one folder |
| `DS_ARA_DESTROY_FAULT` | fault | keep | a destroyed source stays in the list and the project |
| `DS_ARA_HOME_FAULT` | fault | 1 | the service home is below the user's home, outside the cache folder |
| `DS_ARA_ROUND_FAULT` | fault | new-only, always, no-deadline, no-late-round, no-page-wait, request-only, ready-only, read-again, ignore-update, no-retry, retry-forever, force-failed, no-spawn-failed, clear-stale, no-read-retry, keep-wavs, clear-failed, cancel-fails, events-late, publish-delay, no-read-kick | a round analyses only the new tracks, a request for a complete source starts a full round, a request waits for ever for audio that does not come, or audio that comes after the deadline starts no round; request-only: a round starts only on a request of the host (the plugin before M1b4: LUNA never asks, so it got no round); ready-only: a source is queued only when its audio is here, so sources whose audio comes one after the other get a round each; read-again: the read of a source that has its result (one restored from an archive) starts a round; ignore-update: updateAudioSourceContent does nothing, and so does a change of the rate, length or channels in updateAudioSourceProperties (#868) (new samples of a source are never read or analysed); no-retry: a failed round is not tried again by the plugin; retry-forever: it never gives up; force-failed: a source whose read was cancelled forces a round of the complete tracks; no-spawn-failed: a reader thread that cannot start leaves its source waiting for the audio deadline; clear-stale: a round on the old audio marks the new audio of a content update as analysed; no-read-retry: a failed read of new audio is not tried again; keep-wavs: the WAV files of a destroyed source stay; clear-failed: a round on the old audio clears the failed mark of a source whose new read failed for good (it stays incomplete for ever); cancel-fails: a read that a content update cancelled counts as a failed read; no-page-wait: a round or a removal does not wait for a job of the page: the round fails with its 409 and a failed removal wipes the events of the document; events-late (F5): a round sets the events of the document after the notes of its sources, with no lock held between (the way before #572: a store in that window wrote all notes and no event); publish-delay: the publication of a round waits 200 ms after each source (100 ms with events-late) to widen that window; no-read-kick (#805): a due retry of a failed read runs only inside notifyModelUpdates (the old way: Logic Pro makes no such call, so the read is never tried again) |
| `DS_ARA_SETTLE_FAULT` | fault | none | no settle time: every request is a round |
| `DS_ARA_PACE_FAULT` | fault | long | (#959) the quiet time of the worker is always 250 ms, also for a host that requests one source after the other (the stage doc-serial must refuse it) |
| `DS_ARA_CLOSE_FAULT` | fault | wait, nocancel | the destroy of a controller waits for the round, or does not cancel it |
| `DS_ARA_ID_FAULT` | fault | trust | the plugin trusts the document id and the track names of an archive, and the names of the host sources |
| `DS_ARA_LOCK_FAULT` | fault | off | (#935) no OS lock on the document folder: two DAW processes may work in one folder |
| `DS_ARA_REGISTRY_FAULT` | fault | off | no registry of the document ids in use: two live documents may share one |
| `DS_ARA_ERRORS_FAULT` | fault | swallow | the error of a single track is not read |
| `DS_ARA_RETRY_FAULT` | fault | duplicate | a retried source makes a second track |
| `DS_ARA_DELETES_FAULT` | fault | no-job-list, no-hash | no-job-list (#692): the detected list ignores a job of the page, so a delete of a hit that only the page's analysis has is no delete for the next round; no-hash: a new generation of the audio and a Retry end the deletes of a source also when the samples are the same |
| `DS_ARA_CUT_FAULT` | fault | segments | the analysis uses only the clip ranges of the audio (the cut segments of #837), so a trim changes the hits inside the other clips |
| `DS_ARA_TRIM_FAULT` | fault | analyse | a change of the clips alone (a trim, a split, a tempo change of the host) analyses every track again, as before #840 |
| `DS_ARA_PROGRESS_FAULT` | fault | no-store, no-restore | (#911) no-store: a store of the archive sends the host no progress; no-restore: a restore sends none (the stages archive-progress-* must refuse them) |
| `DS_ARA_GRADE_FAULT` | fault | always-detected | (#1031) the notes keep the grade detected after an edit of the user (the stage content-grade must refuse it) |
| `DS_ARA_CONTENT_FAULT` | fault | source-time, tempo-time, not-preserving, no-completed, single-modification, alias-edge, alias-stale, split-edge, resize-edge, stretch-edge, no-first-notice, no-edit-objects, notify-restore | (#908) no-first-notice: the first result of a source is not told; no-edit-objects: a hit edit tells the source alone; notify-restore: a restore tells every restored source as changed (the stages content-notice-* must refuse them); (#884) alias-stale: an update of a playback region does not count the overlapping clips again, so a clip moved onto another one stays unshared (the stage region-alias-move must refuse it); (#880) alias-edge: the ranges of two clips are closed and need no overlap of half a clip, so the two parts of a split clip show as shared (the stage region-alias must refuse it); (#878) stretch-edge: the end of a clip is taken in song time, so a stretched clip ends at the wrong hit (the stage region-stretch must refuse it); (#878) resize-edge: the hit exactly on the start of a trimmed clip is left out (the stage region-resize must refuse it); (#876) split-edge: the end of a clip is inclusive, so a hit exactly on a split point is in both parts of a split region (the stage region-split must refuse it); (#872) single-modification: only the first audio modification of a source is counted, so a cloned clip leaves the count of the track at 1 (the stage modification-clone must refuse it); (#867) no-completed: the analysis progress of a source never ends with Completed; (#852) source-time: the notes of a playback region are in source time (not mapped to the song time of the clip); (#854) tempo-time: the tempo entries of a playback region are in source time; (#866) not-preserving: a modification says it changes the sound of its source |
| `DS_ARA_TOUCH_FAULT` | fault | ignore, playback-time | a change of the regions or the properties of a source is not seen, or a move in playback time alone starts a round |
| `DS_ARA_GUARD_FAULT` | fault | off | the reader thread and the worker thread run without the panic guard |
| `DS_ARA_UNLOAD_FAULT` | fault | skip | the unload of the library does not stop the worker |
| `DS_ARA_HOST_FILES` | scenario | paths, separated by a colon | (#1042) the files that the host process has open, in place of the real ones: the plugin finds the session folder of the DAW from them |
| `DS_ARA_OUT_OF_PROCESS` | scenario | 1 | (#805) the editor of an instance with no ARA document says that it runs in Apple's Audio Unit host process (as in Logic Pro on Apple silicon), so the page shows the Rosetta line |
| `DS_ARA_PANIC_TEST` | scenario | reader, worker | the reader thread or the worker thread panics once |
| `DS_ARA_SCENARIO` | scenario | corrupt-wav:<n>, fail-first-round, slow-setup, slow-candidates:<ms>, audio-deadline-ms:<n>, fail-rounds:<n>, no-reader-thread, export-last:<json>, doc-data:<json>, apply-after-record, hand-edit, hand-edit-late, settings-edit, mark-edit | the WAV of source n is damaged after the read, the first round fails once, every round waits 1.5 s before its analysis starts, or a request waits n ms for audio (default 30000); slow-candidates:<ms> (#806): after the job of the candidate rebuild of a restore the plugin writes the row candidates_window and waits <ms> ms before it goes on, so the host can store the archive in that window; fail-rounds:<n>: the first n rounds fail; no-reader-thread: the reader thread of a source cannot start; export-last:<json> (#577): before the publication of a round the plugin sets the export settings of the project through export_last_set, as the page does; doc-data:<json> (#568): the same for the document data (the object holds export, markers, row_heights and tempo_map; each is set through the call of the page that the store stage proves); apply-after-record (#568 B1): the apply of the document data waits until a record ran against the document (bounded 20 s), so the record of the stage doc-archive-document-pending happens in the window of the restore; hand-edit (#686): after the first round of the process the plugin edits the first track as the page does (the first hit deleted, the second moved by 37 ms, a hit added) and saves the project, so the stage doc-restore-live has the edits of a user; hand-edit-late (#908): the same edits 800 ms after the round, so the notices of the edit are apart from those of the round; settings-edit (#693): after the first round of the process the plugin changes the mix of the first track and the markers of the document as the page does (no hit changes), 800 ms after the round, so the stage doc-edit-notice can look for the change notices of the host; mark-edit (#711): after the first round of the process the plugin confirms the first hit of the first track as the page does (the op review: the mark reviewed, no note changes), 800 ms after the round, so the stage doc-mark-notice can look for the change notice of the host |
| `DS_ARA_RETRY_MS` | scenario | milliseconds | the first wait of the automatic retry of a failed round (default 2000, then twice as long each time; kept between 10 and 60000) |
| `DS_ARA_STATE_FAULT` | fault | strict, no-rows | strict: the load of the plugin state refuses an empty stream, a newer version and anything else than its own blob (the host's instance creation then fails, as in LUNA); no-rows: a call of the host to the state is not written to the report |
| `DS_ARA_EDITOR_MODE` | scenario | ready, keys, focus, resize, measure, edit, edit-close, doc-data-close, shell, analyse, net, bigpost, transport, playback, cycle, hit, menu, geometry, names, hostkeys, delivery, selection, exportdialog, leftovers, audition | the editor page runs a test driver of that name and reports to the plugin (the test host sets it itself); edit-close (#568): the page sets a detection setting, starts a job and reports; the host closes the editor then and waits for the record of the plugin; doc-data-close (#568 N6): the page sets the markers, the row heights and the export settings itself and reports; the host closes the editor then and stores; transport: the page samples its drawn position while the host plays a transport script; playback: the page does play, stop and locate like a user and the host records what it is asked; hit: the host sends the double click of a pointer into the lane of two tracks and the page reports the pixels of both lanes before and after; menu: the page uses its menu button of the host mode with the pointer and the keyboard, in a normal and a low window; geometry: the page reports the rows that its lines span after a change of the zoom, the track height and the window size; names: the page reports the display names of the tracks, the host renames a DAW track and moves a region, the page reports againthe editor page runs a test driver of that name and reports to the plugin (the test host sets it itself); hostkeys: the host posts real key events to its window and records every one that reaches it, the page records what it saw of each; delivery: the page exports in song time, uses the folder rule and starts a file drag, and reports what each call answered; selection (M1b13): the host sends a list of selections and hide lists through the ARA editor view and the page reports what it shows after each (the selected track, the marks, the range band, the view, the hidden rows), with a pointer, a key and the menu switch of the page; exportdialog (M1c2): the page opens the Export dialog from the menu (File > Export...), drags a tile, exports, closes and opens it again, chooses the folder of DS_ARA_PICK_DIR (the argument) and exports again, and reports what the dialog showed; leftovers (M1d1): the page reports every text that names a track, the dirty dot and the export dialog; the host then replaces the audio of one source and the page reports its status line after the reload; firstopen (M1d4): the page samples the state of the DAW tracks (the document line, each row and the header strip) at short intervals while the host reads and the plugin analyses, presses Retry on a failed row when the argument says so, and reports the timeline; audition (#740): the page auditions the selected hit and the hit that Tab steps to while the host stands still, waits until the plugin says each preview has ended, then waits for the host to play and tries again; the host keeps the output of the plugin and judges it |
| `DS_ARA_FIRSTOPEN_MS` | scenario | wait=<ms>,read=<ms>,round=<ms> | M1d4: the time limits of the states of the first open: a source that no read began for `wait` ms is offline (default 30000), a read with no progress for `read` ms is failed (default 120000), an analysis longer than `round` ms (and 3 times the audio) is failed (default 600000); each value is kept between 50 and 3600000; a limit changes only the shown state, it never cancels work |
| `DS_ARA_FIRSTOPEN_FAULT` | fault | old-empty, no-reading, left-key, no-reason, no-limit, retry-all-tracks, handle-early, panic, retry-dead-end | M1d4: old-empty: a source with no track gives no state (the page shows its old empty text); no-reading: a read shows as waiting; left-key: a row names the machine name of its source; no-reason: a failed row says no reason; no-limit: no time limit fires; retry-all-tracks: Retry runs for every track and ignores a job that is alive; handle-early: a drag handle is ready before its row is done; panic: the state path panics (the page gets the last good list or one error line); retry-dead-end: a press of Retry never ends (a row that gets no audio refuses every later press) |
| `DS_ARA_EDITOR_ARG` | scenario | a text | the argument of the test driver of the editor page (a WAV path of the shell mode) |
| `DS_ARA_EDITOR_FAULT` | fault | no-ready, no-bundle, no-shell, no-sync, no-record, no-notes, no-settings-notice, no-mark-notice, no-reload, no-events, drop-edits, drop-track-data, missing-function, allow-track-set, no-focus, no-resize, inline, leak, slow-frames, page-transport, no-color, stale-geometry, no-menu, keys-pass, no-shield, no-monitor, no-click-out, old-freshness, no-forward-modifier, rect-inside, no-repeat-guard, no-field-undo, swallow-actions, fixed-class-name, no-system-keys, no-key-text, any-dest, prefix-dest, any-path, no-button-check, sel-no-guard, sel-own-range, sel-no-scroll, sel-no-switch, sel-no-note, sel-user-loses, old-dest, no-remember, test-row-real, left-key, left-dot, left-dest, first-announce, no-stale-list, no-page-keys, no-key-publish, no-unbound-state, immediate-build | the editor: the page's ready call is not counted, the plugin finds no page in its bundle, the shell commands are left to the service, a command of the page does not reach the archive or the request thread does not record it before the page's answer (no-record), the notes do not follow an edit, the page is not told that a round ended or gets no event of the service, a round of the plugin drops the hand edits of the page, the shell script of the page finds a function missing (it reports it), a region change drops the hand data of the track (hits, role, mix), the page may change the track set, the web view is not the first responder or does not follow a resize, a command runs on the main thread, every editor leaks 4 MB, the page draws slow frames, (page-transport) the page runs a command of the app's own transport, (no-color) the tracks have no colour and the page has no repair, (stale-geometry) the page keeps the key of the sizes that it had before #559, so the lines of a row with its own height are not drawn again, or (no-menu) the page has no menu button; keys (M1b12): (keys-pass) the key rule is off: nothing takes a key, every key goes on to the host, (no-shield) the key shield passes an unused key on to the host, (no-monitor) the monitor of key equivalents is off: a key with Command, Control or Option goes to the host's menu first, (no-click-out) a click outside the plugin does not take the first responder from the web view, (old-freshness) the answers of WebKit to a key count only for 0.25 s from the creation of the event (round 2), (no-forward-modifier) the plugin takes a key up and a change of the modifier keys without giving them to the host, (rect-inside) a click counts as inside the plugin by the rectangle of the shield, not by the view it lands on, (no-repeat-guard) a held space bar repeats its key down to the page, (no-field-undo) Cmd+Z in a text field does not undo, (swallow-actions) the shield answers every menu action of the host, (fixed-class-name) the key shield class has one fixed name (a second copy of the plugin cannot make it), (no-system-keys) the shield takes the system keys too, or (no-key-text) the page does not show the text of an absent command's key; (M1c1) any-dest: a dest outside the document folder is written without the folder chosen in the sheet, prefix-dest: a subfolder of a chosen folder passes as a dest, any-path: a file drag takes a path outside Exports/, no-button-check: the drag starts with no mouse button down; (M1b13) sel-no-guard: the page overwrites its selection while a pointer or key action runs, sel-own-range: the range of the host is the page's own hit selection, sel-no-scroll: nothing scrolls the view to the range or the selected track into view, sel-no-switch: the switch of the menu does not stop the follow, sel-no-note: the hidden rows have no text, sel-user-loses: the page cannot tell that the user changed the selection during an action; (M1c2) old-dest: the default export folder of the document is refused as a dest like any other folder (the rule before #579), no-remember: the folder chosen in the sheet is not kept for the document, test-row-real (round 3): the row drag_started says session real in a gate run (only the row; no system session starts); (M1d1) left-key: the label helper of the page returns the key of a track, so a text shows the machine name and not the name of the DAW track; left-dot: the unsaved dot shows in a DAW; left-dest: the destination row of the export dialog is not collapsed; (M1d4) first-announce: the page writes the document line again at every poll, so a screen reader would say it at every tick; (#693) no-settings-notice: an edit that changes no hit tells the host nothing; no-mark-notice (#711): a changed hit list without a note change tells the host nothing; (#692) no-stale-list: an edit by index on a list the plugin changed after the page read it runs; (#726) no-page-keys: the plugin takes every key of the page again, as in M1b12; no-key-publish: the page does not post its keys, so the plugin takes every key; (#747) no-unbound-state: the editor of an instance with no ARA document sends the page no mode, so the page shows no line that the plugin runs without ARA; (#805) immediate-build: the web view is built at once, also in a parent view that is in no window (wry panics, the editor never exists) |
| `DS_ARA_COMPARE_FAULT` | fault | no-swap, no-stash, no-refuse, no-delivered, no-restore, no-event | #771 no-event: the first detected copy of a document is not told to the page (its Compare switch stays dim); #745, the Compare view of the page: no-swap: Compare says on and the service keeps the hits of the user; no-stash: Compare off does not put the hits of the user back (an edit is lost); no-refuse: an edit, a replace of the hits or a new analysis runs while Compare shows the detected hits; no-delivered: the delivered state stays current whatever changed since the delivery; (#767) no-restore: a restore drops the detected copy that the archive holds, so Compare is dim after a reopen (the way of #745) |
| `DS_ARA_TRANSPORT_FAULT` | fault | off, flood, invent, alloc, keep-playing | the host transport of the page (M1b5): off: the audio thread stores no transport, so the page never follows; flood: a message to the page every 8 ms instead of every 40 ms; invent: with no transport seen, the page is told the host plays from 0; alloc: the audio thread allocates in its call (the unit test that names the hand-over fails); keep-playing: a cleared slot or a host with no position does not stop the page (the way before review round 3) |
| `DS_ARA_CYCLE_FAULT` | fault | flat-tempo, inexact, ignore-active, no-size-check, no-offset | the loop of the DAW in the page (#817): flat-tempo: the beats of the host loop become seconds at a flat 120 BPM, whatever the tempo map says; inexact: the request of the page sends the end of the range where the host expects the duration; ignore-active: the band shows although the loop of the host is off; no-offset: the quarter at song 0 of the host timeline is taken as 0 (a host whose timeline starts at another quarter gets a band that is off); no-size-check: the two loop calls are read although the struct of the host ends before them (the page is told the host offers them) |
| `DS_ARA_PLAYBACK_FAULT` | fault | direct, skip, anonymous, error-row, no-fallback, no-supersede, no-drag-guard, keep-error | the page moves the host (M1b7): direct: the request thread calls the ARA playback controller itself, not the main thread; skip: the plugin makes no call to the host and says it did; anonymous: the text of a missing control does not name the host; error-row: a refused request of the page is an error (an error row is written); no-fallback: the shell never shows the host position again after a request the host did not follow, and Play ends at once; no-supersede: every locate of the queue of host requests runs, none is dropped for a newer one; no-drag-guard: the shell shows the host position again under the pointer of a drag; keep-error: the text of a failed play stays when the host starts later |
| `DS_ARA_NAMES_FAULT` | fault | ignore, region-first, no-number, no-rename, no-reload, round, key, role-source, role-hand, role-frozen, restore-guess, no-clip, clip-over-track, clip-any, no-order | the names of the tracks (M1b10): no-order (#795): the page does not list the tracks in the order of the DAW tracks (it keeps the order of the document); no-clip (#772): the names of the clips are never used for the label and the role; clip-over-track: a clip name wins over a DAW track name that gives a role; clip-any: the first clip that gives a role decides, also when another clip gives another role; role-source: the role guess reads the name of the audio source only, not the name of the DAW track; role-hand: a new DAW name overwrites a role the user set; role-frozen: the role is guessed once and never again; restore-guess: a restore of the archive guesses the role again and drops the settings of the user; ignore: the names of the host are ignored and the page shows the track key; region-first: the name of a playback region wins over the name of its region sequence; no-number: two tracks with one DAW name show one name; no-rename: updateRegionSequenceProperties is ignored; no-reload: a rename or a move does not tell the page; round: a rename or a move starts an analysis round; key: the key of a track follows the name of the DAW track (the identity of a track must not) |
| `DS_ARA_COLOUR_FAULT` | fault | no-update, no-clip-name, no-clip-rename | the colour of a DAW track and the names of its clips on the page (#725): no-update: a new colour of the region sequence (updateRegionSequenceProperties) is not taken; no-clip-name: the rows carry no region name; no-clip-rename: a new name of a playback region (updatePlaybackRegionProperties) is not taken |
| `DS_ARA_EDITOR_SCENARIO` | scenario | panic:<command>, sync-delay, rm-exports | rm-exports (M1c2): the first export command of the page finds no Exports/ in the project of the document (the empty folder is removed once); the named command of the page panics inside the plugin where the service would run it, or the worker hears 12 s late about a change of the page (the request thread's own record is not delayed) |
| `DS_ARA_KEYS_RULE` | scenario | m1b12 | m1b12 (#726): the key monitor takes every key of the page that is not a system key, as before #726 (the stages of the M1b12 rule post keys that no page command has and expect none at the host); unset: a key that no command of the page has goes to the host |
| `DS_ARA_DELIVERY_FAULT` | fault | source-time, stale-regions, keep-reader, invent-map, stored-map, ignore-host-tempo | the export of M1c1: source-time: the files keep the time of the source (no region mapping), stale-regions: the song position of a region is the one of the last analysis round, not the live one (a clip moved in the host exports at its old place), invent-map: the plugin makes up a tempo map the host did not give; stored-map: no tempo from the host gives no answer, so the app uses the tempo map that the plugin project stores (the way before #568 D1); ignore-host-tempo (#622): the plugin gives no tempo at all, even when the host has one, so every MIDI export uses the tempo map that the project stores (the way before the one-file and the one-track export asked the host); keep-reader: the plugin does not give the content reader of the host's musical context back |
| `DS_ARA_SELECTION_FAULT` | fault | no-track, no-others, no-hidden, unknown-clears, keep-range, no-pull, no-throttle, no-row, round | the selection of the DAW (M1b13): no-track: the page is never given the track; no-others: only the first track is given, the others are not marked; no-hidden: the hidden tracks are ignored; unknown-clears: a selection of a DAW track with no source of the plugin clears the range of the page; keep-range: an empty selection is not passed on, so the range stays; no-pull: a page that opens after the host selected something is told nothing of it (it sees only the events that come later); no-throttle: every change is sent to the page at once and written as a report row (no gate of 50 ms and one row a second); no-row: the report row of a selection has the counts only; round: a selection of the host starts an analysis round |
| `DS_ARA_LEFTOVER_FAULT` | fault | no-audio-reason | (M1d1) no-audio-reason: a round that read new audio of the host names no track in its page event and its job row, so the page cannot say that the DAW changed the audio |
| `DS_ARA_PICK_DIR` | scenario | a folder, cancel | the folder sheet of the plugin answers with this folder (or cancel) without showing: the test host has no hand to click it |
| `DS_ARA_DRAG_PRESSED` | scenario | 1 | the file drag acts as if the left mouse button is down: the test host has no real mouse. A gate run never starts a system drag session: the plugin writes the items to a private pasteboard (DS_ARA_DRAG_TEST=1 or the test host's editor mode) |
| `DS_ARA_DRAG_TEST` | scenario | 1 | the file drag makes its items on a private pasteboard and starts no system drag session (an editor run of the test host implies it) |
| `DS_ARA_TEMPO_FAULT` | fault | no-event | (#1012) a new tempo map of the host sends no event plugin-tempo: the bar ruler of the page keeps the old bars (the stage editor-tempo-switch must refuse it) |
| `DS_ARA_SONG_FAULT` | fault | round-regions, source-x, no-cut-start, home-only, store-song, selected-track, leak | the page in song time (M1b8): round-regions: the rows of the page are made from the regions of the last analysis round, not from the live ones (a clip moved in the host is not seen); the other values are made by the test driver in the page: source-x: the page draws the hits in source time, not in song time; no-cut-start: the mapping ignores where a clip starts in its source; home-only: the page draws only the first source of a DAW track and a setting reaches only that source; store-song: a hit the page adds is stored with its song time, not its source time; selected-track: the page maps the position of the host through the first clip of the selected row (the way of #554); leak: the song-time mode is on without the host-mode switch of the page (the standalone page must not change) |
| `DS_ARA_PREPARE_FAULT` | fault | per-source, stale-ok, all-rows, two-tracks, forever, no-watchdog, no-refresh, raw-name, no-debounce, user-file, link-exports, no-file-numbering, late-row, fp-no-name, no-held-check, no-hard-link, fp-no-note, trust-name, any-row, slow-copy, slow-copy-long, no-late-check, no-export-wait, no-copied-signal, no-thread-guard, no-release, no-reopen, no-grace, no-hold, slow-take | the prepared files of M1c3 (several, separated by commas): per-source: one file per source, as the dialog makes them; stale-ok: a take ignores the state of the hits (an old set is taken); all-rows: every row is made again after an edit in one row; two-tracks: the merged MIDI file has one track per drum; forever: a job never ends; no-watchdog: the handle stays preparing for ever; no-refresh: the follower refresh of the preparation is skipped; raw-name: the DAW track name goes into the file name as it is; no-debounce: no quiet time; user-file (a scenario): a file of the user with known bytes lies in Exports/ under a row's MIDI name before the first set is made; link-exports: the old behaviour, the worker links its file into Exports/ and replaces a file of the user; no-file-numbering: two sets with one file name are not numbered; late-row (a scenario): the row 'Snare_audio' shows only after the first take; fp-no-name: the final file name is not part of fp; no-held-check: a job may overwrite the prepared file of another set; no-hard-link: a take cannot link, it copies; fp-no-note (#577): the note of a row is not an input of its MIDI fingerprint, so a changed note leaves the old MIDI set ready; trust-name (#589): the export of the dialog uses a file name that the page sends in an item; any-row (#589): the export of the dialog accepts a row id that is no live row; slow-copy (#589): the export of the dialog waits 2.5 s between its copy and the check of the hits (the stage changes a hit in that time); no-late-check (#589): the export does not check the hits again after the copy; slow-copy-long (#597): as slow-copy but 8 s, so that the stage can unload the library during the wait (a plugin unload ends the wait at once); no-export-wait (#597): the export never sees the stop of an unload and the unload does not wait for it (the state before #597); no-copied-signal (#597): the progress answer never says that the copy is done (the stage then finds no signal); no-thread-guard (#597): the request thread of an export is not counted by the unload (only the export itself is); no-release (#599): the close of the last editor does not remove the prepared audio sets; no-reopen (#599): the open of an editor does not make the audio sets again; no-grace (#599): the audio sets are removed at once when the last editor closes (no grace period); no-hold (#599): a take and an export do not hold the sets against a removal; slow-take (#599): a take waits 700 ms between picking the files and linking them |
| `DS_ARA_PREPARE_GRACE_MS` | scenario | a number of milliseconds | the grace period of the prepared audio sets (default 60000): how long no editor of the document must be open before the sets are removed (#599) |
| `DS_ARA_PREPARE_WAIT_MS` | scenario | a number of milliseconds | the watchdog of the prepared files (default 30000): how long a handle may stay preparing before it says error |
| `DS_ARA_PREPARE_QUIET_MS` | scenario | a number of milliseconds | the quiet time before the MIDI files are made again after a change (default 800; the wav kinds wait three times as long) |
| `DS_ARA_PREPARE_TRACE` | scenario | any value | the preparation writes a report row prepare_wake (file and line of the caller, time) for each wake of its worker |
| `DS_ARA_DEFAULTS_FAULT` | fault | lose-kept, trust, real-path, in-place, all-roles, always, session-loses, export-drop, preset-overwrite, backup-ignore, keep-gone, kept-by-round, kept-stale | (#577) lose-kept: the settings that the archive holds for a source with no result are dropped in its first round (the way of main before #577); trust: the defaults file is not range-checked; real-path: a gate build without DS_ARA_USER_DIR resolves the real folder; in-place: the defaults file is written in place, not atomically; all-roles: Save as default writes every role; always: a restore applies the defaults too; session-loses: the defaults overwrite the settings of a restored track; export-drop: the export settings of the archive are neither kept nor restored; preset-overwrite: a preset whose file name exists is replaced without a question; backup-ignore: a failed copy of a damaged defaults file does not stop the save; keep-gone: the kept values of a source that is gone stay in the service; kept-by-round: the kept values of a source are kept only while it takes part in a round; kept-stale: the archive entry of a source wins over the newer document settings and is never removed |
| `DS_ARA_DOC_FAULT` | fault | drop, read-fail, restore-drop, no-late-sync, pending-off | (#568) the document data of the archive: drop: the record empties the copies of the document data, so the plugin keeps no markers, row heights or tempo map when it stores (the store stage fails because the archive holds none of them); read-fail: every read of the document data fails (None), so a record fills and overwrites nothing (the store stage fails because the archive holds none of them); restore-drop: the restore takes no document data from the archive (the way of an earlier plugin: the project has none); no-late-sync: the close of the last editor starts no watcher, so the result of a page job that ends after the editor was closed is recorded only at the next change (the way before #568); pending-off (B1): the record and the round publication ignore the restore-pending state, so the record of the window reads the not-yet-applied service and overwrites the copies with it (the pending stage fails because the markers of the archive are gone) |
| `DS_ARA_ARCHIVE_FAULT` | fault | light | (#610) light: the archive keeps the answer of tracks_get as it is, so the Learn copies come without their vectors and a new service cannot read them |
| `DS_ARA_RENDER_FAULT` | fault | silent, shift, nearest, no-wait | (#640) the playback renderer writes silence (silent), or plays every clip one sample late (shift), so the stage render can fail; (#666) nearest picks the nearest sample of a source at another rate, with no conversion, so the stage render-rate can fail; (#1018) no-wait: activate does not wait for the reads of the clips' audio, so the stage render-early can fail |
| `DS_ARA_AUDITION_FAULT` | fault | no-voice, mix-while-playing | (#740) no-voice: a request to hear a hit is answered but no preview voice starts; mix-while-playing: the plugin takes a request while the host plays and mixes the preview into the clips, so the stage editor-audition can fail |
| `DS_ARA_USER_DIR` | scenario | a folder | (#577) the folder of the user defaults and presets; a gate build has no folder without it (the real folder is never reached by a stage); a delivery build reads no variable |

Kinds: **config**: The plugin reads it in every build, the delivery build too (the check sets it for every run; the hand checks in a DAW need it). **check**: Read by the check only. **fault**: Fault switch: breaks one line of the gate on purpose, so the check of that line can fail. Read only by a build with the cargo feature `test-switches` (the gate build); a delivery build ignores it. **scenario**: Scenario switch: sets up a case for a stage (not a fault). Read only by a build with the cargo feature `test-switches`; a delivery build ignores it.

<!-- switches:end -->

## Licences

The third-party parts of the plugin and of the check, one row each (the versions are the
ones `.deps` fetches):

| Part | Version | Licence | Where it is used |
| --- | --- | --- | --- |
| ARA SDK (ARA_API, ARA_Library, ARA_Examples, Celemony) | 2.3.0 | Apache-2.0 (its bundled examples: cpp-base64 zlib, pugixml MIT, ICST AudioFile BSD-2-Clause) | `ARA_API` headers feed the bindgen bindings; the examples build the independent `ARATestHost` of the conformance run. Nothing of it is linked into the plugin. |
| CLAP | 1.1.9 | MIT | The entry/factory ABI the plugin implements (headers only). |
| clap-wrapper | 0.18.0 | MIT | Compiled into the wrapped VST3 and the AUv2 bundle (pinned by commit; the local patches `patches/clap-wrapper-0.18.0-aax-*.patch` change only AAX files, which these bundles do not compile). |
| Apple AudioUnitSDK | 1.1.0 | Apache-2.0 | #787: compiled into the AUv2 bundle (the Audio Unit base classes; pinned by commit, fetched into `.deps`). |
| VST3 SDK | 3.8.0_build_66 | MIT | Compiled into the wrapped VST3 bundle (the wrapper's module and `pluginterfaces`). |
| pluginval | 1.0.4 | GPL-3.0 (Tracktion) | Check-time tool only; never part of a bundle. |
| clap-validator | 0.4.1 | MIT (Robbert van der Helm) | Check-time tool only; never part of a bundle. |
| wry | 0.57.0 | Apache-2.0 OR MIT | M1b2: the web view of the editor (macOS: WKWebView). No default features. |
| drag | 2.1.1 | Apache-2.0 OR MIT | M1c1: the native file drag out of the web view (the crate behind `tauri-plugin-drag` of the app). No default features. |
| objc2, objc2-foundation, objc2-app-kit (and the objc2-* crates they bring), block2, raw-window-handle, dpi, url and its icu crates, http, cookie and the small crates of wry (see the design note for the full list) | objc2 0.6.5, app-kit and foundation 0.3.2 | MIT, Zlib OR Apache-2.0 OR MIT, Unicode-3.0, ISC (libloading) | M1b2: compiled into the plugin binaries. `dirs-sys` brings `option-ext` 0.2.0, MPL-2.0 (a file-level copyleft; used unchanged as a library). |
| The page (`static/` of this repository) | this commit | Apache-2.0 (repository code) | M1b2: copied into `Contents/Resources/page` of the CLAP. Its own third-party parts (help, brand files) go on the list of `NOTICE` before any delivery. |
| Rust crates of the plugin | `Cargo.lock` | 149 crates outside this repository (`cargo metadata`, macOS): MIT, Apache-2.0, BSD-2/3-Clause, Zlib, ISC, Unlicense, Unicode-3.0, 0BSD, and one with a file-level copyleft: `option-ext` 0.2.0, MPL-2.0 (through `dirs-sys` of wry; used unchanged, so its notice and the MPL text go on the `NOTICE` list before delivery) | Compiled into the plugin binaries. `drumspike-app` and `drumspike-core` are this repository's own crates (Apache-2.0). |

The crate itself is repository code under the repo licence (Apache-2.0, see `NOTICE` at
the repository root). Before any delivery of a bundle (M1c), `NOTICE` must list the parts
of the bundle (the web view crates, the page and its help and brand files, `option-ext` with the MPL-2.0 text) and the parts
that end inside it (the wrapper and the VST3 SDK module, the plugin's crates and their
notices) the way the app's `THIRD_PARTY.md` does.
