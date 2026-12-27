# Drum Spike 0.10.8

Changes since 0.10.7:

### Export

- A clip that starts between two samples exports every hit on the sample that the plugin plays. Before, some hits of such a clip were 1 sample away (#939).

### DAW plugin

- A restored track stays known while the plugin repairs it. Before, the page could get "unknown track" for a moment, and an edit in that moment could be lost (#947).
