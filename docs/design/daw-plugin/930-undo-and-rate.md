# #930: Follow after delete and undo, no old hits after a rate change

## Follow

When the DAW removes a file, the project removes its track, and each follower loses its leader.
The plugin keeps the pair (follower, leader) by the persistent IDs of the two files. When both files
are in the project again, after a restore or after an analysis round, the follower follows its leader
again. A follower that has another leader by then keeps it. A link that the service refuses (no audio
of the follower) waits for the next restore or round.

Limits:

- The pairs live in memory. They end when the document closes.
- Hits that the user placed on the follower while the leader was gone are replaced by the hits of
  the leader. The service keeps a backup of the events.
- A user who sets and then clears a leader while the old one is gone gets the old one back.

## A file with no result

Restore in parts: an earlier call can leave a file with no result. It has no track, so the next call
also merges when such a file is live, and keeps its name and settings. A destroyed file leaves this
memory, so the file that an undo makes takes its name again.

## A new sample rate

The notes are sample positions. At another rate they give wrong times, and a new scale is not exact
for all rate pairs. The plugin hides the notes (and the tempo that comes from them) and tells the host
that the content changed. The next good analysis of the new audio shows them again. A change back to
the old rate shows them at once. A save in this time keeps the rate of the notes, so a restore hides
them too and asks for a new analysis.
