# Drum Spike 0.10.1

Changes since 0.10.0:

### Learn

- A Learn step (`K`, `Shift+K`, Forget) no longer removes hits when you changed a refine setting after the last analysis. Before, such a step could remove many hits of the track; Undo brought them back (#902).
- After Forget All, the hit list is the same as before the first Learn step (#902).

### Editing

- An edit of a set of hits on several tracks is all or nothing. When one track refuses the edit, no track changes, and the selection stays (#892).
