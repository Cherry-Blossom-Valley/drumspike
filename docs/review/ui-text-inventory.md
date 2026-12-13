# UI text inventory

Made by `tools/ui_text_inventory.py` (#668) from `static/index.html` and `static/*.js`. Do not edit by hand: run
`uv run python tools/ui_text_inventory.py --report docs/review/ui-text-inventory.md`.

The tool reads the source text. It lists the texts a user can see: element text, title, aria-label,
placeholder and alt values, and the strings and template literals that scripts set. It skips code strings.
"Always visible" means the text is on the page without a user action: not a tooltip, a dialog,
a status line or an element that starts hidden. This is a reading of the source, not a screenshot.

## Totals

- Texts: 1026 (6607 words)
- Always visible: 599 texts, 3045 words
- Area: shared 952, plugin 74

## Per file

| File | Area | Texts | Words | Always-visible words |
| --- | --- | ---: | ---: | ---: |
| keymap.js | shared | 140 | 501 | 484 |
| inspector.js | shared | 66 | 681 | 388 |
| help.js | shared | 13 | 246 | 246 |
| learn.js | shared | 67 | 366 | 246 |
| layer.js | shared | 59 | 482 | 245 |
| tracks.js | shared | 43 | 290 | 173 |
| files.js | shared | 38 | 281 | 157 |
| shell.js | shared | 31 | 178 | 140 |
| export.js | shared | 39 | 250 | 111 |
| tempomap.js | shared | 15 | 87 | 87 |
| edit.js | shared | 24 | 94 | 85 |
| state.js | shared | 8 | 111 | 82 |
| hostdefaults.js | plugin | 35 | 158 | 74 |
| deliver.js | plugin | 16 | 101 | 70 |
| plugins.js | shared | 20 | 65 | 64 |
| commands.js | shared | 18 | 73 | 62 |
| backend.js | shared | 17 | 94 | 52 |
| histograms.js | shared | 16 | 54 | 44 |
| index.html | shared | 253 | 1874 | 42 |
| agent.js | shared | 16 | 88 | 40 |
| addtracks.js | shared | 20 | 113 | 37 |
| analysis.js | shared | 8 | 38 | 25 |
| velocity.js | shared | 9 | 61 | 24 |
| hoststate.js | plugin | 5 | 18 | 17 |
| app.js | shared | 5 | 26 | 11 |
| hosttime.js | plugin | 9 | 99 | 11 |
| mixer.js | shared | 3 | 13 | 6 |
| session.js | shared | 12 | 61 | 6 |
| status.js | shared | 4 | 16 | 5 |
| hostsel.js | plugin | 4 | 39 | 4 |
| markers.js | shared | 2 | 3 | 3 |
| review.js | shared | 1 | 2 | 2 |
| splash.js | shared | 1 | 1 | 1 |
| util.js | shared | 1 | 1 | 1 |
| hostmenu.js | plugin | 5 | 31 | 0 |
| lanes-gl.js | shared | 2 | 6 | 0 |
| transport.js | shared | 1 | 5 | 0 |

## Per kind

| Kind | Texts | Words |
| --- | ---: | ---: |
| label | 523 | 1052 |
| tooltip | 184 | 2336 |
| hint | 33 | 728 |
| status | 36 | 200 |
| confirm | 61 | 368 |
| other | 189 | 1923 |

## The 60 longest texts

| Words | Kind | Where | Text |
| ---: | --- | --- | --- |
| 67 | hint | index.html:163 | Lets an AI agent such as Claude Code fine-tune the hits of one song for you, hit by hit. Install copies the skill to ~/.claude/skills/drumspike-finetune. Then run this line once in a terminal. Keep the Drum Spike window... |
| 60 | tooltip | inspector.js:376 | Bleed hits are grey in the lane. They leave MIDI, spikes and exports. A hand velocity edit brings one back: select the hit and set the velocity in the info line. Flam hits are the second strokes of flams on a snare trac... |
| 56 | tooltip | learn.js:385 | A Learn mark is copied to the other audio files of its DAW track when it is made. A file that came to the track later has no copy. Apply copies the marks to it (one undo step). A copy that would take out or add many hit... |
| 55 | other | help.js:30 | The DAW owns the tracks, the files and the tempo. To add, remove or rename a track, or to change the tempo, do it in the DAW. The DAW plays the audio: play, stop and locate in the page and in the DAW move together. The... |
| 55 | other | inspector.js:84 | A flam or two strokes closer than about 30 ms look like one hit to the detector. On (the default for snare tracks): the second stroke inside a hit becomes a hit of its own, unless another mic of the project explains it... |
| 48 | tooltip | hosttime.js:213 | Hits that lie outside every clip of their DAW track are kept but not shown, and they are not in the files of the export. A DAW track that has no row of its own (its source is the first source of an earlier track) is cou... |
| 48 | tooltip | index.html:230 | Audio spikes: one WAV per track that holds, at each hit, the body of the hit: about 1.5 cycles of the drum's low tone, ending on a zero crossing (2-60 ms, 10 ms without a tone, cut at the next hit); every sample outside... |
| 47 | tooltip | layer.js:67 | Sampler calibration (P4-7c): write the calibration MIDI, import it at the session start, bounce the sampler's kit piece for its note, then load the bounce here (or drop it on this zone). The MIDI exports then put each n... |
| 45 | hint | index.html:135 | A plays the selected hit on its track alone (30 ms before to 250 ms after); Shift+A loops until Escape or Space; a range selection loops the range. When this is on, Tab and the other keys that step to a hit also play it. |
| 45 | tooltip | inspector.js:95 | The peak level of every hit of this track (dBFS). Drag the two handles: the floor (velocity 20) and the ceiling (velocity 127); the line is the velocity ramp between them. The velocities follow live; they are stored whe... |
| 45 | other | layer.js:60 | Place each hit's one-shot where its attack matches the close mic best (cross-correlation of the first 10 ms, within 3 ms, sub-sample in the render). The match (0 to 1) of each hit shows in the info line; a low match mar... |
| 44 | other | inspector.js:116 | Shifts every hitpoint of this track by a fixed number of samples - positive = later, negative = earlier. Changing it shifts the current hits immediately by the difference and is stored for the next re-analysis. Use it t... |
| 41 | hint | inspector.js:68 | Two detections closer together than this are merged into one (the earlier one wins). Raise it if one hit is detected twice (e.g. snare bleed into the kick mic); lower it for very fast playing such as rolls. Default 20 m... |
| 40 | other | inspector.js:51 | Which detector runs on this track: Built-in (the DSP onset detector) or one of the installed plug-ins that support this track's role and rate. A plug-in's licence is shown and accepted before its first use. Applies on t... |
| 40 | tooltip | inspector.js:126 | Learn Filter: hits unlike the examples go grey at once. They stay in the lane, Tab skips them, and they leave MIDI, spikes and the click. The first Forget This (Shift+K) turns it on. Undo brings the old state back. |
| 39 | tooltip | layer.js:38 | The first 200 ms of the one-shot. Drag the line to override the onset the layer places on every hit; drag the wave to pan, wheel to zoom. With a sampler calibration the bounce shows with its offset line. |
| 36 | confirm | files.js:278 | "{}": {}. "Save anyway" writes the open project over it (the file on disk goes to Backups/). "Reload from disk" opens the file on disk and drops the unsaved edits. "{}" leaves the file on disk as it is. |
| 36 | hint | help.js:67 | Every command of the app, by menu. The keys without Cmd, Control or Option work when no text field has the focus; the menu does not show them (it would take them from the text fields). |
| 36 | tooltip | index.html:227 | One blip WAV per track: a line per hit, drawn from the hit's data. Audio spikes cut the track's own audio instead (the body of the hit: about 1.5 cycles of its low tone per hit). |
| 36 | other | tracks.js:580 | This DAW track has {} audio files: role, note, Sensitivity, Loudness and Shift apply to all of them (one undo step). Learn marks and hit edits belong to the audio file of the clip you work in. |
| 35 | hint | index.html:121 | E zooms to the selected range (or hit). When this is on, E also doubles the height of the track that holds it; E again puts the zoom, the scroll position and the heights back. |
| 35 | hint | index.html:294 | Before the first use, Drum Spike shows the executable path, the licence name and the full licence text. Accepting records the licence and its hash in the project. The executable runs with your user rights. |
| 35 | other | layer.js:56 | The gain of each hit from its velocity. dB: velocity 127 is the level, lower velocities fall linearly in dB over the range. Linear: the amplitude follows the velocity. Fixed: every hit at the level. |
| 35 | other | state.js:231 | Step 3 of 5: check the hits and correct them. Then set the note and the role of each track and drag the MIDI or the spikes into the DAW. Help shows all five steps. |
| 34 | tooltip | inspector.js:127 | The similarity scores of the detection candidates (50 bins). Solid: they pass the Sensitivity. Outlined: under it. Green and red ticks: the examples. Drag the red line: the threshold (one undo step on release). |
| 32 | confirm | files.js:148 | {} does not match the original source of {} (size or head hash differ). Relink anyway? The track's sample rate and length are refreshed from this file; its hit times stay as they are. |
| 32 | tooltip | index.html:409 | The role of this track: kick, snare, tom, hat, cymbal or other. A change re-analyzes the track (the hits are picked again); Undo brings the role, the note and the hits back. |
| 31 | other | help.js:31 | What stays: Analyze All and the analysis of one track, every edit of a hit, the review of doubtful hits, Learn, the zoom and the follow of the playhead, and Undo. |
| 31 | hint | index.html:127 | A deactivated hit (cut, bleed, filtered) keeps its grey state when it is selected: a dashed grey line with the selection ring, and the counter and the info line say "deactivated". |
| 31 | hint | index.html:386 | The last steps, newest first. A click takes the steps back up to and with that row; a grey row is a step that was undone: a click does it again. |
| 31 | other | inspector.js:72 | After detection, each hit is moved to the first sample crossing 25% of the local peak - the physical stick impact, sample-exact. Leave this on; disable only to compare raw detector output. |
| 31 | other | inspector.js:135 | General MIDI note of every hit on this track: kick C1 (36), snare D1 (38), toms C2–G2 (41–50), closed hat D#1 (42), crash C#2 (49). Name and number stay in sync. |
| 31 | tooltip | layer.js:23 | Drop one WAV or AIFF one-shot here, or choose one. The app plays it at every hit of this track, with its onset on the hit, and renders it as Exports/<track>_layer.wav. |
| 30 | tooltip | index.html:60 | Send Feedback (#164): report a bug, an improvement or anything else to the Cherry Blossom Valley feedback gateway. The preview shows exactly what is sent; counts only, never a path. |
| 30 | hint | inspector.js:102 | Hits with a peak at or below this dBFS level get velocity 20 (softest). Between floor and ceiling the velocity interpolates linearly with the peak level in dB. Default -40. |
| 29 | tooltip | index.html:36 | Transport > Follow Playhead (F turns it on and off). A click cycles: smooth (the timeline glides, the playhead stays at 25 %), page (a new page at the edge), off. |
| 29 | hint | index.html:145 | Plays a short beep on every hit of audible tracks during playback. The pitch is set per role in the Pitches category, so you can hear which lane plays. |
| 29 | hint | index.html:307 | The stored hits stay. You can install the plug-in again (put its folder in Drum Spike/Detectors and reopen this project) or analyze this track with the built-in detector now. |
| 28 | other | layer.js:44 | Hear the one-shot at every hit while the session plays (also at half speed). Overlapping hits sound together; nothing is cut. The render does not depend on it. |
| 27 | hint | index.html:113 | Pro Tools is the default set. Cubase changes the keys of the hits, the zoom, the nudge, mute, solo and the transport (Help > Keyboard Shortcuts lists them). |
| 27 | hint | index.html:154 | A plug-in is one folder per plug-in in ~/Library/Application Support/Drum Spike/Detectors/. The licence text of every plug-in is shown here before its first use in a project. |
| 27 | tooltip | index.html:441 | Review markers (M sets one at the selected hit or the playhead). Click: playhead. Click a marker: select it (Delete removes it). Double-click a marker: its note. |
| 27 | tooltip | layer.js:64 | Save the one-shot at every hit as a WAV file (the save dialog starts in the export folder): the rate, length and session position of the track |
| 27 | hint | shell.js:263 | Goes to the Cherry Blossom Valley feedback gateway and opens an issue in the Drum Spike repo. The preview below is the exact text that is sent. |
| 26 | hint | files.js:139 | Browse to the folder that holds the audio file and pick it. Size and head hash must match the original; a different file needs 'Relink anyway'. |
| 26 | tooltip | index.html:75 | How well the layer's one-shot matches the close mic at this hit (0 to 1, Layer > Measure); uncertain under 0.5; flip: this hit matches better inverted |
| 26 | tooltip | index.html:440 | Bars and beats from the tempo and meter map. Click: playhead. Drag the bar-1 marker to move bar 1, or double-click it to type its time. |
| 26 | other | shell.js:139 | Provided "as is", without warranty. Drum Spike never changes your audio files, but keep backups: Cherry Blossom Valley is not liable for lost files or work. |
| 25 | confirm | export.js:392 | The export uses the default 120 BPM. Set the tempo first: Track > Detect Tempo, File > Import Tempo Map, or the Tempo ruler. Or export anyway. |
| 25 | tooltip | index.html:74 | Why the review queue (Hits > Next Doubtful Hit, D) counts this hit as doubtful: its confidence (0 to 1, doubtful under 0.5) and the reasons |
| 24 | status | export.js:389 | The host gave no tempo, so the MIDI file has the default 120 BPM. Export anyway, or set the tempo in the host first. |
| 24 | other | help.js:24 | Put the plugin on the drum clips of the DAW. The page shows the tracks that have the plugin; select one in your DAW. |
| 24 | tooltip | hostdefaults.js:72 | New {} in every session start with the MIDI notes and the detection settings of the {} tracks of this session. Tracks that exist keep theirs. |
| 24 | tooltip | index.html:225 | One marker event (FF 06) per review marker in the one multi-track file, at its time; the note is the text, or Marker N |
| 24 | tooltip | index.html:449 | View > Other Mics Under Hit (O): the other tracks in the window of the selected hit (+-50 ms). The line is the hit time. |
| 24 | other | inspector.js:106 | Hits with a peak at or above this dBFS level get velocity 127 (full). Default -6. The floor…ceiling range is stretched to MIDI 20…127. |
| 23 | confirm | files.js:45 | Copy the audio files into the new project? A project with copied audio holds everything it needs and can be moved or sent. |
| 23 | hint | help.js:66 | The keys of the page, by menu name. The keys without Cmd, Control or Option work when no text field has the focus. |
| 23 | tooltip | index.html:125 | Which hits the Tab and Option+Tab keys step to. Active hits only skips the deactivated (grey) hits; all found hits visits them too. |
| 23 | tooltip | index.html:439 | Meter changes. Double-click: add a change at a bar or edit a value (for example 7/8). Click a value, then Delete: remove it. |

## Always-visible texts over 8 words (84)

| Words | Kind | Where | Text |
| ---: | --- | --- | --- |
| 13 | other | agent.js:466 | kept by the detection but no hit is stored (removed or merged away) |
| 11 | other | agent.js:536 | holds the state as it was just before the save at |
| 13 | other | analysis.js:112 | {}{} new {} in the range {} not judged by the copies of this audio file |
| 10 | other | app.js:704 | "{}" went to {}: press Escape and click the lanes to play |
| 16 | other | backend.js:22 | This file is not supported. Drum Spike reads WAV files with 44.1, 48 or 96 kHz. |
| 13 | other | backend.js:23 | Convert the file in your DAW (WAV, 48 kHz) and add it again. |
| 9 | other | backend.js:376 | The third-party list is part of the app bundle. |
| 16 | other | commands.js:283 | The span is {} s. The name shows in the zoom dropdown and in View > Zoom Presets. |
| 12 | other | commands.js:297 | No own presets yet: Add Current saves the span of the view. |
| 11 | hint | deliver.js:25 | Drop at the start of the session, not at the clip |
| 14 | other | deliver.js:26 | If the notes are late, move the clip to the start of the session |
| 15 | other | deliver.js:27 | If your DAW asks about the tempo of this MIDI, choose the current tempo map. |
| 10 | label | deliver.js:224 | A press prepares the spike and the audio spike items. |
| 10 | other | edit.js:148 | {} before it could not be taken back ({}): check the hits |
| 15 | other | export.js:132 | No track to export: every track in this choice is offline or has no hits. |
| 11 | other | export.js:189 | MIDI tempo: none from the host, the file has 120 BPM |
| 17 | other | export.js:196 | Files start at song position 0: drop them at the start of the session in your DAW |
| 10 | other | export.js:310 | The folder chosen before is not available: Exports/ is used. |
| 12 | other | export.js:313 | The folder kept for this project cannot be used ({}): Exports/ is used. |
| 13 | other | files.js:67 | Save As cancelled: nothing was copied and the project is as it was |
| 11 | other | files.js:81 | Consolidate cancelled: no record changed and the copied files are removed |
| 26 | hint | files.js:139 | Browse to the folder that holds the audio file and pick it. Size and head hash must match the original; a different file needs 'Relink anyway'. |
| 12 | other | files.js:170 | 1 of {} tracks is offline: its audio was moved, renamed or changed. |
| 11 | other | files.js:171 | {} of {} tracks are offline: their audio was moved, renamed or changed. |
| 11 | other | files.js:181 | Find moved audio: pick the folder that holds the audio now |
| 9 | other | files.js:204 | {}{}: more than one file matches. Pick the right one. |
| 17 | other | help.js:22 | In a DAW, Drum Spike is the page of a plugin window. The path has five steps: |
| 24 | other | help.js:24 | Put the plugin on the drum clips of the DAW. The page shows the tracks that have the plugin; select one in your DAW. |
| 12 | other | help.js:25 | Wait for the analysis. The page says when the hits are ready. |
| 9 | other | help.js:27 | Set the note and the role of each track. |
| 19 | other | help.js:28 | Drag or export the MIDI and the spikes into the DAW. Drop them at the start of the session. |
| 55 | other | help.js:30 | The DAW owns the tracks, the files and the tempo. To add, remove or rename a track, or to change the tempo, do it in the DAW. The DAW plays the audio: play, stop and locate in the page and in the DAW move together. The page has no mixer, no click and no audit... |
| 31 | other | help.js:31 | What stays: Analyze All and the analysis of one track, every edit of a hit, the review of doubtful hits, Learn, the zoom and the follow of the playhead, and Undo. |
| 23 | hint | help.js:66 | The keys of the page, by menu name. The keys without Cmd, Control or Option work when no text field has the focus. |
| 36 | hint | help.js:67 | Every command of the app, by menu. The keys without Cmd, Control or Option work when no text field has the focus; the menu does not show them (it would take them from the text fields). |
| 10 | other | hostdefaults.js:178 | Loaded preset "{}": {} changed. You can undo this in one step. |
| 18 | hint | hostdefaults.js:216 | Saves the MIDI note and the detection settings of the first track of each role. Type a name. |
| 14 | other | index.html:64 | No hit selected. Tab: next hit, or click a hit in a spike lane. |
| 40 | other | inspector.js:51 | Which detector runs on this track: Built-in (the DSP onset detector) or one of the installed plug-ins that support this track's role and rate. A plug-in's licence is shown and accepted before its first use. Applies on the next re-analyze. |
| 41 | hint | inspector.js:68 | Two detections closer together than this are merged into one (the earlier one wins). Raise it if one hit is detected twice (e.g. snare bleed into the kick mic); lower it for very fast playing such as rolls. Default 20 ms. |
| 31 | other | inspector.js:72 | After detection, each hit is moved to the first sample crossing 25% of the local peak - the physical stick impact, sample-exact. Leave this on; disable only to compare raw detector output. |
| 55 | other | inspector.js:84 | A flam or two strokes closer than about 30 ms look like one hit to the detector. On (the default for snare tracks): the second stroke inside a hit becomes a hit of its own, unless another mic of the project explains it as bleed. Off: one hit per flam. Applies... |
| 30 | hint | inspector.js:102 | Hits with a peak at or below this dBFS level get velocity 20 (softest). Between floor and ceiling the velocity interpolates linearly with the peak level in dB. Default -40. |
| 24 | other | inspector.js:106 | Hits with a peak at or above this dBFS level get velocity 127 (full). Default -6. The floor…ceiling range is stretched to MIDI 20…127. |
| 44 | other | inspector.js:116 | Shifts every hitpoint of this track by a fixed number of samples - positive = later, negative = earlier. Changing it shifts the current hits immediately by the difference and is stored for the next re-analysis. Use it to compensate a fixed latency offset of t... |
| 31 | other | inspector.js:135 | General MIDI note of every hit on this track: kick C1 (36), snare D1 (38), toms C2–G2 (41–50), closed hat D#1 (42), crash C#2 (49). Name and number stay in sync. |
| 13 | other | inspector.js:187 | follows {}: the hits are derived from it, the detection settings are not used |
| 9 | hint | inspector.js:188 | re-analyze derives the hits from the followed track again |
| 9 | other | keymap.js:38 | Cmd+W is a page key in the default preset |
| 10 | other | keymap.js:157 | Exchange the main and the sub counter (seconds and samples) |
| 15 | other | keymap.js:158 | Put the playhead (orange line); it snaps to a near hit when Snap is on |
| 10 | other | keymap.js:161 | Scroll the track list; pan the timeline (also two-finger sideways) |
| 10 | other | keymap.js:164 | Add a hit there (also Edit > Add Hit at Playhead) |
| 11 | other | keymap.js:165 | Move the hit; the status bar shows the change in samples |
| 18 | hint | layer.js:36 | Drag the line (the handle at its top) to set the moment the one-shot sounds on each hit. |
| 28 | other | layer.js:44 | Hear the one-shot at every hit while the session plays (also at half speed). Overlapping hits sound together; nothing is cut. The render does not depend on it. |
| 14 | other | layer.js:48 | The level of the one-shot in dB (-60 to +12), before the velocity curve. |
| 35 | other | layer.js:56 | The gain of each hit from its velocity. dB: velocity 127 is the level, lower velocities fall linearly in dB over the range. Linear: the amplitude follows the velocity. Fixed: every hit at the level. |
| 45 | other | layer.js:60 | Place each hit's one-shot where its attack matches the close mic best (cross-correlation of the first 10 ms, within 3 ms, sub-sample in the render). The match (0 to 1) of each hit shows in the info line; a low match marks an uncertain hit. |
| 21 | other | layer.js:388 | Calibration MIDI…: import it at the session start, bounce the sampler's kit piece for that note, then load the bounce here. |
| 21 | hint | learn.js:220 | Forget This alone takes only this hit and near copies: add a Learn This example (K) so similar bleed goes too. |
| 12 | hint | learn.js:221 | Learn filter off: Shift+K on bleed or tick Filter to use it |
| 9 | other | learn.js:345 | {}: not applied, the audio file could not be checked ({}) |
| 12 | other | learn.js:360 | {} has no copy of the Learn marks of this DAW track yet |
| 13 | other | learn.js:377 | {} audio files of this DAW track do not follow its Learn marks yet |
| 10 | other | learn.js:494 | {}added 1 hit at {} s and learned it ({} learn, {} forget){}{}{} |
| 11 | other | learn.js:521 | Remove Example: select a hit, a range or a mark first |
| 14 | other | plugins.js:52 | {}: the hits come from the plug-in; the Sensitivity slider applies to the built-in detector |
| 9 | other | plugins.js:75 | {}: licence accepted, the plug-in runs on the next re-analyze |
| 18 | other | shell.js:132 | Drum Spike finds the hits in your close-mic drum tracks and writes MIDI and spike files for them. |
| 26 | other | shell.js:139 | Provided "as is", without warranty. Drum Spike never changes your audio files, but keep backups: Cherry Blossom Valley is not liable for lost files or work. |
| 27 | hint | shell.js:263 | Goes to the Cherry Blossom Valley feedback gateway and opens an issue in the Drum Spike repo. The preview below is the exact text that is sent. |
| 21 | other | state.js:230 | Step 2 of 5: wait for the analysis. The page says when the hits are ready. Help shows all five steps. |
| 35 | other | state.js:231 | Step 3 of 5: check the hits and correct them. Then set the note and the role of each track and drag the MIDI or the spikes into the DAW. Help shows all five steps. |
| 20 | other | state.js:269 | The DAW changed the audio of {}. The hits were detected again. The hits you added, moved or edited are kept. |
| 20 | other | tempomap.js:311 | The DAW gives no tempo: the rulers stay empty and the MIDI file has the tempo the export dialog names. |
| 18 | other | tempomap.js:607 | The bar 1 confidence is low: the first bar line is a coin flip. Try the other candidate. |
| 16 | other | tracks.js:12 | No drum tracks yet. In your DAW, put the Drum Spike plugin on a drum track. |
| 12 | other | tracks.js:13 | Analyzing the drum tracks. The hits appear here when it is done. |
| 12 | other | tracks.js:55 | No tracks yet - drop audio files or a folder here, or click |
| 17 | other | tracks.js:65 | Click: select the track (the Inspector shows it). Drag: reorder. Right-click: Export…, Re-analyze, Reset Volume and Pan |
| 9 | other | tracks.js:293 | {} follows {}: its hits are derived, edit the hits of {} |
| 36 | other | tracks.js:580 | This DAW track has {} audio files: role, note, Sensitivity, Loudness and Shift apply to all of them (one undo step). Learn marks and hit edits belong to the audio file of the clip you work in. |
| 13 | hint | velocity.js:27 | Drag a stalk to set velocity. Option-drag: draw a line. Cmd-drag: draw freehand. |

## Labels that exist more than once (58)

| Label | Count | Where |
| --- | ---: | --- |
| Cancel | 16 | export.js:335, files.js:50, files.js:149, hostdefaults.js:107, hostdefaults.js:145, index.html:192, ... |
| View > Zoom Presets | 8 | keymap.js:69, keymap.js:70, keymap.js:71, keymap.js:72, keymap.js:73, keymap.js:74, ... |
| Drum Spike | 5 | backend.js:374, index.html:13, keymap.js:32, keymap.js:33, keymap.js:34 |
| Edit > Nudge Value | 5 | keymap.js:56, keymap.js:57, keymap.js:58, keymap.js:59, keymap.js:60 |
| Remove Example | 5 | inspector.js:126, keymap.js:131, learn.js:535, learn.js:547, learn.js:747 |
| View > Main Counter | 5 | keymap.js:85, keymap.js:86, keymap.js:87, keymap.js:88, keymap.js:89 |
| View > Track Height | 5 | keymap.js:77, keymap.js:78, keymap.js:79, keymap.js:80, keymap.js:81 |
| Close | 4 | addtracks.js:127, export.js:411, index.html:269, index.html:390 |
| Detection setting | 4 | histograms.js:388, histograms.js:390, histograms.js:399, hostdefaults.js:164 |
| Forget This | 4 | inspector.js:126, keymap.js:130, learn.js:459, learn.js:751 |
| Apply Learn Marks | 3 | learn.js:312, learn.js:404, learn.js:409 |
| Learn This | 3 | inspector.js:126, keymap.js:129, learn.js:751 |
| ms | 3 | inspector.js:69, inspector.js:77, inspector.js:81 |
| no hits | 3 | deliver.js:36, export.js:63, export.js:71 |
| Transport > Follow Playhead | 3 | keymap.js:108, keymap.js:109, keymap.js:110 |
| Velocity | 3 | index.html:70, velocity.js:45, velocity.js:51 |
| View > Waveform Zoom | 3 | keymap.js:66, keymap.js:67, keymap.js:68 |
| (no licence text) | 2 | plugins.js:62, plugins.js:134 |
| (plugin {} {}) runs | 2 | plugins.js:61, plugins.js:133 |
| . Licence: {}. | 2 | plugins.js:61, plugins.js:133 |
| About Drum Spike | 2 | keymap.js:32, shell.js:158 |
| Add Hit | 2 | commands.js:42, edit.js:45 |
| Add tracks | 2 | index.html:177, index.html:193 |
| Add {} track{} | 2 | addtracks.js:79, addtracks.js:124 |
| Audition on Tab | 2 | index.html:132, keymap.js:114 |
| Choose… | 2 | index.html:239, layer.js:25 |
| dB | 2 | layer.js:49, layer.js:57 |
| Delete Hit | 2 | edit.js:43, keymap.js:51 |
| Detector plug-ins | 2 | index.html:94, index.html:152 |
| Done | 2 | index.html:171, index.html:374 |
| Drag MIDI | 2 | deliver.js:222, index.html:252 |
| Drum Spike Help | 2 | index.html:369, keymap.js:145 |
| Export | 2 | index.html:211, index.html:256 |
| follow {} | 2 | addtracks.js:62, inspector.js:165 |
| Install | 2 | agent.js:587, index.html:161 |
| Learn filter {} | 2 | learn.js:738, learn.js:808 |
| Master | 2 | index.html:51, mixer.js:143 |
| New project | 2 | backend.js:216, files.js:26 |
| no one-shot | 2 | layer.js:24, layer.js:91 |
| no sampler calibration | 2 | layer.js:68, layer.js:385 |
| no selection | 2 | index.html:454, status.js:59 |
| Note | 2 | index.html:411, inspector.js:337 |
| OK | 2 | hostdefaults.js:107, index.html:331 |
| Re-analyze Selection | 2 | keymap.js:127, learn.js:751 |
| Re-pick Hits | 2 | edit.js:64, histograms.js:282 |
| Recompute Velocities | 2 | edit.js:75, keymap.js:61 |
| Remove | 2 | commands.js:311, layer.js:25 |
| Retry | 2 | hoststate.js:146, index.html:461 |
| Save As | 2 | backend.js:216, files.js:55 |
| Set Loudness Range | 2 | edit.js:66, histograms.js:591 |
| Set Role ({}) | 2 | edit.js:71, tracks.js:629 |
| Shift Hits | 2 | edit.js:63, inspector.js:215 |
| Toggle Hit Active | 2 | edit.js:44, keymap.js:123 |
| Track | 2 | index.html:66, index.html:405 |
| Untitled project | 2 | files.js:26, files.js:55 |
| View | 2 | index.html:91, index.html:116 |
| {}: no change | 2 | markers.js:41, tempomap.js:543 |
| · follows {} | 2 | tracks.js:91, tracks.js:302 |

