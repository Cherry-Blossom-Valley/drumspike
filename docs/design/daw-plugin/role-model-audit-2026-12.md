# Role-model audit of the page: Melodyne and Auto-Align 2

Ticket: #741. Date: 2026-12-17. Scope: the Drum Spike page in host mode (`host_app` fixture).

## Method and limits

- Pictures of the host page: `audit-pics/host-1316x420.png` and `audit-pics/host-1000x320.png`.
- The page was read from the DOM at both sizes. Selectors below come from that read and from the source.
- The two role models are read from public pages only (Celemony help center, Sound On Sound,
  Sound Radix manual and support). The sources are named per finding.
- Where the public pages say nothing, the finding says "not found". No claim is filled from memory.
- Both role models differ from Drum Spike in one way: they edit audio that the DAW gives them
  through ARA. Drum Spike edits a hit list. Findings compare the working habits, not the features.
- A finding may stand on the Drum Spike page alone (owner rules: short labels, state as icon,
  explanation in tooltips). Such findings say so.

## Findings, ranked by how much a DAW user feels them

### 1. The first-open guide is a text chip of five steps in a 10 px status line

- Page: `#hostIntro`, `static/state.js:236-259`, `static/style.css:742`. Picture: bottom right, "Step 2 of 5".
- Role model, Melodyne: with ARA the track opens for editing at once, with no step list. Without ARA
  the user presses Transfer and plays the passage. Progress display and cancel: not found.
  (Celemony, Transferring audio: https://helpcenter.celemony.com/M5/doc/melodyneEssential5/en/M5tour_TransferARA?env=live)
- Role model, Auto-Align 2: nothing starts by itself. One click on Align starts the analysis.
  (Sound Radix manual 2.2.2, ARA2-Enabled Workflow:
  https://assets.soundradix.com/downloads/Auto-Align 2.2.2 User Manual.pdf)
- Gap: both models reduce the first open to one action or to none. Drum Spike shows a progress
  count that the user must read. At 1000x320 it is the only text in the bar.
- Suggestion: show the state as an icon (busy, ready) with the step text in the tooltip.

### 2. Analysis starts from an icon with no visible state

- Page: `#analyzeAllBtn`, `static/index.html:16`. The icon has no label and no busy or done look in the pictures.
- Role model, Auto-Align 2: the Align click starts the analysis, and in capture mode a waiting
  message follows. In ARA mode a progress display and cancel: not found. The button can switch
  between "Analyze Timeline" and "Analyze Selection".
  (Manual 2.2.2, Analyze Timeline vs. Analyze Selection; Capture Workflow)
- Role model, Melodyne: empty and busy states: not found. One article says only that analysis
  comes before editing. (https://www.soundonsound.com/techniques/pro-tools-melodyne-ara, analysis section)
- Gap: Auto-Align 2 offers a scope choice (all or selection). The Drum Spike button has one scope in the bar.
- Suggestion: the button shows its state as icon; the scope choice goes in its tooltip or menu.

### 3. Follow and selection: the track selection is a click on the header only

- Page: `.thead` (tooltip "Click: select the track"), `static/tracks.js:75`, `static/tracks.js:115`.
- Role model, Melodyne: the Options entry "Follow the Selection in the DAW" ties the displayed
  track and clip to the DAW selection. A dot marks the track of the last selected clip. In Pro
  Tools transport, zoom and selection are linked and the user may unlink them.
  (https://helpcenter.celemony.com/M5/doc/melodyneStudio5/en/M5tour_WorkingWithARA, Follow the Selection;
  https://www.soundonsound.com/techniques/pro-tools-melodyne-ara, zoom, transport and selection)
- Role model, Auto-Align 2: not found for window and follow. In Pro Tools the selected tracks decide
  which tracks the plugin handles. (Manual 2.2.2, Known Issues)
- Gap: the page shows the selected track by name colour only (Kick In in blue). No switch says
  whether the page follows the DAW selection.
- Suggestion: one icon for follow on or off, with the rule in the tooltip.

### 4. Results back to the DAW: the export arrow does not say where the result goes

- Page: `#exportAllBtn` (arrow, `static/index.html`), `#dlvBar` with its chevron `.dlvC` (`static/deliver.js:289-300`).
- Role model, Melodyne: in Pro Tools the user commits the edits with a right-click command, or
  bypasses, renders or clears them. Uncommitted data stays in the session like plugin settings.
  (https://www.soundonsound.com/techniques/pro-tools-melodyne-ara, committing and rendering)
- Role model, Auto-Align 2: the user renders with the ARA plugin selector (None, then Commit) to
  save CPU and make the session portable. The manual advises printing the result, because a
  missing plugin can lose the work. An Export/Import alignment function exists.
  (Manual 2.2.2, ARA2-Enabled Workflow; Known Issues)
- Gap: both models keep one visible, named commit step. The Drum Spike bar has two controls
  (arrow and "MIDI" handle) that deliver, with no word for the state "delivered" or "not yet".
- Suggestion: an icon state for delivered versus changed since delivery; the target in the tooltip.

### 5. Undo is not shown on the page

- Page: no undo control in the top bar (picture: three icons, the handle and the zoom pair).
- Role model, Melodyne: own undo versus DAW undo: not found. A Compare switch reverses all
  Melodyne edits at once. One forum thread (user report, not an official page) says Cmd-Z goes to
  the window with focus. (https://helpcenter.celemony.com/M5/doc/melodyneStudio5/en/M5tour_WorkingWithARA, The Compare switch;
  https://studiooneforum.com/threads/undo-not-affecting-melodyne-but-main-program-after-cmd-m.1922, snippet only)
- Role model, Auto-Align 2: undo: not found. The DAW stores the changes in audio modification
  files, so the user can reverse them later. A master on/off switch compares before and after.
  (Manual 2.2.2, ARA2-Enabled Workflow;
  https://support.soundradix.com/support/solutions/articles/5000889682-how-to-use-auto-align-2-2-ara-in-pro-tools-2024-6-0)
- Gap: both models give a one-click before and after compare. The page has none.
- Suggestion: a compare switch (hits on or off against the last delivery). This is a product
  choice for the owner.

### 6. Hearing a hit: the page has no cue for how to audition

- Page: `.lane.spike` and `.lane.wave` (canvases, no title), `static/tracks.js`.
- Role model, Melodyne: local playback starts by a double-click on the Note Editor background.
  Click-to-audition of single notes: not found.
  (https://helpcenter.celemony.com/M5/doc/melodyneStudio5/en/M5tour_WorkingWithARA, Local playback in Melodyne)
- Role model, Auto-Align 2: not applicable to the plugin. Click-to-audition: not found.
- Gap: Melodyne names its play gesture in its documentation. The Drum Spike lanes have no
  tooltip at all, so the gesture is not found on the page either.
- Suggestion: tooltip on the lanes that names the gesture. Stands on the page alone.

### 7. Empty and not-yet-analysed lanes look the same as lanes with no hits

- Page: `.lane.spike` (top 34 px of each row), picture row "Kick In": a dark band, no text or icon.
- Role model, Melodyne and Auto-Align 2: empty and busy states in ARA mode: not found for both.
  Auto-Align 2 in capture mode shows a "Waiting for playback" message.
  (Manual 2.2.2, Capture Workflow)
- Gap: the public pages give no model. The finding stands on the page alone: an empty lane
  and a busy lane need two different icons, with the reason in the tooltip.

### 8. Many tooltips, but the labels they sit on are cut or icon-only at 1000x320

- Page: `.tnote` ("kick · C1", `static/tracks.js:75`), `.dlvC`, `#hostMenuBtn` (`static/hostmenu.js:255`).
- Role model, both: text amount, tooltips, key commands and key routing: not found.
  One article says the main Melodyne actions are in right-click menus.
  (https://www.soundonsound.com/techniques/pro-tools-melodyne-ara)
- Gap: the page already follows the owner rules (short labels, icon state, tooltip text). At
  1000x320 only three of four tracks are visible. The picture shows the label rows hold up but
  the fourth track is out of view. Stands on the page alone.
- Suggestion: no label change. Check that the tooltip of `.thead` also names the right-click re-analyse.

### 9. Window size: the page shows 3 of 4 tracks at 1000x320

- Page: `body.host.hostLow`, `.track-row` (90 px each), picture 1000x320.
- Role model, both: window size: not found.
- Gap: no public source gives a size. Finding stands on the page alone. The lanes keep their
  full height, so a small host window cuts tracks. The row-height handle (`.rowResize`,
  `static/tracks.js:88`) is the only fix and has a tooltip.
- Suggestion: none now. Re-check when the host window size is known per DAW.

### 10. A plugin without ARA is not named on the page

- Page: no element. The page works with the files of the DAW (see `s1-ara-audio.md`).
- Role model, Melodyne: without ARA it is a normal insert, armed by Transfer, and only
  transferred passages play through it. A message text for the no-ARA case: not found.
  (https://helpcenter.celemony.com/M5/doc/melodyneEssential5/en/M5tour_TransferARA?env=live, Replace Ranges)
- Role model, Auto-Align 2: the capture workflow needs a play or export of the range; the
  message "Waiting for playback" shows. One review quotes at least 30 seconds of audio.
  (Manual 2.2.2, Capture Workflow;
  https://www.soundonsound.com/news/sound-radix-auto-align-gets-ara-aax-support, snippet only)
- Gap: both models say clearly when they run in the reduced mode. This audit did not check
  whether Drum Spike shows its mode. Open question for the coordinator.

## Not found in the public pages (do not fill)

- Melodyne: progress display and cancel, empty and busy states, own undo against DAW undo,
  window size, tooltips and key routing, a no-ARA message text.
- Auto-Align 2: progress and cancel in ARA mode, empty and busy states in ARA mode, undo,
  window and follow, tooltips and key routing.
