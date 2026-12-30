# Drum Spike 0.10.15

Changes since 0.10.14:

### DAW plugin

- The view of the plugin survives closing the plugin window. The zoom and the scroll position are the same when the window opens again (#983).
- The first analysis of a track no longer shows the text "The DAW changed the audio". The text appears only when the audio of a track changes after an analysis (#984).
- Two DAW processes that open the same document no longer write the plugin data of that document at the same time. The second process waits for the first (#935).

### Internal

- The AAX wrapper of the plugin build runs a plugin without optional extensions, and has optional extension points.
- A guard in the tests and before each push keeps material of a vendor SDK under NDA out of the repository.
