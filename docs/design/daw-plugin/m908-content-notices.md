# #908: the content notices of the source, the audio modification and the playback region

## Finding

`role-model-ara-host-2026-12.md` compared Drum Spike with Melodyne in the ARA test host. After an analysis that the host asked
for, Drum Spike sent the progress and no content notice. It never sent a notice for a modification or a region. The ARA
interface says that a host waits for `notifyAudioSourceContentChanged`, and that the progress notice must not start the read.

## Rules

- The first result of a source is told, asked or not. A failed analysis of a source without a result, or of new audio, is told
  too, because the completion state is part of the content.
- When the source notice goes out for changed hits, the plugin then sends `notifyAudioModificationContentChanged` for each live
  modification of the source and `notifyPlaybackRegionContentChanged` for each of their regions. The flag is
  `kARAContentUpdateSignalScopeRemainsUnchanged`, the range is null. All calls are made inside `notifyModelUpdates`.
- A source notice for a failure, or for a change of settings or document data alone, is not followed by these two: the hits are the same.
- A modification in the undo history (deactivated) gets no notice.
- A change that the host made itself (a restore, `updateAudioSourceContent`) sends no notice for that call. The round that
  analyses new audio tells the changed hits, as before.
- Each call is made only when the host's interface struct reaches it. The region call came with ARA 2.0.

## How it is checked

The stages `content-notice-analysis`, `content-notice-edit` and `content-notice-restore` of `check.py` count the notices in the
plugin's own test host. Each has a fault run (`DS_ARA_CONTENT_FAULT`): `no-first-notice`, `no-edit-objects`, `notify-restore`.
A unit test covers a host struct that ends before the region call. The stage `doc-rounds` now expects a notice for a source
that the second request added, because this is its first result.
