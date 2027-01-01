# Drum Spike 0.10.21

Changes since 0.10.20:

### DAW plugin

- Pro Tools: while the DAW is stopped, the playhead of the plugin stays where you put it. Before, it went back after each move, so Tab stayed on the first hit and the zoom went to the start of the session (#1032).
- The notes that the plugin gives to the DAW are marked as adjusted by the user after you changed a hit. Before, they kept the mark of a detection result (#1031).
