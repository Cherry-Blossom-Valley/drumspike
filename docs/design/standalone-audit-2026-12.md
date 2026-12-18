# Audit of the standalone screen: text, noise and duplicate controls

Ticket: #756. Date: 2026-12-18. Base: main 6441ad5. No code change.

## Method and limits

- The rule: short labels, state as icon or colour, explanations in tooltips, no duplicate
  control, no cut or overlapping text. The owner said on 2026-12-12: "very noisy and polluted
  ... a lot of text".
- The method is that of `daw-plugin/role-model-audit-2026-12.md`. The role models are the
  Melodyne and Auto-Align 2 notes of that audit. This audit adds no new claim about them. Where
  those notes say nothing, the finding says "not found" or stands on the page alone.
- The third reference is the plugin page as it is on main (changes #743, #744, #751, #754).
  It already shows what the fix looks like.
- The page was read in Chromium against the test bridge (the `app` fixture, not host mode) at
  1316x680 and 1000x560, in five states: empty start, a project with 4 tracks analysed, the
  Inspector open, Settings open, Export open. Selectors come from the DOM and from the source.
- Pictures are in `standalone-audit-pics/`: six of the ten, so that the folder keeps to six files.
  The two paths on screen (Open Recent, Export destination) were replaced by a neutral path
  before the picture. The 4 tracks are synthetic.
  - `start-1316x680.png`: empty start.
  - `analysed-1316x680.png` and `analysed-1000x560.png`: 4 tracks analysed.
  - `inspector-1000x560.png`: Inspector open.
  - `export-1316x680.png`: Export dialog.
  - `settings-1316x680.png`: Settings dialog.
- A finding that names a picture says where to look. The other size was read from the DOM.
- Findings are ordered by how much text or noise the suggestion removes.

## Findings

### 1. Three ruler rows and a permanent info line use 80 px before the first track

- Page: `#infoLine` / `#ilEmpty` ("No hit selected", `static/index.html:61`, `static/style.css:72-74`);
  `.mrow[data-ruler]` rows "Tempo" (with the button `#tempoDetectBtn`), "Meter", "Bars|Beats"
  (`static/index.html:418-420`).
- Picture: `analysed-1000x560.png`, top 195 px. The first track starts at y=197. Only 2 of 4 tracks
  show. At 1316x680 (`analysed-1316x680.png`) 3 of 4 show.
- Role model: the plugin page. It hides `#ilEmpty` (`static/style.css:774`) and moves the info line
  into the status bar (`static/style.css:714`). Melodyne and Auto-Align 2: not found (window layout).
- Gap: a full row says "No hit selected" when nothing is selected, which is the normal state.
  Three more rows carry three words, one button and two values (120, 4/4) that the user rarely changes.
- Suggestion: standalone does as the plugin page. The info line shows its fields in the status bar
  and nothing when empty. The three ruler rows become one row "120 · 4/4" with the words in the
  tooltip. Detect Tempo stays in the Track menu (the tooltip of `#tempoDetectBtn` already names it).

### 2. The empty start looks like a project, and shows a path twice

- Page: `.noProject` (`static/tracks.js:34-48`), `#timeDisplay`, `#ruler`, the overview band, the
  playhead, `#ilEmpty`; the recent list `.sbProjSub` (`static/session.js:46-51`); the status
  message "Closed Song 1" (`static/session.js:126`).
- Picture: `start-1316x680.png`. A ruler 0.0 to 9.0, a live playhead, "0.000000 s" and "No hit
  selected" stand around the text "No project is open."
- Role model: not found for both. The plugin page asks for a track in one line (`.hostEmpty`,
  `static/style.css:400`).
- Gap: with no project, the counter, ruler, overview, playhead and info line show and have nothing to act on. The folder path
  sits under every recent name, and the same path is already the tooltip (`row.title = r.folder`,
  `static/session.js:49`).
- Suggestion: with no project show only the empty state. Hide the counter, ruler, overview and info
  line. Show the recent names without the path (it stays in the tooltip). Let "Open Recent" and
  "Clear Recent" be one small row.

### 3. The track header and the Inspector both hold the volume and pan controls

- Page: `.tctl` with `.mslider.vol`, `.mslider.pan` and two `.mval` texts per track
  (`static/tracks.js:76-83`); `#insMixBox` "Level" and "Pan" (`static/index.html:401-410`).
- Picture: `analysed-1316x680.png`. Each track shows "0.0" and "C" under its sliders, four times.
  `inspector-1000x560.png` shows the Inspector beside them (its Level row is below the fold).
- Role model: not found for Melodyne and Auto-Align 2. Stands on the page alone.
- Gap: one control in two places, and a number under each slider that the slider already shows.
- Suggestion: remove `#insMixBox`, or the `.tctl` sliders in the narrow state. Show the `.mval`
  text only while the user drags or points at the slider (the tooltip of `#masterVol` already
  says "Drag (Option: fine)").

### 4. The Inspector says the role and the note three times

- Page: `#insRole` ("kick · C1 (36)", `static/index.html:385`); `#insRoleSel`
  (`static/index.html:389`); `input.pNote` and `input.pNoteNum` (the note as a name and as a number,
  `static/inspector.js:47`); the hint `#insRoleSrc` ("from the name", `static/index.html:390`).
- Picture: `inspector-1000x560.png`. "kick · C1 (36)" is directly above the Role and Note rows.
- Role model: Melodyne and Auto-Align 2: not found. Stands on the page alone.
- Gap: the same fact in a header line, a select, and two inputs. The hint "from the name" is a
  state that a small icon can show.
- Suggestion: remove `#insRole`. Keep one note input (the number, with the name in the tooltip).
  Show "from the name" as an icon next to Role.

### 5. Hit counts appear four times in the Inspector and the status bar

- Page: `.hgSensCount` ("3 hits", `static/histograms.js:159`); `.hgLoudInfo` ("3 hits · vel 20 at -40 dB
  · 127 at -6 dB · no cut · axis ...", `static/histograms.js:490`); `#insHitsRow` ("N detected · M
  edited", `static/index.html:396`); `#stReview` ("0 / 3", `static/index.html:437`).
- Picture: `inspector-1000x560.png`: "3 hits" at the top of Detection. The loudness line is below the
  fold at 1000x560 (read from the DOM: "3 hits · vel 20 at -40 dB · 127 at -6 dB · no cut · axis -42 to 0 dBFS").
- Role model: not found. Stands on the page alone.
- Gap: the same count in four forms. The loudness line repeats numbers that the histogram flags
  (20 and 127) and the two steppers `input.pVLo`, `input.pVHi` already show.
- Suggestion: keep `.hgSensCount`. Move the `.hgLoudInfo` text into the tooltip of the histogram.
  Keep one count in `#insHitsRow` (Advanced fold).

### 6. The status bar keeps finished states as text

- Page: `#progressText` ("analysis done" with the full bar, `static/analysis.js:218`); `#stDet`
  ("Built-in", `static/analysis.js:242`, `static/index.html:439`); `#stMsg` ("Analysis queued...",
  `static/analysis.js:188`); `#stReview` ("0 / 3").
- Picture: `analysed-1316x680.png`, bottom row: "0 / 3", "Built-in", a full bar, "analysis done".
- Role model: the plugin page shows state as an icon with the sentence in the tooltip
  (`.hstIcon`, `static/style.css:728-730`; #744). Melodyne and Auto-Align 2: progress display: not found.
- Gap: a finished job leaves a full bar and a sentence. "Built-in" is the normal detector and is
  shown all the time.
- Suggestion: after "done" show a check icon, then clear the bar. Show `#stDet` only when the
  detector is not the built-in one. `#stReview` shows only while doubtful hits are open.

### 7. The Export dialog has two ways to deliver and one note that says nothing

- Page: `#exDragMidi` and `#exDragSpikes` ("Drag MIDI preparing... 120 BPM", `static/index.html:240-241`)
  next to the Export button; `#exNotes` ("No file will be replaced.", `static/export.js:135`);
  `#exDest` (full path, `static/index.html:226`); the two radio groups under MIDI and Spikes.
- Picture: `export-1316x680.png`. Three headings, nine choices, a path, a note and two chips.
- Role model: the plugin page has one delivery bar (`#dlvBar`, `.dlvC`) and a tighter dialog
  (`static/style.css:523-541`, host only). Auto-Align 2: one render step, named. Melodyne: commit
  by menu (both from the first audit).
- Gap: drag chips and the Export button deliver the same files. The note shows when nothing is wrong.
- Suggestion: show `#exNotes` only when files will be replaced. Make the chips icon-only with the
  file count and the state ("preparing") as an icon. Show the path as a folder name, full path in
  the tooltip (it already is, `static/export.js:128`).

### 8. Settings has seven categories for seven small panes, and the hints repeat the controls

- Page: `#setCat-audio` ... `#setCat-agent` (`static/index.html:86-92`); `#setOutputNow` ("Plays on:
  the system default (opens at the next play)", `static/plugins.js:157`, `static/index.html:101`); the
  hint in `#setKeys` ("Pro Tools is the default set.", `static/index.html:104-109`).
- Picture: `settings-1316x680.png`. The Audio pane has one select and one line. 80 percent of the
  dialog is empty.
- Role model: not found for both. Stands on the page alone.
- Gap: the select already reads "System default", and the line says it again. Audio and "Audition
  and click" are both sound. "Pitches" belongs to the click.
- Suggestion: merge Audio, Audition and click, and Pitches into "Sound". Remove a visible hint
  that repeats its tooltip or its select. That makes 4 categories.

### 9. The toolbar mixes emoji, arrows and one text button

- Page: `#snapTgl` (emoji magnet), `#clickBtn` (emoji note), `#followBtn` (arrow), `#addTracksBtn`
  and `#exportAllBtn` (text arrows), `#zoomSel` (the word "Zoom" as its first option),
  `#feedbackBtn` (the only text button, `static/index.html:57`). The `.zoomBtns` pair exists
  twice with the select but is hidden in the standalone (`static/index.html:19`).
- Picture: `analysed-1316x680.png`, top bar: three icon styles in one row, and "Feedback" at the right.
- Role model: the plugin page uses one icon set for its states (#743, #744). Others: not found.
- Gap: the follow arrow `⇢` and the export arrow look alike. The Feedback button has a 120-character
  tooltip and is a function that the plugin page already removes (`hostAbsent("agent")`,
  `static/shell.js:290`).
- Suggestion: one SVG set for all toolbar icons (the Inspector and Audition buttons already use
  SVG). `#feedbackBtn` becomes an icon or moves to the Help menu. `#zoomSel` shows a magnifier
  icon instead of the word.

### 10. Tooltips of 100 characters and more sit on many small targets

- Page: `.thead` (119 characters, `static/tracks.js:72`); `.rowResize` and `.rowEdge` (82 characters
  each, one pair per track); `#followBtn`, `#stopBtn`, `#feedbackBtn`, `#zoomSel`, `#clickBtn`
  (111 to 120 characters each, cut at 120 in the read).
- Picture: not visible (tooltips). Read from the DOM at 1316x680: 27 visible targets of 15 kinds have
  a tooltip over 80 characters (23 targets at 1000x560, the same 15 kinds).
- Role model: the plugin page keeps its tooltips; its `.thead` tooltip is shorter (it drops "Drag:
  reorder" and the export entry, `static/tracks.js:72`).
- Gap: the owner rule puts the explanation in the tooltip, so the tooltip is the right place. But
  several tooltips repeat the menu path ("Transport > Follow Playhead ...") and a second sentence
  of keys.
- Suggestion: no layout change. Cut each tooltip of the 15 kinds to one sentence plus the key. Move the
  mode list of `#followBtn` ("smooth, page, off") to the Help page.

## Not found (do not fill)

- Melodyne and Auto-Align 2: window layout, tooltips and key routing, empty and busy states in ARA
  mode, progress display and cancel. The same gaps as in the first audit.

## Open questions for the coordinator

- Findings 3 and 5 remove a visible number. The owner may want the numbers for a mix check.
- Finding 8 renames Settings categories. Tests and help pages may name them (the helper
  `settings_cat` in `tests/e2e_app/app_support.py` takes the category id). Check before a ticket.
