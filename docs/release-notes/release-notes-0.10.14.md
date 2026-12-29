# Drum Spike 0.10.14

Changes since 0.10.13:

### Analysis

- An analysis that starts again after a track left the session is faster again, in the app and in the DAW plugin. The service also keeps what the flam rule measures, and uses it again when the audio, the hits and the settings are unchanged. With 9 tracks of 5 minutes, the analysis after the removal of the hi-hat track took about 3.9 seconds before and takes about 1.8 seconds now. The first analysis of a session takes as long as before. The hits are the same as before (#959).
