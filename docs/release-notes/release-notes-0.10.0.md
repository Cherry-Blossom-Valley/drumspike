# Drum Spike 0.10.0

Changes since 0.9.35:

### Macs

- The release is for Apple silicon (M1 and later) only. On an Intel Mac, 0.9.35 is the last version (#881).

### A calmer window

- The toolbar has one set of icons, and finished states show as icons (#760, #762).
- The info line is in the status bar at the bottom. It is empty while no hit is selected (#762).
- The Inspector is slimmer and states each fact once. Rare settings are in one closed fold, Advanced (#699, #758).
- Settings has four categories: Sound, Keyboard, View, and Detector plug-ins and agent (#760).
- With no project open, the window shows only the start screen (#759).
- A click on a hit also selects its track (#838).

### Review of doubtful hits

- `Y` confirms the selected doubtful hit and goes to the next one. One Undo takes the confirmation back, and the confirmation stays with the hit (#697, #706, #713).
- The review also works with the mouse alone: the counter in the status bar goes to the next doubtful hit, and the check button next to it confirms (#828).
- The info line says in plain words why a hit is doubtful, for example `very soft hit, a ghost note`. The confidence is in the tooltip (#821).

### Editing

- Hold Shift and drag a box over the spike lanes, or Shift+click hits, to select a set of hits on one or more tracks (#698).
- Drag one hit of the set to move all of them. Delete and the nudge keys act on the whole set. Each is one undo step (#698, #716).

### MIDI

- A tom track with a number in its name gets its own default MIDI note, so numbered toms no longer share one note. A note that you set or that a project holds does not change (#796).
- A MIDI export states the error in samples that a DAW which plays the tempo values written in the file would see, when it is over half a sample (#776).
