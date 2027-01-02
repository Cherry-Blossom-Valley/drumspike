# Drum Spike 0.10.23

Changes since 0.10.22:

### DAW plugin

- The plugin no longer stops the playback of the DAW by itself. Before, the playback stopped when the plugin loaded its tracks again while the DAW played (a new track, a finished analysis, a new name), and when the DAW played past the last drum clip. Now only your own command in the plugin stops or moves the DAW (#1050).
- At the end of the drum clips the playhead of the plugin waits while the DAW plays on.
- Logic Pro: a plugin that you put on a track of an open project gets the audio of the track at the next start of playback. The empty plugin window now says "Press Play once in Logic Pro" (#1050).
- The README of the plugin has the steps for a hand install of the Audio Unit (#1049). The installer is not affected.
