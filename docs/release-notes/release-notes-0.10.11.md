# Drum Spike 0.10.11

Changes since 0.10.10:

### Analysis

- An analysis that starts again on a track with unchanged audio and unchanged settings keeps the detection of that track, in the app and in the DAW plugin. Only the rules that look at more than one track run again. A DAW that hands over 8 tracks of 5 minutes one after the other took 45 to 52 seconds before and takes 32 to 36 seconds now. The hits are the same as before (#959).

### DAW plugin

- The page no longer shows "Waveform build failed" after the DAW removed every track of the plugin and added them again. The text came from a load that a newer load had replaced; the lanes were correct (#965).
