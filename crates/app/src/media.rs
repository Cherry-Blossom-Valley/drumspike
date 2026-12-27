//! Audio access of the commands: decode a source to mono f32 (with a small cache for
//! `velocities_recompute`), the sample windows of `samples_window` (P3-15d: a positioned read
//! of the window only, no whole decode) and the peak cache `Analysis/<track>/peaks.bin`
//! (P3-2b), built on first use.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use drumspike_core::cache::{PEAKS_BIN, PeakCache, build_cache, cache_is_current};
use drumspike_core::io::{Plan, WavFormat, encode_samples};
use drumspike_core::layer::OneShot;
use drumspike_core::project::{ANALYSIS_DIR, CacheKey, cache_key};
use drumspike_core::{MappedWav, MixMode, WavError, WavInfo, read_wav_mono};

use crate::error::AppError;
use crate::registry::{OpenProject, lock};

/// How many decoded tracks the cache keeps at most (a 5-minute 96 kHz track is 115 MB).
pub const DECODE_CACHE_LEN: usize = 3;

/// The byte budget of the decode cache: the held samples of all cached decodes together
/// stay below it (LRU evicts until they do). 512 MiB: two 10-minute 96 kHz tracks (about
/// 230 MB of f32 each) fit next to one shorter track, so the cache still spares the hot
/// files while the memory of the process is bounded. Overridable with the env var
/// `DRUMSPIKE_DECODE_CACHE_BUDGET` (bytes) for tests and tuning. A decode larger than the
/// budget is returned but not kept.
pub const DECODE_CACHE_BUDGET_BYTES: usize = 512 * 1024 * 1024;

/// The env var that overrides [`DECODE_CACHE_BUDGET_BYTES`].
pub const DECODE_CACHE_BUDGET_ENV: &str = "DRUMSPIKE_DECODE_CACHE_BUDGET";

/// The byte budget of the decode cache while a [`DecodeHold`] lives (#959): the session steps
/// of an analysis job with a tom close mic read every close mic, so each file is decoded once
/// for all steps. It is the memory the cross-track bleed rule already holds on its own (all
/// close mics at once); a job without a tom takes no hold.
pub const HELD_CACHE_BUDGET_BYTES: usize = 4 * 1024 * 1024 * 1024;

/// How many opened sources the window reader keeps: header, downmix plan and the open file,
/// no samples (P3-15d).
pub const WINDOW_SOURCES_LEN: usize = 64;

/// The most threads one peak build uses (a 5-minute 96 kHz track is 115 MB of samples in memory).
pub const PEAK_WORKERS: usize = 6;

/// Run `work(i)` for every `i` in `0..n` on up to [`PEAK_WORKERS`] threads (fewer when the
/// host has fewer cores or `n` is smaller); returns when every call has returned. Each index
/// is taken once, in increasing order of the start. The peak builds of `tracks_add` and of
/// the lane job (`peaks_build_start`) use it.
pub fn on_peak_workers(n: usize, work: impl Fn(usize) + Sync) {
    let workers = std::thread::available_parallelism()
        .map_or(2, std::num::NonZero::get)
        .clamp(1, PEAK_WORKERS)
        .min(n);
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    work(i);
                }
            });
        }
    });
}

/// A decoded track: the mono signal at the file's own rate.
#[derive(Debug)]
pub struct Decoded {
    /// Native sample rate.
    pub sr: u32,
    /// Mono samples.
    pub samples: Vec<f32>,
}

/// `ffmpeg` (the default of an older document) or `average`.
#[must_use]
pub fn mix_mode(name: &str) -> MixMode {
    if name == "average" {
        MixMode::Average
    } else {
        MixMode::Ffmpeg
    }
}

/// The error of a source read, with the file name in front (the text of [`decode`]).
fn named(path: &Path, e: WavError) -> AppError {
    let e = AppError::from(e);
    AppError {
        code: e.code,
        message: format!("{}: {}", path.display(), e.message),
    }
}

/// Read and downmix a WAV file (the source is only read).
///
/// # Errors
///
/// Returns an internal error (with the path in front) when the file cannot be opened or read, and a 400 error
/// when it is not a supported WAV format.
pub fn decode(path: &Path, mode: MixMode) -> Result<Decoded, AppError> {
    let (samples, info) = read_wav_mono(path, mode).map_err(|e| named(path, e))?;
    Ok(Decoded {
        sr: info.sample_rate,
        samples,
    })
}

/// One resolved segment of a track's timeline (#508): the file and its place on the timeline.
#[derive(Debug, Clone)]
pub struct SegmentAudio {
    /// The segment's audio file.
    pub path: PathBuf,
    /// Timeline start in seconds.
    pub start: f64,
    /// Offset into the file in seconds.
    pub offset: f64,
    /// Length in seconds.
    pub length: f64,
}

/// The audio a track's analysis or a session step reads (#508): the plain source file, or the
/// timeline of the track's segments.
#[derive(Debug, Clone)]
pub enum TrackAudio {
    /// One source file from its first sample (a track without segments).
    File(PathBuf),
    /// The timeline of the segments: each decoded, trimmed and placed; the gaps stay silence.
    Timeline(Vec<SegmentAudio>),
}

impl TrackAudio {
    /// The signal: the cached decode of the file, or the assembled timeline (assembled on
    /// every call; the timeline of a segmented track is not cached).
    ///
    /// # Errors
    ///
    /// The errors of [`decode`] (a segment file that cannot be read, or segments of
    /// different sample rates).
    pub fn decode(&self, media: &Media, mix: MixMode) -> Result<Arc<Decoded>, AppError> {
        match self {
            TrackAudio::File(p) => media.decode_cached(p, mix),
            TrackAudio::Timeline(segs) => media.decode_timeline_cached(segs, mix),
        }
    }
}

/// The timeline signal of a segmented track (#508): every segment file decoded (each path
/// once), trimmed to `[offset, offset + length)` and placed at `start`, exact to the sample;
/// the gaps stay silence, so a hit in a gap or a trimmed part does not exist. The analysis
/// path uses [`Media::decode_timeline_cached`] instead (#519), which shares and caches the
/// file decodes and the assembled timeline.
///
/// # Errors
///
/// The errors of [`decode`] per segment file, and a 400 error when two segments decode at
/// different sample rates (the timeline has one rate).
pub fn decode_timeline(segs: &[SegmentAudio], mix: MixMode) -> Result<Decoded, AppError> {
    let mut files: Vec<(PathBuf, Decoded)> = Vec::new();
    let mut sr = 0u32;
    for s in segs {
        if files.iter().any(|(p, _)| p == &s.path) {
            continue;
        }
        let d = decode(&s.path, mix)?;
        if sr == 0 {
            sr = d.sr;
        } else if d.sr != sr {
            return Err(AppError::bad(format!(
                "segments of {} decode at {} Hz, an earlier one at {sr} Hz",
                s.path.display(),
                d.sr
            )));
        }
        files.push((s.path.clone(), d));
    }
    let shared: Vec<(PathBuf, Arc<Decoded>)> = files.into_iter().map(|(p, d)| (p, Arc::new(d))).collect();
    assemble_timeline(segs, &shared, sr)
}

/// Places the already decoded files on the timeline ([`decode_timeline`] and
/// [`Media::decode_timeline_cached`] share it): every segment trimmed to
/// `[offset, offset + length)` and written at `start`, exact to the sample; the gaps stay
/// silence, so a hit in a gap or a trimmed part does not exist.
///
/// # Panics
///
/// Panics through `expect("every segment path was decoded above")` if a segment's path were
/// not in `files`, which the caller decoded for every distinct path, so this does not
/// happen.
fn assemble_timeline(segs: &[SegmentAudio], files: &[(PathBuf, Arc<Decoded>)], sr: u32) -> Result<Decoded, AppError> {
    let end = segs.iter().map(|s| s.start + s.length).fold(0.0_f64, f64::max);
    let n = (end * f64::from(sr)).round().max(0.0) as usize;
    let mut out = vec![0.0_f32; n];
    for s in segs {
        let d = &files
            .iter()
            .find(|(p, _)| p == &s.path)
            .expect("every segment path was decoded above")
            .1;
        let i0 = (s.offset * f64::from(sr)).round().max(0.0) as usize;
        let i1 = ((s.offset + s.length) * f64::from(sr)).round().max(0.0) as usize;
        let o0 = (s.start * f64::from(sr)).round().max(0.0) as usize;
        let src = &d.samples[i0.min(d.samples.len())..i1.min(d.samples.len())];
        let take = src.len().min(out.len().saturating_sub(o0));
        out[o0..o0 + take].copy_from_slice(&src[..take]);
    }
    Ok(Decoded { sr, samples: out })
}

/// One assembled timeline in the cache: the segments in document order (path, start,
/// offset, length), the mix mode, and the metadata (size, mtime) of every distinct file.
/// A change of any of these — a moved or re-cut segment, a replaced file — is another key,
/// so the cache never serves a stale timeline.
type TimelineKey = (
    Vec<(PathBuf, f64, f64, f64)>,
    bool,
    Vec<(PathBuf, u64, Option<SystemTime>)>,
);

/// What the peak cache of one track needs, taken from the project while its lock is held,
/// so the (slow) build runs without the lock.
#[derive(Debug, Clone)]
pub struct PeakRequest {
    /// `Analysis/<track>/`.
    pub dir: PathBuf,
    /// The key the cache must carry (the source record's identity, or the segments' for a
    /// segmented track, #528).
    pub key: CacheKey,
    /// The track's audio: the source file, or the timeline of its segments (#528). The 409
    /// of an offline track (or the 400 of a malformed segment list) is kept here.
    pub audio: Result<TrackAudio, AppError>,
    /// The track's downmix.
    pub mix: MixMode,
}

/// The cache-key `head_sha1` of a segmented track: the segments in document order (path,
/// start, offset, length) with the size and mtime of every file, so a moved or re-cut
/// segment or a replaced file is another key and the next peak build gives the new
/// timeline (#528). A plain string in the `head_sha1` slot, so `key.json` keeps its shape
/// and the plain-track and old-project keys are untouched.
fn segments_cache_key(segs: &[SegmentAudio]) -> CacheKey {
    let mut text = String::new();
    for s in segs {
        // the full mtime, not whole seconds: a file replaced within one second must be
        // another key, like the timeline cache's key (#531)
        let (size, mtime) = match std::fs::metadata(&s.path) {
            Ok(m) => (m.len(), m.modified().ok()),
            Err(_) => (0, None),
        };
        text.push_str(&format!(
            "{}|{:e}|{:e}|{:e}|{size}|{mtime:?};",
            s.path.display(),
            s.start,
            s.offset,
            s.length
        ));
    }
    CacheKey {
        size: None,
        mtime: None,
        head_sha1: Some(text),
    }
}

impl PeakRequest {
    /// The request for `name`; 400 for an unknown track.
    ///
    /// # Errors
    ///
    /// Returns a 400 error when the project has no track of this name. An offline track is not an error here: its
    /// 409 is kept in the `audio` field.
    pub fn of(op: &OpenProject, name: &str) -> Result<PeakRequest, AppError> {
        let tr = op.track(name)?;
        let audio = op.track_audio(name);
        let key = match &audio {
            Ok(TrackAudio::Timeline(segs)) => segments_cache_key(segs),
            // a plain track (and an errored audio, whose 400 or 409 surfaces at the build)
            // keeps the source record's identity
            _ => cache_key(tr),
        };
        Ok(PeakRequest {
            dir: op.project.subdir(ANALYSIS_DIR).join(name),
            key,
            audio,
            mix: mix_mode(tr.mix_mode_or_default()),
        })
    }
}

type DecodeKey = (PathBuf, bool, u64, Option<SystemTime>);

/// The identity of a source for the window reader: the decode key and the inode, so a file
/// that was replaced is opened again.
type WindowKey = (DecodeKey, u64);

/// An opened source of the window reader: the parsed header, the downmix plan and the file
/// (read with positioned reads, so parallel windows share it).
struct WindowSource {
    info: WavInfo,
    plan: Plan,
    file: File,
}

/// One entry of the window reader: filled once, under its own lock, so parallel first
/// requests for one file open and parse it once.
type WindowSlot = Arc<Mutex<Option<Arc<WindowSource>>>>;

/// Read `buf.len()` bytes at `offset`.
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < buf.len() {
            let n = std::os::windows::fs::FileExt::seek_read(file, &mut buf[done..], offset + done as u64)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(())
    }
}

fn inode(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        std::os::unix::fs::MetadataExt::ino(meta)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

/// The bytes of one cached decode: the mono samples (`Decoded` holds nothing else that
/// scales with the file).
fn decode_bytes(d: &Decoded) -> usize {
    d.samples.len() * std::mem::size_of::<f32>()
}

/// Removes the inflight key when the request that owns the decode ends, success or
/// error, so a failed decode leaves no slot behind.
struct InflightGuard<'a> {
    map: &'a Mutex<HashMap<DecodeKey, InflightSlot>>,
    key: DecodeKey,
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        lock(self.map).remove(&self.key);
    }
}

/// One wait slot for one decode key that is being decoded right now (single-flight): the
/// first request fills it, the others wait on its lock and share the result.
type InflightSlot = Arc<Mutex<Option<Arc<Decoded>>>>;

/// The caches shared by the commands.
#[derive(Default)]
pub struct Media {
    decoded: Mutex<Vec<(DecodeKey, Arc<Decoded>)>>,
    locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    windows: Mutex<Vec<(WindowKey, WindowSlot)>>,
    /// How many times the window reader opened a source (for the tests).
    window_opens: AtomicUsize,
    /// One slot per decode key that is being decoded right now (single-flight).
    inflight: Mutex<HashMap<DecodeKey, InflightSlot>>,
    /// How many decodes ran to the end (for the tests).
    decode_runs: AtomicUsize,
    /// How many decodes ran to the end, per file (for the tests, #519).
    decode_counts: Mutex<HashMap<PathBuf, usize>>,
    /// The assembled timelines of segmented tracks (LRU, same limits as `decoded`), keyed
    /// by the segments, the mix mode and the files' metadata (#519): assembled one time,
    /// shared by the analysis and the session steps.
    timelines: Mutex<Vec<(TimelineKey, Arc<Decoded>)>>,
    /// The byte budget of the decode cache; `None` reads the env var, else the const.
    budget: Option<usize>,
    /// The living [`DecodeHold`]s.
    holds: AtomicUsize,
}

/// While one lives, the decode caches have no length limit and the byte budget
/// [`HELD_CACHE_BUDGET_BYTES`]. The last one to end trims them to the normal limits.
#[must_use = "the cache holds only while this value lives"]
pub struct DecodeHold<'a>(&'a Media);

impl Drop for DecodeHold<'_> {
    fn drop(&mut self) {
        if self.0.holds.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.trim(&mut lock(&self.0.decoded));
            self.0.trim(&mut lock(&self.0.timelines));
        }
    }
}

impl Media {
    /// Empty caches.
    #[must_use]
    pub fn new() -> Media {
        Media {
            budget: std::env::var(DECODE_CACHE_BUDGET_ENV).ok().and_then(|v| v.parse().ok()),
            ..Media::default()
        }
    }

    /// Empty caches with an explicit byte budget (the tests use a small one).
    #[must_use]
    pub fn with_budget(budget: usize) -> Media {
        Media {
            budget: Some(budget),
            ..Media::default()
        }
    }

    /// The byte budget and the length limit of a decode cache now. A budget set explicitly
    /// (the env var, [`Media::with_budget`]) also bounds a held cache.
    fn limits(&self) -> (usize, usize) {
        if self.holds.load(Ordering::SeqCst) > 0 {
            (self.budget.unwrap_or(HELD_CACHE_BUDGET_BYTES), usize::MAX)
        } else {
            (self.budget.unwrap_or(DECODE_CACHE_BUDGET_BYTES), DECODE_CACHE_LEN)
        }
    }

    /// Keep every decode until the returned value is dropped (see [`DecodeHold`]).
    pub fn hold(&self) -> DecodeHold<'_> {
        self.holds.fetch_add(1, Ordering::SeqCst);
        DecodeHold(self)
    }

    /// Evict least-recently-used entries until `cache` is within [`Media::limits`]; the
    /// newest entry stays.
    fn trim<K>(&self, cache: &mut Vec<(K, Arc<Decoded>)>) {
        let (budget, len) = self.limits();
        let mut held: usize = cache.iter().map(|(_, d)| decode_bytes(d)).sum();
        while (held > budget || cache.len() > len) && cache.len() > 1 {
            let (_, old) = cache.remove(0);
            held -= decode_bytes(&old);
        }
    }

    /// The decode of `path` from the cache, else read it. Concurrent requests for one
    /// source identity (path, mode, size, time) wait for one decode and share its `Arc`
    /// (single-flight). A file that changed (size or time) is read again. The cache keeps
    /// the last [`DECODE_CACHE_LEN`] decodes within the byte budget
    /// ([`DECODE_CACHE_BUDGET_BYTES`], LRU); a decode larger than the budget is returned
    /// but not kept.
    ///
    /// # Errors
    ///
    /// Returns an internal error when the file's metadata or contents cannot be read, and a 400 error when it
    /// is not a supported WAV format.
    pub fn decode_cached(&self, path: &Path, mode: MixMode) -> Result<Arc<Decoded>, AppError> {
        let meta = std::fs::metadata(path).map_err(|e| AppError::internal(format!("{}: {e}", path.display())))?;
        let key: DecodeKey = (
            path.to_path_buf(),
            mode == MixMode::Average,
            meta.len(),
            meta.modified().ok(),
        );
        if let Some(d) = self.decoded_hit(&key) {
            return Ok(d);
        }
        // single-flight: the first request for the key decodes, the others wait on the
        // slot and share the result; a failed decode leaves no slot behind (the waiters
        // decode themselves).
        let held = lock(&self.inflight).get(&key).map(Arc::clone);
        let slot = if let Some(slot) = held {
            slot
        } else {
            // a parallel first request may have made the slot in between
            let mut map = lock(&self.inflight);
            Arc::clone(map.entry(key.clone()).or_default())
        };
        let mut g = lock(&slot);
        if let Some(d) = g.as_ref() {
            return Ok(Arc::clone(d));
        }
        // every exit of the decode removes the key again (also the `?` of a failed
        // decode), so the map keeps no empty slot
        let guard = InflightGuard {
            map: &self.inflight,
            key: key.clone(),
        };
        // We hold the empty slot, so no decode for the key is in flight: an earlier
        // decode, if any, has fully finished, and its cache insert went in before its
        // key was removed — the cache has it now. The first two lookups above can both
        // miss it (the owner's insert lands after them), and the slot re-created here
        // would decode the file again; this lookup under the slot lock closes that
        // window (#58, #595). An oversized decode is not in the cache and decodes
        // again, as it must.
        if let Some(d) = self.decoded_hit(&key) {
            return Ok(d);
        }
        let d = Arc::new(decode(path, mode)?);
        // a test counter (the decode runs it counts are asserted by the tests, #519): it
        // does not run in a release build of the app
        #[cfg(debug_assertions)]
        {
            self.decode_runs.fetch_add(1, Ordering::Relaxed);
            *lock(&self.decode_counts).entry(path.to_path_buf()).or_insert(0) += 1;
        }
        *g = Some(Arc::clone(&d));
        drop(g);
        // the cache entry goes in before the inflight key is removed: a request that
        // arrives in between hits the cache instead of finding no slot and decoding
        // again (for an oversized decode the slot stays valid until the remove)
        self.decoded_insert(key, Arc::clone(&d));
        drop(guard);
        Ok(d)
    }

    /// The decode for `key` from the cache, moved to the back (most recently used).
    fn decoded_hit(&self, key: &DecodeKey) -> Option<Arc<Decoded>> {
        let mut cache = lock(&self.decoded);
        let i = cache.iter().position(|(k, _)| k == key)?;
        let (_, d) = cache.remove(i);
        let d = Arc::clone(&d);
        cache.push((key.clone(), d.clone()));
        Some(d)
    }

    /// Keep `d` under `key`, evicting least-recently-used decodes until the held bytes
    /// are within the budget. A decode larger than the budget is not kept.
    fn decoded_insert(&self, key: DecodeKey, d: Arc<Decoded>) {
        if decode_bytes(&d) > self.limits().0 {
            return;
        }
        let mut cache = lock(&self.decoded);
        cache.retain(|(k, _)| *k != key);
        cache.push((key, d));
        self.trim(&mut cache);
    }

    /// How many decodes ran to the end since the start (for the tests).
    pub fn decode_runs(&self) -> usize {
        self.decode_runs.load(Ordering::Relaxed)
    }

    /// How many decodes ran to the end, per file, since the start (for the tests, #519).
    #[must_use]
    pub fn decode_counts(&self) -> HashMap<PathBuf, usize> {
        lock(&self.decode_counts).clone()
    }

    /// The assembled timeline of `segs` from the cache, else assembled once and kept (LRU,
    /// the same length and byte budget as the decode cache). The key is the segments in
    /// order, the mix mode and each distinct file's size and mtime, so a moved or re-cut
    /// segment, a changed mix mode or a replaced file assembles again (no stale audio).
    /// Every distinct file is decoded through [`Media::decode_cached`], so the file decodes
    /// are shared and counted once per real decode.
    ///
    /// # Errors
    ///
    /// The errors of [`decode`] per segment file, and the 400 of [`decode_timeline`] when
    /// two segments decode at different sample rates.
    pub fn decode_timeline_cached(&self, segs: &[SegmentAudio], mix: MixMode) -> Result<Arc<Decoded>, AppError> {
        let mut files_meta: Vec<(PathBuf, u64, Option<SystemTime>)> = Vec::new();
        for s in segs {
            if files_meta.iter().any(|(p, _, _)| p == &s.path) {
                continue;
            }
            let meta =
                std::fs::metadata(&s.path).map_err(|e| AppError::internal(format!("{}: {e}", s.path.display())))?;
            files_meta.push((s.path.clone(), meta.len(), meta.modified().ok()));
        }
        let key: TimelineKey = (
            segs.iter()
                .map(|s| (s.path.clone(), s.start, s.offset, s.length))
                .collect(),
            mix == MixMode::Average,
            files_meta,
        );
        // the hit is read under one lock and the LRU move under a second one: the `if let`
        // scrutinee's guard would otherwise live for the whole block and the re-lock would
        // deadlock (#528)
        let hit = {
            let cache = lock(&self.timelines);
            cache.iter().rev().find(|(k, _)| *k == key).map(|(_, d)| Arc::clone(d))
        };
        if let Some(d) = hit {
            // least recently used, not oldest inserted: the hit moves to the back (#528)
            let mut cache = lock(&self.timelines);
            if let Some(i) = cache.iter().position(|(k, _)| *k == key) {
                let (_, d) = cache.remove(i);
                cache.push((key, d));
            }
            return Ok(d);
        }
        let mut files: Vec<(PathBuf, Arc<Decoded>)> = Vec::new();
        let mut sr = 0u32;
        for s in segs {
            if files.iter().any(|(p, _)| p == &s.path) {
                continue;
            }
            let d = self.decode_cached(&s.path, mix)?;
            if sr == 0 {
                sr = d.sr;
            } else if d.sr != sr {
                return Err(AppError::bad(format!(
                    "segments of {} decode at {} Hz, an earlier one at {sr} Hz",
                    s.path.display(),
                    d.sr
                )));
            }
            files.push((s.path.clone(), d));
        }
        let assembled = Arc::new(assemble_timeline(segs, &files, sr)?);
        if decode_bytes(&assembled) <= self.limits().0 {
            let mut cache = lock(&self.timelines);
            cache.push((key, Arc::clone(&assembled)));
            self.trim(&mut cache);
        }
        Ok(assembled)
    }

    /// The opened source of `path` in `mode` for the window reader: from the cache when the
    /// file is the same (path, mode, size, time, inode), else opened, parsed and kept (the
    /// last [`WINDOW_SOURCES_LEN`]). Errors are not kept.
    fn window_source(&self, path: &Path, mode: MixMode) -> Result<Arc<WindowSource>, AppError> {
        let meta = std::fs::metadata(path).map_err(|e| AppError::internal(format!("{}: {e}", path.display())))?;
        let key: WindowKey = (
            (
                path.to_path_buf(),
                mode == MixMode::Average,
                meta.len(),
                meta.modified().ok(),
            ),
            inode(&meta),
        );
        let slot = {
            let mut list = lock(&self.windows);
            let slot = match list.iter().position(|(k, _)| *k == key) {
                Some(i) => list.remove(i).1,
                None => Arc::default(),
            };
            // an older state of the same file in the same mode is not needed again
            list.retain(|(k, _)| !(k.0.0 == key.0.0 && k.0.1 == key.0.1));
            list.push((key, Arc::clone(&slot)));
            if list.len() > WINDOW_SOURCES_LEN {
                list.remove(0);
            }
            slot
        };
        let mut g = lock(&slot);
        if let Some(src) = g.as_ref() {
            return Ok(Arc::clone(src));
        }
        let map = MappedWav::open(path).map_err(|e| named(path, e))?;
        let info = map.info.clone();
        drop(map);
        let plan = info.mix_plan(mode).map_err(|e| named(path, e))?;
        let file = File::open(path).map_err(|e| named(path, WavError::Io(e)))?;
        self.window_opens.fetch_add(1, Ordering::Relaxed);
        let src = Arc::new(WindowSource { info, plan, file });
        *g = Some(Arc::clone(&src));
        Ok(src)
    }

    /// The bytes of `samples_window` for `path` in `mode`: `u32 start`, `u32 sample rate`,
    /// then the mono samples `[start, end)` as f32, little endian. `start` below 0 counts
    /// as 0, the window holds at most `max` samples and ends at the end of the track. Only
    /// the frames of the window are read (one positioned read) and folded with the decoder of
    /// the full decode, so the values equal the same samples of [`decode`] bit for bit.
    ///
    /// # Errors
    ///
    /// Returns an internal error when the file's metadata or the window's frames cannot be read, and a 400 error
    /// when the file is not a supported WAV format.
    pub fn window_bytes(
        &self,
        path: &Path,
        mode: MixMode,
        start: i64,
        end: i64,
        max: i64,
    ) -> Result<Vec<u8>, AppError> {
        let src = self.window_source(path, mode)?;
        let info = &src.info;
        let len = info.n_frames as i64;
        let start = start.max(0);
        let count = (end - start).clamp(0, max.max(0));
        let (s, e) = (start.min(len) as usize, (start + count).min(len) as usize);
        let n = e - s;
        let mut raw = vec![0u8; n * info.block_align];
        read_at(&src.file, &mut raw, (info.data_offset + s * info.block_align) as u64)
            .map_err(|e| named(path, WavError::Io(e)))?;
        let mut x = vec![0.0f32; n];
        let got = info.decode_frames_into(&src.plan, &raw, &mut x);
        debug_assert_eq!(got, n);
        let mut out = Vec::with_capacity(8 + 4 * n);
        out.extend_from_slice(&(s as u32).to_le_bytes());
        out.extend_from_slice(&info.sample_rate.to_le_bytes());
        out.extend_from_slice(&encode_samples(WavFormat::Float32, &x));
        Ok(out)
    }

    /// The bytes of `samples_window` for a segmented track's timeline (P6a): the same shape
    /// as [`Media::window_bytes`] — `u32 start`, `u32 sample rate`, then the mono samples
    /// `[start, end)` as f32. The timeline is assembled once and cached; a window inside a
    /// segment holds exactly that part of the file's samples, a window in a gap is silence,
    /// a window across an edge the file samples up to the edge and silence after it.
    ///
    /// # Errors
    ///
    /// The errors of [`decode_timeline_cached`] (a segment file that cannot be read, or
    /// segments of different sample rates).
    pub fn window_bytes_timeline(
        &self,
        segs: &[SegmentAudio],
        mix: MixMode,
        start: i64,
        end: i64,
        max: i64,
    ) -> Result<Vec<u8>, AppError> {
        let d = self.decode_timeline_cached(segs, mix)?;
        let len = d.samples.len() as i64;
        let start = start.max(0);
        let count = (end - start).clamp(0, max.max(0));
        let (s, e) = (start.min(len) as usize, (start + count).min(len) as usize);
        let x = &d.samples[s..e];
        let mut out = Vec::with_capacity(8 + 4 * x.len());
        out.extend_from_slice(&(s as u32).to_le_bytes());
        out.extend_from_slice(&d.sr.to_le_bytes());
        out.extend_from_slice(&encode_samples(WavFormat::Float32, x));
        Ok(out)
    }

    /// How many times the window reader opened a source since the start.
    pub fn window_opens(&self) -> usize {
        self.window_opens.load(Ordering::Relaxed)
    }

    /// One lock per analysis folder: two requests for the same track build `peaks.bin` once.
    fn folder_lock(&self, dir: &Path) -> Arc<Mutex<()>> {
        Arc::clone(lock(&self.locks).entry(dir.to_path_buf()).or_default())
    }

    /// The open `peaks.bin` of a track. Missing or stale (`key.json` differs from the
    /// source record): decode the source and build it. A current cache needs no source, so
    /// an offline track with a cache still shows its lanes. The decode is not kept (P3-15d:
    /// the sample windows read the file themselves; six parallel builds would otherwise
    /// leave three tracks of up to 115 MB in memory).
    ///
    /// # Errors
    ///
    /// Returns the 409 error of an offline track when the cache is stale and the source is missing, the errors of
    /// [`decode`] for the source, and an internal error when `peaks.bin` cannot be built or opened.
    pub fn peak_cache(&self, req: &PeakRequest) -> Result<PeakCache, AppError> {
        let guard = self.folder_lock(&req.dir);
        let _g = lock(&guard);
        if !cache_is_current(&req.dir, &req.key) {
            // a segmented track builds its peaks from the timeline (#528): the gap is
            // silence, each segment's part is its file's part, exact to the sample
            let d = match &req.audio {
                Ok(TrackAudio::File(p)) => decode(p, req.mix)?,
                Ok(TrackAudio::Timeline(segs)) => decode_timeline(segs, req.mix)?,
                Err(e) => return Err(e.clone()),
            };
            build_cache(&req.dir, d.sr, &d.samples, &req.key)?;
        }
        Ok(PeakCache::open(&req.dir.join(PEAKS_BIN))?)
    }
}

/// The bytes of a one-shot window (P4-40e, the Layer view's waveform): `u32 start`, `u32 rate`,
/// then the mono samples `[start, end)` of `shot` as f32 — the shape of `samples_window`. The
/// window is clamped to the file and capped at [`crate::commands::MAX_WINDOW_SAMPLES`].
#[must_use]
pub fn wave_bytes(shot: &OneShot, start: i64, end: i64) -> Vec<u8> {
    let mono = shot.mono();
    let n = mono.len() as i64;
    let start = start.clamp(0, n);
    let count = (end - start)
        .clamp(0, crate::commands::MAX_WINDOW_SAMPLES)
        .min(n - start);
    let x = &mono[start as usize..(start + count) as usize];
    let mut out = Vec::with_capacity(8 + 4 * x.len());
    out.extend_from_slice(&(start as u32).to_le_bytes());
    out.extend_from_slice(&shot.sr.to_le_bytes());
    out.extend_from_slice(&encode_samples(WavFormat::Float32, x));
    out
}

#[cfg(test)]
mod tests;
