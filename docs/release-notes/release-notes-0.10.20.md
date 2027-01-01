# Drum Spike 0.10.20

Changes since 0.10.19:

### Download

- A release is now one installer, `Drum-Spike_0.10.20.pkg`. It installs the app and, if you select them, the DAW plugin for Pro Tools (AAX), for VST3 hosts and for Logic (Audio Unit). The installer is signed and notarized by Apple. There is no disk image any more (#993, #1021).

### DAW plugin

- A clip plays from the first moment when the DAW starts playback directly after the session is loaded. Before, the clip could stay silent until the plugin had read its audio (#1018).
- The plugin answers the DAW's question for extra time before and after a clip, and it reports a change of the hits to the DAW with the correct content types (#1017).

### Documents

- The README, the guide and the help in the app describe the installer (#1021).
