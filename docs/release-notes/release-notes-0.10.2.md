# Drum Spike 0.10.2

Changes since 0.10.1:

### Review

- A hit that you confirmed with `Y` keeps its confirmation when you change Sensitivity or run Re-analyze with Keep edited. Before, the hit stayed but the confirmation was lost (#913).

### Tracks

- A track rename while the hits load after an analysis no longer gives a page error (#893).

### DAW plugin

- The plugin tells the host a content change after each analysis, and for each audio modification and playback region when the hits change (#908).
- The plugin tells the host the progress of a store and a restore (#911).
