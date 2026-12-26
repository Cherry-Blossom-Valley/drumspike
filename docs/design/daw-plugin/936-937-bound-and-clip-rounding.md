# Prepared-file bound (#936) and clip rounding (#937)

- #936: the old bound was 2 GiB for all prepared files. A 12-row kit of 10 minutes at 96 kHz needs about 5.5 GB.
- The bound of one file stays 2 GiB. All files together: 16 GiB. The volume keeps 1 GiB free. See S8 in
  `m1c3-one-drag.md`.
- The estimate uses the bytes per sample of the source format, which the export writes.
- #937: playback and export now use one position for a source sample: `j + round((start_play - start_mod) * rate)`.
- Limit: when that offset is an exact half sample, the export (ties to even) puts two neighbour samples on one song
  sample. A hit there can be 1 sample from its audio. A change needs the export code in `crates/`.
