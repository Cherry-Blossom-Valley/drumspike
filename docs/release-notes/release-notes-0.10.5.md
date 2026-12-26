# Drum Spike 0.10.5

Changes since 0.10.4:

### DAW plugin

- A track that follows another track follows it again after you delete the leader file in the DAW and undo the delete (#930).
- After a sample-rate change of a file, the plugin hides its hits until the new detection is done. Before, the hits showed at wrong times (#930).
- A restore in more than one step keeps Follow, the Learn rule copies, and the name and settings of a file with no result (#927, #930).
- A file with no result gets its name back after delete and undo (#930).
- The AAX build clears every transport value on each block when the host gives none (#927).
