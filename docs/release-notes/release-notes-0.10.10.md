# Drum Spike 0.10.10

Changes since 0.10.9:

### Analysis

- The analysis of a large session is faster, in the app and in the DAW plugin. The rules that look at more than one track (bleed between the drums, flams, ghost notes) now work on two tracks at a time, and a session with tom close mics reads each audio file only once. A session of 30 tracks of 5 minutes took 92 seconds before and takes about 55 seconds now. The hits are the same as before (#959).

### DAW plugin

- A DAW that hands over the tracks one after the other gets the result sooner. The plugin waited 250 ms before each analysis; for this pattern it now waits 25 ms. A DAW that hands over many tracks at once still gets one analysis for all of them (#959).
- The plugin no longer keeps a list of recent projects, and it reads each new audio file one time less (#959).
