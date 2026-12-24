# 9. Doubtful hits first

After the analysis, some hits are less sure than others: a quiet hit, a hit a rule added. The
review queue puts these in front of you, so you check the doubtful hits before you export.

The app gives every hit a confidence from 0 to 1. It comes from the level of the hit against
the median of its track: a hit as loud as the median gets 1, a hit 24 dB under the median
gets 0. A hit that you added or moved keeps confidence 1, and a hit that is grey does not
count. A hit under 0.5 is doubtful.

With Training Mode on (chapter 16), the queue also lists a hit whose placement is in doubt:
no steep edge at the stored position, a noisy or sloping line before the stroke, or onset
estimates that disagree.

## Steps

1. Press `D` for **Hits > Next Doubtful Hit**. The queue holds the doubtful hits of all
   tracks, lowest confidence first. The playhead jumps to the first one and the app selects
   it. The status line says which doubtful hit you are on, for example
   `doubtful hit 3 of 17`.
2. Press `Shift+D` for **Hits > Previous Doubtful Hit** to step back. With no doubtful hit
   left, the status line says `no more doubtful hits`.
3. Read the info line in the status bar at the bottom: the Doubt field says in plain words why the hit is
   doubtful, for example `18 dB softer than usual`. It shows the strongest reason first and at most two, for example
   `very soft hit, a ghost note` or `very close second stroke (flam)`. A hit that the level gate alone would have
   refused says what you hear: `very soft hit, a ghost note`, `quiet hit that sounds like a louder one` or
   `soft attack`. Hold the pointer over the field for the confidence, for example `confidence 0.25`. This tells
   you what to check.
4. Check the hit: press `A` for **Hits > Audition Hit**, and look at the attack in the lane
   (chapter 4). A doubtful hit that is a real hit stays as it is; one that is not, you delete
   with Delete, or nudge with `Left` and `Right` (chapter 7). Edit the hit and its
   confidence no longer matters: your edit decides.
5. Press `Y` to confirm and go to the next (**Confirm Doubtful Hit and Go to the Next**). The hit
   counts as reviewed and stays as it is.
6. When the queue is empty, the status line says `no doubtful hits`. Export as in chapter 5.

## With the mouse alone

A DAW can keep `D` and `Y` for itself. The review works with the mouse in the standalone app and in
the DAW plugin (the plugin is not in the download yet):

- The counter in the status bar, for example `0 / 18`, is a button. A click does what `D` does:
  it selects the next doubtful hit. Shift+click does what `Shift+D` does. Hold the pointer over it for
  the counts in plain words.
- While a doubtful hit that you did not confirm is selected, a small check button stands right of the
  counter. A click confirms the hit and goes to the next one, as `Y` does. One Undo takes the
  confirmation back. The check is hidden in every other state.
- In the DAW plugin (not in the download yet) the strip shows the reason after Velocity. If the whole text does not fit in the
  strip, the field is not shown, and the tooltip of the strip has the reason.

After a click, `D`, `Y` and Space still work: the click does not take the key focus from the lanes.

The review queue only points at hits. It never changes the detection, and a hit you do not
touch keeps its place in the exports.

![The review queue at a doubtful hit: the playhead on the hit, the Doubt field in the info line says in plain words why the hit is doubtful.](img/09-doubtful-hits.png)

Next: [bleed and the hard cases](10-bleed.md).
