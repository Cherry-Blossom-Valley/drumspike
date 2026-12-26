# 943: the smallest editor window

The editor allows 320 x 240. The page is now made for that size, so the minimum stays.

Audit: `tests/e2e_app/test_host_small_window.py` at 320 x 240, 480 x 300 and 640 x 360. `audit()` skips an element
that is clipped or covered and accepts an ellipsis with a tooltip. `reach()` in `layout_audit.py` closes that gap.

Found: cut status bar texts (the two notes, the message, the job text), controls pushed out or covered (velocity
field, Retry, Retry all, Cancel, the first-open icon) and drag tiles outside the Export dialog.

Changes, plugin mode only:

- Up to 700 px wide the status bar wraps. A text that does not fit goes to the next row. A running job has its own.
  The layout audit drops its one-row rule for the status bar there.
- The document line and the "outside every clip" note are an icon. The sentence is the tooltip and stays in the page
  for a screen reader.
- The Export dialog buttons wrap.
- Up to 480 px wide the track headers are 150 px wide, so the lanes keep room.
- Under 260 px high the drag handle of a row stands at the right, beside the name and the Retry button.

The status bar grows when it wraps, so the lanes get lower. Their top does not move.
