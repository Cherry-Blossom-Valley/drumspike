//! M1c3 (#576): the files that leave the plugin, made BEFORE the user asks for them.
//!
//! The design is `docs/design/daw-plugin/m1c3-one-drag.md`. A row of the page is one DAW track (`rows.rs`); this module makes ONE file per
//! row and kind (MIDI, synthetic spike, audio spike) with the hits of every clip of the row at its song position, plus one merged
//! MIDI file for all rows. The files are written to `Exports/.prepared/` by a worker thread (never in an audio callback, never on the
//! main thread) and linked into `Exports/` under their final names when they are ready. Every set carries `fp`, a hash of everything
//! the file is made from: a set whose `fp` differs from the current one is stale, is never taken, and is made again.
//!
//! The pure parts (mapping, names, hashes, the state of a handle, the sum of two audio-spike files) have unit tests; the worker and the
//! shell commands are proved by the stages `prepare-*` of `check.py`.

use crate::rows::{Clip, Rows};
use crate::service::PageHandle;
use crate::tempo_ara::Answer;
use drumspike_app::export::{spike_format, uncut, write_audio_spike_file_song, write_spike_file_song, EXPORT_TEMPO};
use drumspike_app::export_song::{on_samples, song_end, song_pairs, to_song, SongRegion};
use drumspike_core::io::{read_wav_mono, write_wav, Bext, MappedWav, MixMode, WavFormat, WavSpec};
use drumspike_core::midi::{export_merged_midi, export_midi_map, export_multi_midi, export_ppq, MidiEvent, MidiTrack};
use drumspike_core::tempo::TempoMap;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// The folder of the prepared sets, a fixed child of the default export folder. Only this module writes it.
pub const PREPARED_DIR: &str = ".prepared";
/// The most files one drag may carry (the limit of `start_drag_command`, unit tested).
pub const MAX_DRAG_FILES: usize = 512;
/// How long a handle may stay `preparing` for one state of the events before it says so (the 30 s limit of the dialog).
pub const WATCHDOG: Duration = Duration::from_secs(30);
/// S8, the upper sanity bound of the files of `.prepared/` together (#936; a full kit at 96 kHz needs about 6 GB).
pub const CAP_BYTES: u64 = 16 * 1024 * 1024 * 1024;
/// S8, the bound of one prepared wav file: it is built in memory, and a WAV file ends at 4 GiB.
pub const FILE_CAP_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// S8, the free space that a prepared wav file leaves on the volume of `.prepared/`.
pub const DISK_RESERVE_BYTES: u64 = 1024 * 1024 * 1024;
/// The fixed plugin-owned folder below `Exports/` that a take hard-links its files into (round 2: the worker never writes in `Exports/`).
pub const DRAGGED_DIR: &str = "Dragged";
/// What the sum of several audio-spike parts may hold in memory (round 2, S8).
pub const MEM_CAP_BYTES: u64 = 1024 * 1024 * 1024;
/// The fixed stem of the merged MIDI file (ruling R7).
pub const MERGED_STEM: &str = "Drums_merged";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Midi,
    Spike,
    Audio,
    Merged,
}

impl Kind {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Kind::Midi => "midi",
            Kind::Spike => "spike",
            Kind::Audio => "audio",
            Kind::Merged => "merged",
        }
    }
    #[must_use]
    pub fn parse(s: &str) -> Option<Kind> {
        [Kind::Midi, Kind::Spike, Kind::Audio, Kind::Merged]
            .into_iter()
            .find(|k| k.word() == s)
    }
    fn suffix(self) -> &'static str {
        match self {
            Kind::Midi => "_spike.mid",
            Kind::Merged => ".mid",
            Kind::Spike => "_spike.wav",
            Kind::Audio => "_audio_spike.wav",
        }
    }
    fn is_wav(self) -> bool {
        matches!(self, Kind::Spike | Kind::Audio)
    }
}

/// The worker threads that run (a plugin unload waits for them), and the stop sign that unload sets.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many worker threads of the preparation run now.
#[must_use]
pub fn live_threads() -> usize {
    LIVE.load(std::sync::atomic::Ordering::SeqCst)
}

/// The exports of the dialog that run now (#597): each one runs on the request thread of the page, not on a worker thread, so `LIVE` does not count it.
static EXPORTS_LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many exports of the dialog run now (a plugin unload waits for them).
#[must_use]
pub fn live_exports() -> usize {
    EXPORTS_LIVE.load(std::sync::atomic::Ordering::SeqCst)
}

/// Counts one export of the dialog (its request thread) until it ends, however it ends. `stop_all` waits for it.
pub struct ExportLive;

impl ExportLive {
    #[must_use]
    pub fn new() -> Self {
        EXPORTS_LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ExportLive
    }
}

impl Default for ExportLive {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ExportLive {
    fn drop(&mut self) {
        EXPORTS_LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// #597 round 2: the answer of an export is posted to the main queue only while the unload has not begun. `stop_all` closes the gate under the same lock, so no
/// answer closure of the library is posted after the unload started (the page is gone then); a load of the library opens it again.
static POST_CLOSED: Mutex<bool> = Mutex::new(false);

/// Runs `post` (the post of an answer to the main queue) when the unload has not begun; false when it has (nothing is posted).
pub fn post_unless_unloading(post: impl FnOnce()) -> bool {
    let closed = POST_CLOSED.lock().unwrap_or_else(|e| e.into_inner());
    if *closed {
        return false;
    }
    post();
    true
}

/// A load of the library: no stop sign and an open gate (a process that unloaded the library and loads it again).
pub fn reset_stop() {
    STOP.store(false, std::sync::atomic::Ordering::SeqCst);
    *POST_CLOSED.lock().unwrap_or_else(|e| e.into_inner()) = false;
}

/// The guard of the request thread of an export; none under the fault run `no-thread-guard` (a gate build only), which the stage sees in the count.
#[must_use]
pub fn thread_guard() -> Option<ExportLive> {
    (!has("no-thread-guard")).then(ExportLive::new)
}

/// The plugin library is about to be unmapped: every worker thread of the preparation and every running export of the dialog stops (a copy stops at its
/// next checkpoint: between two pieces of 1 MiB, and before the first rename; its temporary files are removed). Waits at most `wait` for them; true when
/// none runs.
pub fn stop_all(wait: Duration) -> bool {
    *POST_CLOSED.lock().unwrap_or_else(|e| e.into_inner()) = true;
    STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    let t0 = Instant::now();
    // the fault run `no-export-wait` (a gate build only): the unload does not wait for a running export (the state before #597)
    let running = || live_threads() + if has("no-export-wait") { 0 } else { live_exports() } > 0;
    while running() && t0.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(5));
    }
    !running()
}

struct LiveGuard(Arc<std::sync::atomic::AtomicBool>);
impl Drop for LiveGuard {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn stopped() -> bool {
    STOP.load(std::sync::atomic::Ordering::SeqCst)
}

/// The stop sign as an export of the dialog sees it. The fault run `no-export-wait` (a gate build only) is the state before #597: an export never sees the
/// stop and the unload does not wait for it.
fn export_stopped() -> bool {
    stopped() && !has("no-export-wait")
}

/// A point inside a long job where it looks at the stop sign (between sources, between jobs), so `stop_all` returns in time.
fn checkpoint() -> Result<(), String> {
    if stopped() {
        Err("stopped".into())
    } else {
        Ok(())
    }
}

/// The fault runs of the check (`DS_ARA_PREPARE_FAULT`); a delivery build reads none.
fn fault() -> String {
    crate::test_switch("DS_ARA_PREPARE_FAULT").unwrap_or_default()
}

/// True when the fault run `f` is one of the faults of this run (`DS_ARA_PREPARE_FAULT` may name several, separated by commas).
fn has(f: &str) -> bool {
    fault().split(',').any(|x| x == f)
}

/// The watchdog of this run (`DS_ARA_PREPARE_WAIT_MS` shortens it for the check).
fn limit() -> Duration {
    if has("no-watchdog") {
        return Duration::from_secs(10 * 365 * 86_400);
    }
    watchdog()
}

/// #599 round 2: how long no editor must be open before the audio sets are removed (a DAW that destroys and makes the editor at each track selection must not
/// remove and rewrite 1.4 GB each time). `DS_ARA_PREPARE_GRACE_MS` shortens it in a gate build; the fault run `no-grace` removes at once.
const GRACE: Duration = Duration::from_secs(60);

fn grace() -> Duration {
    if has("no-grace") {
        return Duration::ZERO;
    }
    crate::test_switch("DS_ARA_PREPARE_GRACE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(GRACE, Duration::from_millis)
}

/// #599: remove the sets `paths` by their exact names: each must be a regular file (`symlink_metadata`, a link is neither followed nor counted as ours; a
/// folder that is a link is not entered, nothing is ever listed) whose parent is `dir`. Stops at `deadline` (the files left are removed by `clean_prepared` at
/// the next open of the project). Returns (removed, bytes, failed, left).
fn remove_sets(dir: &Path, paths: &[PathBuf], deadline: Option<Instant>) -> (usize, u64, usize, usize) {
    let (mut removed, mut bytes, mut failed, mut left) = (0usize, 0u64, 0usize, 0usize);
    for p in paths {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            left += 1;
            continue;
        }
        let Ok(m) = std::fs::symlink_metadata(p) else { continue };
        if p.parent() != Some(dir) || !m.is_file() {
            failed += 1;
            continue;
        }
        match std::fs::remove_file(p) {
            Ok(()) => {
                removed += 1;
                bytes += m.len();
            }
            Err(e) => {
                failed += 1;
                crate::session().log(json!({"event": "prepare_release_failed", "error": e.to_string()}).to_string());
            }
        }
    }
    (removed, bytes, failed, left)
}

fn watchdog() -> Duration {
    crate::test_switch("DS_ARA_PREPARE_WAIT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(WATCHDOG, Duration::from_millis)
}

// ---------------------------------------------------------------- what a row is made from

#[derive(Debug, Clone)]
pub struct SrcIn {
    pub key: String,
    /// The uncut events of the source (source time).
    pub events: Vec<Value>,
    pub rate: u32,
    pub wav: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct RowIn {
    pub id: String,
    pub name: String,
    pub clips: Vec<Clip>,
    pub srcs: Vec<SrcIn>,
    pub note: i64,
}

/// The regions of one source inside one row: the clips of THIS row that have the source (a source that is in two rows delivers only
/// the clips of the row it is made for).
#[must_use]
pub fn regions_of(row: &RowIn, src: &str) -> Vec<SongRegion> {
    row.clips
        .iter()
        .filter(|c| c.src == src)
        .map(|c| SongRegion {
            start_mod: c.a,
            dur_mod: c.b - c.a,
            start_play: c.s,
            dur_play: (c.b - c.a) * c.k,
        })
        .collect()
}

/// Every hit of the row in song time (events of `to_song`), by time. A source with no clip of the row gives none.
#[must_use]
pub fn mapped_events(row: &RowIn) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for s in &row.srcs {
        let regions = regions_of(row, &s.key);
        if regions.is_empty() {
            continue;
        }
        out.extend(to_song(&s.events, &on_samples(&regions, s.rate)).0);
    }
    out.sort_by(|a, b| {
        let (x, y) = (a["t"].as_f64().unwrap_or(0.0), b["t"].as_f64().unwrap_or(0.0));
        x.total_cmp(&y)
    });
    // #629: clips of one row that overlap in the song hold the same hit twice (one copy per file). See `keep_first_on_sample`.
    let rate = row_rate(row);
    let mut taken = HashSet::new();
    keep_first_on_sample(&mut out, rate, &mut taken, |e| e["t"].as_f64());
    out
}

/// The sample rate that counts the song samples of a row: the rate of its first used source, as the MIDI and spike files are.
fn row_rate(row: &RowIn) -> f64 {
    f64::from(first_used(row).map_or(48_000, |s| s.rate))
}

/// The one rule of #629 and #635: a row is one lane, so two hits on the same song sample are one hit and the FIRST of them stays (the
/// spike file cannot hold two on one sample, and two audio snippets would add up). `at` gives the song time of an item in seconds;
/// an item without one stays. `taken` carries the song samples already used, so the rule also holds across several calls.
fn keep_first_on_sample<T>(items: &mut Vec<T>, rate: f64, taken: &mut HashSet<i64>, at: impl Fn(&T) -> Option<f64>) {
    items.retain(|i| at(i).is_none_or(|t| taken.insert((t * rate).round() as i64)));
}

/// The (source time, song time) pairs of every used source of the row, one list per used source in the order of `row.srcs`. A hit on a
/// song sample that an earlier pair holds (of the same source or of an earlier one) is dropped (#635).
fn audio_pairs(row: &RowIn) -> Vec<Vec<(f64, f64)>> {
    let rate = row_rate(row);
    let mut taken = HashSet::new();
    row.srcs
        .iter()
        .filter(|s| !regions_of(row, &s.key).is_empty())
        .map(|s| {
            let mut pairs = song_pairs(&s.events, &on_samples(&regions_of(row, &s.key), s.rate));
            keep_first_on_sample(&mut pairs, rate, &mut taken, |p| Some(p.1));
            pairs
        })
        .collect()
}

/// The end of the last clip of the row in the song (seconds).
#[must_use]
pub fn row_end(row: &RowIn) -> Option<f64> {
    let all: Vec<SongRegion> = row.srcs.iter().flat_map(|s| regions_of(row, &s.key)).collect();
    song_end(&all)
}

fn midi_events(events: &[Value]) -> Result<Vec<MidiEvent>, String> {
    events
        .iter()
        .map(|e| {
            let t = e
                .get("t")
                .and_then(Value::as_f64)
                .ok_or("every event needs a numeric t")?;
            let v = match e.get("v") {
                None => 100,
                Some(v) => v.as_i64().ok_or("v must be an integer")?,
            };
            Ok(MidiEvent { t, v })
        })
        .collect()
}

/// The first source that has a clip in the row (its rate and file are those of the row's MIDI, spike and audio files).
#[must_use]
pub fn first_used(row: &RowIn) -> Option<&SrcIn> {
    row.srcs
        .iter()
        .find(|s| !regions_of(row, &s.key).is_empty())
        .or_else(|| row.srcs.first())
}

/// The file stem of every row: the DAW track name made safe by `deliver::file_stems` (the numbering of #560 over the rows).
/// `MERGED_STEM` takes part under the id `~merged`, so a row of that name is numbered, not overwritten by it.
#[must_use]
pub fn stems(rows: &[RowIn]) -> HashMap<String, String> {
    let mut names: HashMap<String, String> = rows.iter().map(|r| (r.id.clone(), r.name.clone())).collect();
    names.insert("~merged".into(), MERGED_STEM.into());
    let mut out = crate::deliver::file_stems(&names);
    if has("raw-name") {
        // the fault run: the row name goes into the file name as it is
        for r in rows {
            out.insert(r.id.clone(), r.name.clone());
        }
    }
    out
}

fn file_name(stem: &str, kind: Kind) -> String {
    format!("{stem}{}", kind.suffix())
}

/// The final file name of every set, unique inside its extension (S5): MIDI and the merged file share `.mid`, the spike and the audio spike
/// share `.wav`; two names that equal each other without case (`drumspike_app::export::file_name_key`) number the later one `Stem (2)`.
/// The key of a row set is `(row id, kind)`, the one of the merged file `("", Merged)`.
#[must_use]
pub fn final_names(rows: &[RowIn], stems: &HashMap<String, String>) -> HashMap<(String, Kind), String> {
    let mut out = HashMap::new();
    let mut ids: Vec<&RowIn> = rows.iter().collect();
    ids.sort_by(|a, b| a.id.cmp(&b.id));
    for set in [[Kind::Midi, Kind::Merged], [Kind::Spike, Kind::Audio]] {
        let mut seen: HashSet<String> = HashSet::new();
        for kind in set {
            let entries: Vec<(String, String)> = if kind == Kind::Merged {
                vec![(
                    String::new(),
                    stems.get("~merged").cloned().unwrap_or_else(|| MERGED_STEM.into()),
                )]
            } else {
                ids.iter()
                    .filter_map(|r| stems.get(&r.id).map(|st| (r.id.clone(), st.clone())))
                    .collect()
            };
            for (id, stem) in entries {
                let mut n = 1;
                let mut name = file_name(&stem, kind);
                while !has("no-file-numbering") && seen.contains(&drumspike_app::export::file_name_key(&name)) {
                    n += 1;
                    name = file_name(&format!("{stem} ({n})"), kind);
                }
                seen.insert(drumspike_app::export::file_name_key(&name));
                out.insert((id, kind), name);
            }
        }
    }
    out
}

/// The error of an audio-spike set whose sources have different sample rates (ruling R8), checked before anything is written.
///
/// # Errors
///
/// The text the handle shows.
pub fn check_rates(row: &RowIn) -> Result<(), String> {
    let mut rates = row
        .srcs
        .iter()
        .filter(|s| !regions_of(row, &s.key).is_empty())
        .map(|s| s.rate);
    match rates.next() {
        Some(first) if rates.any(|r| r != first) => Err("clips have different sample rates".into()),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------- the hash of a set

fn h_f(h: &mut impl Hasher, v: f64) {
    v.to_bits().hash(h);
}

/// `fp`: everything the file of `kind` for `row` is made from. A change of any input changes it; an input that the kind does not
/// read (the velocity of a spike) does not.
#[must_use]
pub fn fingerprint(row: &RowIn, kind: Kind, name: &str, tempo_key: &str, bump: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (kind.word(), name, bump).hash(&mut h);
    for c in &row.clips {
        (&c.src, c.a.to_bits(), c.b.to_bits(), c.s.to_bits(), c.k.to_bits()).hash(&mut h);
    }
    for s in &row.srcs {
        (&s.key, s.rate, &s.wav).hash(&mut h);
        for e in &s.events {
            h_f(&mut h, e["t"].as_f64().unwrap_or(f64::NAN));
            if kind == Kind::Midi {
                e["v"].as_i64().unwrap_or(100).hash(&mut h);
            }
        }
    }
    if kind == Kind::Midi {
        // #577: the note of the row is an input of the MIDI file (fault `fp-no-note`: it is not, so a Load Preset leaves the old file ready)
        let note = if has("fp-no-note") { 0 } else { row.note };
        (note, tempo_key).hash(&mut h);
    }
    h.finish()
}

// ---------------------------------------------------------------- the files

fn ppq_of(rate: u32, map: &TempoMap) -> u16 {
    export_ppq(rate, map, EXPORT_TEMPO)
}

/// The MIDI file of one row.
///
/// # Errors
///
/// The text of the failure.
pub fn write_midi_row(row: &RowIn, map: &TempoMap, out: &Path) -> Result<(), String> {
    let ev = midi_events(&mapped_events(row))?;
    let rate = first_used(row).map_or(48_000, |s| s.rate);
    export_midi_map(&ev, row.note, out, ppq_of(rate, map), map, EXPORT_TEMPO, rate).map_err(|e| e.to_string())
}

/// The merged MIDI file: all rows with hits on ONE note track, each hit on its row's note.
///
/// # Errors
///
/// The text of the failure.
pub fn write_merged(rows: &[RowIn], map: &TempoMap, out: &Path) -> Result<(), String> {
    checkpoint()?;
    let evs: Vec<(usize, Vec<MidiEvent>)> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| midi_events(&mapped_events(r)).map(|e| (i, e)))
        .collect::<Result<_, _>>()?;
    let tracks: Vec<MidiTrack> = evs
        .iter()
        .filter(|(_, e)| !e.is_empty())
        .map(|(i, e)| MidiTrack {
            name: &rows[*i].name,
            note: rows[*i].note,
            rate: first_used(&rows[*i]).map_or(48_000, |s| s.rate),
            events: e,
        })
        .collect();
    let rate = tracks.iter().map(|t| t.rate).max().unwrap_or(48_000);
    let ppq = ppq_of(rate, map);
    if has("two-tracks") {
        // the fault run: one MIDI track per drum, as the single mode of the dialog
        return export_multi_midi(&tracks, &[], out, ppq, map, EXPORT_TEMPO).map_err(|e| e.to_string());
    }
    export_merged_midi(&tracks, out, ppq, map, EXPORT_TEMPO).map_err(|e| e.to_string())
}

fn home_wav(row: &RowIn) -> Result<&Path, String> {
    first_used(row)
        .and_then(|s| s.wav.as_deref())
        .ok_or_else(|| format!("no audio for {}", row.name))
}

/// The frames of a spike or audio-spike file of the row (the length of the row in the song).
fn row_frames(row: &RowIn) -> u64 {
    let rate = first_used(row).map_or(48_000, |s| s.rate);
    row_end(row).map_or(0.0, |e| (e * f64::from(rate)).ceil().max(0.0)) as u64
}

/// The bytes a spike or audio-spike file of the row will take (one channel, the sample format of the source as the
/// export writes it; float 32 when no source can be read): the check of the bound of `.prepared/` runs before anything
/// is written (S8).
#[must_use]
pub fn estimate_bytes(row: &RowIn) -> u64 {
    let width = row
        .srcs
        .iter()
        .filter_map(|s| MappedWav::open(s.wav.as_deref()?).ok())
        .map(|w| spike_format(w.info.sample_format, w.info.bytes_per_sample).bytes_per_sample() as u64)
        .max()
        .unwrap_or(4);
    row_frames(row).saturating_mul(width)
}

/// The synthetic spike file of one row: the times of every source, the rate and format of the first source.
///
/// # Errors
///
/// The text of the failure.
pub fn write_spike_row(row: &RowIn, out: &Path) -> Result<(), String> {
    check_rates(row)?;
    let times: Vec<f64> = mapped_events(row).iter().filter_map(|e| e["t"].as_f64()).collect();
    write_spike_file_song(home_wav(row)?, out, &times, row_end(row))
        .map(|_| ())
        .map_err(|e| e.message)
}

/// The sum of audio-spike signals (a plain float sum; the snippets of two sources meet only where two clips overlap).
#[must_use]
pub fn sum_signals(parts: &[Vec<f32>]) -> Vec<f32> {
    let n = parts.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = vec![0.0f32; n];
    for p in parts {
        for (o, v) in out.iter_mut().zip(p) {
            *o += *v;
        }
    }
    out
}

/// The audio-spike file of one row. One source: the export call. Several: one temporary file per source, summed (ruling R8).
///
/// # Errors
///
/// The text of the failure.
pub fn write_audio_row(row: &RowIn, out: &Path) -> Result<(), String> {
    check_rates(row)?;
    let end = row_end(row);
    let used: Vec<&SrcIn> = row
        .srcs
        .iter()
        .filter(|s| !regions_of(row, &s.key).is_empty())
        .collect();
    if used.len() <= 1 {
        let s = used.first().copied().or(row.srcs.first()).ok_or("no source")?;
        let wav = s.wav.as_deref().ok_or_else(|| format!("no audio for {}", row.name))?;
        let pairs = audio_pairs(row).into_iter().next().unwrap_or_default();
        return write_audio_spike_file_song(wav, out, &pairs, end)
            .map(|_| ())
            .map_err(|e| e.message);
    }
    if (used.len() as u64).saturating_mul(row_frames(row).saturating_mul(4)) > MEM_CAP_BYTES {
        return Err("not enough memory for the audio spikes of this row".into());
    }
    let mut parts = Vec::new();
    let mut rate = 0;
    let mut format = WavFormat::Float32;
    let all_pairs = audio_pairs(row);
    for (i, (s, pairs)) in used.iter().zip(&all_pairs).enumerate() {
        checkpoint()?;
        let wav = s.wav.as_deref().ok_or_else(|| format!("no audio for {}", s.key))?;
        let tmp = out.with_extension(format!("part{i}.tmp"));
        let r = write_audio_spike_file_song(wav, &tmp, pairs, end).map_err(|e| e.message);
        let read = r.and_then(|(f, _)| {
            format = f.format;
            rate = f.sr;
            read_wav_mono(&tmp, MixMode::Ffmpeg)
                .map(|(v, _)| v)
                .map_err(|e| e.to_string())
        });
        let _ = std::fs::remove_file(&tmp);
        parts.push(read?);
    }
    let spec = WavSpec {
        sample_rate: rate,
        channels: 1,
        format,
        extensible: false,
        channel_mask: 0,
    };
    let bext = Bext {
        description: "Drum Spike audio spikes".into(),
        originator: String::new(),
        originator_reference: String::new(),
        origination_date: String::new(),
        origination_time: String::new(),
        time_reference: 0,
        version: 1,
        coding_history: String::new(),
    };
    write_wav(out, &spec, &sum_signals(&parts), Some(&bext)).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- the state of a handle

/// What a handle shows.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Ready(usize),
    Preparing,
    Error(String),
    /// A wav kind before its first use.
    Off,
    /// The row has no hit.
    None,
}

impl State {
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            State::Ready(n) => json!({"state": "ready", "n": n, "why": ""}),
            State::Preparing => json!({"state": "preparing", "n": 0, "why": ""}),
            State::Error(w) => json!({"state": "error", "n": 0, "why": w}),
            State::Off => json!({"state": "off", "n": 0, "why": "press to prepare"}),
            State::None => json!({"state": "none", "n": 0, "why": "no hits"}),
        }
    }
}

/// The state from what is known: `ready_fp` is the fp of the set on disk, `want` the current fp (`None`: the row has no hit),
/// `failed` the reason of a failed job for `want`, `pending` how long the work for `want` has been due or running.
#[must_use]
pub fn state_of(
    kind: Kind,
    used: bool,
    want: Option<u64>,
    ready: Option<(u64, usize)>,
    failed: Option<&str>,
    pending: Option<Duration>,
    limit: Duration,
) -> State {
    let Some(want) = want else { return State::None };
    if kind.is_wav() && !used {
        return State::Off;
    }
    if let Some((fp, n)) = ready {
        if fp == want {
            return State::Ready(n);
        }
    }
    if let Some(why) = failed {
        return State::Error(why.to_string());
    }
    if pending.is_some_and(|p| p > limit) {
        return State::Error("no answer from the preparation".into());
    }
    State::Preparing
}

// ---------------------------------------------------------------- the worker

type Key = (String, Kind);

struct Ready {
    fp: u64,
    /// The files in `.prepared/` (the worker writes nowhere else).
    prepared: Vec<PathBuf>,
}

/// One failed job: the `fp` it failed for, the reason, when, and how many times in a row.
type Failed = (u64, String, Instant, u32);

/// The wait before a failed job is tried again by itself: 5 s, doubled for each failure, at most 60 s.
#[must_use]
pub fn backoff(tries: u32) -> Duration {
    Duration::from_secs((5u64 << tries.saturating_sub(1).min(4)).min(60))
}

/// True while a failure holds the work back (the same `fp`, the back-off not over).
fn failed_blocks(f: &Failed, fp: u64) -> bool {
    f.0 == fp && f.2.elapsed() < backoff(f.3)
}

#[derive(Default)]
struct St {
    first: Option<Instant>,
    last: Option<Instant>,
    used: [bool; 2],
    want: HashMap<Key, u64>,
    ready: HashMap<Key, Ready>,
    failed: HashMap<Key, Failed>,
    /// The document has no export folder (the service is open but gives none): the handles say so.
    no_folder: bool,
    pending_since: HashMap<Key, Instant>,
    busy: Option<(Key, Instant)>,
    /// (id, name, srcs) of the rows at the last cycle.
    meta: Vec<(String, String, Vec<String>)>,
    notes: HashMap<String, i64>,
    started: bool,
    gen: u64,
    pushed: String,
    cycles: u64,
    jobs: u64,
    bump: u64,
    midi_pending: bool,
    wav_pending: bool,
    /// The tempo as the worker saw it last (a change wakes the worker).
    tempo_seen: Option<String>,
    /// The scenario `late-row`: the row `Snare_audio` shows only after the first take.
    revealed: bool,
    /// Counts the wakes; `clean_seq` is the count that the last pass looked at (a handle shows `preparing` while they differ: something changed since).
    wake_seq: u64,
    clean_seq: u64,
    pushed_seq: u64,
    /// #599: no editor of the document is open: the prepared AUDIO sets (spike, audio spike) are removed and not made again until an editor opens.
    released: bool,
    /// #599 round 2: how many editors of the document are open (counted here, under the same lock as the flags), and since when none is (the grace period runs from it).
    open_count: usize,
    closed_at: Option<Instant>,
    /// #599: the folder of the prepared files as the last pass saw it (the removal works only inside it).
    prepared_dir: Option<PathBuf>,
    /// #599: an editor opened after a removal: when, and how many wav sets the removal took (the row `prepare_reopened` says when they are ready again).
    reopen: Option<(Instant, usize)>,
    /// #599: how many audio sets the last removal took.
    removed_wav: usize,
    /// #745: the signature of the hits at the last delivery (a take of the drag or an export of the dialog); `None`: nothing was delivered.
    delivered: Option<u64>,
}

pub type FilesFn = Arc<dyn Fn() -> HashMap<String, (PathBuf, u32)> + Send + Sync>;

/// The preparation of one document.
pub struct Prep {
    page: Arc<PageHandle>,
    rows: Arc<dyn Fn() -> Rows + Send + Sync>,
    tempo: Arc<dyn Fn() -> Answer + Send + Sync>,
    files: FilesFn,
    st: Mutex<St>,
    cv: Condvar,
    /// Set by the worker thread when it ends.
    ended: Arc<std::sync::atomic::AtomicBool>,
    /// A command that writes the project ran and no `done` of a job was seen since (see [`Prep::command_done`]).
    job_open: std::sync::atomic::AtomicBool,
    /// M1d4 (#578): the rows that are not done (a handle of such a row is never ready) and the rows that are only in progress.
    gate: Mutex<Option<GateFn>>,
    /// M1c4 (#589): the progress and the cancel of the export of the dialog.
    exp: ExportProgress,
    /// How many full looks at the rows and the hits were made (`gather`); the poll of a waiting export must not make one (#597).
    looks: std::sync::atomic::AtomicU64,
    /// #599: how many takes and exports hold prepared sets now. A removal of the audio sets never runs while one does (and a take or an export that
    /// starts after the removal found the sets gone from the books and waits for the new ones).
    holds: std::sync::atomic::AtomicUsize,
}

/// One take or export that holds the prepared sets until it ends, however it ends (#599).
struct HoldGuard<'a>(&'a std::sync::atomic::AtomicUsize);

impl<'a> HoldGuard<'a> {
    fn new(c: &'a std::sync::atomic::AtomicUsize) -> Self {
        c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        HoldGuard(c)
    }
}

impl Drop for HoldGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// #599 round 2: the document is gone (its last plugin instance was destroyed and the preparation is freed, perhaps inside a tick of its own worker): the audio
/// sets of the books go with it, by their exact paths (a few dozen files, on the calling thread: a project close). Nothing else is listed or removed.
impl Drop for Prep {
    fn drop(&mut self) {
        let st = self.st.get_mut().unwrap_or_else(|e| e.into_inner());
        let Some(dir) = st.prepared_dir.clone() else { return };
        let paths: Vec<PathBuf> = st
            .ready
            .iter()
            .filter(|(k, _)| k.1.is_wav())
            .flat_map(|(_, r)| r.prepared.iter().cloned())
            .collect();
        if paths.is_empty() {
            return;
        }
        let t0 = Instant::now();
        let (removed, bytes, failed, _) = remove_sets(&dir, &paths, None);
        crate::session().log(
            json!({"event": "prepare_released", "why": "teardown", "removed": removed, "bytes": bytes, "failed": failed,
                "ms": t0.elapsed().as_millis() as u64})
            .to_string(),
        );
    }
}

/// One file of a planned export: `(row id, kind, file name, DAW track)`.
pub type ExportName = (String, Kind, String, String);

/// The failure of an export: the status, the text the dialog shows, and, when some files were written before a rename failed, which files and which DAW tracks.
#[derive(Debug, Clone)]
pub struct ExportError {
    pub code: u16,
    pub text: String,
    pub written: Vec<String>,
    pub not_written: Vec<String>,
}

impl From<(u16, String)> for ExportError {
    fn from((code, text): (u16, String)) -> Self {
        ExportError {
            code,
            text,
            written: Vec::new(),
            not_written: Vec::new(),
        }
    }
}

/// How a copy ended when it did not.
#[derive(Debug, PartialEq, Eq)]
pub enum CopyErr {
    Cancelled,
    /// The prepared file is gone (the worker made the set again).
    Missing,
    Other(String),
}

type CopyFn = Box<dyn Fn(&Path, &Path, &std::sync::atomic::AtomicBool) -> Result<(), CopyErr>>;
type RenameFn = Box<dyn Fn(&Path, &Path) -> std::io::Result<()>>;

/// The file operations of an export (the tests change them).
pub struct ExportHooks {
    pub copy: CopyFn,
    pub rename: RenameFn,
    /// Called between the last copy and the check of the hits.
    pub after_copy: Box<dyn Fn()>,
}

impl ExportHooks {
    #[must_use]
    pub fn real() -> ExportHooks {
        ExportHooks {
            copy: Box::new(copy_file),
            rename: Box::new(|a, b| std::fs::rename(a, b)),
            after_copy: Box::new(|| {
                // the fault run `slow-copy` (a gate build only) keeps the copy open for a while: the stage changes the hits in that time
                if has("slow-copy") || has("slow-copy-long") {
                    // in small steps: a plugin unload (the stop sign) ends the wait at once
                    let ms = if has("slow-copy-long") { 8000 } else { 2500 };
                    let t0 = Instant::now();
                    while t0.elapsed() < Duration::from_millis(ms) && !export_stopped() {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }),
        }
    }
}

/// The temporary files of one export: removed when it ends, however it ends (an error, a cancel, a panic).
struct Temps(Vec<PathBuf>);

impl Drop for Temps {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const TEMP_MARK: &str = ".dsx-";

/// A temporary name of this process that no earlier export used: `.<name>.dsx-<pid>-<n>.tmp`.
fn temp_name(name: &str) -> String {
    let n = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    format!(".{name}{TEMP_MARK}{}-{n}.tmp", std::process::id())
}

/// The process and number of a temporary name of the plugin (`None` for any other name).
fn temp_parts(name: &str) -> Option<(u32, u64)> {
    let rest = name.strip_prefix('.')?.strip_suffix(".tmp")?;
    let tail = &rest[rest.rfind(TEMP_MARK)? + TEMP_MARK.len()..];
    let (pid, n) = tail.split_once('-')?;
    Some((pid.parse().ok()?, n.parse().ok()?))
}

/// Exports of this process that are between their clean-up and their last rename (all documents, all plugin instances of the DAW).
static COPYING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts one export in `COPYING` until it ends, however it ends.
struct CopyGuard;

impl CopyGuard {
    fn new() -> Self {
        COPYING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        CopyGuard
    }
}

impl Drop for CopyGuard {
    fn drop(&mut self) {
        COPYING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Removes the temporary files that an earlier export of the plugin left in `dir`: a name of this process with an earlier number, or a name
/// of any process that is older than one hour. `alone` is false while another export of this process copies (another document or plugin
/// instance of the DAW can export into the same folder): then a name of this process can be its live file, and only the age rule applies.
fn clean_old_temps(dir: &Path, alone: bool) {
    let now = TEMP_SEQ.load(std::sync::atomic::Ordering::SeqCst);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((pid, n)) = temp_parts(&name) else { continue };
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d > Duration::from_secs(3600));
        if ((alone && pid == std::process::id() && n < now) || old) && e.metadata().is_ok_and(|m| m.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// True when a file or link is in the way of an export (it is replaced); a folder is not (it is refused).
#[must_use]
pub fn replaces(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir())
}

/// The export of the dialog in progress: files done of the total, the DAW track being copied, and the cancel flag (read until the first rename).
#[derive(Default)]
struct ExportProgress {
    done: std::sync::atomic::AtomicUsize,
    total: std::sync::atomic::AtomicUsize,
    busy: std::sync::atomic::AtomicBool,
    /// An export (the waiting calls too) is in progress: one at a time.
    running: std::sync::atomic::AtomicBool,
    cancel: std::sync::atomic::AtomicBool,
    track: Mutex<String>,
    /// #597: every file is copied and the hits are not checked yet (the stage waits for this signal instead of a fixed time, then edits).
    copied: std::sync::atomic::AtomicBool,
}

/// M1d4: the ids of the DAW track rows that are not done: `(id, in_progress)`. A failed or offline row is not in progress.
pub type GateFn = Arc<dyn Fn() -> Vec<(String, bool)> + Send + Sync>;

struct Gathered {
    rows: Vec<RowIn>,
    map: TempoMap,
    tempo_key: String,
    stems: HashMap<String, String>,
    /// The final file name of every set.
    names: HashMap<Key, String>,
}

/// #745: what a delivery was made from: the fingerprint of the merged MIDI set (it hashes every row's hits, velocities, note and tempo
/// and the file names); 0 when no row has a hit.
fn delivery_sig(fps: &HashMap<Key, u64>) -> u64 {
    fps.get(&(String::new(), Kind::Merged)).copied().unwrap_or(0)
}

/// #745: the delivered state the page shows: `none` (nothing delivered yet), `current` (the DAW has the hits of now) or `changed`
/// (the page changed since). A change that the worker has not looked at yet counts as changed. (`DS_ARA_COMPARE_FAULT=no-delivered`: a
/// delivery stays current whatever changed.)
#[must_use]
pub fn delivered_word(delivered: Option<u64>, now: u64, dirty: bool, fault_no_change: bool) -> &'static str {
    match delivered {
        None => "none",
        Some(_) if fault_no_change => "current",
        Some(d) if dirty || d != now => "changed",
        Some(_) => "current",
    }
}

impl Prep {
    #[must_use]
    pub fn new(
        page: Arc<PageHandle>,
        rows: Arc<dyn Fn() -> Rows + Send + Sync>,
        tempo: Arc<dyn Fn() -> Answer + Send + Sync>,
        files: FilesFn,
    ) -> Arc<Prep> {
        Arc::new(Prep {
            page,
            rows,
            tempo,
            files,
            st: Mutex::new(St::default()),
            cv: Condvar::new(),
            ended: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            job_open: std::sync::atomic::AtomicBool::new(false),
            gate: Mutex::new(None),
            exp: ExportProgress::default(),
            looks: std::sync::atomic::AtomicU64::new(0),
            holds: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// M1d4: the plugin tells which rows are not done (the states of the first open).
    pub fn set_gate(&self, g: GateFn) {
        *self.gate.lock().unwrap_or_else(|e| e.into_inner()) = Some(g);
    }

    /// The rows that are not done, `(id, in_progress)`; none under the fault run `handle-early`.
    fn blocked(&self) -> Vec<(String, bool)> {
        if crate::test_switch("DS_ARA_FIRSTOPEN_FAULT").as_deref() == Ok("handle-early") {
            return Vec::new();
        }
        let g = self.gate.lock().unwrap_or_else(|e| e.into_inner()).clone();
        g.map(|f| f()).unwrap_or_default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Something changed (an edit, a round, a row, the tempo): the worker looks again after the quiet time.
    #[track_caller]
    pub fn wake(self: &Arc<Self>) {
        if crate::test_switch("DS_ARA_PREPARE_TRACE").is_ok() {
            let at = std::panic::Location::caller();
            crate::session().log(
                json!({"event": "prepare_wake", "at": format!("{}:{}", at.file(), at.line()), "ms": crate::mono_ms()})
                    .to_string(),
            );
        }
        {
            let mut st = self.lock();
            if stopped() && live_threads() + live_exports() == 0 {
                STOP.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            let now = Instant::now();
            st.first.get_or_insert(now);
            st.last = Some(now);
            st.bump += u64::from(has("all-rows"));
            st.midi_pending = true;
            st.wav_pending = true;
            st.wake_seq += 1;
            if !st.started {
                st.started = true;
                let weak = Arc::downgrade(self);
                let ended = Arc::clone(&self.ended);
                LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let spawned = std::thread::Builder::new()
                    .name("drumspike-ara-prepare".into())
                    .spawn(move || {
                        let _live = LiveGuard(ended);
                        worker(&weak);
                    });
                if spawned.is_err() {
                    LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
        self.cv.notify_all();
    }

    /// The page asks for the state: the worker starts once (a poll of the page changes nothing and wakes nothing).
    pub fn ensure_started(self: &Arc<Self>) {
        if !self.lock().started {
            self.wake();
        }
    }

    /// The page's answer to a command, as `changed_after` sees it: a command that writes the project wakes the worker; a poll of the job status that
    /// says `done` wakes it ONCE for the job (the page polls every 2 s: a wake for each answer would restart the quiet time for ever).
    #[track_caller]
    pub fn command_done(self: &Arc<Self>, writes: bool, ended: bool) {
        use std::sync::atomic::Ordering::SeqCst;
        if writes {
            self.job_open.store(true, SeqCst);
            self.wake();
        } else if ended && self.job_open.swap(false, SeqCst) {
            self.wake();
        }
    }

    /// Due at once: the next pass looks and works with no quiet time.
    fn kick(&self) {
        let mut st = self.lock();
        let ago = Instant::now().checked_sub(Duration::from_secs(60));
        st.midi_pending = true;
        st.wav_pending = true;
        st.first = ago;
        st.last = ago;
    }

    /// A press on a handle: the first use of a wav kind (it is kept current from now on), or a new try of a set that failed (a press on an error).
    /// `row` names one row; `None`: every row of the kind. The work is due at once.
    pub fn want_kind(self: &Arc<Self>, kind: Kind, row: Option<&str>) {
        self.prove_open();
        {
            let mut st = self.lock();
            match kind {
                Kind::Spike => st.used[0] = true,
                Kind::Audio => st.used[1] = true,
                _ => {}
            }
            st.failed.retain(|k, _| !(k.1 == kind && row.is_none_or(|r| r == k.0)));
        }
        self.wake();
        self.kick();
    }

    /// The rows of the document (the scenario `late-row` shows one of them late).
    fn rows_now(&self) -> Rows {
        let mut r = (self.rows)();
        if has("late-row") && !self.lock().revealed {
            r.rows.retain(|x| x.name != "Snare_audio");
        }
        r
    }

    /// True when the tempo of the host is another than at the last look: the MIDI files depend on it, so the worker looks again (the process
    /// call of the host gives it with no event of its own).
    fn tempo_changed(&self) -> bool {
        let key = format!("{:?}", (self.tempo)().map);
        let mut st = self.lock();
        let changed = st.tempo_seen.as_ref().is_some_and(|k| *k != key);
        st.tempo_seen = Some(key);
        changed
    }

    fn exports_dir(&self) -> Option<PathBuf> {
        let svc = self.page.service()?;
        let sid = self.page.sid()?;
        svc.drag_dir(&sid).ok().and_then(|d| d.parent().map(Path::to_path_buf))
    }

    fn gather(&self, refresh: bool) -> Option<Gathered> {
        self.looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let svc = self.page.service()?;
        let sid = self.page.sid()?;
        let rows = self.rows_now();
        let tempo = (self.tempo)();
        let files = (self.files)();
        // the same follower refresh as the export (R4): `tracks_get` derives a follower whose hits went stale; it also gives the notes
        let tracks = if refresh && !has("no-refresh") {
            svc.tracks_get(&sid).ok()
        } else {
            None
        };
        let mut st_notes = HashMap::new();
        let mut out = Vec::new();
        for r in &rows.rows {
            let mut srcs = Vec::new();
            for key in &r.srcs {
                let ev = svc.events_get(&sid, key).ok();
                let events = ev
                    .as_ref()
                    .and_then(|v| v["events"].as_array())
                    .map(|a| uncut(a))
                    .unwrap_or_default();
                let sr = ev.as_ref().and_then(|v| v["sr"].as_u64()).unwrap_or(48_000) as u32;
                let (wav, rate) = files.get(key).map_or((None, sr), |(p, r)| (Some(p.clone()), *r));
                srcs.push(SrcIn {
                    key: key.clone(),
                    events,
                    rate,
                    wav,
                });
            }
            let home = r.srcs.first().cloned().unwrap_or_default();
            let note = tracks
                .as_ref()
                .and_then(|t| t["tracks"][&home]["note"].as_i64())
                .or_else(|| self.lock().notes.get(&home).copied())
                .unwrap_or(36);
            st_notes.insert(home, note);
            out.push(RowIn {
                id: r.id.clone(),
                name: r.name.clone(),
                clips: r.clips.clone(),
                srcs,
                note,
            });
        }
        self.lock().notes.extend(st_notes);
        if has("per-source") {
            // the fault run: one file per source, as the export of the dialog does
            out = out
                .into_iter()
                .flat_map(|r| {
                    r.srcs
                        .iter()
                        .map(|s| RowIn {
                            id: format!("{}-{}", r.id, s.key),
                            name: format!("{}-{}", r.name, s.key),
                            clips: r.clips.iter().filter(|c| c.src == s.key).cloned().collect(),
                            srcs: vec![s.clone()],
                            note: r.note,
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        let stems = stems(&out);
        let names = final_names(&out, &stems);
        let map = tempo.map.clone().unwrap_or_default();
        let tempo_key = format!("{:?}", tempo.map);
        Some(Gathered {
            rows: out,
            map,
            tempo_key,
            stems,
            names,
        })
    }

    fn fps(&self, g: &Gathered) -> HashMap<Key, u64> {
        let (used, bump) = {
            let st = self.lock();
            (st.used, st.bump)
        };
        let mut out = HashMap::new();
        // #836: the merged MIDI has its notes sorted by tick and note, so its bytes do not depend on the ORDER of the rows (a move of a DAW
        // track). Its fingerprint must not either: the row fingerprints go in by row id. In the order of the rows a pure move showed
        // "changed since the last delivery" on the Export button.
        let mut merged_parts: Vec<(&str, u64)> = Vec::new();
        let mut any = false;
        for r in &g.rows {
            if mapped_events(r).is_empty() {
                continue;
            }
            any = true;
            // the final file name is part of `fp` (a renamed set is stale and made again); the fault run leaves it out
            let name = |k: Kind| {
                if has("fp-no-name") {
                    return String::new();
                }
                g.names.get(&(r.id.clone(), k)).cloned().unwrap_or_default()
            };
            let m = fingerprint(r, Kind::Midi, &name(Kind::Midi), &g.tempo_key, bump);
            merged_parts.push((&r.id, m));
            out.insert((r.id.clone(), Kind::Midi), m);
            if used[0] {
                out.insert(
                    (r.id.clone(), Kind::Spike),
                    fingerprint(r, Kind::Spike, &name(Kind::Spike), "", bump),
                );
            }
            if used[1] {
                out.insert(
                    (r.id.clone(), Kind::Audio),
                    fingerprint(r, Kind::Audio, &name(Kind::Audio), "", bump),
                );
            }
        }
        if any {
            let mut merged = std::collections::hash_map::DefaultHasher::new();
            merged_parts.sort_unstable_by(|a, b| a.0.cmp(b.0));
            for (_, m) in &merged_parts {
                m.hash(&mut merged);
            }
            g.names.get(&(String::new(), Kind::Merged)).hash(&mut merged);
            out.insert((String::new(), Kind::Merged), merged.finish());
        }
        out
    }

    fn state_for(&self, st: &St, key: &Key, has_hits: bool) -> State {
        let used = match key.1 {
            Kind::Spike => st.used[0],
            Kind::Audio => st.used[1],
            _ => true,
        };
        if has_hits && key.1.is_wav() && !used {
            return State::Off;
        }
        let want = if has_hits { st.want.get(key).copied() } else { None };
        let dirty = st.wake_seq != st.clean_seq;
        // before the first cycle, and while something changed since the last one, nothing is known: a row has hits (a row that gets its first
        // hit shows preparing, not "no hits") until a pass says it has none
        let want = if has_hits && want.is_none() && (st.cycles == 0 || dirty) {
            Some(0)
        } else {
            want
        };
        let ready = st.ready.get(key).map(|r| (r.fp, r.prepared.len()));
        let failed = st.failed.get(key).filter(|f| Some(f.0) == want).map(|f| f.1.as_str());
        let mut pending = st.pending_since.get(key).map(|t| t.elapsed());
        if let Some((bk, since)) = &st.busy {
            if bk == key {
                pending = Some(since.elapsed());
            }
        }
        let mut state = state_of(key.1, used, want, ready, failed, pending, limit());
        if st.no_folder && matches!(state, State::Ready(_) | State::Preparing) {
            state = State::Error("no export folder".into());
        }
        // something changed since the last pass looked: a set that is ready for the old state is not ready for the new one
        if st.wake_seq != st.clean_seq && matches!(state, State::Ready(_)) {
            return State::Preparing;
        }
        state
    }

    /// The answer of `plugin_deliver_state` and the payload of the page event `plugin-deliver`.
    #[must_use]
    pub fn state_json(&self) -> Value {
        let rows = self.rows_now();
        let blocked = self.blocked();
        let st = self.lock();
        let dirty = st.wake_seq != st.clean_seq;
        let row_has = |id: &str| st.cycles == 0 || dirty || st.want.contains_key(&(id.to_string(), Kind::Midi));
        let items: Vec<Value> = rows
            .rows
            .iter()
            .map(|r| {
                let has = row_has(&r.id);
                let k = |kind: Kind| self.state_for(&st, &(r.id.clone(), kind), has).to_json();
                // M1d4: a row that is not done has no ready handle (in progress: preparing; failed or offline: none)
                if let Some((_, busy)) = blocked.iter().find(|(id, _)| *id == r.id || id == "*") {
                    let s = if *busy {
                        json!({"state": "preparing", "n": 0, "why": ""})
                    } else {
                        json!({"state": "none", "n": 0, "why": "no hits"})
                    };
                    return json!({"id": r.id, "name": r.name, "srcs": r.srcs, "midi": s, "spike": s, "audio": s});
                }
                json!({"id": r.id, "name": r.name, "srcs": r.srcs, "midi": k(Kind::Midi), "spike": k(Kind::Spike), "audio": k(Kind::Audio)})
            })
            .collect();
        let any = rows.rows.iter().any(|r| row_has(&r.id));
        let mut merged = self.state_for(&st, &(String::new(), Kind::Merged), any).to_json();
        if blocked.iter().any(|(_, busy)| *busy) {
            merged = json!({"state": "preparing", "n": 0, "why": ""});
        }
        let now = st.want.get(&(String::new(), Kind::Merged)).copied().unwrap_or(0);
        let delivered = delivered_word(
            st.delivered,
            now,
            dirty,
            crate::service::compare_fault() == "no-delivered",
        );
        json!({"gen": st.gen, "rows": items, "merged": merged, "counters": {"cycles": st.cycles, "jobs": st.jobs},
               "used": {"spike": st.used[0], "audio": st.used[1]}, "delivered": delivered,
               "hint": crate::deliver::DROP_HINT})
    }

    fn push(&self) {
        let v = self.state_json();
        let mut st = self.lock();
        let text = {
            let mut c = v.clone();
            c["gen"] = Value::Null;
            c["counters"] = Value::Null;
            c.to_string()
        };
        if st.pushed == text {
            return;
        }
        st.pushed = text;
        st.gen += 1;
        let mut v = v;
        v["gen"] = json!(st.gen);
        drop(st);
        self.page.log.push("plugin-deliver", v);
    }

    /// The files of the items, when every one of them is ready for the CURRENT state of the events: each prepared file is hard-linked into
    /// `Exports/Dragged/` under its final name (the plugin-owned folder; nothing there is ever replaced or deleted) and the paths there are
    /// answered. A set whose file is gone from `.prepared/` is stale. A failed set is tried again.
    ///
    /// # Errors
    ///
    /// `(status, text)`: 409 with the state of the first item that is not ready, 413 over the bound of a drag, 500 when a link fails.
    pub fn take(self: &Arc<Self>, items: &[(String, Kind)]) -> Result<Vec<PathBuf>, (u16, String)> {
        self.prove_open();
        let _hold = (!has("no-hold")).then(|| HoldGuard::new(&self.holds));
        let Some(g) = self.gather(true) else {
            return Err((503, "the document is closed".into()));
        };
        let Some(exports) = self.exports_dir() else {
            return Err((409, "error: no export folder".into()));
        };
        let fps = self.fps(&g);
        let picks: Vec<PathBuf> = self
            .ready_files(&g, &fps, items, true)?
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        if picks.len() > MAX_DRAG_FILES {
            return Err((413, format!("error: more than {MAX_DRAG_FILES} items in one drag")));
        }
        if has("late-row") && items.iter().any(|(_, k)| k.is_wav()) {
            self.lock().revealed = true;
            self.wake();
        }
        if has("slow-take") {
            std::thread::sleep(Duration::from_millis(700)); // the fault run (a gate build only): the files are picked, the link comes later
        }
        let dragged = exports.join(DRAGGED_DIR);
        std::fs::create_dir_all(&dragged).map_err(|e| (500, format!("error: {}: {e}", dragged.display())))?;
        // #1042: an audio file goes into the session of the DAW (a DAW may link it where it is), never into the cache; a MIDI
        // file stays in the plugin-owned folder (a DAW copies its notes)
        let audio = items
            .iter()
            .any(|(_, k)| k.is_wav())
            .then(|| crate::hostfiles::drag_audio_dir(&dragged));
        if let Some((dir, _)) = &audio {
            std::fs::create_dir_all(dir).map_err(|e| (500, format!("error: {}: {e}", dir.display())))?;
        }
        let is_audio = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"));
        let files: Vec<PathBuf> = picks
            .iter()
            .map(|p| {
                let dir = audio
                    .as_ref()
                    .filter(|_| is_audio(p))
                    .map_or(dragged.as_path(), |(d, _)| d.as_path());
                deliver(p, dir).map_err(|e| (500, format!("error: {e}")))
            })
            .collect::<Result<_, _>>()?;
        self.note_delivered(&fps);
        Ok(files)
    }

    /// #745: the files of a take or an export are with the DAW's side now: the hits they were made from are the delivered ones.
    fn note_delivered(&self, fps: &HashMap<Key, u64>) {
        self.lock().delivered = Some(delivery_sig(fps));
        self.push();
    }

    /// The prepared file of every item, when each is ready for the CURRENT state of the events (the rule of a take and of the export of the dialog:
    /// one place). Not ready: 409 with the name of the DAW track and the state; a failed set is tried again.
    fn ready_files(
        self: &Arc<Self>,
        g: &Gathered,
        fps: &HashMap<Key, u64>,
        items: &[(String, Kind)],
        wake_idle: bool,
    ) -> Result<Vec<(Key, PathBuf)>, (u16, String)> {
        // M1d4: a row that is not done is never taken (its handle is not ready)
        let blocked = self.blocked();
        if items.iter().any(|(id, _)| {
            blocked.iter().any(|(b, _)| b == id || b == "*") || (id.is_empty() && blocked.iter().any(|(_, busy)| *busy))
        }) {
            return Err((409, "preparing: a track is not ready yet".into()));
        }
        let mut picks: Vec<(Key, PathBuf)> = Vec::new();
        let mut st = self.lock();
        for (id, kind) in items {
            let key = (id.clone(), *kind);
            let files_ok = st
                .ready
                .get(&key)
                .is_some_and(|r| r.prepared.iter().all(|f| f.is_file()));
            if st.ready.contains_key(&key) && !files_ok {
                st.ready.remove(&key); // the file is gone: the set is stale, it is made again
            }
            let ok = match (fps.get(&key), st.ready.get(&key)) {
                (Some(want), Some(r)) => *want == r.fp || has("stale-ok"),
                _ => false,
            };
            if !ok {
                let why = match self.state_for_fps(&st, &key, fps) {
                    State::Error(w) => format!("error: {w} (trying again)"),
                    State::Off => "not prepared yet".into(),
                    State::None => "no hits".into(),
                    _ => "preparing".into(),
                };
                let was_error = st.failed.remove(&key).is_some();
                // a take wakes the worker; the export that waits does it once, at its start: a set that is only `preparing` needs no look
                let wake = wake_idle
                    || was_error
                    || matches!(self.state_for_fps(&st, &key, fps), State::Off | State::Error(_));
                drop(st);
                if wake {
                    self.wake();
                }
                if was_error {
                    self.kick(); // a press on a failed set is a new try, at once
                }
                return Err((409, format!("{}: {why}", self.name_of(g, id))));
            }
            if let Some(r) = st.ready.get(&key) {
                picks.extend(r.prepared.iter().map(|p| (key.clone(), p.clone())));
            }
        }
        Ok(picks)
    }

    /// The poll of a waiting export, answered from the books of the worker with no look at the hits (#597). It says `<DAW track>: preparing` only when the
    /// books show a set that is wanted and is not ready for the hits that the worker saw last (the worker looks again at every change: `wake`), and no
    /// set is failed, off, or without hits. In every other case it says nothing and the full check decides: so it can only make the dialog wait, never copy a
    /// set, and never hide an error.
    fn quick_preparing(&self, items: &[Value]) -> Option<String> {
        if has("stale-ok") || has("no-quick-poll") {
            return None;
        }
        if self.page.service().is_none() || self.page.sid().is_none() {
            return None; // the document is closed: the full check answers 503
        }
        let rows = self.rows_now();
        let ids: Vec<&str> = rows.rows.iter().map(|r| r.id.as_str()).collect();
        let list = check_item_list(&ids, items).ok()?;
        let blocked = self.blocked();
        if list
            .iter()
            .any(|(id, _)| blocked.iter().any(|(b, _)| b == id || b == "*"))
        {
            return Some("preparing: a track is not ready yet".into());
        }
        let st = self.lock();
        let mut first: Option<String> = None;
        for (id, kind) in &list {
            let key = (id.clone(), *kind);
            let used = match kind {
                Kind::Spike => st.used[0],
                Kind::Audio => st.used[1],
                _ => true,
            };
            let Some(want) = st.want.get(&key).copied() else {
                return None; // no books for it yet (the worker has not looked): the full check
            };
            if !used || st.failed.contains_key(&key) {
                return None; // off or failed: the full check starts it or says why
            }
            if st.ready.get(&key).is_some_and(|r| r.fp == want) && st.wake_seq == st.clean_seq {
                continue;
            }
            if first.is_none() {
                let name = if id.is_empty() {
                    "Merged MIDI".to_string()
                } else {
                    st.meta
                        .iter()
                        .find(|m| m.0 == *id)
                        .map_or_else(|| id.clone(), |m| m.1.clone())
                };
                first = Some(format!("{name}: preparing"));
            }
        }
        first
    }

    /// Check the items that the page names (M1c4, R10): a row id only from the live rows, a kind that exists, the merged file with no row, nothing else in
    /// an item (no name, no path). The rows with no hit are not an error here: they have no set.
    fn check_items(&self, g: &Gathered, items: &[Value]) -> Result<Vec<(String, Kind)>, (u16, String)> {
        let ids: Vec<&str> = g.rows.iter().map(|r| r.id.as_str()).collect();
        check_item_list(&ids, items)
    }

    /// The names that an export of `items` would write (see [`ExportName`]): `(row id, kind, file name, DAW track)` in the order of the items. A row with no hit has none.
    ///
    /// # Errors
    ///
    /// `(status, text)`: 400 for an item that is not a live row and a kind, 503 when the document is closed.
    pub fn export_names(&self, items: &[Value]) -> Result<Vec<ExportName>, (u16, String)> {
        let Some(g) = self.gather(false) else {
            return Err((503, "the document is closed".into()));
        };
        let list = self.check_items(&g, items)?;
        let fps = self.fps(&g);
        Ok(list
            .into_iter()
            .filter(|k| fps.contains_key(k))
            .filter_map(|k| {
                let name = g.names.get(&k)?.clone();
                let track = self.name_of(&g, &k.0);
                Some((k.0, k.1, name, track))
            })
            .collect())
    }

    /// The export of the dialog in a DAW (M1c4, #589): the prepared files of `items`, copied to `dest` under their names. All or nothing: a set that is not
    /// ready for the CURRENT hits answers 409 and nothing is written; `start` is the first call of one export (it starts the wav kinds and wakes the worker
    /// once). Every file is copied to a temporary name first (the cancel is read until the first rename), the hits are checked again, then each file is
    /// renamed over the old file of its name. One export runs at a time: a second call answers 409 and changes nothing of the first. A guard removes the
    /// temporary files on an error, a cancel and a panic. `protected` are the files that no export may replace (`Service::protected_files_everywhere`).
    ///
    /// # Errors
    ///
    /// [`ExportError`]: 400 for a bad item, 409 for a set not ready (the text starts with the DAW track and `preparing`), an export that runs, a folder, a
    /// read-only or protected file in the way, or a cancel; 500 for a failed copy (it names the DAW track) or a rename that failed after others were done
    /// (the error then lists the files written and the DAW tracks not written).
    pub fn export_to(
        self: &Arc<Self>,
        items: &[Value],
        dest: &Path,
        protected: &[PathBuf],
        start: bool,
    ) -> Result<Value, ExportError> {
        self.export_to_with(items, dest, protected, start, &ExportHooks::real())
    }

    /// [`Prep::export_to`] with the file operations given (the tests make a rename or a copy fail, or change the hits between the copy and the check).
    ///
    /// # Errors
    ///
    /// As [`Prep::export_to`].
    pub fn export_to_with(
        self: &Arc<Self>,
        items: &[Value],
        dest: &Path,
        protected: &[PathBuf],
        start: bool,
        hooks: &ExportHooks,
    ) -> Result<Value, ExportError> {
        use std::sync::atomic::Ordering::SeqCst;
        let _live = ExportLive::new();
        // one export at a time: the flags of a running export are never touched by another call
        if self.exp.running.compare_exchange(false, true, SeqCst, SeqCst).is_err() {
            return Err((409, "an export is running".to_string()).into());
        }
        let _running = BusyGuard(&self.exp.running);
        let _hold = (!has("no-hold")).then(|| HoldGuard::new(&self.holds)); // #599: no removal of the audio sets while this call can read them
        if start {
            self.prove_open();
        }
        // #597 (8): the poll of a waiting dialog (not the first call) answers "preparing" from the books of the worker when they say so: a full look at 40 rows
        // costs about 30 ms (measured), three times a second
        if !start {
            if let Some(why) = self.quick_preparing(items) {
                return Err((409, why).into());
            }
        }
        let Some(g) = self.gather(true) else {
            return Err((503, "the document is closed".to_string()).into());
        };
        let list = self.check_items(&g, items)?;
        if start {
            for kind in [Kind::Spike, Kind::Audio] {
                if list.iter().any(|(_, k)| *k == kind) {
                    self.want_kind(kind, None);
                }
            }
            self.wake(); // once for this export; a poll that waits does not wake the worker again
        }
        let Some(exports) = self.exports_dir() else {
            return Err((409, "error: no export folder".to_string()).into());
        };
        let fps = self.fps(&g);
        let picks = self.ready_files(&g, &fps, &list, false)?;
        let prepared_dir = exports.join(PREPARED_DIR);
        let dest_c = std::fs::canonicalize(dest).map_err(|e| (409, format!("{}: {e}", dest.display())))?;
        for inside in [prepared_dir.clone(), exports.join(DRAGGED_DIR)] {
            if std::fs::canonicalize(&inside).is_ok_and(|c| c == dest_c) {
                return Err((
                    409,
                    "the folder of the prepared files is not an export folder".to_string(),
                )
                    .into());
            }
        }
        // the names: the producer's, one safe component each
        let mut plan: Vec<(Key, PathBuf, PathBuf)> = Vec::new();
        for (i, (key, src)) in picks.into_iter().enumerate() {
            let mut name = src.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            if has("trust-name") {
                // the fault run: a name that the page sends is used as it is
                if let Some(n) = items.get(i).and_then(|it| it["name"].as_str()) {
                    name = n.to_string();
                }
            }
            let ok =
                !name.is_empty() && Path::new(&name).components().count() == 1 && !name.contains('/') && name != "..";
            if !ok && !has("trust-name") {
                return Err((400, "the file name is not allowed".to_string()).into());
            }
            plan.push((key, src, dest_c.join(&name)));
        }
        // everything that can be checked for ALL targets is checked before the first file is written, so that a failure later is rare
        let outs: Vec<PathBuf> = plan.iter().map(|(_, _, o)| o.clone()).collect();
        drumspike_app::export::check_export_plan(&outs, protected).map_err(|e| (409, e.message))?;
        for (key, _, out) in &plan {
            if let Ok(m) = std::fs::symlink_metadata(out) {
                if m.is_dir() {
                    return Err((
                        409,
                        format!("{} is a folder: an export never replaces a folder", out.display()),
                    )
                        .into());
                }
                if m.permissions().readonly() {
                    return Err((
                        409,
                        format!(
                            "{}: {} is read-only: an export does not replace it",
                            self.name_of(&g, &key.0),
                            out.display()
                        ),
                    )
                        .into());
                }
            }
        }
        let replaced = plan.iter().filter(|(_, _, o)| replaces(o)).count();
        self.exp.cancel.store(false, SeqCst);
        self.exp.done.store(0, SeqCst);
        self.exp.total.store(plan.len(), SeqCst);
        self.exp.busy.store(true, SeqCst);
        let _busy = BusyGuard(&self.exp.busy);
        let _copying = CopyGuard::new();
        clean_old_temps(&dest_c, COPYING.load(SeqCst) == 1);
        let mut temps = Temps(Vec::new());
        let mut tmp_of: Vec<PathBuf> = Vec::new();
        for (key, src, out) in &plan {
            let track = self.name_of(&g, &key.0);
            *self.exp.track.lock().unwrap_or_else(|e| e.into_inner()) = track.clone();
            let name = out.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            let tmp = dest_c.join(temp_name(name));
            temps.0.push(tmp.clone());
            tmp_of.push(tmp.clone());
            match (hooks.copy)(src, &tmp, &self.exp.cancel) {
                Ok(()) => {}
                Err(CopyErr::Cancelled) => return Err((409, "cancelled: nothing was written".to_string()).into()),
                Err(CopyErr::Missing) => {
                    // the worker made the set again under another name (a renamed DAW track, for example): it is not ready, the page waits
                    self.lock().ready.remove(key);
                    self.wake();
                    return Err((409, format!("{track}: preparing")).into());
                }
                Err(CopyErr::Other(_)) if stopped() => {
                    return Err((409, "the plugin is closing: nothing was written".to_string()).into())
                }
                Err(CopyErr::Other(e)) => return Err((500, format!("{track}: could not copy the file: {e}")).into()),
            }
            self.exp.done.fetch_add(1, SeqCst);
        }
        self.exp.copied.store(true, SeqCst);
        let _copied = BusyGuard(&self.exp.copied);
        (hooks.after_copy)();
        // the hits may have changed during the copy: a set that is not ready for the hits of now is not delivered
        if !has("no-late-check") {
            let g2 = self.gather(true);
            let fresh = g2.as_ref().is_some_and(|g2| {
                let f2 = self.fps(g2);
                let st = self.lock();
                list.iter().all(|k| {
                    f2.get(k)
                        .is_some_and(|w| st.ready.get(k).is_some_and(|r| r.fp == *w && r.fp == fps[k]))
                })
            });
            if !fresh {
                self.wake();
                return Err((409, "preparing: the hits changed during the export".to_string()).into());
            }
        }
        if self.exp.cancel.load(SeqCst) {
            return Err((409, "cancelled: nothing was written".to_string()).into());
        }
        // the last checkpoint: a plugin unload stops here, before any file is replaced (the renames after it are quick and leave complete files)
        if export_stopped() {
            return Err((409, "the plugin is closing: nothing was written".to_string()).into());
        }
        let mut written: Vec<String> = Vec::new();
        for (i, (key, _, out)) in plan.iter().enumerate() {
            if let Err(e) = (hooks.rename)(&tmp_of[i], out) {
                // a DAW track with two kinds (MIDI and spike) is named once
                let mut not_written: Vec<String> = Vec::new();
                for (k, _, _) in &plan[i..] {
                    let n = self.name_of(&g, &k.0);
                    if !not_written.contains(&n) {
                        not_written.push(n);
                    }
                }
                let total = plan.len();
                let text = format!(
                    "{} of {total} files were written: {}. Not written: {}. Press Export again. ({}: could not write the file: {e})",
                    written.len(),
                    if written.is_empty() { "none".to_string() } else { written.join(", ") },
                    not_written.join(", "),
                    self.name_of(&g, &key.0)
                );
                return Err(ExportError {
                    code: 500,
                    text,
                    written,
                    not_written,
                });
            }
            written.push(out.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string());
        }
        let files: Vec<PathBuf> = plan.iter().map(|(_, _, o)| o.clone()).collect();
        self.note_delivered(&fps);
        let count = |k: Kind| plan.iter().filter(|(key, _, _)| key.1 == k).count();
        let (mut no_region, mut before_start) = (0, 0);
        for r in g
            .rows
            .iter()
            .filter(|r| list.iter().any(|(id, _)| *id == r.id) || list.iter().any(|(_, k)| *k == Kind::Merged))
        {
            let (a, b) = left_out(r);
            no_region += a;
            before_start += b;
        }
        Ok(
            json!({"files": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
                  "dest": dest_c.display().to_string(),
                  "midi": count(Kind::Midi), "spikes": count(Kind::Spike), "audio": count(Kind::Audio),
                  "merged": count(Kind::Merged), "replaced": replaced,
                  "outside_song": {"no_region": no_region, "before_start": before_start}}),
        )
    }

    /// The progress of the export of the dialog; `cancel` asks it to stop (it stops before the first rename).
    #[must_use]
    pub fn export_progress(&self, cancel: bool) -> Value {
        use std::sync::atomic::Ordering::SeqCst;
        if cancel {
            self.exp.cancel.store(true, SeqCst);
        }
        json!({"busy": self.exp.busy.load(SeqCst), "done": self.exp.done.load(SeqCst), "total": self.exp.total.load(SeqCst),
               "track": self.exp.track.lock().unwrap_or_else(|e| e.into_inner()).clone(),
               "copied": self.exp.copied.load(SeqCst) && !has("no-copied-signal")})
    }

    fn name_of(&self, g: &Gathered, id: &str) -> String {
        if id.is_empty() {
            return "Merged MIDI".into();
        }
        g.rows
            .iter()
            .find(|r| r.id == id)
            .map_or(id.to_string(), |r| r.name.clone())
    }

    fn state_for_fps(&self, st: &St, key: &Key, fps: &HashMap<Key, u64>) -> State {
        let used = match key.1 {
            Kind::Spike => st.used[0],
            Kind::Audio => st.used[1],
            _ => true,
        };
        let has_hits =
            fps.keys().any(|k| k.0 == key.0 && k.1 == Kind::Midi) || key.1 == Kind::Merged && !fps.is_empty();
        if has_hits && key.1.is_wav() && !used {
            return State::Off;
        }
        let want = fps.get(key).copied();
        let ready = st.ready.get(key).map(|r| (r.fp, r.prepared.len()));
        let failed = st.failed.get(key).filter(|f| Some(f.0) == want).map(|f| f.1.as_str());
        state_of(key.1, used, want, ready, failed, None, limit())
    }

    /// Counters for the check: (cycles, jobs).
    #[must_use]
    pub fn counters(&self) -> (u64, u64) {
        let st = self.lock();
        (st.cycles, st.jobs)
    }

    /// A wake that changed nothing (the same hits, clips, tempo and names) must not leave the handles on `preparing` for the quiet time: one look
    /// with no job; when the wanted state is the one of the last pass the handles are clean again.
    fn settle_dirty(self: &Arc<Self>) {
        let seen = {
            let st = self.lock();
            if st.wake_seq == st.clean_seq || st.cycles == 0 {
                return;
            }
            st.wake_seq
        };
        let Some(g) = self.gather(true) else { return };
        let fps = self.fps(&g);
        {
            let mut st = self.lock();
            if st.want != fps {
                return;
            }
            st.clean_seq = seen;
        }
        self.push();
    }

    // one pass: look at the rows, set the wanted fps, make what is due
    fn cycle(self: &Arc<Self>, midi_due: bool, wav_due: bool) {
        let seen = self.lock().wake_seq;
        let Some(g) = self.gather(true) else { return };
        let fps = self.fps(&g);
        let Some(exports) = self.exports_dir() else {
            self.lock().no_folder = true;
            self.push();
            return;
        };
        let prepared = exports.join(PREPARED_DIR);
        let mut moved: Option<(PathBuf, Vec<PathBuf>)> = None;
        {
            let mut st = self.lock();
            st.no_folder = false;
            // #599 round 2: the folder of the prepared files changed (the project moved): the audio sets of the OLD folder go first, by their exact paths
            if let Some(old) = st.prepared_dir.replace(prepared.clone()).filter(|o| *o != prepared) {
                let keys: Vec<Key> = st
                    .ready
                    .iter()
                    .filter(|(k, r)| k.1.is_wav() && r.prepared.iter().all(|p| p.parent() == Some(old.as_path())))
                    .map(|(k, _)| k.clone())
                    .collect();
                let mut ps: Vec<PathBuf> = Vec::new();
                for k in keys {
                    if let Some(r) = st.ready.remove(&k) {
                        ps.extend(r.prepared);
                    }
                }
                moved = Some((old, ps));
            }
            st.cycles += 1;
            st.clean_seq = seen;
            st.meta = g
                .rows
                .iter()
                .map(|r| {
                    (
                        r.id.clone(),
                        r.name.clone(),
                        r.srcs.iter().map(|s| s.key.clone()).collect(),
                    )
                })
                .collect();
            update_books(&mut st, &fps);
        }
        if let Some((old, ps)) = moved {
            let (removed, _, failed, _) = remove_sets(&old, &ps, None);
            crate::session().log(
                json!({"event": "prepare_released", "why": "moved", "removed": removed, "failed": failed}).to_string(),
            );
        }
        self.push();
        let keep: HashSet<PathBuf> = {
            let st = self.lock();
            st.ready.values().flat_map(|r| r.prepared.iter().cloned()).collect()
        };
        if has("user-file") {
            plant_user_file(&exports, &g);
        }
        clean_prepared(&prepared, &keep);
        let mut order: Vec<Key> = Vec::new();
        for kind in [Kind::Midi, Kind::Merged, Kind::Spike, Kind::Audio] {
            for r in std::iter::once(None).chain(g.rows.iter().map(Some)) {
                let key = (r.map_or(String::new(), |r| r.id.clone()), kind);
                if (kind == Kind::Merged) == r.is_none() && fps.contains_key(&key) {
                    order.push(key);
                }
            }
        }
        for key in order {
            let due = if key.1.is_wav() { wav_due } else { midi_due };
            let need = {
                let st = self.lock();
                let fp = fps[&key];
                // #599: no editor is open: the audio sets are not made again (the next open makes them)
                !(key.1.is_wav() && st.released)
                    && !st.ready.get(&key).is_some_and(|r| r.fp == fp)
                    && !st.failed.get(&key).is_some_and(|f| failed_blocks(f, fp))
            };
            if !due || !need {
                continue;
            }
            if stopped() {
                return;
            }
            self.job(&g, &key, fps[&key], &exports, &prepared);
        }
        self.note_reopened();
        self.push();
    }

    /// #599: an editor of the document opened (counted). It cancels a grace period that runs, with no file touched and no state changed; when the sets were
    /// already removed, the kinds that were in use are made again by themselves (no press; `used` stayed), at once, with no quiet time. The fault run
    /// `no-reopen` keeps the document released (the sets never come back).
    pub fn editors_opened(self: &Arc<Self>) {
        let was = {
            let mut st = self.lock();
            st.open_count += 1;
            st.closed_at = None;
            Self::unrelease(&mut st)
        };
        if was {
            self.wake();
            self.kick();
        }
    }

    /// #599: an editor of the document closed. The last one starts the grace period; when it is over with no editor open, the worker removes the prepared AUDIO
    /// sets (spike, audio spike). The close does no file work. MIDI sets stay. The fault run `no-release` does nothing.
    pub fn editors_closed(self: &Arc<Self>) {
        if has("no-release") {
            return;
        }
        {
            let mut st = self.lock();
            st.open_count = st.open_count.saturating_sub(1);
            if st.open_count == 0 {
                st.closed_at = Some(Instant::now());
            }
        }
        self.wake_worker_only();
    }

    /// #599: a user action that only an open editor can make (a press on a handle, a take, an export) proves an editor even when the count missed it: a release
    /// is cancelled, and with no editor counted the grace period starts again from now.
    fn prove_open(self: &Arc<Self>) {
        let was = {
            let mut st = self.lock();
            st.closed_at = (st.open_count == 0).then(Instant::now);
            Self::unrelease(&mut st)
        };
        if was {
            self.wake();
            self.kick();
        }
    }

    /// How many editors are counted open (the unit tests of the count).
    #[cfg(test)]
    pub(crate) fn open_editors(&self) -> usize {
        self.lock().open_count
    }

    /// Under the lock: the audio sets are wanted again. True when they had been removed (the work starts at once).
    fn unrelease(st: &mut St) -> bool {
        if has("no-reopen") {
            return false;
        }
        let was = std::mem::replace(&mut st.released, false);
        if was {
            // the time since the removal is no wait of the watchdog: it counts from now
            let now = Instant::now();
            st.reopen = (st.removed_wav > 0).then_some((now, st.removed_wav));
            for t in st.pending_since.values_mut() {
                *t = now;
            }
        }
        was
    }

    /// The worker looks at the books at its next tick; nothing else changes (no quiet time is started).
    fn wake_worker_only(self: &Arc<Self>) {
        if self.lock().started {
            self.cv.notify_all();
        }
    }

    /// #599: one tick of the worker at time `now`: when no editor was open for the whole grace period, the audio sets go.
    fn release_tick(self: &Arc<Self>, now: Instant) {
        let due = {
            let st = self.lock();
            !st.released
                && st.open_count == 0
                && st
                    .closed_at
                    .is_some_and(|c| now.saturating_duration_since(c) >= grace())
        };
        if due {
            self.release_sets(false, None);
        }
    }

    /// #599: the unload: let a running take or export end (at most `hold_wait`), then remove the audio sets with no grace, for at most `work` (the worker
    /// must end inside the 4 s of `stop_all`). A set that a hold keeps, or that the deadline leaves, stays on the disk: `clean_prepared` removes it at the next
    /// open of that project.
    fn release_at_unload(self: &Arc<Self>, hold_wait: Duration, work: Duration) {
        let t0 = Instant::now();
        while self.holds.load(std::sync::atomic::Ordering::SeqCst) != 0 && t0.elapsed() < hold_wait {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.release_sets(true, Some(Instant::now() + work));
    }

    /// #599: remove the prepared AUDIO sets that the books hold: the exact files of the plugin's own sets inside its own `.prepared/` folder, nothing
    /// else (no pattern, no recursion; see `remove_sets`). Never while a take or an export holds the sets (then it tries again at the next tick of the
    /// worker). The sets leave the books FIRST, under the lock, so no handle says "ready" for a file that is going and a take or export that starts now
    /// finds the set missing and waits for the new one. `unload`: the library is about to leave; the stop sign is set, so no job runs. A failed removal is
    /// logged and harmless (the next pass of the worker removes every file that no ready set holds).
    fn release_sets(self: &Arc<Self>, unload: bool, deadline: Option<Instant>) {
        let t0 = Instant::now();
        let (dir, taken) = {
            let mut st = self.lock();
            if self.holds.load(std::sync::atomic::Ordering::SeqCst) != 0
                || (!unload && (st.released || st.open_count != 0))
            {
                return;
            }
            st.released = true; // from now no audio set is made until an editor is open again
            let Some(dir) = st.prepared_dir.clone() else { return };
            let keys: Vec<Key> = st.ready.keys().filter(|k| k.1.is_wav()).cloned().collect();
            if keys.is_empty() {
                return;
            }
            if !unload {
                st.removed_wav = keys.len();
            }
            let mut taken: Vec<PathBuf> = Vec::new();
            for k in keys {
                if let Some(r) = st.ready.remove(&k) {
                    taken.extend(r.prepared);
                }
            }
            (dir, taken)
        };
        let (removed, bytes, failed, left) = remove_sets(&dir, &taken, deadline);
        crate::session().log(
            json!({"event": "prepare_released", "why": if unload { "unload" } else { "closed" }, "removed": removed, "bytes": bytes,
                "failed": failed, "left": left, "ms": t0.elapsed().as_millis() as u64, "unix_ns": crate::now_ns().to_string()})
            .to_string(),
        );
        if !unload {
            self.push();
        }
    }

    /// #599: after an open that brought the audio sets back: when every wanted audio set is ready again, one row says how long it took.
    fn note_reopened(&self) {
        let (since, n) = {
            let st = self.lock();
            let Some((since, n)) = st.reopen else { return };
            let all = st
                .want
                .iter()
                .filter(|(k, _)| k.1.is_wav())
                .all(|(k, fp)| st.ready.get(k).is_some_and(|r| r.fp == *fp));
            if !all || st.released {
                return;
            }
            (since, n)
        };
        self.lock().reopen = None;
        crate::session().log(
            json!({"event": "prepare_reopened", "sets": n, "ms": since.elapsed().as_millis() as u64, "unix_ns": crate::now_ns().to_string()})
                .to_string(),
        );
    }

    fn job(self: &Arc<Self>, g: &Gathered, key: &Key, fp: u64, exports: &Path, prepared: &Path) {
        {
            let mut st = self.lock();
            // the file name of this set is the file of another set: a fresh one is never overwritten (this job fails and is tried again); a stale one
            // is no longer ready, because its file is about to change (a take must not deliver the content of this set under that name)
            if let Some(out) = g.names.get(key).map(|n| prepared.join(n)) {
                if !has("no-held-check") {
                    match held_by_other(&st, key, &out) {
                        Held::Fresh => {
                            let tries = st.failed.get(key).filter(|f| f.0 == fp).map_or(1, |f| f.3 + 1);
                            st.failed.insert(
                                key.clone(),
                                (fp, "the file name is held by another set".into(), Instant::now(), tries),
                            );
                            drop(st);
                            self.push();
                            return;
                        }
                        Held::Stale(k) => {
                            st.ready.remove(&k);
                        }
                        Held::No => {}
                    }
                }
            }
            st.busy = Some((key.clone(), Instant::now()));
            st.jobs += 1;
        }
        self.push();
        if has("forever") {
            // the fault run: the job never ends; the state must say so after the watchdog
            while Arc::strong_count(self) > 1 && !stopped() {
                std::thread::sleep(Duration::from_millis(100));
            }
            return;
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(g, key, exports, prepared)))
            .unwrap_or_else(|_| Err("the preparation panicked".into()));
        let mut st = self.lock();
        st.busy = None;
        match r {
            Ok(prep) => {
                st.failed.remove(key);
                st.pending_since.remove(key);
                st.ready.insert(key.clone(), Ready { fp, prepared: prep });
            }
            Err(why) => {
                let tries = st.failed.get(key).filter(|f| f.0 == fp).map_or(1, |f| f.3 + 1);
                st.failed.insert(key.clone(), (fp, why, Instant::now(), tries));
                st.pending_since.remove(key); // the failure is the state now; the watchdog counts from the next change
            }
        }
        drop(st);
        self.push();
    }
}

/// The check of the items of the page against the ids of the live rows (one place for the full check and the quick poll).
fn check_item_list(live_ids: &[&str], items: &[Value]) -> Result<Vec<(String, Kind)>, (u16, String)> {
    if items.is_empty() || items.len() > 2048 {
        return Err((400, "items must list 1 to 2048 entries".into()));
    }
    let mut out = Vec::new();
    for it in items {
        let Some(o) = it.as_object() else {
            return Err((400, "an item is {row, kind}".into()));
        };
        if o.keys().any(|k| k != "row" && k != "kind") && !has("trust-name") {
            return Err((400, "an item has only a row and a kind".into()));
        }
        let kind = o.get("kind").and_then(Value::as_str).and_then(Kind::parse);
        let row = o.get("row").and_then(Value::as_str).unwrap_or("");
        let Some(kind) = kind else {
            return Err((400, "an item needs a kind: midi, spike, audio or merged".into()));
        };
        let live = live_ids.contains(&row);
        if (kind == Kind::Merged) != row.is_empty() || (!row.is_empty() && !live && !has("any-row")) {
            return Err((400, "unknown DAW track".into()));
        }
        if !out.contains(&(row.to_string(), kind)) {
            out.push((row.to_string(), kind)); // the same row and kind twice is one file
        }
    }
    Ok(out)
}

struct BusyGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Copy `src` to `dst` in pieces of 1 MiB, looking at the cancel flag and the stop sign between them. `dst` is created new (an existing file of that name is never
/// followed or cut); a failed or cancelled copy removes the `dst` it made.
fn copy_file(src: &Path, dst: &Path, cancel: &std::sync::atomic::AtomicBool) -> Result<(), CopyErr> {
    use std::io::{Read, Write};
    let mut a = std::fs::File::open(src).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            CopyErr::Missing
        } else {
            CopyErr::Other(format!("{}: {e}", src.display()))
        }
    })?;
    let mut b = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| CopyErr::Other(format!("{}: {e}", dst.display())))?;
    let r = (|| -> Result<(), CopyErr> {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(CopyErr::Cancelled);
            }
            checkpoint().map_err(CopyErr::Other)?;
            let n = a.read(&mut buf).map_err(|e| CopyErr::Other(e.to_string()))?;
            if n == 0 {
                break;
            }
            b.write_all(&buf[..n]).map_err(|e| CopyErr::Other(e.to_string()))?;
        }
        b.sync_all().map_err(|e| CopyErr::Other(e.to_string()))
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(dst);
    }
    r
}

/// The hits of the row that the song map leaves out: (in no clip, before song 0). The same `to_song` as the files.
#[must_use]
pub fn left_out(row: &RowIn) -> (usize, usize) {
    row.srcs.iter().fold((0, 0), |(a, b), s| {
        let regions = regions_of(row, &s.key);
        if regions.is_empty() {
            return (a, b);
        }
        let c = to_song(&s.events, &on_samples(&regions, s.rate)).1;
        (a + c.no_region, b + c.before_start)
    })
}

/// True when a new file of `size` bytes is over [`FILE_CAP_BYTES`], or would take `.prepared/` (holding `others` bytes
/// besides the file it replaces) over [`CAP_BYTES`].
#[must_use]
pub fn over_cap(others: u64, size: u64) -> bool {
    size > FILE_CAP_BYTES || others.saturating_add(size) > CAP_BYTES
}

const TOO_LARGE: &str = "prepared files too large (limit 2 GiB each, 16 GiB)";
const DISK_FULL: &str = "disk full: free space for the prepared files";

/// The bytes this user can still write on the volume of `dir`; no answer of the system: no limit (the write then fails
/// with the error of the system).
fn free_bytes(dir: &Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return u64::MAX;
    };
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a C string and room for one `statvfs`, which a return of 0 has filled.
    unsafe {
        if libc::statvfs(path.as_ptr(), st.as_mut_ptr()) != 0 {
            return u64::MAX;
        }
        let st = st.assume_init();
        u64::from(st.f_bavail).saturating_mul(st.f_frsize)
    }
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Remove from `.prepared/` every file that no ready set holds (an old set, a temporary file, a set of a row that is gone).
fn clean_prepared(prepared: &Path, keep: &HashSet<PathBuf>) {
    for e in std::fs::read_dir(prepared).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_file() && !keep.contains(&p) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Who holds the prepared path `out` besides `key`: a ready set that is still the wanted state (`Fresh`), one that is stale (`Stale`), or nobody.
enum Held {
    Fresh,
    Stale(Key),
    No,
}

fn held_by_other(st: &St, key: &Key, out: &Path) -> Held {
    for (k, r) in &st.ready {
        if k != key && r.prepared.iter().any(|p| p == out) {
            return if st.want.get(k) == Some(&r.fp) {
                Held::Fresh
            } else {
                Held::Stale(k.clone())
            };
        }
    }
    Held::No
}

/// The books after a pass looked at the rows: `want` is what the files must be made from now. A change of the wanted state starts the watchdog again
/// (S10); sets of rows that are gone or kinds that are off leave the books (their files are removed from `.prepared/` by the pass).
fn update_books(st: &mut St, fps: &HashMap<Key, u64>) {
    for (k, fp) in fps {
        let fresh = st.ready.get(k).is_some_and(|r| r.fp == *fp);
        if fresh {
            st.pending_since.remove(k);
        } else if st.want.get(k) != Some(fp) {
            st.pending_since.insert(k.clone(), Instant::now());
        } else {
            st.pending_since.entry(k.clone()).or_insert_with(Instant::now);
        }
    }
    st.want = fps.clone();
    st.pending_since.retain(|k, _| fps.contains_key(k));
    st.ready.retain(|k, _| fps.contains_key(k));
    st.failed.retain(|k, _| fps.contains_key(k));
}

/// Hard-link the prepared file `src` into `dir` under its name. The same file (the same inode) already there is reused; another file of that
/// name is never replaced: the new name is numbered (`Snare_spike 2.mid`). Nothing in `dir` is ever deleted. No copy fallback: a failed link
/// is an error.
///
/// # Errors
///
/// The text of the failure.
pub fn deliver(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    deliver_with(src, dir, &|a, b| {
        if has("no-hard-link") {
            Err(std::io::Error::other("hard links are not allowed here"))
        } else {
            std::fs::hard_link(a, b)
        }
    })
}

/// True when `a` and `b` hold the same bytes (the size first).
fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let (Ok(n), Ok(m)) = (fa.read(&mut x), fb.read(&mut y)) else {
            return false;
        };
        if n != m || x[..n] != y[..m] {
            return false;
        }
        if n == 0 {
            return true;
        }
    }
}

/// [`deliver`] with the way of linking given. When the link fails (a volume without hard links, exFAT or a network disk), the file is COPIED to a
/// temporary name in `dir` and renamed; a name is still never replaced. The same file already there is the same inode or, when inodes cannot
/// match, the same bytes. An error only when the copy fails too.
///
/// # Errors
///
/// The text of the failure.
pub fn deliver_with(
    src: &Path,
    dir: &Path,
    link: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "the prepared file has no name".to_string())?;
    let (stem, ext) = name.rsplit_once('.').map_or((name, ""), |(a, b)| (a, b));
    let sm = std::fs::metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for n in 1..10_000u32 {
        let cand = match (n, ext.is_empty()) {
            (1, _) => name.to_string(),
            (_, true) => format!("{stem} {n}"),
            (_, false) => format!("{stem} {n}.{ext}"),
        };
        let p = dir.join(&cand);
        match std::fs::symlink_metadata(&p) {
            Ok(m) => {
                if (m.ino() == sm.ino() && m.dev() == sm.dev()) || same_bytes(src, &p) {
                    return Ok(std::fs::canonicalize(&p).unwrap_or(p));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if link(src, &p).is_ok() {
                    return Ok(std::fs::canonicalize(&p).unwrap_or(p));
                }
                let tmp = dir.join(format!(".{cand}.tmp"));
                let copied = std::fs::copy(src, &tmp).map_err(|e| format!("could not copy to {}: {e}", p.display()));
                if let Err(e) = copied {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
                std::fs::rename(&tmp, &p).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("could not copy to {}: {e}", p.display())
                })?;
                return Ok(std::fs::canonicalize(&p).unwrap_or(p));
            }
            Err(e) => return Err(format!("{}: {e}", p.display())),
        }
    }
    Err("too many files of that name".into())
}

/// The scenario `user-file` of the check: a file of the user, with known bytes, lies in `Exports/` under the name of a row's MIDI file before the
/// first set is made. Nothing of the preparation may change it.
fn plant_user_file(exports: &Path, g: &Gathered) {
    for r in &g.rows {
        let name = format!("{}_spike.mid", r.name);
        let p = exports.join(&name);
        if !p.exists() {
            let _ = std::fs::write(&p, format!("USER FILE {name}").as_bytes());
        }
    }
}

/// Make the set of `key` in `.prepared/` and nowhere else: written under a temporary name, then renamed, so a file that was delivered (linked
/// into `Exports/Dragged/`) keeps its content. Returns the prepared paths.
fn make(g: &Gathered, key: &Key, exports: &Path, prepared: &Path) -> Result<Vec<PathBuf>, String> {
    make_with(g, key, exports, prepared, &free_bytes)
}

/// [`make`] with the answer of the free space given.
fn make_with(
    g: &Gathered,
    key: &Key,
    exports: &Path,
    prepared: &Path,
    free: &dyn Fn(&Path) -> u64,
) -> Result<Vec<PathBuf>, String> {
    checkpoint()?;
    std::fs::create_dir_all(prepared).map_err(|e| format!("{}: {e}", prepared.display()))?;
    let row = g.rows.iter().find(|r| r.id == key.0);
    #[cfg(test)]
    if row.is_some_and(|r| r.name.starts_with("SLOWJOB")) {
        // the test of the stop: a long job whose loop looks at the stop sign
        for _ in 0..1000 {
            checkpoint()?;
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let name = g.names.get(key).cloned().ok_or("the row is gone")?;
    // the name is one safe component (`file_stems`); nothing that is not inside the folder is ever written
    let out = prepared.join(&name);
    let tmp = prepared.join(format!("{name}.tmp"));
    if out.parent() != Some(prepared) || tmp.parent() != Some(prepared) {
        return Err("the name is not allowed".into());
    }
    let others = dir_size(prepared).saturating_sub(std::fs::metadata(&out).map_or(0, |m| m.len()));
    if let (true, Some(r)) = (key.1.is_wav(), row) {
        let need = estimate_bytes(r);
        if over_cap(others, need) {
            return Err(TOO_LARGE.into());
        }
        if need > free(prepared).saturating_sub(DISK_RESERVE_BYTES) {
            return Err(DISK_FULL.into());
        }
    }
    match (key.1, row) {
        (Kind::Midi, Some(r)) => write_midi_row(r, &g.map, &tmp)?,
        (Kind::Spike, Some(r)) => write_spike_row(r, &tmp)?,
        (Kind::Audio, Some(r)) => write_audio_row(r, &tmp)?,
        (Kind::Merged, _) => write_merged(&g.rows, &g.map, &tmp)?,
        _ => return Err("the row is gone".into()),
    }
    let size = std::fs::metadata(&tmp).map_or(0, |m| m.len());
    if over_cap(others, size) {
        let _ = std::fs::remove_file(&tmp);
        return Err(TOO_LARGE.into());
    }
    std::fs::rename(&tmp, &out).map_err(|e| format!("{}: {e}", out.display()))?;
    if has("link-exports") {
        // the fault run: the old behaviour, a link in Exports/ under the final name that replaces a file of the user
        let fin = exports.join(&name);
        let _ = std::fs::remove_file(&fin);
        let _ = std::fs::hard_link(&out, &fin);
    }
    Ok(vec![out])
}

fn worker(weak: &Weak<Prep>) {
    loop {
        std::thread::sleep(Duration::from_millis(150));
        if stopped() {
            // #599: the library is about to leave: the audio sets go too (after a running export or take let them go: it stops at its next checkpoint)
            if let Some(p) = weak.upgrade() {
                p.release_at_unload(Duration::from_millis(1500), Duration::from_secs(1));
            }
            return;
        }
        let Some(p) = weak.upgrade() else { return };
        if p.tempo_changed() {
            p.wake();
        }
        {
            // a failed set is tried again after its back-off
            let mut st = p.lock();
            let due = st
                .failed
                .iter()
                .any(|(k, f)| st.want.get(k) == Some(&f.0) && f.2.elapsed() >= backoff(f.3));
            if due {
                st.midi_pending = true;
                st.wav_pending = true;
                let ago = Instant::now().checked_sub(Duration::from_secs(60));
                st.first = ago;
                st.last = ago;
            }
        }
        let need_push = {
            let mut st = p.lock();
            let need = st.wake_seq != st.pushed_seq;
            st.pushed_seq = st.wake_seq;
            need
        };
        if need_push {
            p.push();
        }
        p.release_tick(Instant::now());
        let (midi, wav) = {
            let st = p.lock();
            let (Some(first), Some(last)) = (st.first, st.last) else {
                continue;
            };
            let now = Instant::now();
            let quiet = now.duration_since(last);
            let waited = now.duration_since(first);
            let m = st.midi_pending
                && (quiet >= Duration::from_millis(quiet_ms(false)) || waited >= Duration::from_secs(5));
            let w =
                st.wav_pending && (quiet >= Duration::from_millis(quiet_ms(true)) || waited >= Duration::from_secs(10));
            (m, w)
        };
        if p.page.job_running() {
            continue;
        }
        if !(midi || wav) {
            p.settle_dirty();
            continue;
        }
        {
            let mut st = p.lock();
            // cleared before the pass: a wake during it starts the next one
            if midi {
                st.midi_pending = false;
            }
            if wav {
                st.wav_pending = false;
            }
            if !st.midi_pending && !st.wav_pending {
                st.first = None;
                st.last = None;
            }
        }
        p.cycle(midi, wav);
    }
}

fn quiet_ms(wav: bool) -> u64 {
    if has("no-debounce") {
        return 0;
    }
    let base = crate::test_switch("DS_ARA_PREPARE_QUIET_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok());
    match (base, wav) {
        (Some(b), false) => b,
        (Some(b), true) => b * 3,
        (None, false) => 800,
        (None, true) => 3000,
    }
}

#[cfg(test)]
mod tests {
    /// #745: the delivered state of the handles: none before a delivery, current while the hits are those of the delivery, changed after a
    /// change (or while the worker has not looked at a change yet), and the fault run keeps it current.
    #[test]
    fn the_delivered_state_follows_the_hits_of_the_last_delivery() {
        assert_eq!(delivered_word(None, 5, false, false), "none");
        assert_eq!(delivered_word(None, 5, true, false), "none");
        assert_eq!(delivered_word(Some(5), 5, false, false), "current");
        assert_eq!(delivered_word(Some(5), 6, false, false), "changed");
        assert_eq!(
            delivered_word(Some(5), 5, true, false),
            "changed",
            "a change the worker has not seen yet counts"
        );
        assert_eq!(delivered_word(Some(5), 6, true, true), "current", "the fault run");
        let mut fps = HashMap::new();
        assert_eq!(delivery_sig(&fps), 0);
        fps.insert((String::new(), Kind::Merged), 42);
        fps.insert(("a".to_string(), Kind::Midi), 7);
        assert_eq!(delivery_sig(&fps), 42);
    }

    use super::*;

    fn clip(src: &str, a: f64, b: f64, s: f64, k: f64) -> Clip {
        Clip {
            src: src.into(),
            a,
            b,
            s,
            k,
            name: None,
        }
    }

    fn src(key: &str, ts: &[f64], rate: u32) -> SrcIn {
        SrcIn {
            key: key.into(),
            events: ts.iter().map(|t| json!({"t": t, "v": 90})).collect(),
            rate,
            wav: None,
        }
    }

    fn row(id: &str, name: &str, clips: Vec<Clip>, srcs: Vec<SrcIn>) -> RowIn {
        RowIn {
            id: id.into(),
            name: name.into(),
            clips,
            srcs,
            note: 38,
        }
    }

    #[test]
    fn a_row_with_two_sources_gives_one_list_with_the_hits_of_all_clips_at_their_song_positions() {
        let r = row(
            "q1",
            "Snare",
            vec![clip("a", 0.0, 4.0, 10.0, 1.0), clip("b", 2.0, 6.0, 20.0, 1.0)],
            vec![src("a", &[1.0, 5.0], 48_000), src("b", &[1.0, 3.0], 48_000)],
        );
        let t: Vec<f64> = mapped_events(&r).iter().map(|e| e["t"].as_f64().unwrap()).collect();
        // a: 1 -> 11 (5 is outside the clip); b: 1 is before the slice, 3 -> 21
        assert_eq!(t, vec![11.0, 21.0]);
        assert_eq!(row_end(&r), Some(24.0));
    }

    /// #629: two clips of one row that overlap in the song hold the same hit twice (each file has its own copy of it): the row has ONE hit
    /// there, so the merged MIDI has one note and the spike file one spike, not two notes at the same time.
    #[test]
    fn two_overlapping_clips_give_one_hit_at_the_same_song_sample() {
        let r = row(
            "q1",
            "Snare",
            vec![clip("a", 0.0, 8.0, 0.0, 1.0), clip("b", 0.0, 8.0, 4.0, 1.0)],
            // a: 4.83 s in the song; b: 0.83 s in the file, 4.83 s in the song; and one hit each of their own
            vec![src("a", &[2.0, 4.83], 48_000), src("b", &[0.83, 6.0], 48_000)],
        );
        let t: Vec<f64> = mapped_events(&r).iter().map(|e| e["t"].as_f64().unwrap()).collect();
        assert_eq!(t.len(), 3, "{t:?}");
        assert!((t[1] - 4.83).abs() < 1e-9 && t[2] > 9.0, "{t:?}");
    }

    /// A constant 10 s file of 48 kHz: a snippet of it has the level of the file, so two snippets on one another show as double.
    fn flat_wav(path: &Path) {
        let spec = WavSpec {
            sample_rate: 48_000,
            channels: 1,
            format: WavFormat::Float32,
            extensible: false,
            channel_mask: 0,
        };
        write_wav(path, &spec, &vec![0.25f32; 480_000], None).unwrap();
    }

    fn peak_of(path: &Path) -> f32 {
        let (v, _) = read_wav_mono(path, MixMode::Ffmpeg).unwrap();
        v.iter().fold(0.0f32, |m, x| m.max(x.abs()))
    }

    /// #635: the audio spikes follow the rule of #629: the hit that two overlapping clips of one row both hold is ONE snippet, at the
    /// level of a single hit, whether the clips are of one source or of two.
    #[test]
    fn two_overlapping_clips_give_one_audio_snippet_at_the_level_of_one_hit() {
        let _serial = serial(); // the sum of two sources looks at the process-wide stop sign
        reset_stop();
        let d = std::env::temp_dir().join(format!("ds-prep-635-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (wa, wb) = (d.join("a.wav"), d.join("b.wav"));
        flat_wav(&wa);
        flat_wav(&wb);
        let with_wav = |key: &str, ts: &[f64], w: &Path| SrcIn {
            wav: Some(w.to_path_buf()),
            ..src(key, ts, 48_000)
        };
        // the hit is at 2 s in file a and at 2 s in file b; both clips put it at 2 s in the song
        let one = row(
            "q1",
            "S",
            vec![clip("a", 0.0, 8.0, 0.0, 1.0)],
            vec![with_wav("a", &[2.0], &wa)],
        );
        let two = row(
            "q1",
            "S",
            vec![clip("a", 0.0, 8.0, 0.0, 1.0), clip("b", 0.0, 8.0, 0.0, 1.0)],
            vec![with_wav("a", &[2.0], &wa), with_wav("b", &[2.0], &wb)],
        );
        let same = row(
            "q1",
            "S",
            vec![clip("a", 0.0, 8.0, 0.0, 1.0), clip("a", 0.0, 8.0, 0.0, 1.0)],
            vec![with_wav("a", &[2.0], &wa)],
        );
        let (o1, o2, o3) = (d.join("o1.wav"), d.join("o2.wav"), d.join("o3.wav"));
        write_audio_row(&one, &o1).unwrap();
        write_audio_row(&two, &o2).unwrap();
        write_audio_row(&same, &o3).unwrap();
        let single = peak_of(&o1);
        assert!(single > 0.0, "the reference has a snippet");
        assert_eq!(peak_of(&o2), single, "two sources");
        assert_eq!(peak_of(&o3), single, "one source, two clips");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_source_in_two_rows_delivers_only_the_clips_of_its_own_row() {
        let a = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 0.0, 1.0)],
            vec![src("x", &[1.0, 5.0], 48_000)],
        );
        let b = row(
            "q2",
            "B",
            vec![clip("x", 4.0, 6.0, 8.0, 1.0)],
            vec![src("x", &[1.0, 5.0], 48_000)],
        );
        assert_eq!(mapped_events(&a).len(), 1);
        assert_eq!(mapped_events(&b)[0]["t"].as_f64(), Some(9.0));
    }

    #[test]
    fn a_stretched_clip_follows_its_factor() {
        let r = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 1.0, 2.0)],
            vec![src("x", &[1.0], 48_000)],
        );
        assert_eq!(mapped_events(&r)[0]["t"].as_f64(), Some(3.0));
    }

    #[test]
    fn hostile_row_names_give_one_safe_stem_each_and_equal_names_are_numbered() {
        let long = "x".repeat(300);
        let names = ["../x", "/abs", "", long.as_str(), "Snare", "snare"];
        let rows: Vec<RowIn> = names
            .iter()
            .enumerate()
            .map(|(i, n)| row(&format!("q{i}"), n, vec![], vec![]))
            .collect();
        let s = stems(&rows);
        for r in &rows {
            let stem = &s[&r.id];
            assert!(
                !stem.contains('/') && !stem.starts_with('.') && !stem.is_empty(),
                "{stem}"
            );
            assert!(stem.len() <= crate::deliver::STEM_BYTES + 8, "{stem}");
            assert_eq!(Path::new(&file_name(stem, Kind::Midi)).components().count(), 1);
        }
        assert_ne!(s["q4"], s["q5"], "Snare and snare differ by a number");
    }

    #[test]
    fn the_merged_name_is_fixed_and_numbered_when_a_row_has_it() {
        let rows = vec![row("q1", MERGED_STEM, vec![], vec![])];
        let s = stems(&rows);
        assert_eq!(s["q1"], MERGED_STEM);
        assert_eq!(s["~merged"], format!("{MERGED_STEM} (2)"));
    }

    #[test]
    fn every_input_of_a_file_changes_its_fp_and_an_input_it_does_not_read_does_not() {
        let base = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 0.0, 1.0)],
            vec![src("x", &[0.5], 48_000)],
        );
        let fp = |r: &RowIn, k: Kind, tempo: &str| fingerprint(r, k, "A", tempo, 0);
        let m0 = fp(&base, Kind::Midi, "t");
        let mut moved = base.clone();
        moved.clips[0].s = 1.0;
        assert_ne!(fp(&moved, Kind::Midi, "t"), m0, "a moved clip");
        let mut edited = base.clone();
        edited.srcs[0].events[0]["t"] = json!(0.6);
        assert_ne!(fp(&edited, Kind::Midi, "t"), m0, "a moved hit");
        let mut vel = base.clone();
        vel.srcs[0].events[0]["v"] = json!(10);
        assert_ne!(fp(&vel, Kind::Midi, "t"), m0, "a velocity changes the MIDI file");
        assert_eq!(
            fp(&vel, Kind::Spike, ""),
            fp(&base, Kind::Spike, ""),
            "but not the spike file"
        );
        assert_ne!(fp(&base, Kind::Midi, "u"), m0, "the tempo");
        let mut note = base.clone();
        note.note = 40;
        assert_ne!(fp(&note, Kind::Midi, "t"), m0, "the note");
        assert_ne!(fingerprint(&base, Kind::Midi, "B", "t", 0), m0, "the stem");
    }

    /// #577: a note that a preset or a new default sets makes the MIDI set of the row and the merged set stale; the spike sets do not read it; and
    /// the export settings are no input of any set (the preparation reads none of them).
    #[test]
    fn a_changed_note_makes_the_midi_and_merged_sets_stale_and_the_export_settings_make_nothing() {
        let base = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 0.0, 1.0)],
            vec![src("x", &[0.5], 48_000)],
        );
        let mut other = base.clone();
        other.note = 40;
        let fp = |r: &RowIn, k: Kind| fingerprint(r, k, "A", "t", 0);
        assert_ne!(
            fp(&other, Kind::Midi),
            fp(&base, Kind::Midi),
            "the MIDI set of the row is stale"
        );
        assert_eq!(
            fp(&other, Kind::Spike),
            fp(&base, Kind::Spike),
            "the spike set does not read the note"
        );
        assert_eq!(fp(&other, Kind::Audio), fp(&base, Kind::Audio));
        // the merged set hashes the MIDI fingerprint of every row (see `fps`)
        let merged = |rows: &[&RowIn]| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for r in rows {
                fp(r, Kind::Midi).hash(&mut h);
            }
            h.finish()
        };
        assert_ne!(merged(&[&other]), merged(&[&base]), "the merged set is stale");
        // the export settings: no source of the preparation names them
        let src_text = include_str!("prepare.rs");
        for needle in [
            concat!("export", "_last"),
            concat!("export", "_compensate"),
            concat!("midi", "_mode"),
        ] {
            assert_eq!(src_text.matches(needle).count(), 0, "the preparation names {needle}");
        }
    }

    #[test]
    fn sources_of_different_rates_in_one_row_give_the_audio_error() {
        let r = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 0.0, 1.0), clip("y", 0.0, 2.0, 3.0, 1.0)],
            vec![src("x", &[1.0], 48_000), src("y", &[1.0], 44_100)],
        );
        assert_eq!(check_rates(&r), Err("clips have different sample rates".into()));
        let ok = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 0.0, 1.0)],
            vec![src("x", &[1.0], 48_000), src("y", &[1.0], 44_100)],
        );
        assert_eq!(
            check_rates(&ok),
            Ok(()),
            "a source with no clip of the row does not count"
        );
    }

    #[test]
    fn the_sum_of_two_signals_adds_sample_by_sample_and_keeps_the_longer_length() {
        assert_eq!(sum_signals(&[vec![1.0, 0.0, 0.5], vec![0.0, 2.0]]), vec![1.0, 2.0, 0.5]);
    }

    #[test]
    fn the_state_of_a_handle_follows_the_fp_and_never_stays_preparing() {
        let lim = Duration::from_secs(30);
        let st =
            |used, want, ready, failed: Option<&str>, pend| state_of(Kind::Spike, used, want, ready, failed, pend, lim);
        assert_eq!(st(true, None, None, None, None), State::None);
        assert_eq!(st(false, Some(1), None, None, None), State::Off);
        assert_eq!(st(true, Some(1), Some((1, 1)), None, None), State::Ready(1));
        assert_eq!(
            st(true, Some(2), Some((1, 1)), None, None),
            State::Preparing,
            "an older set is not ready"
        );
        assert_eq!(
            st(true, Some(2), Some((1, 1)), Some("no space"), None),
            State::Error("no space".into())
        );
        assert!(
            matches!(
                st(true, Some(2), None, None, Some(Duration::from_secs(31))),
                State::Error(_)
            ),
            "the watchdog"
        );
        assert_eq!(
            st(true, Some(2), None, None, Some(Duration::from_secs(5))),
            State::Preparing
        );
    }

    #[test]
    fn a_drag_of_more_than_the_bound_is_refused_with_a_reason() {
        assert_eq!(MAX_DRAG_FILES, 512);
        assert!(crate::deliver::drag_count_ok(512));
        assert!(!crate::deliver::drag_count_ok(513));
        assert!(!crate::deliver::drag_count_ok(0));
    }

    #[test]
    fn the_prepared_folder_and_each_of_its_files_are_bounded() {
        assert!(!over_cap(CAP_BYTES - 10, 10));
        assert!(over_cap(CAP_BYTES - 10, 11));
        assert!(!over_cap(0, FILE_CAP_BYTES));
        assert!(over_cap(0, FILE_CAP_BYTES + 1));
        assert!(over_cap(u64::MAX, 1), "no overflow");
    }

    #[test]
    fn the_prepared_folder_is_cleaned_of_files_no_set_holds() {
        let d = std::env::temp_dir().join(format!("ds-prep-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (keep, old) = (d.join("a_spike.mid"), d.join("gone_spike.mid"));
        std::fs::write(&keep, b"x").unwrap();
        std::fs::write(&old, b"x").unwrap();
        std::fs::write(d.join(".t.tmp"), b"x").unwrap();
        clean_prepared(&d, &HashSet::from([keep.clone()]));
        assert!(keep.exists() && !old.exists() && !d.join(".t.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// R4: a follower whose hits went stale while its audio was offline is derived again by the refresh of the preparation, so the file
    /// of its row holds the hits of the leader's edit; without the refresh (the fault run) the stored, stale hits are read.
    #[test]
    fn a_follower_row_carries_the_refreshed_hits_after_an_edit_of_its_leader() {
        use drumspike_app::{Service, ServiceConfig};
        use drumspike_core::io::{encode_wav, WavFormat, WavSpec};
        use drumspike_core::project::{add_track, build_source, new_project, save_project};
        let root = std::env::temp_dir().join(format!("ds-prep-follow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sr = 48_000u32;
        let kick = |onsets: &[f64]| -> Vec<f32> {
            let mut x = vec![0.0f64; (3.5 * f64::from(sr)) as usize];
            for &t0 in onsets {
                let i0 = (t0 * f64::from(sr)).round() as usize;
                let mut cum = 0.0;
                for k in 0..((0.4 * f64::from(sr)) as usize) {
                    if i0 + k >= x.len() {
                        break;
                    }
                    let t = k as f64 / f64::from(sr);
                    cum += 55.0 + 70.0 * (-t / 0.03).exp();
                    x[i0 + k] += (2.0 * std::f64::consts::PI * cum / f64::from(sr)).sin()
                        * (t / 0.0005).min(1.0)
                        * (-t / 0.12).exp()
                        * 0.7;
                }
            }
            x.iter().map(|&v| v as f32).collect()
        };
        let mut p = new_project(&root, "Follow").unwrap();
        let all = [0.25, 0.75, 1.25, 1.75, 2.25, 2.75];
        for (name, onsets) in [("lead", all.to_vec()), ("sub", all.iter().map(|t| t - 0.01).collect())] {
            let wav = root.join("daw").join(format!("{name}.wav"));
            std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
            let spec = WavSpec {
                sample_rate: sr,
                channels: 1,
                format: WavFormat::Float32,
                extensible: false,
                channel_mask: 0,
            };
            let x = kick(&onsets);
            std::fs::write(&wav, encode_wav(&spec, &x, None)).unwrap();
            let rec = build_source(&wav, &p.dir, "referenced").unwrap();
            let tr = add_track(&mut p, name, Some(rec), "kick", 36, Some("average")).unwrap();
            tr.sr = Some(i64::from(sr));
            tr.n_samples = Some(x.len() as i64);
            tr.duration = Some(x.len() as f64 / f64::from(sr));
            tr.color = Some("#e05555".into());
        }
        save_project(&mut p).unwrap();
        let svc = Service::new(ServiceConfig::default());
        svc.set_home(root.join("home"));
        let sid = svc.project_open(&p.dir.display().to_string()).unwrap()["sid"]
            .as_str()
            .unwrap()
            .to_string();
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}]))
            .unwrap();
        svc.track_set_follow(&sid, "sub", Some("lead")).unwrap();
        let wav = root.join("daw/sub.wav");
        let away = wav.with_extension("away");
        std::fs::rename(&wav, &away).unwrap();
        svc.project_get(&sid).unwrap();
        svc.events_set(
            &sid,
            "lead",
            &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}, {"t": 2.25, "v": 100}]),
        )
        .unwrap();
        std::fs::rename(&away, &wav).unwrap();
        svc.project_get(&sid).unwrap();
        let page = Arc::new(PageHandle::default());
        page.set(Some(svc.clone()));
        page.set_sid(Some(sid));
        let rows = Rows {
            rows: ["lead", "sub"]
                .iter()
                .map(|k| crate::rows::Row {
                    id: format!("q-{k}"),
                    name: (*k).into(),
                    srcs: vec![(*k).into()],
                    clips: vec![clip(k, 0.0, 3.5, 0.0, 1.0)],
                    colour: None,
                    daw_name: None,
                })
                .collect(),
            ..Rows::default()
        };
        let prep = Prep::new(
            page,
            Arc::new(move || rows.clone()),
            Arc::new(|| crate::tempo_ara::choose(None, "test", None)),
            Arc::new(HashMap::new),
        );
        let hits =
            |g: &Gathered, id: &str| -> usize { g.rows.iter().find(|r| r.id == id).unwrap().srcs[0].events.len() };
        let stale = prep.gather(false).unwrap();
        assert_eq!(
            hits(&stale, "q-sub"),
            2,
            "the stored follower still holds the old hits (the fault run reads them)"
        );
        let fresh = prep.gather(true).unwrap();
        assert_eq!(hits(&fresh, "q-lead"), 3);
        assert_eq!(
            hits(&fresh, "q-sub"),
            3,
            "the refresh derived the follower again: its row has the hit of the leader's edit"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------ round 2

    /// A document with two tracks `lead` and `sub` (kick-like bursts), no follow; the service, the sid and the folder of the files.
    fn two_tracks(tag: &str) -> (drumspike_app::Service, String, PathBuf) {
        use drumspike_app::{Service, ServiceConfig};
        use drumspike_core::io::{encode_wav, WavFormat, WavSpec};
        use drumspike_core::project::{add_track, build_source, new_project, save_project};
        let root = std::env::temp_dir().join(format!("ds-prep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sr = 48_000u32;
        let mut p = new_project(&root, "Two").unwrap();
        for name in ["lead", "sub"] {
            let wav = root.join("daw").join(format!("{name}.wav"));
            std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
            let spec = WavSpec {
                sample_rate: sr,
                channels: 1,
                format: WavFormat::Float32,
                extensible: false,
                channel_mask: 0,
            };
            let x = vec![0.1f32; (3.5 * f64::from(sr)) as usize];
            std::fs::write(&wav, encode_wav(&spec, &x, None)).unwrap();
            let rec = build_source(&wav, &p.dir, "referenced").unwrap();
            let tr = add_track(&mut p, name, Some(rec), "kick", 36, Some("average")).unwrap();
            tr.sr = Some(i64::from(sr));
            tr.n_samples = Some(x.len() as i64);
            tr.duration = Some(x.len() as f64 / f64::from(sr));
            tr.color = Some("#e05555".into());
        }
        save_project(&mut p).unwrap();
        let svc = Service::new(ServiceConfig::default());
        svc.set_home(root.join("home"));
        let sid = svc.project_open(&p.dir.display().to_string()).unwrap()["sid"]
            .as_str()
            .unwrap()
            .to_string();
        (svc, sid, root)
    }

    fn prep_of(svc: &drumspike_app::Service, sid: &str, root: &Path) -> Arc<Prep> {
        let page = Arc::new(PageHandle::default());
        page.set(Some(svc.clone()));
        page.set_sid(Some(sid.to_string()));
        let rows = Rows {
            rows: ["lead", "sub"]
                .iter()
                .map(|k| crate::rows::Row {
                    id: format!("q-{k}"),
                    name: (*k).into(),
                    srcs: vec![(*k).into()],
                    clips: vec![clip(k, 0.0, 3.5, 0.0, 1.0)],
                    colour: None,
                    daw_name: None,
                })
                .collect(),
            ..Rows::default()
        };
        let wavs: HashMap<String, (PathBuf, u32)> = ["lead", "sub"]
            .iter()
            .map(|k| ((*k).to_string(), (root.join("daw").join(format!("{k}.wav")), 48_000)))
            .collect();
        Prep::new(
            page,
            Arc::new(move || rows.clone()),
            Arc::new(|| crate::tempo_ara::choose(None, "test", None)),
            Arc::new(move || wavs.clone()),
        )
    }

    /// The stop sign of the workers is one flag for the whole process: the tests that set it and the tests that copy files run one after the other.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static L: Mutex<()> = Mutex::new(());
        L.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn it(row: &str, kind: &str) -> Value {
        json!({"row": row, "kind": kind})
    }

    /// M1c4 (#589): the export of the dialog copies the prepared files, byte for byte what a take delivers, under the same names; it replaces a file of the
    /// same name, never a folder or a protected file, writes nothing for a stale set and leaves no temporary file.
    #[test]
    fn the_export_of_the_dialog_copies_the_prepared_files_and_never_a_stale_set_a_folder_or_a_protected_file() {
        let _serial = serial();
        let (svc, sid, root) = two_tracks("export");
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}]))
            .unwrap();
        svc.events_set(&sid, "sub", &json!([{"t": 0.5, "v": 100}])).unwrap();
        let prep = prep_of(&svc, &sid, &root);
        // no worker thread: the test makes every pass itself (a worker that `export_to(.., true)` wakes would run its own pass next to the explicit ones and race
        // for the temporary file of a set: "write failed: No such file or directory", seen once in 12 runs)
        prep.lock().started = true;
        prep.cycle(true, true);
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let items = [it("q-lead", "midi"), it("q-sub", "midi")];
        // a file of the same name is replaced, and the count says so; the plan names the files
        std::fs::write(dest.join("lead_spike.mid"), b"OLD").unwrap();
        let names = prep.export_names(&items).unwrap();
        assert_eq!(
            names.iter().map(|n| n.2.as_str()).collect::<Vec<_>>(),
            ["lead_spike.mid", "sub_spike.mid"]
        );
        let got = prep.export_to(&items, &dest, &[], true).unwrap();
        assert_eq!((got["midi"].as_u64(), got["replaced"].as_u64()), (Some(2), Some(1)));
        let taken = prep
            .take(&[("q-lead".to_string(), Kind::Midi), ("q-sub".to_string(), Kind::Midi)])
            .unwrap();
        for (n, t) in ["lead_spike.mid", "sub_spike.mid"].iter().zip(&taken) {
            assert_eq!(
                std::fs::read(dest.join(n)).unwrap(),
                std::fs::read(t).unwrap(),
                "{n}: the bytes of the handle"
            );
        }
        assert!(
            std::fs::read_dir(&dest)
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")),
            "no temporary file is left"
        );
        // a wav kind that was never used: the first call starts it and the answer is 409 (the page asks again); nothing is written
        let wav = [it("q-lead", "spike")];
        let e = prep.export_to(&wav, &dest, &[], true).unwrap_err();
        assert_eq!(e.code, 409, "{e:?}");
        assert!(!dest.join("lead_spike.wav").exists());
        let t = Instant::now();
        loop {
            prep.cycle(true, true);
            match prep.export_to(&wav, &dest, &[], false) {
                Ok(_) => break,
                Err(e) => assert!(e.code == 409 && t.elapsed() < Duration::from_secs(20), "{e:?}"),
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        assert!(dest.join("lead_spike.wav").is_file());
        // a stale set: the hits changed, the pass has not run: 409 and the old file in the folder is not touched
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 2.25, "v": 100}]))
            .unwrap();
        let before = std::fs::read(dest.join("lead_spike.mid")).unwrap();
        let e = prep.export_to(&items, &dest, &[], false).unwrap_err();
        assert_eq!(e.code, 409, "{e:?}");
        assert_eq!(std::fs::read(dest.join("lead_spike.mid")).unwrap(), before);
        prep.cycle(true, true);
        prep.export_to(&items, &dest, &[], false).unwrap();
        assert_ne!(
            std::fs::read(dest.join("lead_spike.mid")).unwrap(),
            before,
            "the new hit is in the file"
        );
        // a folder with the name of a file is never replaced; a protected file is never replaced; the prepared folder is no destination
        let dir_dest = root.join("out2");
        std::fs::create_dir_all(dir_dest.join("sub_spike.mid")).unwrap();
        assert_eq!(prep.export_to(&items, &dir_dest, &[], false).unwrap_err().code, 409);
        assert!(
            dir_dest.join("sub_spike.mid").is_dir() && !dir_dest.join("lead_spike.mid").exists(),
            "all or nothing"
        );
        let guarded = dest.join("lead_spike.mid");
        assert_eq!(prep.export_to(&items, &dest, &[guarded], false).unwrap_err().code, 409);
        let exports = prep.exports_dir().unwrap();
        assert_eq!(
            prep.export_to(&items, &exports.join(PREPARED_DIR), &[], false)
                .unwrap_err()
                .code,
            409
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 (R10): the page names a row id and a kind and nothing else; an id that is not a live row, a name or a path in an item, a bad kind: 400, nothing written.
    #[test]
    fn a_forged_row_id_or_name_in_an_item_is_refused_and_nothing_is_written() {
        let _serial = serial();
        let (svc, sid, root) = two_tracks("forged");
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}])).unwrap();
        let prep = prep_of(&svc, &sid, &root);
        prep.cycle(true, true);
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        for bad in [
            it("../etc", "midi"),
            it("q-nothing", "midi"),
            it("", "midi"),
            it("q-lead", "merged"),
            it("q-lead", "exe"),
            json!({"row": "q-lead", "kind": "midi", "name": "../escape.mid"}),
            json!({"row": "q-lead", "kind": "midi", "path": "/tmp/x"}),
            json!("q-lead"),
        ] {
            assert_eq!(
                prep.export_to(std::slice::from_ref(&bad), &dest, &[], false)
                    .unwrap_err()
                    .code,
                400,
                "{bad}"
            );
            assert_eq!(
                prep.export_names(std::slice::from_ref(&bad)).unwrap_err().0,
                400,
                "{bad}"
            );
        }
        assert!(prep.export_to(&[], &dest, &[], false).is_err());
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
        assert!(!root.join("escape.mid").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 (R8): a cancelled or failed copy leaves no file, not even a temporary one; the hits that the song map leaves out are counted.
    #[test]
    fn a_cancelled_copy_leaves_no_file_and_the_hits_left_out_are_counted() {
        let _serial = serial();
        let d = std::env::temp_dir().join(format!("ds-prep-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.bin"), vec![7u8; 3 << 20]).unwrap();
        let flag = std::sync::atomic::AtomicBool::new(false);
        copy_file(&d.join("a.bin"), &d.join("b.bin"), &flag).unwrap();
        assert_eq!(std::fs::read(d.join("b.bin")).unwrap().len(), 3 << 20);
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            copy_file(&d.join("a.bin"), &d.join("c.bin"), &flag).unwrap_err(),
            CopyErr::Cancelled
        );
        assert!(!d.join("c.bin").exists());
        assert_eq!(
            copy_file(&d.join("missing"), &d.join("e.bin"), &flag).unwrap_err(),
            CopyErr::Missing
        );
        assert!(!d.join("e.bin").exists());
        // an existing file at the destination name is never cut or followed
        std::fs::write(d.join("keep.bin"), b"KEEP").unwrap();
        flag.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(
            copy_file(&d.join("a.bin"), &d.join("keep.bin"), &flag),
            Err(CopyErr::Other(_))
        ));
        assert_eq!(std::fs::read(d.join("keep.bin")).unwrap(), b"KEEP");
        let r = row(
            "r1",
            "Row",
            vec![clip("a", 1.0, 2.0, 0.0, 1.0)],
            vec![src("a", &[0.5, 1.5, 1.6, 2.5], 48_000)],
        );
        assert_eq!(left_out(&r), (2, 0), "two hits outside the clip");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A document with `n` tracks `t0`..`t{n-1}` that all read ONE audio file of `secs` seconds (float 32, mono, 48 kHz), each with `hits` hits.
    fn many_tracks(tag: &str, n: usize, secs: f64, hits: usize) -> (drumspike_app::Service, String, PathBuf) {
        many_tracks_named(tag, n, secs, hits, "all.wav")
    }

    fn many_tracks_named(
        tag: &str,
        n: usize,
        secs: f64,
        hits: usize,
        wav_name: &str,
    ) -> (drumspike_app::Service, String, PathBuf) {
        use drumspike_app::{Service, ServiceConfig};
        use drumspike_core::io::{encode_wav, WavFormat, WavSpec};
        use drumspike_core::project::{add_track, build_source, new_project, save_project};
        let root = std::env::temp_dir().join(format!("ds-prep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sr = 48_000u32;
        let mut p = new_project(&root, "Many").unwrap();
        let wav = root.join("daw").join(wav_name);
        std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
        let spec = WavSpec {
            sample_rate: sr,
            channels: 1,
            format: WavFormat::Float32,
            extensible: false,
            channel_mask: 0,
        };
        let x = vec![0.1f32; (secs * f64::from(sr)) as usize];
        std::fs::write(&wav, encode_wav(&spec, &x, None)).unwrap();
        for k in 0..n {
            let rec = build_source(&wav, &p.dir, "referenced").unwrap();
            let tr = add_track(&mut p, &format!("t{k}"), Some(rec), "kick", 36, Some("average")).unwrap();
            tr.sr = Some(i64::from(sr));
            tr.n_samples = Some(x.len() as i64);
            tr.duration = Some(secs);
            tr.color = Some("#e05555".into());
        }
        save_project(&mut p).unwrap();
        let svc = Service::new(ServiceConfig::default());
        svc.set_home(root.join("home"));
        let sid = svc.project_open(&p.dir.display().to_string()).unwrap()["sid"]
            .as_str()
            .unwrap()
            .to_string();
        for k in 0..n {
            let ev: Vec<Value> = (0..hits)
                .map(|i| json!({"t": 0.1 + (secs - 0.3) * i as f64 / hits as f64, "v": 100}))
                .collect();
            svc.events_set(&sid, &format!("t{k}"), &json!(ev)).unwrap();
        }
        (svc, sid, root)
    }

    fn prep_many(svc: &drumspike_app::Service, sid: &str, root: &Path, n: usize, secs: f64) -> Arc<Prep> {
        prep_many_named(svc, sid, root, n, secs, "all.wav")
    }

    fn prep_many_named(
        svc: &drumspike_app::Service,
        sid: &str,
        root: &Path,
        n: usize,
        secs: f64,
        wav_name: &str,
    ) -> Arc<Prep> {
        let page = Arc::new(PageHandle::default());
        page.set(Some(svc.clone()));
        page.set_sid(Some(sid.to_string()));
        let rows = Rows {
            rows: (0..n)
                .map(|k| crate::rows::Row {
                    id: format!("q{k}"),
                    name: format!("t{k}"),
                    srcs: vec![format!("t{k}")],
                    clips: vec![clip(&format!("t{k}"), 0.0, secs, 0.0, 1.0)],
                    colour: None,
                    daw_name: None,
                })
                .collect(),
            ..Rows::default()
        };
        let wav = root.join("daw").join(wav_name);
        let wavs: HashMap<String, (PathBuf, u32)> = (0..n).map(|k| (format!("t{k}"), (wav.clone(), 48_000))).collect();
        Prep::new(
            page,
            Arc::new(move || rows.clone()),
            Arc::new(|| crate::tempo_ara::choose(None, "test", None)),
            Arc::new(move || wavs.clone()),
        )
    }

    fn cpu_ms() -> u128 {
        // the CPU time of this process, from `ps` (10 ms resolution)
        let out = std::process::Command::new("/bin/ps")
            .args(["-o", "cputime=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let (m, rest) = t.split_once(':').unwrap_or(("0", "0"));
        let secs: f64 = rest.parse().unwrap_or(0.0);
        (m.parse::<f64>().unwrap_or(0.0) * 60_000.0 + secs * 1000.0) as u128
    }

    /// M1c4 (#589), the two measures of the ticket. Run: `cargo test -p drumspike-ara --lib measure_ -- --ignored --nocapture` (about 3 GB of scratch
    /// disk for the first one). It prints the numbers; the check does not run it (the times depend on the machine).
    #[test]
    #[ignore = "a measure: prints numbers, writes about 3 GB"]
    fn measure_the_spike_files_of_a_ten_minute_song_with_twelve_tracks() {
        let (n, secs) = (12usize, 600.0f64);
        let (svc, sid, root) = many_tracks("measure12", n, secs, 700);
        let prep = prep_many(&svc, &sid, &root, n, secs);
        let t = Instant::now();
        prep.cycle(true, true);
        let midi_ms = t.elapsed().as_millis();
        prep.lock().used = [true, false];
        let t = Instant::now();
        prep.cycle(true, true);
        let spike_ms = t.elapsed().as_millis();
        let exports = prep.exports_dir().unwrap();
        let bytes: u64 = std::fs::read_dir(exports.join(PREPARED_DIR))
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "wav"))
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum();
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let mut items: Vec<Value> = (0..n).map(|k| it(&format!("q{k}"), "midi")).collect();
        items.extend((0..n).map(|k| it(&format!("q{k}"), "spike")));
        let t = Instant::now();
        let got = prep.export_to(&items, &dest, &[], false).unwrap();
        let copy_ms = t.elapsed().as_millis();
        println!(
            "MEASURE ten minutes, 12 tracks, 700 hits each: MIDI sets (12 + merged) {midi_ms} ms; spike sets (12) {spike_ms} ms ({} MB written, {} ms for each file on average); \
             the dialog's copy of {} files into a folder {copy_ms} ms",
            bytes / 1_000_000,
            spike_ms / n as u128,
            got["files"].as_array().map_or(0, Vec::len)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "a measure: prints numbers"]
    fn measure_the_idle_look_with_forty_rows() {
        let (n, secs) = (40usize, 60.0f64);
        let (svc, sid, root) = many_tracks("measure40", n, secs, 300);
        let prep = prep_many(&svc, &sid, &root, n, secs);
        prep.cycle(true, true);
        let reps = 20u32;
        let t = Instant::now();
        for _ in 0..reps {
            let g = prep.gather(true).unwrap();
            let _ = prep.fps(&g);
        }
        let look = t.elapsed().as_secs_f64() * 1000.0 / f64::from(reps);
        let t = Instant::now();
        for _ in 0..reps {
            let _ = prep.state_json();
        }
        let state = t.elapsed().as_secs_f64() * 1000.0 / f64::from(reps);
        let payload = prep.state_json().to_string().len();
        // the worker with nothing to do: CPU time and passes over 5 s
        prep.wake();
        std::thread::sleep(Duration::from_millis(1500));
        let (c0, _) = prep.counters();
        let cpu0 = cpu_ms();
        std::thread::sleep(Duration::from_secs(5));
        let (c1, _) = prep.counters();
        println!(
            "MEASURE idle look, 40 rows, 300 hits each: one look (gather with the follower refresh, then the fingerprints) {look:.2} ms; state_json {state:.2} ms, payload {payload} bytes; \
             over 5 s with no change: {} passes, {} ms CPU of this process",
            c1 - c0,
            cpu_ms() - cpu0
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "a measure: prints numbers"]
    fn measure_the_waiting_poll_of_the_export_with_forty_rows() {
        // #597 (8): while the dialog waits for a set it asks `plugin_deliver_export` again every 300 ms; each call looks at all rows once
        let (n, secs) = (40usize, 60.0f64);
        let (svc, sid, root) = many_tracks("measure40poll", n, secs, 300);
        let prep = prep_many(&svc, &sid, &root, n, secs);
        prep.cycle(true, true);
        prep.lock().used = [true, false];
        prep.cycle(true, false); // the spike sets are wanted and not made: the state is preparing
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let items: Vec<Value> = (0..n).map(|k| it(&format!("q{k}"), "spike")).collect();
        let e = prep.export_to(&items, &dest, &[], false).unwrap_err();
        assert_eq!(e.code, 409, "{}", e.text);
        let reps = 30u32;
        let t = Instant::now();
        for _ in 0..reps {
            let _ = prep.export_to(&items, &dest, &[], false);
        }
        let call = t.elapsed().as_secs_f64() * 1000.0 / f64::from(reps);
        println!(
            "MEASURE waiting poll, 40 rows, 300 hits each, 40 spike sets preparing: one call {call:.2} ms; at one call per 300 ms that is {:.1} ms per second of waiting",
            call * 1000.0 / 300.0
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn real_hooks_with(rename: RenameFn, copy: CopyFn, after_copy: Box<dyn Fn()>) -> ExportHooks {
        ExportHooks {
            copy,
            rename,
            after_copy,
        }
    }

    /// Five prepared MIDI sets, a folder holding an old file for each of them, and the items of the export.
    fn five_rows(tag: &str) -> (drumspike_app::Service, String, PathBuf, Arc<Prep>, PathBuf, Vec<Value>) {
        let (svc, sid, root) = many_tracks(tag, 5, 3.5, 5);
        let prep = prep_many(&svc, &sid, &root, 5, 3.5);
        prep.cycle(true, true);
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        for k in 0..5 {
            std::fs::write(dest.join(format!("t{k}_spike.mid")), b"OLD").unwrap();
        }
        let items: Vec<Value> = (0..5).map(|k| it(&format!("q{k}"), "midi")).collect();
        (svc, sid, root, prep, dest, items)
    }

    fn temps_in(d: &Path) -> Vec<String> {
        std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    /// M1c4 round 2 (M1): a rename that fails at the third of five files: the answer lists the two files written and the three DAW tracks not written, no
    /// temporary file is left and the three old files are untouched.
    #[test]
    fn a_rename_that_fails_in_the_middle_lists_what_was_written_and_what_was_not() {
        let _serial = serial();
        let (_svc, _sid, root, prep, dest, items) = five_rows("renamefail");
        let n = std::cell::Cell::new(0);
        let hooks = real_hooks_with(
            Box::new(move |a, b| {
                n.set(n.get() + 1);
                if n.get() == 3 {
                    Err(std::io::Error::other("injected"))
                } else {
                    std::fs::rename(a, b)
                }
            }),
            Box::new(copy_file),
            Box::new(|| {}),
        );
        let e = prep.export_to_with(&items, &dest, &[], false, &hooks).unwrap_err();
        assert_eq!(e.code, 500);
        assert_eq!(e.written, ["t0_spike.mid", "t1_spike.mid"]);
        assert_eq!(e.not_written, ["t2", "t3", "t4"]);
        assert!(
            e.text.contains("2 of 5 files were written")
                && e.text.contains("Not written: t2, t3, t4")
                && e.text.contains("Press Export again"),
            "{}",
            e.text
        );
        assert!(temps_in(&dest).is_empty(), "no temporary file is left");
        for k in 0..2 {
            assert_ne!(std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(), b"OLD");
        }
        for k in 2..5 {
            assert_eq!(
                std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(),
                b"OLD",
                "t{k} is untouched"
            );
        }
        // a read-only file in the way is found BEFORE the first file is written
        let ro = dest.join("t4_spike.mid");
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();
        let before = std::fs::read(dest.join("t0_spike.mid")).unwrap();
        std::fs::write(dest.join("t0_spike.mid"), b"OLD").unwrap();
        let e = prep.export_to(&items, &dest, &[], false).unwrap_err();
        assert_eq!(e.code, 409, "{}", e.text);
        assert_eq!(
            std::fs::read(dest.join("t0_spike.mid")).unwrap(),
            b"OLD",
            "nothing was written"
        );
        let _ = before;
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(&ro, perm).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #597: a DAW track with two kinds in a failed export is named once in "Not written".
    #[test]
    fn a_daw_track_with_two_kinds_is_named_once_in_not_written() {
        let _serial = serial();
        let (_svc, _sid, root, prep, dest, _items) = five_rows("namedonce");
        prep.lock().used = [true, false];
        prep.cycle(true, true);
        let items: Vec<Value> = (0..3)
            .flat_map(|k| [it(&format!("q{k}"), "midi"), it(&format!("q{k}"), "spike")])
            .collect();
        let n = std::cell::Cell::new(0);
        let hooks = real_hooks_with(
            Box::new(move |a, b| {
                n.set(n.get() + 1);
                if n.get() == 2 {
                    Err(std::io::Error::other("injected"))
                } else {
                    std::fs::rename(a, b)
                }
            }),
            Box::new(copy_file),
            Box::new(|| {}),
        );
        let e = prep.export_to_with(&items, &dest, &[], false, &hooks).unwrap_err();
        assert_eq!(e.code, 500, "{}", e.text);
        assert_eq!(e.written.len(), 1, "{:?}", e.written);
        assert_eq!(
            e.not_written,
            ["t0", "t1", "t2"],
            "each DAW track once, though five files are left"
        );
        assert!(e.text.contains("Not written: t0, t1, t2."), "{}", e.text);
        assert!(temps_in(&dest).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S2): one export at a time; a second call changes nothing of the first; the same row and kind twice is one file.
    #[test]
    fn a_second_export_is_refused_and_touches_nothing_of_the_first_and_a_double_item_is_one_file() {
        let _serial = serial();
        use std::sync::atomic::Ordering::SeqCst;
        let (_svc, _sid, root, prep, dest, items) = five_rows("one-at-a-time");
        prep.exp.running.store(true, SeqCst);
        prep.exp.done.store(7, SeqCst);
        prep.exp.total.store(9, SeqCst);
        prep.exp.busy.store(true, SeqCst);
        let e = prep.export_to(&items, &dest, &[], true).unwrap_err();
        assert_eq!((e.code, e.text.as_str()), (409, "an export is running"));
        assert_eq!(prep.exp.done.load(SeqCst), 7);
        assert_eq!(prep.exp.total.load(SeqCst), 9);
        assert!(
            prep.exp.busy.load(SeqCst) && prep.exp.running.load(SeqCst) && !prep.exp.cancel.load(SeqCst),
            "the flags of the first export are as they were"
        );
        prep.exp.running.store(false, SeqCst);
        prep.exp.busy.store(false, SeqCst);
        let twice = vec![it("q0", "midi"), it("q0", "midi"), it("q1", "midi")];
        let got = prep.export_to(&twice, &dest, &[], false).unwrap();
        assert_eq!(got["files"].as_array().unwrap().len(), 2, "q0 twice is one file");
        assert_eq!(prep.export_names(&twice).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #597: the unload of the plugin waits for an export that runs on a request thread, the copy stops at its next checkpoint, no thread of the export runs after
    /// `stop_all` returns, the temporary files are gone and no old file was replaced.
    #[test]
    fn the_unload_waits_for_a_running_copy_and_the_copy_stops_without_replacing_a_file() {
        let _serial = serial();
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (_svc, _sid, root, prep, dest, items) = five_rows("unload-copy");
        let in_copy = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let in_copy2 = Arc::clone(&in_copy);
        let (prep2, dest2) = (Arc::clone(&prep), dest.clone());
        let runner = std::thread::spawn(move || {
            let hooks = real_hooks_with(
                Box::new(|a, b| std::fs::rename(a, b)),
                Box::new(move |a, b, c| {
                    // a slow copy: it holds the thread until the stop sign, then a little longer, then the real copy sees the sign at its checkpoint
                    in_copy2.store(true, std::sync::atomic::Ordering::SeqCst);
                    while !stopped() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    std::thread::sleep(Duration::from_millis(150));
                    copy_file(a, b, c)
                }),
                Box::new(|| {}),
            );
            prep2.export_to_with(&items, &dest2, &[], false, &hooks)
        });
        let t0 = Instant::now();
        while !in_copy.load(std::sync::atomic::Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(in_copy.load(std::sync::atomic::Ordering::SeqCst), "the copy runs");
        assert_eq!(live_exports(), 1, "the export is counted");
        let t1 = Instant::now();
        let ended = stop_all(Duration::from_millis(4000));
        let took = t1.elapsed();
        // THE point: when stop_all has returned the export has left its work (its guard is gone). The thread itself
        // still returns through a few instructions after the guard: under load (a parallel cargo test) that took
        // longer than the first look, so the end of the thread is given 100 ms (the library is not unmapped at an
        // unload on macOS: it registers Objective-C classes)
        let t2 = Instant::now();
        while !runner.is_finished() && t2.elapsed() < Duration::from_millis(100) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let still_running = !runner.is_finished();
        STOP.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(ended, "stop_all saw the export end");
        assert!(
            !still_running,
            "the export thread had ended when stop_all returned (after {took:?})"
        );
        assert!(took >= Duration::from_millis(100), "it waited for the copy: {took:?}");
        let e = runner.join().unwrap().unwrap_err();
        assert_eq!(e.code, 409, "{}", e.text);
        assert!(e.text.contains("nothing was written"), "{}", e.text);
        assert_eq!(live_exports(), 0);
        assert!(temps_in(&dest).is_empty(), "the temporary files are removed");
        for k in 0..5 {
            assert_eq!(
                std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(),
                b"OLD",
                "t{k} was not replaced"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #597 (8): the poll of a waiting export is answered from the books of the worker and makes no look at the rows and hits while the books say "preparing"; when
    /// the sets are ready the full check runs, and a hit that changed since the worker's look is still found by it (the quick answer never lets a copy through).
    #[test]
    fn the_poll_of_a_waiting_export_makes_no_look_while_the_books_say_preparing_and_never_hides_a_change() {
        let _serial = serial();
        let (svc, sid, root) = many_tracks("quickpoll", 5, 3.5, 5);
        let prep = prep_many(&svc, &sid, &root, 5, 3.5);
        prep.cycle(true, true);
        prep.lock().used = [true, false];
        prep.cycle(true, false); // the spike sets are wanted and not made
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let spikes: Vec<Value> = (0..5).map(|k| it(&format!("q{k}"), "spike")).collect();
        let before = prep.looks.load(std::sync::atomic::Ordering::SeqCst);
        for _ in 0..10 {
            let e = prep.export_to(&spikes, &dest, &[], false).unwrap_err();
            assert_eq!(
                (e.code, e.text.as_str()),
                (409, "t0: preparing"),
                "the first track that is not ready, by its DAW name"
            );
        }
        assert_eq!(
            prep.looks.load(std::sync::atomic::Ordering::SeqCst),
            before,
            "ten polls, no look at the rows and hits"
        );
        // a set that is off (not used yet) or failed is not answered from the books: the full check starts it or says why
        prep.lock().used = [false, false];
        let e = prep.export_to(&spikes, &dest, &[], false).unwrap_err();
        assert!(
            e.text.contains("not prepared yet"),
            "an unused kind goes the full way: {}",
            e.text
        );
        assert!(prep.looks.load(std::sync::atomic::Ordering::SeqCst) > before);
        // everything ready: the export goes through the full check and writes
        prep.lock().used = [true, false];
        prep.cycle(true, true);
        let got = prep.export_to(&spikes, &dest, &[], false).unwrap();
        assert_eq!(got["spikes"], 5);
        // a hit that changed after the worker's last look: the quick answer is not given, the full check finds the change and writes nothing new
        svc.events_set(&sid, "t0", &json!([{"t": 0.5, "v": 100}, {"t": 2.0, "v": 100}]))
            .unwrap();
        let e = prep.export_to(&spikes, &dest, &[], false).unwrap_err();
        assert_eq!((e.code, e.text.as_str()), (409, "t0: preparing"), "{}", e.text);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #593: the gate entry "*" (the state path failed: every row counts as preparing) closes every handle and the export of the dialog, and it opens again when the
    /// entry goes. The test of the plugin side (`a_panic_in_the_gate_fails_closed...`) proves the entry is made; this one proves what the producer does with it.
    #[test]
    fn the_all_rows_entry_of_the_gate_closes_every_handle_and_the_export_and_opens_them_again() {
        let _serial = serial();
        let (_svc, _sid, root, prep, dest, items) = five_rows("gate-all");
        let ready = |prep: &Arc<Prep>| -> Vec<String> {
            let v = prep.state_json();
            let mut s: Vec<String> = v["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["midi"]["state"].as_str().unwrap().to_string())
                .collect();
            s.push(v["merged"]["state"].as_str().unwrap().to_string());
            s
        };
        assert!(ready(&prep).iter().all(|s| s == "ready"), "{:?}", ready(&prep));
        prep.set_gate(Arc::new(|| vec![("*".to_string(), true)]));
        assert!(
            ready(&prep).iter().all(|s| s == "preparing"),
            "every row and the merged file: {:?}",
            ready(&prep)
        );
        let e = prep.export_to(&items, &dest, &[], false).unwrap_err();
        assert_eq!(e.code, 409);
        assert!(e.text.starts_with("preparing"), "{}", e.text);
        assert!(
            prep.take(&[("q0".to_string(), Kind::Midi)]).is_err(),
            "a take of one row is refused as well"
        );
        assert!(
            std::fs::read_dir(&dest)
                .unwrap()
                .flatten()
                .all(|f| std::fs::read(f.path()).unwrap() == b"OLD"),
            "nothing was written"
        );
        prep.set_gate(Arc::new(Vec::new));
        assert!(ready(&prep).iter().all(|s| s == "ready"), "{:?}", ready(&prep));
        assert!(prep.export_to(&items, &dest, &[], false).is_ok(), "open again");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #597 round 2 (N6): the poll of a waiting export after the document closed answers 503, not "preparing" from the books.
    #[test]
    fn a_poll_after_the_document_closed_answers_503() {
        let _serial = serial();
        let (svc, sid, root) = many_tracks("pollclosed", 3, 3.5, 5);
        let prep = prep_many(&svc, &sid, &root, 3, 3.5);
        prep.cycle(true, true);
        prep.lock().used = [true, false];
        prep.cycle(true, false);
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let spikes: Vec<Value> = (0..3).map(|k| it(&format!("q{k}"), "spike")).collect();
        assert_eq!(prep.export_to(&spikes, &dest, &[], false).unwrap_err().code, 409);
        prep.page.set(None);
        let e = prep.export_to(&spikes, &dest, &[], false).unwrap_err();
        assert_eq!((e.code, e.text.as_str()), (503, "the document is closed"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #597 round 2 (S5 a): once the unload began nothing is posted to the main queue; a load of the library opens the gate again.
    #[test]
    fn no_answer_is_posted_after_the_unload_began_and_a_load_opens_the_gate() {
        let _serial = serial();
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let posted = std::cell::Cell::new(0);
        reset_stop(); // other tests of the process have stopped before
        assert!(post_unless_unloading(|| posted.set(posted.get() + 1)));
        stop_all(Duration::from_millis(50));
        assert!(!post_unless_unloading(|| posted.set(posted.get() + 1)), "closed");
        assert_eq!(posted.get(), 1);
        reset_stop();
        assert!(!stopped(), "a load starts with no stop sign");
        assert!(post_unless_unloading(|| posted.set(posted.get() + 1)));
        assert_eq!(posted.get(), 2);
    }

    /// #597: a stop that comes between the last copy and the first rename (the last checkpoint) writes nothing either.
    #[test]
    fn a_stop_after_the_last_copy_replaces_no_file() {
        let _serial = serial();
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (_svc, _sid, root, prep, dest, items) = five_rows("unload-late");
        let hooks = real_hooks_with(
            Box::new(|a, b| std::fs::rename(a, b)),
            Box::new(copy_file),
            Box::new(|| STOP.store(true, std::sync::atomic::Ordering::SeqCst)),
        );
        let e = prep.export_to_with(&items, &dest, &[], false, &hooks).unwrap_err();
        STOP.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(e.code, 409, "{}", e.text);
        assert!(e.text.contains("closing"), "{}", e.text);
        assert!(temps_in(&dest).is_empty());
        for k in 0..5 {
            assert_eq!(std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(), b"OLD");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S3): the temporary files go on a panic inside the copy too; the guard flags are given back.
    #[test]
    fn a_panic_in_the_copy_leaves_no_temporary_file_and_the_next_export_works() {
        let _serial = serial();
        let (_svc, _sid, root, prep, dest, items) = five_rows("panic");
        let n = std::cell::Cell::new(0);
        let hooks = real_hooks_with(
            Box::new(|a, b| std::fs::rename(a, b)),
            Box::new(move |a, b, c| {
                n.set(n.get() + 1);
                assert!(n.get() < 3, "injected panic");
                copy_file(a, b, c)
            }),
            Box::new(|| {}),
        );
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            prep.export_to_with(&items, &dest, &[], false, &hooks)
        }));
        assert!(r.is_err(), "the panic went through");
        assert!(temps_in(&dest).is_empty(), "no temporary file after a panic");
        for k in 0..5 {
            assert_eq!(std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(), b"OLD");
        }
        assert!(
            prep.export_to(&items, &dest, &[], false).is_ok(),
            "the flags were given back"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S5 a): the hits change between the copy and the check: 409, nothing renamed, the temporary files are gone.
    #[test]
    fn hits_that_change_during_the_copy_stop_the_export_before_the_first_rename() {
        let _serial = serial();
        let (svc, sid, root, prep, dest, items) = five_rows("late");
        let (svc2, sid2) = (svc.clone(), sid.clone());
        let hooks = real_hooks_with(
            Box::new(|a, b| std::fs::rename(a, b)),
            Box::new(copy_file),
            Box::new(move || {
                svc2.events_set(&sid2, "t0", &json!([{"t": 0.5, "v": 100}, {"t": 2.0, "v": 100}]))
                    .unwrap();
            }),
        );
        let e = prep.export_to_with(&items, &dest, &[], false, &hooks).unwrap_err();
        assert_eq!(e.code, 409);
        assert!(
            e.text.starts_with("preparing") && e.text.contains("changed"),
            "{}",
            e.text
        );
        assert!(temps_in(&dest).is_empty());
        for k in 0..5 {
            assert_eq!(
                std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(),
                b"OLD",
                "nothing was renamed"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S5 c, S6): a source that cannot be read is a 500 that names the DAW track, with no temporary file and the old files untouched; a prepared file
    /// that is gone when the copy opens it is a 409 "preparing" (the page waits), not a 500.
    #[test]
    fn an_unreadable_source_is_a_named_failure_and_a_vanished_one_is_preparing() {
        let _serial = serial();
        use std::os::unix::fs::PermissionsExt;
        let (_svc, _sid, root, prep, dest, items) = five_rows("copyfail");
        let bad = prep.exports_dir().unwrap().join(PREPARED_DIR).join("t1_spike.mid");
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o000)).unwrap();
        let e = prep.export_to(&items, &dest, &[], false).unwrap_err();
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(e.code, 500);
        assert!(e.text.starts_with("t1: could not copy the file"), "{}", e.text);
        assert!(temps_in(&dest).is_empty());
        for k in 0..5 {
            assert_eq!(std::fs::read(dest.join(format!("t{k}_spike.mid"))).unwrap(), b"OLD");
        }
        let prepared = prep.exports_dir().unwrap().join(PREPARED_DIR);
        let hooks = real_hooks_with(
            Box::new(|a, b| std::fs::rename(a, b)),
            Box::new(move |a, b, c| {
                let _ = std::fs::remove_file(prepared.join("t2_spike.mid"));
                copy_file(a, b, c)
            }),
            Box::new(|| {}),
        );
        let e = prep.export_to_with(&items, &dest, &[], false, &hooks).unwrap_err();
        assert_eq!(e.code, 409, "{}", e.text);
        assert_eq!(e.text, "t2: preparing");
        assert!(temps_in(&dest).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S5 d): a file that the service protects (the audio file of a track) is never replaced, through the real list of the service.
    #[test]
    fn an_output_that_names_the_audio_file_of_a_track_is_refused_with_the_real_protected_list() {
        let _serial = serial();
        let (svc, sid, root) = many_tracks_named("protected", 1, 3.5, 5, "t0_spike.wav");
        let prep = prep_many_named(&svc, &sid, &root, 1, 3.5, "t0_spike.wav");
        prep.lock().used = [true, false];
        prep.cycle(true, true);
        let before = std::fs::read(root.join("daw/t0_spike.wav")).unwrap();
        let protected = svc.protected_files_everywhere();
        assert!(!protected.is_empty());
        let e = prep
            .export_to(&[it("q0", "spike")], &root.join("daw"), &protected, false)
            .unwrap_err();
        assert_eq!(e.code, 409);
        assert!(e.text.contains("protected"), "{}", e.text);
        assert_eq!(std::fs::read(root.join("daw/t0_spike.wav")).unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S4): a poll that waits starts no look of the worker: 5 s of polls with 40 rows and a set that is not ready make at most 2 looks.
    #[test]
    fn five_seconds_of_waiting_with_forty_rows_start_at_most_two_looks() {
        let _serial = serial();
        let (svc, sid, root) = many_tracks("waitcost", 40, 3.5, 20);
        let prep = prep_many(&svc, &sid, &root, 40, 3.5);
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let items: Vec<Value> = (0..40).map(|k| it(&format!("q{k}"), "midi")).collect();
        let t = Instant::now();
        let mut polls = 0;
        while t.elapsed() < Duration::from_secs(5) {
            let e = prep.export_to(&items, &dest, &[], false).unwrap_err();
            assert_eq!(e.code, 409, "{}", e.text);
            polls += 1;
            std::thread::sleep(Duration::from_millis(300));
        }
        assert!(polls >= 10);
        assert!(prep.counters().0 <= 2, "{} looks for {polls} polls", prep.counters().0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// M1c4 round 2 (S3): the old temporary files of the plugin go on the next export, any other file stays; `replaces` is the one rule for a file in the way.
    #[test]
    fn old_temporary_files_of_the_plugin_are_removed_and_other_files_stay() {
        let d = std::env::temp_dir().join(format!("ds-prep-temps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let _ = temp_name("x");
        let pid = std::process::id();
        let mine_old = format!(".a.mid.dsx-{pid}-0.tmp");
        let mine_future = format!(".b.mid.dsx-{pid}-999999999.tmp");
        let other_new = format!(".c.mid.dsx-{}-0.tmp", pid + 1);
        let other_old = format!(".d.mid.dsx-{}-0.tmp", pid + 1);
        for n in [
            &mine_old,
            &mine_future,
            &other_new,
            &other_old,
            &".keep.tmp".to_string(),
            &"notes.txt".to_string(),
            &".e.tmp.dsx-x-1.tmp".to_string(),
        ] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(d.join(&other_old))
            .unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(7200))
            .unwrap();
        // another export of this process copies: a name of this process can be its live file and stays; the age rule still applies
        clean_old_temps(&d, false);
        assert!(
            d.join(&mine_old).is_file() && !d.join(&other_old).exists(),
            "not alone: only the age rule"
        );
        std::fs::write(d.join(&other_old), b"x").unwrap();
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(d.join(&other_old))
            .unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(7200))
            .unwrap();
        drop(f);
        clean_old_temps(&d, true);
        let left: HashSet<String> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!left.contains(&mine_old) && !left.contains(&other_old), "{left:?}");
        for keep in [
            &mine_future,
            &other_new,
            &".keep.tmp".to_string(),
            &"notes.txt".to_string(),
            &".e.tmp.dsx-x-1.tmp".to_string(),
        ] {
            assert!(left.contains(keep), "{keep} stays");
        }
        std::fs::create_dir_all(d.join("folder")).unwrap();
        assert!(replaces(&d.join("notes.txt")) && !replaces(&d.join("folder")) && !replaces(&d.join("nothing")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_delivered_file_keeps_its_bytes_and_the_next_take_delivers_a_numbered_new_one() {
        let (svc, sid, root) = two_tracks("deliver");
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}]))
            .unwrap();
        svc.events_set(&sid, "sub", &json!([{"t": 0.5, "v": 100}])).unwrap();
        let prep = prep_of(&svc, &sid, &root);
        prep.lock().used = [true, false];
        prep.cycle(true, true);
        let exports = prep.exports_dir().unwrap();
        // the user's own file of the same name in Exports/ is never touched by the preparation
        let user = exports.join("lead_spike.mid");
        std::fs::write(&user, b"USER").unwrap();
        prep.cycle(true, true);
        let item = [("q-lead".to_string(), Kind::Midi)];
        let first = prep.take(&item).unwrap();
        assert_eq!(first[0].parent().unwrap().file_name().unwrap(), DRAGGED_DIR);
        assert_eq!(first[0].file_name().unwrap(), "lead_spike.mid");
        let old_bytes = std::fs::read(&first[0]).unwrap();
        assert_eq!(
            prep.take(&item).unwrap(),
            first,
            "the same set again: the same delivered file"
        );
        // an edit: the set in .prepared/ is replaced by a new file; the delivered one keeps its content
        svc.events_set(
            &sid,
            "lead",
            &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}, {"t": 2.25, "v": 100}]),
        )
        .unwrap();
        assert!(prep.take(&item).is_err(), "stale until the pass made it again");
        prep.cycle(true, true);
        let second = prep.take(&item).unwrap();
        assert_eq!(second[0].file_name().unwrap(), "lead_spike 2.mid");
        assert_eq!(
            std::fs::read(&first[0]).unwrap(),
            old_bytes,
            "the delivered file has the old bytes"
        );
        assert_ne!(std::fs::read(&second[0]).unwrap(), old_bytes);
        assert_eq!(
            std::fs::read(&user).unwrap(),
            b"USER",
            "a file of the user in Exports/ is not changed"
        );
        // a prepared file that is gone makes the set stale: not ready, made again
        let gone = exports.join(PREPARED_DIR).join("sub_spike.mid");
        assert!(prep.take(&[("q-sub".to_string(), Kind::Midi)]).is_ok());
        std::fs::remove_file(&gone).unwrap();
        assert_eq!(prep.take(&[("q-sub".to_string(), Kind::Midi)]).unwrap_err().0, 409);
        prep.cycle(true, true);
        assert!(gone.is_file(), "made again");
        assert!(prep.take(&[("q-sub".to_string(), Kind::Midi)]).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_that_exists_in_the_delivery_folder_with_other_content_is_numbered_never_replaced_and_a_failed_link_is_an_error(
    ) {
        let d = std::env::temp_dir().join(format!("ds-prep-del-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("p")).unwrap();
        std::fs::create_dir_all(d.join("o")).unwrap();
        std::fs::write(d.join("p/Snare_spike.mid"), b"NEW").unwrap();
        std::fs::write(d.join("o/Snare_spike.mid"), b"OTHER").unwrap();
        let got = deliver(&d.join("p/Snare_spike.mid"), &d.join("o")).unwrap();
        assert_eq!(got.file_name().unwrap(), "Snare_spike 2.mid");
        assert_eq!(std::fs::read(d.join("o/Snare_spike.mid")).unwrap(), b"OTHER");
        assert_eq!(std::fs::read(&got).unwrap(), b"NEW");
        assert_eq!(
            deliver(&d.join("p/Snare_spike.mid"), &d.join("o")).unwrap(),
            got,
            "the same inode: reused"
        );
        assert!(
            deliver(&d.join("p/none.mid"), &d.join("o")).is_err(),
            "no source: an error, no copy"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_audio_file_of_a_take_goes_into_the_session_of_the_daw_and_outlives_the_cache() {
        let (svc, sid, root) = two_tracks("hostdir");
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}]))
            .unwrap();
        let prep = prep_of(&svc, &sid, &root);
        prep.lock().used = [true, true];
        prep.cycle(true, true);
        let exports = prep.exports_dir().unwrap();
        // "the host" holds a session file open; the session has no folder `Audio Files` yet
        let session = root.join("Song");
        std::fs::create_dir_all(&session).unwrap();
        let session = std::fs::canonicalize(&session).unwrap(); // a delivered path is the real one
        let exports = std::fs::canonicalize(&exports).unwrap();
        crate::hostfiles::set_test_paths(Some(vec![session.join("Song.ptx")]));
        let own = prep.take(&[("q-lead".to_string(), Kind::Spike)]).unwrap();
        assert_eq!(
            own[0].parent().unwrap(),
            session.join("Drum Spike"),
            "an own folder in the session"
        );
        // with `Audio Files` the files go there
        std::fs::create_dir_all(session.join("Audio Files")).unwrap();
        let audio = prep.take(&[("q-lead".to_string(), Kind::Audio)]).unwrap();
        assert_eq!(audio[0].parent().unwrap(), session.join("Audio Files"));
        // a MIDI file stays in the plugin-owned folder
        let midi = prep.take(&[("q-lead".to_string(), Kind::Midi)]).unwrap();
        assert_eq!(midi[0].parent().unwrap(), exports.join(DRAGGED_DIR));
        // the cache goes away: the audio files of the session are still there, with their bytes
        let bytes = std::fs::read(&audio[0]).unwrap();
        assert!(!own[0].starts_with(&exports) && !audio[0].starts_with(&exports));
        std::fs::remove_dir_all(&exports).unwrap();
        assert!(own[0].is_file() && std::fs::read(&audio[0]).unwrap() == bytes && bytes.len() > 44);
        crate::hostfiles::set_test_paths(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn file_names_are_unique_per_kind_set_without_case() {
        let rows = vec![
            row("q1", "Snare", vec![], vec![]),
            row("q2", "Snare_audio", vec![], vec![]),
        ];
        let stems: HashMap<String, String> = [("q1", "Snare"), ("q2", "Snare_audio"), ("~merged", MERGED_STEM)]
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect();
        let n = final_names(&rows, &stems);
        assert_eq!(n[&("q2".to_string(), Kind::Spike)], "Snare_audio_spike.wav");
        assert_eq!(
            n[&("q1".to_string(), Kind::Audio)],
            "Snare (2)_audio_spike.wav",
            "the later one is numbered"
        );
        let low: HashSet<String> = n.values().map(|v| v.to_lowercase()).collect();
        assert_eq!(low.len(), n.len());
        // case only
        let rows = vec![
            row("q1", "snare_audio", vec![], vec![]),
            row("q2", "Snare", vec![], vec![]),
        ];
        let stems: HashMap<String, String> = [("q1", "snare_audio"), ("q2", "Snare"), ("~merged", MERGED_STEM)]
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect();
        let n = final_names(&rows, &stems);
        let low: HashSet<String> = n.values().map(|v| v.to_lowercase()).collect();
        assert_eq!(low.len(), n.len(), "{n:?}");
    }

    #[test]
    fn a_failure_is_tried_again_on_a_press_a_take_and_after_the_back_off() {
        assert_eq!(
            [1, 2, 3, 4, 5, 6, 9].map(|t| backoff(t).as_secs()),
            [5, 10, 20, 40, 60, 60, 60]
        );
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (svc, sid, root) = two_tracks("retry");
        let prep = prep_of(&svc, &sid, &root);
        let key = ("q-lead".to_string(), Kind::Midi);
        prep.lock()
            .failed
            .insert(key.clone(), (1, "x".into(), Instant::now(), 1));
        assert!(
            failed_blocks(&prep.lock().failed[&key], 1),
            "held back inside the back-off"
        );
        assert!(
            !failed_blocks(&(1, "x".into(), Instant::now() - Duration::from_secs(6), 1), 1),
            "free after it"
        );
        assert!(
            !failed_blocks(&(1, "x".into(), Instant::now(), 1), 2),
            "a new state is not held back"
        );
        prep.want_kind(Kind::Midi, Some("q-lead"));
        assert!(prep.lock().failed.is_empty(), "a press on the error handle");
        prep.lock()
            .failed
            .insert(key.clone(), (1, "x".into(), Instant::now(), 1));
        let _ = prep.take(std::slice::from_ref(&key));
        assert!(prep.lock().failed.is_empty(), "a take");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #836: a move of a DAW track changes the ORDER of the rows, not a hit. The fingerprints of the sets, and the one of the merged MIDI
    /// (its notes are sorted by tick and note, so its bytes do not depend on the order of the rows), stay the same: the page shows no
    /// "changed since the last delivery" for a pure move.
    #[test]
    fn a_new_order_of_the_rows_gives_the_same_fingerprints_and_the_same_delivered_word() {
        let (svc, sid, root) = two_tracks("order");
        let prep = prep_of(&svc, &sid, &root);
        let rows = vec![
            row(
                "q1",
                "Kick",
                vec![clip("a", 0.0, 4.0, 0.0, 1.0)],
                vec![src("a", &[1.0, 2.0], 48_000)],
            ),
            row(
                "q2",
                "Snare",
                vec![clip("b", 0.0, 4.0, 0.0, 1.0)],
                vec![src("b", &[1.5, 3.0], 48_000)],
            ),
            row(
                "q3",
                "Toms",
                vec![clip("c", 0.0, 4.0, 0.0, 1.0)],
                vec![src("c", &[0.5], 48_000)],
            ),
        ];
        let gathered = |rows: Vec<RowIn>| {
            let stems = stems(&rows);
            let names = final_names(&rows, &stems);
            Gathered {
                rows,
                map: TempoMap::default(),
                tempo_key: String::new(),
                stems,
                names,
            }
        };
        let before = prep.fps(&gathered(rows.clone()));
        let mut moved = rows;
        moved.swap(0, 2);
        let after = prep.fps(&gathered(moved));
        assert!(
            before.contains_key(&(String::new(), Kind::Merged)),
            "the merged set has a fingerprint"
        );
        assert_eq!(before, after, "a pure move changes no fingerprint");
        assert_eq!(delivery_sig(&before), delivery_sig(&after));
        assert_eq!(
            delivered_word(Some(delivery_sig(&before)), delivery_sig(&after), false, false),
            "current"
        );
        // a real change of a hit is still a change
        let mut edited = vec![
            row(
                "q1",
                "Kick",
                vec![clip("a", 0.0, 4.0, 0.0, 1.0)],
                vec![src("a", &[1.0, 2.1], 48_000)],
            ),
            row(
                "q2",
                "Snare",
                vec![clip("b", 0.0, 4.0, 0.0, 1.0)],
                vec![src("b", &[1.5, 3.0], 48_000)],
            ),
            row(
                "q3",
                "Toms",
                vec![clip("c", 0.0, 4.0, 0.0, 1.0)],
                vec![src("c", &[0.5], 48_000)],
            ),
        ];
        edited.reverse();
        assert_ne!(delivery_sig(&before), delivery_sig(&prep.fps(&gathered(edited))));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_change_of_the_hits_starts_the_watchdog_again_after_an_old_failure() {
        let (svc, sid, root) = two_tracks("watch");
        let prep = prep_of(&svc, &sid, &root);
        let key = ("q-lead".to_string(), Kind::Midi);
        let mut st = prep.lock();
        st.cycles = 1;
        st.want.insert(key.clone(), 1);
        st.failed.insert(key.clone(), (1, "old".into(), Instant::now(), 1));
        st.pending_since
            .insert(key.clone(), Instant::now() - Duration::from_secs(120));
        assert_eq!(prep.state_for(&st, &key, true), State::Error("old".into()));
        // an edit: the wanted state changes, the old failure no longer counts and the old time is gone
        update_books(&mut st, &HashMap::from([(key.clone(), 2)]));
        assert_eq!(prep.state_for(&st, &key, true), State::Preparing);
        assert!(st.pending_since[&key].elapsed() < Duration::from_secs(5));
        drop(st);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_row_with_its_first_hit_shows_preparing_and_no_export_folder_is_an_error() {
        let (svc, sid, root) = two_tracks("states");
        let prep = prep_of(&svc, &sid, &root);
        let key = ("q-lead".to_string(), Kind::Midi);
        let mut st = prep.lock();
        st.cycles = 3;
        assert_eq!(prep.state_for(&st, &key, false), State::None, "no hits");
        st.wake_seq = 5; // something changed since the last pass: the row may have its first hit now
        assert_eq!(prep.state_for(&st, &key, true), State::Preparing);
        st.clean_seq = 5;
        st.no_folder = true;
        st.want.insert(key.clone(), 1);
        assert_eq!(prep.state_for(&st, &key, true), State::Error("no export folder".into()));
        drop(st);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_spike_set_needs_one_rate_and_a_file_for_the_first_used_source_like_the_audio_set() {
        let mixed = row(
            "q1",
            "A",
            vec![clip("x", 0.0, 2.0, 0.0, 1.0), clip("y", 0.0, 2.0, 3.0, 1.0)],
            vec![src("x", &[1.0], 48_000), src("y", &[1.0], 44_100)],
        );
        let out = std::env::temp_dir().join(format!("ds-prep-s16-{}.wav", std::process::id()));
        assert_eq!(
            write_spike_row(&mixed, &out),
            Err("clips have different sample rates".into())
        );
        assert_eq!(
            write_audio_row(&mixed, &out),
            Err("clips have different sample rates".into())
        );
        let nofile = row(
            "q1",
            "A",
            vec![clip("y", 0.0, 2.0, 0.0, 1.0)],
            vec![src("x", &[1.0], 48_000), src("y", &[1.0], 48_000)],
        );
        // the first source has no clip in this row: the first USED source (`y`) decides; it has no file
        assert_eq!(write_spike_row(&nofile, &out), Err("no audio for A".into()));
        assert!(!out.exists());
    }

    fn kit_row(secs: f64, wav: Option<PathBuf>) -> RowIn {
        let mut s = src("x", &[0.5], 96_000);
        s.wav = wav;
        row("q1", "Kit", vec![clip("x", 0.0, secs, 0.0, 1.0)], vec![s])
    }

    /// A folder with `others` bytes in one sparse file (counted by the bound, not written), and the set of the spike
    /// file of `r` to make in it.
    fn filled(tag: &str, others: u64, r: RowIn) -> (PathBuf, Gathered, Key) {
        let d = std::env::temp_dir().join(format!("ds-prep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(PREPARED_DIR)).unwrap();
        let f = std::fs::File::create(d.join(PREPARED_DIR).join("others.wav")).unwrap();
        f.set_len(others).unwrap();
        let key = ("q1".to_string(), Kind::Spike);
        let g = Gathered {
            rows: vec![r],
            map: TempoMap::default(),
            tempo_key: String::new(),
            stems: HashMap::from([("q1".to_string(), "Kit".to_string())]),
            names: HashMap::from([(key.clone(), "Kit_spike.wav".to_string())]),
        };
        (d, g, key)
    }

    /// #936: 12 rows of 10 minutes at 96 kHz, spikes and audio spikes, pass the bound of the folder (sizes counted).
    #[test]
    fn a_full_kit_fits_in_the_prepared_folder() {
        let one = estimate_bytes(&kit_row(600.0, None));
        let mut total = 0u64;
        for n in 0..24 {
            assert!(!over_cap(total, one), "file {n} of 24 is refused at {total} bytes");
            total += one;
        }
        // the last file of that kit through the real `make`, the other 23 as a sparse file
        let wav = std::env::temp_dir().join(format!("ds-prep-kit-{}.wav", std::process::id()));
        flat_wav(&wav);
        let (d, g, key) = filled("kit", 23 * one, kit_row(1.0, Some(wav.clone())));
        let r = make(&g, &key, &d, &d.join(PREPARED_DIR));
        assert!(r.is_ok(), "{r:?}");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_file(&wav);
    }

    /// #936: a volume with no room past the reserve, and a folder at its upper bound, still give an error; nothing is
    /// written.
    #[test]
    fn a_full_disk_and_a_full_folder_are_still_errors() {
        let (d, g, key) = filled("full", 0, kit_row(600.0, None));
        let need = estimate_bytes(&g.rows[0]);
        let out = d.join(PREPARED_DIR);
        let r = make_with(&g, &key, &d, &out, &|_| DISK_RESERVE_BYTES + need - 1);
        assert_eq!(r, Err(DISK_FULL.to_string()));
        assert!(!out.join("Kit_spike.wav.tmp").exists() && !out.join("Kit_spike.wav").exists());
        assert!(
            free_bytes(&out) < u64::MAX && free_bytes(&out) > 0,
            "the system answers"
        );
        let (d, g, key) = filled("full", CAP_BYTES - need + 1, kit_row(600.0, None));
        assert_eq!(make(&g, &key, &d, &d.join(PREPARED_DIR)), Err(TOO_LARGE.to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #936: the estimate counts the bytes per sample of the file that is written (the format of the source).
    #[test]
    fn the_estimate_uses_the_sample_format_that_is_written() {
        let wav = std::env::temp_dir().join(format!("ds-prep-24-{}.wav", std::process::id()));
        let spec = WavSpec {
            sample_rate: 96_000,
            channels: 1,
            format: WavFormat::Pcm24,
            extensible: false,
            channel_mask: 0,
        };
        write_wav(&wav, &spec, &[0.0; 16], None).unwrap();
        assert_eq!(estimate_bytes(&kit_row(600.0, Some(wav.clone()))), 600 * 96_000 * 3);
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn the_size_is_estimated_before_anything_is_written_and_a_set_over_the_bound_is_refused() {
        let long = row(
            "q1",
            "Long",
            vec![clip("x", 0.0, 600.0, 0.0, 1.0)],
            vec![src("x", &[1.0], 48_000)],
        );
        assert_eq!(estimate_bytes(&long), 600 * 48_000 * 4);
        let huge = row(
            "q1",
            "Huge",
            vec![clip("x", 0.0, 100_000.0, 0.0, 1.0)],
            vec![src("x", &[1.0], 48_000)],
        );
        let d = std::env::temp_dir().join(format!("ds-prep-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let key = ("q1".to_string(), Kind::Spike);
        let g = Gathered {
            rows: vec![huge],
            map: TempoMap::default(),
            tempo_key: String::new(),
            stems: HashMap::from([
                ("q1".to_string(), "Huge".to_string()),
                ("~merged".to_string(), MERGED_STEM.to_string()),
            ]),
            names: HashMap::from([(key.clone(), "Huge_spike.wav".to_string())]),
        };
        let r = make(&g, &key, &d, &d.join(PREPARED_DIR));
        assert_eq!(r, Err(TOO_LARGE.to_string()));
        assert!(
            !d.join(PREPARED_DIR).join("Huge_spike.wav.tmp").exists(),
            "nothing was written"
        );
        // the sum of several audio parts is bounded in memory too
        let parts = row(
            "q1",
            "P",
            vec![clip("x", 0.0, 100_000.0, 0.0, 1.0), clip("y", 0.0, 100_000.0, 0.0, 1.0)],
            vec![src("x", &[1.0], 48_000), src("y", &[1.0], 48_000)],
        );
        assert_eq!(
            write_audio_row(&parts, &d.join("o.wav")),
            Err("not enough memory for the audio spikes of this row".into())
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_hostile_name_never_reaches_a_path_outside_the_prepared_folder() {
        let d = std::env::temp_dir().join(format!("ds-prep-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let r = row(
            "q1",
            "x",
            vec![clip("x", 0.0, 1.0, 0.0, 1.0)],
            vec![src("x", &[0.5], 48_000)],
        );
        for bad in ["../x_spike.mid", "/abs_spike.mid", "a/b_spike.mid"] {
            let key = ("q1".to_string(), Kind::Midi);
            let g = Gathered {
                rows: vec![r.clone()],
                map: TempoMap::default(),
                tempo_key: String::new(),
                stems: HashMap::new(),
                names: HashMap::from([(key.clone(), bad.to_string())]),
            };
            let out = make(&g, &key, &d, &d.join(PREPARED_DIR));
            assert_eq!(out, Err("the name is not allowed".to_string()), "{bad}");
        }
        assert!(!d.join("x_spike.mid").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_closures_of_the_preparation_do_not_keep_the_document_alive_and_the_worker_ends_with_it() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        struct Doc;
        let doc = Arc::new(Doc);
        let (w1, w2, w3) = (Arc::downgrade(&doc), Arc::downgrade(&doc), Arc::downgrade(&doc));
        let page = Arc::new(PageHandle::default());
        let prep = Prep::new(
            page,
            Arc::new(move || w1.upgrade().map(|_| Rows::default()).unwrap_or_default()),
            Arc::new(move || {
                w2.upgrade().map(|_| ()).map_or_else(
                    || crate::tempo_ara::choose(None, "closed", None),
                    |_| crate::tempo_ara::choose(None, "x", None),
                )
            }),
            Arc::new(move || w3.upgrade().map(|_| HashMap::new()).unwrap_or_default()),
        );
        let weak_doc = Arc::downgrade(&doc);
        let weak_prep = Arc::downgrade(&prep);
        prep.wake();
        let ended = Arc::clone(&prep.ended);
        assert!(!ended.load(std::sync::atomic::Ordering::SeqCst), "the worker runs");
        drop(doc);
        assert!(
            weak_doc.upgrade().is_none(),
            "the document is freed although the preparation lives"
        );
        drop(prep);
        let t0 = Instant::now();
        while !ended.load(std::sync::atomic::Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(weak_prep.upgrade().is_none(), "the preparation is freed");
        assert!(
            ended.load(std::sync::atomic::Ordering::SeqCst),
            "the worker thread has ended"
        );
    }

    #[test]
    fn a_poll_that_says_done_wakes_the_worker_once_for_a_job_not_at_every_answer() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (svc, sid, root) = two_tracks("poll");
        let prep = prep_of(&svc, &sid, &root);
        let seq = |p: &Arc<Prep>| p.lock().wake_seq;
        prep.command_done(true, false); // a command that writes the project
        let s1 = seq(&prep);
        prep.command_done(false, true); // the first `done` of the job
        let s2 = seq(&prep);
        assert_eq!(s2, s1 + 1);
        for _ in 0..5 {
            prep.command_done(false, true); // the page polls every 2 s: no wake, or the quiet time would restart for ever
        }
        assert_eq!(seq(&prep), s2);
        prep.command_done(false, false);
        assert_eq!(seq(&prep), s2);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------ round 3

    /// Tests that start a worker thread and read or set the global stop sign run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    type RowSpec = Arc<Mutex<Vec<(String, String, String)>>>;

    /// A preparation whose rows (id, name, source) the test changes while it runs.
    fn prep_rows(svc: &drumspike_app::Service, sid: &str, root: &Path, specs: &RowSpec) -> Arc<Prep> {
        let page = Arc::new(PageHandle::default());
        page.set(Some(svc.clone()));
        page.set_sid(Some(sid.to_string()));
        let sp = Arc::clone(specs);
        let wavs: HashMap<String, (PathBuf, u32)> = ["lead", "sub"]
            .iter()
            .map(|k| ((*k).to_string(), (root.join("daw").join(format!("{k}.wav")), 48_000)))
            .collect();
        Prep::new(
            page,
            Arc::new(move || Rows {
                rows: sp
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(id, name, src)| crate::rows::Row {
                        id: id.clone(),
                        name: name.clone(),
                        srcs: vec![src.clone()],
                        clips: vec![clip(src, 0.0, 3.5, 0.0, 1.0)],
                        colour: None,
                        daw_name: None,
                    })
                    .collect(),
                ..Rows::default()
            }),
            Arc::new(|| crate::tempo_ara::choose(None, "test", None)),
            Arc::new(move || wavs.clone()),
        )
    }

    fn spec(id: &str, name: &str, src: &str) -> (String, String, String) {
        (id.into(), name.into(), src.into())
    }

    #[test]
    fn a_new_row_whose_spike_file_has_the_name_of_another_rows_audio_file_never_changes_that_audio_set() {
        let (svc, sid, root) = two_tracks("p1");
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}]))
            .unwrap();
        svc.events_set(&sid, "sub", &json!([{"t": 0.5, "v": 100}])).unwrap();
        let specs: RowSpec = Arc::new(Mutex::new(vec![spec("q-lead", "Snare", "lead")]));
        let prep = prep_rows(&svc, &sid, &root, &specs);
        prep.lock().used = [true, true];
        prep.cycle(true, true);
        let audio = [("q-lead".to_string(), Kind::Audio)];
        let first = prep.take(&audio).unwrap();
        assert_eq!(first[0].file_name().unwrap(), "Snare_audio_spike.wav");
        let a = std::fs::read(&first[0]).unwrap();
        // a new row "Snare_audio" with the spike kind: its file name is the file name of the audio set of "Snare"
        specs.lock().unwrap().push(spec("q-sub", "Snare_audio", "sub"));
        prep.cycle(true, true);
        let again = prep.take(&audio).unwrap();
        assert_eq!(
            again[0].file_name().unwrap(),
            "Snare (2)_audio_spike.wav",
            "the audio set is renamed: stale, made again"
        );
        assert_eq!(
            std::fs::read(&again[0]).unwrap(),
            a,
            "its content is still the audio, not the spike"
        );
        let spike = prep.take(&[("q-sub".to_string(), Kind::Spike)]).unwrap();
        assert_eq!(
            spike[0].file_name().unwrap(),
            "Snare_audio_spike 2.wav",
            "the delivered name was taken: numbered"
        );
        assert_ne!(std::fs::read(&spike[0]).unwrap(), a);
        assert_eq!(
            std::fs::read(&first[0]).unwrap(),
            a,
            "what was delivered keeps its bytes"
        );
        // the rule itself: a fresh holder is never overwritten, a stale one is dropped
        let mut st = prep.lock();
        let (k, other) = (("q-x".to_string(), Kind::Spike), ("q-y".to_string(), Kind::Audio));
        let out = PathBuf::from("/p/Snare_audio_spike.wav");
        st.ready.insert(
            other.clone(),
            Ready {
                fp: 7,
                prepared: vec![out.clone()],
            },
        );
        st.want.insert(other.clone(), 7);
        assert!(matches!(held_by_other(&st, &k, &out), Held::Fresh));
        st.want.insert(other.clone(), 8);
        assert!(matches!(held_by_other(&st, &k, &out), Held::Stale(_)));
        assert!(
            matches!(held_by_other(&st, &other, &out), Held::No),
            "a set does not hold against itself"
        );
        drop(st);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn when_a_link_fails_the_file_is_copied_never_over_a_file_and_the_same_bytes_are_reused() {
        let d = std::env::temp_dir().join(format!("ds-prep-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("p")).unwrap();
        std::fs::create_dir_all(d.join("o")).unwrap();
        let no_link =
            |_: &Path, _: &Path| -> std::io::Result<()> { Err(std::io::Error::other("no hard links on this volume")) };
        std::fs::write(d.join("p/A_spike.mid"), b"ONE").unwrap();
        let first = deliver_with(&d.join("p/A_spike.mid"), &d.join("o"), &no_link).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"ONE");
        assert_eq!(first.file_name().unwrap(), "A_spike.mid");
        // the same bytes again (no inode in common): reused, no second file
        assert_eq!(
            deliver_with(&d.join("p/A_spike.mid"), &d.join("o"), &no_link).unwrap(),
            first
        );
        // new content under the name: a numbered copy, the first copy is not replaced
        std::fs::write(d.join("p/tmp"), b"TWO").unwrap();
        std::fs::rename(d.join("p/tmp"), d.join("p/A_spike.mid")).unwrap();
        let second = deliver_with(&d.join("p/A_spike.mid"), &d.join("o"), &no_link).unwrap();
        assert_eq!(second.file_name().unwrap(), "A_spike 2.mid");
        assert_eq!(std::fs::read(&first).unwrap(), b"ONE");
        assert_eq!(std::fs::read(&second).unwrap(), b"TWO");
        let left: Vec<String> = std::fs::read_dir(d.join("o"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into())
            .collect();
        assert_eq!(left.len(), 2, "no temporary file is left: {left:?}");
        // the copy fails too (the folder cannot be written): an error
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(d.join("ro")).unwrap();
        std::fs::set_permissions(d.join("ro"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = deliver_with(&d.join("p/A_spike.mid"), &d.join("ro"), &no_link);
        std::fs::set_permissions(d.join("ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err(), "{r:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_change_of_the_tempo_wakes_the_worker_and_the_handles_stop_saying_ready() {
        let (svc, sid, root) = two_tracks("tempo");
        let page = Arc::new(PageHandle::default());
        page.set(Some(svc.clone()));
        page.set_sid(Some(sid));
        let bpm = Arc::new(Mutex::new(120.0f64));
        let b = Arc::clone(&bpm);
        let prep = Prep::new(
            page,
            Arc::new(Rows::default),
            Arc::new(move || {
                let mut a = crate::tempo_ara::choose(None, "test", None);
                a.map = Some(TempoMap {
                    bpm: *b.lock().unwrap(),
                    ..TempoMap::default()
                });
                a
            }),
            Arc::new(HashMap::new),
        );
        assert!(!prep.tempo_changed(), "the first look only remembers");
        assert!(!prep.tempo_changed(), "the same tempo");
        *bpm.lock().unwrap() = 97.3;
        assert!(prep.tempo_changed(), "another tempo");
        assert!(!prep.tempo_changed(), "once for a change");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stop_during_a_long_job_ends_the_worker_within_the_unload_wait() {
        let _serial = serial();
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (svc, sid, root) = two_tracks("stop");
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}])).unwrap();
        let specs: RowSpec = Arc::new(Mutex::new(vec![spec("q-lead", "SLOWJOB", "lead")]));
        let prep = prep_rows(&svc, &sid, &root, &specs);
        let ended = Arc::clone(&prep.ended);
        prep.wake();
        prep.kick();
        let t0 = Instant::now();
        while prep.lock().busy.is_none() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(prep.lock().busy.is_some(), "the long job runs (it would take 10 s)");
        let t1 = Instant::now();
        let stopped_in_time = stop_all(Duration::from_millis(1500));
        let took = t1.elapsed();
        STOP.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(
            stopped_in_time && took < Duration::from_millis(1500),
            "stop_all returned after {took:?}"
        );
        assert!(ended.load(std::sync::atomic::Ordering::SeqCst), "the worker has ended");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn with_no_export_folder_the_state_the_page_gets_says_so_and_the_memory_cap_is_the_one_of_the_audio_sum() {
        let (svc, sid, root) = two_tracks("nofolder");
        let specs: RowSpec = Arc::new(Mutex::new(vec![spec("q-lead", "Kick", "lead")]));
        let prep = prep_rows(&svc, &sid, &root, &specs);
        {
            let mut st = prep.lock();
            st.cycles = 2;
            st.clean_seq = st.wake_seq;
            st.want.insert(("q-lead".into(), Kind::Midi), 1);
            st.no_folder = true;
        }
        // state_json is what the page gets (the shell command and the event)
        let v = prep.state_json();
        assert_eq!(v["rows"][0]["midi"]["state"], "error");
        assert_eq!(v["rows"][0]["midi"]["why"], "no export folder");
        assert_eq!(
            MEM_CAP_BYTES,
            1024 * 1024 * 1024,
            "used by write_audio_row; tested in the_size_is_estimated_before_anything_is_written..."
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_midi_and_merged_files_of_a_row_are_written_and_the_merged_one_has_one_note_track() {
        let d = std::env::temp_dir().join(format!("ds-prep-mid-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let a = row(
            "q1",
            "Kick",
            vec![clip("x", 0.0, 4.0, 1.0, 1.0)],
            vec![src("x", &[0.5, 1.5], 48_000)],
        );
        let mut b = row(
            "q2",
            "Snare",
            vec![clip("y", 0.0, 4.0, 0.0, 1.0)],
            vec![src("y", &[1.0], 48_000)],
        );
        b.note = 40;
        write_midi_row(&a, &TempoMap::default(), &d.join("a.mid")).unwrap();
        write_merged(&[a, b], &TempoMap::default(), &d.join("m.mid")).unwrap();
        let bytes = std::fs::read(d.join("m.mid")).unwrap();
        assert_eq!(&bytes[..4], b"MThd");
        assert_eq!(
            u16::from_be_bytes([bytes[10], bytes[11]]),
            2,
            "the tempo track and one note track"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    // ------------------------------------------------------------ #599: the disk space of the prepared audio sets

    /// A time long after any grace period.
    fn far() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    fn prepared_names(prep: &Arc<Prep>) -> Vec<String> {
        let dir = prep.exports_dir().unwrap().join(PREPARED_DIR);
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn handle_states(prep: &Arc<Prep>) -> Vec<(String, String, String)> {
        prep.state_json()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["midi"]["state"].as_str().unwrap().to_string(),
                    r["spike"]["state"].as_str().unwrap().to_string(),
                    r["audio"]["state"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    /// Two tracks, both wav kinds in use and every set made; no worker thread (the test makes each pass itself).
    fn prepared_with_wavs(tag: &str) -> (PathBuf, Arc<Prep>) {
        let (svc, sid, root) = two_tracks(tag);
        svc.events_set(&sid, "lead", &json!([{"t": 0.25, "v": 100}, {"t": 1.25, "v": 100}]))
            .unwrap();
        svc.events_set(&sid, "sub", &json!([{"t": 0.5, "v": 100}])).unwrap();
        let prep = prep_of(&svc, &sid, &root);
        prep.lock().started = true;
        prep.lock().used = [true, true];
        prep.cycle(true, true);
        (root, prep)
    }

    /// #599 (D1): the last editor closes: the audio sets leave `.prepared/` (and the books), the MIDI sets and the merged file stay, no handle says ready for a file
    /// that is gone, nothing makes them again while no editor is open, and the next open makes them again by itself (no press: the kinds stay in use).
    #[test]
    fn the_audio_sets_go_when_the_last_editor_closes_and_come_back_at_the_next_open() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("release");
        let all = prepared_names(&prep);
        assert_eq!(all.len(), 7, "2 MIDI, 2 spike, 2 audio and the merged file: {all:?}");
        assert!(handle_states(&prep)
            .iter()
            .all(|s| *s == ("ready".into(), "ready".into(), "ready".into())));
        // a drag holds a link in Dragged/: it is not touched at all
        let took = prep
            .take(&[("q-lead".to_string(), Kind::Spike), ("q-lead".to_string(), Kind::Midi)])
            .unwrap();
        let dragged_bytes: Vec<Vec<u8>> = took.iter().map(|p| std::fs::read(p).unwrap()).collect();
        prep.editors_closed();
        prep.release_tick(far());
        let left = prepared_names(&prep);
        assert_eq!(left.len(), 3, "the MIDI sets and the merged file stay: {left:?}");
        assert!(left.iter().all(|n| !n.ends_with(".wav")), "{left:?}");
        let states = handle_states(&prep);
        assert!(
            states
                .iter()
                .all(|s| s.0 == "ready" && s.1 == "preparing" && s.2 == "preparing"),
            "a handle never says ready for a file that is gone, and says preparing, not an error: {states:?}"
        );
        assert_eq!(
            took.iter().map(|p| std::fs::read(p).unwrap()).collect::<Vec<_>>(),
            dragged_bytes,
            "the files of Dragged/ keep their bytes"
        );
        // no editor is open: a pass (a wake of the worker) does not make the sets again
        prep.cycle(true, true);
        assert_eq!(prepared_names(&prep), left, "the closed document makes no audio set");
        assert_eq!(
            prep.take(&[("q-lead".to_string(), Kind::Spike)]).unwrap_err().0,
            409,
            "a take of a removed set waits for the new one (and proves an editor: the sets come back)"
        );
        // the next open: the kinds were in use, so the handles get ready again with no press
        prep.editors_opened();
        assert!(prep.lock().used == [true, true], "used stays remembered");
        prep.cycle(true, true);
        assert_eq!(prepared_names(&prep), all, "the same 7 files are back");
        assert!(handle_states(&prep)
            .iter()
            .all(|s| *s == ("ready".into(), "ready".into(), "ready".into())));
        assert!(prep.take(&[("q-lead".to_string(), Kind::Spike)]).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 (D1), the fault runs: `no-release` leaves the sets on the disk, `no-reopen` never makes them again. The same checks of the test above see both.
    #[test]
    #[cfg(feature = "test-switches")]
    fn the_fault_runs_of_the_release_fail_the_checks_for_their_named_reason() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("release-fault");
        let _g = FaultGuard::set("no-release");
        prep.editors_closed();
        prep.release_tick(far());
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            4,
            "no-release: the audio sets are still there after the close"
        );
        drop(_g);
        let _g = FaultGuard::set("no-reopen");
        prep.editors_closed();
        prep.release_tick(far());
        assert_eq!(prepared_names(&prep).len(), 3);
        prep.editors_opened();
        prep.cycle(true, true);
        assert_eq!(
            prepared_names(&prep).len(),
            3,
            "no-reopen: the audio sets never come back"
        );
        assert!(handle_states(&prep).iter().all(|s| s.1 == "preparing"));
        drop(_g);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Sets the fault `DS_ARA_PREPARE_FAULT` for the test and clears it again (the tests that use it run one after the other: `serial`).
    #[cfg(feature = "test-switches")]
    struct FaultGuard;
    #[cfg(feature = "test-switches")]
    impl FaultGuard {
        fn set(f: &str) -> FaultGuard {
            std::env::set_var("DS_ARA_PREPARE_FAULT", f);
            FaultGuard
        }
    }
    #[cfg(feature = "test-switches")]
    impl Drop for FaultGuard {
        fn drop(&mut self) {
            std::env::remove_var("DS_ARA_PREPARE_FAULT");
        }
    }

    /// #599 (D1): a set that a running export copies is not removed: the removal waits, the export delivers the complete file, and the removal runs after it.
    /// A take that is in progress holds the sets the same way.
    #[test]
    fn a_set_under_a_running_export_or_a_take_is_not_removed() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("release-export");
        let spike = prep.exports_dir().unwrap().join(PREPARED_DIR);
        let want: Vec<u8> = std::fs::read(spike.join("lead_spike.wav")).unwrap();
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let in_copy = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let go = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (in2, go2) = (Arc::clone(&in_copy), Arc::clone(&go));
        let (prep2, dest2) = (Arc::clone(&prep), dest.clone());
        let runner = std::thread::spawn(move || {
            let hooks = real_hooks_with(
                Box::new(|a, b| std::fs::rename(a, b)),
                Box::new(move |a, b, c| {
                    in2.store(true, std::sync::atomic::Ordering::SeqCst);
                    while !go2.load(std::sync::atomic::Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    copy_file(a, b, c)
                }),
                Box::new(|| {}),
            );
            prep2.export_to_with(&[it("q-lead", "spike")], &dest2, &[], false, &hooks)
        });
        let t0 = Instant::now();
        while !in_copy.load(std::sync::atomic::Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(in_copy.load(std::sync::atomic::Ordering::SeqCst), "the export copies");
        prep.editors_closed();
        prep.release_tick(far());
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            4,
            "nothing of the audio sets is removed while an export holds them"
        );
        go.store(true, std::sync::atomic::Ordering::SeqCst);
        let got = runner.join().unwrap().unwrap();
        assert_eq!(got["spikes"].as_u64(), Some(1));
        let delivered: Vec<PathBuf> = std::fs::read_dir(&dest).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(delivered.len(), 1);
        assert_eq!(
            std::fs::read(&delivered[0]).unwrap(),
            want,
            "the export delivered the complete file"
        );
        // the removal comes at the next tick, now that nothing holds the sets
        prep.release_tick(far());
        assert_eq!(prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(), 0);
        // a take holds them as well
        prep.editors_opened();
        prep.cycle(true, true);
        let hold = HoldGuard::new(&prep.holds);
        prep.editors_closed();
        prep.release_tick(far());
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            4,
            "held by a take"
        );
        drop(hold);
        prep.release_tick(far());
        assert_eq!(prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 (D2): the removal names the exact files of the plugin's own sets: a file of another name in `.prepared/`, a folder and a link in place of a set stay;
    /// a set that is gone already is no error.
    #[test]
    fn the_removal_names_exact_files_and_never_follows_a_link_or_removes_another_file() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("release-exact");
        let dir = prep.exports_dir().unwrap().join(PREPARED_DIR);
        let outside = root.join("outside.txt");
        std::fs::write(&outside, b"KEEP").unwrap();
        std::fs::write(dir.join("notes.wav"), b"not a set").unwrap(); // a wav that no set holds
        std::fs::create_dir_all(dir.join("sub.wav")).unwrap();
        std::fs::write(dir.join("sub.wav").join("inner.wav"), b"inner").unwrap();
        let lead_spike = dir.join("lead_spike.wav");
        assert!(lead_spike.is_file(), "{:?}", prepared_names(&prep));
        std::fs::remove_file(&lead_spike).unwrap();
        std::os::unix::fs::symlink(&outside, &lead_spike).unwrap(); // a link in place of a set
        let gone = dir.join("sub_audio_spike.wav");
        std::fs::remove_file(&gone).unwrap(); // a set that is gone already
        prep.editors_closed();
        prep.release_tick(far());
        assert_eq!(std::fs::read(&outside).unwrap(), b"KEEP", "a link is never followed");
        assert!(
            std::fs::symlink_metadata(&lead_spike).is_ok(),
            "a link is not one of our files: it stays"
        );
        assert_eq!(
            std::fs::read(dir.join("notes.wav")).unwrap(),
            b"not a set",
            "no pattern delete"
        );
        assert_eq!(
            std::fs::read(dir.join("sub.wav").join("inner.wav")).unwrap(),
            b"inner",
            "no recursion"
        );
        assert!(
            !dir.join("lead_audio_spike.wav").exists(),
            "the other sets of the books are removed"
        );
        assert!(!dir.join("sub_spike.wav").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 (D1): at the unload the audio sets go too, with no editor closed first; and the time since the removal is no wait of the watchdog after the open.
    #[test]
    fn the_unload_removes_the_audio_sets_and_a_long_closed_time_is_no_watchdog_error() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("release-unload");
        prep.release_sets(true, None);
        assert_eq!(prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(), 0);
        assert_eq!(prepared_names(&prep).len(), 3, "the MIDI sets stay");
        // closed for a long time: the books hold old marks of work that is due
        prep.editors_closed();
        let old = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap();
        for k in [("q-lead".to_string(), Kind::Spike), ("q-sub".to_string(), Kind::Audio)] {
            prep.lock().pending_since.insert(k, old);
        }
        prep.editors_opened();
        let states = handle_states(&prep);
        assert!(
            states.iter().all(|s| s.1 == "preparing" && s.2 == "preparing"),
            "an hour of closed time is no error after the open: {states:?}"
        );
        prep.cycle(true, true);
        assert!(handle_states(&prep)
            .iter()
            .all(|s| *s == ("ready".into(), "ready".into(), "ready".into())));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599: the numbers of the ticket for the song of the measure (ten minutes, 12 tracks): the disk use before and after a close, and the time until the
    /// handles are ready again after the next open. Run: `cargo test --release -p drumspike-ara --lib measure_the_release -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measure: prints numbers, writes about 3 GB"]
    fn measure_the_release_of_the_audio_sets_of_a_ten_minute_song_with_twelve_tracks() {
        let _serial = serial();
        let (n, secs) = (12usize, 600.0f64);
        let (svc, sid, root) = many_tracks("measure-release", n, secs, 700);
        let prep = prep_many(&svc, &sid, &root, n, secs);
        prep.lock().started = true;
        prep.lock().used = [true, false];
        prep.cycle(true, true);
        let dir = prep.exports_dir().unwrap().join(PREPARED_DIR);
        let size = |d: &Path| -> u64 {
            std::fs::read_dir(d)
                .unwrap()
                .flatten()
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        };
        let before = size(&dir);
        prep.editors_closed();
        let t = Instant::now();
        prep.release_tick(far());
        let rm_ms = t.elapsed().as_millis();
        let after = size(&dir);
        let t = Instant::now();
        prep.editors_opened();
        prep.cycle(true, true);
        let back_ms = t.elapsed().as_millis();
        let ready = handle_states(&prep).iter().all(|s| s.0 == "ready" && s.1 == "ready");
        let t = Instant::now();
        drop(prep); // the teardown of the document removes the sets that the books hold
        let teardown_ms = t.elapsed().as_millis();
        let after_drop = size(&dir);
        println!(
            "MEASURE release, ten minutes, 12 tracks, spike kind in use: .prepared/ {} MB before the close, {} MB after ({} ms to remove); \
             after the next open the handles are ready again after {back_ms} ms (all ready: {ready}); the teardown of the document removed them in {teardown_ms} ms ({} MB left)",
            before / 1_000_000,
            after / 1_000_000,
            rm_ms,
            after_drop / 1_000_000
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------ #599 round 2

    /// The signature of the files of `.prepared/`: names, sizes and modification times (a rewrite changes it).
    fn prepared_sig(prep: &Arc<Prep>) -> Vec<(String, u64, u128)> {
        let dir = prep.exports_dir().unwrap().join(PREPARED_DIR);
        let mut v: Vec<(String, u64, u128)> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                let m = e.metadata().unwrap();
                let t = m
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                (e.file_name().to_string_lossy().into_owned(), m.len(), t)
            })
            .collect();
        v.sort();
        v
    }

    /// #599 round 2 (M1): the editor closes and opens again inside the grace period (100 ms, 1 s, 10 s): nothing is removed, nothing is made again, the handles
    /// are ready the whole time. After the period with no editor the sets go.
    #[test]
    fn an_open_inside_the_grace_period_removes_and_rewrites_nothing() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("grace");
        let before = prepared_sig(&prep);
        let jobs = prep.lock().jobs;
        for after in [100u64, 1_000, 10_000] {
            prep.editors_opened(); // an editor is open (the count)
            prep.editors_closed();
            prep.release_tick(Instant::now() + Duration::from_millis(after));
            assert_eq!(prepared_sig(&prep), before, "after {after} ms nothing was touched");
            assert!(
                handle_states(&prep)
                    .iter()
                    .all(|s| *s == ("ready".into(), "ready".into(), "ready".into())),
                "ready the whole time"
            );
            prep.editors_opened();
            assert!(!prep.lock().released);
            prep.editors_closed();
            prep.editors_opened(); // the next round starts with an open editor
            prep.editors_closed();
            prep.release_tick(Instant::now() + Duration::from_millis(after));
            prep.editors_opened();
            prep.cycle(true, true);
            assert_eq!(prepared_sig(&prep), before, "an open cancels with no rewrite");
            prep.editors_closed();
        }
        assert_eq!(prep.lock().jobs, jobs, "no job ran");
        // no editor for 61 s: removed
        prep.release_tick(Instant::now() + Duration::from_secs(61));
        assert_eq!(prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 round 2 (M1), fault run `no-grace`: the removal comes at once, so the same short close-and-open removes and rewrites the sets (the stage counts the rewrites).
    #[test]
    #[cfg(feature = "test-switches")]
    fn the_fault_no_grace_removes_inside_the_period() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("nograce");
        let before = prepared_sig(&prep);
        let _g = FaultGuard::set("no-grace");
        prep.editors_closed();
        prep.release_tick(Instant::now() + Duration::from_millis(100));
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            0,
            "no-grace: removed at once"
        );
        prep.editors_opened();
        prep.cycle(true, true);
        assert_ne!(prepared_sig(&prep), before, "and rewritten");
        drop(_g);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 round 2 (S2): a flag that stayed set although an editor is open (the count missed it) is cancelled by a user action that only an open editor makes.
    #[test]
    fn a_press_or_a_take_proves_an_editor_and_cancels_a_release() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("prove");
        for how in ["want", "take", "export"] {
            prep.editors_closed();
            prep.release_tick(far());
            assert!(prep.lock().released, "released");
            match how {
                "want" => prep.want_kind(Kind::Spike, None),
                "take" => {
                    let _ = prep.take(&[("q-lead".to_string(), Kind::Spike)]);
                }
                _ => {
                    let d = root.join("out");
                    std::fs::create_dir_all(&d).unwrap();
                    let _ = prep.export_to(&[it("q-lead", "spike")], &d, &[], true);
                }
            }
            assert!(!prep.lock().released, "{how}: the release is cancelled");
            prep.cycle(true, true);
            assert_eq!(prepared_names(&prep).len(), 7, "{how}: the sets are back");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 round 2 (S3): a take that is on its way holds the sets: a removal that comes while it links does not take the file away. Fault run `no-hold`: the take fails.
    #[test]
    #[cfg(feature = "test-switches")]
    fn a_take_holds_the_sets_and_the_fault_no_hold_loses_the_file() {
        let _serial = serial();
        for fault in ["slow-take", "slow-take,no-hold"] {
            let (root, prep) = prepared_with_wavs("takehold");
            let g = FaultGuard::set(fault);
            let (p2, ok) = (Arc::clone(&prep), Arc::new(Mutex::new(None)));
            let ok2 = Arc::clone(&ok);
            let h = std::thread::spawn(move || {
                *ok2.lock().unwrap() = Some(p2.take(&[("q-lead".to_string(), Kind::Spike)]).is_ok());
            });
            std::thread::sleep(Duration::from_millis(250)); // the take has picked the files and waits
            prep.editors_closed();
            prep.release_tick(far());
            h.join().unwrap();
            let took = ok.lock().unwrap().unwrap();
            assert_eq!(
                took,
                fault == "slow-take",
                "{fault}: a held set is delivered, an unheld one is gone when the link comes"
            );
            drop(g);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// #599 round 2 (S4): the document goes (the preparation is freed): the audio sets of the books are removed by their exact names, the MIDI sets stay.
    #[test]
    fn the_teardown_of_the_document_removes_the_audio_sets() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("teardown");
        let dir = prep.exports_dir().unwrap().join(PREPARED_DIR);
        std::fs::write(dir.join("other.wav"), b"not ours").unwrap();
        drop(prep);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["Drums_merged.mid", "lead_spike.mid", "other.wav", "sub_spike.mid"],
            "{left:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 round 2 (S5): the unload never waits longer than its bound: a hold that never ends keeps the sets (no file is taken from it) and the call returns;
    /// a deadline that is over leaves the files, which `clean_prepared` removes at the next pass.
    #[test]
    fn the_unload_is_bounded_by_a_hold_that_never_ends_and_by_a_deadline() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("unload-bound");
        let hold = HoldGuard::new(&prep.holds);
        let t = Instant::now();
        prep.release_at_unload(Duration::from_millis(100), Duration::from_secs(1));
        assert!(t.elapsed() < Duration::from_secs(2), "returned after {:?}", t.elapsed());
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            4,
            "the held sets stay"
        );
        drop(hold);
        prep.release_at_unload(Duration::from_millis(100), Duration::ZERO);
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            4,
            "the deadline was over: the files are left"
        );
        prep.cycle(true, true);
        assert_eq!(
            prepared_names(&prep).iter().filter(|n| n.ends_with(".wav")).count(),
            0,
            "the next pass removes what no set holds (the next open of the project)"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #599 round 2 (S6): the folder of the prepared files changed: the audio sets of the OLD folder are removed by their exact paths first; another file there stays.
    #[test]
    fn a_changed_prepared_folder_releases_the_audio_sets_of_the_old_one() {
        let _serial = serial();
        let (root, prep) = prepared_with_wavs("moved");
        let old = root.join("old-exports").join(PREPARED_DIR);
        std::fs::create_dir_all(&old).unwrap();
        let dir = prep.exports_dir().unwrap().join(PREPARED_DIR);
        {
            // the books say the sets lie in the old folder (as after a move of the project)
            let mut st = prep.lock();
            st.prepared_dir = Some(old.clone());
            for (k, r) in st.ready.iter_mut() {
                if k.1.is_wav() {
                    let moved: Vec<PathBuf> = r.prepared.iter().map(|p| old.join(p.file_name().unwrap())).collect();
                    for (a, b) in r.prepared.iter().zip(&moved) {
                        std::fs::copy(a, b).unwrap();
                    }
                    r.prepared = moved;
                }
            }
        }
        std::fs::write(old.join("keep.txt"), b"mine").unwrap();
        prep.cycle(true, true);
        let mut left: Vec<String> = std::fs::read_dir(&old)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["keep.txt"],
            "the sets of the old folder are gone, the other file stays"
        );
        assert_eq!(prep.lock().prepared_dir.as_deref(), Some(dir.as_path()));
        assert!(handle_states(&prep).iter().all(|s| s.1 == "ready" && s.2 == "ready"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
