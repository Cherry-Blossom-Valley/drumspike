# Drum Spike 0.10.4

Changes since 0.10.3:

### Projects

- An answer that arrives late, after you opened another project, no longer changes that project. Before, Re-analyze Selection during a project switch put the hits of the old project into a track of the same name (#921).
- A project close or a track removal while the hits load after an analysis no longer gives a page error (#921).

### DAW plugin

- A restore that gives a track another name keeps Follow and the Learn rule copies on the right track (#922).
- A file with no result yet keeps its settings when the session is stored again (#922).
- The AAX build reads the transport state of the host correctly (#923).
