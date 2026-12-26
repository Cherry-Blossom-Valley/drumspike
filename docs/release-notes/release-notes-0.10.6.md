# Drum Spike 0.10.6

Changes since 0.10.5:

### DAW plugin

- The DAW no longer hangs when you close the session, or remove a file, while audio files still load after a restore (#933).
- The audition of a hit plays through the track that owns the hit. Before, it could play through another track, or stay silent when that track was muted (#934).
- A trimmed clip plays each hit on the sample where the export puts it. Before, the two could differ by 1 sample when the clip start fell between samples (#937).
- The export of a full kit of a long or high-rate session works. The limit of prepared files is now 2 GiB for each file and 16 GiB in total, and 1 GiB of the disk stays free (#936).
