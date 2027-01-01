//! The playback renderer (#640): an instance with the ARA playback renderer role plays the source audio of its
//! clips at their song position. The design is in `docs/design/daw-plugin/m640-render.md`.
//!
//! - **Mapping (ratio 1.0 only).** A clip starts in the song at `start_play` and in its source at `start_mod`.
//!   Source sample `j` plays at song sample `j + round((start_play - start_mod) * rate)`, the sample where the export
//!   puts a hit at `j` (#937, #939).
//!   A clip whose song length differs from its source length plays 1:1 from its start up to the shorter length:
//!   there is no stretch algorithm.
//! - **Real-time safety.** The audio thread reads one table through [`Published`]: two atomic counters and a
//!   pointer, no lock, no allocation, no file read, no log. The control threads (the host's main thread, the
//!   reader thread) build a new table and swap it in; the old one is freed when the audio thread is outside
//!   `process`.
//! - **Audio not read yet (#1018).** `activate` waits for it, bounded ([`WaitBudget`], [`wait_end`]).
//! - **Audio.** [`SourceAudio`] holds the samples of one source in memory, made by the reader thread while it
//!   writes the cache file.
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    /// #934: the keys of the audio sources whose regions the host added to the instance (with or without audio).
    pub sources: Vec<u64>,
}

// ---- #1018: `activate` waits, bounded, for the reads of its clips' audio (main thread, never the audio thread)

/// The pause between two looks at the reads.
pub const WAIT_POLL: Duration = Duration::from_millis(2);
/// The wait ends when no read has moved for this long: a host that does not answer must not hold its main thread.
pub const WAIT_STALL: Duration = Duration::from_millis(500);
/// The longest one `activate` waits, with reads that move.
pub const WAIT_CAP: Duration = Duration::from_secs(2);
/// The longest all instances of the process wait together in one load burst (many tracks activate one after another).
pub const WAIT_BUDGET: Duration = Duration::from_secs(3);
/// The budget is whole again after this long without a wait.
pub const WAIT_REFILL: Duration = Duration::from_secs(10);

/// Why a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitEnd {
    /// No read is pending any more.
    Done,
    /// No read moved for [`WAIT_STALL`].
    Stall,
    /// [`WAIT_CAP`] is reached.
    Cap,
    /// The rest of the shared [`WAIT_BUDGET`] is used up.
    Budget,
}

impl WaitEnd {
    pub fn name(self) -> &'static str {
        match self {
            WaitEnd::Done => "done",
            WaitEnd::Stall => "stall",
            WaitEnd::Cap => "cap",
            WaitEnd::Budget => "budget",
        }
    }
}

/// Whether a wait ends now. `pending` reads are left, `elapsed` since the start, `still` since a read last moved,
/// `allowance` is what the shared budget had left at the start.
pub fn wait_end(pending: usize, elapsed: Duration, still: Duration, allowance: Duration) -> Option<WaitEnd> {
    if pending == 0 {
        Some(WaitEnd::Done)
    } else if elapsed >= allowance.min(WAIT_CAP) {
        Some(if allowance < WAIT_CAP {
            WaitEnd::Budget
        } else {
            WaitEnd::Cap
        })
    } else if still >= WAIT_STALL {
        Some(WaitEnd::Stall)
    } else {
        None
    }
}

/// The waiting the process has done in the current load burst.
#[derive(Debug)]
pub struct WaitBudget {
    spent: Duration,
    last_end: Option<Instant>,
}

impl WaitBudget {
    pub const fn new() -> WaitBudget {
        WaitBudget {
            spent: Duration::ZERO,
            last_end: None,
        }
    }

    /// What a wait that starts at `now` may still use.
    pub fn allowance(&mut self, now: Instant) -> Duration {
        if self
            .last_end
            .is_some_and(|t| now.saturating_duration_since(t) >= WAIT_REFILL)
        {
            self.spent = Duration::ZERO;
        }
        WAIT_BUDGET.saturating_sub(self.spent)
    }

    /// A wait of `waited` ended at `now`. A wait of no time is not counted: it must not delay the refill.
    pub fn charge(&mut self, waited: Duration, now: Instant) {
        if !waited.is_zero() {
            self.spent += waited;
            self.last_end = Some(now);
        }
    }
}

impl Default for WaitBudget {
    fn default() -> WaitBudget {
        WaitBudget::new()
    }
}

/// #1018: the fault `no-wait` is on (`activate` does not wait for the reads).
pub fn fault_no_wait() -> bool {
    FAULT.load(Ordering::Relaxed) == 4
}

/// The fault switch `DS_ARA_RENDER_FAULT` (read once at `activate`, off the audio thread): 1 = `silent` (the
/// renderer writes zeros), 2 = `shift` (every clip plays one sample late), 3 = `nearest` (#666: a source at another
/// rate is not converted; the renderer picks the nearest sample), 4 = `no-wait` (#1018: `activate` does not wait for
/// the reads).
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
    read_audition_switch();
    FAULT.store(
        match v.as_str() {
            "silent" => 1,
            "shift" => 2,
            "nearest" => 3,
            "no-wait" => 4,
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
    add_channel_gain(table, rate, pos_s, channel, dst, 1.0);
}

/// [`add_channel`] with a gain on the added samples (the preview voice, #740). A gain of 1.0 adds the samples as they are.
pub fn add_channel_gain(table: &Table, rate: f64, pos_s: f64, channel: usize, dst: &mut [f32], gain: f32) {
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
        // #937: the export's own terms. The clip holds the source samples `j` with `start_mod <= j / rate <
        // start_mod + len`, and each plays at `j + d`
        let d = ((clip.start_play - clip.start_mod) * rate).round_ties_even() as i64;
        let first = first_at(clip.start_mod, rate);
        let past = first_at(clip.start_mod + clip.dur_mod.min(clip.dur_play), rate);
        let lo = s0.max(first.saturating_add(d));
        let hi = end.min(past.saturating_add(d));
        if lo >= hi {
            continue;
        }
        let same_rate = (a.rate - rate).abs() < 1e-9;
        for s in lo..hi {
            let j = if same_rate {
                s - d
            } else {
                ((s - d) as f64 / rate * a.rate).round() as i64
            } - shift;
            if j >= 0 && (j as usize) < data.len() {
                dst[(s - s0) as usize] += data[j as usize] * gain;
            }
        }
    }
}

/// The first sample `j` with `j / rate >= t` (the comparison of the export, so that `t` on a sample is that sample).
fn first_at(t: f64, rate: f64) -> i64 {
    let j = (t * rate).ceil() as i64;
    if (j.saturating_sub(1)) as f64 / rate >= t {
        j - 1
    } else {
        j
    }
}

// ---------------------------------------------------------------- the preview voice (#740)

/// The preview voice: one hit window of one source, played once through the output while the host does not play
/// (audition, as in Melodyne). It is one more voice next to the clips: a table of one clip with its own start (the first
/// frame is played frame 0), its end (`len`) and its gain. A new preview replaces the one that plays; the host playing
/// ends it. The audio thread reads atomics and the table through [`Published`]: no lock, no allocation.
///
/// Several plugin instances may call `process` (a renderer per DAW track). The preview goes to an instance that holds the
/// audio source of the hit (#934): the sound then goes through the fader, inserts, mute and solo of its own track. An
/// instance without that source claims it only after it has processed [`PREVIEW_FALLBACK_S`] of samples with the preview
/// still free. The claim is in `claimed_by`; the others stay silent. A preview that no instance claims within
/// [`PREVIEW_CLAIM_US`] is dropped, so it does not play late when a host starts to process much later.
pub struct Preview {
    table: Published,
    active: std::sync::atomic::AtomicBool,
    claimed_by: AtomicU64,
    /// #934: the key of the source of the hit, and the number of the preview (1 for the first).
    source: AtomicU64,
    number: AtomicU64,
    played: AtomicU64,
    len: AtomicU64,
    gain_bits: AtomicU32,
    expires_us: AtomicU64,
    /// Serialises the control threads that start or stop a preview.
    control: std::sync::Mutex<()>,
}

/// How long a new preview waits for an instance that processes (microseconds).
pub const PREVIEW_CLAIM_US: u64 = 1_000_000;

/// #934: how long (seconds of samples that an instance processes) an instance without the source of the hit leaves a new
/// preview to the instance that holds it.
pub const PREVIEW_FALLBACK_S: f64 = 0.2;

/// #934: how long one instance has left the preview `number` to another one (its own audio thread writes it).
#[derive(Debug, Default)]
pub struct ClaimWait {
    number: AtomicU64,
    frames: AtomicU64,
}

/// #934: what the instance brings to the claim of a preview: its own table and its own wait.
#[derive(Clone, Copy)]
pub struct Listener<'a> {
    pub table: &'a Published,
    pub wait: &'a ClaimWait,
}

static PREVIEW: std::sync::OnceLock<Preview> = std::sync::OnceLock::new();
/// `DS_ARA_AUDITION_FAULT`: 1 = `no-voice` (a request is answered but no voice starts), 2 = `mix-while-playing`
/// (the voice is not ended and not refused while the host plays).
static AUDITION_FAULT: AtomicU32 = AtomicU32::new(0);

/// The preview of the process (a control thread makes it; the audio thread only reads it once it exists).
pub fn preview() -> &'static Preview {
    PREVIEW.get_or_init(Preview::new)
}

/// The preview if a request made it; the audio thread never makes it (the make allocates).
pub fn preview_if_made() -> Option<&'static Preview> {
    PREVIEW.get()
}

/// Read the test switch of the preview. Called by `activate` and by the request, never by the audio thread.
pub fn read_audition_switch() {
    let v = crate::test_switch("DS_ARA_AUDITION_FAULT").unwrap_or_default();
    AUDITION_FAULT.store(
        match v.as_str() {
            "no-voice" => 1,
            "mix-while-playing" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

/// The fault run `mix-while-playing`: a request is not refused while the host plays.
pub fn audition_fault_mixes() -> bool {
    AUDITION_FAULT.load(Ordering::Relaxed) == 2
}

/// A window `[start_s, end_s)` of a source in source seconds, cut out sample by sample (the first frame of the preview is
/// the source sample `round(start_s * rate)`), at the rate `rate` of the process. `None` when the window holds no sample.
/// Allocates; a control thread only.
pub fn preview_audio(a: &Arc<SourceAudio>, start_s: f64, end_s: f64, rate: f64) -> Option<Arc<SourceAudio>> {
    if !(start_s.is_finite() && end_s.is_finite() && a.rate.is_finite() && a.rate > 0.0 && end_s > start_s) {
        return None;
    }
    let n = a.frames() as i64;
    let i0 = ((start_s.max(0.0) * a.rate).round() as i64).clamp(0, n);
    let i1 = ((end_s * a.rate).round() as i64).clamp(0, n);
    if i1 <= i0 {
        return None;
    }
    let cut = Arc::new(SourceAudio {
        rate: a.rate,
        channels: a
            .channels
            .iter()
            .map(|c| c[i0 as usize..i1 as usize].to_vec())
            .collect(),
    });
    Some(at_rate(&cut, rate))
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            table: Published::new(),
            active: std::sync::atomic::AtomicBool::new(false),
            claimed_by: AtomicU64::new(0),
            source: AtomicU64::new(0),
            number: AtomicU64::new(0),
            played: AtomicU64::new(0),
            len: AtomicU64::new(0),
            gain_bits: AtomicU32::new(1.0f32.to_bits()),
            expires_us: AtomicU64::new(0),
            control: std::sync::Mutex::new(()),
        }
    }

    /// Start a preview of `audio` (already at the process rate) with `gain`; it replaces the one that plays. The caller is
    /// a control thread. `now_us` is the time of the request ([`crate::transport::now_us`]), `source` the key of the source
    /// of the audio (see [`Table::sources`]).
    pub fn start(&self, audio: Arc<SourceAudio>, gain: f32, now_us: u64, source: u64) {
        let _one = self.control.lock().unwrap_or_else(|e| e.into_inner());
        self.active.store(false, Ordering::SeqCst);
        let len = audio.frames() as u64;
        let dur = len as f64 / audio.rate;
        self.table.publish(Table {
            clips: vec![Clip {
                start_play: 0.0,
                start_mod: 0.0,
                dur_mod: dur,
                dur_play: dur,
                audio,
            }],
            sources: Vec::new(),
        });
        self.source.store(source, Ordering::SeqCst);
        self.number.fetch_add(1, Ordering::SeqCst);
        self.len.store(len, Ordering::SeqCst);
        self.played.store(0, Ordering::SeqCst);
        self.gain_bits.store(gain.to_bits(), Ordering::SeqCst);
        self.claimed_by.store(0, Ordering::SeqCst);
        self.expires_us
            .store(now_us.saturating_add(PREVIEW_CLAIM_US), Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);
    }

    /// End the preview that plays (the page asked, or the host plays). The caller is a control thread.
    pub fn stop(&self) {
        let _one = self.control.lock().unwrap_or_else(|e| e.into_inner());
        self.active.store(false, Ordering::SeqCst);
    }

    /// A preview plays or waits for its instance.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// The frames of the preview played so far.
    pub fn played(&self) -> u64 {
        self.played.load(Ordering::SeqCst)
    }

    /// The audio thread, once per block before the channels: does instance `id` play the preview in this block? Ends the
    /// preview when the host plays (unless the fault run mixes it), drops one that nobody claimed in time, and lets the
    /// instance claim a new one: at once when it holds the source of the hit, else after [`PREVIEW_FALLBACK_S`] of its own
    /// blocks (`frames` at `rate`). Atomics only.
    pub fn begin_block(
        &self,
        id: u64,
        now_us: u64,
        daw_plays: bool,
        own: Listener<'_>,
        frames: usize,
        rate: f64,
    ) -> bool {
        if !self.active.load(Ordering::SeqCst) {
            return false;
        }
        if daw_plays && AUDITION_FAULT.load(Ordering::Relaxed) != 2 {
            self.active.store(false, Ordering::SeqCst);
            return false;
        }
        let by = self.claimed_by.load(Ordering::SeqCst);
        if by == 0 {
            if now_us > self.expires_us.load(Ordering::SeqCst) {
                self.active.store(false, Ordering::SeqCst);
                return false;
            }
            let source = self.source.load(Ordering::SeqCst);
            if !own.table.with(|t| t.sources.contains(&source)) {
                let number = self.number.load(Ordering::SeqCst);
                if own.wait.number.swap(number, Ordering::SeqCst) != number {
                    own.wait.frames.store(0, Ordering::SeqCst);
                }
                let waited = own.wait.frames.fetch_add(frames as u64, Ordering::SeqCst);
                if (waited as f64) < PREVIEW_FALLBACK_S * rate {
                    return false;
                }
            }
            return self
                .claimed_by
                .compare_exchange(0, id, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok();
        }
        by == id
    }

    /// The audio thread, once per channel of a block for which [`Preview::begin_block`] answered true: add the next
    /// samples of the preview to `dst`.
    pub fn add_channel(&self, rate: f64, channel: usize, dst: &mut [f32]) {
        let played = self.played.load(Ordering::SeqCst);
        let gain = f32::from_bits(self.gain_bits.load(Ordering::SeqCst));
        self.table
            .with(|t| add_channel_gain(t, rate, played as f64 / rate, channel, dst, gain));
    }

    /// The audio thread, once after the channels of a block that played the preview: move on by `frames`; the preview ends
    /// after its last frame.
    pub fn end_block(&self, frames: usize) {
        let played = self.played.fetch_add(frames as u64, Ordering::SeqCst) + frames as u64;
        if played >= self.len.load(Ordering::SeqCst) {
            self.active.store(false, Ordering::SeqCst);
        }
    }
}

impl Default for Preview {
    fn default() -> Self {
        Self::new()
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
            sources: Vec::new(),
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
            sources: Vec::new(),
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
            sources: Vec::new(),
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
            sources: Vec::new(),
            clips: vec![clip(&a, 0.0, 0.0, 1.0, 0.5)],
        };
        let out = render(&short_song, 100.0, 0.0, 120, 120, 0);
        assert_eq!(out[49], 50.0);
        assert_eq!(out[50], 0.0);
        let short_source = Table {
            sources: Vec::new(),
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
            sources: Vec::new(),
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
            sources: Vec::new(),
            clips: vec![clip(&mono, 0.0, 0.0, 0.5, 0.5)],
        };
        assert_eq!(render(&t, 100.0, 0.0, 10, 10, 1)[3], 4.0);
        let t = Table {
            sources: Vec::new(),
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
            sources: Vec::new(),
            clips: vec![clip(&a, 0.0, 1.0, 1.0, 1.0)],
        };
        let out = render(&t, 100.0, 0.0, 10, 10, 0);
        // song 0.03 s -> source 1.03 s -> sample 206 -> value 207
        assert_eq!(out[3], 207.0);
    }

    /// #937: for clip starts between samples, the sample where the export puts a hit (`to_song`, then the rounding of the
    /// spike writers, ties to even) is the sample where the clip plays that hit.
    #[test]
    fn a_hit_plays_on_the_sample_the_export_puts_it_on() {
        use drumspike_app::export_song::{on_samples, to_song, SongRegion};
        const LEN: usize = 40;
        let fracs = [0.0, 0.1, 0.25, 0.3, 0.49, 0.5, 0.51, 0.7, 0.75, 0.9];
        // #939: an exact half sample offset (`ties`) holds too, the export takes the playback shift
        let (mut cases, mut differ, mut ties) = (0u64, 0u64, 0u64);
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let a = audio(rate, 1200);
            for song in [0.0, 1.0, 777.0, 480_000.0, 28_800_007.0] {
                for src in [0.0, 1.0, 333.0, 1000.0] {
                    for (f, g) in fracs.iter().flat_map(|f| fracs.iter().map(move |g| (*f, *g))) {
                        let (sp, sm) = ((song + f) / rate, (src + g) / rate);
                        let dur = (LEN as f64 + 0.4) / rate;
                        let t = Table {
                            sources: Vec::new(),
                            clips: vec![clip(&a, sp, sm, dur, dur)],
                        };
                        let base = (song as i64 - 2).max(0);
                        let out = render(&t, rate, base as f64 / rate, LEN + 8, LEN + 8, 0);
                        let region = SongRegion {
                            start_mod: sm,
                            dur_mod: dur,
                            start_play: sp,
                            dur_play: dur,
                        };
                        let regions = on_samples(&[region], rate as u32);
                        for n in src as usize..src as usize + LEN + 3 {
                            let hit = [serde_json::json!({"t": n as f64 / rate})];
                            let Some(s) = to_song(&hit, &regions).0.first().and_then(|e| e["t"].as_f64()) else {
                                continue; // not in the region: the export leaves it out
                            };
                            let at = (s * rate).round_ties_even() as i64 - base;
                            let v = Some(&(n as f32 + 1.0));
                            cases += 1;
                            ties += u64::from(((f - g).abs() - 0.5).abs() < 1e-9);
                            differ += u64::from(out.get(at as usize) != v);
                        }
                    }
                }
            }
        }
        assert!(cases > 100_000 && ties > 0, "{cases} {ties}");
        assert_eq!(
            differ, 0,
            "{differ} of {cases} hits play on another sample than the export says"
        );
    }

    #[test]
    fn the_published_table_swaps_without_a_lock_on_the_reader() {
        let p = Published::new();
        assert_eq!(p.clip_count(), 0);
        let a = audio(100.0, 10);
        p.publish(Table {
            sources: Vec::new(),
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
                sources: Vec::new(),
                clips: (0..i % 4).map(|_| clip(&a, 0.0, 0.0, 0.1, 0.1)).collect(),
            });
        }
        stop.store(true, Ordering::SeqCst);
        assert!(reader.join().unwrap() > 0);
    }

    /// An instance for a preview: the table of its sources and its wait.
    #[derive(Default)]
    struct Instance {
        table: Published,
        wait: ClaimWait,
    }

    impl Instance {
        fn holding(source: u64) -> Self {
            let i = Instance::default();
            i.table.publish(Table {
                clips: Vec::new(),
                sources: vec![source],
            });
            i
        }

        fn block(&self, pv: &Preview, id: u64, now_us: u64, frames: usize, daw_plays: bool) -> bool {
            let own = Listener {
                table: &self.table,
                wait: &self.wait,
            };
            pv.begin_block(id, now_us, daw_plays, own, frames, 1000.0)
        }
    }

    #[test]
    fn the_instance_with_the_source_of_the_hit_claims_at_once() {
        let a = audio(100.0, 1000);
        let pv = Preview::new();
        let (other, owner) = (Instance::holding(11), Instance::holding(22));
        pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 1.0, 0, 22);
        // the other instance processes first
        assert!(!other.block(&pv, 1, 0, 64, false), "not before the fallback time");
        assert!(owner.block(&pv, 2, 0, 64, false), "the owner claims in its first block");
        assert!(!other.block(&pv, 1, 0, 1000, false), "claimed: the other stays silent");
    }

    #[test]
    fn an_instance_without_the_source_claims_after_the_fallback_time() {
        let a = audio(100.0, 1000);
        let pv = Preview::new();
        let other = Instance::holding(11);
        // 0.2 s at 1000 Hz: the first 200 frames leave the preview free
        for _ in 0..2 {
            pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 1.0, 0, 22);
            assert!(!other.block(&pv, 1, 0, 100, false));
            assert!(!other.block(&pv, 1, 0, 100, false));
            assert!(
                other.block(&pv, 1, 0, 100, false),
                "nobody with the source: it claims (each preview counts anew)"
            );
        }
    }

    /// #740: the blocks of one instance `id` while the host stops: what the preview adds, block by block.
    fn play_preview(pv: &Preview, id: u64, rate: f64, blocks: usize, block: usize, daw_plays: bool) -> Vec<f32> {
        let mut out = Vec::new();
        let own = Instance::holding(0);
        for _ in 0..blocks {
            let mut buf = vec![0f32; block];
            let on = own.block(pv, id, 0, block, daw_plays);
            if on {
                pv.add_channel(rate, 0, &mut buf);
                pv.end_block(block);
            }
            out.extend(buf);
        }
        out
    }

    #[test]
    fn a_preview_plays_its_window_once_and_ends() {
        let a = audio(100.0, 1000); // sample i holds i + 1
        let cut = preview_audio(&a, 2.0, 2.5, 100.0).expect("a window");
        assert_eq!(cut.frames(), 50);
        let pv = Preview::new();
        pv.start(cut, 1.0, 0, 0);
        let out = play_preview(&pv, 7, 100.0, 12, 7, false);
        assert_eq!(
            out[0], 201.0,
            "the first frame is the source sample at the window start"
        );
        assert_eq!(out[49], 250.0, "the last frame is the last sample of the window");
        assert!(out[50..].iter().all(|v| *v == 0.0), "nothing after the window");
        assert!(!pv.is_active(), "the preview has ended");
        assert_eq!(pv.played(), 56, "the blocks that played it counted whole blocks");
    }

    #[test]
    fn a_preview_takes_a_gain_and_a_new_preview_replaces_the_one_that_plays() {
        let a = audio(100.0, 1000);
        let pv = Preview::new();
        pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 0.5, 0, 0);
        let first = play_preview(&pv, 1, 100.0, 1, 10, false);
        assert_eq!(first[3], 2.0, "sample 4 at gain 0.5");
        pv.start(preview_audio(&a, 5.0, 5.2, 100.0).unwrap(), 1.0, 0, 0);
        let second = play_preview(&pv, 1, 100.0, 3, 10, false);
        assert_eq!(second[0], 501.0, "the new preview starts at its own first frame");
        assert!(second[20..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn the_host_playing_ends_the_preview_and_the_fault_mixes_it() {
        let a = audio(100.0, 1000);
        let pv = Preview::new();
        pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 1.0, 0, 0);
        let out = play_preview(&pv, 1, 100.0, 2, 10, true);
        assert!(out.iter().all(|v| *v == 0.0), "no preview while the host plays");
        assert!(!pv.is_active(), "the host playing ended it");
        assert!(
            play_preview(&pv, 1, 100.0, 2, 10, false).iter().all(|v| *v == 0.0),
            "it does not come back"
        );
        AUDITION_FAULT.store(2, Ordering::Relaxed);
        pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 1.0, 0, 0);
        let mixed = play_preview(&pv, 1, 100.0, 1, 10, true);
        AUDITION_FAULT.store(0, Ordering::Relaxed);
        assert_eq!(mixed[0], 1.0, "the fault run mixes the preview while the host plays");
    }

    #[test]
    fn one_instance_claims_a_preview_and_a_preview_nobody_claims_is_dropped() {
        let a = audio(100.0, 1000);
        let pv = Preview::new();
        pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 1.0, 0, 0);
        let (one, two, three) = (Instance::holding(0), Instance::holding(0), Instance::holding(0));
        assert!(one.block(&pv, 1, 10, 10, false), "the first instance claims it");
        assert!(!two.block(&pv, 2, 10, 10, false), "a second instance stays silent");
        assert!(one.block(&pv, 1, 20, 10, false));
        pv.start(preview_audio(&a, 0.0, 0.5, 100.0).unwrap(), 1.0, 0, 0);
        assert!(
            !three.block(&pv, 3, PREVIEW_CLAIM_US + 1, 10, false),
            "too late: dropped"
        );
        assert!(!pv.is_active());
    }

    #[test]
    fn a_window_outside_the_source_has_no_preview() {
        let a = audio(100.0, 100);
        assert!(preview_audio(&a, 5.0, 6.0, 100.0).is_none());
        assert!(preview_audio(&a, 0.5, 0.5, 100.0).is_none());
        assert!(preview_audio(&a, f64::NAN, 1.0, 100.0).is_none());
        assert_eq!(
            preview_audio(&a, -1.0, 0.5, 100.0).unwrap().frames(),
            50,
            "a window before the start is cut at the start"
        );
    }

    #[test]
    fn a_wait_for_reads_ends_when_done_when_nothing_moves_and_at_its_limits() {
        let ms = Duration::from_millis;
        assert_eq!(wait_end(0, ms(0), ms(0), Duration::ZERO), Some(WaitEnd::Done));
        assert_eq!(
            wait_end(1, ms(1900), ms(10), WAIT_BUDGET),
            None,
            "a read that moves is waited for"
        );
        assert_eq!(wait_end(1, ms(600), WAIT_STALL, WAIT_BUDGET), Some(WaitEnd::Stall));
        assert_eq!(wait_end(1, WAIT_CAP, ms(0), WAIT_BUDGET), Some(WaitEnd::Cap));
        assert_eq!(wait_end(1, ms(300), ms(0), ms(300)), Some(WaitEnd::Budget));
        assert_eq!(wait_end(1, ms(0), ms(0), Duration::ZERO), Some(WaitEnd::Budget));
    }

    #[test]
    fn all_instances_of_a_load_share_one_wait_budget_that_refills_after_a_quiet_time() {
        let start = Instant::now();
        let mut b = WaitBudget::new();
        assert_eq!(b.allowance(start), WAIT_BUDGET);
        b.charge(WAIT_CAP, start);
        assert_eq!(b.allowance(start), WAIT_BUDGET - WAIT_CAP);
        b.charge(WAIT_BUDGET - WAIT_CAP, start);
        assert_eq!(b.allowance(start), Duration::ZERO);
        // a wait of no time does not move the refill
        b.charge(Duration::ZERO, start + WAIT_REFILL / 2);
        assert_eq!(b.allowance(start + WAIT_REFILL), WAIT_BUDGET);
    }
}
