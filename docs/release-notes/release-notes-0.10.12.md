# Drum Spike 0.10.12

Changes since 0.10.11:

### Analysis

- An analysis that starts again after a track left the session is faster, in the app and in the DAW plugin. The service keeps four slow results of the rules that look at more than one track, and uses them again when the audio, the hits and the settings they depend on are unchanged. With 9 tracks of 5 minutes, the analysis after the removal of the hi-hat track took about 8.7 seconds before and takes about 4 seconds now. The first analysis of a session takes as long as before. The hits are the same as before (#959).

### DAW plugin

- The empty plugin page names the action: "Put Drum Spike on a drum track." or "Add a clip to a Drum Spike track." The sentence sits in the middle of the panel, and the full explanation is its tooltip (#968).
