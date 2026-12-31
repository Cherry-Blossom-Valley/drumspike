# Drum Spike 0.10.16

Changes since 0.10.15:

### DAW plugin

- The plugin works on stereo tracks. A host can set the main input and output to mono or to stereo; the default stays mono (#989).
- The audio of a stereo track goes through the plugin unchanged, also when the host processes in place (#994).

### Internal

- The plugin gate has stages for a stereo source and for a stereo port, with fault stages (#994).
