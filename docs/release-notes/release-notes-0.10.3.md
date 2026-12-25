# Drum Spike 0.10.3

Changes since 0.10.2:

### Review

- A hit that you confirmed with `Y` keeps its confirmation when you run Analyze again, or Re-analyze without Keep edited. The confirmation goes to the nearest new hit within 20 ms (#918).

### DAW plugin

- Follow acts on every audio file of a track row. Before, only the first file took the hits of the leader. If one file fails, all files go back to their state before (#914).
- The leader list does not show files of the same track row (#914).
