# Reader locks (#933) and the audition instance (#934)

## Lock order

- Nobody joins a thread while a `worker` lock is held. Take the handle, release the lock, then join.
- Nobody takes a `worker` lock while an audio-file (`wav`) lock is held. A reader needs the `wav` lock to commit.
- A read in a join still counts as running (`joining`). The count rises under the `worker` lock.
- The folder scan asks `reader_running` first and takes the `wav` lock second. A read that ends between
  the two steps has its file in `wav`.

## Audition rule

- A renderer instance that holds the audio source of the hit claims the preview in its first block.
- Another instance claims it after it has processed 0.2 s of samples with the preview still free.
  Each instance counts its own samples, so more instances do not shorten the time.
- A preview with no claim is still dropped after 1 s.
- The audio thread uses atomics only: no lock, no allocation, no new clock call.

## Open points

- The audition now follows the mute and solo of the track that holds the source. If that track is muted
  (also by the solo of another track) and the host still processes it, the audition is silent.
- A host that processes one track far ahead can let an instance without the source pass 0.2 s first.
- A folder scan that starts after a cancelled read passed its own folder check leaves the temporary
  folder in place.
- Not checked in a DAW.
