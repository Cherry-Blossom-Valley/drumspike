# Prepared-file bound (#936) and clip rounding (#937)

- #936: the old bound was 2 GiB for all prepared files. A 12-row kit of 10 minutes at 96 kHz needs about 5.5 GB.
- The bound of one file stays 2 GiB. All files together: 16 GiB. The volume keeps 1 GiB free. See S8 in
  `m1c3-one-drag.md`.
- The estimate uses the bytes per sample of the source format, which the export writes.
- #937: playback and export now use one position for a source sample: `j + round((start_play - start_mod) * rate)`.
- #939: the export takes the same shift (`export_song::on_samples`), also for an exact half sample offset. It
  applies to regions that are not stretched, at the rate of the source file. Open: when the host runs at another rate
  than the source, playback counts the shift at the host rate, and the two can differ by less than one sample.
