# Drum Spike 0.10.22

Changes since 0.10.21:

### DAW plugin

- An audio file that you drag from the plugin into the DAW now goes into the session of the DAW: into its folder `Audio Files`, or, when the session has none, into a folder `Drum Spike` inside the session folder. Before, the file stayed in the cache folder of the plugin, and the clip went offline in the DAW when that cache was removed (#1042).
- When the plugin finds no session folder, the file goes to `Music/Drum Spike/Dragged`. MIDI drags are unchanged.
- Audio spike clips that you dragged with an older version still point into the cache. Consolidate these clips in the DAW, or drag them again.
- The report of the plugin names each change of the transport state (#1037).

### Site

- The videos on the landing page have clear titles, a new order and a short text each (#1039).
