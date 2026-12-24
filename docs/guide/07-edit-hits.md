# 7. Edit hits

The detector is right almost always. When it is not, you fix the hit list by hand: add a hit,
delete a hit, or move a hit by samples. Every edit is undoable, and the exports follow.

## Steps

1. Put the playhead where the hit is missing and press `H` for **Edit > Add Hit at Playhead**.
   The new hit sits on the playhead, on the selected track.
2. Select a hit and press Delete or Backspace for **Edit > Delete Hit**. Or right-click the hit.
3. Select a hit and press `Left` or `Right` for **Edit > Nudge Hit Earlier** and **Nudge Hit
   Later**. The step is the nudge value: the list **Edit > Nudge Value > 1 Sample** holds `1
   Sample`, `10 Samples`, `100 Samples`, `1 ms` and `10 ms`. One sample is the smallest step;
   the exports carry it. `Shift+Left` and `Shift+Right` nudge by ten times the nudge value.
4. Press `A` for **Hits > Audition Hit**: the selected hit plays on its track alone, from 30 ms
   before to 250 ms after the hit. This is how you check a nudge. `Shift+A` loops the hit
   until Escape or Space; with a range selected, `A` loops the range. When Audition on Tab is
   on (the ear button in the toolbar, or **Transport > Audition on Tab**, key `U`), Tab and
   the other keys that step to a hit play it too.
5. A hit that the rules keep but you do not want (or the other way round): select it and
   press `X` for **Hits > Toggle Hit Active**. The hit is deactivated or back. Your choice
   wins over the automatic rules and stays after a new analysis, a threshold change and a
   Learn change; the exports, MIDI, spikes and clicks follow it. A deactivated hit shows
   grey with a dashed line.
6. A hit and its track go together. A click on a hit selects the hit and the track of its row,
   as a click on the track name does, so the Inspector always shows the track of the hit
   and the Sensitivity you change is the one of that track. The steps to a hit (`Tab`, `N`,
   `D`, `Y` and the buttons of the review) do the same, and the row scrolls into view. A
   click never scrolls the rows. A click on an empty place keeps the selected track.
7. To work on several hits at once, hold `Shift` and drag a box over the spike lanes
   (the strip with the hit marks at the top of each track), or
   `Shift`+click single hits to add or remove them. The box can cover several tracks. Drag one
   hit of the set to move all of them by the same distance; Delete and the nudge keys also act
   on the whole set. Each of these is one undo step. A click without `Shift` ends the set.
8. Undo with **Edit > Undo** (`Cmd+Z`), redo with `Shift+Cmd+Z`. **Edit > Undo History…**
   (`Option+Cmd+Z`) lists the steps; a click goes back to that step.

Edits stay edits: Drum Spike never changes your audio. Export again after an edit and the DAW
gets the new files (chapter 5).

![A snare hit selected at the 5 ms zoom; the nudge value shows 1 Sample and the hit line sits one sample to the left of the first motion.](img/07-edit-hits.png)

Next: [velocity](08-velocity.md).
