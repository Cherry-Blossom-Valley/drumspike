//! The playback renderer (#640): an instance with the ARA playback renderer role plays the source audio of its
//! clips at their song position. The design is in `docs/design/daw-plugin/m640-render.md`.
//!
//! - **Mapping (ratio 1.0 only).** A clip starts in the song at `start_play` and in its source at `start_mod`.
//!   The source sample of song time `t` is `start_mod + (t - start_play)`. A clip whose song length differs from
//!   its source length plays 1:1 from its start up to the shorter length: there is no stretch algorithm.
//! - **Real-time safety.** The audio thread reads one table through [`Published`]: two atomic counters and a
//!   pointer, no lock, no allocation, no file read, no log. The control threads (the host's main thread, the
//!   reader thread) build a new table and swap it in; the old one is freed when the audio thread is outside
//!   `process`.
//! - **Audio.** [`SourceAudio`] holds the samples of one source in memory, made by the reader thread while it
//!   writes the cache file.
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

/// The samples of one audio source, one vector per channel (all of the same length).
#[derive(Debug, Default)]
pub struct SourceAudio {
    pub rate: f64,
    pub channels: Vec<Vec<f32>>,
}

impl SourceAudio {
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }
}

/// One clip: a playback region with the audio of its source. Times are seconds.
#[derive(Debug, Clone)]
pub struct Clip {
    pub start_play: f64,
    pub start_mod: f64,
    pub dur_mod: f64,
    pub dur_play: f64,
    pub audio: Arc<SourceAudio>,
}

/// The clips of one renderer instance.
#[derive(Debug, Default)]
pub struct Table {
    pub clips: Vec<Clip>,
}

/// The fault switch `DS_ARA_RENDER_FAULT` (read once at `activate`, off the audio thread): 1 = `silent` (the
/// renderer writes zeros), 2 = `shift` (every clip plays one sample late), 3 = `nearest` (#666: a source at another
/// rate is not converted; the renderer picks the nearest sample).
static FAULT: AtomicU32 = AtomicU32::new(0);

/// #666: the fault `nearest` is on (the table is built without the rate conversion).
pub fn fault_nearest() -> bool {
    FAULT.load(Ordering::Relaxed) == 3
}

/// #666: the source at the process rate `rate`: the same source when its rate is that rate, else a band-limited
/// conversion (see `resample.rs`). Allocates; runs on a control thread, never on the audio thread.
pub fn at_rate(a: &Arc<SourceAudio>, rate: f64) -> Arc<SourceAudio> {
    if !(rate.is_finite() && rate > 0.0) || (a.rate - rate).abs() < 1e-9 || !(a.rate.is_finite() && a.rate > 0.0) {
        return a.clone();
    }
    Arc::new(SourceAudio {
        rate,
        channels: a
            .channels
            .iter()
            .map(|c| crate::resample::convert(c, a.rate, rate))
            .collect(),
    })
}

/// Read the test switch. Called by `activate`, never by the audio thread.
pub fn read_switches() {
    let v = crate::test_switch("DS_ARA_RENDER_FAULT").unwrap_or_default();
    FAULT.store(
        match v.as_str() {
            "silent" => 1,
            "shift" => 2,
            "nearest" => 3,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

/// Add the samples of every clip that overlaps this block to `dst` (one output channel of `dst.len()` frames; the
/// caller cleared it). `pos_s` is the song position of the first frame in seconds, `rate` the process rate,
/// `channel` the output channel. A mono source goes to every output channel; a source with more channels gives
/// channel `c` to output channel `c` and nothing to a channel it does not have. Allocation free.
pub fn add_channel(table: &Table, rate: f64, pos_s: f64, channel: usize, dst: &mut [f32]) {
    let fault = FAULT.load(Ordering::Relaxed);
    if fault == 1 || !rate.is_finite() || rate <= 0.0 || !pos_s.is_finite() {
        return;
    }
    let shift: i64 = i64::from(fault == 2);
    let s0 = (pos_s * rate).round() as i64;
    let end = s0 + dst.len() as i64;
    for clip in &table.clips {
        let a = &clip.audio;
        let src_ch = if a.channels.len() == 1 {
            0
        } else if channel < a.channels.len() {
            channel
        } else {
            continue;
        };
        let data = &a.channels[src_ch];
        let cs = (clip.start_play * rate).round() as i64;
        let len = (clip.dur_mod.min(clip.dur_play) * rate).round() as i64;
        let lo = s0.max(cs);
        let hi = end.min(cs + len);
        if lo >= hi {
            continue;
        }
        let same_rate = (a.rate - rate).abs() < 1e-9;
        let off = (clip.start_mod * a.rate).round() as i64;
        for s in lo..hi {
            let j = if same_rate {
                off + (s - cs)
            } else {
                ((clip.start_mod + (s - cs) as f64 / rate) * a.rate).round() as i64
            } - shift;
            if j >= 0 && (j as usize) < data.len() {
                dst[(s - s0) as usize] += data[j as usize];
            }
        }
    }
}

/// One table that the audio thread reads and a control thread replaces.
///
/// `enter` counts the entries and exits of the audio thread: odd while it is inside [`Published::with`]. A
/// publisher swaps the pointer, then waits (off the audio thread) until the audio thread is outside, and only then
/// frees the old table. A publisher that waits more than 2 s leaks the old table rather than freeing it under
/// the audio thread. Publishers must be serialised by the caller.
pub struct Published {
    ptr: AtomicPtr<Table>,
    enter: AtomicU64,
}

impl Default for Published {
    fn default() -> Self {
        Self::new()
    }
}

impl Published {
    pub fn new() -> Self {
        Published {
            ptr: AtomicPtr::new(Box::into_raw(Box::default())),
            enter: AtomicU64::new(0),
        }
    }

    /// The audio thread: run `f` on the current table. Two atomic increments and a load, nothing else.
    pub fn with<R>(&self, f: impl FnOnce(&Table) -> R) -> R {
        self.enter.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the pointer is never null and a table that was swapped out is freed only after `enter`
        // showed the audio thread outside (see `publish`).
        let r = f(unsafe { &*self.ptr.load(Ordering::SeqCst) });
        self.enter.fetch_add(1, Ordering::SeqCst);
        r
    }

    /// A control thread: make `table` the current one and free the old one when it is safe.
    pub fn publish(&self, table: Table) {
        let old = self.ptr.swap(Box::into_raw(Box::new(table)), Ordering::SeqCst);
        let seen = self.enter.load(Ordering::SeqCst);
        if seen % 2 == 1 {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while self.enter.load(Ordering::SeqCst) == seen {
                if std::time::Instant::now() > until {
                    return; // leak: the audio thread may still read the old table
                }
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
        }
        // SAFETY: `old` came from `Box::into_raw` and no reader holds it any more.
        drop(unsafe { Box::from_raw(old) });
    }

    /// The number of clips of the current table (for tests and rows; a control thread).
    pub fn clip_count(&self) -> usize {
        self.with(|t| t.clips.len())
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        // SAFETY: exclusive access; the pointer came from `Box::into_raw`.
        drop(unsafe { Box::from_raw(*self.ptr.get_mut()) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(rate: f64, n: usize) -> Arc<SourceAudio> {
        // sample i holds i + 1, so a wrong index is a wrong value
        Arc::new(SourceAudio {
            rate,
            channels: vec![(0..n).map(|i| (i + 1) as f32).collect()],
        })
    }

    fn clip(a: &Arc<SourceAudio>, start_play: f64, start_mod: f64, dur_mod: f64, dur_play: f64) -> Clip {
        Clip {
            start_play,
            start_mod,
            dur_mod,
            dur_play,
            audio: a.clone(),
        }
    }

    /// Render `total` frames in blocks of `block`, from song position `from` seconds.
    fn render(table: &Table, rate: f64, from: f64, total: usize, block: usize, channel: usize) -> Vec<f32> {
        let mut out = vec![0f32; total];
        let mut done = 0;
        while done < total {
            let n = block.min(total - done);
            add_channel(
                table,
                rate,
                from + done as f64 / rate,
                channel,
                &mut out[done..done + n],
            );
            done += n;
        }
        out
    }

    #[test]
    fn a_clip_plays_its_source_at_its_song_position() {
        let a = audio(100.0, 1000);
        // source 2.0 s .. 3.0 s, placed at song 5.0 s
        let t = Table {
            clips: vec![clip(&a, 5.0, 2.0, 1.0, 1.0)],
        };
        let out = render(&t, 100.0, 4.0, 300, 7, 0);
        assert!(out[..100].iter().all(|v| *v == 0.0), "silence before the clip");
        assert_eq!(out[100], 201.0, "the first sample of the clip is source sample 200");
        assert_eq!(out[199], 300.0);
        assert!(out[200..].iter().all(|v| *v == 0.0), "silence after the clip");
    }

    #[test]
    fn the_blocking_does_not_change_the_output() {
        let a = audio(48_000.0, 48_000);
        let t = Table {
            clips: vec![clip(&a, 0.25, 0.1, 0.3, 0.3), clip(&a, 0.4, 0.5, 0.2, 0.2)],
        };
        let whole = render(&t, 48_000.0, 0.0, 24_000, 24_000, 0);
        for block in [1, 64, 480, 997] {
            assert_eq!(render(&t, 48_000.0, 0.0, 24_000, block, 0), whole, "block {block}");
        }
        assert!(whole.iter().any(|v| *v != 0.0));
    }

    #[test]
    fn overlapping_clips_are_summed() {
        let a = audio(100.0, 1000);
        let t = Table {
            clips: vec![clip(&a, 0.0, 0.0, 1.0, 1.0), clip(&a, 0.5, 1.0, 1.0, 1.0)],
        };
        let out = render(&t, 100.0, 0.0, 150, 50, 0);
        assert_eq!(out[10], 11.0);
        assert_eq!(out[60], 61.0 + 111.0);
    }

    #[test]
    fn a_stretched_clip_plays_one_to_one_up_to_the_shorter_length() {
        let a = audio(100.0, 1000);
        // 1.0 s of source in 0.5 s of song, and 0.5 s of source in 1.0 s of song
        let short_song = Table {
            clips: vec![clip(&a, 0.0, 0.0, 1.0, 0.5)],
        };
        let out = render(&short_song, 100.0, 0.0, 120, 120, 0);
        assert_eq!(out[49], 50.0);
        assert_eq!(out[50], 0.0);
        let short_source = Table {
            clips: vec![clip(&a, 0.0, 0.0, 0.5, 1.0)],
        };
        let out = render(&short_source, 100.0, 0.0, 120, 120, 0);
        assert_eq!(out[49], 50.0);
        assert_eq!(out[50], 0.0);
    }

    #[test]
    fn a_clip_ends_with_its_source() {
        let a = audio(100.0, 100);
        let t = Table {
            clips: vec![clip(&a, 0.0, 0.5, 2.0, 2.0)],
        };
        let out = render(&t, 100.0, 0.0, 100, 100, 0);
        assert_eq!(out[49], 100.0);
        assert_eq!(out[50], 0.0, "no source behind its last sample");
    }

    #[test]
    fn a_mono_source_goes_to_every_channel_and_a_stereo_source_by_channel() {
        let mono = audio(100.0, 100);
        let stereo = Arc::new(SourceAudio {
            rate: 100.0,
            channels: vec![vec![1.0; 100], vec![2.0; 100]],
        });
        let t = Table {
            clips: vec![clip(&mono, 0.0, 0.0, 0.5, 0.5)],
        };
        assert_eq!(render(&t, 100.0, 0.0, 10, 10, 1)[3], 4.0);
        let t = Table {
            clips: vec![clip(&stereo, 0.0, 0.0, 0.5, 0.5)],
        };
        assert_eq!(render(&t, 100.0, 0.0, 10, 10, 0)[3], 1.0);
        assert_eq!(render(&t, 100.0, 0.0, 10, 10, 1)[3], 2.0);
        assert_eq!(render(&t, 100.0, 0.0, 10, 10, 2)[3], 0.0, "no third channel");
    }

    #[test]
    fn a_source_at_another_rate_is_read_at_the_song_time() {
        let a = audio(200.0, 1000);
        let t = Table {
            clips: vec![clip(&a, 0.0, 1.0, 1.0, 1.0)],
        };
        let out = render(&t, 100.0, 0.0, 10, 10, 0);
        // song 0.03 s -> source 1.03 s -> sample 206 -> value 207
        assert_eq!(out[3], 207.0);
    }

    #[test]
    fn the_published_table_swaps_without_a_lock_on_the_reader() {
        let p = Published::new();
        assert_eq!(p.clip_count(), 0);
        let a = audio(100.0, 10);
        p.publish(Table {
            clips: vec![clip(&a, 0.0, 0.0, 0.1, 0.1)],
        });
        assert_eq!(p.clip_count(), 1);
        assert_eq!(Arc::strong_count(&a), 2, "the table holds the audio");
        p.publish(Table::default());
        assert_eq!(Arc::strong_count(&a), 1, "the old table was freed");
    }

    #[test]
    fn a_reader_that_runs_while_tables_are_swapped_sees_whole_tables() {
        let p = Arc::new(Published::new());
        let a = audio(100.0, 10);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (p, stop) = (p.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut seen = 0u64;
                while !stop.load(Ordering::SeqCst) {
                    let n = p.with(|t| {
                        let mut dst = [0f32; 4];
                        add_channel(t, 100.0, 0.0, 0, &mut dst);
                        t.clips.len()
                    });
                    assert!(n <= 3);
                    seen += 1;
                }
                seen
            })
        };
        for i in 0..2000 {
            p.publish(Table {
                clips: (0..i % 4).map(|_| clip(&a, 0.0, 0.0, 0.1, 0.1)).collect(),
            });
        }
        stop.store(true, Ordering::SeqCst);
        assert!(reader.join().unwrap() > 0);
    }
}
