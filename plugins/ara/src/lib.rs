//! Drum Spike ARA plugin (M1a, #525): a CLAP plugin in Rust that speaks ARA 2 through the
//! plain C interface and analyses the host's tracks with the Drum Spike service
//! (`drumspike-app`), wrapped as a self-contained VST3 by `clap-wrapper`.
//!
//! One chain: host -> CLAP -> ARA document controller in Rust -> the samples of every
//! audio source written into the cache folder -> the app service on the project built
//! from the sources and the playback regions -> the hits back to the host as ARA notes.
//!
//! Every document controller owns one `drumspike_app::Service` and one project folder
//! (`<cache>/documents/<id>/`), made with the controller and dropped with it (M1b1, see
//! `service.rs`); the id is made once and stored in the ARA archive. Every analysed source
//! stays a track of the project; a destroyed source leaves it.
//!
//! Environment (the test switches of the check; a real host sets none of them):
//!
//! - `DS_ARA_CACHE`: the cache folder (default `~/Library/Caches/DrumSpike/ARA`).
//! - `DS_ARA_OUT`: where the plugin writes its report (one JSON object per line).
//! - `DS_ARA_FAULT=in-process`: the fault switch — the analysis runs inside `process`
//!   (the audio thread) on purpose, so the overrun check of the host can fail.
//! - `DS_ARA_SERVICE_FAULT=per-job`, `DS_ARA_TRACKS_FAULT=forget`, `DS_ARA_FOLDER_FAULT=shared`,
//!   `DS_ARA_DESTROY_FAULT=keep`, `DS_ARA_HOME_FAULT=1`, `DS_ARA_RESTORE_FAULT=decode|newid|empty`:
//!   the other fault switches of the check; each breaks exactly one line of the M1b1 gate
//!   (the old M1a behaviour), so the check of that line can fail.
//!
//! No analysis runs on the audio thread and none on the host's main thread: the audio
//! readers are created and destroyed on the main thread (the ARA rule), the reads and
//! the service job run on their own threads, and `process` only passes audio through —
//! except under the fault switch, which is the deliberate exception that proves the
//! overrun check of the host can fail. Every CLAP entry point and every ARA callback of
//! the plugin runs inside a panic guard.
#![allow(
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case,
    unused_variables,
    dead_code
)]

pub mod ara {
    #![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code)]
    include!(concat!(env!("OUT_DIR"), "/ara.rs"));
}
pub mod aax_codes;
pub mod cycle;
pub mod deliver;
pub mod editor;
pub mod firstopen;
pub mod hostfiles;
pub mod keys;
pub mod musical;
pub mod names;
mod pace;
pub mod playback;
pub mod prepare;
pub mod render;
pub mod resample;
pub mod rows;
pub mod selection;
pub mod service;
pub mod state;
pub mod tempo_ara;
pub mod transport;
pub mod userdefaults;
pub mod wav;

use ara::*;
use clap_sys::ext::audio_ports::*;
use clap_sys::ext::configurable_audio_ports::*;
use clap_sys::factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID};
use clap_sys::host::clap_host;
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{clap_process, clap_process_status, CLAP_PROCESS_CONTINUE};
use clap_sys::version::CLAP_VERSION;
use drumspike_app::lock::ProjectLock;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) struct SyncPtr<T>(pub T);
unsafe impl<T> Sync for SyncPtr<T> {}
unsafe impl<T> Send for SyncPtr<T> {}

/// The value of a fault or test switch of the check (`switches.json`, kinds `fault` and
/// `scenario`). The rule of the build: only a build with the cargo feature `test-switches` (the
/// gate builds it so) reads them; a delivery build has no such feature and always answers "not
/// set", so a variable in the environment of a host cannot change the plugin. The report
/// variables `DS_ARA_OUT` and `DS_ARA_CACHE` are not switches: they stay readable in both builds.
#[cfg(feature = "test-switches")]
pub(crate) fn test_switch(name: &str) -> Result<String, std::env::VarError> {
    std::env::var(name)
}

/// See the build with the feature: here the answer is always "not set".
#[cfg(not(feature = "test-switches"))]
pub(crate) fn test_switch(_name: &str) -> Result<String, std::env::VarError> {
    Err(std::env::VarError::NotPresent)
}

/// The version of the plugin crate as a C string: the ARA factory, the CLAP descriptor and the
/// bundle files (`check.sh`) all name this one value.
macro_rules! version_cs {
    () => {
        concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
    };
}

macro_rules! cs {
    ($s:literal) => {
        concat!($s, "\0").as_ptr() as *const c_char
    };
}

/// The boundary guard: every entry point runs its body inside `catch_unwind`. A panic
/// that reached the C ABI would abort the host; caught here, the entry point answers its
/// default. The default is explicit (`Result` and the CLAP status carry no `Default`).
/// `AssertUnwindSafe`: the bodies work on raw ARA handles and plugin state the unwind
/// cannot corrupt beyond what the default answer already covers.
fn guard<T>(where_: &'static str, default: T, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(v) => v,
        Err(_) => {
            eprintln!("drumspike-ara: caught panic in {where_}");
            default
        }
    }
}

unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// The properties an ARA update may change (the main thread writes, the worker reads).
#[derive(Debug, Clone, Default)]
struct SourceProps {
    name: String,
    persistent_id: String,
    sample_count: i64,
    sample_rate: f64,
    channels: i32,
}

/// The plugin state of one audio source of one document controller.
struct SourceState {
    /// Creation index in its document (stable key in the results; never reused).
    seq: usize,
    /// The document of the source (its folder, its service, its project).
    doc: Arc<DocShared>,
    /// The track of the source in the project, once it has one.
    track: Mutex<Option<String>>,
    /// The host destroyed the source.
    removed: AtomicBool,
    /// Name, persistent ID, sample count, rate and channels (the main thread updates).
    props: Mutex<SourceProps>,
    /// The host instance the reader reads through.
    host: SyncPtr<*const ARADocumentControllerHostInstance>,
    /// The host ref of the source.
    host_ref: SyncPtr<ARAAudioSourceHostRef>,
    /// The audio reader, created and destroyed on the main thread (the ARA rule).
    reader: Mutex<SyncPtr<ARAAudioReaderHostRef>>,
    /// The reader thread. Nobody waits for another lock or thread while this lock is held (#933).
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// #933: the reads whose handle was taken and whose join has not returned: they still count as running.
    joining: AtomicUsize,
    /// Set between `enableAudioSourceSamplesAccess(false)` and the join of the reader.
    cancel: AtomicBool,
    /// The cached WAV, set by the reader thread when the write committed.
    wav: Mutex<Option<PathBuf>>,
    /// The read failed.
    failed: AtomicBool,
    /// The playback regions of the source, each with its own id (the ARA update and
    /// destroy calls name the region, not a position in a list).
    regions: Mutex<Vec<RegionSlot>>,
    /// The notes of the source: `(sample, volume)` per event.
    notes: Mutex<Vec<[f64; 2]>>,
    /// #854: the tempo of the last detection with what it was computed from (notes, rate, role); a query with the same input
    /// reads it, so a host that polls does not detect again.
    tempo_cache: Mutex<Option<TempoCache>>,
    /// #678: the detected list of the track of the source as of its last round or the restore (the archive stores
    /// it, see `DocService::keep_detected`); `None`: no round gave one.
    detected: Mutex<Option<Vec<f64>>>,
    /// #867: what the host was told about the analysis of this source (see `progress_step`).
    progress: Mutex<ProgressState>,
    /// A job covered this source (its content is available).
    has_events: AtomicBool,
    /// #930: the sample rate (its bits) that the notes were made at, after the host changed it; 0: the rate of the
    /// source. The notes are not served at another rate (see [`notes_hidden`]).
    notes_rate: AtomicU64,
    /// The source takes part in the rounds once its audio is here: the host asked for its
    /// analysis, or the plugin took it as wanted (the host need not ask: LUNA does not).
    requested: AtomicBool,
    /// #908: the hits changed since the host was last told: the next source notice is followed by the notices for the
    /// audio modifications and the playback regions of the source. A notice for a failure or a setting alone leaves it unset.
    hits_changed: AtomicBool,
    /// The analysis of this source ended without a result (its read failed, its round failed
    /// or the service could not analyse its track). The host sees the analysis as complete
    /// (it must not wait for ever), and a new request tries again.
    analysis_failed: AtomicBool,
    /// The size of the committed WAV.
    wav_len: AtomicU64,
    /// #640: the samples of the committed WAV in memory (the playback renderer plays from them).
    audio: Mutex<Option<Arc<render::SourceAudio>>>,
    /// The generation of the audio: the host changed the samples (`updateAudioSourceContent`)
    /// that many times. Each generation has its own WAV file, so the old file stays until the
    /// new one is committed (M1b4).
    audio_gen: AtomicU64,
    /// The samples changed and the new analysis is not done: the source is incomplete for the
    /// host and needs a round although it has a result (M1b4).
    reanalyse: AtomicBool,
    /// The samples access of the host is on (the plugin reads the new samples at once when the
    /// host updates the content).
    access: AtomicBool,
    /// WAV files of earlier generations, deleted when the new one is committed.
    old_wavs: Mutex<Vec<PathBuf>>,
    /// The read of the new audio of a content update failed: when to try it again (the reader is
    /// made on the host's main thread, so `notifyModelUpdates` does it), and how many tries were made.
    read_retry_at: Mutex<Option<std::time::Instant>>,
    read_tries: std::sync::atomic::AtomicU32,
    /// The events of the track are from an earlier round (its last round had an error); the
    /// archive stores the mark and a restore keeps the track "needs analysis".
    stale: AtomicBool,
    /// F6 (#582): the hash of the samples of the live read (set when the read is committed).
    content_hash: Mutex<Option<u64>>,
    /// F6 (#582): the hash the archive stored for this source (a restore); an archive stores the live hash first.
    restored_hash: Mutex<Option<u64>>,
    /// F6: the sample count the archive stored (0: none; an archive of an earlier plugin).
    restored_count: std::sync::atomic::AtomicI64,
    /// F6 (#582): the source was restored with a track and its audio is not read yet. The project record of the
    /// track holds no file identity then; when the audio is read, the record is pointed at the new cache file
    /// (or, when the content is another, a new analysis follows). Cleared when the record is right.
    repair: AtomicBool,
    /// How often the repair of the record had to wait (no audio file yet, no track yet) and was planned again.
    repair_tries: std::sync::atomic::AtomicU32,
    /// #586: how often the service was busy for the repair (409) and it was planned again. Its own count: many busy
    /// tries must not use up the wait for the restore (and the other way round).
    repair_busy: std::sync::atomic::AtomicU32,
    /// #605: the repair gave up on a busy service and a late try is owed: ONE try at the next real trigger (the end of
    /// a round of the document, or the end of the wait for a job of the page). Cleared by the try; a try that is busy
    /// again sets it again and waits for the next trigger. Nothing polls.
    repair_late: AtomicBool,
    /// #605: the one more row of a late try that was busy again is written (at most one per restore).
    repair_late_row: AtomicBool,
    /// #693: a restore of this source is queued (the host's call set its state; the worker has not written its track yet):
    /// a round that publishes meanwhile leaves the source's state, its track and its map entries to the restore.
    restore_owed: AtomicBool,
    /// When the worker took the request that still waits for the audio of this source.
    requested_at: Mutex<Option<std::time::Instant>>,
    /// M1b10: the role that the DAW name gave at the last snapshot. A new name that gives another
    /// role marks the source as changed (the track gets the new role at the next round).
    label_role_seen: Mutex<Option<&'static str>>,
    /// A new role from the DAW name already marked this source and no snapshot took it since: a rename
    /// storm marks it once, and the settle time of the worker makes one round of it.
    role_touch_pending: AtomicBool,
    /// #872: the live audio modifications of this source (a clone of a clip is a second one). They share the hits, the hit edits and the
    /// Learn marks of the track; the page shows the count (no data change).
    mods: std::sync::atomic::AtomicUsize,
    /// #880: the size of the largest group of live playback regions of this source that play an overlapping range (an alias or a loop:
    /// the same hits twice). 0 with no region. The count of the track is the larger of this and `mods`.
    alias: std::sync::atomic::AtomicUsize,
    /// M1d4 (#578): the facts the states of the first open need.
    life: Life,
}

/// M1d4 (#578): the facts of one source that the states of the first open read. Times are `mono_ms() + 1` (0: not set).
struct Life {
    born: std::time::Instant,
    /// Why the source failed (the page words it in DAW terms).
    fail: Mutex<Option<firstopen::Fail>>,
    /// The read began / made progress last (a block was written).
    read_started: AtomicU64,
    read_progress: AtomicU64,
    /// The audio was committed and the analysis is waited for.
    ready_at: AtomicU64,
    /// A press of Retry that is not finished yet.
    retry_at: AtomicU64,
    /// The source is in the round that runs now.
    in_round: AtomicBool,
    /// A press of Retry asked for this source: its round analyses only the sources that were asked for.
    retry_only: AtomicBool,
    /// #593: a round of this source waits in the queue (a job of the page runs, or the service said 409): a press of Retry is refused while it waits.
    deferred: AtomicBool,
}

impl Life {
    fn new() -> Life {
        Life {
            born: std::time::Instant::now(),
            fail: Mutex::new(None),
            read_started: AtomicU64::new(0),
            read_progress: AtomicU64::new(0),
            ready_at: AtomicU64::new(0),
            retry_at: AtomicU64::new(0),
            in_round: AtomicBool::new(false),
            retry_only: AtomicBool::new(false),
            deferred: AtomicBool::new(false),
        }
    }
}

fn now1() -> u64 {
    mono_ms() + 1
}

/// M1d4: the source failed for this reason (the page shows it and offers Retry). A new failure ends a press of Retry.
fn set_fail(s: &SourceState, k: firstopen::Fail) {
    *s.life.fail.lock().unwrap_or_else(|e| e.into_inner()) = Some(k);
    s.life.retry_at.store(0, Ordering::SeqCst);
    if k == firstopen::Fail::Round && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("no-retry") {
        // the worker plans its tries after the round: until then (and for the time of the first wait and its round) the row says
        // analysing, not failed. `plan_retry` sets the exact time or ends it.
        let wait = retry_base().as_millis() as u64 * 2 + 3000;
        s.doc.auto_retry.store(now1() + wait, Ordering::SeqCst);
    }
}

/// M1d4: a round analysed the source: the failure, a press of Retry and the analysis clock are over (S3: the next re-analysis starts its clock again at its round).
fn clear_after_success(s: &SourceState) {
    *s.life.fail.lock().unwrap_or_else(|e| e.into_inner()) = None;
    s.life.retry_at.store(0, Ordering::SeqCst);
    s.life.ready_at.store(0, Ordering::SeqCst);
    s.life.retry_only.store(false, Ordering::SeqCst);
}

/// M1d4: the audio is coming or here: an old failure of the read is over (a late arrival brings the real state back).
fn clear_read_fail(s: &SourceState) {
    let mut f = s.life.fail.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(
        *f,
        Some(firstopen::Fail::Read | firstopen::Fail::AccessOff | firstopen::Fail::Late)
    ) {
        *f = None;
    }
}

/// M1d4: marks the sources of a round as in the round, and clears the mark whatever way the round ends.
struct RoundFlag(Vec<Arc<SourceState>>, bool);

impl RoundFlag {
    /// `retry`: the round is the Retry of some tracks (#593): it stamps the analysis clock of every track that takes part, so it clears the clock of every one of them
    /// when it ends (a track that this round did not analyse would keep a clock that nothing ends, and fail as "took too long" at a later re-analysis).
    fn set(list: Vec<Arc<SourceState>>, retry: bool) -> RoundFlag {
        for s in &list {
            s.life.in_round.store(true, Ordering::SeqCst);
            s.life.deferred.store(false, Ordering::SeqCst); // the round that waited runs now
                                                            // S3: the analysis clock of a source starts when its round starts (the wait for a job of the page does not count)
            s.life.ready_at.store(now1(), Ordering::SeqCst);
        }
        if let Some(s) = list.first() {
            s.doc.states_changed();
        }
        RoundFlag(list, retry)
    }
}

impl Drop for RoundFlag {
    fn drop(&mut self) {
        for s in &self.0 {
            s.life.in_round.store(false, Ordering::SeqCst);
            if self.1 {
                s.life.ready_at.store(0, Ordering::SeqCst); // #593: the clock of every track of a Retry round ends with the round
            }
        }
    }
}

impl SourceState {
    /// F6 (#582): the hash of the audio of this source that an archive stores: the live read first, else the
    /// hash the last archive carried (a restored source whose audio is not read yet keeps it for the next store).
    fn stored_hash(&self) -> Option<u64> {
        let live = *self.content_hash.lock().unwrap_or_else(|e| e.into_inner());
        live.or(*self.restored_hash.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// F6 (#582): is the audio read now the audio the archive stored the hits for? The hash decides when both
    /// are known. Without a stored hash (an archive of an earlier plugin) the sample count decides: the same count
    /// is taken as the same audio (the rule of the restore, R4), another count is other audio. With neither
    /// the content is not known, and hits must not be put on audio nobody has compared: `Unknown` is treated as
    /// stale by the caller. (`DS_ARA_RESTORE_FAULT=unknown-same`: Unknown counts as the same audio.)
    fn audio_verdict(&self) -> Verdict {
        let live = *self.content_hash.lock().unwrap_or_else(|e| e.into_inner());
        let stored = *self.restored_hash.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some(a), Some(b)) = (live, stored) {
            return if a == b { Verdict::Same } else { Verdict::Differs };
        }
        let (rc, now) = (self.restored_count.load(Ordering::SeqCst), self.props().sample_count);
        if rc > 0 && now > 0 {
            return if rc == now { Verdict::Same } else { Verdict::Differs };
        }
        if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("unknown-same") {
            return Verdict::Same;
        }
        Verdict::Unknown
    }

    fn props(&self) -> SourceProps {
        self.props.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// The name of the DAW track of the first region (only for the fault run `key`).
    fn fault_key_name(&self) -> Option<String> {
        let seqs = self.doc.sequences.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let regions = self.regions.lock().ok()?;
        let first = regions
            .iter()
            .min_by(|a, b| a.rec.start_play.total_cmp(&b.rec.start_play))?;
        seqs.get(&first.sequence)
            .and_then(|q| q.name.clone())
            .or_else(|| first.name.clone())
    }

    /// The snapshot the service job works on.
    fn snapshot(&self) -> service::SourceSnapshot {
        let p = self.props();
        // the mark is cleared BEFORE the name is read: a rename between the two marks the source again (at worst
        // one round too many), and is never swallowed
        self.role_touch_pending.store(false, Ordering::SeqCst);
        let label = self.label();
        // the role the name gives is what the round saw now
        *self.label_role_seen.lock().unwrap_or_else(|e| e.into_inner()) =
            label.as_deref().and_then(drumspike_app::roles::guess_role);
        // R2: the path, the ready mark and the generation of the audio are read under ONE lock;
        // the content update takes the WAV and raises the generation under the same lock, so a
        // snapshot never holds the old path with the new generation
        let (wav, ready, audio_gen) = {
            let w = self.wav.lock().unwrap_or_else(|e| e.into_inner());
            let gen = self.audio_gen.load(Ordering::SeqCst);
            (w.clone(), w.is_some(), gen)
        };
        service::SourceSnapshot {
            seq: self.seq,
            order: self.order(),
            // `DS_ARA_NAMES_FAULT=key` (the check's fault run): the track key follows the name of
            // the DAW track, which the identity of a track must never do
            name: if crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() == Ok("key") {
                self.fault_key_name().unwrap_or_else(|| p.name.clone())
            } else {
                p.name.clone()
            },
            persistent_id: p.persistent_id,
            sample_rate: p.sample_rate,
            sample_count: p.sample_count,
            // the WAV of this process; without one (a restored source) the path where the
            // reader will write it, marked not ready
            wav: wav.unwrap_or_else(|| self.doc.wav_path(self.seq, &p.name, audio_gen)),
            ready,
            wav_len: self.wav_len.load(Ordering::SeqCst),
            audio_gen,
            content: if ready {
                *self.content_hash.lock().unwrap_or_else(|e| e.into_inner())
            } else {
                None
            },
            regions: self
                .regions
                .lock()
                .map(|r| r.iter().map(|slot| slot.rec).collect())
                .unwrap_or_default(),
            label,
        }
    }

    /// M1b10: the name the DAW shows for the track of this source (the rule of `names.rs` without
    /// the numbers): the role guess reads it. `DS_ARA_NAMES_FAULT=role-source` (the check's fault
    /// run) leaves it out, so the role comes from the name of the audio source only.
    fn label(&self) -> Option<String> {
        if crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() == Ok("role-source") {
            return None;
        }
        let seqs = self.doc.sequences.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.label_in(&seqs)
    }

    /// #577: the place of the DAW track of the first region (its `orderIndex`), `i32::MAX` when the host gave none: new tracks of one round
    /// take their start values in this order.
    fn order(&self) -> i32 {
        let seqs = self.doc.sequences.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Ok(regions) = self.regions.lock() else {
            return i32::MAX;
        };
        regions
            .iter()
            .min_by(|a, b| a.rec.start_play.total_cmp(&b.rec.start_play).then(a.id.cmp(&b.id)))
            .and_then(|r| seqs.get(&r.sequence).and_then(|q| q.order))
            .unwrap_or(i32::MAX)
    }

    /// [`SourceState::label`] with the region sequences already read (one copy for many sources).
    fn label_in(&self, seqs: &HashMap<u64, SeqInfo>) -> Option<String> {
        let regions = self.regions.lock().ok()?;
        let first = regions
            .iter()
            .min_by(|a, b| a.rec.start_play.total_cmp(&b.rec.start_play).then(a.id.cmp(&b.id)))?;
        let seq_name = seqs.get(&first.sequence).and_then(|q| q.name.clone());
        // #772: a DAW track name that gives no role (LUNA: "Drums") yields to the names of the clips when they all give one role
        let mut by_pos: Vec<&RegionSlot> = regions.iter().collect();
        by_pos.sort_by(|a, b| a.rec.start_play.total_cmp(&b.rec.start_play).then(a.id.cmp(&b.id)));
        let clip_names: Vec<Option<&str>> = by_pos.iter().map(|r| r.name.as_deref()).collect();
        if seq_name.is_some() {
            if let Some(clip) = names::clip_name(seq_name.as_deref(), &clip_names, names::Fault::read()) {
                return Some(clip);
            }
        }
        names::pick_label(seq_name.as_deref(), first.name.as_deref())
    }
}

/// F6 (#582): the stale mark and the content hash an archive stores for a source. While the host's new samples wait
/// for their round (`reanalyse`), or the source is stale, the hits are those of OLD audio: the archive says so
/// (stale) and carries no hash, so a restore analyses the source again and never pairs old hits with a new hash.
fn archive_marks(src: &SourceState) -> (bool, String) {
    let stale = src.stale.load(Ordering::SeqCst) || src.reanalyse.load(Ordering::SeqCst);
    let hash = if stale {
        String::new()
    } else {
        src.stored_hash().map(|h| format!("{h:016x}")).unwrap_or_default()
    };
    (stale, hash)
}

/// F6: how the audio of a restored source compares with the audio of its stored hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Same,
    Differs,
    Unknown,
}

/// F6: what one try to repair a restored source came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repair {
    /// Nothing to do (no mark, removed, closing).
    Skip,
    /// The track is online; the mark is cleared.
    Done,
    /// Another audio (or unknown): the source is stale and a round analyses it; the round points the record.
    Stale,
    /// Not possible yet (the restore did not reach the service, the file is not there): try again.
    Wait,
    /// The service was busy with a job of the page (409): try again.
    Busy,
    /// A permanent error: one report row, no retry.
    Stop,
}

/// #586: the repair waits for the restore (no audio file, no track yet) for at most this many tries of 100 ms (10 s) ...
const REPAIR_WAIT_TRIES: u32 = 100;
/// ... and for a service that is busy for the same time, counted apart.
const REPAIR_BUSY_TRIES: u32 = 100;

/// What to do after one try of the repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepairPlan {
    /// Look again in [`DEFER_EVERY`].
    Again,
    /// The limit is reached by this try: write the one row (`wait` or `busy`).
    GiveUp(&'static str),
    /// Nothing more (done, stopped, skipped, or the one row was written before).
    Nothing,
}

/// The count of one state (wait or busy) takes the try; past the limit the count stays above it, so the row is
/// written by exactly one try. A later read of the audio makes one try and plans nothing more (the mark stays).
fn repair_plan(r: Repair, wait: &std::sync::atomic::AtomicU32, busy: &std::sync::atomic::AtomicU32) -> RepairPlan {
    let (count, limit, why) = match r {
        Repair::Wait => (wait, REPAIR_WAIT_TRIES, "wait"),
        Repair::Busy => (busy, REPAIR_BUSY_TRIES, "busy"),
        _ => return RepairPlan::Nothing,
    };
    let tries = count.load(Ordering::SeqCst);
    if tries < limit {
        count.store(tries + 1, Ordering::SeqCst);
        RepairPlan::Again
    } else if tries == limit {
        count.store(tries + 1, Ordering::SeqCst);
        RepairPlan::GiveUp(why)
    } else {
        RepairPlan::Nothing
    }
}

/// One audio modification: the creation index of its source (the ARA graph links regions
/// to sources through their modifications).
struct Modification {
    seq: usize,
    /// #872: the source it belongs to (weak: the host destroys the modifications before the source, but a late call must not keep it alive).
    src: std::sync::Weak<SourceState>,
    /// #908: the host's ref of the modification (the notice of a change names it).
    host: ARAAudioModificationHostRef,
    /// #908: the host took it into its undo history: no notice for it.
    deactivated: AtomicBool,
}

/// #908: an edit changed the hits of the source. (`DS_ARA_CONTENT_FAULT=no-edit-objects`: an edit tells the source alone.)
fn mark_hits_edited(s: &SourceState) {
    if crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() != Ok("no-edit-objects") {
        s.hits_changed.store(true, Ordering::SeqCst);
    }
}

/// #872: a modification came or went: the count of its source changes and the page gets the new state. The fault run
/// (`DS_ARA_CONTENT_FAULT=single-modification`) counts the first modification only, so a clone stays invisible.
fn count_modification(src: &std::sync::Weak<SourceState>, add: bool) {
    let Some(s) = src.upgrade() else { return };
    if add {
        if crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("single-modification")
            && s.mods.load(Ordering::SeqCst) >= 1
        {
            return;
        }
        s.mods.fetch_add(1, Ordering::SeqCst);
    } else {
        // the host's main thread makes every create, clone and destroy: no race between the test and the change
        if s.mods.load(Ordering::SeqCst) > 0 {
            s.mods.fetch_sub(1, Ordering::SeqCst);
        }
    }
    s.doc.states_changed();
    session().log(
        json!({"event": "modification_count", "seq": s.seq, "mods": s.mods.load(Ordering::SeqCst), "rows": count_rows(&s)})
            .to_string(),
    );
}

/// The report rows of the check: the rows of the state path (what the page reads) with the count of their sources.
fn count_rows(s: &SourceState) -> Vec<Value> {
    s.doc.states_value().to_json(0, "")["rows"]
        .as_array()
        .map(|r| {
            r.iter()
                .map(|x| json!({"id": x["id"], "mods": x.get("mods").and_then(Value::as_u64).unwrap_or(1)}))
                .collect()
        })
        .unwrap_or_default()
}

/// #880: the size of the largest group of clips that play the same part of the source. Two clips share when their ranges
/// `[start_mod, start_mod + dur_mod)` overlap by MORE than half of the shorter clip (the few milliseconds of a crossfade between two edited
/// clips are no sharing); a group is a set of clips connected by that pair rule. Clips that only meet at an edge (a split) do not overlap.
/// A clip with no length is no clip. `DS_ARA_CONTENT_FAULT=alias-edge` takes the ranges as closed and drops the half rule (the check's
/// fault run: the two parts of a split count as two).
fn alias_group(recs: &[service::RegionRec], closed: bool) -> usize {
    // a nanosecond is far below a sample at any rate: a float error of a split point is no overlap
    const EPS: f64 = 1e-9;
    let mut spans: Vec<(f64, f64)> = recs
        .iter()
        .filter(|r| r.dur_mod > EPS)
        .map(|r| (r.start_mod, r.start_mod + r.dur_mod))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    // union-find over the clips; each clip is compared with the clips still open (those that end after its start) only
    let mut parent: Vec<usize> = (0..spans.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut open: Vec<usize> = Vec::new();
    for (k, &(a, b)) in spans.iter().enumerate() {
        open.retain(|&o| {
            if closed {
                spans[o].1 >= a - EPS
            } else {
                spans[o].1 > a + EPS
            }
        });
        for &o in &open {
            let (oa, ob) = spans[o];
            let overlap = ob.min(b) - oa.max(a);
            let shares = if closed {
                overlap >= -EPS
            } else {
                overlap > EPS && overlap > 0.5 * (ob - oa).min(b - a)
            };
            if shares {
                let (x, y) = (root(&mut parent, o), root(&mut parent, k));
                parent[x] = y;
            }
        }
        open.push(k);
    }
    let mut size = vec![0usize; spans.len()];
    for k in 0..spans.len() {
        let r = root(&mut parent, k);
        size[r] += 1;
    }
    size.into_iter().max().unwrap_or(0)
}

/// #880: the live regions of a source came, went or changed: the group size of the overlapping clips is new, and when it differs the page
/// gets the new state (the same path as a new modification). Called with no lock of the controller held.
fn count_alias(s: &Arc<SourceState>) {
    let recs: Vec<service::RegionRec> = s
        .regions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|slot| slot.rec)
        .collect();
    let closed = crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("alias-edge");
    let n = alias_group(&recs, closed);
    if s.alias.swap(n, Ordering::SeqCst) == n {
        return;
    }
    s.doc.states_changed();
    session().log(json!({"event": "alias_count", "seq": s.seq, "alias": n, "rows": count_rows(s)}).to_string());
}

/// One playback region record of a source: its id (the handle the update and destroy
/// calls carry) and the times the service builds the segments from.
#[derive(Debug, Clone)]
struct RegionSlot {
    id: u64,
    rec: service::RegionRec,
    /// The region sequence (the DAW track) of the region, 0 when the host gave none (M1b10).
    sequence: u64,
    /// The name of the playback region, when the host gave one (M1b10).
    name: Option<String>,
}

/// The region sequences of a document by the id the plugin handed to the host (M1b10): the name
/// and nothing else. The id is the whole `ARARegionSequenceRef` (a counter, never a pointer), so a
/// ref the host keeps after the destroy reaches nothing.
static NEXT_SEQUENCE_ID: AtomicU64 = AtomicU64::new(1);

/// What the plugin keeps of a region sequence: its name (the host may give none) and its place in the
/// DAW (`orderIndex`).
#[derive(Debug, Clone, Default)]
struct SeqInfo {
    name: Option<String>,
    /// `None`: the host gave no order (a struct too short): such a track is sorted last.
    order: Option<i32>,
    /// #725: the colour of the DAW track as `#rrggbb` (None: the host gave none).
    colour: Option<String>,
}

/// The next region id (unique per process, so a destroyed region's record cannot be
/// confused with a later one).
static NEXT_REGION_ID: AtomicU64 = AtomicU64::new(1);

/// #740: the longest window of an audition (seconds): a range selection plays once, never a whole file.
const AUDITION_MAX_S: f64 = 10.0;

/// One playback region the host holds: its source's creation index and its record id.
struct PlaybackRegion {
    seq: usize,
    id: u64,
    /// #640: the source of the region (the renderer plays its audio).
    src: Option<Arc<SourceState>>,
    /// #908: the host's ref of the region (the notice of a change names it).
    host: ARAPlaybackRegionHostRef,
}

/// #666: a source audio, the rate bits it was converted to, and the converted copy.
type ConvertedSource = (Arc<render::SourceAudio>, u64, Arc<render::SourceAudio>);

/// #934: the key of a source on the audio thread: which instance holds the source of a preview.
fn preview_key(src: &Arc<SourceState>) -> u64 {
    Arc::as_ptr(src) as u64
}

/// #1018: the shared wait budget of the process. Never held while a thread sleeps.
static WAIT_BUDGET: Mutex<render::WaitBudget> = Mutex::new(render::WaitBudget::new());

/// #1018: the audio of this source is on its way: its read runs now. A read that failed, or that is only planned for
/// later (`read_retry_at`), is not waited for. Never call it with the source's audio-file lock held (#933).
fn read_pending(src: &Arc<SourceState>) -> bool {
    src.access.load(Ordering::SeqCst)
        && !src.removed.load(Ordering::SeqCst)
        && !src.failed.load(Ordering::SeqCst)
        && src.audio.lock().unwrap_or_else(|e| e.into_inner()).is_none()
        && reader_running(src)
}

/// #640: the playback renderer of one plugin instance: the clips the host added to it, and the table the audio
/// thread plays (see `render.rs`).
#[derive(Default)]
struct RenderInstance {
    /// The clips added to this renderer: the region id and its source. Held while a new table is built and swapped in.
    members: Mutex<Vec<(u64, Arc<SourceState>)>>,
    published: render::Published,
    /// #934: how long this instance has left a new preview to the instance with its source.
    preview_wait: render::ClaimWait,
    /// #666: the sources converted to the process rate, by the source audio and the rate (kept while a member uses
    /// them; built on the control thread that builds the table).
    converted: Mutex<Vec<ConvertedSource>>,
    added: AtomicUsize,
    removed: AtomicUsize,
}

impl RenderInstance {
    /// #1018: wait, bounded, until no clip's audio is still being read, so that a render which starts right after
    /// `activate` has the signal from its first block. For the host's main thread only. It holds no lock while it
    /// sleeps. `None`: there was nothing to wait for (or the fault `no-wait`); else the time waited in ms, the reads
    /// still pending and why the wait ended.
    fn wait_for_reads(&self) -> Option<(u64, usize, render::WaitEnd)> {
        if render::fault_no_wait() {
            return None;
        }
        let mut sources: Vec<Arc<SourceState>> = Vec::new();
        for (_, src) in self.members.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if !sources.iter().any(|s| Arc::ptr_eq(s, src)) {
                sources.push(src.clone());
            }
        }
        // the progress stamp of every pending read: a change means that a read moved or ended
        let look = || -> Vec<u64> {
            sources
                .iter()
                .filter(|s| read_pending(s))
                .map(|s| s.life.read_progress.load(Ordering::SeqCst))
                .collect()
        };
        let mut last = look();
        if last.is_empty() {
            return None;
        }
        let started = std::time::Instant::now();
        let allowance = WAIT_BUDGET.lock().unwrap_or_else(|e| e.into_inner()).allowance(started);
        let mut moved = started;
        let end = loop {
            if let Some(end) = render::wait_end(last.len(), started.elapsed(), moved.elapsed(), allowance) {
                break end;
            }
            std::thread::sleep(render::WAIT_POLL);
            let now = look();
            if now != last {
                moved = std::time::Instant::now();
                last = now;
            }
        };
        // no budget left: nothing was waited
        let waited = if allowance.is_zero() {
            std::time::Duration::ZERO
        } else {
            started.elapsed()
        };
        WAIT_BUDGET
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .charge(waited, std::time::Instant::now());
        Some((waited.as_millis() as u64, last.len(), end))
    }

    /// Build the table from the members and swap it in. Runs on the host's main thread, the reader thread or the
    /// worker, never on the audio thread. A clip whose audio is not read yet is left out until it is.
    fn rebuild(&self) {
        let members = self.members.lock().unwrap_or_else(|e| e.into_inner());
        let mut clips = Vec::with_capacity(members.len());
        // #666: the rate of the session (the process rate; 0 until the host activates the plugin)
        let rate = f64::from_bits(PROCESS_RATE_BITS.load(Ordering::Relaxed));
        let convert = rate.is_finite() && rate > 0.0 && !render::fault_nearest();
        let mut cache = self.converted.lock().unwrap_or_else(|e| e.into_inner());
        let mut used: Vec<ConvertedSource> = Vec::new();
        for (id, src) in members.iter() {
            let Some(audio) = src.audio.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
                continue;
            };
            let rec = src
                .regions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .find(|slot| slot.id == *id)
                .map(|slot| slot.rec);
            let Some(rec) = rec else { continue };
            let audio = if convert && (audio.rate - rate).abs() >= 1e-9 {
                let key = rate.to_bits();
                let hit = cache
                    .iter()
                    .chain(used.iter())
                    .find(|(o, k, _)| Arc::ptr_eq(o, &audio) && *k == key)
                    .map(|(_, _, c)| c.clone());
                let conv = hit.unwrap_or_else(|| render::at_rate(&audio, rate));
                if !used.iter().any(|(o, k, _)| Arc::ptr_eq(o, &audio) && *k == key) {
                    used.push((audio.clone(), key, conv.clone()));
                }
                conv
            } else {
                audio
            };
            let dur_play = src
                .doc
                .play_len
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(id)
                .copied()
                .unwrap_or(rec.dur_mod);
            clips.push(render::Clip {
                start_play: rec.start_play,
                start_mod: rec.start_mod,
                dur_mod: rec.dur_mod,
                dur_play,
                audio,
            });
        }
        *cache = used; // a source no member holds any more is freed with the old table
        drop(cache);
        let sources = members.iter().map(|(_, src)| preview_key(src)).collect();
        self.published.publish(render::Table { clips, sources });
    }
}

/// One content reader handed to the host.
struct Reader {
    notes: Vec<ARAContentNote>,
    /// #854: the tempo entries (content type tempo entries) and the bar signatures (bar signatures); each reader holds
    /// one kind, the others stay empty.
    tempi: Vec<ARAContentTempoEntry>,
    bars: Vec<ARAContentBarSignature>,
    /// The content type of the reader.
    kind: ARAContentType,
}

impl Reader {
    fn of_notes(notes: Vec<ARAContentNote>) -> Reader {
        Reader {
            notes,
            tempi: Vec::new(),
            bars: Vec::new(),
            kind: kARAContentTypeNotes as ARAContentType,
        }
    }

    /// An empty reader of any other type (a type the plugin does not give: no events).
    fn empty() -> Reader {
        Reader::of_notes(Vec::new())
    }

    /// #854: the reader of a content type of the tempo; `None` for another type.
    fn of_tempo(
        kind: ARAContentType,
        tempo: Option<(Vec<ARAContentTempoEntry>, Vec<ARAContentBarSignature>)>,
    ) -> Reader {
        let mut r = Reader::empty();
        r.kind = kind;
        if let Some((tempi, bars)) = tempo {
            if kind == kARAContentTypeTempoEntries as ARAContentType {
                r.tempi = tempi;
            } else if kind == kARAContentTypeBarSignatures as ARAContentType {
                r.bars = bars;
            }
        }
        r
    }

    fn len(&self) -> usize {
        if self.kind == kARAContentTypeTempoEntries as ARAContentType {
            self.tempi.len()
        } else if self.kind == kARAContentTypeBarSignatures as ARAContentType {
            self.bars.len()
        } else {
            self.notes.len()
        }
    }
}

/// Everything the plugin keeps for one document controller: the service and the project
/// (in `svc`, held by the worker while it works), the document id, the events of the last
/// round (the archive stores them) and the source numbering. Made with the controller,
/// dropped with it.
struct DocShared {
    /// The cache folder (the same for every document; the document's own folder is below).
    cache: PathBuf,
    /// The document id (the name of the folder; a restore replaces it by the stored one).
    id: Mutex<String>,
    /// The Drum Spike service and the project of the document.
    svc: Mutex<service::DocService>,
    /// Cancels the running job of the project from another thread.
    canceller: service::Canceller,
    /// The events of every track as of the last round. A restore sets them on the calling
    /// thread (the worker may be busy for minutes with another document), so an archive
    /// stored right after a restore carries them.
    events: Mutex<serde_json::Map<String, Value>>,
    /// The next source creation index (per document; a destroyed source's index is not reused).
    next_seq: AtomicUsize,
    /// The analysis rounds run for the document.
    rounds: AtomicUsize,
    /// The controller is being destroyed: no new job starts.
    closing: AtomicBool,
    /// The sources of the document (the worker maps the events of a round back to them).
    members: Mutex<Vec<std::sync::Weak<SourceState>>>,
    /// Sources whose notes changed in a later round: the host is told in `notifyModelUpdates`.
    pending: Mutex<Vec<Arc<SourceState>>>,
    /// #693: the document data of the archive changed (an edit of the page, or the data a restore took): `notifyModelUpdates`
    /// tells the host with `notifyDocumentDataChanged`.
    data_notice: AtomicBool,
    /// #805: the row `notify_model_updates` was written (once per document).
    notify_logged: AtomicBool,
    /// #697: the page changed document data (export settings, markers, row heights, tempo map) in this document after its
    /// creation or after the last restore that took the document data. A restore with live tracks leaves such data alone;
    /// without the flag the data are the archive's (a session load calls restore per source first, then once for the data).
    data_edited: AtomicBool,
    /// M1d3 (#577): the export settings of the document as the archive keeps them (`formats`, `midi_mode`, `compensate`); empty until the
    /// page sets them or a restore brings them. Lock order: events, settings, export.
    export: Mutex<serde_json::Map<String, Value>>,
    /// #568: the review markers of the document as the archive keeps them; empty until the page sets
    /// them or a restore brings them. Lock order: events, settings, export, markers, row_heights,
    /// tempo_map (the document data are leaf locks of the same store).
    markers: Mutex<Vec<Value>>,
    /// #568: the row heights of the document as the archive keeps them (a track name to a positive
    /// factor); empty until the page sets them or a restore brings them.
    row_heights: Mutex<serde_json::Map<String, Value>>,
    /// #568: the tempo map of the document as the archive keeps it, UNTIL the tempo of the host
    /// replaces it (#560); `None` until the page sets a non-default map or a restore brings one.
    tempo_map: Mutex<Option<Value>>,
    /// #568 B1: a restore set the copies of the document data and the worker has not applied
    /// them to the service yet (`restore_document_data` in `restore_project`). While it is
    /// set, the record and the round publication merge none of the three fields: the service
    /// still holds the values of before (for a fresh document, none), and a read of them would
    /// overwrite the copies with those — the markers of the archive would be gone at the next
    /// store. P1: a COUNT of the restores whose copies are set, raised BEFORE the first copy
    /// is written (a record that runs between the copies sees it and reads nothing) and
    /// lowered when the restore set no copy and after the apply of the worker, also on a
    /// refusal and when the project failed to open (P2). Two restores that overlap count
    /// twice, so the apply of the first one does not release the window of the second.
    restore_pending: AtomicUsize,
    /// #805: the temporary document id whose folder still waits for a read that was running when the restore took the stored id
    /// (`drop_temp_folder` leaves the folder; the read moves its file to the new folder at its end and takes the folder away).
    temp_pending: Mutex<Option<String>>,
    /// #935: the folder locks of this document, and whether another process holds the ID its archive names.
    folder_locks: Mutex<Vec<Arc<ProjectLock>>>,
    separate_copy: AtomicBool,
    /// #797: a restored track took the role of its label and its hits are not found again yet: the next round with its audio does it (a
    /// source whose audio is read later asks for that round when its repair ends).
    role_owed: AtomicBool,
    /// #568 B1: what the service held when a field of the restore was refused, in the shape of
    /// a read. The record and the round keep the copy of such a field while a read still
    /// answers the value of the refusal — no change of the user, the refusal left the service
    /// without the field — and apply a read that answers something else (the user changed the
    /// field), which clears the entry. Lock order: taken BEFORE the document data locks (the
    /// record and the round hold it across them); the worker writes it alone; nobody takes a
    /// document data lock and then this one.
    doc_refused: Mutex<DocRefused>,
    /// #577 (Q4): the settings of the sources that the archive holds with no result, by source creation index; they wait for the first round of
    /// the source. The whole map is replaced by each restore, and `run_job` hands the entries of live sources to the service.
    kept_seq: Mutex<HashMap<usize, serde_json::Map<String, Value>>>,
    /// #927: what the restore calls of this document leave for later calls (not in the archive).
    restore_memory: Mutex<RestoreMemory>,
    /// The editor's way to the service (it never takes the `svc` lock the worker holds).
    page: Arc<service::PageHandle>,
    /// The ARA playback controller of the host (M1b7), when the host gives one. Set in
    /// `createDocumentController`, taken away in `destroyDocumentController`, and used only on the
    /// host's main thread (the thread of the document controller): the lock makes the destroy and a
    /// call of the editor meet one after the other.
    playback: Mutex<Option<playback::Host>>,
    /// What `probe` found at the creation: the row of the report, and the offer for the page.
    playback_offer: Mutex<playback::Offer>,
    /// S5: the regions and the rate each source had in the last round (or restore). The notes of
    /// the sources are mapped with THESE, by the worker (`notes_of`) and by the request thread
    /// (`record_page_edit`) alike: the events belong to that round, not to a region change of
    /// the host that its next round has not seen yet.
    round_regions: Mutex<HashMap<usize, (Vec<service::RegionRec>, f64)>>,
    /// The sample count of the snapshot of the last round, by source (the notes are made with it, T5).
    round_samples: Mutex<HashMap<usize, i64>>,
    /// A cheap change counter of the regions the page maps the host position with (M1b5): it grows
    /// when a region of a source changes, a round stores new regions, or a source leaves.
    region_gen: AtomicU64,
    /// M1b10: the region sequences of the host by id, with their names.
    sequences: Mutex<HashMap<u64, SeqInfo>>,
    /// M1b10 (N10): the settings of every track (role, note, colour, parameters ...) as of the last round or
    /// page edit, by track name. The archive stores them; a restore sets them on the calling thread.
    settings: Mutex<serde_json::Map<String, Value>>,
    /// M1b10: the depth of the edit cycle of the host (`beginEditing` / `endEditing`) and whether a name or
    /// a region changed inside it: the names are computed once, when the cycle ends.
    edit_depth: AtomicUsize,
    names_dirty: AtomicBool,
    /// How often the display names were computed, and how often a source was marked for a new role (the
    /// unit tests count them).
    name_computes: AtomicUsize,
    role_touches: AtomicUsize,
    /// M1b10: the display names that the page was last told (track name to display name).
    shown_names: Mutex<HashMap<String, String>>,
    /// #795: the tracks that have a DAW track order, in that order, as the page was last told (a move of a DAW track tells the page again).
    shown_order: Mutex<Vec<String>>,
    /// M1c1: the host refs of the musical contexts in the order the host made them, and what the plugin read of the
    /// timeline of the first one (the tempo map for the export).
    contexts: Mutex<Vec<(usize, i32)>>,
    /// M1c1: the ids of the playback regions that the host stretches in time (the export does not follow a stretch).
    stretched: Mutex<std::collections::HashSet<u64>>,
    /// M1c1: the length in the song of each playback region by id (the song-time export maps a stretched region).
    play_len: Mutex<HashMap<u64, f64>>,
    /// #640 part 3: the ids of the playback regions with the timestretch flag. Only these keep the linear mapping of
    /// the song time; every other clip is 1:1 (`deliver::clip_lengths`).
    timestretch: Mutex<std::collections::HashSet<u64>>,
    /// #843: the clips that the host scales with a tempo change and plays stretched without the timestretch flag (LUNA
    /// with Warp on), by id: the product of the tempo ratios (old BPM / new BPM). The plugin plays and places them 1:1, so
    /// they count as `stretched` (the export dialog says so).
    host_stretch: Mutex<HashMap<u64, f64>>,
    /// #843: old BPM / new BPM of the last tempo change of the host (None: no change seen yet).
    tempo_ratio: Mutex<Option<f64>>,
    /// #640: the instances of this document that hold the playback renderer role.
    renderers: Mutex<Vec<Arc<RenderInstance>>>,
    musical: Mutex<musical::Snapshot>,
    /// #1012: the tempo map of the host as the page was told last (`None`: no map).
    tempo_pushed: Mutex<Option<drumspike_core::tempo::TempoMap>>,
    /// M1b13: the refs of the live playback regions (the address of each `PlaybackRegion` the host holds). A selection of the host
    /// names regions by ref; a ref is read only when it is in this set, so a ref of a destroyed region is never read.
    live_regions: Mutex<std::collections::HashSet<usize>>,
    /// #908: the refs of the live audio modifications (the address of each `Modification` the host holds), in creation order.
    live_modifications: Mutex<Vec<usize>>,
    /// M1b13: what the host selected and hides, and the payload the page was told last.
    view: Mutex<selection::ViewState>,
    view_pushed: Mutex<Option<Value>>,
    /// The gate of the page messages of the selection (at most one in 50 ms, the newest state always arrives).
    view_gate: Arc<Mutex<selection::PushGate>>,
    /// How often the selection payload was computed (the unit tests count it).
    selection_computes: AtomicUsize,
    /// How many selection events the page was sent (the report and the unit tests count them).
    view_events: AtomicU64,
    /// M1b8: the rows of the page in song time as the page was told last (the text), and how often they changed.
    rows_pushed: Mutex<Option<String>>,
    rows_gen: AtomicU64,
    /// M1b8: the gate of the `plugin-regions` messages (at most one in 50 ms, the newest always arrives) and how many changes it was offered (the unit test counts).
    rows_gate: Arc<Mutex<selection::PushGate>>,
    rows_pushes: AtomicUsize,
    /// M1d4 (#578): the states of the first open as the page was told last (the text), their number, the gate of the
    /// `plugin-states` messages, the last good answer (a panic in the state path answers with it) and until when the
    /// worker tries a failed round again by itself (`mono_ms() + 1`; 0: it does not). The page asks the plugin that
    /// the worker's retry entries are cleared by any change of the document, so this time ends by itself.
    states_pushed: Mutex<Option<String>>,
    states_gen: AtomicU64,
    states_gate: Arc<Mutex<selection::PushGate>>,
    states_last: Mutex<Option<Value>>,
    auto_retry: AtomicU64,
    /// M1c3 (#576): the preparation of the files that leave the plugin (made on first use, by `prep()`).
    prep: std::sync::OnceLock<Arc<prepare::Prep>>,
    /// #568: the late-sync watcher of this document runs (one watcher per document: a close
    /// while one runs starts no second one, the running watcher covers the later close).
    late_watcher: std::sync::atomic::AtomicBool,
}

/// The regions and the rate to map the notes of a source with: those of the last round when
/// there is one, else the live ones.
fn regions_for_notes(
    round: Option<&(Vec<service::RegionRec>, f64)>,
    live: (Vec<service::RegionRec>, f64),
) -> (Vec<service::RegionRec>, f64) {
    round.cloned().unwrap_or(live)
}

/// The document ids in use in this process. Two live documents never share an id, so never
/// a folder: a session file that was copied, or opened twice, restores the same id.
static IDS_IN_USE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The live documents of this process (the unload of the library cancels their rounds).
static LIVE_DOCS: Mutex<Vec<std::sync::Weak<DocShared>>> = Mutex::new(Vec::new());

/// #568 B1: set by every record while the scenario `apply-after-record` runs. The apply of the
/// document data waits for it, so the record of the stage `doc-archive-document-pending`
/// happens in the window of the restore (the copies are set, the service is not applied yet)
/// and not after the apply.
static DOC_RECORD_SEEN: AtomicBool = AtomicBool::new(false);

/// The worker thread runs (it ends on `Msg::Quit`, at the unload of the library).
static WORKER_RUNNING: AtomicBool = AtomicBool::new(false);

/// The number of the newest worker thread. A worker that is left behind at an unload (it was
/// inside a long track) must not clear [`WORKER_RUNNING`] of the worker a later init made.
static WORKER_GEN: AtomicUsize = AtomicUsize::new(0);

/// Make an id that no live document of this process has, and take it.
fn fresh_id() -> String {
    loop {
        let id = service::new_doc_id();
        let mut used = IDS_IN_USE.lock().unwrap_or_else(|e| e.into_inner());
        if !used.contains(&id) {
            used.push(id.clone());
            return id;
        }
    }
}

/// Take the id `want` (a stored id) for a document that has `old`: true when nobody else
/// has it. `DS_ARA_REGISTRY_FAULT=off` (the check's fault run) takes it without looking.
fn claim_id(old: &str, want: &str) -> bool {
    let mut used = IDS_IN_USE.lock().unwrap_or_else(|e| e.into_inner());
    let off = crate::test_switch("DS_ARA_REGISTRY_FAULT").as_deref() == Ok("off");
    if !off && used.iter().any(|u| u == want) && old != want {
        return false;
    }
    used.retain(|u| u != old);
    if !used.iter().any(|u| u == want) {
        used.push(want.to_string());
    }
    true
}

fn release_id(id: &str) {
    IDS_IN_USE.lock().unwrap_or_else(|e| e.into_inner()).retain(|u| u != id);
}

/// #935: the OS locks (`flock`) on the document folders that this process holds. A second DAW process that restores the
/// same document ID (the same session, or a copy of it) finds the lock and keeps its fresh ID. The documents of one
/// process share a lock (the ids in use keep them apart). The kernel releases a lock when the process ends.
static FOLDER_LOCKS: Mutex<Vec<std::sync::Weak<ProjectLock>>> = Mutex::new(Vec::new());

impl DocShared {
    /// Hold the lock of the folder of `id` until the document closes; false when another process holds it. A cache
    /// that cannot hold a lock refuses nothing. (`DS_ARA_LOCK_FAULT=off`, the fault run: no lock.)
    fn hold_folder(&self, id: &str) -> bool {
        if crate::test_switch("DS_ARA_LOCK_FAULT").as_deref() == Ok("off") {
            return true;
        }
        let dir = service::folder_of(&self.cache, id);
        let mut all = FOLDER_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|w| w.strong_count() > 0);
        let shared = all
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .find(|l| l.path().parent() == Some(dir.as_path()));
        let lock = match shared {
            Some(l) => l,
            None => {
                let _ = std::fs::create_dir_all(&dir);
                match ProjectLock::acquire(&dir, "ara").map(drumspike_app::lock::Lock::into_held) {
                    Err(_) => return false,
                    Ok(None) => return true,
                    Ok(Some(l)) => {
                        let l = Arc::new(l);
                        all.push(Arc::downgrade(&l));
                        l
                    }
                }
            }
        };
        let mut mine = self.folder_locks.lock().unwrap_or_else(|e| e.into_inner());
        if !mine.iter().any(|m| Arc::ptr_eq(m, &lock)) {
            mine.push(lock);
        }
        true
    }

    /// The document closed, or its folder of `id` went (`None`: every folder): the locks end.
    fn release_folders(&self, id: Option<&str>) {
        let dir = id.map(|id| service::folder_of(&self.cache, id));
        // under the lock of the list: no other document finds a lock that is half released
        let mut all = FOLDER_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        self.folder_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|l| dir.as_deref().is_some_and(|d| l.path().parent() != Some(d)));
        all.retain(|w| w.strong_count() > 0);
    }
}

/// The unix time in nanoseconds (report rows that the check orders against the host's clock).
fn now_ns() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// `DS_ARA_PANIC_TEST` (the check's scenario switch): `reader` or `worker`.
fn panic_test() -> Option<String> {
    crate::test_switch("DS_ARA_PANIC_TEST").ok().filter(|v| !v.is_empty())
}

static PANIC_READER_DONE: AtomicBool = AtomicBool::new(false);
static PANIC_WORKER_DONE: AtomicBool = AtomicBool::new(false);

/// The scenario of the check: panic once in the thread `kind` (`reader` or `worker`).
fn test_panic(kind: &str) {
    if panic_test().as_deref() != Some(kind) {
        return;
    }
    let done = if kind == "reader" {
        &PANIC_READER_DONE
    } else {
        &PANIC_WORKER_DONE
    };
    if !done.swap(true, Ordering::SeqCst) {
        panic!("test panic in the {kind} thread");
    }
}

impl DocShared {
    /// #640: every renderer of the document builds its table again (a region or its audio changed).
    fn rebuild_renderers(&self) {
        let all: Vec<Arc<RenderInstance>> = self.renderers.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for r in all {
            r.rebuild();
        }
    }

    /// #709: a mark that changes no note (a review confirmation) changes what the archive holds all the same. The host stores
    /// the archive of an audio file only when told, so a source whose hit list changed is told like one whose notes changed.
    /// Called before the new lists become the document's, on both paths of a page edit (the record and the sync).
    fn tell_changed_hit_lists(
        &self,
        members: &[Arc<SourceState>],
        old: &serde_json::Map<String, Value>,
        new: &serde_json::Map<String, Value>,
    ) {
        for s in members {
            if !s.has_events.load(Ordering::SeqCst) || s.removed.load(Ordering::SeqCst) {
                continue;
            }
            let Some(track) = s.track.lock().ok().and_then(|t| t.clone()) else {
                continue;
            };
            if old.get(&track) == new.get(&track) {
                continue;
            }
            // (`DS_ARA_EDITOR_FAULT=no-mark-notice`: the way before #709, a mark that changes no note tells nobody.)
            if crate::test_switch("DS_ARA_EDITOR_FAULT").as_deref() == Ok("no-mark-notice") {
                continue;
            }
            mark_hits_edited(s);
            if let Ok(mut p) = self.pending.lock() {
                if !p.iter().any(|x| Arc::ptr_eq(x, s)) {
                    p.push(s.clone());
                }
            }
        }
    }

    /// #1031: a job of the page ended: the detected lists of the sources follow it, as those of the service did (#692).
    /// A source whose notes get another grade by that is told to the host: the record of the job's events may have told
    /// it while the old list still stood.
    fn follow_detected(&self, lists: Vec<(usize, Vec<f64>)>) {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        for (seq, list) in lists {
            let Some(s) = members.iter().find(|s| s.seq == seq) else {
                continue;
            };
            let before = user_edit_in_force(s);
            *s.detected.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
            if user_edit_in_force(s) == before
                || !s.has_events.load(Ordering::SeqCst)
                || s.removed.load(Ordering::SeqCst)
            {
                continue;
            }
            mark_hits_edited(s);
            if let Ok(mut p) = self.pending.lock() {
                if !p.iter().any(|x| Arc::ptr_eq(x, s)) {
                    p.push(s.clone());
                }
            }
        }
    }

    /// A sync of the page's edits found new events and notes: they become the document's (F5 #572: under the locks of a store, events
    /// then settings). Returns the names of the sources whose notes changed and the events as a line.
    fn apply_synced(
        &self,
        events: serde_json::Map<String, Value>,
        notes: HashMap<usize, Vec<[f64; 2]>>,
    ) -> (Vec<String>, String) {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut changed: Vec<String> = Vec::new();
        let notes = if crate::test_switch("DS_ARA_EDITOR_FAULT").as_deref() == Ok("no-notes") {
            HashMap::new() // the fault run: the notes do not follow
        } else {
            notes
        };
        // F5 (#572): the notes and the events change under the locks of a store (events, then settings,
        // the order of a round); nothing in this section waits for anything else
        let mut ev_guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
        let st_guard = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        for (seq, n) in notes {
            let Some(s) = members.iter().find(|s| s.seq == seq) else {
                continue;
            };
            let differs = s.notes.lock().map(|old| *old != n).unwrap_or(false);
            if !differs {
                continue;
            }
            if let Ok(mut old) = s.notes.lock() {
                *old = n;
            }
            if s.has_events.load(Ordering::SeqCst) && !s.removed.load(Ordering::SeqCst) {
                changed.push(s.props().name);
                mark_hits_edited(s);
                if let Ok(mut p) = self.pending.lock() {
                    if !p.iter().any(|x| Arc::ptr_eq(x, s)) {
                        p.push(s.clone());
                    }
                }
            }
        }
        self.tell_changed_hit_lists(&members, &ev_guard, &events);
        let line = service::events_line(&events);
        *ev_guard = events;
        drop(st_guard);
        drop(ev_guard);
        // #629: the hit count of a row follows the notes; a delete or a sensitivity change left the line "The track is ready: N hits" stale
        self.states_changed();
        (changed, line)
    }

    fn new() -> Arc<DocShared> {
        DocShared::new_in(session().cache.clone())
    }

    /// A new document with its folders under `cache` (a test gives its own).
    fn new_in(cache: PathBuf) -> Arc<DocShared> {
        transport::reset_tempo(); // M1c1: a new document does not take the tempo of an earlier one
        let id = fresh_id();
        let svc = service::DocService::new(cache.clone(), id.clone());
        let doc = Arc::new(DocShared {
            cache,
            page: svc.page_handle(),
            export: Mutex::new(serde_json::Map::new()),
            markers: Mutex::new(Vec::new()),
            row_heights: Mutex::new(serde_json::Map::new()),
            tempo_map: Mutex::new(None),
            restore_pending: AtomicUsize::new(0),
            temp_pending: Mutex::new(None),
            folder_locks: Mutex::new(Vec::new()),
            separate_copy: AtomicBool::new(false),
            role_owed: AtomicBool::new(false),
            doc_refused: Mutex::new(DocRefused::default()),
            kept_seq: Mutex::new(HashMap::new()),
            restore_memory: Mutex::new(RestoreMemory::default()),
            round_regions: Mutex::new(HashMap::new()),
            round_samples: Mutex::new(HashMap::new()),
            region_gen: AtomicU64::new(0),
            sequences: Mutex::new(HashMap::new()),
            settings: Mutex::new(serde_json::Map::new()),
            edit_depth: AtomicUsize::new(0),
            names_dirty: AtomicBool::new(false),
            name_computes: AtomicUsize::new(0),
            role_touches: AtomicUsize::new(0),
            shown_names: Mutex::new(HashMap::new()),
            shown_order: Mutex::new(Vec::new()),
            contexts: Mutex::new(Vec::new()),
            stretched: Mutex::new(std::collections::HashSet::new()),
            play_len: Mutex::new(HashMap::new()),
            timestretch: Mutex::new(std::collections::HashSet::new()),
            host_stretch: Mutex::new(HashMap::new()),
            tempo_ratio: Mutex::new(None),
            tempo_pushed: Mutex::new(None),
            renderers: Mutex::new(Vec::new()),
            musical: Mutex::new(musical::Snapshot::default()),
            live_regions: Mutex::new(std::collections::HashSet::new()),
            live_modifications: Mutex::new(Vec::new()),
            view: Mutex::new(selection::ViewState::default()),
            view_pushed: Mutex::new(None),
            view_gate: Arc::new(Mutex::new(selection::PushGate::default())),
            selection_computes: AtomicUsize::new(0),
            view_events: AtomicU64::new(0),
            rows_pushed: Mutex::new(None),
            rows_gen: AtomicU64::new(0),
            rows_gate: Arc::new(Mutex::new(selection::PushGate::default())),
            rows_pushes: AtomicUsize::new(0),
            states_pushed: Mutex::new(None),
            states_gen: AtomicU64::new(0),
            states_gate: Arc::new(Mutex::new(selection::PushGate::default())),
            states_last: Mutex::new(None),
            auto_retry: AtomicU64::new(0),
            late_watcher: std::sync::atomic::AtomicBool::new(false),
            prep: std::sync::OnceLock::new(),
            canceller: svc.canceller(),
            id: Mutex::new(id),
            svc: Mutex::new(svc),
            events: Mutex::new(serde_json::Map::new()),
            next_seq: AtomicUsize::new(0),
            rounds: AtomicUsize::new(0),
            closing: AtomicBool::new(false),
            members: Mutex::new(Vec::new()),
            pending: Mutex::new(Vec::new()),
            data_notice: AtomicBool::new(false),
            notify_logged: AtomicBool::new(false),
            data_edited: AtomicBool::new(false),
            playback: Mutex::new(None),
            playback_offer: Mutex::new(playback::Offer::default()),
        });
        LIVE_DOCS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::downgrade(&doc));
        doc
    }

    fn id(&self) -> String {
        self.id.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The sources of a track (empty name: every source) and the longest of their lengths in
    /// seconds: the page's locate uses the regions of the selected track and stays inside the source.
    fn track_info(&self, name: &str) -> (Vec<usize>, f64) {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut seqs = Vec::new();
        let mut longest = 0.0f64;
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let mine = name.is_empty() || s.track.lock().map(|t| t.as_deref() == Some(name)).unwrap_or(false);
            if mine {
                let p = s.props();
                if p.sample_rate > 0.0 {
                    longest = longest.max(p.sample_count as f64 / p.sample_rate);
                }
                seqs.push(s.seq);
            }
        }
        (seqs, longest)
    }

    /// #740: the audition of a hit window of a track, once through the output while the host does not play. The window is in
    /// source seconds (the page's time of a hit). Answers the length of the preview in seconds, or why there is none:
    /// `daw-playing` (the DAW plays the audio), `bad-window`, `no-source` (no source with that track name), `no-audio` (the
    /// audio of the source is not read yet or the window holds no sample).
    fn start_audition(&self, track: &str, start: f64, end: f64, gain: f32) -> Result<f64, &'static str> {
        render::read_audition_switch();
        if !(start.is_finite() && end.is_finite() && end > start && end - start <= AUDITION_MAX_S) {
            return Err("bad-window");
        }
        if transport::daw_plays() && !render::audition_fault_mixes() {
            return Err("daw-playing");
        }
        let (audio, key) = self.audition_source(track)?;
        let rate = f64::from_bits(PROCESS_RATE_BITS.load(Ordering::Relaxed));
        let cut = render::preview_audio(&audio, start, end, rate).ok_or("no-audio")?;
        let secs = cut.frames() as f64 / cut.rate;
        if crate::test_switch("DS_ARA_AUDITION_FAULT").as_deref() != Ok("no-voice") {
            render::preview().start(cut, gain, transport::now_us(), key);
        }
        Ok(secs)
    }

    /// The source an audition of `track` reads: its audio and its key (#934), or why there is none.
    fn audition_source(&self, track: &str) -> Result<(Arc<render::SourceAudio>, u64), &'static str> {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut found = false;
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            if s.track.lock().map(|t| t.as_deref() == Some(track)).unwrap_or(false) {
                found = true;
                if let Some(a) = s.audio.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                    return Ok((a, preview_key(s)));
                }
            }
        }
        Err(if found { "no-audio" } else { "no-source" })
    }

    /// The calls of the page to the host's playback controller (M1b7). The caller is on the host's
    /// main thread: the ARA calls of the plugin to the host go there. Answers the number of calls
    /// made (0 when the host took its controller away, or gives none).
    fn run_playback(&self, calls: &[playback::Call]) -> usize {
        guard("playback request", 0, || {
            let held = self.playback.lock().unwrap_or_else(|e| e.into_inner());
            match held.as_ref() {
                Some(h) => unsafe { h.run(calls) },
                None => 0,
            }
        })
    }

    /// Where the reader writes the WAV of a source of this document.
    fn wav_path(&self, seq: usize, name: &str, gen: u64) -> PathBuf {
        service::wav_of_gen(&self.cache, &self.id(), seq, name, gen)
    }

    /// The names of the tracks of the live sources (the settings are kept for these).
    fn live_track_names(&self) -> Vec<String> {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        members
            .iter()
            .filter(|s| !s.removed.load(Ordering::SeqCst))
            .filter_map(|s| s.track.lock().ok().and_then(|t| t.clone()))
            .collect()
    }

    /// M1b10 (R1): the settings of the tracks as the service holds them now, or `None` when it cannot answer
    /// (the report gets one row and the caller keeps the map it had). Takes no lock of the document.
    fn read_settings(&self, svc: &drumspike_app::Service, sid: &str) -> Option<serde_json::Map<String, Value>> {
        self.read_settings_for(svc, sid, &self.live_track_names())
    }

    /// [`Self::read_settings`] for the named tracks (a round reads the settings of its new tracks before it
    /// publishes their names).
    fn read_settings_for(
        &self,
        svc: &drumspike_app::Service,
        sid: &str,
        names: &[String],
    ) -> Option<serde_json::Map<String, Value>> {
        let fresh = service::settings_of(svc, sid, names);
        if fresh.is_none() {
            session().log_deferred(json!({"event": "settings_read_failed", "doc": self.id()}).to_string());
        }
        fresh
    }

    /// Keep `fresh` (R1): an old entry stays when the read failed or the track is not in the answer, and
    /// leaves with its track. Called with the lock of `settings` held.
    fn merge_settings_in(
        &self,
        cur: &mut serde_json::Map<String, Value>,
        fresh: Option<serde_json::Map<String, Value>>,
    ) {
        *cur = service::merge_settings(cur, fresh, &self.live_track_names());
    }

    /// Read the settings again from the service (the worker, after a page change: R3a/b).
    fn refresh_settings(&self) {
        let (Some(svc), Some(sid)) = (self.page.service(), self.page.sid()) else {
            return;
        };
        let fresh = self.read_settings(&svc, &sid);
        let mut cur = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        self.merge_settings_in(&mut cur, fresh);
    }

    /// The page changed the project (F2): before the request thread answers, the events of every
    /// track and the notes of the sources are in the document, so a host store that comes at once
    /// writes them. Runs on the request thread: it takes no `DocService` lock (the worker may hold
    /// it for a whole round), only the locks of the document's own state. The project is saved
    /// later by the worker. `DS_ARA_EDITOR_FAULT=no-record` takes this away (the old way: only
    /// the worker syncs, behind its current work).
    fn record_page_edit(&self, svc: &drumspike_app::Service, sid: &str) -> Result<bool, String> {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        // the settings of the tracks (a role or a note set in the page changes no event, so the archive
        // would miss it): read at every edit, and set together with the events (below), so a store never sees a
        // new role with old hits
        let fresh_settings = self.read_settings(svc, sid);
        let export_before = self.export.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let fresh_export = read_export(svc, sid);
        // #568: the document data of the archive follow the service at each edit too, read before
        // the locks (the service calls take no lock of the document). What the document held when
        // the service was read is kept, so the apply below overwrites only a copy that is still
        // the one the read saw.
        let markers_before = self.markers.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let rows_before = self.row_heights.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let tempo_before = self.tempo_map.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // #568 B1: while a restore is pending (the copies are set, the apply of the worker is
        // not done), the read is skipped: the service still holds the values of before, and the
        // merge would overwrite the copies with them. The check is made before the read — a
        // read that happens after the worker lowered the count saw the applied values. The
        // count is raised before the first copy of the restore is written (P1). (Fault
        // `pending-off`: the old way — the record merges while the apply is pending.)
        let pending = crate::test_switch("DS_ARA_DOC_FAULT").as_deref() != Ok("pending-off")
            && doc_pending_is(&self.restore_pending);
        if pending {
            session().log(
                json!({"event": "doc_record_pending",
                    "why": "a restore set the copies of the document data and the apply of the worker is not done"})
                .to_string(),
            );
        }
        // the scenario `apply-after-record` marks that a record ran (the apply of the stage
        // `doc-archive-document-pending` waits for it, so the record happens in the window)
        // (#568 R1: only the record that follows the page's own write of the stage counts, not any earlier record, for example
        // the one at the boot of the page: the service then holds the row heights that this write set)
        if crate::test_switch("DS_ARA_SCENARIO").as_deref() == Ok("apply-after-record")
            && svc
                .row_heights_get(sid)
                .is_ok_and(|r| r["heights"] == json!({"Snare Top": 3}))
        {
            DOC_RECORD_SEEN.store(true, Ordering::SeqCst);
        }
        let (fresh_markers, fresh_rows, fresh_tempo) = if pending {
            (None, None, None)
        } else {
            read_doc_data(svc, sid)
        };
        let mut all = serde_json::Map::new();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let Some(track) = s.track.lock().ok().and_then(|t| t.clone()) else {
                continue;
            };
            let ev = svc
                .events_get(sid, &track)
                .map_err(|e| format!("events_get {track}: {e}"))?;
            // #745: while Compare shows the detected hits, the archive and the notes keep the hits of the user
            let mine = self.page.compare_stash(&track).unwrap_or_else(|| ev["events"].clone());
            all.insert(track, mine);
        }
        // F5 (#572): the notes are made first (they take no lock of the events), then the events, the settings and
        // the notes are set under the locks of a store (events, then settings): a store never sees new events
        // with old notes. Nothing inside waits for anything but the short locks of the document's own state.
        let mut made: Vec<(Arc<SourceState>, Vec<[f64; 2]>)> = Vec::new();
        if crate::test_switch("DS_ARA_EDITOR_FAULT").as_deref() != Ok("no-notes") {
            for s in &members {
                let Some(track) = s.track.lock().ok().and_then(|t| t.clone()) else {
                    continue;
                };
                let list = all.get(&track).and_then(Value::as_array).cloned().unwrap_or_default();
                let live: Vec<service::RegionRec> = s
                    .regions
                    .lock()
                    .map(|r| r.iter().map(|slot| slot.rec).collect())
                    .unwrap_or_default();
                let round = self
                    .round_regions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&s.seq)
                    .cloned();
                let (regions, rate) = regions_for_notes(round.as_ref(), (live, s.props().sample_rate));
                // the sample count of the snapshot the regions and the rate come from (T5)
                let count = match round {
                    Some(_) => self
                        .round_samples
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&s.seq)
                        .copied(),
                    None => None,
                }
                .unwrap_or_else(|| s.props().sample_count);
                made.push((s.clone(), service::notes_for(&list, &regions, rate, count)));
            }
        }
        let mut cur = self.events.lock().unwrap_or_else(|e| e.into_inner());
        let mut st = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let settings_before = st.clone();
        self.merge_settings_in(&mut st, fresh_settings);
        merge_export(
            &mut self.export.lock().unwrap_or_else(|x| x.into_inner()),
            &export_before,
            fresh_export,
        );
        // #568: the document data are set with them, after the export (the order of the store) —
        // only from a read that succeeded, never an empty value (merge_doc_data). The fault
        // `drop` is the way of an earlier plugin: the copies are emptied, the archive keeps none.
        if crate::test_switch("DS_ARA_DOC_FAULT").as_deref() == Ok("drop") {
            *self.markers.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
            *self.row_heights.lock().unwrap_or_else(|e| e.into_inner()) = serde_json::Map::new();
            *self.tempo_map.lock().unwrap_or_else(|e| e.into_inner()) = None;
        } else {
            // #568 B1: the refusals of the restore ride along (the leaf beside the document
            // data): a field the restore refused keeps its copy until a read answers something
            // else than the value of the refusal (the user changed the field)
            let mut refused = self.doc_refused.lock().unwrap_or_else(|e| e.into_inner());
            merge_doc_data(
                &mut *self.markers.lock().unwrap_or_else(|e| e.into_inner()),
                &markers_before,
                fresh_markers,
                &mut refused.markers,
            );
            merge_doc_data(
                &mut *self.row_heights.lock().unwrap_or_else(|e| e.into_inner()),
                &rows_before,
                fresh_rows,
                &mut refused.rows,
            );
            merge_doc_data(
                &mut *self.tempo_map.lock().unwrap_or_else(|e| e.into_inner()),
                &tempo_before,
                fresh_tempo,
                &mut refused.tempo,
            );
        }
        // #693 (path 2): an edit that changes no hit (a role, a Learn rule, the export settings, the markers, the row heights,
        // the tempo map) changes what the archive holds all the same. The host stores the archive only when told, so it is
        // told: `notifyAudioSourceContentChanged` for a source whose settings changed, `notifyDocumentDataChanged` for the
        // document data. (`DS_ARA_EDITOR_FAULT=no-settings-notice`: the way before.)
        let doc_changed = *self.export.lock().unwrap_or_else(|e| e.into_inner()) != export_before
            || *self.markers.lock().unwrap_or_else(|e| e.into_inner()) != markers_before
            || *self.row_heights.lock().unwrap_or_else(|e| e.into_inner()) != rows_before
            || *self.tempo_map.lock().unwrap_or_else(|e| e.into_inner()) != tempo_before;
        if doc_changed {
            self.data_edited.store(true, Ordering::SeqCst); // #697
        }
        if crate::test_switch("DS_ARA_EDITOR_FAULT").as_deref() != Ok("no-settings-notice") {
            if doc_changed {
                self.data_notice.store(true, Ordering::SeqCst);
            }
            for s in &members {
                let Some(track) = s.track.lock().ok().and_then(|t| t.clone()) else {
                    continue;
                };
                if st.get(&track) != settings_before.get(&track)
                    && s.has_events.load(Ordering::SeqCst)
                    && !s.removed.load(Ordering::SeqCst)
                {
                    if let Ok(mut p) = self.pending.lock() {
                        if !p.iter().any(|x| Arc::ptr_eq(x, s)) {
                            p.push(s.clone());
                        }
                    }
                }
            }
        }
        if *cur == all {
            return Ok(false);
        }
        self.tell_changed_hit_lists(&members, &cur, &all);
        *cur = all;
        let mut notes_changed = false;
        for (s, notes) in made {
            let differs = s.notes.lock().map(|old| *old != notes).unwrap_or(false);
            if differs {
                notes_changed = true;
                if let Ok(mut old) = s.notes.lock() {
                    *old = notes;
                }
                if s.has_events.load(Ordering::SeqCst) && !s.removed.load(Ordering::SeqCst) {
                    mark_hits_edited(&s);
                    if let Ok(mut p) = self.pending.lock() {
                        if !p.iter().any(|x| Arc::ptr_eq(x, &s)) {
                            p.push(s.clone());
                        }
                    }
                }
            }
        }
        drop(st);
        drop(cur);
        // #806: the hit count of a row follows the notes on this path too (as in `apply_synced`); the line of the page kept the
        // number of the temporary picks. The locks of the store are free first: the states take their own.
        if notes_changed {
            self.states_changed();
        }
        Ok(true)
    }

    /// Tell the page that the plugin changed its data (a round ended, a restore): the shell
    /// script of the page reloads the project (F1, F8).
    fn announce_reload(&self, audio: &[String]) {
        self.announce_reload_page(audio);
        // M1b13: a round ended: the tracks and the regions the selection maps through are the new ones
        self.selection_changed();
        self.rows_changed();
        self.states_changed();
    }

    /// The page event alone (a rename computes the selection itself, once).
    ///
    /// M1d1 (#575): `audio` holds the keys of the tracks whose audio the host changed and that this round analysed again; the page
    /// says so once. A reload for another reason (a name, a restore, a first analysis) sends an empty list.
    fn announce_reload_page(&self, audio: &[String]) {
        if crate::test_switch("DS_ARA_EDITOR_FAULT").as_deref() == Ok("no-reload") {
            return; // the fault run: the page is not told
        }
        self.page
            .log
            .push("plugin-reload", json!({"doc": self.id(), "audio": audio}));
    }

    /// M1b13: the tracks of the document as the selection rules need them: the key, the creation index of the source and
    /// its live playback regions `(region id, region sequence id)`. A source that has no track yet is not in the list.
    fn selection_facts(&self) -> Vec<selection::TrackFacts> {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let Some(track) = s.track.lock().ok().and_then(|t| t.clone()) else {
                continue;
            };
            let regions = s
                .regions
                .lock()
                .map(|r| r.iter().map(|slot| (slot.id, slot.sequence)).collect())
                .unwrap_or_default();
            out.push(selection::TrackFacts {
                track,
                seq: s.seq,
                regions,
            });
        }
        out
    }

    /// M1b13: one step of the selection state, under ONE lock (`view_pushed`), so a callback of the host and the end of a round
    /// cannot leave the older payload in place of the newer. The facts, the order and the regions are read once; `change` may
    /// change the state of the host's view first. Returns the payload and, when it differs from the last one, its number.
    /// The lock is not held across the page message or the log call.
    fn selection_step(
        &self,
        change: impl FnOnce(&mut selection::ViewState, &[selection::TrackFacts], &HashMap<u64, Option<i32>>),
    ) -> (Value, Option<u64>) {
        let mut last = self.view_pushed.lock().unwrap_or_else(|e| e.into_inner());
        self.selection_computes.fetch_add(1, Ordering::SeqCst);
        let facts = self.selection_facts();
        let order: HashMap<u64, Option<i32>> = self
            .sequences
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (*k, v.order))
            .collect();
        let state = {
            let mut v = self.view.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut v, &facts, &order);
            v.clone()
        };
        let payload = selection::payload(&state, &facts, &order, selection::Fault::read());
        if last.as_ref() == Some(&payload) {
            return (payload, None);
        }
        *last = Some(payload.clone());
        let n = self.view_events.fetch_add(1, Ordering::SeqCst) + 1;
        (payload, Some(n))
    }

    /// M1b13: send a new payload to the page (at most one message in `PUSH_GAP_MS`, the newest state always arrives) and
    /// offer its row to the report (rate limited, the newest is kept).
    fn selection_send(&self, payload: &Value, n: u64) {
        let fault = selection::Fault::read();
        let mut event = payload.clone();
        event["n"] = json!(n);
        let row = json!({"event": "view_applied", "doc": self.id(), "n": n, "payload": payload}).to_string();
        if fault.no_throttle {
            self.page.log.push("plugin-selection", event);
            session().log_deferred(row);
            return;
        }
        let offer =
            self.view_gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .offer(event, mono_ms(), selection::PUSH_GAP_MS);
        match offer {
            selection::Offer::Now(e) => self.page.log.push("plugin-selection", e),
            selection::Offer::Later { schedule: true } => {
                let (gate, log) = (self.view_gate.clone(), self.page.log.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(selection::PUSH_GAP_MS));
                    let e = gate.lock().unwrap_or_else(|e| e.into_inner()).take(mono_ms());
                    if let Some(e) = e {
                        log.push("plugin-selection", e);
                    }
                });
            }
            selection::Offer::Later { schedule: false } => {}
        }
        if let Some(row) = APPLIED_ROWS.offer(row, mono_ms(), 1000) {
            session().log_deferred(row);
        }
    }

    /// M1b13: tell the page when the selection it should show changed (a round, a rename, a region).
    fn selection_changed(&self) {
        let (payload, n) = self.selection_step(|_, _, _| {});
        if let Some(n) = n {
            self.selection_send(&payload, n);
        }
    }

    /// M1b13: what the page needs now (the pull of a page that has just opened or loaded again).
    fn selection_now(&self) -> Value {
        if selection::Fault::read().no_pull {
            return Value::Null;
        }
        let (mut p, n) = self.selection_step(|_, _, _| {});
        if let Some(n) = n {
            // the pull found a change that no callback had sent yet (a round ended): it goes to the page and the report as well
            self.selection_send(&p, n);
        }
        p["n"] = json!(self.view_events.load(Ordering::SeqCst));
        p
    }

    /// M1b8: the rows of the page in song time (one per DAW track), from the LIVE regions (the hits are in source time, so the
    /// live slice, position and length give the whole mapping; a clip the user moved in the DAW needs no round).
    fn rows_value(&self) -> rows::Rows {
        let seqs: HashMap<u64, rows::SeqFact> = self
            .sequences
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| {
                (
                    *k,
                    rows::SeqFact {
                        name: v.name.clone(),
                        order: v.order,
                        colour: v.colour.clone(),
                    },
                )
            })
            .collect();
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let lens = self.play_len.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let flagged = self.timestretch.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let round = self.round_regions.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let fault = rows::Fault::read();
        let colour_fault = crate::test_switch("DS_ARA_COLOUR_FAULT").unwrap_or_default();
        let mut facts = Vec::new();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let Some(key) = s.track.lock().ok().and_then(|t| t.clone()) else {
                continue;
            };
            let live: Vec<RegionSlot> = s.regions.lock().map(|r| r.clone()).unwrap_or_default();
            let p = s.props();
            let mut regions: Vec<rows::RegionFact> = live
                .iter()
                .map(|x| {
                    // #640 part 3: a clip with no timestretch flag is 1:1 (k = 1, the slice ends where the clip ends in the song)
                    let (dur_mod, dur_play) = deliver::clip_lengths(
                        x.rec.dur_mod,
                        lens.get(&x.id).copied().unwrap_or(x.rec.dur_mod),
                        flagged.contains(&x.id),
                    );
                    rows::RegionFact {
                        sequence: x.sequence,
                        start_mod: x.rec.start_mod,
                        dur_mod,
                        start_play: x.rec.start_play,
                        dur_play,
                        region_id: x.id,
                        // `DS_ARA_COLOUR_FAULT=no-clip-name` (the check's fault run): the rows carry no region name
                        name: if colour_fault == "no-clip-name" {
                            None
                        } else {
                            x.name.clone()
                        },
                    }
                })
                .collect();
            if fault.round_regions {
                // the fault run: the regions of the last round, so a clip the user moved is not seen
                regions = round
                    .get(&s.seq)
                    .map(|(r, _)| {
                        r.iter()
                            .map(|x| rows::RegionFact {
                                sequence: live.first().map_or(0, |l| l.sequence),
                                start_mod: x.start_mod,
                                dur_mod: x.dur_mod,
                                start_play: x.start_play,
                                dur_play: x.dur_mod,
                                region_id: 0,
                                name: None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            let region_name = live
                .iter()
                .min_by(|a, b| a.rec.start_play.total_cmp(&b.rec.start_play).then(a.id.cmp(&b.id)))
                .and_then(|x| x.name.clone());
            facts.push(rows::SrcFacts {
                key,
                seq: s.seq,
                len_s: if p.sample_rate > 0.0 {
                    p.sample_count as f64 / p.sample_rate
                } else {
                    0.0
                },
                // the sources whose clips are all gone are known to the export list
                gone: regions.is_empty() && round.get(&s.seq).is_some_and(|(r, _)| !r.is_empty()),
                regions,
                region_name,
            });
        }
        rows::build_with(&facts, &seqs, names::Fault::read())
    }

    /// M1b8: the answer of `plugin_host_regions`: the rows and the number of their last change.
    fn rows_now(&self) -> Value {
        self.rows_value()
            .to_json(self.rows_gen.load(Ordering::SeqCst), &self.id())
    }

    /// M1b8: a region, a sequence or a round changed: when the rows differ from what the page was told last, the page gets
    /// the new rows as the event `plugin-regions` (the same answer as `plugin_host_regions`). The rows are built once; the push
    /// goes through the gate of the selection (at most one message in 50 ms, the newest state always arrives), because a host
    /// without an edit cycle calls this for every region it makes.
    fn rows_changed(&self) {
        if crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() == Ok("no-reload") {
            return; // the fault run: the page is told of no change of the DAW tracks (the way of the display names)
        }
        // the rows are built, compared and numbered under ONE lock (as the selection is): two threads (the main thread and the worker) cannot
        // number an older state after a newer one. The lock is not held across the log call or the page push.
        let (event, bad) = {
            let mut last = self.rows_pushed.lock().unwrap_or_else(|e| e.into_inner());
            let rows = self.rows_value();
            let text = rows.to_json(0, "").to_string();
            if last.as_deref() == Some(text.as_str()) {
                return;
            }
            *last = Some(text);
            let gen = self.rows_gen.fetch_add(1, Ordering::SeqCst) + 1;
            (rows.to_json(gen, &self.id()), rows.bad)
        };
        if bad > 0 {
            session().log(json!({"event": "rows_dropped", "doc": self.id(), "clips": bad}).to_string());
        }
        self.rows_pushes.fetch_add(1, Ordering::SeqCst);
        self.wake_prep();
        let offer =
            self.rows_gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .offer(event, mono_ms(), selection::PUSH_GAP_MS);
        match offer {
            selection::Offer::Now(e) => self.page.log.push("plugin-regions", e),
            selection::Offer::Later { schedule: true } => {
                let (gate, log) = (self.rows_gate.clone(), self.page.log.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(selection::PUSH_GAP_MS));
                    let e = gate.lock().unwrap_or_else(|e| e.into_inner()).take(mono_ms());
                    if let Some(e) = e {
                        log.push("plugin-regions", e);
                    }
                });
            }
            selection::Offer::Later { schedule: false } => {}
        }
    }

    /// M1d4 (#578): the facts of every live source, each with the source. A source that has no track yet is in the list.
    fn state_facts(&self) -> Vec<(firstopen::SrcFact, Arc<SourceState>)> {
        self.state_facts_at(now1())
    }

    fn state_facts_at(&self, now: u64) -> Vec<(firstopen::SrcFact, Arc<SourceState>)> {
        let seqs = self.sequences.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let round = self.round_regions.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let live: Vec<&Arc<SourceState>> = members
            .iter()
            .filter(|s| !s.removed.load(Ordering::SeqCst))
            .filter(|s| {
                // every clip was deleted in the DAW: no row (the same rule as the rows of song time)
                let empty = s.regions.lock().map(|r| r.is_empty()).unwrap_or(true);
                !(empty && round.get(&s.seq).is_some_and(|(r, _)| !r.is_empty()))
            })
            .collect();
        let views: Vec<names::TrackView> = live
            .iter()
            .map(|s| names::TrackView {
                track: format!("#{}", s.seq),
                seq: s.seq,
                regions: s
                    .regions
                    .lock()
                    .map(|r| {
                        r.iter()
                            .map(|slot| names::RegionView {
                                start_play: slot.rec.start_play,
                                id: slot.id,
                                sequence_name: seqs.get(&slot.sequence).and_then(|q| q.name.clone()),
                                sequence_order: seqs.get(&slot.sequence).and_then(|q| q.order),
                                region_name: slot.name.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect();
        let shown = names::display_names(&views, names::Fault::read());
        let auto = self.auto_retry.load(Ordering::SeqCst) > now;
        let mut out = Vec::new();
        for s in live {
            // S5: a source is in the row of EVERY region sequence it has a clip on (the rows of song time do the same), the first by
            // song position first; a source with no clip, or with clips of no sequence, is in its own row `s<index>`
            let mut slots: Vec<RegionSlot> = s.regions.lock().map(|r| r.clone()).unwrap_or_default();
            slots.sort_by(|a, b| a.rec.start_play.total_cmp(&b.rec.start_play).then(a.id.cmp(&b.id)));
            let mut row_list: Vec<(String, i32, Option<String>)> = Vec::new();
            for r in &slots {
                let (id, order) = if r.sequence != 0 {
                    (
                        format!("q{}", r.sequence),
                        seqs.get(&r.sequence).and_then(|q| q.order).unwrap_or(i32::MAX),
                    )
                } else {
                    (format!("s{}", s.seq), i32::MAX)
                };
                if !row_list.iter().any(|(x, _, _)| *x == id) {
                    row_list.push((id, order, seqs.get(&r.sequence).and_then(|q| q.name.clone())));
                }
            }
            if row_list.is_empty() {
                row_list.push((format!("s{}", s.seq), i32::MAX, None));
            }
            let p = s.props();
            let wav = has_wav(s);
            let reading = !wav && reader_running(s);
            let since = |t: u64| if t == 0 { 0 } else { now.saturating_sub(t) };
            let progress = s.life.read_progress.load(Ordering::SeqCst);
            let fail = *s.life.fail.lock().unwrap_or_else(|e| e.into_inner());
            let done = s.has_events.load(Ordering::SeqCst)
                && !s.analysis_failed.load(Ordering::SeqCst)
                && !s.stale.load(Ordering::SeqCst)
                && !s.reanalyse.load(Ordering::SeqCst);
            // #593: a track that has its audio, is not done and never got a round (a restored track whose round never comes) has no analysis clock: it
            // starts at the first read of the state, so that the row fails with a reason and a Retry after the limit instead of "analysing" for ever.
            // A track that is done has no clock (a later re-analysis starts its own at its round).
            let mut ready_at = s.life.ready_at.load(Ordering::SeqCst);
            if s.life.deferred.load(Ordering::SeqCst) {
                // a round of this track waits in the queue (up to 10 minutes): the wait is not analysis time, the clock neither starts nor runs (it starts again
                // at the first read after the wait)
                if ready_at != 0 && !s.life.in_round.load(Ordering::SeqCst) {
                    s.life.ready_at.store(0, Ordering::SeqCst);
                }
                ready_at = 0;
            } else if ready_at == 0 && wav && !done && fail.is_none() && !reading {
                ready_at = match s
                    .life
                    .ready_at
                    .compare_exchange(0, now, Ordering::SeqCst, Ordering::SeqCst)
                {
                    Ok(_) => now,
                    Err(v) => v,
                };
            } else if ready_at != 0 && done && !s.life.in_round.load(Ordering::SeqCst) {
                s.life.ready_at.store(0, Ordering::SeqCst);
                ready_at = 0;
            }
            let retry_at = s.life.retry_at.load(Ordering::SeqCst);
            let name = shown
                .get(&format!("#{}", s.seq))
                .cloned()
                .unwrap_or_else(|| p.name.clone());
            let base = (
                firstopen::SrcFact {
                    key: s.track.lock().ok().and_then(|t| t.clone()),
                    name,
                    machine: p.name.clone(),
                    row: String::new(),
                    dup: false,
                    order: (i32::MAX, s.seq),
                    hits: s.notes.lock().map(|n| n.len()).unwrap_or(0),
                    done,
                    wav,
                    reading,
                    read_idle_ms: since(progress),
                    read_retry: !wav && s.read_retry_at.lock().map(|t| t.is_some()).unwrap_or(false),
                    age_ms: s.life.born.elapsed().as_millis() as u64,
                    analysing_ms: since(ready_at),
                    audio_s: if p.sample_rate > 0.0 {
                        p.sample_count as f64 / p.sample_rate
                    } else {
                        0.0
                    },
                    fail,
                    auto_retry: auto && fail == Some(firstopen::Fail::Round),
                    retry_ms: (retry_at != 0).then(|| since(retry_at)),
                    mods: s.mods.load(Ordering::SeqCst).max(s.alias.load(Ordering::SeqCst)),
                },
                s.clone(),
            );
            for (n, (id, order, seq_name)) in row_list.into_iter().enumerate() {
                let mut f = base.0.clone();
                f.row = id;
                f.order = (order, s.seq);
                f.dup = n > 0; // the hits of the source count once in the document
                if n > 0 {
                    if let Some(sn) = seq_name.filter(|x| !x.trim().is_empty()) {
                        f.name = sn;
                    }
                }
                out.push((f, base.1.clone()));
            }
        }
        out
    }

    /// M1d4: the states of the first open (one per DAW track row, one for the document).
    fn states_value(&self) -> firstopen::States {
        let facts: Vec<firstopen::SrcFact> = self.state_facts().into_iter().map(|(f, _)| f).collect();
        let mut states = firstopen::build(&facts, &firstopen::Limits::read(), firstopen::Fault::read());
        states.separate_copy = self.separate_copy.load(Ordering::SeqCst);
        states
    }

    /// M1d4 (R12): the answer of `plugin_host_states`. A panic in the state path never blanks the page: the last good answer
    /// goes out, or an error that the page shows as one line.
    fn states_now(&self) -> Value {
        self.states_answer(crate::test_switch("DS_ARA_FIRSTOPEN_FAULT").as_deref() == Ok("panic"))
    }

    fn states_answer(&self, boom: bool) -> Value {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if boom {
                panic!("test: the state path panics");
            }
            self.states_value()
                .to_json(self.states_gen.load(Ordering::SeqCst), &self.id())
        }));
        match r {
            Ok(v) => {
                *self.states_last.lock().unwrap_or_else(|e| e.into_inner()) = Some(v.clone());
                v
            }
            Err(_) => self
                .states_last
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .map(|mut v| {
                    v["stale"] = json!(true);
                    v
                })
                .unwrap_or_else(|| json!({"error": "The plugin could not read the state of the tracks. Close and open the window again."})),
        }
    }

    /// M1d4: the rows that are not done, `(id, in progress)`; the handles of such a row are never ready.
    fn rows_not_done(&self) -> Vec<(String, bool)> {
        self.rows_not_done_with(false)
    }

    /// S6: a panic in the state path fails closed: the entry `*` makes every row count as preparing, so no handle is ready
    /// on a state that nobody could read (`boom` is the unit test's panic).
    fn rows_not_done_with(&self, boom: bool) -> Vec<(String, bool)> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if boom {
                panic!("test: the state path panics");
            }
            self.states_value()
                .rows
                .iter()
                .filter(|r| r.state != firstopen::State::Done)
                .map(|r| (r.id.clone(), !r.retry()))
                .collect()
        }))
        .unwrap_or_else(|_| vec![("*".to_string(), true)])
    }

    /// M1d4: a fact of a source changed: when the states differ from what the page was told last, the page gets them as the
    /// event `plugin-states` (the same answer as `plugin_host_states`), through the gate of the rows (at most one message in
    /// 50 ms, the newest state always arrives). A change that alters nothing the page shows sends nothing.
    fn states_changed(&self) {
        let ev = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut last = self.states_pushed.lock().unwrap_or_else(|e| e.into_inner());
            let st = self.states_value();
            let text = st.to_json(0, "").to_string();
            if last.as_deref() == Some(text.as_str()) {
                return None;
            }
            *last = Some(text);
            let gen = self.states_gen.fetch_add(1, Ordering::SeqCst) + 1;
            Some(st.to_json(gen, &self.id()))
        }))
        .ok()
        .flatten();
        let Some(event) = ev else { return };
        self.wake_prep();
        let offer =
            self.states_gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .offer(event, mono_ms(), selection::PUSH_GAP_MS);
        match offer {
            selection::Offer::Now(e) => self.page.log.push("plugin-states", e),
            selection::Offer::Later { schedule: true } => {
                let (gate, log) = (self.states_gate.clone(), self.page.log.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(selection::PUSH_GAP_MS));
                    let e = gate.lock().unwrap_or_else(|e| e.into_inner()).take(mono_ms());
                    if let Some(e) = e {
                        log.push("plugin-states", e);
                    }
                });
            }
            selection::Offer::Later { schedule: false } => {}
        }
    }

    /// M1d4 (#578): Retry for the named rows. Only a row that is failed or offline runs, and only its own sources: the
    /// edits and settings of the other tracks are not touched. A source that still has a job (a read, a round, an earlier
    /// press) is refused, so a second press never starts a second job. Retry changes no project data of the user.
    fn retry_rows(self: &Arc<Self>, ids: &[String]) -> Value {
        self.retry_rows_at(ids, now1())
    }

    /// `retry_rows` at the time `now` (`now1()` clock; the unit test moves it past the wait limit).
    fn retry_rows_at(self: &Arc<Self>, ids: &[String], now: u64) -> Value {
        let facts = self.state_facts_at(now);
        let lim = firstopen::Limits::read();
        let all = crate::test_switch("DS_ARA_FIRSTOPEN_FAULT").as_deref() == Ok("retry-all-tracks");
        // M1: a press that is older than the wait limit is over (a row that never gets audio would refuse every later press);
        // the fault run `retry-dead-end` brings the dead end back
        let dead_end = crate::test_switch("DS_ARA_FIRSTOPEN_FAULT").as_deref() == Ok("retry-dead-end");
        let live_press = |s: &SourceState| {
            let at = s.life.retry_at.load(Ordering::SeqCst);
            at != 0 && (dead_end || now.saturating_sub(at) <= lim.wait_ms)
        };
        let rows = firstopen::build(
            &facts.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>(),
            &lim,
            firstopen::Fault::read(),
        );
        let mut started: Vec<String> = Vec::new();
        let mut refused: Vec<Value> = Vec::new();
        let mut asked = 0usize;
        // #593: the sources that this press started. A track that sits in two DAW track rows is in both: the second row is not refused for the job that the
        // first row just started
        let mut started_srcs: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut targets: Vec<&String> = ids.iter().collect();
        let every: Vec<String> = rows.rows.iter().map(|r| r.id.clone()).collect();
        if all {
            targets = every.iter().collect();
        }
        for id in targets {
            let Some(row) = rows.row(id) else {
                refused.push(json!({"id": id, "reason": "This track is not in the plugin any more."}));
                continue;
            };
            if !row.retry() && !all {
                refused.push(json!({"id": id, "reason": "This track needs no retry."}));
                continue;
            }
            let mine: Vec<&(firstopen::SrcFact, Arc<SourceState>)> =
                facts.iter().filter(|(f, _)| f.row == *id).collect();
            // a row counts as started when every source of it that needs a retry (failed or offline) was started in this press: a done source beside it does not matter
            let needing: Vec<&&(firstopen::SrcFact, Arc<SourceState>)> = mine
                .iter()
                .filter(|(f, _)| {
                    matches!(
                        source_state_of(f, &lim),
                        firstopen::State::Failed | firstopen::State::Offline
                    )
                })
                .collect();
            if !needing.is_empty() && !all && needing.iter().all(|(_, s)| started_srcs.contains(&s.seq)) {
                started.push(id.clone()); // the same track started in this press: no refusal
                continue;
            }
            let busy = mine.iter().any(|(_, s)| {
                !started_srcs.contains(&s.seq)
                    && (s.life.in_round.load(Ordering::SeqCst)
                        || s.life.deferred.load(Ordering::SeqCst) // #593: a round of this track waits in the queue
                        || reader_running(s)
                        || (live_press(s) && !all))
            });
            if busy && !all {
                refused.push(json!({"id": id, "reason": "The plugin is still working on this track."}));
                continue;
            }
            let mut any = false;
            for (f, s) in mine {
                if started_srcs.contains(&s.seq) && !all {
                    continue;
                }
                let in_state = matches!(
                    source_state_of(f, &lim),
                    firstopen::State::Failed | firstopen::State::Offline
                );
                if !in_state && !all {
                    continue;
                }
                // one press starts one job: the mark is taken with a compare and exchange
                let seen = s.life.retry_at.load(Ordering::SeqCst);
                if (live_press(s)
                    || s.life
                        .retry_at
                        .compare_exchange(seen, now, Ordering::SeqCst, Ordering::SeqCst)
                        .is_err())
                    && !all
                {
                    continue;
                }
                s.life.retry_at.store(now, Ordering::SeqCst);
                *s.life.fail.lock().unwrap_or_else(|e| e.into_inner()) = None;
                s.read_tries.store(0, Ordering::SeqCst);
                any = true;
                started_srcs.insert(s.seq);
                s.life.retry_only.store(true, Ordering::SeqCst);
                if has_wav(s) {
                    s.life.ready_at.store(now1(), Ordering::SeqCst);
                    // the request clears the automatic retries of the document; the source keeps its old hits and edits
                    send(session(), Msg::Request(s.clone()));
                } else {
                    // the reader is made on the host's main thread: the due time is read there
                    asked += 1;
                    plan_read_retry(s, std::time::Instant::now()); // #805: the main thread runs it with no host call
                }
            }
            if any {
                started.push(id.clone());
            } else {
                refused.push(json!({"id": id, "reason": "The plugin is still working on this track."}));
            }
        }
        // R10: the row carries ids and counts only, no name and no path
        session().log(
            json!({"event": "state_retry", "doc": self.id(), "rows": started.len(), "refused": refused.len(), "asked_host": asked})
                .to_string(),
        );
        self.states_changed();
        json!({"ok": !started.is_empty(), "started": started, "refused": refused})
    }

    /// M1c3: the preparation of this document (made at the first use; it keeps a clone of the document for its inputs).
    fn prep(self: &Arc<Self>) -> Arc<prepare::Prep> {
        self.prep
            .get_or_init(|| {
                // the closures hold the document WEAKLY: the document owns the preparation, so a strong clone would be a cycle that
                // nothing frees (the worker thread would never end)
                let (d1, d2, d3, d4) = (
                    Arc::downgrade(self),
                    Arc::downgrade(self),
                    Arc::downgrade(self),
                    Arc::downgrade(self),
                );
                let p = prepare::Prep::new(
                    self.page.clone(),
                    Arc::new(move || d1.upgrade().map(|d| d.rows_value()).unwrap_or_default()),
                    Arc::new(move || {
                        d2.upgrade()
                            .map(|d| d.song_tempo())
                            .unwrap_or_else(|| tempo_ara::choose(None, "closed", None))
                    }),
                    Arc::new(move || d3.upgrade().map(|d| d.source_files()).unwrap_or_default()),
                );
                // M1d4: a row that is not done has no ready handle
                p.set_gate(Arc::new(move || {
                    d4.upgrade().map(|d| d.rows_not_done()).unwrap_or_default()
                }));
                p
            })
            .clone()
    }

    /// #599: an editor of this document opened (the count lives in the preparation, under its lock). It cancels a grace period or brings the audio sets back.
    fn editor_opened(self: &Arc<Self>) {
        self.prep().editors_opened();
    }

    /// #599: an editor of this document closed. The last one starts the grace period after which the worker removes the audio sets (the close does no file
    /// work). A document that never made a preparation has nothing to remove: none is made here. #568: a job of the page that still runs gets a watcher,
    /// because a page that is gone can no longer record its result (the status poll is gone) and the next store of the host would miss it.
    fn editor_closed(self: &Arc<Self>) {
        if let Some(p) = self.prep.get() {
            p.editors_closed();
        }
        self.sync_late_page_job();
    }

    /// #568: the last editor closed while a job of the page was queued or running: a watcher waits
    /// for the end of the job on its own thread and runs the record then (the same read that a
    /// status poll of the page would trigger, `record_page_edit`), so the next archive of the host
    /// carries the result. After the record it runs what the page path runs after a record too:
    /// the wake of the preparation and the change signal (`changed_after`). The watcher ends when
    /// the job answers, when the controller is being destroyed, or after ten minutes; it never
    /// touches the host and never waits on the main thread. There is ONE watcher per document: a
    /// close while one runs starts no second one (it polls the job of the project and covers the
    /// later close), and its end clears the page-job hint. (Fault `no-late-sync`: no watcher, the
    /// way of an earlier plugin.)
    fn sync_late_page_job(self: &Arc<Self>) {
        if !self.page.page_job_maybe() || crate::test_switch("DS_ARA_DOC_FAULT").as_deref() == Ok("no-late-sync") {
            return;
        }
        let (Some(svc), Some(sid)) = (self.page.service(), self.page.sid()) else {
            return;
        };
        if self.late_watcher.swap(true, Ordering::SeqCst) {
            return;
        }
        let doc = self.clone();
        let spawned = std::thread::Builder::new()
            .name("drumspike-ara-late-sync".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
                let mut recorded = false;
                loop {
                    if doc.closing.load(Ordering::SeqCst) {
                        break;
                    }
                    let st = svc.analyze_status(&sid);
                    match st["state"].as_str() {
                        Some("done") => {
                            let row = match doc.record_page_edit(&svc, &sid) {
                                Ok(changed) => json!({"event": "late_job_synced", "doc": doc.id(), "changed": changed}),
                                Err(e) => json!({"event": "late_job_sync_failed", "doc": doc.id(), "error": e}),
                            };
                            session().log(row.to_string());
                            recorded = true;
                            break;
                        }
                        Some("queued" | "running") => {}
                        // idle (the job is gone), an error or a closed registry: nothing to record
                        _ => break,
                    }
                    if std::time::Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                // the watcher is done: the slot is free for a later close and the hint is cleared
                // (the flag of a job that never ends must not block a later watcher for ever)
                doc.late_watcher.store(false, Ordering::SeqCst);
                doc.page.note_page_job(false);
                if recorded {
                    doc.page.note_page_job_done();
                    // the same follow-up a status poll of the page runs after its record
                    // (changed_after): the wake of the preparation and the change signal
                    if let Some(p) = doc.prep.get() {
                        p.command_done(false, true);
                    }
                    let _ = send(session(), Msg::PageSync(doc.clone()));
                    session().write_out();
                }
            });
        if spawned.is_err() {
            self.late_watcher.store(false, Ordering::SeqCst);
            session().log(json!({"event": "late_sync_unspawned", "doc": self.id()}).to_string());
        }
    }

    /// M1c3: something that the prepared files are made from changed.
    fn wake_prep(&self) {
        if let Some(p) = self.prep.get() {
            p.wake();
        }
    }

    /// M1c3: the cached audio file and the sample rate of every source that has a track, by track name.
    fn source_files(&self) -> HashMap<String, (PathBuf, u32)> {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        members
            .iter()
            .filter(|s| !s.removed.load(Ordering::SeqCst))
            .filter_map(|s| {
                let key = s.track.lock().ok().and_then(|t| t.clone())?;
                let wav = s.wav.lock().ok().and_then(|w| w.clone())?;
                Some((key, (wav, s.props().sample_rate as u32)))
            })
            .collect()
    }

    /// M1b10: the tracks of the document as the display name rule needs them: the track name, the
    /// creation index of the source and its live playback regions with their names. A source
    /// that has no track yet (no round made one) is not in the list.
    fn name_views(&self) -> Vec<names::TrackView> {
        let seqs = self.sequences.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let Some(track) = s.track.lock().ok().and_then(|t| t.clone()) else {
                continue;
            };
            let regions = s
                .regions
                .lock()
                .map(|r| {
                    r.iter()
                        .map(|slot| names::RegionView {
                            start_play: slot.rec.start_play,
                            id: slot.id,
                            sequence_name: seqs.get(&slot.sequence).and_then(|q| q.name.clone()),
                            sequence_order: seqs.get(&slot.sequence).and_then(|q| q.order),
                            region_name: slot.name.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.push(names::TrackView {
                track,
                seq: s.seq,
                regions,
            });
        }
        out
    }

    /// M1b10: a source whose DAW name now gives another role than the last round saw counts as
    /// changed: the next round makes its track record again (the role follows unless the user set
    /// it). A rename that keeps the role changes nothing and starts no round.
    fn touch_role_changes(&self) {
        self.touch_role_changes_with(&|s| {
            send(session(), Msg::Touch(s.doc.clone()));
        });
    }

    fn touch_role_changes_with(&self, deliver: &dyn Fn(&Arc<SourceState>)) {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let seqs = self.sequences.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let now = s.label_in(&seqs).as_deref().and_then(drumspike_app::roles::guess_role);
            // only a name that gives a role can change a role: a name with none leaves the role as it is
            let differs = now.is_some() && *s.label_role_seen.lock().unwrap_or_else(|e| e.into_inner()) != now;
            // a source that no round has seen has no track to change
            if differs
                && s.track.lock().map(|t| t.is_some()).unwrap_or(false)
                && !s.role_touch_pending.swap(true, Ordering::SeqCst)
            {
                // the mark stays only when a touch was really made: a source nobody waits for is marked
                // again by the next name
                if touch_with(s, deliver) {
                    self.role_touches.fetch_add(1, Ordering::SeqCst);
                } else {
                    s.role_touch_pending.store(false, Ordering::SeqCst);
                }
            }
        }
    }

    /// M1b10: the display name of every track, by track name (the page shows it; the key of the
    /// track is the track name and stays).
    fn display_names(&self) -> HashMap<String, String> {
        names::display_names(&self.name_views(), names::Fault::read())
    }

    /// #795: the place of the DAW track of every track that has one, by track name (the rule of `names.rs`). The page lists the tracks in
    /// this order; `DS_ARA_NAMES_FAULT=no-order` gives none.
    fn daw_order(&self) -> HashMap<String, i32> {
        names::daw_order(&self.name_views(), names::Fault::read())
    }

    /// #795: the tracks that have a DAW track order, in the order of the DAW tracks (two sources of one DAW track by the creation index).
    fn daw_order_list(&self) -> Vec<String> {
        let views = self.name_views();
        let map = names::daw_order(&views, names::Fault::read());
        let mut with: Vec<&names::TrackView> = views.iter().filter(|t| map.contains_key(&t.track)).collect();
        with.sort_by_key(|t| (map[&t.track], t.seq));
        with.into_iter().map(|t| t.track.clone()).collect()
    }

    /// #795: whether the DAW tracks changed their order since the page was told last (a new or a gone track is no move: it has its own
    /// reload). The state is read and set under one lock; a change of the list is a row `track_order` in the report.
    fn daw_order_moved(&self) -> bool {
        let list = self.daw_order_list();
        let mut shown = self.shown_order.lock().unwrap_or_else(|e| e.into_inner());
        if *shown == list {
            return false;
        }
        let moved = names::order_moved(&shown, &list);
        *shown = list.clone();
        drop(shown);
        session()
            .log_deferred(json!({"event": "track_order", "doc": self.id(), "order": list, "moved": moved}).to_string());
        moved
    }

    /// #772: the tracks whose display name is a clip name, with the name of their DAW track.
    fn daw_names(&self) -> HashMap<String, String> {
        names::clip_daw_names(&self.name_views(), names::Fault::read())
    }

    /// M1b10: a name or a region of the host changed. When a display name differs from what the
    /// page was told last, the report gets one row `track_names` and, with `announce`, the page
    /// reloads its project (no analysis round: the hits are the same). Only the names that differ
    /// from the track name count: a document without host names makes no row and no reload. The
    /// caller is the host's main thread (an update) or the worker (a round or a restore ended, which
    /// announces the reload itself).
    fn names_changed(&self, announce: bool) {
        self.touch_role_changes();
        self.states_changed();
        // M1b13: a region or a sequence changed: the tracks that the host's selection names may be others now
        self.selection_changed();
        self.rows_changed();
        // #795: a DAW track moved: the page lists the tracks in the new order (a reload of its project; no analysis round)
        let moved = self.daw_order_moved();
        // computed and compared under the lock: the main thread and the worker cannot leave the older map
        // in place of the newer, and no change goes without its announcement
        let now = {
            let mut shown = self.shown_names.lock().unwrap_or_else(|e| e.into_inner());
            self.name_computes.fetch_add(1, Ordering::SeqCst);
            let now: HashMap<String, String> = self.display_names().into_iter().filter(|(k, v)| k != v).collect();
            if *shown == now {
                drop(shown);
                if moved && announce && crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() != Ok("no-reload") {
                    self.announce_reload_page(&[]);
                }
                return;
            }
            *shown = now.clone();
            now
        };
        let mut sorted: Vec<(&String, &String)> = now.iter().collect();
        sorted.sort();
        let map: serde_json::Map<String, Value> = sorted.into_iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        session().log_deferred(json!({"event": "track_names", "doc": self.id(), "names": map}).to_string());
        if announce && crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() != Ok("no-reload") {
            self.announce_reload_page(&[]);
        }
    }

    /// M1b10: a name or a region of the host changed (a callback of the host, main thread). Inside an
    /// edit cycle the change is only marked and the names are computed once at its end; a host that makes
    /// no edit cycle gets the names at once.
    fn names_touched(&self) {
        if self.edit_depth.load(Ordering::SeqCst) > 0 {
            self.names_dirty.store(true, Ordering::SeqCst);
        } else {
            self.names_changed(true);
        }
    }

    fn edit_begin(&self) {
        self.edit_depth.fetch_add(1, Ordering::SeqCst);
    }

    /// M1c1: read the timeline of the host again. Main thread only (the callbacks of the host come there; a call from
    /// another thread does nothing). A row `musical_context` goes to the report when what the plugin found differs
    /// from the row before. The context with the lowest `orderIndex` is read.
    unsafe fn refresh_musical(&self, host: *const ARADocumentControllerHostInstance) {
        if !editor::on_main_thread_pub() {
            editor::note_off_main("refresh_musical");
            return;
        }
        let first = self
            .contexts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .min_by_key(|(_, order)| *order)
            .map(|(h, _)| *h);
        let snap = match first {
            Some(c) => musical::read(host, c),
            None => musical::Snapshot {
                tempo: None,
                report: json!({"event": "musical_context", "controller": false, "reason": "no-musical-context"}),
            },
        };
        let mut cur = self.musical.lock().unwrap_or_else(|e| e.into_inner());
        // #843: a new BPM of the host: the clips that follow the tempo get their ranges scaled by old / new
        if let (Some(old), Some(new)) = (
            cur.tempo.as_ref().map(|c| c.map.bpm),
            snap.tempo.as_ref().map(|c| c.map.bpm),
        ) {
            if old.is_finite() && new.is_finite() && old > 0.0 && new > 0.0 && (old - new).abs() > 1e-9 {
                *self.tempo_ratio.lock().unwrap_or_else(|e| e.into_inner()) = Some(old / new);
            }
        }
        if cur.report != snap.report {
            let mut row = snap.report.clone();
            row["doc"] = json!(self.id());
            session().log(row.to_string());
        }
        *cur = snap;
        drop(cur);
        self.announce_tempo();
        self.wake_prep();
    }

    /// #1012: when the tempo map of the host is not the one the page was told last, the page gets the event `plugin-tempo` and
    /// reads the map again. Called where the ARA timeline is read, and by the transport poll of an open page (the tempo of
    /// the process call has no event of its own).
    fn announce_tempo(&self) {
        if crate::test_switch("DS_ARA_TEMPO_FAULT").as_deref() == Ok("no-event") {
            return; // the fault run: the page is told of no tempo change
        }
        let map = self.song_tempo().map;
        {
            let mut last = self.tempo_pushed.lock().unwrap_or_else(|e| e.into_inner());
            if *last == map {
                return;
            }
            *last = map;
        }
        self.page.log.push("plugin-tempo", json!({"doc": self.id()}));
    }

    /// M1c1: the regions for the song-time export, `(source index, region)`, and the sources whose clips are all gone.
    /// The hits are in source time, so the LIVE regions alone give the mapping (slice, song position, length): a move
    /// or a trim in the DAW needs no new round. A source with no live region but regions at the last round is gone;
    /// the round's regions are used only under the fault `stale-regions`.
    fn export_region_list(&self) -> deliver::ExportRegions {
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let round = self.round_regions.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let lens = self.play_len.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let flagged = self.timestretch.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let stale = crate::test_switch("DS_ARA_DELIVERY_FAULT").as_deref() == Ok("stale-regions");
        let mut out = deliver::ExportRegions::default();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let live: Vec<RegionSlot> = s.regions.lock().map(|r| r.clone()).unwrap_or_default();
            let (list, gone) = deliver::merge_regions(
                round.get(&s.seq).map(|(r, _)| r.as_slice()),
                &live.iter().map(|x| (x.id, x.rec)).collect::<Vec<_>>(),
                &lens,
                &flagged,
                stale,
            );
            out.regions.extend(list.into_iter().map(|r| (s.seq, r)));
            if gone {
                out.gone.push(s.seq);
            }
        }
        out
    }

    /// M1c1: the tracks that have a region the host stretches in time (the flag, or a length in the song that differs).
    fn stretched_tracks(&self) -> Vec<String> {
        self.tracks_with(&self.stretched)
    }

    /// #640 part 3: the tracks that have a region with the timestretch flag (their hits follow the linear stretch).
    fn timestretch_tracks(&self) -> Vec<String> {
        self.tracks_with(&self.timestretch)
    }

    fn tracks_with(&self, set: &Mutex<std::collections::HashSet<u64>>) -> Vec<String> {
        let st = set.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if st.is_empty() {
            return Vec::new();
        }
        let members: Vec<Arc<SourceState>> = self
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            let any = s
                .regions
                .lock()
                .map(|r| r.iter().any(|x| st.contains(&x.id)))
                .unwrap_or(false);
            if any {
                if let Some(t) = s.track.lock().ok().and_then(|t| t.clone()) {
                    out.push(t);
                }
            }
        }
        out
    }

    /// M1c1: the tempo the export uses and its source (the answer of `plugin_host_tempo`).
    fn song_tempo(&self) -> tempo_ara::Answer {
        let m = self.musical.lock().unwrap_or_else(|e| e.into_inner());
        let reason = m.report.get("reason").and_then(Value::as_str).unwrap_or("").to_string();
        if crate::test_switch("DS_ARA_DELIVERY_FAULT").as_deref() == Ok("invent-map") {
            return tempo_ara::Answer {
                map: Some(drumspike_core::tempo::TempoMap {
                    bpm: 111.0,
                    ..Default::default()
                }),
                source: "ara",
                bpm: 111.0,
                steps: 0,
                reason,
                q0: 0.0,
            };
        }
        tempo_ara::choose(m.tempo.as_ref(), &reason, transport::host_tempo())
    }

    /// The edit cycle ends: when it was the outer one and something changed in it, the names are computed once.
    fn edit_end(&self) {
        // an end without a begin leaves the depth at 0
        let left = loop {
            let d = self.edit_depth.load(Ordering::SeqCst);
            if d == 0 {
                break 0;
            }
            if self
                .edit_depth
                .compare_exchange(d, d - 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                break d - 1;
            }
        };
        if left == 0 && self.names_dirty.swap(false, Ordering::SeqCst) {
            self.names_changed(true);
        }
    }

    fn lock_svc(&self) -> std::sync::MutexGuard<'_, service::DocService> {
        self.svc.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// One message to the analysis worker.
enum Msg {
    /// A source's analysis was requested.
    Request(Arc<SourceState>),
    /// The host enabled the samples access of a source and its read starts: the source will
    /// have audio soon, so a round waits for it (the audio deadline), also without a request.
    Reading(Arc<SourceState>),
    /// A source's WAV is written.
    Ready(Arc<SourceState>),
    /// A source's read failed.
    /// The read of the audio of this generation failed (or was cancelled). A read of an older
    /// generation, cancelled by a content update, is not a failure (T3).
    Failed(Arc<SourceState>, u64),
    /// The host destroyed a source: its track leaves the project.
    Remove {
        src: Arc<SourceState>,
        sources_left: usize,
        tries: u32,
    },
    /// A round waits for a job of the page (S2): it comes back to the queue after a short time.
    Defer {
        doc: Arc<DocShared>,
        targets: Vec<Arc<SourceState>>,
        reason: &'static str,
        since: std::time::Instant,
    },
    /// The regions or the properties of a source changed: the document needs a round.
    Touch(Arc<DocShared>),
    /// The page changed the project: read the events again.
    PageSync(Arc<DocShared>),
    /// The plugin library is being unloaded: the worker ends.
    Quit,
    /// An archive was restored: the project opens with the stored events.
    Restore {
        doc: Arc<DocShared>,
        id: Option<String>,
        /// #664: the temporary id the document had until the restore took the stored id (its folder is dealt with after the restore)
        old: Option<String>,
        tracks: Vec<service::RestoredTrack>,
        /// #927: names to change in the tracks of earlier calls.
        fixes: Vec<service::RefFix>,
        /// #686: the project has live tracks: the restore writes over the tracks it names and keeps every other one
        merge: bool,
        /// #693: how often the restore went back to the queue (a job of the page runs, or the project has edits it cannot save)
        tries: u32,
    },
    /// #630: a restored track is online again: the candidates of the restored tracks are made again from the audio
    /// (the Sensitivity slider needs them); `tries` counts the waits for a job of the page.
    Candidates { doc: Arc<DocShared>, tries: u32 },
    /// The document controller ends: save and close the project, drop the service.
    Close { doc: Arc<DocShared>, ack: Sender<()> },
}

/// The session: the state of the process that the document controllers share (the cache
/// folder, the report, the analysis worker). The service and the project of a document are
/// not here: each document controller owns its own ([`DocShared`]).
struct Session {
    /// The cache folder (everything the plugin writes lives below it).
    cache: PathBuf,
    /// Where the report goes (`DS_ARA_OUT`).
    out: Option<PathBuf>,
    /// One writer of the report file at a time (the worker, and the host's main thread for the
    /// rows of the editor view).
    out_lock: Mutex<()>,
    /// The rows of the report (read, notes and job rows, in order).
    rows: Mutex<Vec<String>>,
    /// The last service row (rewritten by every job and by a restore; the last line).
    service_row: Mutex<Option<String>>,
    /// #959: the history of requests and rounds that sets the quiet time of the worker.
    pace: Mutex<pace::Pace>,
    /// To the worker.
    tx: Mutex<Option<Sender<Msg>>>,
    /// The worker thread (the unload of the library waits for it, a short time).
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// The fault job ran (the fault switch runs the analysis inside `process` once).
    fault_ran: AtomicBool,
    /// The fault switch (`DS_ARA_FAULT=in-process`).
    fault: bool,
}

static SESSION: OnceLock<Session> = OnceLock::new();

/// The cache folder the README names, and its override.
fn cache_default() -> PathBuf {
    std::env::var("HOME")
        .map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Caches")
                .join("DrumSpike")
                .join("ARA")
        })
        .unwrap_or_else(|_| PathBuf::from("/tmp/drumspike-ara"))
}

fn session() -> &'static Session {
    SESSION.get_or_init(|| Session {
        cache: std::env::var("DS_ARA_CACHE")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            // #935: a test without its own folder never writes into the cache of the user
            .unwrap_or_else(|| {
                if cfg!(test) {
                    std::env::temp_dir().join(format!("drumspike-ara-test-cache-{}", std::process::id()))
                } else {
                    cache_default()
                }
            }),
        out: std::env::var("DS_ARA_OUT")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        out_lock: Mutex::new(()),
        rows: Mutex::new(Vec::new()),
        service_row: Mutex::new(None),
        pace: Mutex::new(pace::Pace::default()),
        tx: Mutex::new(None),
        worker: Mutex::new(None),
        fault_ran: AtomicBool::new(false),
        fault: crate::test_switch("DS_ARA_FAULT").as_deref() == Ok("in-process"),
    })
}

/// The rows kept when no report file is set.
const RING_ROWS: usize = 512;

/// One row into the row list. With `ring` (no report file) the list keeps the last
/// `RING_ROWS` rows only.
fn ring_push(rows: &mut Vec<String>, line: String, ring: bool) {
    if ring && rows.len() >= RING_ROWS {
        rows.remove(0);
    }
    rows.push(line);
}

/// A row is waiting for the worker to write the report file.
static ROWS_DIRTY: AtomicBool = AtomicBool::new(false);

/// The analysis rounds run in this process (the report names the number: requests that
/// arrive close together are one round).
static ROUNDS: AtomicUsize = AtomicUsize::new(0);

/// The longest the worker keeps collecting requests before it starts a round (a DAW sets the
/// plugin on one track after the other). How long it waits for the next one: [`pace`].
const SETTLE_MAX: std::time::Duration = std::time::Duration::from_secs(2);

/// A round or a removal that waits for a job of the page is looked at again after this time, at
/// most this many times (about 10 minutes).
const DEFER_EVERY: std::time::Duration = std::time::Duration::from_millis(100);
const DEFER_MAX_TRIES: u32 = 6000;

/// Send `msg` to the worker after [`DEFER_EVERY`] (a short-lived thread: the worker itself never
/// sleeps for a job of the page).
fn defer_msg(msg: Msg) {
    let _ = std::thread::Builder::new()
        .name("drumspike-ara-defer".into())
        .spawn(move || {
            std::thread::sleep(DEFER_EVERY);
            let _ = send(session(), msg);
        });
}

/// The longest the unload of the library waits for the worker.
const UNLOAD_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// The longest the unload waits for the preparation of the files and for a running export of the dialog (#597). A copy stops at its next checkpoint
/// (between two pieces of 1 MiB), so the wait is short unless the disk blocks one write; the main thread is blocked for at most this time, once, at the unload.
const PREPARE_UNLOAD_WAIT: std::time::Duration = std::time::Duration::from_millis(4000);

/// The report row of the services made and dropped in this process (written before the
/// last service row, so that row stays the last line).
fn services_row() -> String {
    format!(
        "{{\"event\":\"services\",\"made\":{},\"dropped\":{},\"rounds\":{}}}",
        service::SERVICES_MADE.load(Ordering::SeqCst),
        service::SERVICES_DROPPED.load(Ordering::SeqCst),
        ROUNDS.load(Ordering::SeqCst)
    )
}

/// What the worker holds between two messages.
#[derive(Default)]
struct WorkerState {
    /// Since when the round of a document waits for a job of the page (by document id).
    deferred_since: std::collections::HashMap<String, std::time::Instant>,
    /// #605: documents whose round waits for a running job of the page (by document id); the end of that wait is a trigger of the
    /// late try of the repair.
    job_waited: std::collections::HashSet<String>,
    /// Sources that asked for the analysis and still need it.
    requested: Vec<Arc<SourceState>>,
    /// Documents that need a round without a new request, with the reason (`removal`: a
    /// source was destroyed; `change`: the regions or the properties of a source changed).
    stale: Vec<(Arc<DocShared>, &'static str)>,
    /// Documents with a failed round that the worker tries again by itself (M2).
    retry: Vec<RetryEntry>,
    /// The sources of the round that runs now (a panic in the worker ends them as failed,
    /// so the host never waits for ever).
    current: Vec<Arc<SourceState>>,
    /// #959: the quiet time of the last settle, for the `round_start` row.
    quiet: std::time::Duration,
}

/// The automatic retry of a failed round (M1b4): a host that never requests would leave a track
/// without hits until the DAW restarts. The worker tries again `RETRY_MAX` times with a growing wait
/// (`DS_ARA_RETRY_MS`, default 2000, then double), then writes the row `retry_gave_up` and stops.
/// Anything that changes for the document (a new source, a region change, an end of a job of the
/// page, a request) starts the count again.
/// `DS_ARA_ROUND_FAULT=no-retry` brings back the old way: no retry; `retry-forever` never gives up.
const RETRY_MAX: u32 = 3;

struct RetryEntry {
    doc: Arc<DocShared>,
    /// How many retries were planned.
    tries: u32,
    /// When the next retry is due; `None` while it runs or after the plugin gave up.
    due: Option<std::time::Instant>,
    gave_up: bool,
}

fn retry_base() -> std::time::Duration {
    let ms = crate::test_switch("DS_ARA_RETRY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(2000)
        // clamped: no value of the variable may make the worker wait for hours or overflow
        .clamp(10, 60_000);
    std::time::Duration::from_millis(ms)
}

/// The time until the next retry is due.
fn retry_left(st: &WorkerState) -> Option<std::time::Duration> {
    st.retry
        .iter()
        .filter_map(|e| e.due)
        .map(|d| d.saturating_duration_since(std::time::Instant::now()))
        .filter(|d| !d.is_zero())
        .min()
}

/// A source whose analysis failed, has its audio here and no read going on: a retry can help.
fn retryable(s: &Arc<SourceState>) -> bool {
    !s.removed.load(Ordering::SeqCst)
        && s.analysis_failed.load(Ordering::SeqCst)
        && !s.failed.load(Ordering::SeqCst)
        && has_wav(s)
}

/// A source whose analysis is still to do: no result yet, or the last round ended without
/// one. A request for any other source changes nothing and starts no round.
fn needs_analysis(s: &Arc<SourceState>) -> bool {
    !s.removed.load(Ordering::SeqCst)
        && (!s.has_events.load(Ordering::SeqCst)
            || s.analysis_failed.load(Ordering::SeqCst)
            || s.reanalyse.load(Ordering::SeqCst))
}

/// The sources of a round that still need analysis. A source that is left out has no round that waits for it any more: its mark `deferred` ends (#593), or a later
/// failure of the track would refuse every Retry for ever.
fn keep_needing(list: Vec<Arc<SourceState>>) -> Vec<Arc<SourceState>> {
    let (keep, dropped): (Vec<_>, Vec<_>) = list.into_iter().partition(needs_analysis);
    for s in &dropped {
        s.life.deferred.store(false, Ordering::SeqCst);
    }
    keep
}

/// A deferred round comes back to the queue: its sources ask again. A source that was removed meanwhile is not asked and its mark `deferred` ends (#593).
fn requeue_deferred(requested: &mut Vec<Arc<SourceState>>, targets: Vec<Arc<SourceState>>) {
    for s in targets {
        if s.removed.load(Ordering::SeqCst) {
            s.life.deferred.store(false, Ordering::SeqCst);
        } else if !requested.iter().any(|r| Arc::ptr_eq(r, &s)) {
            requested.push(s);
        }
    }
}

/// Take the sources of `doc` that need no analysis (they have their result) out of the queue.
fn drop_done(st: &mut WorkerState, doc: &Arc<DocShared>) {
    st.requested.retain(|s| !Arc::ptr_eq(&s.doc, doc) || needs_analysis(s));
}

/// A source with a result that waits for new audio (a content update) and has a read running or
/// a retry planned: states 1 and 2 of the table in the design note. A round for another reason
/// leaves it out and does not mark it failed (U2).
fn waits_for_new_audio(s: &Arc<SourceState>) -> bool {
    s.reanalyse.load(Ordering::SeqCst)
        && s.has_events.load(Ordering::SeqCst)
        && (reader_running(s) || s.read_retry_at.lock().map(|t| t.is_some()).unwrap_or(false))
}

/// The host is told that the analysis state of a source changed (it is complete now, without a new
/// result): `notifyAudioSourceContentChanged` goes out inside `notifyModelUpdates`.
fn tell_host_of_failure(s: &Arc<SourceState>) {
    if let Ok(mut p) = s.doc.pending.lock() {
        if !p.iter().any(|x| Arc::ptr_eq(x, s)) {
            p.push(s.clone());
        }
    }
}

/// #908: the analysis of the source ends without a result. The host is told when this changes what it is told by
/// `isAudioSourceContentAnalysisIncomplete`: the first failure of a source without a result, or of new audio.
fn fail_analysis(s: &Arc<SourceState>) {
    let was_failed = s.analysis_failed.swap(true, Ordering::SeqCst);
    if !was_failed && (!s.has_events.load(Ordering::SeqCst) || s.reanalyse.load(Ordering::SeqCst)) {
        tell_host_of_failure(s);
    }
}

/// The host turned the samples access off. A source that waits for new audio and is not failed yet
/// (state 1 or 2: no reader reports back any more, no retry will run) goes to state 4: failed for
/// good, complete for the host, the old hits stay. A later enable starts again at state 1 (U1).
fn leave_for_access_off(s: &Arc<SourceState>) -> bool {
    if s.reanalyse.load(Ordering::SeqCst)
        && !has_wav(s)
        && !s.analysis_failed.load(Ordering::SeqCst)
        && !s.removed.load(Ordering::SeqCst)
    {
        s.analysis_failed.store(true, Ordering::SeqCst);
        set_fail(s, firstopen::Fail::AccessOff);
        tell_host_of_failure(s);
        session().log_deferred(
            json!({"event": "source_read_failed", "name": s.props().name, "tries": s.read_tries.load(Ordering::SeqCst), "retry": false, "why": "access off"})
                .to_string(),
        );
        return true;
    }
    false
}

/// A round runs although the service sees no change only when a target has new audio to
/// analyse. A source whose read was cancelled or failed has none: a round for it would
/// analyse the complete tracks again for nothing (M1b4).
/// `DS_ARA_ROUND_FAULT=force-failed` brings back the old rule: any target forces a round.
fn round_forced(targets: &[Arc<SourceState>]) -> bool {
    if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("force-failed") {
        return !targets.is_empty();
    }
    targets.iter().any(has_wav)
}

/// How long a request waits for the audio of its source before the round goes on without it
/// (the late source is reported and the result is partial). 30 s; the scenario
/// `DS_ARA_SCENARIO=audio-deadline-ms:<n>` changes it for a stage, and
/// `DS_ARA_ROUND_FAULT=no-deadline` (the check's fault run) waits for ever, as the first
/// version did.
fn audio_deadline() -> Option<std::time::Duration> {
    if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("no-deadline") {
        return None;
    }
    let ms = crate::test_switch("DS_ARA_SCENARIO")
        .ok()
        .and_then(|v| v.strip_prefix("audio-deadline-ms:").and_then(|n| n.parse::<u64>().ok()))
        .unwrap_or(30_000);
    Some(std::time::Duration::from_millis(ms))
}

/// The time left until this request is late, or `None` when it does not wait for audio.
fn deadline_left(s: &Arc<SourceState>) -> Option<std::time::Duration> {
    if has_wav(s) || s.failed.load(Ordering::SeqCst) {
        return None;
    }
    let limit = audio_deadline()?;
    let at = (*s.requested_at.lock().unwrap_or_else(|e| e.into_inner()))?;
    Some(limit.saturating_sub(at.elapsed()))
}

/// How long the worker may wait for a message: the shortest time until a request that still
/// waits becomes late. A request that is late already (left is zero) is not waited for: its
/// document is ready as soon as the other requests of it have their audio, and a wait of zero
/// would make the worker spin until then.
fn wait_left(requested: &[Arc<SourceState>]) -> Option<std::time::Duration> {
    requested
        .iter()
        .filter_map(deadline_left)
        .filter(|d| !d.is_zero())
        .min()
}

fn has_wav(s: &Arc<SourceState>) -> bool {
    s.wav.lock().map(|w| w.is_some()).unwrap_or(false)
}

/// A source takes part in the rounds of its document once it was requested (its audio is
/// here) or was restored with a result. Never one that was only created.
fn takes_part(s: &Arc<SourceState>) -> bool {
    !s.removed.load(Ordering::SeqCst)
        && (s.has_events.load(Ordering::SeqCst) || (s.requested.load(Ordering::SeqCst) && has_wav(s)))
}

/// The sources of a document that the worker still has to analyse, grouped per document in
/// the order of their first request.
fn groups(requested: &[Arc<SourceState>]) -> Vec<(Arc<DocShared>, Vec<Arc<SourceState>>)> {
    let mut out: Vec<(Arc<DocShared>, Vec<Arc<SourceState>>)> = Vec::new();
    for s in requested {
        match out.iter_mut().find(|(d, _)| Arc::ptr_eq(d, &s.doc)) {
            Some((_, list)) => list.push(s.clone()),
            None => out.push((s.doc.clone(), vec![s.clone()])),
        }
    }
    out
}

/// The documents the worker can run a round for: every document whose requested sources
/// all have their WAV (or failed), and every document that needs a round and has no
/// request waiting for its audio.
fn ready_documents(st: &WorkerState) -> Vec<(Arc<DocShared>, Vec<Arc<SourceState>>)> {
    let mut ready: Vec<(Arc<DocShared>, Vec<Arc<SourceState>>)> = groups(&st.requested)
        .into_iter()
        .filter(|(_, list)| {
            list.iter().all(|s| {
                has_wav(s) || s.failed.load(Ordering::SeqCst) || deadline_left(s) == Some(std::time::Duration::ZERO)
            })
        })
        .collect();
    for (doc, _) in &st.stale {
        let waiting = st.requested.iter().any(|s| Arc::ptr_eq(&s.doc, doc));
        if !waiting {
            ready.push((doc.clone(), Vec::new()));
        }
    }
    ready
}

impl Session {
    fn pace(&self) -> std::sync::MutexGuard<'_, pace::Pace> {
        self.pace.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log(&self, line: String) {
        if let Ok(mut rows) = self.rows.lock() {
            // without a report file nobody reads the rows: keep a small ring, not all of them
            // for the life of the process (the unit tests read it)
            ring_push(&mut rows, line, self.out.is_none());
        }
    }

    /// A row from a thread that must not write the file (the host's main thread, in the editor
    /// view callbacks): the row is kept and the worker writes the file at its next wake.
    fn log_deferred(&self, line: String) {
        self.log(line);
        ROWS_DIRTY.store(true, Ordering::SeqCst);
    }

    /// Rewrite the report: the rows, the services row, then the last service row. A reader
    /// never sees half a file (write to a temporary, rename).
    fn write_out(&self) {
        let Some(out) = &self.out else { return };
        let _one = self.out_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut text = self.rows.lock().map(|r| r.join("\n")).unwrap_or_default();
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&services_row());
        if let Some(row) = self.service_row.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            text.push('\n');
            text.push_str(row);
        }
        text.push('\n');
        let mut tmp = out.clone().into_os_string();
        tmp.push(".tmp");
        if std::fs::write(&tmp, text.as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, out);
        }
    }

    /// The thread of the worker: [`Session::worker_loop`] inside a panic guard. A panic
    /// ends the round it happened in (its sources end as failed, so the host does not wait
    /// for them, and a later request tries again) and the loop starts again: the worker is
    /// shared by every document of the process and must not end. `DS_ARA_GUARD_FAULT=off`
    /// (the check's fault run) takes the guard away.
    fn worker_main(&'static self, rx: Receiver<Msg>, generation: usize) {
        let mut st = WorkerState::default();
        let unguarded = crate::test_switch("DS_ARA_GUARD_FAULT").as_deref() == Ok("off");
        loop {
            let run = std::panic::AssertUnwindSafe(|| self.worker_loop(&rx, &mut st));
            if unguarded {
                self.worker_loop(&rx, &mut st);
                break;
            }
            match std::panic::catch_unwind(run) {
                Ok(()) => break,
                Err(_) => {
                    eprintln!("drumspike-ara: caught panic in the worker thread, the worker starts again");
                    let lost: Vec<Arc<SourceState>> = st.requested.drain(..).chain(st.current.drain(..)).collect();
                    for s in &lost {
                        s.analysis_failed.store(true, Ordering::SeqCst);
                        set_fail(s, firstopen::Fail::Stopped);
                        s.life.in_round.store(false, Ordering::SeqCst);
                    }
                    st.stale.clear();
                    self.log(format!(
                        "{{\"event\":\"worker_restarted\",\"sources_failed\":{}}}",
                        lost.len()
                    ));
                    self.write_out();
                }
            }
        }
        if WORKER_GEN.load(Ordering::SeqCst) == generation {
            WORKER_RUNNING.store(false, Ordering::SeqCst);
        }
    }

    /// The worker loop. A document is ready when every source of it that asked for the
    /// analysis has its WAV (or its read failed); a document that lost a source or whose
    /// regions changed is ready at once. Ready documents wait for a short quiet time (a DAW
    /// adds the sources one after the other, so eight requests are one round, not eight),
    /// then one round runs over the document: ALL its tracks are analysed together.
    /// Removals, restores and closes of a document run on this thread in the order they
    /// arrive, so they never overlap a round. Returns when the channel is closed or on
    /// `Msg::Quit`.
    fn worker_loop(&'static self, rx: &Receiver<Msg>, st: &mut WorkerState) {
        loop {
            // a request that waits for audio has a deadline: the wait for a message ends then
            // (a document that is ready now, for example one with a late source, runs first)
            self.poll_evidence();
            self.run_due_retries(st);
            let got = if !ready_documents(st).is_empty() {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            } else {
                match [wait_left(&st.requested), retry_left(st)].into_iter().flatten().min() {
                    Some(left) => rx.recv_timeout(left.min(std::time::Duration::from_secs(1))),
                    // the wake of one second lets the worker write the evidence rows of the audio thread
                    None => rx.recv_timeout(std::time::Duration::from_secs(1)),
                }
            };
            match got {
                Ok(msg) => {
                    if self.absorb(msg, st) {
                        return;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let mut settled = false;
            loop {
                while let Ok(msg) = rx.try_recv() {
                    if self.absorb(msg, st) {
                        return;
                    }
                }
                let ready = ready_documents(st);
                if ready.is_empty() {
                    break;
                }
                if !settled {
                    if self.settle(rx, st) {
                        return;
                    }
                    settled = true;
                    continue;
                }
                for (doc, list) in ready {
                    st.requested.retain(|s| !Arc::ptr_eq(&s.doc, &doc));
                    let reason = st
                        .stale
                        .iter()
                        .position(|(d, _)| Arc::ptr_eq(d, &doc))
                        .map(|i| st.stale.remove(i).1);
                    let targets = keep_needing(list);
                    if doc.closing.load(Ordering::SeqCst) || (targets.is_empty() && reason.is_none()) {
                        continue; // nothing changed: no round
                    }
                    st.current = targets.clone();
                    test_panic("worker");
                    let why = if targets.is_empty() {
                        reason.unwrap_or("change")
                    } else {
                        "request"
                    };
                    // a source that needs analysis starts a round even when the service sees no
                    // change (a stale track after a restore: its snapshot did not change)
                    let force = round_forced(&targets);
                    // S2: a job of the page runs: the round goes back to the queue (a timer
                    // brings it again) and the worker serves the other documents
                    let since = *st
                        .deferred_since
                        .entry(doc.id())
                        .or_insert_with(std::time::Instant::now);
                    if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("no-page-wait")
                        && doc.page.job_running()
                        && since.elapsed() < std::time::Duration::from_secs(600)
                    {
                        for t in &targets {
                            t.life.deferred.store(true, Ordering::SeqCst); // #593: Retry is refused while the round waits
                        }
                        st.job_waited.insert(doc.id());
                        self.pace().reset();
                        defer_msg(Msg::Defer {
                            doc: doc.clone(),
                            targets: targets.clone(),
                            reason: why,
                            since,
                        });
                        st.current.clear();
                        continue;
                    }
                    if st.job_waited.remove(&doc.id()) {
                        // #605: trigger 2, the round waited for a job of the page and none runs any more (a wait for
                        // another reason, a 409 of the round, is no such trigger: it would try every 100 ms)
                        self.late_repair(&doc);
                    }
                    let allow = since.elapsed() < std::time::Duration::from_secs(600)
                        && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("no-page-wait");
                    self.pace().round_start(targets.len());
                    let busy = self.run_job(&doc, &targets, why, force, allow, st.quiet);
                    self.pace().round_done(std::time::Instant::now());
                    if busy {
                        self.pace().reset();
                        // R4: the 409 after the short retry goes back to the queue like a job of the page
                        for t in &targets {
                            t.life.deferred.store(true, Ordering::SeqCst); // #593
                        }
                        defer_msg(Msg::Defer {
                            doc: doc.clone(),
                            targets: targets.clone(),
                            reason: why,
                            since,
                        });
                        st.current.clear();
                        continue;
                    }
                    st.deferred_since.remove(&doc.id());
                    st.current.clear();
                    for t in &targets {
                        t.life.retry_only.store(false, Ordering::SeqCst); // the round of the Retry ran (or failed): the next one is a normal round
                        t.life.deferred.store(false, Ordering::SeqCst);
                    }
                    self.plan_retry(&doc, st);
                    self.late_repair(&doc); // #605: trigger 1, a round of the document ended
                }
                settled = false;
            }
        }
    }

    /// Wait until no message came for the quiet time of [`pace`] (at most [`SETTLE_MAX`] in all).
    /// The quiet time is asked again after every message, so a burst makes it long at once.
    /// True when the worker must end (the channel is closed, or `Msg::Quit` came).
    fn settle(&'static self, rx: &Receiver<Msg>, st: &mut WorkerState) -> bool {
        // the fault run: no settle time, every request starts a round of its own
        st.quiet = std::time::Duration::ZERO;
        if crate::test_switch("DS_ARA_SETTLE_FAULT").as_deref() == Ok("none") {
            return false;
        }
        let deadline = std::time::Instant::now() + SETTLE_MAX;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return false;
            }
            st.quiet = self.pace().quiet(st.requested.len());
            // the fault run of doc-serial: a serial requester waits the default too
            if crate::test_switch("DS_ARA_PACE_FAULT").as_deref() == Ok("long") {
                st.quiet = pace::QUIET;
            }
            match rx.recv_timeout(st.quiet.min(left)) {
                Ok(msg) => {
                    if self.absorb(msg, st) {
                        return true;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return false,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return true,
            }
        }
    }

    /// F6 (#582): the audio of a RESTORED source was read. The project record of its track was written at the
    /// restore, when the cache file did not exist, so it holds no file identity and the service calls the track
    /// offline (changed) for ever. Same content: the record is pointed at the new file, no round runs, the hits and
    /// settings stay. Other or unknown content: the source is stale, a round analyses it and points the record first.
    /// The mark `repair` is cleared only when the track answers `ok`. Busy (409) and not-yet cases are tried again
    /// by the caller; a permanent error logs one row and stops. (`DS_ARA_RESTORE_FAULT=no-repair`: the old
    /// behaviour, nothing happens.)
    fn repair_restored(&self, s: &Arc<SourceState>) -> Repair {
        if !s.repair.load(Ordering::SeqCst)
            || s.removed.load(Ordering::SeqCst)
            || s.doc.closing.load(Ordering::SeqCst)
            || crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("no-repair")
        {
            return Repair::Skip;
        }
        let name = s.props().name;
        let verdict = s.audio_verdict();
        if verdict != Verdict::Same || s.stale.load(Ordering::SeqCst) {
            s.repair.store(false, Ordering::SeqCst);
            s.stale.store(true, Ordering::SeqCst);
            s.analysis_failed.store(true, Ordering::SeqCst);
            self.log(
                json!({"event": "restore_audio", "doc": s.doc.id(), "name": name, "same": false,
                    "verdict": format!("{verdict:?}")})
                .to_string(),
            );
            return Repair::Stale;
        }
        // only the path: a snapshot would also take the mark of a rename that a round has still to see
        let Some(wav) = s.wav.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            if s.repair_tries.load(Ordering::SeqCst) == 0 {
                self.log(
                    json!({"event": "track_repair_wait", "doc": s.doc.id(), "name": name, "why": "no audio file yet"})
                        .to_string(),
                );
            }
            return Repair::Wait;
        };
        let outcome = guard("track repair", Err("the track repair panicked".to_string()), || {
            // #586: one try per call of the service: this runs on the worker with the service lock held, so it never
            // sleeps there; a busy service (409) is planned again by `repair_and_retry`, 100 ms later
            let mut svc = s.doc.lock_svc();
            svc.repoint_once(&[(s.seq, wav.clone())])
        });
        match outcome {
            Ok(rows) if !rows.is_empty() && rows.iter().all(|r| r.after == "ok") => {
                s.repair.store(false, Ordering::SeqCst);
                self.log(
                    json!({"event": "track_repair", "doc": s.doc.id(), "name": name, "same": true,
                        "tracks": rows.iter().map(|r| json!({
                            "track": r.track, "before": r.before, "after": r.after, "repointed": r.repointed,
                            "events_json": r.events_json, "role": r.role, "note": r.note,
                        })).collect::<Vec<_>>()})
                    .to_string(),
                );
                if rows.iter().any(|r| r.repointed) {
                    // the page holds the track as offline: it reads the project again
                    s.doc.announce_reload(&[]);
                }
                self.write_out();
                // #630: the archive holds no candidates: they are made again from the audio, the hits stay
                defer_msg(Msg::Candidates {
                    doc: s.doc.clone(),
                    tries: 0,
                });
                // #797: the audio of a track that took the role of its label is here now: the round that finds its hits again
                if s.doc.role_owed.load(Ordering::SeqCst) {
                    let _ = send(session(), Msg::Touch(s.doc.clone()));
                }
                Repair::Done
            }
            // no row (the restore has not reached the service, no such track, no file) or a track that is not ok
            Ok(rows) => {
                if s.repair_tries.load(Ordering::SeqCst) == 0 {
                    self.log(
                        json!({"event": "track_repair_wait", "doc": s.doc.id(), "name": name,
                            "why": if rows.is_empty() { "no track in the project yet" } else { "the track is not ok yet" }})
                        .to_string(),
                    );
                }
                Repair::Wait
            }
            Err(e) if e.starts_with("409") => Repair::Busy,
            Err(e) => {
                self.log(
                    json!({"event": "track_repair_failed", "doc": s.doc.id(), "name": name, "error": e}).to_string(),
                );
                self.write_out();
                Repair::Stop
            }
        }
    }

    /// Run [`Self::repair_restored`] and plan the retry it asks for (every 100 ms; a wait for the restore ends after
    /// 10 s, a busy service after 10 s as well, each with its own count). Rows are written once, not on every try.
    fn repair_and_retry(&self, s: &Arc<SourceState>) {
        let r = self.repair_restored(s);
        match repair_plan(r, &s.repair_tries, &s.repair_busy) {
            RepairPlan::Again => defer_msg(Msg::Ready(s.clone())),
            RepairPlan::GiveUp(why) => {
                // ONE row: the plan names this once; later reads try once and plan nothing
                self.log(
                    json!({"event": "track_repair_failed", "doc": s.doc.id(), "name": s.props().name,
                        "error": "gave up", "why": why})
                    .to_string(),
                );
                self.write_out();
                if why == "busy" {
                    s.repair_late.store(true, Ordering::SeqCst); // #605: one late try at the next real trigger
                }
            }
            RepairPlan::Nothing => {
                // a read after the limit that finds the service busy again: the late try stays owed
                if r == Repair::Busy {
                    s.repair_late.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    /// #605: the LATE TRY of the repair. After the busy limit (about 10 s) a restored track stayed offline until a
    /// later read or a press of Retry. Now the worker makes ONE more try per real trigger, for each source of the
    /// document that owes one: (1) a round of the document ended (the loop of the worker, after the round), (2) the wait
    /// for a job of the page ended (a round or a removal of the document that was deferred finds no job running any
    /// more). No timer, no loop: a try that is busy again waits for the next trigger and writes at most ONE more row.
    /// A source that owes nothing (online, removed, or no repair mark) costs no call of the service. It runs on the
    /// worker and calls the service with one try, so nothing sleeps with the lock held and the main thread and the
    /// audio thread are not touched. (`DS_ARA_RESTORE_FAULT=no-late-try`: the old behaviour, no late try.)
    fn late_repair(&self, doc: &Arc<DocShared>) {
        if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("no-late-try")
            || doc.closing.load(Ordering::SeqCst)
        {
            return;
        }
        let members: Vec<Arc<SourceState>> = doc
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        for s in members.iter().filter(|s| !s.removed.load(Ordering::SeqCst)) {
            if !s.repair.load(Ordering::SeqCst) || !s.repair_late.swap(false, Ordering::SeqCst) {
                continue;
            }
            // the late try writes no wait row of its own: the give-up row was the one
            let _ = s
                .repair_tries
                .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
            match self.repair_restored(s) {
                Repair::Busy => {
                    s.repair_late.store(true, Ordering::SeqCst);
                    if !s.repair_late_row.swap(true, Ordering::SeqCst) {
                        self.log(
                            json!({"event": "track_repair_failed", "doc": s.doc.id(), "name": s.props().name,
                                "error": "gave up", "why": "busy", "late": true})
                            .to_string(),
                        );
                        self.write_out();
                    }
                }
                Repair::Wait => s.repair_late.store(true, Ordering::SeqCst),
                Repair::Done => {
                    self.log(
                        json!({"event": "track_repair_late", "doc": s.doc.id(), "name": s.props().name}).to_string(),
                    );
                    doc.states_changed();
                }
                _ => {}
            }
        }
    }

    /// Queue a source that needs analysis and is not queued (and no round works on it) yet.
    fn want(&self, s: &Arc<SourceState>, st: &mut WorkerState) {
        // the fault run `DS_ARA_ROUND_FAULT=read-again`: the read of a source that has its
        // result (one restored from an archive) starts a round of the document all the same
        if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("read-again")
            && !self.fault
            && !s.removed.load(Ordering::SeqCst)
            && !needs_analysis(s)
            && !st.stale.iter().any(|(d, _)| Arc::ptr_eq(d, &s.doc))
        {
            st.stale.push((s.doc.clone(), "removal"));
            return;
        }
        if self.fault
            || !needs_analysis(s)
            || s.doc.closing.load(Ordering::SeqCst)
            || st.requested.iter().any(|r| Arc::ptr_eq(r, s))
            || st.current.iter().any(|r| Arc::ptr_eq(r, s))
        {
            return;
        }
        // a new source, new audio: the count of retries starts again
        st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &s.doc));
        s.requested.store(true, Ordering::SeqCst);
        *s.requested_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
        st.requested.push(s.clone());
    }

    /// After a round: plan a retry when a source of the document is left with a failed analysis.
    fn plan_retry(&self, doc: &Arc<DocShared>, st: &mut WorkerState) {
        self.plan_retry_inner(doc, st);
        // M1d4: while the worker tries again by itself, a failed round shows as analysing (it has not given up)
        // (the entry is cleared by any change of the document: the time then ends by itself, a few seconds after the due time)
        let until = st
            .retry
            .iter()
            .filter(|e| Arc::ptr_eq(&e.doc, doc) && !e.gave_up)
            .map(|e| {
                let left = e.due.map_or(0, |d| {
                    d.saturating_duration_since(std::time::Instant::now()).as_millis() as u64
                });
                now1() + left + 3000
            })
            .max()
            .unwrap_or(0);
        doc.auto_retry.store(until, Ordering::SeqCst);
        doc.states_changed();
    }

    fn plan_retry_inner(&self, doc: &Arc<DocShared>, st: &mut WorkerState) {
        if self.fault
            || crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("no-retry")
            || doc.closing.load(Ordering::SeqCst)
        {
            return;
        }
        let failed_left = doc
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).any(|s| retryable(&s)))
            .unwrap_or(false);
        let at = st.retry.iter().position(|e| Arc::ptr_eq(&e.doc, doc));
        if !failed_left {
            if let Some(i) = at {
                st.retry.remove(i);
            }
            return;
        }
        let now = std::time::Instant::now();
        match at {
            None => st.retry.push(RetryEntry {
                doc: doc.clone(),
                tries: 1,
                due: Some(now + retry_base()),
                gave_up: false,
            }),
            Some(i) => {
                let e = &mut st.retry[i];
                if e.gave_up {
                    return;
                }
                if e.tries >= RETRY_MAX && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("retry-forever") {
                    e.gave_up = true;
                    e.due = None;
                    self.log(json!({"event": "retry_gave_up", "doc": doc.id(), "tries": e.tries}).to_string());
                    self.write_out();
                    return;
                }
                e.due = Some(now + retry_base().saturating_mul(2u32.pow(e.tries.min(6))));
                e.tries += 1;
            }
        }
    }

    /// Start the retries that are due: the failed sources go back to the queue.
    fn run_due_retries(&self, st: &mut WorkerState) {
        let now = std::time::Instant::now();
        let mut again: Vec<Arc<SourceState>> = Vec::new();
        for e in st.retry.iter_mut() {
            if e.due.is_some_and(|d| d <= now) {
                e.due = None;
                if e.doc.closing.load(Ordering::SeqCst) {
                    continue;
                }
                self.log(json!({"event": "retry", "doc": e.doc.id(), "try": e.tries}).to_string());
                if let Ok(m) = e.doc.members.lock() {
                    again.extend(m.iter().filter_map(std::sync::Weak::upgrade).filter(retryable));
                }
            }
        }
        for s in again {
            if !st.requested.iter().any(|r| Arc::ptr_eq(r, &s)) && !st.current.iter().any(|r| Arc::ptr_eq(r, &s)) {
                *s.requested_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
                st.requested.push(s);
            }
        }
    }

    /// Take one message. True for `Msg::Quit`.
    fn absorb(&'static self, msg: Msg, st: &mut WorkerState) -> bool {
        match msg {
            Msg::Request(s) => {
                // the fault run brings back the old way: a request for a complete source
                // starts a full round as well
                let always = crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("always");
                if s.removed.load(Ordering::SeqCst) || (!needs_analysis(&s) && !always) {
                    s.life.retry_at.store(0, Ordering::SeqCst); // M1d4: nothing to do: a press of Retry is over
                    s.life.retry_only.store(false, Ordering::SeqCst); // S4
                    s.doc.states_changed();
                    return false; // a source that is complete: nothing changed, no round
                }
                if always && !st.stale.iter().any(|(d, _)| Arc::ptr_eq(d, &s.doc)) {
                    st.stale.push((s.doc.clone(), "removal"));
                }
                st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &s.doc)); // a request tries at once, the count starts again
                if !st.requested.iter().any(|r| Arc::ptr_eq(r, &s)) {
                    *s.requested_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
                    st.requested.push(s);
                }
            }
            Msg::Failed(s, gen) => {
                // T3: a read that a content update cancelled belongs to an older generation: the
                // new read follows, nothing failed. (`DS_ARA_ROUND_FAULT=cancel-fails` counts it.)
                if gen != s.audio_gen.load(Ordering::SeqCst)
                    && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("cancel-fails")
                {
                    return false;
                }
                // The read of the NEW audio of a content update failed (state table in the design
                // note). With the samples access on and tries left, a retry is planned and the
                // source stays incomplete (something is still coming). Else it fails for good:
                // `analysis_failed` makes it complete for the host (the old hits stay), and the row
                // names it. `DS_ARA_ROUND_FAULT=no-read-retry`: no retry.
                if s.reanalyse.load(Ordering::SeqCst) && !s.removed.load(Ordering::SeqCst) {
                    let tries = s.read_tries.load(Ordering::SeqCst);
                    let retry = s.access.load(Ordering::SeqCst)
                        && tries < RETRY_MAX
                        && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("no-read-retry");
                    if retry {
                        s.read_tries.store(tries + 1, Ordering::SeqCst);
                        let wait = retry_base().saturating_mul(2u32.pow(tries.min(6)));
                        plan_read_retry(&s, std::time::Instant::now() + wait);
                    } else {
                        s.analysis_failed.store(true, Ordering::SeqCst);
                        tell_host_of_failure(&s);
                    }
                    self.log(
                        json!({"event": "source_read_failed", "name": s.props().name, "tries": tries, "retry": retry})
                            .to_string(),
                    );
                    self.write_out();
                    if !retry {
                        set_fail(&s, firstopen::Fail::Read);
                    }
                } else if !s.removed.load(Ordering::SeqCst) {
                    // #586 (`DS_ARA_RESTORE_FAULT=fail-clears-mark`: the failed read of a restored track gives up its repair, so the
                    // next good read repairs nothing): the mark stays, the next good read points the record at the new file
                    if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("fail-clears-mark") {
                        s.repair.store(false, Ordering::SeqCst);
                    }
                    set_fail(&s, firstopen::Fail::Read); // M1d4: the first read failed: the page says so (the round marks it later)
                                                         // #805: a host that never turns the access off and on (Logic) would leave this track offline for ever: the
                                                         // plugin tries the read again by itself (the same tries and waits as a read of new audio)
                    let tries = s.read_tries.load(Ordering::SeqCst);
                    if s.access.load(Ordering::SeqCst)
                        && tries < RETRY_MAX
                        && !has_wav(&s)
                        && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("no-read-retry")
                    {
                        s.read_tries.store(tries + 1, Ordering::SeqCst);
                        plan_read_retry(
                            &s,
                            std::time::Instant::now() + retry_base().saturating_mul(2u32.pow(tries.min(6))),
                        );
                    }
                }
                s.doc.states_changed();
            }
            Msg::Reading(s) => {
                // M1b4: the host reads the audio of a source and may never ask for its analysis
                // (LUNA). The plugin takes the source as wanted when it has no result, so one
                // round covers all the sources whose audio is on the way (the deadline of
                // `audio_deadline` holds). A later request for it finds it queued or done.
                // `DS_ARA_ROUND_FAULT=request-only` brings back the old way (a round only on
                // a request); `ready-only` queues a source only when its audio is here, so
                // sources that arrive one after the other get a round each.
                let fault = crate::test_switch("DS_ARA_ROUND_FAULT").unwrap_or_default();
                if fault != "request-only" && fault != "ready-only" && fault != "no-late-round" {
                    self.want(&s, st);
                }
                clear_read_fail(&s); // M1d4: the audio is on its way: an old failure of the read is over
                s.doc.states_changed();
            }
            Msg::Ready(s) => {
                clear_read_fail(&s); // M1d4
                s.life.ready_at.store(now1(), Ordering::SeqCst);
                self.repair_and_retry(&s);
                // The audio of a source that has no result is here now. That is a source the
                // host never asked for (M1b4), or one that has no result after a late audio, a
                // failed round or a stale track after a restore: a round takes it, the host
                // need not ask again. A restored source with a result is not queued.
                // (`DS_ARA_ROUND_FAULT=no-late-round` brings back the first version: nothing
                // happens; `request-only`: only a source whose analysis failed is queued.)
                let fault = crate::test_switch("DS_ARA_ROUND_FAULT").unwrap_or_default();
                if fault != "no-late-round" {
                    if fault == "request-only" {
                        if s.analysis_failed.load(Ordering::SeqCst) {
                            self.want(&s, st);
                        }
                    } else {
                        self.want(&s, st);
                    }
                }
                s.doc.states_changed();
            }
            Msg::Remove {
                src,
                sources_left,
                tries,
            } => {
                st.requested.retain(|r| !Arc::ptr_eq(r, &src));
                st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &src.doc));
                let busy_fault = crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("no-page-wait");
                // M3: a job of the page blocks the removal of a track (the app answers 409). The
                // worker does not wait for it: the removal comes back to the queue, the events
                // of the document stay as they are, and other documents are served meanwhile.
                if !busy_fault && tries < DEFER_MAX_TRIES && src.doc.page.job_running() {
                    defer_msg(Msg::Remove {
                        src,
                        sources_left,
                        tries: tries + 1,
                    });
                    return false;
                }
                if let Err(e) = self.remove_track(&src, sources_left) {
                    if !busy_fault && tries < DEFER_MAX_TRIES && !src.doc.closing.load(Ordering::SeqCst) {
                        self.log(json!({"event": "source_destroy_retry", "doc": src.doc.id(), "error": e}).to_string());
                        defer_msg(Msg::Remove {
                            src,
                            sources_left,
                            tries: tries + 1,
                        });
                        return false;
                    }
                }
                // R4: the files of a destroyed source go (its current WAV and the old generations)
                if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("keep-wavs") {
                    let mut files: Vec<PathBuf> =
                        std::mem::take(&mut *src.old_wavs.lock().unwrap_or_else(|e| e.into_inner()));
                    files.extend(src.wav.lock().unwrap_or_else(|e| e.into_inner()).clone());
                    for f in files {
                        let _ = std::fs::remove_file(f);
                    }
                }
                // the tracks that are left are analysed together again
                if !src.doc.closing.load(Ordering::SeqCst)
                    && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("new-only")
                {
                    // a removal outranks a change that came before it (the host destroys the
                    // regions of a source before the source)
                    match st.stale.iter_mut().find(|(d, _)| Arc::ptr_eq(d, &src.doc)) {
                        Some(entry) => entry.1 = "removal",
                        None => st.stale.push((src.doc.clone(), "removal")),
                    }
                }
            }
            Msg::Defer {
                doc,
                targets,
                reason,
                since,
            } => {
                if doc.closing.load(Ordering::SeqCst) {
                    for s in &targets {
                        s.life.deferred.store(false, Ordering::SeqCst);
                    }
                    return false;
                }
                // back in the queue: the sources ask again, a round without sources is a stale mark
                requeue_deferred(&mut st.requested, targets);
                if !st.stale.iter().any(|(d, _)| Arc::ptr_eq(d, &doc)) {
                    st.stale.push((doc.clone(), reason));
                }
                st.deferred_since.insert(doc.id(), since);
            }
            Msg::Touch(doc) => {
                st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &doc));
                if !doc.closing.load(Ordering::SeqCst) && !st.stale.iter().any(|(d, _)| Arc::ptr_eq(d, &doc)) {
                    st.stale.push((doc, "change"));
                }
            }
            Msg::PageSync(doc) => {
                st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &doc));
                self.page_sync(&doc);
            }
            Msg::Candidates { doc, tries } => self.make_candidates(&doc, tries),
            Msg::Restore {
                doc,
                id,
                old,
                tracks,
                fixes,
                merge,
                tries,
            } => {
                st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &doc));
                self.restore_project(&doc, id, old, (tracks, fixes), merge, tries);
                // a source that was queued by its read before the restore and has its result now
                // (S3: access, then restore) leaves the queue: it is not analysed
                drop_done(st, &doc);
            }
            Msg::Close { doc, ack } => {
                st.retry.retain(|e| !Arc::ptr_eq(&e.doc, &doc));
                st.requested.retain(|r| !Arc::ptr_eq(&r.doc, &doc));
                st.stale.retain(|(d, _)| !Arc::ptr_eq(d, &doc));
                self.close_document(&doc);
                let _ = ack.send(());
            }
            Msg::Quit => return true,
        }
        false
    }

    /// One analysis round of a document over `targets` (the sources that asked; none after a
    /// removal or a change), then the report rows. Every track of the project whose audio is
    /// here is analysed, with a fresh snapshot of every source (so a change of the regions or
    /// of the properties of an earlier source is seen). `force` runs the round even when
    /// nothing changed (the fault run of the check).
    fn run_job(
        &'static self,
        doc: &Arc<DocShared>,
        targets: &[Arc<SourceState>],
        reason: &'static str,
        force: bool,
        allow_defer: bool,
        quiet: std::time::Duration,
    ) -> bool {
        // a target whose read failed has no audio: its analysis ended without a result (the
        // host does not wait for it; a new request reads it again)
        let (usable, unread): (Vec<_>, Vec<_>) = targets.iter().cloned().partition(has_wav);
        // a source whose audio never came (the deadline passed, see `audio_deadline`) is left
        // out of the round and named: the result is partial
        let mut late_names: Vec<String> = Vec::new();
        for s in &unread {
            // U2: a source that waits for new audio (a read runs, or a retry is planned) is left out of
            // this round and keeps its old result: it is neither failed nor late
            if waits_for_new_audio(s) {
                continue;
            }
            fail_analysis(s);
            set_fail(
                s,
                if s.failed.load(Ordering::SeqCst) {
                    firstopen::Fail::Read
                } else {
                    firstopen::Fail::Late
                },
            );
            if !s.failed.load(Ordering::SeqCst) {
                late_names.push(s.props().name);
                self.log(json!({"event": "source_late", "name": s.props().name}).to_string());
            }
        }
        let members: Vec<Arc<SourceState>> = doc
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let snaps: Vec<service::SourceSnapshot> =
            members.iter().filter(|s| takes_part(s)).map(|s| s.snapshot()).collect();
        // M1d4: the sources of this round show as analysing until it ends, whatever way it ends
        let retry_round = !targets.is_empty() && targets.iter().all(|t| t.life.retry_only.load(Ordering::SeqCst));
        let _in_round = RoundFlag::set(members.iter().filter(|s| takes_part(s)).cloned().collect(), retry_round);
        let id_before = doc.id();
        self.log(
            json!({"event": "round_start", "doc": id_before, "reason": reason, "tracks": snaps.len(), "quiet_ms": quiet.as_millis() as u64, "unix_ns": now_ns().to_string()})
                .to_string(),
        );
        self.write_out();
        let snap_gens: HashMap<usize, (u64, bool)> = snaps.iter().map(|x| (x.seq, (x.audio_gen, x.ready))).collect();
        let snap_counts: HashMap<usize, i64> = snaps.iter().map(|x| (x.seq, x.sample_count)).collect();
        let snap_regions: Vec<(usize, Vec<service::RegionRec>, f64)> = snaps
            .iter()
            .map(|x| (x.seq, x.regions.clone(), x.sample_rate))
            .collect();
        // #577 (Q4, S7, S8): the values the document holds for a source that has no track in the project yet: the entries of the restore, and the
        // settings of a source whose track record was lost in a round. The service uses an entry only for a NEW source and drops the others.
        let kept: HashMap<usize, serde_json::Map<String, Value>> = {
            let live: Vec<(usize, Option<String>)> = members
                .iter()
                .filter(|s| !s.removed.load(Ordering::SeqCst))
                .map(|s| (s.seq, s.track.lock().ok().and_then(|t| t.clone())))
                .collect();
            let part: Vec<usize> = snaps.iter().map(|x| x.seq).collect();
            let mut m = doc.kept_seq.lock().unwrap_or_else(|e| e.into_inner());
            let st = doc.settings.lock().unwrap_or_else(|e| e.into_inner());
            kept_for_round(&mut m, &live, &part, &st)
        };
        let worker_doc = doc.clone();
        // M1d4: a round that is only the Retry of failed tracks analyses only those tracks
        let only: Option<Vec<usize>> = (!targets.is_empty()
            && targets.iter().all(|t| t.life.retry_only.load(Ordering::SeqCst)))
        .then(|| targets.iter().map(|t| t.seq).collect());
        // #678: a source whose hits are not those of an analysis of its audio of now (other audio after a restore, a round
        // that ended with an error) has no deletes to keep: this round is its new analysis
        let new_audio: Vec<usize> = members
            .iter()
            .filter(|s| s.stale.load(Ordering::SeqCst))
            .map(|s| s.seq)
            .collect();
        let outcome = guard("service job", Err("the service job panicked".to_string()), move || {
            let mut svc = worker_doc.lock_svc();
            svc.keep_settings(kept);
            svc.only_sources(only);
            svc.new_audio_sources(new_audio);
            let result = svc.analyse(&snaps, force)?;
            Ok((result, svc.id().to_string(), svc.folder(), svc.home()))
        });
        let (result, id, folder, home) = match outcome {
            Ok(r) => r,
            Err(e) if allow_defer && e.starts_with("409") => {
                // R4: a job of the page started after the check: the round goes back to the queue
                self.log(json!({"event": "round_deferred", "doc": id_before, "reason": e}).to_string());
                self.write_out();
                return true;
            }
            Err(e) => {
                // the round ended without a result: the sources of the round are complete
                // for the host (it must not wait for ever) and are tried again at the next
                // request; their tracks stay (a source is one track for its life)
                for s in &usable {
                    fail_analysis(s);
                    set_fail(s, firstopen::Fail::Round);
                }
                let outcome = if e.contains("cancelled") { "cancelled" } else { "failed" };
                self.log(
                    json!({"event": "round_end", "doc": id_before, "outcome": outcome, "unix_ns": now_ns().to_string()})
                        .to_string(),
                );
                self.log(json!({"event": "job_failed", "doc": id_before, "error": e}).to_string());
                self.write_out();
                return false;
            }
        };
        if let Some(e) = &result.repair_error {
            self.log(json!({"event": "track_repair_failed", "doc": id, "error": e, "in_round": true}).to_string());
        }
        if !result.ran {
            self.log(
                json!({"event": "round_end", "doc": id, "outcome": "idle", "unix_ns": now_ns().to_string()})
                    .to_string(),
            );
            self.write_out();
            return false; // nothing had changed
        }
        doc.region_gen.fetch_add(1, Ordering::SeqCst);
        doc.wake_prep();
        if !result.partial() {
            doc.role_owed.store(false, Ordering::SeqCst); // #797: the round had every audio: the hits are found again
        }
        if let Ok(mut rr) = doc.round_regions.lock() {
            // the regions of the snapshots the notes were made with (R6), not of the live ones
            for (seq, r) in &result.regions {
                rr.insert(*seq, r.clone());
            }
        }
        if let Ok(mut rs) = doc.round_samples.lock() {
            rs.extend(snap_counts.iter().map(|(k, v)| (*k, *v)));
        }
        let seq_of = |name: &str| result.tracks.iter().find(|(n, _)| n == name).map(|(_, s)| *s);
        let by_seq = |seq: usize| members.iter().find(|s| s.seq == seq);
        // a track the service could not analyse, and a target that was left out (its audio
        // is not the file the reader wrote): the source has no result. It is complete for
        // the host (no wait for ever) and has no notes; a new request tries again.
        let mut failed_seqs: Vec<usize> = result.errors.iter().filter_map(|(n, _)| seq_of(n)).collect();
        for (n, _) in &result.skipped {
            if let Some(seq) = seq_of(n) {
                if usable.iter().any(|u| u.seq == seq) {
                    failed_seqs.push(seq);
                }
            }
        }
        // F5 (#572): a round PUBLISHES in one step. The notes, the track names and the completeness of its
        // sources become visible to the host (it asks `isAudioSourceContentAnalysisIncomplete` and stores the
        // archive at any time), and the events and the settings of the document are set with them. The two
        // locks that a store takes (events, then settings) are held from the first source to the last
        // assignment, so a store sees the document before the round or after it, never the notes of the
        // round with the events of the round before (an archive with all notes and no hit: the restore
        // showed no track and no event). The read of the settings (a service call) is made before: it takes
        // no lock of the document. `DS_ARA_ROUND_FAULT=events-late` brings back the old order: the events
        // came after the notes, with no lock held between; `publish-delay` widens the window in both orders.
        let events_late = crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("events-late");
        let publish_delay = crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("publish-delay") || events_late;
        let fresh_settings = match (doc.page.service(), doc.page.sid()) {
            (Some(svc), Some(sid)) => {
                let mut names = doc.live_track_names();
                names.extend(result.tracks.iter().map(|(n, _)| n.clone()));
                names.sort();
                names.dedup();
                doc.read_settings_for(&svc, &sid, &names)
            }
            _ => None,
        };
        // #577 (S10): the export settings follow the service at each round too (the scenario `export-last:<json>` of the check sets them
        // through the same call as the page, so the store stage proves the store direction)
        // #568: so do the document data (the scenario `doc-data:<json>` sets the markers, the row heights and the tempo map
        // through the same calls the page makes, together with the export settings)
        let export_before = doc.export.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // #568: what the document held when the service was read, so the apply after the round
        // overwrites only a copy that is still the one the read saw
        let markers_before = doc.markers.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let rows_before = doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let tempo_before = doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // #568 S2: the scenarios that set the data as the page does run BEFORE the read, so this round publishes them
        if let (Some(svc), Some(sid)) = (doc.page.service(), doc.page.sid()) {
            if let Some(args) = crate::test_switch("DS_ARA_SCENARIO").ok().and_then(|v| {
                v.strip_prefix("export-last:")
                    .and_then(|j| serde_json::from_str::<Value>(j).ok())
            }) {
                let mut a = args;
                a["sid"] = Value::from(sid.clone());
                let _ = svc.export_last_set(&sid, &a);
            }
            if let Some(args) = crate::test_switch("DS_ARA_SCENARIO").ok().and_then(|v| {
                v.strip_prefix("doc-data:")
                    .and_then(|j| serde_json::from_str::<Value>(j).ok())
            }) {
                if let Some(list) = args.get("markers").and_then(Value::as_array) {
                    let _ = svc.markers_set(&sid, list);
                }
                if let Some(rows) = args.get("row_heights") {
                    let _ = svc.row_heights_set(&sid, rows);
                }
                if let Some(map) = args.get("tempo_map") {
                    let _ = svc.tempo_map_set(&sid, map);
                }
                if let Some(e) = args.get("export") {
                    let mut a = e.clone();
                    a["sid"] = Value::from(sid.clone());
                    let _ = svc.export_last_set(&sid, &a);
                }
            }
        }
        // #568 B1: while a restore is pending (the copies are set, the apply of the worker is
        // not done), the read is skipped: the service still holds the values of before, and the
        // merge would overwrite the copies with them. The check is made before the read — a
        // read that happens after the worker lowered the count saw the applied values. The
        // count is raised before the first copy of the restore is written (P1). (Fault
        // `pending-off`: the old way — the publication merges while the apply is pending.)
        let pending = crate::test_switch("DS_ARA_DOC_FAULT").as_deref() != Ok("pending-off")
            && doc_pending_is(&doc.restore_pending);
        let (fresh_markers, fresh_rows, fresh_tempo) = match (doc.page.service(), doc.page.sid()) {
            (Some(svc), Some(sid)) if !pending => read_doc_data(&svc, &sid),
            _ => (None, None, None),
        };
        let fresh_export = match (doc.page.service(), doc.page.sid()) {
            (Some(svc), Some(sid)) => read_export(&svc, &sid),
            _ => None,
        };
        // #959: from here the host can see the result, so a request that comes now is one that waited
        self.pace().round_done(std::time::Instant::now());
        let mut published = if events_late {
            None
        } else {
            Some((
                doc.events.lock().unwrap_or_else(|e| e.into_inner()),
                doc.settings.lock().unwrap_or_else(|e| e.into_inner()),
            ))
        };
        let mut changed: Vec<String> = Vec::new();
        let mut audio_changed: Vec<String> = Vec::new(); // M1d1: tracks whose changed audio this round analysed again
        let mut old_files: Vec<PathBuf> = Vec::new();
        // #693: a source whose restore is queued keeps what the host's call set (its notes, its hits, its settings and its
        // track): the restore writes its track after this round, and a publication now would put the analysis of the round
        // over the stored state. (Fault `ignore-round`: the way before.)
        let owed = |s: &Arc<SourceState>| {
            s.restore_owed.load(Ordering::SeqCst)
                && crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() != Ok("ignore-round")
        };
        let owed_tracks: Vec<String> = members
            .iter()
            .filter(|s| owed(s))
            .filter_map(|s| s.track.lock().ok().and_then(|t| t.clone()))
            .collect();
        for (seq, notes) in &result.notes {
            let Some(s) = by_seq(*seq) else { continue };
            if owed(s) {
                continue;
            }
            let was_complete = s.has_events.load(Ordering::SeqCst);
            let was_failed = s.analysis_failed.load(Ordering::SeqCst);
            let failed = failed_seqs.contains(seq);
            // a failed track that had events keeps them and their notes as STALE (the `job`
            // row says so); one that had none has none
            let stale = failed && result.stale.iter().any(|n| seq_of(n) == Some(*seq));
            let notes = notes.clone();
            let differs = s.notes.lock().map(|n| *n != notes).unwrap_or(false);
            if let Ok(mut n) = s.notes.lock() {
                *n = notes;
            }
            // #678: the detected list follows the round inside the publication, like the notes (a store sees both or neither)
            *s.detected.lock().unwrap_or_else(|e| e.into_inner()) = result.detected.get(seq).cloned();
            if let (Ok(mut t), Some(name)) = (s.track.lock(), result.tracks.iter().find(|(_, q)| q == seq)) {
                *t = Some(name.0.clone());
            }
            let mut shown_again = false;
            if failed {
                if !stale {
                    s.has_events.store(false, Ordering::SeqCst);
                }
                s.stale.store(stale, Ordering::SeqCst);
                s.analysis_failed.store(true, Ordering::SeqCst);
                set_fail(s, firstopen::Fail::Round);
            } else if result
                .analysed
                .iter()
                .chain(&result.reused)
                .any(|n| seq_of(n) == Some(*seq))
            {
                // R1: only a round that really analysed the audio of the live generation ends the
                // new analysis: a snapshot that was not ready was analysed on the OLD audio (the
                // service keeps the old snapshot), the new read has still to come or has failed
                // for good. Then the state of the source does not change (T1: `analysis_failed`
                // stays, so a source that failed for good stays complete-and-failed, not
                // incomplete for ever). `clear-stale` and `clear-failed` bring back the two
                // first versions.
                let live = s.audio_gen.load(Ordering::SeqCst);
                let fresh = snap_gens.get(seq).is_some_and(|(g, ready)| *g == live && *ready);
                let fault = crate::test_switch("DS_ARA_ROUND_FAULT").unwrap_or_default();
                let old_audio = s.reanalyse.load(Ordering::SeqCst) && !fresh && fault != "clear-stale";
                if !old_audio || fault == "clear-failed" {
                    s.has_events.store(true, Ordering::SeqCst);
                    s.analysis_failed.store(false, Ordering::SeqCst);
                    s.stale.store(false, Ordering::SeqCst);
                    clear_after_success(s); // M1d4
                } else {
                    // M1: the round ended on the OLD audio: a press of Retry is over (the new read follows or has failed)
                    s.life.retry_at.store(0, Ordering::SeqCst);
                    s.life.retry_only.store(false, Ordering::SeqCst);
                }
                // #984: `reanalyse` alone does not say "the audio changed": a host can report a content change before the
                // first read. Only a source with a finished analysis (`was_complete`) has something to say.
                if fresh
                    && was_complete
                    && s.reanalyse.load(Ordering::SeqCst)
                    && crate::test_switch("DS_ARA_LEFTOVER_FAULT").as_deref() != Ok("no-audio-reason")
                {
                    if let Some(key) = s.track.lock().ok().and_then(|t| t.clone()) {
                        audio_changed.push(key);
                    }
                }
                if fresh {
                    shown_again = s.notes_rate.swap(0, Ordering::SeqCst) != 0;
                }
                if fresh || fault == "clear-stale" {
                    s.reanalyse.store(false, Ordering::SeqCst);
                    // T4: the track points to the new file now: the files of the older generations go
                    // (deleted after the locks of the publication are dropped: a store waits on them)
                    old_files.extend(std::mem::take(
                        &mut *s.old_wavs.lock().unwrap_or_else(|e| e.into_inner()),
                    ));
                }
            }
            // a complete source whose notes changed, or one that had no result and has one
            // now, is told to the host
            // #908: the first result is told whether the host asked for it or not (a host that asked waits for this
            // notice), and a failed first analysis too: the completion state is part of the content.
            // (`DS_ARA_CONTENT_FAULT=no-first-notice`: the way before, for a host that asked.)
            let first = !was_complete
                && !was_failed
                && (s.has_events.load(Ordering::SeqCst) || s.analysis_failed.load(Ordering::SeqCst))
                && crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() != Ok("no-first-notice");
            let on_old_audio = s.reanalyse.load(Ordering::SeqCst)
                && !snap_gens
                    .get(seq)
                    .is_some_and(|(g, ready)| *ready && *g == s.audio_gen.load(Ordering::SeqCst));
            let told = (was_complete && differs) || (was_failed && !failed && !on_old_audio) || first || shown_again;
            if told && !s.removed.load(Ordering::SeqCst) {
                if differs || !failed {
                    s.hits_changed.store(true, Ordering::SeqCst);
                }
                changed.push(s.props().name);
                if let Ok(mut p) = doc.pending.lock() {
                    if !p.iter().any(|x| Arc::ptr_eq(x, s)) {
                        p.push(s.clone());
                    }
                }
            }
            if publish_delay {
                std::thread::sleep(std::time::Duration::from_millis(if events_late { 100 } else { 200 }));
            }
        }
        // the events and the settings of the round are set in one step (R3c), still inside the publication (F5)
        let (mut ev, mut st) = published.take().unwrap_or_else(|| {
            (
                doc.events.lock().unwrap_or_else(|e| e.into_inner()),
                doc.settings.lock().unwrap_or_else(|e| e.into_inner()),
            )
        });
        let kept_events: Vec<(String, Value)> = owed_tracks
            .iter()
            .filter_map(|n| ev.get(n).map(|v| (n.clone(), v.clone())))
            .collect();
        let kept_settings: Vec<(String, Value)> = owed_tracks
            .iter()
            .filter_map(|n| st.get(n).map(|v| (n.clone(), v.clone())))
            .collect();
        // #692 (path 3): the page's lists of the tracks that this round changed are stale until it reads them again
        let list_changes: Vec<String> = result
            .events
            .iter()
            .filter(|(k, v)| ev.get(k.as_str()) != Some(*v))
            .map(|(k, _)| k.clone())
            .chain(ev.keys().filter(|k| !result.events.contains_key(k.as_str())).cloned())
            .collect();
        doc.page.mark_lists_changed(&list_changes);
        *ev = result.events.clone();
        doc.merge_settings_in(&mut st, fresh_settings);
        for (n, v) in kept_events {
            ev.insert(n, v);
        }
        for (n, v) in kept_settings {
            st.insert(n, v);
        }
        merge_export(
            &mut doc.export.lock().unwrap_or_else(|x| x.into_inner()),
            &export_before,
            fresh_export,
        );
        // #568: the document data are set with them, after the export (the order of the store) —
        // only from a read that succeeded, and only when nobody changed the copy since the read
        // (merge_doc_data), so a page edit inside the round is never clobbered. The refusals of
        // the restore ride along (B1): a field the restore refused keeps its copy until a read
        // answers something else than the value of the refusal (the user changed the field).
        // the fault `drop` (as in `record_page_edit`): the copies are emptied, so the stage `doc-archive-document-store-fault`
        // sees a store that holds none of the three also on the path of a round
        if crate::test_switch("DS_ARA_DOC_FAULT").as_deref() == Ok("drop") {
            *doc.markers.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
            *doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()) = serde_json::Map::new();
            *doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()) = None;
        } else {
            let mut refused = doc.doc_refused.lock().unwrap_or_else(|e| e.into_inner());
            merge_doc_data(
                &mut *doc.markers.lock().unwrap_or_else(|e| e.into_inner()),
                &markers_before,
                fresh_markers,
                &mut refused.markers,
            );
            merge_doc_data(
                &mut *doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()),
                &rows_before,
                fresh_rows,
                &mut refused.rows,
            );
            merge_doc_data(
                &mut *doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()),
                &tempo_before,
                fresh_tempo,
                &mut refused.tempo,
            );
        }
        // #697: a change of the document data that a read of the service brought (the page set it through the service) is
        // an edit of the page: a later restore leaves it alone. A restore's own apply is not one (`pending`).
        if !pending
            && (*doc.export.lock().unwrap_or_else(|e| e.into_inner()) != export_before
                || *doc.markers.lock().unwrap_or_else(|e| e.into_inner()) != markers_before
                || *doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()) != rows_before
                || *doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()) != tempo_before)
        {
            doc.data_edited.store(true, Ordering::SeqCst);
        }
        drop(st);
        drop(ev);
        for f in old_files {
            let _ = std::fs::remove_file(f);
        }
        if result.analysed.is_empty() && result.reused.is_empty() && usable.is_empty() && !result.regions_only {
            // a removal that left nothing to analyse (#840: a change of the clips alone is a round of its own)
            self.log(
                json!({"event": "round_end", "doc": id, "outcome": "idle", "unix_ns": now_ns().to_string()})
                    .to_string(),
            );
            self.write_out();
            return false;
        }
        let round = doc.rounds.fetch_add(1, Ordering::SeqCst) + 1;
        ROUNDS.fetch_add(1, Ordering::SeqCst);
        let counts: serde_json::Map<String, Value> = result
            .decode_counts
            .iter()
            .map(|(p, n)| (p.display().to_string(), json!(n)))
            .collect();
        // the events of every track of the project as the bytes the service gave: the
        // check compares them between rounds, between documents and with the reference
        let track_json: serde_json::Map<String, Value> = result
            .events
            .iter()
            .map(|(name, ev)| (name.clone(), json!(serde_json::to_string(ev).unwrap_or_default())))
            .collect();
        let skipped: Vec<Value> = result
            .skipped
            .iter()
            .map(|(t, why)| json!({"track": t, "why": why}))
            .collect();
        let errors: Vec<Value> = result
            .errors
            .iter()
            .map(|(t, e)| json!({"track": t, "error": e}))
            .collect();
        self.log(
            json!({
                "event": "round_end", "doc": id, "outcome": "done", "unix_ns": now_ns().to_string(),
            })
            .to_string(),
        );
        self.log(
            json!({
                "event": "job",
                "doc": id,
                "folder": folder.display().to_string(),
                "round": round,
                "reason": reason,
                "added": result.added,
                "role_audio": result.role_audio.iter().map(|(t, b, r)| json!({"track": t, "bytes": b, "role": r})).collect::<Vec<_>>(),
                "analysed": result.analysed,
                "reused": result.reused,
                "skipped": skipped,
                "errors": errors,
                "stale": result.stale,
                "late": late_names,
                "partial": result.partial() || !late_names.is_empty(),
                "changed_notes": changed,
                "audio_changed": audio_changed,
                "project_tracks": result.project_tracks,
                "earlier_changed": result.earlier_changed,
                // #678: per track, the detected hits the round removed again because the user had deleted them
                "deletes_kept": result.deletes_kept.iter().map(|(t, n)| (t.clone(), json!(n))).collect::<serde_json::Map<String, Value>>(),
                "decodes": result.decode_counts.values().sum::<usize>(),
                "service_home": home.display().to_string(),
                "events_json": service::events_line(&result.events),
                "track_json": track_json,
                // #845: the clip ranges (start, length in the source) of each track in this round: the hits of a clip are
                // those of the whole file inside its range (the document has no segments any more)
                "clips": result
                    .tracks
                    .iter()
                    .filter_map(|(n, seq)| {
                        result.regions.get(seq).map(|(r, _)| {
                            (n.clone(), json!(r.iter().map(|x| [x.start_mod, x.dur_mod]).collect::<Vec<_>>()))
                        })
                    })
                    .collect::<serde_json::Map<String, Value>>(),
            })
            .to_string(),
        );
        let row = format!(
            "{{\"event\":\"service\",\"analysis_ms\":{},\"analysis_thread\":\"{:?}\",\"tracks\":\"{}\",\"doc\":\"{}\",\"decode_counts\":{},\"events\":{}{}}}",
            result.analysis_ms,
            // the thread the job ran on: the gate proves it is not the request caller's
            std::thread::current().id(),
            result.project_tracks.join(", "),
            id,
            serde_json::to_string(&counts).unwrap_or_else(|_| "{}".into()),
            service::events_line(&result.events),
            // #610: a key of the row, only when a copy was dropped (without one the row is the row of main, byte for byte)
            if result.dropped_copies.is_empty() {
                String::new()
            } else {
                format!(
                    ",\"dropped_copies\":{}",
                    serde_json::to_string(&result.dropped_copies).unwrap_or_else(|_| "[]".into())
                )
            }
        );
        if let Ok(mut sr) = self.service_row.lock() {
            *sr = Some(row);
        }
        self.write_out();
        // #686 (scenario `hand-edit`): the first round that ends makes the hand edits of a user on its first track
        self.hand_edit_scenario(doc, &result.project_tracks, &result.events);
        self.settings_edit_scenario(doc, &result.project_tracks);
        self.mark_edit_scenario(doc, &result.project_tracks);
        // the page reloads its project: it holds the tracks and events of this round (F1, F8)
        doc.names_changed(false);
        doc.announce_reload(&audio_changed);
        false
    }

    /// #686: the scenario `DS_ARA_SCENARIO=hand-edit` of the check. After the first round of the process the plugin edits
    /// the first track of the project through the calls of the page (`events_edit`, then the record of the page edit and
    /// the sync that saves the project): the first hit is deleted, the second hit moves by 37 ms, and a hit is added
    /// between the third and the fourth. One `hand_edit` row names the three times, so a stage can look for them in the
    /// events after a restore.
    fn hand_edit_scenario(
        &'static self,
        doc: &Arc<DocShared>,
        tracks: &[String],
        events: &serde_json::Map<String, Value>,
    ) {
        static DONE: AtomicBool = AtomicBool::new(false);
        let scenario = crate::test_switch("DS_ARA_SCENARIO").unwrap_or_default();
        if !matches!(scenario.as_str(), "hand-edit" | "hand-edit-late") || DONE.swap(true, Ordering::SeqCst) {
            return;
        }
        let fail = |why: String| {
            self.log(json!({"event": "hand_edit", "ok": false, "why": why}).to_string());
        };
        let (Some(track), Some(svc), Some(sid)) = (tracks.first(), doc.page.service(), doc.page.sid()) else {
            return fail("no track or no service".into());
        };
        let times = service::times_of(
            events
                .get(track)
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice),
        );
        if times.len() < 4 {
            return fail(format!("{track} has {} hits, want 4", times.len()));
        }
        let (deleted, moved_from, moved_to, added) =
            (times[0], times[1], times[1] + 0.037, (times[2] + times[3]) / 2.0);
        // #908: the late form leaves the host the time to see the notices of the round first
        if scenario == "hand-edit-late" {
            std::thread::sleep(std::time::Duration::from_millis(800));
        }
        let steps = [
            json!({"op": "delete", "index": 0}),
            json!({"op": "move", "index": 0, "t": moved_to}),
            json!({"op": "add", "t": added}),
        ];
        for op in &steps {
            if let Err(e) = svc.events_edit(&sid, track, std::slice::from_ref(op)) {
                return fail(format!("{op}: {e}"));
            }
        }
        if let Err(e) = doc.record_page_edit(&svc, &sid) {
            return fail(format!("record: {e}"));
        }
        send(self, Msg::PageSync(doc.clone()));
        self.log(
            json!({"event": "hand_edit", "ok": true, "track": track, "deleted": deleted, "moved_from": moved_from,
                "moved_to": moved_to, "added": added})
            .to_string(),
        );
    }

    /// #693 (path 2): the scenario `DS_ARA_SCENARIO=settings-edit` of the check. After the first round of the process the
    /// plugin makes two edits that change no hit, as the page does (the calls, the record of the page edit, the sync): the mix
    /// of the first track, then the review markers of the document. One `settings_edit` row says it is done.
    fn settings_edit_scenario(&'static self, doc: &Arc<DocShared>, tracks: &[String]) {
        static DONE: AtomicBool = AtomicBool::new(false);
        if crate::test_switch("DS_ARA_SCENARIO").as_deref() != Ok("settings-edit") || DONE.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let fail = |why: String| {
            self.log(json!({"event": "settings_edit", "ok": false, "why": why}).to_string());
        };
        let (Some(track), Some(svc), Some(sid)) = (tracks.first(), doc.page.service(), doc.page.sid()) else {
            return fail("no track or no service".into());
        };
        // the host has seen the notices of the round by then (it asks for them while it waits for the round)
        std::thread::sleep(std::time::Duration::from_millis(800));
        if let Err(e) = svc.track_set_mix(&sid, track, Some(-3.0), None) {
            return fail(format!("mix: {e}"));
        }
        if let Err(e) = doc.record_page_edit(&svc, &sid) {
            return fail(format!("record: {e}"));
        }
        if let Err(e) = svc.markers_set(&sid, &[json!({"t": 1.0, "note": "m"})]) {
            return fail(format!("markers: {e}"));
        }
        if let Err(e) = doc.record_page_edit(&svc, &sid) {
            return fail(format!("record: {e}"));
        }
        send(self, Msg::PageSync(doc.clone()));
        self.log(json!({"event": "settings_edit", "ok": true, "track": track}).to_string());
    }

    /// #711: the scenario `DS_ARA_SCENARIO=mark-edit` of the check. After the first round of the process the plugin confirms
    /// the first hit of the first track as the page does (the op `review`, the record of the page edit, the sync): the mark
    /// `reviewed` is set and no note changes. One `mark_edit` row says it is done.
    fn mark_edit_scenario(&'static self, doc: &Arc<DocShared>, tracks: &[String]) {
        static DONE: AtomicBool = AtomicBool::new(false);
        if crate::test_switch("DS_ARA_SCENARIO").as_deref() != Ok("mark-edit") || DONE.swap(true, Ordering::SeqCst) {
            return;
        }
        let fail = |why: String| {
            self.log(json!({"event": "mark_edit", "ok": false, "why": why}).to_string());
        };
        let (Some(track), Some(svc), Some(sid)) = (tracks.first(), doc.page.service(), doc.page.sid()) else {
            return fail("no track or no service".into());
        };
        // the host has seen the notices of the round by then (it asks for them while it waits for the round)
        std::thread::sleep(std::time::Duration::from_millis(800));
        let op = json!({"op": "review", "index": 0, "reviewed": true});
        if let Err(e) = svc.events_edit(&sid, track, std::slice::from_ref(&op)) {
            return fail(format!("review: {e}"));
        }
        if let Err(e) = doc.record_page_edit(&svc, &sid) {
            return fail(format!("record: {e}"));
        }
        send(self, Msg::PageSync(doc.clone()));
        self.log(json!({"event": "mark_edit", "ok": true, "track": track}).to_string());
    }

    /// The page changed the project (an edit): the events of the tracks are read again, the
    /// project is saved, the document's events (the archive stores them) and the notes follow,
    /// and the host is told about the sources whose notes changed.
    fn page_sync(&'static self, doc: &Arc<DocShared>) {
        // the settings again: a page edit that came between a round's read and its assignment, or a job of
        // the page that ended after its poll (R3)
        doc.refresh_settings();
        let worker_doc = doc.clone();
        let jobs = doc.page.take_ended_jobs();
        let outcome = guard("page sync", Err("the page sync panicked".to_string()), move || {
            let mut svc = worker_doc.lock_svc();
            // #692: a job of the page ended: the detected lists follow its result before the events are read
            let ended = svc.page_job_ended(&jobs);
            if !jobs.is_empty() {
                // #771: the report says that the end of a job of the page reached the detected copy of Compare (and for which tracks)
                self.log(
                    json!({"event": "page_job_ended", "doc": worker_doc.id(), "jobs": jobs.len(), "ok": ended.is_ok(),
                        "tracks": ended.as_ref().cloned().unwrap_or_default(), "error": ended.as_ref().err(), "unix_ns": now_ns().to_string()})
                    .to_string(),
                );
            }
            let lists = svc.detected_of(&ended?);
            svc.sync_page_edits().map(|synced| (lists, synced))
        });
        let (lists, outcome) = match outcome {
            Ok((lists, synced)) => (lists, Ok(synced)),
            Err(e) => (Vec::new(), Err(e)),
        };
        match outcome {
            Ok((None, saved)) => {
                // R3: the events were already in the document (the request thread recorded them);
                // the worker saved the project
                self.log(json!({"event": "page_sync", "doc": doc.id(), "saved": saved, "changed_notes": [], "unix_ns": now_ns().to_string()}).to_string());
                self.write_out();
            }
            Ok((Some((events, notes)), saved)) => {
                let (changed, line) = doc.apply_synced(events, notes);
                self.log(
                    json!({"event": "page_sync", "doc": doc.id(), "saved": saved, "changed_notes": changed,
                        "events_json": line, "unix_ns": now_ns().to_string()})
                    .to_string(),
                );
                self.write_out();
            }
            Err(e) => {
                self.log(json!({"event": "page_sync_failed", "doc": doc.id(), "error": e}).to_string());
                self.write_out();
            }
        }
    }

    /// A destroyed source: its track leaves the project, its cached audio goes.
    fn remove_track(&'static self, src: &Arc<SourceState>, sources_left: usize) -> Result<(), String> {
        let doc = &src.doc;
        // #586 (`DS_ARA_RESTORE_FAULT=keep-removed`): the track of a restored source that goes before its audio was read
        // stays in the project (its record points at a file that is gone), so the track that comes back gets a second record
        if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("keep-removed")
            && src.repair.load(Ordering::SeqCst)
        {
            return Ok(());
        }
        let removed = {
            let worker_doc = doc.clone();
            let seq = src.seq;
            guard("remove track", Err("the removal panicked".to_string()), move || {
                worker_doc.lock_svc().remove(seq)
            })
        };
        let busy_fault = crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("no-page-wait");
        match (&removed, busy_fault) {
            (Ok(left), _) => {
                if let Ok(mut m) = doc.events.lock() {
                    m.retain(|name, _| left.contains(name));
                }
            }
            (Err(_), true) => {
                // the fault run (the first version): an error was taken as "no track is left"
                if let Ok(mut m) = doc.events.lock() {
                    m.clear();
                }
            }
            // M3: on an error the events stay (the caller retries the removal)
            (Err(e), false) => {
                self.log(
                    json!({"event": "source_destroy_failed", "doc": doc.id(), "name": src.props().name, "error": e})
                        .to_string(),
                );
                self.write_out();
                return Err(e.clone());
            }
        }
        let tracks_left = removed.clone().unwrap_or_default();
        if removed.is_ok() {
            doc.region_gen.fetch_add(1, Ordering::SeqCst);
            if let Ok(mut rr) = doc.round_regions.lock() {
                rr.remove(&src.seq);
            }
        }
        if let Some(wav) = src.wav.lock().ok().and_then(|w| w.clone()) {
            let _ = std::fs::remove_file(wav);
        }
        self.log(
            json!({
                "event": "source_destroyed",
                "doc": doc.id(),
                "name": src.props().name,
                "sources_left": sources_left,
                "project_tracks": tracks_left,
                "error": removed.err(),
            })
            .to_string(),
        );
        Ok(())
    }

    /// The archive was restored: the project of the stored document id opens with the
    /// stored events. Nothing is decoded.
    fn restore_project(
        &'static self,
        doc: &Arc<DocShared>,
        id: Option<String>,
        old: Option<String>,
        (tracks, fixes): (Vec<service::RestoredTrack>, Vec<service::RefFix>),
        merge: bool,
        tries: u32,
    ) {
        doc.region_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut rr) = doc.round_regions.lock() {
            for t in &tracks {
                rr.insert(t.snapshot.seq, (t.snapshot.regions.clone(), t.snapshot.sample_rate));
            }
        }
        let worker_doc = doc.clone();
        let (run_id, run_tracks, run_fixes) = (id.clone(), tracks.clone(), fixes.clone());
        let outcome = guard("restore project", Err("the restore panicked".to_string()), move || {
            let (id, tracks) = (run_id, run_tracks);
            let mut svc = worker_doc.lock_svc();
            // #693: the restore closes the project to write it again. It never drops a job of the page or edits that
            // cannot be saved: it stops here, before the id changes the folder (the project stays open as it is)
            svc.ready_to_close()?;
            if let Some(id) = &id {
                svc.set_id(id);
            }
            // #686: with live tracks the restore writes over the tracks it names and keeps the others
            // #693: a round may have made tracks since the host called: the project that has tracks now takes the merge
            let ignore_round = crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("ignore-round");
            let merge = merge || (!svc.track_names().is_empty() && !ignore_round);
            svc.fix_refs(run_fixes);
            let result = svc.restore_after(&tracks, merge)?;
            // #678: the detected lists of the archive (the restore set them on the sources, on the calling thread)
            let members: Vec<Arc<SourceState>> = worker_doc
                .members
                .lock()
                .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
                .unwrap_or_default();
            let lists: HashMap<usize, Vec<f64>> = tracks
                .iter()
                .filter_map(|t| {
                    let s = members.iter().find(|s| s.seq == t.snapshot.seq)?;
                    let list = s.detected.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
                    Some((t.snapshot.seq, list))
                })
                .collect();
            if merge {
                svc.add_detected(lists);
            } else {
                svc.keep_detected(lists);
            }
            if merge {
                // #693: the maps of the document hold what the project holds now. A round that ended between the host's
                // call and this restore published over the entries the call had set (the stored hits of a restored track).
                // A track that took another name gives its source the new name.
                {
                    let mut ev = worker_doc.events.lock().unwrap_or_else(|e| e.into_inner());
                    let mut st = worker_doc.settings.lock().unwrap_or_else(|e| e.into_inner());
                    *ev = result.events.clone();
                    let names = service::renamed_names(&result.renamed);
                    for t in &tracks {
                        let name = result
                            .renamed
                            .iter()
                            .find(|(q, _, _)| *q == t.snapshot.seq)
                            .map_or(&t.track, |(_, _, n)| n);
                        if !t.settings.is_empty() {
                            let mut settings = t.settings.clone();
                            service::map_track_names(&mut settings, &names);
                            st.insert(name.clone(), Value::Object(settings));
                        }
                    }
                }
                for (seq, _, new) in &result.renamed {
                    if let Some(s) = members.iter().find(|s| s.seq == *seq) {
                        if let Ok(mut t) = s.track.lock() {
                            *t = Some(new.clone());
                        }
                    }
                }
                worker_doc.refresh_settings();
            }
            session().log(
                json!({"event": "restore_merged", "merge": merge, "restored": tracks.iter().map(|t| t.track.clone()).collect::<Vec<_>>(),
                    "renamed": result.renamed.iter().map(|(_, a, b)| json!([a, b])).collect::<Vec<_>>(),
                    "project_tracks": result.project_tracks})
                .to_string(),
            );
            let export = worker_doc.export.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !export.is_empty() && crate::test_switch("DS_ARA_DEFAULTS_FAULT").as_deref() != Ok("export-drop") {
                let refused = svc.restore_export(&export);
                if !refused.is_empty() {
                    session().log(
                        json!({"event": "restore_refused", "what": "export settings", "fields": refused}).to_string(),
                    );
                }
            }
            // #568: the document data too, through the same calls the page makes; each value of the
            // copies is already allow-listed, so a refusal here names a whole field
            if crate::test_switch("DS_ARA_DOC_FAULT").as_deref() != Ok("restore-drop") {
                // #568 B1: the scenario `apply-after-record` widens the window of the restore: the
                // apply waits until a record ran against the document (the page's write of the
                // stage `doc-archive-document-pending`), so the record of the stage happens
                // BEFORE the apply and not after it. The wait is bounded: after 20 s the apply
                // runs anyway (the stage fails then — the record never came).
                if crate::test_switch("DS_ARA_SCENARIO").as_deref() == Ok("apply-after-record") {
                    let t0 = std::time::Instant::now();
                    while !DOC_RECORD_SEEN.load(Ordering::SeqCst) && t0.elapsed() < std::time::Duration::from_secs(20) {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
                let markers = worker_doc.markers.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let rows = worker_doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let tempo = worker_doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()).clone();
                // #568 R1: while a restore is pending the restore wins. A value that the service holds now (a write of the
                // page in the window, or the data of an earlier document) and that differs from the value of the archive is
                // replaced by the apply below; one row names each such field
                if let (Some(s), Some(sid)) = (worker_doc.page.service(), worker_doc.page.sid()) {
                    let (m, r, t) = read_doc_data(&s, &sid);
                    let mut replaced: Vec<&str> = Vec::new();
                    if !markers.is_empty() && m.as_ref().is_some_and(|m| !m.is_empty() && *m != markers) {
                        replaced.push("markers");
                    }
                    if !rows.is_empty() && r.as_ref().is_some_and(|r| !r.is_empty() && *r != rows) {
                        replaced.push("row_heights");
                    }
                    if tempo.is_some() && t.as_ref().is_some_and(|t| t.is_some() && *t != tempo) {
                        replaced.push("tempo_map");
                    }
                    if !replaced.is_empty() {
                        session().log(
                            json!({"event": "restore_replaced_live_data", "fields": replaced,
                                "why": "the restore is pending: the restored value wins over a value that the service held"})
                            .to_string(),
                        );
                    }
                }
                let refused = svc.restore_document_data(&markers, &rows, tempo.as_ref());
                if !refused.is_empty() {
                    session().log(
                        json!({"event": "restore_refused", "what": "document data", "fields": refused}).to_string(),
                    );
                    // #568 B1: a field that the service refused keeps its copy until the user
                    // changes that field: the service still holds the value it had (for a fresh
                    // document, none), and a record that reads it must not overwrite the copy
                    // with it. Remember the value the service holds now, in the shape of a read:
                    // the record keeps the copy while a read answers the same, and applies a read
                    // that answers something else. A read that fails here answers the empty value
                    // (the common case: the service of a fresh document holds none).
                    if let (Some(s), Some(sid)) = (worker_doc.page.service(), worker_doc.page.sid()) {
                        let (m, r, t) = read_doc_data(&s, &sid);
                        let mut st = worker_doc.doc_refused.lock().unwrap_or_else(|e| e.into_inner());
                        if refused.iter().any(|f| f == "markers") {
                            st.markers = Some(m.unwrap_or_default());
                        }
                        if refused.iter().any(|f| f == "row_heights") {
                            st.rows = Some(r.unwrap_or_default());
                        }
                        if refused.iter().any(|f| f == "tempo_map") {
                            st.tempo = Some(t.unwrap_or_default());
                        }
                    }
                }
            }
            // #568 B1: the apply is done (also when a field was refused): the record and the
            // round publication may merge the document data again. The count is lowered by
            // one — two restores that overlap count twice (P1). A restore whose `svc.restore`
            // failed lowers it in the error branch instead (P2): the copies hold the values
            // of the archive and the service was never applied, so a read of it must not
            // overwrite them while the restore was under way.
            doc_pending_lower(&worker_doc.restore_pending);
            Ok((result, svc.id().to_string(), svc.folder(), svc.home()))
        });
        // #693: a job of the page runs: the restore goes back to the queue (the copies of the document data stay set
        // and pending, the project is as it was); other documents are served meanwhile
        if let Err(e) = &outcome {
            if e.starts_with("409") && tries < DEFER_MAX_TRIES && !doc.closing.load(Ordering::SeqCst) {
                if tries == 0 {
                    self.log(json!({"event": "restore_deferred", "doc": doc.id(), "why": e}).to_string());
                    self.write_out();
                }
                defer_msg(Msg::Restore {
                    doc: doc.clone(),
                    id,
                    old,
                    tracks,
                    fixes,
                    merge,
                    tries: tries + 1,
                });
                return;
            }
        }
        // the restore is done (or has failed for good): the round publishes the state of these sources again
        {
            let members: Vec<Arc<SourceState>> = doc
                .members
                .lock()
                .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
                .unwrap_or_default();
            for s in members
                .iter()
                .filter(|s| tracks.iter().any(|t| t.snapshot.seq == s.seq))
            {
                s.restore_owed.store(false, Ordering::SeqCst);
            }
        }
        match outcome {
            Ok((result, id, folder, home)) => {
                if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("late-events") {
                    // the fault run: the events of the document are set here, on the worker
                    // thread, as the first version did
                    if let Ok(mut m) = doc.events.lock() {
                        *m = result.events.clone();
                    }
                }
                doc.page.mark_lists_changed(&result.project_tracks); // #692 (path 3)
                if !result.redetect.is_empty() {
                    // #797: a track took the role of its label. The settings of the document (the archive) hold it now, and one round
                    // finds the hits of the track again (a role that is the same after a second restore asks for none)
                    doc.role_owed.store(true, Ordering::SeqCst);
                    doc.refresh_settings();
                    let _ = send(session(), Msg::Touch(doc.clone()));
                }
                let mut row = json!({
                    "event": "doc_restored",
                    "doc": id,
                    "folder": folder.display().to_string(),
                    "project_tracks": result.project_tracks,
                    "decodes": result.decode_counts.values().sum::<usize>(),
                    "service_home": home.display().to_string(),
                    "events_json": service::events_line(&result.events),
                });
                if !result.dropped_copies.is_empty() {
                    row["dropped_copies"] = json!(result.dropped_copies); // #610: only when a copy was dropped
                }
                // #908: a restore is the host's own change and tells it nothing. (`DS_ARA_CONTENT_FAULT=notify-restore`, the check's
                // fault run: every restored source is told as changed.)
                if crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("notify-restore") {
                    let members: Vec<Arc<SourceState>> = doc
                        .members
                        .lock()
                        .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
                        .unwrap_or_default();
                    for s in members
                        .iter()
                        .filter(|s| tracks.iter().any(|t| t.snapshot.seq == s.seq))
                    {
                        s.hits_changed.store(true, Ordering::SeqCst);
                        tell_host_of_failure(s);
                    }
                }
                self.log(row.to_string());
                if result.relinked {
                    self.page_sync(doc); // #930: the notes and the archive take the hits of the follower
                }
                if let Some(old) = &old {
                    self.drop_temp_folder(doc, old, &id, None);
                }
            }
            Err(e) => {
                // #568 P2: a restore whose project failed to open (and one whose worker panicked)
                // must not leave the pending state set for good — no later change of markers, row
                // heights or tempo would reach the archive, with no trace. The copies are guarded
                // from here on by the rule of `merge_doc_data` (the copy equals the value the
                // read saw): a read of the service answers what it holds, or none.
                doc_pending_clear_failed(doc, &e);
                self.log(format!("{{\"event\":\"restore_failed\",\"error\":{e:?}}}"));
                if e.contains("unsaved edits") {
                    // #693: the edits of the user stay in the open project; the next sync saves them again
                    let _ = send(session(), Msg::PageSync(doc.clone()));
                }
            }
        }
        self.write_out();
        doc.names_changed(false);
        doc.announce_reload(&[]);
    }

    /// #664: the restore took the stored id; the folder of the temporary id (made at the first read, before the restore:
    /// Reaper makes its audio sources first) is dealt with. The WAV files that a source holds there are MOVED into the audio
    /// folder of the stored id (the same file name), so no audio is read twice and the repair of the track points at the
    /// new file; then the old folder goes. Only `<cache>/documents/<temporary id>` is touched, and only when the id is the
    /// form the plugin makes, no live document of this process has it, and the path is a real folder (no link).
    /// One report row `temp_folder_removed` says what happened. (`DS_ARA_RESTORE_FAULT=keep-temp`: the folder stays, the way before.)
    /// #805: a read that is still running (its file is not final: the writer holds a temporary file in that folder) must not
    /// lose its folder. The folder stays, one row `temp_folder_deferred` names the reads, and the read itself calls this again
    /// at its end (`skip` is that read) after it moved its file to the audio folder of the new id.
    /// (`DS_ARA_RESTORE_FAULT=drop-running-read`: the folder goes under the running read, the way before.)
    fn drop_temp_folder(&self, doc: &Arc<DocShared>, old: &str, new: &str, skip: Option<&Arc<SourceState>>) {
        if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("keep-temp") {
            return;
        }
        let folder = service::folder_of(&doc.cache, old);
        let plain = service::accept_doc_id(old) && folder == doc.cache.join("documents").join(old);
        let in_use = old == new
            || IDS_IN_USE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|u| u == old)
            || LIVE_DOCS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter_map(std::sync::Weak::upgrade)
                .any(|d| d.id() == old);
        let is_dir = std::fs::symlink_metadata(&folder).map(|m| m.is_dir()).unwrap_or(false);
        if !plain || in_use || !is_dir {
            if plain && in_use {
                self.log(
                    json!({"event": "temp_folder_kept", "doc": old, "why": "another document uses the id"}).to_string(),
                );
            }
            return;
        }
        let old_audio = service::audio_dir_of(&doc.cache, old);
        let new_audio = service::audio_dir_of(&doc.cache, new);
        let members: Vec<Arc<SourceState>> = doc
            .members
            .lock()
            .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
            .unwrap_or_default();
        let mut moved = 0usize;
        let mut reads_running = 0usize;
        // set before the scan: a read that ends meanwhile finds the mark and calls this again
        *doc.temp_pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(old.to_string());
        for src in &members {
            // #933: asked BEFORE the audio-file lock: a read waits for that lock to commit. In this order a read that
            // ends between the two steps has its file in `wav` (it is never seen as ended and without a file).
            let running = !skip.is_some_and(|k| Arc::ptr_eq(k, src)) && reader_running(src);
            let mut w = src.wav.lock().unwrap_or_else(|e| e.into_inner());
            let Some(p) = w.clone() else {
                if running {
                    reads_running += 1;
                }
                continue;
            };
            if p.parent() != Some(old_audio.as_path()) {
                continue;
            }
            let Some(file) = p.file_name() else { continue };
            let target = new_audio.join(file);
            // a file of an earlier session under the same name is replaced: the copy of this read is the newer one
            if std::fs::create_dir_all(&new_audio).is_ok() && std::fs::rename(&p, &target).is_ok() {
                *w = Some(target);
                moved += 1;
            }
        }
        if reads_running > 0 && crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() != Ok("drop-running-read") {
            self.log(
                json!({"event": "temp_folder_deferred", "doc": old, "new_doc": new,
                    "folder": folder.display().to_string(), "files_moved": moved, "reads_running": reads_running})
                .to_string(),
            );
            return;
        }
        *doc.temp_pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let left = std::fs::read_dir(&old_audio).map(|d| d.count()).unwrap_or(0);
        let removed = std::fs::remove_dir_all(&folder);
        doc.release_folders(Some(old)); // #935: its lock file went with it
        self.log(
            json!({"event": "temp_folder_removed", "doc": old, "new_doc": new,
                "folder": folder.display().to_string(), "files_moved": moved, "files_removed": left, "reads_running": reads_running,
                "error": removed.err().map(|e| e.to_string())})
            .to_string(),
        );
    }

    /// #630: make the candidates of the restored tracks again (see `DocService::rebuild_candidates`). A job of the page, or a
    /// busy service, puts the step back in the queue like a round; any other error is one report row.
    fn make_candidates(&self, doc: &Arc<DocShared>, tries: u32) {
        if doc.closing.load(Ordering::SeqCst) {
            return;
        }
        if doc.page.job_running() {
            if tries < DEFER_MAX_TRIES {
                defer_msg(Msg::Candidates {
                    doc: doc.clone(),
                    tries: tries + 1,
                });
            }
            return;
        }
        let worker_doc = doc.clone();
        let outcome = guard(
            "candidates",
            Err("the candidates step panicked".to_string()),
            move || worker_doc.lock_svc().rebuild_candidates(),
        );
        match outcome {
            Ok(done) if done.is_empty() => {}
            Ok(done) => {
                self.log(
                    json!({"event": "candidates_rebuilt", "doc": doc.id(), "line_hits": doc.states_now()["doc"]["hits"],
                        "tracks": done.iter().map(|(n, e)| json!({"track": n, "events_json": e})).collect::<Vec<_>>()})
                    .to_string(),
                );
                self.write_out();
                doc.announce_reload(&[]); // the page reads the candidates now
            }
            Err(e) if e.starts_with("409") && tries < DEFER_MAX_TRIES => {
                defer_msg(Msg::Candidates {
                    doc: doc.clone(),
                    tries: tries + 1,
                });
            }
            Err(e) => {
                self.log(json!({"event": "candidates_failed", "doc": doc.id(), "error": e}).to_string());
                self.write_out();
            }
        }
    }

    /// The document controller ends: the project is saved and closed, the service dropped.
    fn close_document(&'static self, doc: &Arc<DocShared>) {
        let worker_doc = doc.clone();
        guard("close document", (), move || worker_doc.lock_svc().shutdown());
        doc.release_folders(None); // #935: after the last save
        self.log(json!({"event": "doc_closed", "doc": doc.id(), "unix_ns": now_ns().to_string()}).to_string());
        self.write_out();
    }

    /// The fault path: the analysis runs inside `process` (the audio thread), once. The
    /// reader threads write the WAVs; the audio thread waits for them (the point of the
    /// proof: the block overruns its budget).
    fn run_fault_job(&'static self) {
        let Some((doc, sources)) = current_document() else {
            return;
        };
        let targets: Vec<Arc<SourceState>> = sources
            .into_iter()
            .filter(|s| s.requested.load(Ordering::SeqCst))
            .collect();
        if targets.is_empty() {
            return;
        }
        loop {
            let missing = targets
                .iter()
                .any(|s| s.wav.lock().map(|w| w.is_none()).unwrap_or(true) && !s.failed.load(Ordering::SeqCst));
            if !missing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        self.run_job(&doc, &targets, "request", false, false, std::time::Duration::ZERO);
    }
}

/// What the editor of a plugin instance needs from its document.
fn backend_of_doc(doc: &Arc<DocShared>) -> editor::Backend {
    let d = doc.clone();
    let r = doc.clone();
    let g2 = doc.clone();
    let p1 = doc.clone();
    let p2 = doc.clone();
    let p3 = doc.clone();
    let p4 = doc.clone();
    let p5 = doc.clone();
    let p6 = doc.clone();
    let p6b = doc.clone();
    let p7 = doc.clone();
    let p8 = doc.clone();
    let p9 = doc.clone();
    let p10 = doc.clone();
    let p11 = doc.clone();
    let p12 = doc.clone();
    let p13 = doc.clone();
    let prep = doc.prep();
    editor::Backend {
        prep,
        page: doc.page.clone(),
        changed: Arc::new(move || {
            let _ = send(session(), Msg::PageSync(d.clone()));
        }),
        record: Arc::new(move |svc, sid| r.record_page_edit(svc, sid)),
        regions_gen: Arc::new(move || g2.region_gen.load(Ordering::SeqCst)),
        playback_offer: Arc::new(move || *p1.playback_offer.lock().unwrap_or_else(|e| e.into_inner())),
        playback_run: Arc::new(move |calls: &[playback::Call]| p2.run_playback(calls)),
        track_info: Arc::new(move |name: &str| p3.track_info(name)),
        host_name: String::new(),
        doc_id: doc.id(),
        display_names: Arc::new(move || p4.display_names()),
        daw_names: {
            let p = doc.clone();
            Arc::new(move || p.daw_names())
        },
        daw_order: {
            let p = doc.clone();
            Arc::new(move || p.daw_order())
        },
        tempo: Arc::new(move || p5.song_tempo()),
        tempo_watch: {
            let p = doc.clone();
            Arc::new(move || p.announce_tempo())
        },
        stretched: Arc::new(move || p6.stretched_tracks()),
        timestretch: Arc::new(move || p6b.timestretch_tracks()),
        export_regions: Arc::new(move || p7.export_region_list()),
        selection: Arc::new(move || p8.selection_now()),
        rows: Arc::new(move || p10.rows_now()),
        states: Arc::new(move || p11.states_now()),
        retry: Arc::new(move |ids: &[String]| p12.retry_rows(ids)),
        export_folders: Arc::new(move || Some(service::folder_of(&p9.cache, &p9.id()).join(deliver::FOLDERS_FILE))),
        audition: Arc::new(move |track: &str, start: f64, end: f64, gain: f32| {
            p13.start_audition(track, start, end, gain)
        }),
    }
}

/// The newest document controller (the callbacks carry their own ref; this is for the
/// fault job, which runs from `process` and has none).
static CURRENT: SyncPtr<Mutex<Option<*const Controller>>> = SyncPtr(Mutex::new(None));

fn current_store(c: *const Controller) {
    if let Ok(mut g) = CURRENT.0.lock() {
        *g = Some(c);
    }
}

/// The document and the sources of the newest document controller.
fn current_document() -> Option<(Arc<DocShared>, Vec<Arc<SourceState>>)> {
    CURRENT
        .0
        .lock()
        .ok()
        .and_then(|g| *g)
        .and_then(|c| unsafe { (*c).sources.lock().ok().map(|l| ((*c).doc.clone(), l.clone())) })
}

/// Start the worker thread once.
fn start_worker(s: &'static Session) {
    let mut tx = s.tx.lock().unwrap_or_else(|e| e.into_inner());
    // no worker, or one that has ended (its receiver is dead): a new one
    if tx.is_none() || !WORKER_RUNNING.load(Ordering::SeqCst) {
        let (tx_, rx) = channel::<Msg>();
        let generation = WORKER_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        WORKER_RUNNING.store(true, Ordering::SeqCst);
        let spawned = std::thread::Builder::new()
            .name("drumspike-ara-analysis".into())
            .spawn(move || s.worker_main(rx, generation));
        match spawned {
            Ok(handle) => {
                *tx = Some(tx_);
                *s.worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            }
            Err(_) => WORKER_RUNNING.store(false, Ordering::SeqCst),
        }
    }
}

/// The host unloads the plugin library (`clap_entry.deinit`): no round may run on in a
/// thread of code that is about to be unmapped. Every live document is closed for new work
/// and its running round is cancelled (the cancel takes effect between two tracks), the
/// worker gets `Quit` and the unload waits for it at most [`UNLOAD_WAIT`]. A worker that is
/// still inside one track after that stays behind: the plugin cannot stop a thread, so the
/// report says `ended: false` and the unload goes on. A host that loads the library again in
/// the same process gets a new worker. `DS_ARA_UNLOAD_FAULT=skip` (the check's fault run)
/// does nothing here.
fn unload_worker() {
    if crate::test_switch("DS_ARA_UNLOAD_FAULT").as_deref() == Ok("skip") {
        return;
    }
    // the rounds are cancelled FIRST (#597 round 2): an export that waits on a service lock that a round holds can then end inside the wait below
    let docs: Vec<Arc<DocShared>> = SESSION
        .get()
        .map(|_| {
            LIVE_DOCS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter_map(std::sync::Weak::upgrade)
                .collect()
        })
        .unwrap_or_default();
    for d in &docs {
        d.closing.store(true, Ordering::SeqCst);
        d.canceller.cancel();
    }
    // the worker threads of the preparation of the files (M1c3) run library code too: they stop before the library can be unmapped
    let (exports_at_start, t0) = (prepare::live_exports(), std::time::Instant::now());
    let prepare_ended = prepare::stop_all(PREPARE_UNLOAD_WAIT);
    // a row for the check: how many exports ran at the unload, how long it waited, and how many still run after it
    if exports_at_start > 0 || !prepare_ended {
        session().log(
            json!({"event": "prepare_unloaded", "ended": prepare_ended, "exports_at_start": exports_at_start,
                "exports_after": prepare::live_exports(), "threads_after": prepare::live_threads(),
                "ms": t0.elapsed().as_millis() as u64, "unix_ns": now_ns().to_string()})
            .to_string(),
        );
    }
    let Some(s) = SESSION.get() else { return };
    let started = std::time::Instant::now();
    if !send(s, Msg::Quit) {
        return; // no worker was started
    }
    while WORKER_RUNNING.load(Ordering::SeqCst) && started.elapsed() < UNLOAD_WAIT {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let ended = !WORKER_RUNNING.load(Ordering::SeqCst);
    if ended {
        // the lock is released before the join (#933)
        let handle = s.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
    // a worker that is left behind gets no more messages through this sender: a later init
    // makes a new worker
    *s.tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
    s.log(
        json!({"event": "worker_unloaded", "ended": ended, "ms": started.elapsed().as_millis() as u64,
            "unix_ns": now_ns().to_string()})
        .to_string(),
    );
    s.write_out();
}

/// Send a message to the worker; false when there is no worker.
fn send(s: &'static Session, msg: Msg) -> bool {
    if let Ok(tx) = s.tx.lock() {
        if let Some(tx) = tx.as_ref() {
            return tx.send(msg).is_ok();
        }
    }
    false
}

// ---------------------------------------------------------------- ARA factory

/// #854: notes, and the tempo of the drums as tempo entries and bar signatures.
static CONTENT_TYPES: [ARAContentType; 3] = [
    kARAContentTypeNotes as ARAContentType,
    kARAContentTypeTempoEntries as ARAContentType,
    kARAContentTypeBarSignatures as ARAContentType,
];

static FACTORY: SyncPtr<ARAFactory> = SyncPtr(ARAFactory {
    structSize: std::mem::size_of::<ARAFactory>(),
    lowestSupportedApiGeneration: kARAAPIGeneration_2_0_Final as ARAAPIGeneration,
    highestSupportedApiGeneration: kARAAPIGeneration_2_0_Final as ARAAPIGeneration,
    factoryID: cs!("com.cherryblossomvalley.drumspike.ara.arafactory"),
    initializeARAWithConfiguration: Some(ara_init),
    uninitializeARA: Some(ara_uninit),
    plugInName: cs!("Drum Spike ARA"),
    manufacturerName: cs!("Cherry Blossom Valley"),
    informationURL: cs!("https://github.com/Cherry-Blossom-Valley/drumspike"),
    version: version_cs!(),
    createDocumentControllerWithDocument: Some(create_document_controller),
    documentArchiveID: cs!("com.cherryblossomvalley.drumspike.ara.archive.v1"),
    compatibleDocumentArchiveIDsCount: 0,
    compatibleDocumentArchiveIDs: std::ptr::null(),
    analyzeableContentTypesCount: 3,
    analyzeableContentTypes: CONTENT_TYPES.as_ptr(),
    supportedPlaybackTransformationFlags: 0,
    supportsStoringAudioFileChunks: 0,
});

unsafe extern "C" fn ara_init(config: *const ARAInterfaceConfiguration) {
    guard("ara_init", (), move || {
        // the ARA interface structs are packed: copy the field out, never reference it
        let api_generation = (*config).desiredApiGeneration;
        session().log(format!(
            "{{\"event\":\"ara_init\",\"api_generation\":{api_generation}}}"
        ));
    })
}
unsafe extern "C" fn ara_uninit() {
    guard("ara_uninit", (), move || {})
}

// ---------------------------------------------------------------- document controller

struct Controller {
    /// The host instance the readers read through.
    host: *const ARADocumentControllerHostInstance,
    /// The ARA instance struct the host holds.
    instance: ARADocumentControllerInstance,
    /// The sources of this document, in creation order.
    sources: Mutex<Vec<Arc<SourceState>>>,
    /// The service, the project and the id of this document.
    doc: Arc<DocShared>,
}

/// The document controller interface the instance carries. Under `DS_ARA_TABLES_FAULT`
/// the plugin serves a copy with one emptied slot inside its declared structSize — the
/// deliberate bug that proves the host's table walk can fail.
fn dc_interface_of_instance() -> *const ARADocumentControllerInterface {
    if crate::test_switch("DS_ARA_TABLES_FAULT").as_deref() != Ok("1") {
        return &DC_INTERFACE.0;
    }
    let mut incomplete: ARADocumentControllerInterface = unsafe { std::ptr::read(&DC_INTERFACE.0) };
    incomplete.beginEditing = None;
    Box::into_raw(Box::new(incomplete))
}

unsafe extern "C" fn create_document_controller(
    host: *const ARADocumentControllerHostInstance,
    _properties: *const ARADocumentProperties,
) -> *const ARADocumentControllerInstance {
    guard("create_document_controller", std::ptr::null(), move || {
        let s = session();
        start_worker(s);
        // the service of the document is made here, with the controller
        let doc = DocShared::new();
        let doc_id = doc.id();
        // the optional playback controller of the host: what it gives is a row of the report, so
        // the next run in a DAW shows what that DAW offers
        let (pb, pb_detail) = playback::probe(host);
        *doc.playback_offer.lock().unwrap_or_else(|e| e.into_inner()) =
            pb.as_ref().map(|h| h.offer).unwrap_or_default();
        *doc.playback.lock().unwrap_or_else(|e| e.into_inner()) = pb;
        s.log(json!({"event": "playback_offer", "doc": doc_id, "offer": pb_detail}).to_string());
        let c = Box::into_raw(Box::new(Controller {
            host,
            instance: std::mem::zeroed(),
            sources: Mutex::new(Vec::new()),
            doc,
        }));
        (*c).instance = ARADocumentControllerInstance {
            structSize: std::mem::size_of::<ARADocumentControllerInstance>(),
            documentControllerRef: c as ARADocumentControllerRef,
            documentControllerInterface: dc_interface_of_instance(),
        };
        current_store(c);
        s.log(format!(
            "{{\"event\":\"create_document_controller\",\"doc\":\"{doc_id}\"}}"
        ));
        &(*c).instance
    })
}

unsafe fn controller_of(controllerRef: ARADocumentControllerRef) -> &'static Controller {
    &*(controllerRef as *const Controller)
}

unsafe extern "C" fn dc_destroyDocumentController(controllerRef: ARADocumentControllerRef) {
    guard("destroyDocumentController", (), move || {
        let ctl = Box::from_raw(controllerRef as *mut Controller);
        // the host's playback controller goes with the controller: no request of the page may
        // reach it after this (the calls are made on this thread, under this lock)
        *ctl.doc.playback.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *ctl.doc.playback_offer.lock().unwrap_or_else(|e| e.into_inner()) = playback::Offer::default();
        // the fault job must not reach a controller that is gone
        if let Ok(mut g) = CURRENT.0.lock() {
            if *g == Some(controllerRef as *const Controller) {
                *g = None;
            }
        }
        // the service of the document ends with it: a running job is cancelled, the
        // worker saves and closes the project and drops the service (in the order of the
        // messages, so every removal before this call is done first). The worker lives for
        // the process.
        let s = session();
        // the 500 ms of the wait below count from here, so the joins of the readers are part
        // of them; what the plugin does not bound is one host read call inside a join
        let started = std::time::Instant::now();
        // no reader of this controller may run once the host takes the controller away
        let sources: Vec<Arc<SourceState>> = ctl.sources.lock().map(|l| l.clone()).unwrap_or_default();
        for src in &sources {
            stop_worker(src);
        }
        let close_fault = crate::test_switch("DS_ARA_CLOSE_FAULT").unwrap_or_default();
        let long_wait = close_fault == "wait";
        ctl.doc.closing.store(true, Ordering::SeqCst);
        // `DS_ARA_CLOSE_FAULT=nocancel` (the check's fault run): the running round is not
        // cancelled and runs on behind the close
        if !long_wait && close_fault != "nocancel" {
            ctl.doc.canceller.cancel();
        }
        let (ack, done) = channel::<()>();
        if send(
            s,
            Msg::Close {
                doc: ctl.doc.clone(),
                ack,
            },
        ) {
            // bounded and short, on the host's main thread: the worker owns the document
            // through shared ownership and finishes the save (or drops it) on its own. The
            // fault run brings back the long wait of the first version.
            let limit = if long_wait {
                std::time::Duration::from_secs(20)
            } else {
                std::time::Duration::from_millis(500).saturating_sub(started.elapsed())
            };
            let _ = done.recv_timeout(limit);
        } else {
            // no worker: nothing runs, the document closes here
            ctl.doc.lock_svc().shutdown();
            ctl.doc.release_folders(None);
            s.write_out();
        }
        // the id is free again (a document that restores it later may take it)
        release_id(&ctl.doc.id());
        LIVE_DOCS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|w| w.upgrade().is_some_and(|d| !Arc::ptr_eq(&d, &ctl.doc)));
        drop(ctl);
    })
}

unsafe extern "C" fn dc_getFactory(_c: ARADocumentControllerRef) -> *const ARAFactory {
    guard("getFactory", std::ptr::null(), move || &FACTORY.0)
}

unsafe extern "C" fn dc_isLicensedForCapabilities(
    _c: ARADocumentControllerRef,
    _dialog: ARABool,
    _n: ARASize,
    _t: *const ARAContentType,
    _f: ARAPlaybackTransformationFlags,
) -> ARABool {
    guard("isLicensedForCapabilities", 0, move || 1)
}

// The no-op stubs for the members M1a does not implement: the ARA test host of the SDK
// examples calls them without a check (the same stub set the S1 spike passes with, see
// plugins/ara-spike/src/stubs.rs). Every one runs inside the boundary guard.
unsafe extern "C" fn dc_beginEditing(c: ARADocumentControllerRef) {
    guard("beginEditing", (), move || controller_of(c).doc.edit_begin())
}
unsafe extern "C" fn dc_endEditing(c: ARADocumentControllerRef) {
    guard("endEditing", (), move || {
        let ctl = controller_of(c);
        ctl.doc.edit_end();
        ctl.doc.refresh_musical(ctl.host); // M1c1: the timeline may have changed in this edit cycle
    })
}
/// The host asks for the pending model updates (the only call in which the plugin may call
/// back into the host's model update controller): every source whose notes changed in a
/// later round is reported as changed, so the host reads the notes again.
unsafe extern "C" fn dc_notifyModelUpdates(c: ARADocumentControllerRef) {
    guard("notifyModelUpdates", (), move || {
        let ctl = controller_of(c);
        // R3: a read of new audio that failed is tried again here, on the host's main thread (the
        // reader is made there); the worker only sets the time
        // #805: one row the first time the host makes this call (a host that never does is then to be seen in the report)
        if !ctl.doc.notify_logged.swap(true, Ordering::SeqCst) {
            session().log(json!({"event": "notify_model_updates", "doc": ctl.doc.id()}).to_string());
        }
        let due = ctl.sources.lock().map(|l| due_read_retries(&l)).unwrap_or_default();
        for s in due {
            start_read(&s);
        }
        send_progress(ctl);
        let mut pending: Vec<Arc<SourceState>> = match ctl.doc.pending.lock() {
            Ok(mut p) => std::mem::take(&mut *p),
            Err(_) => return,
        };
        let data = ctl.doc.data_notice.swap(false, Ordering::SeqCst);
        if (pending.is_empty() && !data) || ctl.host.is_null() {
            return;
        }
        let host = ctl.host;
        // the optional interface: the struct of the host must reach it, and carry a function
        let declared = std::ptr::addr_of!((*host).structSize).read_unaligned();
        let end = std::mem::offset_of!(ARADocumentControllerHostInstance, modelUpdateControllerInterface)
            + std::mem::size_of::<usize>();
        if declared < end {
            return;
        }
        let iface = std::ptr::addr_of!((*host).modelUpdateControllerInterface).read_unaligned();
        let host_ref = std::ptr::addr_of!((*host).modelUpdateControllerHostRef).read_unaligned();
        if iface.is_null() {
            return;
        }
        let Some(changed) = (*iface).notifyAudioSourceContentChanged else {
            return;
        };
        if data {
            // #693 (path 2): the document data (export settings, markers, row heights, tempo map) are in the archive, not in
            // an audio source. ARA 2.3 has the call for them (`notifyDocumentDataChanged`); a host whose interface struct
            // ends before it (ARA 2.0 to 2.2) cannot hear it, so every live source is told as changed instead: the host
            // stores the archive of a changed source, and the archive holds the document data too.
            let have_call = size_covers(
                std::ptr::addr_of!((*iface).structSize).read_unaligned(),
                std::mem::offset_of!(ARAModelUpdateControllerInterface, notifyDocumentDataChanged),
                std::mem::size_of::<usize>(),
            );
            match (have_call, (*iface).notifyDocumentDataChanged) {
                (true, Some(call)) => call(host_ref),
                _ => {
                    if let Ok(list) = ctl.sources.lock() {
                        for src in list.iter() {
                            if !src.removed.load(Ordering::SeqCst) && !pending.iter().any(|x| Arc::ptr_eq(x, src)) {
                                pending.push(src.clone());
                            }
                        }
                    }
                }
            }
        }
        for s in pending {
            if s.removed.load(Ordering::SeqCst) {
                continue;
            }
            // the notes changed, the signal did not: a null range is the whole source
            changed(host_ref, s.host_ref.0, std::ptr::null(), NOTICE_FLAGS);
            // #908: the modifications and the regions give the same hits (#852), so they changed too
            if s.hits_changed.swap(false, Ordering::SeqCst) {
                let (mods, regions) = objects_of(&ctl.doc, s.seq);
                tell_objects(iface, host_ref, &mods, &regions);
            }
        }
    })
}

/// #1017: the scopes that no content notice of the plugin touches: the sound, and the tuning and the harmonies (key,
/// chords), which the plugin does not give. The notes and the timing count as changed.
const NOTICE_FLAGS: ARAContentUpdateFlags = (kARAContentUpdateSignalScopeRemainsUnchanged
    | kARAContentUpdateTuningScopeRemainsUnchanged
    | kARAContentUpdateHarmonicScopeRemainsUnchanged)
    as ARAContentUpdateFlags;

/// #908: the host refs of the live audio modifications of source `seq` (not the ones in the undo history) and of its live
/// playback regions. The lists are copied: no lock is held while the host is called.
unsafe fn objects_of(doc: &DocShared, seq: usize) -> (Vec<ARAAudioModificationHostRef>, Vec<ARAPlaybackRegionHostRef>) {
    let mods = doc
        .live_modifications
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|a| &*(*a as *const Modification))
        .filter(|m| m.seq == seq && !m.deactivated.load(Ordering::SeqCst))
        .map(|m| m.host)
        .collect();
    let mut regions: Vec<(u64, ARAPlaybackRegionHostRef)> = doc
        .live_regions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|a| &*(*a as *const PlaybackRegion))
        .filter(|r| r.seq == seq)
        .map(|r| (r.id, r.host))
        .collect();
    regions.sort_by_key(|r| r.0);
    (mods, regions.into_iter().map(|r| r.1).collect())
}

/// #908: the content notices for modifications and regions. Each call is made only when the host's struct reaches it: the
/// region call came with ARA 2.0. The sound does not change, and a null range is the whole object.
unsafe fn tell_objects(
    iface: *const ARAModelUpdateControllerInterface,
    host_ref: ARAModelUpdateControllerHostRef,
    mods: &[ARAAudioModificationHostRef],
    regions: &[ARAPlaybackRegionHostRef],
) {
    let declared = std::ptr::addr_of!((*iface).structSize).read_unaligned();
    let word = std::mem::size_of::<usize>();
    if size_covers(
        declared,
        std::mem::offset_of!(ARAModelUpdateControllerInterface, notifyAudioModificationContentChanged),
        word,
    ) {
        if let Some(call) = (*iface).notifyAudioModificationContentChanged {
            for m in mods {
                call(host_ref, *m, std::ptr::null(), NOTICE_FLAGS);
            }
        }
    }
    if size_covers(
        declared,
        std::mem::offset_of!(ARAModelUpdateControllerInterface, notifyPlaybackRegionContentChanged),
        word,
    ) {
        if let Some(call) = (*iface).notifyPlaybackRegionContentChanged {
            for r in regions {
                call(host_ref, *r, std::ptr::null(), NOTICE_FLAGS);
            }
        }
    }
}
unsafe extern "C" fn dc_beginRestoringDocumentFromArchive(
    c: ARADocumentControllerRef,
    _r: ARAArchiveReaderHostRef,
) -> ARABool {
    // Reaper 7 restores a project with the older calls: this one says yes (the objects do not exist yet); the restore
    // runs at the end call. (`DS_ARA_RESTORE_FAULT=old-archive-zero`: the way before #662, 0.)
    guard("beginRestoringDocumentFromArchive", 0, move || {
        if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("old-archive-zero") {
            0
        } else {
            archive_progress(c, true, 0.0);
            1
        }
    })
}
unsafe extern "C" fn dc_endRestoringDocumentFromArchive(
    c: ARADocumentControllerRef,
    r: ARAArchiveReaderHostRef,
) -> ARABool {
    guard("endRestoringDocumentFromArchive", 0, move || {
        restore_call("document", c, r, std::ptr::null())
    })
}
unsafe extern "C" fn dc_storeDocumentToArchive(c: ARADocumentControllerRef, w: ARAArchiveWriterHostRef) -> ARABool {
    guard("storeDocumentToArchive", 0, move || store_call("document", c, w))
}
unsafe extern "C" fn dc_updateDocumentProperties(_c: ARADocumentControllerRef, _p: *const ARADocumentProperties) {
    guard("updateDocumentProperties", (), move || {})
}
unsafe extern "C" fn dc_createMusicalContext(
    c: ARADocumentControllerRef,
    h: ARAMusicalContextHostRef,
    p: *const ARAMusicalContextProperties,
) -> ARAMusicalContextRef {
    guard("createMusicalContext", std::ptr::null_mut(), move || {
        // M1c1: the record keeps the host ref (the content reader of the timeline needs it)
        let ctl = controller_of(c);
        ctl.doc
            .contexts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((h as usize, context_order(p)));
        ctl.doc.refresh_musical(ctl.host);
        Box::into_raw(Box::new(h as usize as u64)) as ARAMusicalContextRef
    })
}
/// The place of a musical context in the host (`orderIndex`, ARA 2); `i32::MAX` when the struct is too short.
unsafe fn context_order(p: *const ARAMusicalContextProperties) -> i32 {
    if p.is_null() {
        return i32::MAX;
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    if size_covers(
        declared,
        std::mem::offset_of!(ARAMusicalContextProperties, orderIndex),
        std::mem::size_of::<i32>(),
    ) {
        std::ptr::addr_of!((*p).orderIndex).read_unaligned()
    } else {
        i32::MAX
    }
}
unsafe extern "C" fn dc_updateMusicalContextProperties(
    c: ARADocumentControllerRef,
    m: ARAMusicalContextRef,
    p: *const ARAMusicalContextProperties,
) {
    guard("updateMusicalContextProperties", (), move || {
        if m.is_null() {
            return;
        }
        let ctl = controller_of(c);
        let h = *(m as *const u64) as usize;
        for e in ctl.doc.contexts.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
            if e.0 == h {
                e.1 = context_order(p);
            }
        }
        ctl.doc.refresh_musical(ctl.host);
    })
}
unsafe extern "C" fn dc_updateMusicalContextContent(
    c: ARADocumentControllerRef,
    _m: ARAMusicalContextRef,
    _r: *const ARAContentTimeRange,
    _f: ARAContentUpdateFlags,
) {
    guard("updateMusicalContextContent", (), move || {
        let ctl = controller_of(c);
        ctl.doc.refresh_musical(ctl.host); // M1c1: the host changed its tempo map or its bars
    })
}
unsafe extern "C" fn dc_destroyMusicalContext(c: ARADocumentControllerRef, m: ARAMusicalContextRef) {
    guard("destroyMusicalContext", (), move || {
        let ctl = controller_of(c);
        if !m.is_null() {
            let h = *(m as *const u64) as usize;
            ctl.doc
                .contexts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|x| x.0 != h);
            drop(Box::from_raw(m as *mut u64));
        }
        ctl.doc.refresh_musical(ctl.host);
    })
}
/// The host changed the content of a source. When the signal changed (the flag
/// `kARAContentUpdateSignalScopeRemainsUnchanged` is NOT set; no flags at all means everything)
/// the samples are new (M1b4): the audio of the source gets a new generation, the old WAV stays
/// until the new one is committed, the reader reads again at once when the host's samples access
/// is on (else at the next enable), and the source needs a round although it has a result.
/// The round keeps the hits the user placed (the rule of #538); the hits the detection placed are
/// made again from the new audio. `DS_ARA_ROUND_FAULT=ignore-update` brings back the old way: the
/// update does nothing.
unsafe extern "C" fn dc_updateAudioSourceContent(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    _r: *const ARAContentTimeRange,
    flags: ARAContentUpdateFlags,
) {
    guard("updateAudioSourceContent", (), move || {
        let Some(src) = state_of(audioSourceRef) else { return };
        let signal_kept = flags & (kARAContentUpdateSignalScopeRemainsUnchanged as ARAContentUpdateFlags) != 0;
        if signal_kept
            || crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("ignore-update")
            || src.removed.load(Ordering::SeqCst)
        {
            return;
        }
        restart_audio(&src);
    })
}

/// The samples of a source are other than the ones its analysis saw (new content, or new rate, length or channels): the
/// old audio file goes, the old read stops and a new read starts (when the samples access is on; else the enable starts it).
/// A round for the new audio follows the read. #868: `updateAudioSourceProperties` calls it when the rate, the length or the
/// channel count changed.
/// `DS_ARA_ROUND_FAULT=ignore-update` makes it do nothing (the check's fault run: new samples are never read).
unsafe fn restart_audio(src: &Arc<SourceState>) {
    if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("ignore-update") {
        return;
    }
    // The generation is raised FIRST, then the old read is stopped: the failure that the cancel
    // makes carries the old generation and is ignored (T3), and a commit of the old read is
    // refused under the same lock (see `read_source`).
    let old = {
        // under the lock the snapshots read (R2); a restored source has no path of this
        // process: the file an earlier process left for it goes too (R4)
        let mut w = src.wav.lock().unwrap_or_else(|e| e.into_inner());
        let old_gen = src.audio_gen.fetch_add(1, Ordering::SeqCst);
        w.take()
            .unwrap_or_else(|| src.doc.wav_path(src.seq, &src.props().name, old_gen))
    };
    src.old_wavs.lock().unwrap_or_else(|e| e.into_inner()).push(old);
    src.read_tries.store(0, Ordering::SeqCst);
    *src.read_retry_at.lock().unwrap_or_else(|e| e.into_inner()) = None; // T2: an old retry time is void
    src.analysis_failed.store(false, Ordering::SeqCst);
    src.reanalyse.store(true, Ordering::SeqCst);
    // no read of the old samples may run on: stop it (the reader is made and dropped on this thread)
    stop_worker(src);
    src.failed.store(false, Ordering::SeqCst);
    if src.access.load(Ordering::SeqCst) {
        start_read(src);
    }
}

unsafe extern "C" fn dc_deactivateAudioSourceForUndoHistory(
    _c: ARADocumentControllerRef,
    _s: ARAAudioSourceRef,
    _d: ARABool,
) {
    guard("deactivateAudioSourceForUndoHistory", (), move || {})
}
unsafe extern "C" fn dc_updateAudioModificationProperties(
    _c: ARADocumentControllerRef,
    _m: ARAAudioModificationRef,
    _p: *const ARAAudioModificationProperties,
) {
    guard("updateAudioModificationProperties", (), move || {})
}
unsafe extern "C" fn dc_deactivateAudioModificationForUndoHistory(
    _c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
    d: ARABool,
) {
    guard("deactivateAudioModificationForUndoHistory", (), move || {
        if !m.is_null() {
            (*(m as *const Modification))
                .deactivated
                .store(d != 0, Ordering::SeqCst);
        }
    })
}
unsafe extern "C" fn dc_isAudioModificationContentAvailable(
    c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
    t: ARAContentType,
) -> ARABool {
    guard("isAudioModificationContentAvailable", 0, move || {
        // #852: the modification holds the notes of its source (the plugin does not change the audio)
        // #854: and its tempo, when the detection found one
        modification_source(c, m).is_some_and(|s| content_available(&s, t)) as ARABool
    })
}
unsafe extern "C" fn dc_getAudioModificationContentGrade(
    c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
    t: ARAContentType,
) -> ARAContentGrade {
    guard("getAudioModificationContentGrade", 0, move || {
        content_grade(modification_source(c, m).as_deref(), t)
    })
}
unsafe extern "C" fn dc_createAudioModificationContentReader(
    c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
    t: ARAContentType,
    range: *const ARAContentTimeRange,
) -> ARAContentReaderRef {
    guard(
        "createAudioModificationContentReader",
        std::ptr::null_mut(),
        move || {
            let reader = match modification_source(c, m) {
                Some(src) if t == kARAContentTypeNotes as ARAContentType => {
                    Reader::of_notes(source_notes(&src, time_range(range)))
                }
                Some(src) if is_tempo_type(t) => Reader::of_tempo(t, source_tempo_content(&src, None)),
                _ => Reader::empty(),
            };
            Box::into_raw(Box::new(reader)) as ARAContentReaderRef
        },
    )
}
unsafe extern "C" fn dc_isPlaybackRegionContentAvailable(
    _c: ARADocumentControllerRef,
    r: ARAPlaybackRegionRef,
    t: ARAContentType,
) -> ARABool {
    guard("isPlaybackRegionContentAvailable", 0, move || {
        // #852: a region has the notes of its clip when its source has a result
        let region: &PlaybackRegion = &*(r as *const PlaybackRegion);
        // #854: and its tempo, when the detection found one
        region.src.as_ref().is_some_and(|s| content_available(s, t)) as ARABool
    })
}
unsafe extern "C" fn dc_getPlaybackRegionContentGrade(
    _c: ARADocumentControllerRef,
    r: ARAPlaybackRegionRef,
    t: ARAContentType,
) -> ARAContentGrade {
    guard("getPlaybackRegionContentGrade", 0, move || {
        let region: &PlaybackRegion = &*(r as *const PlaybackRegion);
        content_grade(region.src.as_deref(), t)
    })
}
unsafe extern "C" fn dc_createPlaybackRegionContentReader(
    _c: ARADocumentControllerRef,
    r: ARAPlaybackRegionRef,
    t: ARAContentType,
    range: *const ARAContentTimeRange,
) -> ARAContentReaderRef {
    guard("createPlaybackRegionContentReader", std::ptr::null_mut(), move || {
        let region: &PlaybackRegion = &*(r as *const PlaybackRegion);
        let reader = match &region.src {
            Some(src) if t == kARAContentTypeNotes as ARAContentType => {
                Reader::of_notes(region_notes_of(src, region.id, time_range(range)))
            }
            Some(src) if is_tempo_type(t) => Reader::of_tempo(t, region_tempo_content(src, region.id)),
            _ => Reader::empty(),
        };
        Box::into_raw(Box::new(reader)) as ARAContentReaderRef
    })
}
/// True when the `structSize` a host declared covers the field that ends at `offset + size`
/// (ARA marks the newer fields of a properties struct by its size).
unsafe fn size_covers(declared: ARASize, offset: usize, size: usize) -> bool {
    declared >= offset + size
}

/// The name of a region sequence (M1b10): the host may give none (NULL), and an old host's struct
/// may end before the field. The pointer is valid for the call only: the text is copied.
unsafe fn sequence_name(p: *const ARARegionSequenceProperties) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    if !size_covers(
        declared,
        std::mem::offset_of!(ARARegionSequenceProperties, name),
        std::mem::size_of::<usize>(),
    ) {
        return None;
    }
    let name = std::ptr::addr_of!((*p).name).read_unaligned();
    if name.is_null() {
        None
    } else {
        Some(text(name))
    }
}

/// The place of a region sequence in the DAW (`orderIndex`, ARA 2): the DAW track order. None when the struct
/// is too short.
unsafe fn sequence_order(p: *const ARARegionSequenceProperties) -> Option<i32> {
    if p.is_null() {
        return None;
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    if !size_covers(
        declared,
        std::mem::offset_of!(ARARegionSequenceProperties, orderIndex),
        std::mem::size_of::<i32>(),
    ) {
        return None;
    }
    Some(std::ptr::addr_of!((*p).orderIndex).read_unaligned())
}

/// #725: the colour of a region sequence (ARA 2: `color`, a pointer valid for the call): `#rrggbb`, None when the host gave none, the
/// struct is too short or a channel is not in 0 to 1.
unsafe fn sequence_colour(p: *const ARARegionSequenceProperties) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    if !size_covers(
        declared,
        std::mem::offset_of!(ARARegionSequenceProperties, color),
        std::mem::size_of::<usize>(),
    ) {
        return None;
    }
    let c = std::ptr::addr_of!((*p).color).read_unaligned();
    if c.is_null() {
        return None;
    }
    let (r, g, b) = (
        std::ptr::addr_of!((*c).r).read_unaligned(),
        std::ptr::addr_of!((*c).g).read_unaligned(),
        std::ptr::addr_of!((*c).b).read_unaligned(),
    );
    rows::hex_colour(r, g, b)
}

/// The region sequence and the name of a playback region (M1b10): the sequence id (0 when the host
/// gave none) and the name (None when the host gave none). Only the fields that the declared
/// struct size covers are read.
unsafe fn region_labels(p: *const ARAPlaybackRegionProperties) -> (u64, Option<String>) {
    if p.is_null() {
        return (0, None);
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    let word = std::mem::size_of::<usize>();
    let sequence = if size_covers(
        declared,
        std::mem::offset_of!(ARAPlaybackRegionProperties, regionSequenceRef),
        word,
    ) {
        std::ptr::addr_of!((*p).regionSequenceRef).read_unaligned() as usize as u64
    } else {
        0
    };
    let name = if size_covers(declared, std::mem::offset_of!(ARAPlaybackRegionProperties, name), word) {
        let n = std::ptr::addr_of!((*p).name).read_unaligned();
        if n.is_null() {
            None
        } else {
            Some(text(n))
        }
    } else {
        None
    };
    (sequence, name)
}

unsafe extern "C" fn dc_createRegionSequence(
    c: ARADocumentControllerRef,
    _h: ARARegionSequenceHostRef,
    p: *const ARARegionSequenceProperties,
) -> ARARegionSequenceRef {
    guard("createRegionSequence", std::ptr::null_mut(), move || {
        // the ref is a counter, never a pointer: the plugin keeps the name in the document, and
        // a ref that the host keeps after the destroy reaches nothing
        let id = NEXT_SEQUENCE_ID.fetch_add(1, Ordering::SeqCst);
        let ctl = controller_of(c);
        ctl.doc.sequences.lock().unwrap_or_else(|e| e.into_inner()).insert(
            id,
            SeqInfo {
                name: sequence_name(p),
                order: sequence_order(p),
                colour: sequence_colour(p),
            },
        );
        id as usize as ARARegionSequenceRef
    })
}
unsafe extern "C" fn dc_updateRegionSequenceProperties(
    c: ARADocumentControllerRef,
    r: ARARegionSequenceRef,
    p: *const ARARegionSequenceProperties,
) {
    guard("updateRegionSequenceProperties", (), move || {
        // a rename of the DAW track: the page shows the new name at once. Nothing else changes:
        // the hits are the same, so no round starts (`DS_ARA_NAMES_FAULT=no-rename` ignores the
        // update, `round` starts a round)
        let fault = crate::test_switch("DS_ARA_NAMES_FAULT").unwrap_or_default();
        if fault == "no-rename" {
            return;
        }
        let ctl = controller_of(c);
        let id = r as usize as u64;
        let (name, order) = (sequence_name(p), sequence_order(p));
        // `DS_ARA_COLOUR_FAULT=no-update`: a new colour of the DAW track is not taken (the check's fault run)
        let colour = if crate::test_switch("DS_ARA_COLOUR_FAULT").as_deref() == Ok("no-update") {
            ctl.doc
                .sequences
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .and_then(|q| q.colour.clone())
        } else {
            sequence_colour(p)
        };
        if let Some(slot) = ctl.doc.sequences.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&id) {
            *slot = SeqInfo { name, order, colour };
        }
        ctl.doc.names_touched();
        if fault == "round" {
            touch_all(ctl);
        }
    })
}
unsafe extern "C" fn dc_destroyRegionSequence(c: ARADocumentControllerRef, r: ARARegionSequenceRef) {
    guard("destroyRegionSequence", (), move || {
        let ctl = controller_of(c);
        ctl.doc
            .sequences
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(r as usize as u64));
        ctl.doc.names_touched();
    })
}

/// The fault run `DS_ARA_NAMES_FAULT=round`: every source of the controller counts as changed, so
/// a rename or a move starts an analysis round that it must not start.
fn touch_all(ctl: &Controller) {
    let list = ctl.sources.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for s in &list {
        touch(s);
    }
}
unsafe extern "C" fn dc_getPlaybackRegionHeadAndTailTime(
    _c: ARADocumentControllerRef,
    _r: ARAPlaybackRegionRef,
    head: *mut ARATimeDuration,
    tail: *mut ARATimeDuration,
) {
    // #1017: the plugin adds no sound before or after a region
    guard("getPlaybackRegionHeadAndTailTime", (), move || {
        for time in [head, tail] {
            if !time.is_null() {
                time.write_unaligned(0.0);
            }
        }
    })
}
unsafe extern "C" fn dc_getProcessingAlgorithmsCount(_c: ARADocumentControllerRef) -> ARAInt32 {
    guard("getProcessingAlgorithmsCount", 0, move || 0)
}
unsafe extern "C" fn dc_getProcessingAlgorithmProperties(
    _c: ARADocumentControllerRef,
    _i: ARAInt32,
) -> *const ARAProcessingAlgorithmProperties {
    guard("getProcessingAlgorithmProperties", std::ptr::null(), std::ptr::null)
}
unsafe extern "C" fn dc_getProcessingAlgorithmForAudioSource(
    _c: ARADocumentControllerRef,
    _s: ARAAudioSourceRef,
) -> ARAInt32 {
    guard("getProcessingAlgorithmForAudioSource", 0, move || 0)
}
unsafe extern "C" fn dc_requestProcessingAlgorithmForAudioSource(
    _c: ARADocumentControllerRef,
    _s: ARAAudioSourceRef,
    _i: ARAInt32,
) {
    guard("requestProcessingAlgorithmForAudioSource", (), move || {})
}
unsafe extern "C" fn dc_storeAudioSourceToAudioFileChunk(
    _c: ARADocumentControllerRef,
    _w: ARAArchiveWriterHostRef,
    _s: ARAAudioSourceRef,
    _id: *mut ARAPersistentID,
    _open: *mut ARABool,
) -> ARABool {
    guard("storeAudioSourceToAudioFileChunk", 0, move || 0)
}
/// #866: the plugin plays the audio of its source 1:1 and never changes the sound, so every known modification keeps the
/// signal (a host such as Pro Tools shows a clip as not altered). `DS_ARA_CONTENT_FAULT=not-preserving` answers 0 (the
/// check's fault run).
unsafe extern "C" fn dc_isAudioModificationPreservingAudioSourceSignal(
    c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
) -> ARABool {
    guard("isAudioModificationPreservingAudioSourceSignal", 0, move || {
        if crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("not-preserving") {
            return 0;
        }
        modification_source(c, m).is_some() as ARABool
    })
}

/// The document controller interface: the M1a surface (sources, content, archiving); the
/// calls M1a does not answer run the no-op stubs above.
static DC_INTERFACE: SyncPtr<ARADocumentControllerInterface> = SyncPtr(ARADocumentControllerInterface {
    structSize: std::mem::size_of::<ARADocumentControllerInterface>(),
    destroyDocumentController: Some(dc_destroyDocumentController),
    getFactory: Some(dc_getFactory),
    beginEditing: Some(dc_beginEditing),
    endEditing: Some(dc_endEditing),
    notifyModelUpdates: Some(dc_notifyModelUpdates),
    beginRestoringDocumentFromArchive: Some(dc_beginRestoringDocumentFromArchive),
    endRestoringDocumentFromArchive: Some(dc_endRestoringDocumentFromArchive),
    storeDocumentToArchive: Some(dc_storeDocumentToArchive),
    updateDocumentProperties: Some(dc_updateDocumentProperties),
    createMusicalContext: Some(dc_createMusicalContext),
    updateMusicalContextProperties: Some(dc_updateMusicalContextProperties),
    updateMusicalContextContent: Some(dc_updateMusicalContextContent),
    destroyMusicalContext: Some(dc_destroyMusicalContext),
    createAudioSource: Some(dc_createAudioSource),
    updateAudioSourceProperties: Some(dc_updateAudioSourceProperties),
    updateAudioSourceContent: Some(dc_updateAudioSourceContent),
    enableAudioSourceSamplesAccess: Some(dc_enableAudioSourceSamplesAccess),
    deactivateAudioSourceForUndoHistory: Some(dc_deactivateAudioSourceForUndoHistory),
    destroyAudioSource: Some(dc_destroyAudioSource),
    createAudioModification: Some(dc_createAudioModification),
    cloneAudioModification: Some(dc_cloneAudioModification),
    updateAudioModificationProperties: Some(dc_updateAudioModificationProperties),
    deactivateAudioModificationForUndoHistory: Some(dc_deactivateAudioModificationForUndoHistory),
    destroyAudioModification: Some(dc_destroyAudioModification),
    createPlaybackRegion: Some(dc_createPlaybackRegion),
    updatePlaybackRegionProperties: Some(dc_updatePlaybackRegionProperties),
    destroyPlaybackRegion: Some(dc_destroyPlaybackRegion),
    isAudioSourceContentAvailable: Some(dc_isAudioSourceContentAvailable),
    isAudioSourceContentAnalysisIncomplete: Some(dc_isAudioSourceContentAnalysisIncomplete),
    requestAudioSourceContentAnalysis: Some(dc_requestAudioSourceContentAnalysis),
    getAudioSourceContentGrade: Some(dc_getAudioSourceContentGrade),
    createAudioSourceContentReader: Some(dc_createAudioSourceContentReader),
    isAudioModificationContentAvailable: Some(dc_isAudioModificationContentAvailable),
    getAudioModificationContentGrade: Some(dc_getAudioModificationContentGrade),
    createAudioModificationContentReader: Some(dc_createAudioModificationContentReader),
    isPlaybackRegionContentAvailable: Some(dc_isPlaybackRegionContentAvailable),
    getPlaybackRegionContentGrade: Some(dc_getPlaybackRegionContentGrade),
    createPlaybackRegionContentReader: Some(dc_createPlaybackRegionContentReader),
    getContentReaderEventCount: Some(dc_getContentReaderEventCount),
    getContentReaderDataForEvent: Some(dc_getContentReaderDataForEvent),
    destroyContentReader: Some(dc_destroyContentReader),
    createRegionSequence: Some(dc_createRegionSequence),
    updateRegionSequenceProperties: Some(dc_updateRegionSequenceProperties),
    destroyRegionSequence: Some(dc_destroyRegionSequence),
    getPlaybackRegionHeadAndTailTime: Some(dc_getPlaybackRegionHeadAndTailTime),
    restoreObjectsFromArchive: Some(dc_restoreObjectsFromArchive),
    storeObjectsToArchive: Some(dc_storeObjectsToArchive),
    getProcessingAlgorithmsCount: Some(dc_getProcessingAlgorithmsCount),
    getProcessingAlgorithmProperties: Some(dc_getProcessingAlgorithmProperties),
    getProcessingAlgorithmForAudioSource: Some(dc_getProcessingAlgorithmForAudioSource),
    requestProcessingAlgorithmForAudioSource: Some(dc_requestProcessingAlgorithmForAudioSource),
    isLicensedForCapabilities: Some(dc_isLicensedForCapabilities),
    storeAudioSourceToAudioFileChunk: Some(dc_storeAudioSourceToAudioFileChunk),
    isAudioModificationPreservingAudioSourceSignal: Some(dc_isAudioModificationPreservingAudioSourceSignal),
});

unsafe extern "C" fn dc_createAudioSource(
    c: ARADocumentControllerRef,
    hostRef: ARAAudioSourceHostRef,
    properties: *const ARAAudioSourceProperties,
) -> ARAAudioSourceRef {
    guard("createAudioSource", std::ptr::null_mut(), move || {
        let ctl = controller_of(c);
        let src = {
            let mut list = ctl.sources.lock().unwrap_or_else(|e| e.into_inner());
            let seq = ctl.doc.next_seq.fetch_add(1, Ordering::SeqCst);
            let src = Arc::new(SourceState {
                seq,
                doc: ctl.doc.clone(),
                track: Mutex::new(None),
                removed: AtomicBool::new(false),
                props: Mutex::new(SourceProps {
                    name: text((*properties).name),
                    persistent_id: text((*properties).persistentID),
                    sample_count: (*properties).sampleCount,
                    sample_rate: (*properties).sampleRate,
                    channels: (*properties).channelCount,
                }),
                host: SyncPtr(ctl.host),
                host_ref: SyncPtr(hostRef),
                reader: Mutex::new(SyncPtr(std::ptr::null_mut())),
                worker: Mutex::new(None),
                joining: AtomicUsize::new(0),
                cancel: AtomicBool::new(false),
                wav: Mutex::new(None),
                failed: AtomicBool::new(false),
                regions: Mutex::new(Vec::new()),
                notes: Mutex::new(Vec::new()),
                tempo_cache: Mutex::new(None),
                detected: Mutex::new(None),
                progress: Mutex::new(ProgressState::default()),
                has_events: AtomicBool::new(false),
                notes_rate: AtomicU64::new(0),
                requested: AtomicBool::new(false),
                hits_changed: AtomicBool::new(false),
                analysis_failed: AtomicBool::new(false),
                wav_len: AtomicU64::new(0),
                audio: Mutex::new(None),
                audio_gen: AtomicU64::new(0),
                reanalyse: AtomicBool::new(false),
                access: AtomicBool::new(false),
                old_wavs: Mutex::new(Vec::new()),
                read_retry_at: Mutex::new(None),
                read_tries: std::sync::atomic::AtomicU32::new(0),
                stale: AtomicBool::new(false),
                content_hash: Mutex::new(None),
                restored_hash: Mutex::new(None),
                restored_count: std::sync::atomic::AtomicI64::new(0),
                repair: AtomicBool::new(false),
                repair_tries: std::sync::atomic::AtomicU32::new(0),
                repair_busy: std::sync::atomic::AtomicU32::new(0),
                repair_late: AtomicBool::new(false),
                repair_late_row: AtomicBool::new(false),
                restore_owed: AtomicBool::new(false),
                requested_at: Mutex::new(None),
                label_role_seen: Mutex::new(None),
                role_touch_pending: AtomicBool::new(false),
                mods: std::sync::atomic::AtomicUsize::new(0),
                alias: std::sync::atomic::AtomicUsize::new(0),
                life: Life::new(),
            });
            list.push(src.clone());
            if let Ok(mut m) = ctl.doc.members.lock() {
                m.push(Arc::downgrade(&src));
            }
            src
        };
        Box::into_raw(Box::new(SyncPtr(src))) as ARAAudioSourceRef
    })
}

unsafe extern "C" fn dc_updateAudioSourceProperties(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    properties: *const ARAAudioSourceProperties,
) {
    guard("updateAudioSourceProperties", (), move || {
        let Some(src) = state_of(audioSourceRef) else { return };
        // #868: a new rate, length or channel count means other samples than the ones that were analysed: the hit times
        // are samples of the analysed audio, so the old cache file and the old events must not be served at the new rate.
        let mut audio_changed = false;
        let (mut old_rate, mut new_rate) = (0.0, 0.0);
        if let Ok(mut p) = src.props.lock() {
            (old_rate, new_rate) = (p.sample_rate, (*properties).sampleRate);
            audio_changed = p.sample_count != (*properties).sampleCount
                || p.sample_rate != (*properties).sampleRate
                || p.channels != (*properties).channelCount;
            p.name = text((*properties).name);
            p.persistent_id = text((*properties).persistentID);
            p.sample_count = (*properties).sampleCount;
            p.sample_rate = (*properties).sampleRate;
            p.channels = (*properties).channelCount;
        };
        if old_rate != new_rate && old_rate > 0.0 && !src.removed.load(Ordering::SeqCst) {
            // #930: the notes are sample positions of the old rate: hide them until the new analysis, and say so
            let _ = src
                .notes_rate
                .compare_exchange(0, old_rate.to_bits(), Ordering::SeqCst, Ordering::SeqCst);
            if src.has_events.load(Ordering::SeqCst) {
                src.hits_changed.store(true, Ordering::SeqCst);
                tell_host_of_failure(&src);
                src.doc.states_changed();
            }
        }
        if audio_changed && !src.removed.load(Ordering::SeqCst) {
            // the new read ends in a round of its own (as after a content update): no round on the old samples now
            restart_audio(&src);
            return;
        }
        touch(&src);
    })
}

/// The regions or the properties of a source that took part in the analysis changed: the
/// document needs a round with fresh snapshots (it runs after the settle time; a change
/// that alters nothing ends in a round that does nothing). `DS_ARA_TOUCH_FAULT=ignore` (the
/// check's fault run) brings back the first version: the change is not seen.
fn touch(src: &Arc<SourceState>) -> bool {
    // a region or a property changed: the page maps the host position with new regions (a source that no
    // round waits for counts, too). A role touch from a name (`touch_with` alone) changes no region.
    src.doc.region_gen.fetch_add(1, Ordering::SeqCst);
    touch_with(src, &|s| {
        send(session(), Msg::Touch(s.doc.clone()));
    })
}

/// [`touch`] with the way the message goes to the worker given (a unit test counts instead of sending).
/// Answers whether a touch was due and made: false for the fault run, a removed source and a source that
/// no round waits for (the first request will take its snapshot).
fn touch_with(src: &Arc<SourceState>, deliver: &dyn Fn(&Arc<SourceState>)) -> bool {
    if crate::test_switch("DS_ARA_TOUCH_FAULT").as_deref() == Ok("ignore") {
        return false;
    }
    if src.removed.load(Ordering::SeqCst) {
        return false;
    }
    if src.requested.load(Ordering::SeqCst) || src.has_events.load(Ordering::SeqCst) {
        deliver(src);
        return true;
    }
    false
}

unsafe fn state_of(audioSourceRef: ARAAudioSourceRef) -> Option<Arc<SourceState>> {
    let ptr = audioSourceRef as *const SyncPtr<Arc<SourceState>>;
    Some((*ptr).0.clone())
}

/// ARA rule: a reader is created and destroyed on the host's main thread. Only the reads
/// run elsewhere.
unsafe fn stop_worker(src: &Arc<SourceState>) {
    // #933: the handle is taken and the lock released BEFORE the join: the reader may wait for a thread that asks
    // `reader_running` for this source. The count rises under the lock, so the read is never seen as ended too early.
    let handle = {
        let mut w = src.worker.lock().unwrap_or_else(|e| e.into_inner());
        let handle = w.take();
        if handle.is_some() {
            src.joining.fetch_add(1, Ordering::SeqCst);
        }
        handle
    };
    if let Some(h) = handle {
        src.cancel.store(true, Ordering::SeqCst);
        let _ = h.join();
        src.cancel.store(false, Ordering::SeqCst);
        src.joining.fetch_sub(1, Ordering::SeqCst);
    }
    destroy_reader(src);
}

unsafe fn destroy_reader(src: &Arc<SourceState>) {
    let reader = src.reader.lock().unwrap_or_else(|e| e.into_inner()).0;
    if reader.is_null() || src.host.0.is_null() {
        return;
    }
    // the host's tables are optional input: a missing table or function is skipped, never unwrapped
    let table = (*src.host.0).audioAccessControllerInterface;
    if table.is_null() {
        return;
    }
    if let Some(destroy) = (*table).destroyAudioReader {
        destroy((*src.host.0).audioAccessControllerHostRef, reader);
        *src.reader.lock().unwrap_or_else(|e| e.into_inner()) = SyncPtr(std::ptr::null_mut());
    }
}

unsafe extern "C" fn dc_destroyAudioSource(c: ARADocumentControllerRef, audioSourceRef: ARAAudioSourceRef) {
    guard("destroyAudioSource", (), move || {
        let ptr = audioSourceRef as *mut SyncPtr<Arc<SourceState>>;
        let src = Box::from_raw(ptr);
        stop_worker(&src.0);
        *src.0.read_retry_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // the fault run keeps the destroyed source (the M1a way)
        if crate::test_switch("DS_ARA_DESTROY_FAULT").as_deref() == Ok("keep") {
            return;
        }
        src.0.removed.store(true, Ordering::SeqCst);
        src.0.life.retry_only.store(false, Ordering::SeqCst); // S4
        src.0.doc.region_gen.fetch_add(1, Ordering::SeqCst);
        // #930: the restore memory of a destroyed source ends: its name is free for the source an undo makes
        {
            let mut memory = src.0.doc.restore_memory.lock().unwrap_or_else(|e| e.into_inner());
            memory.no_result.remove(&src.0.seq);
            memory.pending.retain(|p| p.seq != src.0.seq);
        }
        // the source leaves the controller's list now; its track leaves the project on the
        // worker thread (the service does disk work, never the host's main thread)
        let ctl = controller_of(c);
        let left = {
            let mut list = ctl.sources.lock().unwrap_or_else(|e| e.into_inner());
            list.retain(|s| !Arc::ptr_eq(s, &src.0));
            list.len()
        };
        let msg = Msg::Remove {
            src: src.0.clone(),
            sources_left: left,
            tries: 0,
        };
        if !send(session(), msg) {
            // no worker: nothing was analysed, so no track exists
        }
    })
}

unsafe extern "C" fn dc_enableAudioSourceSamplesAccess(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    enable: ARABool,
) {
    guard("enableAudioSourceSamplesAccess", (), move || {
        let Some(src) = state_of(audioSourceRef) else { return };
        src.access.store(enable != 0, Ordering::SeqCst);
        // T2: the retry of an earlier failed read is void; a new enable gives a new set of tries
        *src.read_retry_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if enable != 0 {
            src.read_tries.store(0, Ordering::SeqCst);
            // the reader is created on the host's main thread; the reads run on the worker
            start_read(&src);
        } else {
            // no read may run after this call returns
            stop_worker(&src);
            leave_for_access_off(&src);
        }
    })
}

/// A read of this source is running now (its thread has not ended, or its join has not returned).
/// Never call it with the source's audio-file lock held (#933).
fn reader_running(src: &Arc<SourceState>) -> bool {
    let w = src.worker.lock().unwrap_or_else(|e| e.into_inner());
    w.as_ref().is_some_and(|h| !h.is_finished()) || src.joining.load(Ordering::SeqCst) > 0
}

/// The sources whose retry of a failed read is due (T2). A time that is due is taken; one whose
/// reader still runs keeps its time (a healthy read is never touched, nothing is joined here); a
/// source whose access is off or that has its audio needs no read. The caller reads again.
fn due_read_retries(sources: &[Arc<SourceState>]) -> Vec<Arc<SourceState>> {
    sources
        .iter()
        .filter(|s| {
            let mut at = s.read_retry_at.lock().unwrap_or_else(|e| e.into_inner());
            if !at.is_some_and(|t| t <= std::time::Instant::now()) || reader_running(s) {
                return false;
            }
            *at = None;
            s.access.load(Ordering::SeqCst) && !has_wav(s) && !s.removed.load(Ordering::SeqCst)
        })
        .cloned()
        .collect()
}

/// #805: plan the retry of a read for the time `at`, and make the host's main thread run it then. The old way ran a due
/// retry only inside `notifyModelUpdates`; Logic Pro never makes that call, so a failed read was never tried again and a
/// press on Retry started nothing. `notifyModelUpdates` stays a second trigger (`due_read_retries` takes the time once, so
/// the two never start the read twice). `DS_ARA_ROUND_FAULT=no-read-kick`: only that call runs the retry (the old way).
fn plan_read_retry(src: &Arc<SourceState>, at: std::time::Instant) {
    *src.read_retry_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(at);
    if crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() == Ok("no-read-kick") {
        return;
    }
    main_thread_after(at.saturating_duration_since(std::time::Instant::now()), src.clone());
}

/// The retry of this source is due now: start its read (on the calling thread, which must be the host's main thread).
/// Returns whether a read was started. A time that is not due, a running reader, a source that has its audio, one whose
/// access is off or that is gone start nothing; a second call after the first finds no time (never a double start).
fn kick_due_read(src: &Arc<SourceState>) -> bool {
    if due_read_retries(std::slice::from_ref(src)).is_empty() {
        return false;
    }
    guard("read-retry", (), || unsafe { start_read(src) });
    true
}

#[cfg(all(target_os = "macos", not(test)))]
mod main_queue {
    use super::*;
    use std::ffi::c_void;
    extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_time(when: u64, delta: i64) -> u64;
        fn dispatch_after_f(when: u64, queue: *const c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
    }
    extern "C" fn run(ctx: *mut c_void) {
        let src = unsafe { Box::from_raw(ctx as *mut Arc<SourceState>) };
        kick_due_read(&src);
    }
    pub fn after(delay: std::time::Duration, src: Arc<SourceState>) {
        let ctx = Box::into_raw(Box::new(src)) as *mut c_void;
        unsafe {
            let when = dispatch_time(0, delay.as_nanos().min(i64::MAX as u128) as i64); // DISPATCH_TIME_NOW + delay
            dispatch_after_f(when, std::ptr::addr_of!(_dispatch_main_q), ctx, run);
        }
    }
}

/// Run `kick_due_read` for `src` on the main dispatch queue after `delay` (macOS; a unit test and other systems have no
/// main queue: nothing is planned there, `notifyModelUpdates` stays the trigger).
fn main_thread_after(delay: std::time::Duration, src: Arc<SourceState>) {
    #[cfg(all(target_os = "macos", not(test)))]
    main_queue::after(delay, src);
    #[cfg(not(all(target_os = "macos", not(test))))]
    {
        let _ = (delay, src);
    }
}

/// The reader is created on the calling (the host's main) thread and the reads run on
/// their own thread (the ARA rule). A source that has its WAV is not read again; one whose
/// read is still running is left alone; one whose read failed is read again.
unsafe fn start_read(src: &Arc<SourceState>) {
    if src.host.0.is_null() || has_wav(src) || reader_running(src) {
        return;
    }
    // a finished read that failed leaves its reader and its thread: clear them first
    stop_worker(src);
    src.failed.store(false, Ordering::SeqCst);
    let table = (*src.host.0).audioAccessControllerInterface;
    let create = if table.is_null() {
        None
    } else {
        (*table).createAudioReaderForSource
    };
    let Some(create) = create else {
        // no reader can be made: the read failed, and the worker is told (the round of the
        // document must not wait for this source)
        src.failed.store(true, Ordering::SeqCst);
        session().log(
            json!({"event": "read", "name": src.props().name, "read_ok": false, "why": "the host has no createAudioReaderForSource"})
                .to_string(),
        );
        send(
            session(),
            Msg::Failed(src.clone(), src.audio_gen.load(Ordering::SeqCst)),
        );
        return;
    };
    let reader = create((*src.host.0).audioAccessControllerHostRef, src.host_ref.0, 0);
    *src.reader.lock().unwrap_or_else(|e| e.into_inner()) = SyncPtr(reader);
    let s = session();
    // before the reader thread starts, so the worker hears of the read before it hears that the
    // audio is here
    src.life.read_started.store(now1(), Ordering::SeqCst);
    src.life.read_progress.store(now1(), Ordering::SeqCst); // M1d4: a read with no progress for 120 s is shown as failed
    send(s, Msg::Reading(src.clone()));
    let worker_src = src.clone();
    let gen = src.audio_gen.load(Ordering::SeqCst);
    // `DS_ARA_SCENARIO=no-reader-thread`: the reader thread cannot be made
    let spawned = if crate::test_switch("DS_ARA_SCENARIO").as_deref() == Ok("no-reader-thread") {
        Err(std::io::Error::other("test: no reader thread"))
    } else {
        std::thread::Builder::new()
            .name(format!("drumspike-ara-read-{}", src.seq))
            .spawn(move || read_source(worker_src, s, gen))
    };
    if spawned.is_err() && crate::test_switch("DS_ARA_ROUND_FAULT").as_deref() != Ok("no-spawn-failed") {
        // neither `Ready` nor `Failed` would follow: the source would wait for its audio until the
        // deadline and be named late. The read failed: say so at once.
        src.failed.store(true, Ordering::SeqCst);
        send(s, Msg::Failed(src.clone(), src.audio_gen.load(Ordering::SeqCst)));
    }
    if let Ok(mut w) = src.worker.lock() {
        *w = spawned.ok();
    }
}

/// What one read gave: whether it worked, the hash of the samples, and its time.
struct ReadOutcome {
    ok: bool,
    /// #805: why a read failed (empty when it worked): the row of the failed read names it.
    why: String,
    hash: u64,
    /// #640: the samples, kept for the playback renderer.
    audio: Option<Arc<render::SourceAudio>>,
}

/// The reader thread: read every sample through the host's audio access controller,
/// write the source's WAV into the cache folder block by block, hash the samples on the
/// way, and tell the worker. The read runs inside the panic guard: a panic ends the read
/// as a failure (the worker is told, the round of the document does not wait for the
/// source), it never ends the thread without a message.
/// `gen` is the generation of the audio when the read was STARTED (on the host's thread): a thread
/// that starts late must not take the generation of a later update.
fn read_source(src: Arc<SourceState>, s: &'static Session, gen: u64) {
    let started = std::time::Instant::now();
    let props = src.props();
    let (count, rate, ch) = (props.sample_count, props.sample_rate, props.channels.max(1) as usize);
    let dest = src.doc.wav_path(src.seq, &props.name, gen);
    let body_src = src.clone();
    let body_dest = dest.clone();
    let unguarded = crate::test_switch("DS_ARA_GUARD_FAULT").as_deref() == Ok("off");
    let body = move || read_samples(&body_src, &body_dest, count, rate, ch);
    let outcome = if unguarded {
        Some(body())
    } else {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).ok()
    };
    let ms = started.elapsed().as_millis() as u64;
    let panicked = outcome.is_none();
    if panicked {
        eprintln!("drumspike-ara: caught panic in the reader thread");
        s.log(json!({"event": "reader_panic", "name": props.name}).to_string());
    }
    let outcome = outcome.unwrap_or(ReadOutcome {
        ok: false,
        why: "panic in the reader thread".to_string(),
        hash: 0,
        audio: None,
    });
    let mut outcome = outcome;
    let mut dest = dest;
    if outcome.ok {
        // commit under the lock the snapshots and the content update use, and only for the live
        // generation: a content update that came while this read ran has raised it (T3), and
        // the file is of the old audio
        let kept = {
            let mut w = src.wav.lock().unwrap_or_else(|e| e.into_inner());
            let live = src.audio_gen.load(Ordering::SeqCst) == gen;
            if live {
                src.wav_len
                    .store(wav::file_len(count.max(0) as usize, ch as u16), Ordering::SeqCst);
                // #805: a restore that ran meanwhile took the stored id: the file goes to the audio folder of the id the
                // document has now (the folder of the temporary id is taken away when the last read of it has ended)
                let now_dest = src.doc.wav_path(src.seq, &props.name, gen);
                if now_dest != dest
                    && now_dest.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok())
                    && std::fs::rename(&dest, &now_dest).is_ok()
                {
                    dest = now_dest;
                }
                *w = Some(dest.clone());
                *src.content_hash.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome.hash);
                *src.audio.lock().unwrap_or_else(|e| e.into_inner()) = outcome.audio.take();
            }
            live
        };
        if !kept {
            let _ = std::fs::remove_file(&dest);
            outcome.ok = false;
            outcome.why = "the audio was replaced while the read ran (an older generation)".to_string();
        } else {
            src.doc.rebuild_renderers(); // #640: a clip that waited for this audio plays from now on
        }
    }
    // #805: a restore that left the folder of the temporary id for this read finishes it now
    let pending = src.doc.temp_pending.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(old) = pending {
        s.drop_temp_folder(&src.doc, &old, &src.doc.id(), Some(&src));
    }
    if outcome.ok {
        s.log(format!(
            "{{\"event\":\"read\",\"name\":{:?},\"sample_count\":{},\"sample_rate\":{},\"channels\":{},\"read_ok\":true,\"fnv64\":\"{:016x}\",\"wav\":{:?},\"ms\":{},\"caller_thread\":\"main\",\"reader_thread\":\"{:?}\"}}",
            props.name,
            count,
            rate,
            ch,
            outcome.hash,
            dest.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            ms,
            std::thread::current().id()
        ));
        src.read_tries.store(0, Ordering::SeqCst);
        // the files of the older generations stay until a round has moved the track to this one (T4)
        corrupt_for_scenario(&src, &dest);
        send(s, Msg::Ready(src));
    } else {
        src.failed.store(true, Ordering::SeqCst);
        s.log(format!(
            "{{\"event\":\"read\",\"name\":{:?},\"read_ok\":false,\"why\":{:?}}}",
            props.name, outcome.why
        ));
        send(s, Msg::Failed(src, gen));
    }
}

/// `DS_ARA_SCENARIO=corrupt-wav:<n>` (the check's scenario switch): after the read of the
/// source with the creation index `n` the plugin writes garbage over the first bytes of its
/// WAV (the size stays), so the service cannot read that track.
fn corrupt_for_scenario(src: &Arc<SourceState>, dest: &std::path::Path) {
    let Ok(v) = crate::test_switch("DS_ARA_SCENARIO") else {
        return;
    };
    if v.strip_prefix("corrupt-wav:").and_then(|n| n.parse::<usize>().ok()) != Some(src.seq) {
        return;
    }
    use std::io::{Seek, Write};
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(dest) {
        let _ = f.seek(std::io::SeekFrom::Start(0));
        let _ = f.write_all(b"NOTAWAVE-NOTAWAVE-NOTAWAVE");
    }
}

/// The samples of one source into its WAV (the body of the reader thread).
fn read_samples(src: &Arc<SourceState>, dest: &std::path::Path, count: i64, rate: f64, ch: usize) -> ReadOutcome {
    let hash = std::cell::Cell::new(0xcbf29ce484222325u64);
    // #640: the samples stay in memory for the playback renderer (planar, one vector per channel)
    let kept = std::cell::RefCell::new(vec![Vec::<f32>::with_capacity(count.max(0) as usize); ch]);
    test_panic("reader");
    let result = (|| -> Result<(), String> {
        let mut writer = wav::WavWriter::create(dest, rate as u32, ch as u16, count.max(0) as usize)
            .map_err(|e| format!("writer: cannot create the WAV file: {e}"))?;
        if src.host.0.is_null() {
            return Err("no host".to_string());
        }
        let table = unsafe { (*src.host.0).audioAccessControllerInterface };
        if table.is_null() {
            return Err("the host has no audio access controller interface".to_string());
        }
        let iface = unsafe { &*table };
        let Some(read_samples) = iface.readAudioSamples else {
            return Err("the host has no readAudioSamples".to_string());
        };
        let ctl = unsafe { (*src.host.0).audioAccessControllerHostRef };
        let reader = src.reader.lock().unwrap_or_else(|e| e.into_inner()).0;
        if reader.is_null() {
            return Err("reader null (createAudioReaderForSource gave none)".to_string());
        }
        const BLOCK: usize = 65536;
        let mut bufs: Vec<Vec<f32>> = (0..ch).map(|_| vec![0f32; BLOCK]).collect();
        let mut pos = 0i64;
        while pos < count && !src.cancel.load(Ordering::SeqCst) {
            let n = BLOCK.min((count - pos).max(0) as usize);
            if n == 0 {
                break;
            }
            let ptrs: Vec<*mut c_void> = bufs.iter_mut().map(|b| b.as_mut_ptr() as *mut c_void).collect();
            let read = unsafe { read_samples(ctl, reader, pos, n as i64, ptrs.as_ptr()) };
            if read == 0 {
                return Err(format!("readAudioSamples returned 0 at position {pos} of {count}"));
            }
            src.life.read_progress.store(now1(), Ordering::SeqCst);
            {
                let mut k = kept.borrow_mut();
                for (c, b) in bufs.iter().enumerate() {
                    k[c].extend_from_slice(&b[..n]);
                }
            }
            let mut inter = Vec::with_capacity(n * ch);
            for i in 0..n {
                for b in bufs.iter() {
                    let v = b[i];
                    inter.push(v);
                    let mut h = hash.get();
                    for byte in v.to_le_bytes() {
                        h = (h ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                    }
                    hash.set(h);
                }
            }
            if let Err(e) = writer.write_interleaved_f32(&inter) {
                return Err(format!("writer: write failed at position {pos} of {count}: {e}"));
            }
            pos += n as i64;
        }
        // a read that was cancelled is no finished file: the temporary is never committed
        if src.cancel.load(Ordering::SeqCst) {
            return Err(format!("cancelled at position {pos} of {count}"));
        }
        writer.commit().map_err(|e| format!("writer: commit failed: {e}"))
    })();
    let (ok, why) = match result {
        Ok(()) => (true, String::new()),
        Err(w) => (false, w),
    };
    ReadOutcome {
        ok,
        why,
        hash: hash.get(),
        audio: ok.then(|| {
            Arc::new(render::SourceAudio {
                rate,
                channels: kept.into_inner(),
            })
        }),
    }
}

unsafe extern "C" fn dc_requestAudioSourceContentAnalysis(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    _n: ARASize,
    _types: *const ARAContentType,
) {
    guard("requestAudioSourceContentAnalysis", (), move || {
        let s = session();
        // the caller thread goes into the report: the gate proves that the analysis does
        // not run on it (finding 4 of the review)
        let name = state_of(audioSourceRef).map(|src| src.props().name).unwrap_or_default();
        s.log(format!(
            "{{\"event\":\"request\",\"name\":{:?},\"thread\":\"{:?}\",\"unix_ns\":\"{}\"}}",
            name,
            std::thread::current().id(),
            now_ns()
        ));
        let Some(src) = state_of(audioSourceRef) else { return };
        src.requested.store(true, Ordering::SeqCst);
        // T1: a source that failed for good (new audio, no retry left) reads again on a request
        // while the samples access is on
        if src.reanalyse.load(Ordering::SeqCst) && src.access.load(Ordering::SeqCst) {
            src.read_tries.store(0, Ordering::SeqCst);
            start_read(&src);
        }
        if s.fault {
            return; // the fault switch runs the job inside process instead
        }
        // #959: on the caller's thread, so that a request that comes while a round runs is seen as one
        if needs_analysis(&src) {
            s.pace().request(std::time::Instant::now());
        }
        send(s, Msg::Request(src));
    })
}

/// The analysis of a source is not over for the host: it has no result and did not fail, or new samples wait for their
/// analysis. A failed or cancelled analysis (the samples access went off) is over, so the host never waits for ever.
fn analysis_incomplete(src: &SourceState) -> bool {
    let failed = src.analysis_failed.load(Ordering::SeqCst);
    !(src.has_events.load(Ordering::SeqCst) || failed) || (src.reanalyse.load(Ordering::SeqCst) && !failed)
}

/// #867: what the host was told about the analysis of one source.
#[derive(Default)]
struct ProgressState {
    /// `Started` went out and `Completed` did not yet.
    active: bool,
    /// The last value sent (the values never fall).
    last: f32,
    /// An `Updated` went out since `Started`.
    updated: bool,
}

/// #867: the rows (state, value) to tell the host now, given whether the analysis is incomplete and how far it is
/// (`value`, 0 to 1). `Started` (0), then `Updated` with a value that never falls (one at least, also when the analysis
/// ends before the next call), then `Completed` (1) when the analysis is over, whether it gave a result, failed or was
/// cancelled: the host needs the two ends balanced. `skip_completed` is the check's fault run.
fn progress_step(
    st: &mut ProgressState,
    incomplete: bool,
    value: f32,
    skip_completed: bool,
) -> Vec<(ARAAnalysisProgressState, f32)> {
    let mut rows = Vec::new();
    let value = value.clamp(0.0, 0.99);
    if incomplete {
        if !st.active {
            st.active = true;
            st.updated = false;
            st.last = 0.0;
            rows.push((kARAAnalysisProgressStarted as ARAAnalysisProgressState, 0.0));
        }
        if !st.updated || value > st.last {
            st.last = st.last.max(value);
            st.updated = true;
            rows.push((kARAAnalysisProgressUpdated as ARAAnalysisProgressState, st.last));
        }
    } else if st.active {
        st.active = false;
        if !st.updated {
            rows.push((
                kARAAnalysisProgressUpdated as ARAAnalysisProgressState,
                st.last.max(0.99),
            ));
        }
        if !skip_completed {
            rows.push((kARAAnalysisProgressCompleted as ARAAnalysisProgressState, 1.0));
        }
    }
    rows
}

/// #867: tell the host how far the analysis of every source is (`notifyAudioSourceAnalysisProgress`). Only inside
/// `notifyModelUpdates` (the host's main thread: the ARA rule for every call into the model update controller), never from
/// the audio thread or a worker; the workers only change the flags this reads. A host that never calls
/// `notifyModelUpdates` gets its analysis all the same, without progress.
unsafe fn send_progress(ctl: &Controller) {
    let host = ctl.host;
    if host.is_null() {
        return;
    }
    let declared = std::ptr::addr_of!((*host).structSize).read_unaligned();
    let end = std::mem::offset_of!(ARADocumentControllerHostInstance, modelUpdateControllerInterface)
        + std::mem::size_of::<usize>();
    if declared < end {
        return;
    }
    let iface = std::ptr::addr_of!((*host).modelUpdateControllerInterface).read_unaligned();
    let host_ref = std::ptr::addr_of!((*host).modelUpdateControllerHostRef).read_unaligned();
    if iface.is_null() {
        return;
    }
    let Some(call) = (*iface).notifyAudioSourceAnalysisProgress else {
        return;
    };
    let skip_completed = crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("no-completed");
    let list: Vec<Arc<SourceState>> = ctl.sources.lock().map(|l| l.clone()).unwrap_or_default();
    for s in list {
        if s.removed.load(Ordering::SeqCst) {
            continue; // the host destroys it: no call about a source that goes away
        }
        let value = if has_wav(&s) { 0.5 } else { 0.1 };
        let rows = match s.progress.lock() {
            Ok(mut st) => progress_step(&mut st, analysis_incomplete(&s), value, skip_completed),
            Err(_) => continue,
        };
        for (state, v) in rows {
            call(host_ref, s.host_ref.0, state, v);
        }
    }
}

unsafe extern "C" fn dc_isAudioSourceContentAnalysisIncomplete(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    _t: ARAContentType,
) -> ARABool {
    guard("isAudioSourceContentAnalysisIncomplete", 1, move || {
        let Some(src) = state_of(audioSourceRef) else { return 1 };
        // incomplete until the source has a result or its analysis ended without one (a failed
        // round, a track the service could not analyse): the host never waits for ever, and a
        // new request tries again
        analysis_incomplete(&src) as ARABool
    })
}

unsafe extern "C" fn dc_isAudioSourceContentAvailable(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    t: ARAContentType,
) -> ARABool {
    guard("isAudioSourceContentAvailable", 0, move || {
        let Some(src) = state_of(audioSourceRef) else { return 0 };
        content_available(&src, t) as ARABool
    })
}

unsafe extern "C" fn dc_getAudioSourceContentGrade(
    _c: ARADocumentControllerRef,
    s: ARAAudioSourceRef,
    t: ARAContentType,
) -> ARAContentGrade {
    guard("getAudioSourceContentGrade", 0, move || {
        if t == kARAContentTypeNotes as ARAContentType {
            state_of(s).map_or(kARAContentGradeDetected as ARAContentGrade, |src| notes_grade(&src))
        } else {
            kARAContentGradeDetected as ARAContentGrade
        }
    })
}

/// #854: the two content types of the tempo.
fn is_tempo_type(t: ARAContentType) -> bool {
    t == kARAContentTypeTempoEntries as ARAContentType || t == kARAContentTypeBarSignatures as ARAContentType
}

/// #854: the grade of a content type: detected for the tempo, none for the types the plugin has not; the notes have the
/// grade of their source (#1031).
fn content_grade(src: Option<&SourceState>, t: ARAContentType) -> ARAContentGrade {
    if t == kARAContentTypeNotes as ARAContentType {
        src.map_or(kARAContentGradeDetected as ARAContentGrade, notes_grade)
    } else if is_tempo_type(t) {
        kARAContentGradeDetected as ARAContentGrade
    } else {
        0
    }
}

/// #1031: the grade of the notes of a source: adjusted while an edit of the user is in force, else detected.
/// (`DS_ARA_GRADE_FAULT=always-detected`, the fault run: the way before.)
fn notes_grade(src: &SourceState) -> ARAContentGrade {
    let fault = crate::test_switch("DS_ARA_GRADE_FAULT").as_deref() == Ok("always-detected");
    if !fault && user_edit_in_force(src) {
        kARAContentGradeAdjusted as ARAContentGrade
    } else {
        kARAContentGradeDetected as ARAContentGrade
    }
}

/// #1031: whether the hits of the source hold an edit of the user (see [`service::edit_in_force`]). A follower has the
/// hits of its leader and no detected list of its own, so the leader answers for it.
fn user_edit_in_force(src: &SourceState) -> bool {
    let Some(own) = src.track.lock().ok().and_then(|t| t.clone()) else {
        return false;
    };
    let members: Vec<Arc<SourceState>> = src
        .doc
        .members
        .lock()
        .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
        .unwrap_or_default();
    // the order of the locks of a store: events, then settings, then the list of a source
    let events = src.doc.events.lock().unwrap_or_else(|e| e.into_inner());
    let settings = src.doc.settings.lock().unwrap_or_else(|e| e.into_inner());
    let leader = settings
        .get(&own)
        .and_then(|s| s["follows"].as_str())
        .filter(|f| !f.is_empty());
    let track = leader.unwrap_or(&own);
    let Some(list) = events.get(track).and_then(Value::as_array) else {
        return false;
    };
    let detected = match leader {
        None => src.detected.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        Some(_) => members
            .iter()
            .find(|s| s.track.lock().is_ok_and(|t| t.as_deref() == Some(track)))
            .and_then(|s| s.detected.lock().unwrap_or_else(|e| e.into_inner()).clone()),
    };
    service::edit_in_force(list, detected.as_deref())
}

/// #854: a detection with its input: the notes, the rate and the role it was computed from, and the result.
type TempoCache = (Vec<[f64; 2]>, f64, Option<String>, Option<TempoInfo>);

/// #854: the tempo that the detection finds in the hits of a source.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TempoInfo {
    /// Whole BPM (the owner rule).
    bpm: f64,
    /// Bar 1 beat 1 in seconds of the source.
    bar1_s: f64,
    /// The meter.
    numerator: i32,
    denominator: i32,
}

/// #854: the tempo of the drum hits `[sample, volume]` of a source (`role`: the role of its track, when the DAW name gave one),
/// by `drumspike_core::tempo_detect` (the Detect Tempo of the app); `None` when the detection finds no tempo (too few hits).
/// A constant tempo: the start tempo of the detection, whole BPM.
fn detect_tempo(hits: &[[f64; 2]], rate: f64, role: Option<&str>) -> Option<TempoInfo> {
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let voice = drumspike_core::tempo_detect::BeatVoice::from_name(role.unwrap_or("other"));
    let mut list: Vec<drumspike_core::tempo_detect::Hit> = hits
        .iter()
        .filter(|[sample, volume]| sample.is_finite() && volume.is_finite())
        .map(|[sample, volume]| drumspike_core::tempo_detect::Hit {
            t: sample / rate,
            role: voice,
            v: (volume * 127.0).clamp(1.0, 127.0),
        })
        .collect();
    list.sort_by(|a, b| a.t.total_cmp(&b.t));
    let d = drumspike_core::tempo_detect::detect(&list, &drumspike_core::tempo_detect::DetectParams::default()).ok()?;
    let bpm = d.map.bpm.round();
    (bpm.is_finite() && bpm > 0.0 && d.bar1_s.is_finite() && d.bar1_s >= 0.0).then_some(TempoInfo {
        bpm,
        bar1_s: d.bar1_s,
        numerator: i32::from(d.meter.0),
        denominator: i32::from(d.meter.1),
    })
}

/// #854: the tempo entries and the bar signatures of a tempo, with `at` mapping a time of the source (seconds) to the time
/// of the reader. Quarter 0 is bar 1. Two entries (a constant tempo): bar 1, and the end of the last bar that holds the audio
/// (`length_s` long). One bar signature at quarter 0.
fn tempo_content(
    info: &TempoInfo,
    length_s: f64,
    at: &dyn Fn(f64) -> f64,
) -> (Vec<ARAContentTempoEntry>, Vec<ARAContentBarSignature>) {
    let quarter_s = 60.0 / info.bpm;
    let bar_quarters = f64::from(info.numerator) * 4.0 / f64::from(info.denominator.max(1));
    let bar_s = bar_quarters * quarter_s;
    let bars = if length_s > info.bar1_s {
        ((length_s - info.bar1_s) / bar_s).ceil().max(1.0)
    } else {
        1.0
    };
    let end_quarters = bars * bar_quarters;
    let tempi = vec![
        ARAContentTempoEntry {
            timePosition: at(info.bar1_s),
            quarterPosition: 0.0,
        },
        ARAContentTempoEntry {
            timePosition: at(info.bar1_s + end_quarters * quarter_s),
            quarterPosition: end_quarters,
        },
    ];
    let signatures = vec![ARAContentBarSignature {
        numerator: info.numerator,
        denominator: info.denominator,
        position: 0.0,
    }];
    (tempi, signatures)
}

/// #930: the notes are those of another sample rate than the source has now: their times would be wrong.
fn notes_hidden(src: &SourceState) -> bool {
    let bits = src.notes_rate.load(Ordering::SeqCst);
    bits != 0 && f64::from_bits(bits) != src.props().sample_rate
}

/// #854: the tempo of a source, when the detection finds one in its notes.
fn source_tempo(src: &SourceState) -> Option<TempoInfo> {
    if !src.has_events.load(Ordering::SeqCst) || notes_hidden(src) {
        return None;
    }
    let hits: Vec<[f64; 2]> = src.notes.lock().map(|n| n.clone()).unwrap_or_default();
    // the role of the track (the user's or the guess of the round), else the one the DAW name gives
    let track = src.track.lock().ok().and_then(|t| t.clone());
    let role = track
        .and_then(|name| {
            src.doc
                .settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&name)
                .and_then(|st| st.get("role"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| {
            src.label_role_seen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .map(str::to_string)
        });
    let rate = src.props().sample_rate;
    let mut cache = src.tempo_cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((h, r, ro, info)) = cache.as_ref() {
        if *h == hits && *r == rate && *ro == role {
            return *info;
        }
    }
    let info = detect_tempo(&hits, rate, role.as_deref());
    *cache = Some((hits, rate, role, info));
    info
}

/// #854: is a content type available for a source: the notes when it has a result, the tempo when the detection found one.
fn content_available(src: &SourceState, t: ARAContentType) -> bool {
    if t == kARAContentTypeNotes as ARAContentType {
        src.has_events.load(Ordering::SeqCst) && !notes_hidden(src)
    } else if is_tempo_type(t) {
        source_tempo(src).is_some()
    } else {
        false
    }
}

/// #854: the tempo content of a source in source time (`None`: no tempo found).
fn source_tempo_content(
    src: &SourceState,
    _range: Option<(f64, f64)>,
) -> Option<(Vec<ARAContentTempoEntry>, Vec<ARAContentBarSignature>)> {
    let info = source_tempo(src)?;
    let p = src.props();
    let length = if p.sample_rate > 0.0 {
        p.sample_count as f64 / p.sample_rate
    } else {
        0.0
    };
    Some(tempo_content(&info, length, &|t| t))
}

/// #854: the tempo content of a playback region in song time, by the time mapping of the notes of #852
/// (`start_play + (t - start_mod) * k`). `DS_ARA_CONTENT_FAULT=tempo-time` gives it in source time (the check's fault run).
fn region_tempo_content(
    src: &SourceState,
    id: u64,
) -> Option<(Vec<ARAContentTempoEntry>, Vec<ARAContentBarSignature>)> {
    let info = source_tempo(src)?;
    let (rec, play_len) = region_rec_of(src, id)?;
    let p = src.props();
    let length = if p.sample_rate > 0.0 {
        p.sample_count as f64 / p.sample_rate
    } else {
        0.0
    };
    let source_time = crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("tempo-time");
    Some(region_tempo(&info, length, &rec, play_len, source_time))
}

/// The mapping of [`region_tempo_content`] on plain values.
fn region_tempo(
    info: &TempoInfo,
    length_s: f64,
    rec: &service::RegionRec,
    play_len: f64,
    source_time: bool,
) -> (Vec<ARAContentTempoEntry>, Vec<ARAContentBarSignature>) {
    let k = if rec.dur_mod > 0.0 && play_len > 0.0 {
        play_len / rec.dur_mod
    } else {
        1.0
    };
    tempo_content(info, length_s, &|t| {
        if source_time {
            t
        } else {
            rec.start_play + (t - rec.start_mod) * k
        }
    })
}

fn note_of(sample: f64, volume: f64, rate: f64) -> ARAContentNote {
    ARAContentNote {
        frequency: kARAInvalidFrequency as f32,
        pitchNumber: kARAInvalidPitchNumber,
        volume: volume as f32,
        startPosition: sample / rate,
        attackDuration: 0.0,
        noteDuration: 0.01,
        signalDuration: 0.01,
    }
}

unsafe extern "C" fn dc_createAudioSourceContentReader(
    _c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    t: ARAContentType,
    range: *const ARAContentTimeRange,
) -> ARAContentReaderRef {
    guard("createAudioSourceContentReader", std::ptr::null_mut(), move || {
        let Some(src) = state_of(audioSourceRef) else {
            return Box::into_raw(Box::new(Reader::empty())) as ARAContentReaderRef;
        };
        // #854: the tempo types of the source (source time; the event count of the notes is the one of the log row)
        if is_tempo_type(t) {
            return Box::into_raw(Box::new(Reader::of_tempo(
                t,
                source_tempo_content(&src, time_range(range)),
            ))) as ARAContentReaderRef;
        }
        let notes = source_notes(&src, time_range(range));
        let s = session();
        s.log(format!(
            "{{\"event\":\"notes\",\"name\":{:?},\"count\":{}}}",
            src.props().name,
            notes.len()
        ));
        Box::into_raw(Box::new(Reader::of_notes(notes))) as ARAContentReaderRef
    })
}

/// #852: the time range a host gave for a reader as `(start, duration)`; None (no range, or a NULL pointer) is all.
unsafe fn time_range(r: *const ARAContentTimeRange) -> Option<(f64, f64)> {
    if r.is_null() {
        return None;
    }
    let start = std::ptr::addr_of!((*r).start).read_unaligned();
    let duration = std::ptr::addr_of!((*r).duration).read_unaligned();
    Some((start, duration))
}

/// #852: a note intersects a time range when it starts before the end of the range and ends after its start.
/// No range keeps every note.
fn note_in_range(n: &ARAContentNote, range: Option<(f64, f64)>) -> bool {
    match range {
        None => true,
        Some((start, duration)) => n.startPosition < start + duration && n.startPosition + n.noteDuration > start,
    }
}

/// The notes of a source in source time, the ones that intersect `range` (source time).
fn source_notes(src: &SourceState, range: Option<(f64, f64)>) -> Vec<ARAContentNote> {
    if notes_hidden(src) {
        return Vec::new();
    }
    let rate = src.props().sample_rate;
    src.notes
        .lock()
        .map(|n| {
            n.iter()
                .map(|[sample, volume]| note_of(*sample, *volume, rate))
                .filter(|note| note_in_range(note, range))
                .collect()
        })
        .unwrap_or_default()
}

/// #852: the notes of one playback region in song time. A note is a hit of the source inside the clip
/// `[start_mod, start_mod + dur_mod)`; its time is `start_play + (t - start_mod) * k` with `k` the stretch of the host
/// (playback length / modification length). The notes that intersect `range` (playback time) are kept.
/// `DS_ARA_CONTENT_FAULT=source-time` gives the notes in source time (the check's fault run).
fn region_notes_of(src: &SourceState, id: u64, range: Option<(f64, f64)>) -> Vec<ARAContentNote> {
    let Some((rec, play_len)) = region_rec_of(src, id) else {
        return Vec::new();
    };
    if notes_hidden(src) {
        return Vec::new();
    }
    let rate = src.props().sample_rate;
    let source_time = crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("source-time");
    let hits: Vec<[f64; 2]> = src.notes.lock().map(|n| n.clone()).unwrap_or_default();
    // #876 (the check's fault run): the end of the clip is inclusive by a nanosecond, so a hit on the split point is in both parts
    let mut rec = rec;
    if crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() == Ok("split-edge") {
        rec.dur_mod += 1e-9;
    }
    region_notes(&hits, rate, &rec, play_len, range, source_time)
}

/// #878 (the check's fault runs, `DS_ARA_CONTENT_FAULT`): `resize-edge` leaves out the hit exactly on the start of a trimmed clip;
/// `stretch-edge` takes the end of the clip in song time, so the end of a stretched clip is not the end of its audio.
fn clip_edge_fault(rec: &service::RegionRec, k: f64) -> (bool, f64) {
    match crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() {
        Ok("resize-edge") => (true, rec.dur_mod),
        Ok("stretch-edge") => (false, rec.dur_mod * k),
        _ => (false, rec.dur_mod),
    }
}

/// #852: the clip of a region of a source and the length that the host plays it (the clip's own length when it gave none).
fn region_rec_of(src: &SourceState, id: u64) -> Option<(service::RegionRec, f64)> {
    let rec = src
        .regions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|slot| slot.id == id)
        .map(|slot| slot.rec)?;
    let play_len = src
        .doc
        .play_len
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
        .unwrap_or(rec.dur_mod);
    Some((rec, play_len))
}

/// The mapping of [`region_notes_of`] on plain values (`hits` are `[sample, volume]` of the source).
fn region_notes(
    hits: &[[f64; 2]],
    rate: f64,
    rec: &service::RegionRec,
    play_len: f64,
    range: Option<(f64, f64)>,
    source_time: bool,
) -> Vec<ARAContentNote> {
    if !rec.dur_mod.is_finite() || rec.dur_mod <= 0.0 || !rate.is_finite() || rate <= 0.0 {
        return Vec::new();
    }
    let k = if play_len > 0.0 { play_len / rec.dur_mod } else { 1.0 };
    let (start_open, dur) = clip_edge_fault(rec, k);
    hits.iter()
        .filter_map(|[sample, volume]| {
            let t = sample / rate;
            if t < rec.start_mod || (start_open && t <= rec.start_mod) || t >= rec.start_mod + dur {
                return None;
            }
            let mut note = note_of(*sample, *volume, rate);
            if !source_time {
                note.startPosition = rec.start_play + (t - rec.start_mod) * k;
                note.noteDuration *= k;
                note.signalDuration *= k;
            }
            note_in_range(&note, range).then_some(note)
        })
        .collect()
}

/// #852: the source of a modification (by the creation index it carries).
unsafe fn modification_source(c: ARADocumentControllerRef, m: ARAAudioModificationRef) -> Option<Arc<SourceState>> {
    if m.is_null() {
        return None;
    }
    let seq = (*(m as *mut Modification)).seq;
    controller_of(c)
        .sources
        .lock()
        .ok()
        .and_then(|l| l.iter().find(|s| s.seq == seq).cloned())
}

unsafe extern "C" fn dc_getContentReaderEventCount(_c: ARADocumentControllerRef, r: ARAContentReaderRef) -> ARAInt32 {
    guard("getContentReaderEventCount", 0, move || {
        let reader: &Reader = &*(r as *mut Reader);
        reader.len() as ARAInt32
    })
}

unsafe extern "C" fn dc_getContentReaderDataForEvent(
    _c: ARADocumentControllerRef,
    r: ARAContentReaderRef,
    i: ARAInt32,
) -> *const c_void {
    guard("getContentReaderDataForEvent", std::ptr::null(), move || {
        let reader: &Reader = &*(r as *mut Reader);
        let i = i as usize;
        // #854: the event of the type of the reader (the host asks for an index below the count)
        if reader.kind == kARAContentTypeTempoEntries as ARAContentType {
            reader
                .tempi
                .get(i)
                .map_or(std::ptr::null(), |e| e as *const ARAContentTempoEntry as *const c_void)
        } else if reader.kind == kARAContentTypeBarSignatures as ARAContentType {
            reader.bars.get(i).map_or(std::ptr::null(), |e| {
                e as *const ARAContentBarSignature as *const c_void
            })
        } else {
            reader
                .notes
                .get(i)
                .map_or(std::ptr::null(), |e| e as *const ARAContentNote as *const c_void)
        }
    })
}

unsafe extern "C" fn dc_destroyContentReader(_c: ARADocumentControllerRef, r: ARAContentReaderRef) {
    guard("destroyContentReader", (), move || {
        drop(Box::from_raw(r as *mut Reader));
    })
}

unsafe extern "C" fn dc_createAudioModification(
    c: ARADocumentControllerRef,
    audioSourceRef: ARAAudioSourceRef,
    h: ARAAudioModificationHostRef,
    _p: *const ARAAudioModificationProperties,
) -> ARAAudioModificationRef {
    guard("createAudioModification", std::ptr::null_mut(), move || {
        let st = state_of(audioSourceRef);
        let seq = st.as_ref().map(|s| s.seq).unwrap_or(usize::MAX);
        let src = st.as_ref().map(Arc::downgrade).unwrap_or_default();
        count_modification(&src, true);
        new_modification(controller_of(c), seq, src, h)
    })
}

/// #908: a modification the host holds, listed so that a change of the hits can name it.
fn new_modification(
    ctl: &Controller,
    seq: usize,
    src: std::sync::Weak<SourceState>,
    host: ARAAudioModificationHostRef,
) -> ARAAudioModificationRef {
    let made = Box::into_raw(Box::new(Modification {
        seq,
        src,
        host,
        deactivated: AtomicBool::new(false),
    }));
    ctl.doc
        .live_modifications
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(made as usize);
    made as ARAAudioModificationRef
}

unsafe extern "C" fn dc_cloneAudioModification(
    c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
    h: ARAAudioModificationHostRef,
    _p: *const ARAAudioModificationProperties,
) -> ARAAudioModificationRef {
    guard("cloneAudioModification", std::ptr::null_mut(), move || {
        let from = &*(m as *mut Modification);
        let (seq, src) = (from.seq, from.src.clone());
        count_modification(&src, true);
        new_modification(controller_of(c), seq, src, h)
    })
}

unsafe extern "C" fn dc_destroyAudioModification(c: ARADocumentControllerRef, m: ARAAudioModificationRef) {
    guard("destroyAudioModification", (), move || {
        controller_of(c)
            .doc
            .live_modifications
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|x| *x != m as usize);
        let gone = Box::from_raw(m as *mut Modification);
        count_modification(&gone.src, false);
        drop(gone);
    })
}

/// #640 part 3: the host sets the timestretch flag of the transformation on this region (the only case that keeps the
/// linear mapping of the song time).
unsafe fn region_timestretch_flag(p: *const ARAPlaybackRegionProperties) -> bool {
    if p.is_null() {
        return false;
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    size_covers(
        declared,
        std::mem::offset_of!(ARAPlaybackRegionProperties, transformationFlags),
        std::mem::size_of::<u32>(),
    ) && (std::ptr::addr_of!((*p).transformationFlags).read_unaligned() as u32) & kARAPlaybackTransformationTimestretch
        != 0
}

/// M1c1: the host stretches this region in time: the flag of the transformation, or a length in the song that
/// differs from the length in the source. Only fields that the declared struct size covers are read.
unsafe fn region_stretched(p: *const ARAPlaybackRegionProperties) -> bool {
    if p.is_null() {
        return false;
    }
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    let flag = region_timestretch_flag(p);
    let dur = size_covers(
        declared,
        std::mem::offset_of!(ARAPlaybackRegionProperties, durationInPlaybackTime),
        std::mem::size_of::<f64>(),
    ) && (std::ptr::addr_of!((*p).durationInPlaybackTime).read_unaligned()
        - std::ptr::addr_of!((*p).durationInModificationTime).read_unaligned())
    .abs()
        > 1e-6;
    flag || dur
}

/// M1c1: the length of a region in the song (`durationInPlaybackTime`), the length in the source when the struct
/// does not carry it.
unsafe fn region_play_len(p: *const ARAPlaybackRegionProperties) -> f64 {
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    if size_covers(
        declared,
        std::mem::offset_of!(ARAPlaybackRegionProperties, durationInPlaybackTime),
        std::mem::size_of::<f64>(),
    ) {
        std::ptr::addr_of!((*p).durationInPlaybackTime).read_unaligned()
    } else {
        (*p).durationInModificationTime
    }
}

/// #640: what the host gave for a region, as a report row: the stretch flags and both lengths (what the DAW asks the
/// renderer for). Only fields that the declared struct size covers are read.
unsafe fn region_row(p: *const ARAPlaybackRegionProperties, id: u64, update: bool) -> String {
    let declared = std::ptr::addr_of!((*p).structSize).read_unaligned();
    let flags = size_covers(
        declared,
        std::mem::offset_of!(ARAPlaybackRegionProperties, transformationFlags),
        std::mem::size_of::<u32>(),
    )
    .then(|| std::ptr::addr_of!((*p).transformationFlags).read_unaligned() as u32);
    // the ARA structs are packed on some targets: copy the fields, never reference them
    let start_mod = std::ptr::addr_of!((*p).startInModificationTime).read_unaligned();
    let duration_mod = std::ptr::addr_of!((*p).durationInModificationTime).read_unaligned();
    let start_play = std::ptr::addr_of!((*p).startInPlaybackTime).read_unaligned();
    json!({
        "event": if update { "region_update" } else { "region_create" },
        "region": id,
        "transformation_flags": flags,
        "start_mod": start_mod,
        "duration_mod": duration_mod,
        "start_play": start_play,
        "duration_play": region_play_len(p),
    })
    .to_string()
}

unsafe fn region_times(p: *const ARAPlaybackRegionProperties) -> service::RegionRec {
    service::RegionRec {
        start_mod: (*p).startInModificationTime,
        dur_mod: (*p).durationInModificationTime,
        start_play: (*p).startInPlaybackTime,
    }
}

unsafe extern "C" fn dc_createPlaybackRegion(
    c: ARADocumentControllerRef,
    m: ARAAudioModificationRef,
    h: ARAPlaybackRegionHostRef,
    p: *const ARAPlaybackRegionProperties,
) -> ARAPlaybackRegionRef {
    guard("createPlaybackRegion", std::ptr::null_mut(), move || {
        let seq = (*(m as *mut Modification)).seq;
        let rec = region_times(p);
        let (sequence, name) = region_labels(p);
        let id = NEXT_REGION_ID.fetch_add(1, Ordering::SeqCst);
        let ctl = controller_of(c);
        if region_stretched(p) {
            ctl.doc.stretched.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
        }
        if region_timestretch_flag(p) {
            ctl.doc.timestretch.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
        }
        ctl.doc
            .play_len
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, region_play_len(p));
        if let Ok(list) = ctl.sources.lock() {
            if let Some(src) = list.iter().find(|s| s.seq == seq) {
                if let Ok(mut rl) = src.regions.lock() {
                    rl.push(RegionSlot {
                        id,
                        rec,
                        sequence,
                        name,
                    });
                }
                touch(src);
            }
        }
        let src_arc = ctl
            .sources
            .lock()
            .ok()
            .and_then(|l| l.iter().find(|s| s.seq == seq).cloned());
        session().log(region_row(p, id, false));
        ctl.doc.names_touched();
        if let Some(s) = &src_arc {
            count_alias(s);
        }
        let made = Box::into_raw(Box::new(PlaybackRegion {
            seq,
            id,
            src: src_arc,
            host: h,
        })) as ARAPlaybackRegionRef;
        ctl.doc
            .live_regions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(made as usize);
        made
    })
}

unsafe extern "C" fn dc_updatePlaybackRegionProperties(
    c: ARADocumentControllerRef,
    r: ARAPlaybackRegionRef,
    p: *const ARAPlaybackRegionProperties,
) {
    guard("updatePlaybackRegionProperties", (), move || {
        // the update names its region: the record with the region's id is rewritten, the
        // other regions of the source keep their times
        let region: &PlaybackRegion = &*(r as *const PlaybackRegion);
        let rec = region_times(p);
        let (sequence, name) = region_labels(p);
        let ctl = controller_of(c);
        session().log(region_row(p, region.id, true));
        let flag = region_timestretch_flag(p);
        let play = region_play_len(p);
        let old_play = ctl
            .doc
            .play_len
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(region.id, play);
        // #843: the ranges of the clip before this update (the record of its slot)
        let old_rec = ctl.sources.lock().ok().and_then(|list| {
            list.iter().find(|s| s.seq == region.seq).and_then(|src| {
                src.regions
                    .lock()
                    .ok()?
                    .iter()
                    .find(|x| x.id == region.id)
                    .map(|x| x.rec)
            })
        });
        let ratio = *ctl.doc.tempo_ratio.lock().unwrap_or_else(|e| e.into_inner());
        let host_stretched = {
            let mut hs = ctl.doc.host_stretch.lock().unwrap_or_else(|e| e.into_inner());
            if let (Some(q), Some(old), Some(op)) = (ratio, old_rec.as_ref(), old_play) {
                if service::tempo_scaled(old, op, &rec, play, q, flag) {
                    let total = hs.get(&region.id).copied().unwrap_or(1.0) * q;
                    if (total - 1.0).abs() < 1e-6 {
                        hs.remove(&region.id);
                    } else {
                        hs.insert(region.id, total);
                    }
                    session().log(
                        json!({"event": "host_stretch", "region": region.id, "ratio": q, "total": hs.get(&region.id).copied().unwrap_or(1.0)})
                            .to_string(),
                    );
                }
            }
            hs.contains_key(&region.id)
        };
        {
            let mut st = ctl.doc.stretched.lock().unwrap_or_else(|e| e.into_inner());
            if region_stretched(p) || host_stretched {
                st.insert(region.id);
            } else {
                st.remove(&region.id);
            }
        }
        {
            let mut ts = ctl.doc.timestretch.lock().unwrap_or_else(|e| e.into_inner());
            if flag {
                ts.insert(region.id);
            } else {
                ts.remove(&region.id);
            }
        }
        let mut moved = false;
        if let Ok(list) = ctl.sources.lock() {
            if let Some(src) = list.iter().find(|s| s.seq == region.seq) {
                let (rate, count) = {
                    let p = src.props();
                    (p.sample_rate, p.sample_count)
                };
                if let Ok(mut rl) = src.regions.lock() {
                    if let Some(slot) = rl.iter_mut().find(|slot| slot.id == region.id) {
                        // a move of the region to another DAW track (or a new name of the region)
                        // changes the label only: no round, the hits are the same
                        slot.sequence = sequence;
                        // `DS_ARA_COLOUR_FAULT=no-clip-rename`: a new name of the region is not taken (the check's fault run)
                        if crate::test_switch("DS_ARA_COLOUR_FAULT").as_deref() != Ok("no-clip-rename") {
                            slot.name = name;
                        }
                        // a move in playback time alone changes nothing the analysis uses: the
                        // record is kept, no round starts (`DS_ARA_TOUCH_FAULT=playback-time`
                        // brings back the round)
                        // #837: the ranges are cut to the source, a clip that a tempo change makes longer than its file holds the same audio
                        moved = service::cut_samples(rate, count, &slot.rec) != service::cut_samples(rate, count, &rec)
                            || crate::test_switch("DS_ARA_TOUCH_FAULT").as_deref() == Ok("playback-time");
                        slot.rec = rec;
                    }
                }
                if moved || crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() == Ok("round") {
                    touch(src);
                }
            }
        }
        let src_arc = ctl
            .sources
            .lock()
            .ok()
            .and_then(|l| l.iter().find(|s| s.seq == region.seq).cloned());
        // #884: `DS_ARA_CONTENT_FAULT=alias-stale` leaves the count as it was before the update (the check's fault run)
        if let Some(s) = src_arc
            .as_ref()
            .filter(|_| crate::test_switch("DS_ARA_CONTENT_FAULT").as_deref() != Ok("alias-stale"))
        {
            count_alias(s);
        }
        ctl.doc.rebuild_renderers(); // #640: the clip plays at its new times
        ctl.doc.names_touched();
    })
}

unsafe extern "C" fn dc_destroyPlaybackRegion(c: ARADocumentControllerRef, r: ARAPlaybackRegionRef) {
    guard("destroyPlaybackRegion", (), move || {
        // the region record leaves the source with the ref (the destroyed region is no
        // longer part of the document)
        let ctl = controller_of(c);
        ctl.doc
            .live_regions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(r as usize));
        let region = Box::from_raw(r as *mut PlaybackRegion);
        // #640: a host that destroys a region it never took out of a renderer: the clip leaves every renderer here
        for rend in ctl.doc.renderers.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            let had = {
                let mut m = rend.members.lock().unwrap_or_else(|e| e.into_inner());
                let n = m.len();
                m.retain(|(x, _)| *x != region.id);
                m.len() != n
            };
            if had {
                rend.rebuild();
            }
        }
        ctl.doc
            .stretched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&region.id);
        ctl.doc
            .host_stretch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&region.id);
        ctl.doc
            .play_len
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&region.id);
        ctl.doc
            .timestretch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&region.id);
        if let Ok(list) = ctl.sources.lock() {
            if let Some(src) = list.iter().find(|s| s.seq == region.seq) {
                if let Ok(mut rl) = src.regions.lock() {
                    rl.retain(|slot| slot.id != region.id);
                }
                touch(src);
            }
        }
        let src_arc = ctl
            .sources
            .lock()
            .ok()
            .and_then(|l| l.iter().find(|s| s.seq == region.seq).cloned());
        if let Some(s) = &src_arc {
            count_alias(s);
        }
        ctl.doc.names_touched();
        drop(region);
    })
}

/// #927: a host may restore the files of one document in several calls.
#[derive(Default)]
struct RestoreMemory {
    /// The track name of a restored source with no result, by source creation index: it has no track until its first round.
    no_result: HashMap<usize, String>,
    /// The names in restored settings whose file no call has restored yet.
    pending: Vec<PendingRef>,
}

struct PendingRef {
    /// The source that holds the name, by creation index.
    seq: usize,
    /// The archive ID of the file that the name means.
    leader_id: String,
    /// The name in the settings of `seq`.
    written: String,
}

/// #577 (round 3): the values the document holds for sources that have no track in the project yet, for one round.
/// - `kept_seq` (the entries of the archive restore, by source) keeps an entry as long as its source EXISTS in the document (`live`: not removed), also
///   when the source takes no part in this round (a source with no result waits for its audio; a round of another source must not drop its values).
/// - A source that already has a track name (`live.1`) is served from the document settings, which are newer than the archive entry, and its entry is
///   removed from `kept_seq` (it was used); the entry never comes back to overlay a later edit.
///
/// Faults: `kept-by-round` keeps only the sources of this round (`part`); `kept-stale` lets the archive entry win and never removes it.
fn kept_for_round(
    kept_seq: &mut HashMap<usize, serde_json::Map<String, Value>>,
    live: &[(usize, Option<String>)],
    part: &[usize],
    settings: &serde_json::Map<String, Value>,
) -> HashMap<usize, serde_json::Map<String, Value>> {
    let f = crate::test_switch("DS_ARA_DEFAULTS_FAULT").unwrap_or_default();
    if f == "kept-by-round" {
        kept_seq.retain(|seq, _| part.contains(seq));
    } else {
        kept_seq.retain(|seq, _| live.iter().any(|(s, _)| s == seq));
    }
    let mut out = kept_seq.clone();
    for (seq, track) in live {
        // a source without a track name had no round yet: its archive entry serves and stays
        let Some(t) = track.as_ref() else {
            continue;
        };
        let own = settings.get(t).and_then(Value::as_object).filter(|o| !o.is_empty());
        if f == "kept-stale" {
            if let Some(own) = own {
                out.entry(*seq).or_insert_with(|| own.clone());
            }
            continue;
        }
        // a source with a track name had its round: the archive entry is used up, also when the document holds no values for it
        kept_seq.remove(seq);
        match own {
            Some(own) => {
                out.insert(*seq, own.clone());
            }
            None => {
                out.remove(seq);
            }
        }
    }
    out
}

/// #577 (round 3, D): set the export settings of the document from a read of the service made EARLIER, only when nobody changed them since that read
/// (`before` is what the document held when the service was read); a newer change by the page stays.
/// #697: does a restore take the document data of the archive? Only when it names them, and not when the page changed them in
/// this document (`edited`) while the project has live tracks. (`doc-data-replaces`: always; `live-tracks-keep`: not with live tracks.)
fn take_document_data(named: bool, live_any: bool, edited: bool, fault: &str) -> bool {
    named
        && match fault {
            "doc-data-replaces" => true,
            "live-tracks-keep" => !live_any,
            _ => !(live_any && edited),
        }
}

fn merge_export(
    cur: &mut serde_json::Map<String, Value>,
    before: &serde_json::Map<String, Value>,
    fresh: Option<serde_json::Map<String, Value>>,
) {
    if let Some(e) = fresh {
        if cur == before {
            *cur = e;
        }
    }
}

/// M1d3 (#577): the export settings that the archive keeps, read from the service: `formats`, `midi_mode`, `compensate` of `export_last`
/// (`None` before the first export or when the service cannot answer: the archive then keeps what it had). Never `scope`, `track` or
/// `dest`. (Fault `export-drop`: nothing is kept.)
fn read_export(svc: &drumspike_app::Service, sid: &str) -> Option<serde_json::Map<String, Value>> {
    if crate::test_switch("DS_ARA_DEFAULTS_FAULT").as_deref() == Ok("export-drop") {
        return None;
    }
    let got = svc.export_last_get(sid).ok()?;
    let last = got["export_last"].as_object()?;
    let mut out = serde_json::Map::new();
    for k in ["formats", "midi_mode", "compensate"] {
        if let Some(v) = last.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    Some(out)
}

/// #568: the most markers one archive field may carry, and the biggest single entry (a hostile
/// archive must not make the restore scan or store without end). A field over a limit is refused
/// whole, like a field with a damaged entry.
const MAX_MARKERS: usize = 10_000;
const MAX_MARKER_ENTRY: usize = 4_096;

/// #568: the limits of a hostile archive on top of the rule of the service. They are checked
/// at the restore (`dc_restoreObjectsFromArchive`) and at the record too (`read_doc_data`,
/// P3): a list that the page set above the caps is not taken at the record either — the
/// restore would refuse it whole and the markers would be lost at the reopen. A negative `t`
/// is still the rule of the service alone (M2): it reaches the archive.
fn hostile_markers(list: &[Value]) -> bool {
    list.len() > MAX_MARKERS
        || list
            .iter()
            .any(|e| serde_json::to_string(e).is_ok_and(|s| s.len() > MAX_MARKER_ENTRY))
}

/// The allow-list of the markers: the same rule the `markers_set` of the service applies (an
/// object with a numeric `t` — the service takes a negative `t` too, so the plugin does not
/// refuse it (M2) — and an optional string `note`). One damaged entry refuses the WHOLE list —
/// the service refuses the whole list too, so the archive never holds a list that the page
/// could not set.
fn allowed_markers(list: &[Value]) -> Option<Vec<Value>> {
    for e in list {
        let ok =
            e.is_object() && e.get("t").and_then(Value::as_f64).is_some() && e.get("note").is_none_or(Value::is_string);
        if !ok {
            return None;
        }
    }
    Some(list.to_vec())
}

/// The allow-list of the row heights: the rule of `row_heights_set` (a positive finite factor).
/// One damaged entry refuses the whole map, like the service refuses the whole call.
fn allowed_rows(map: &serde_json::Map<String, Value>) -> Option<serde_json::Map<String, Value>> {
    if map
        .iter()
        .any(|(_, v)| !v.as_f64().is_some_and(|f| f.is_finite() && f > 0.0))
    {
        return None;
    }
    Some(map.clone())
}

/// The rule of `merge_export` for the document data: a read that failed (`None`) keeps what the
/// document holds — never an empty value — and a read that succeeded is applied only when nobody
/// changed the copy since it was made (`cur == before`, the value the document held when the
/// service was read). So one lost `markers_get` never wipes the document, and the next store
/// never writes the loss. A field that the restore refused (`refused` is `Some(value)`, the
/// value the service held at the refusal) keeps its copy while a read still answers that value;
/// a read that answers something else is a change of the user, is applied and ends the refusal.
fn merge_doc_data<T: PartialEq>(cur: &mut T, before: &T, fresh: Option<T>, refused: &mut Option<T>) {
    if let Some(f) = fresh {
        if *cur == *before && refused.as_ref() != Some(&f) {
            *refused = None;
            *cur = f;
        }
    }
}

/// #568 B1: the fields a restore refused, with the value the service held then (in the shape of
/// a read — `read_doc_data`). An absent entry is a field that was not refused.
#[derive(Default, Clone, PartialEq)]
struct DocRefused {
    markers: Option<Vec<Value>>,
    rows: Option<serde_json::Map<String, Value>>,
    /// The value in the shape of a read: `Some(None)` is the default map of the service.
    tempo: Option<Option<Value>>,
}

/// The document-level data of one read: the markers, the row heights and the tempo map, each
/// `None` when the read failed or the value does not fit (never an empty value).
type DocData = (
    Option<Vec<Value>>,
    Option<serde_json::Map<String, Value>>,
    Option<Option<Value>>,
);

/// #568: the document-level data that the archive keeps, read from the service with the same calls
/// the page makes: the review markers, the row heights and the tempo map of the project. A call
/// that fails or a value that does not fit the rule of the service gives "none" for that field
/// alone (`None`), so the archive never loses a field because of another one and never wipes the
/// copy with an empty value. The limits of a hostile archive are applied here too (P3): a list
/// above the caps is not taken (one `doc_record_over_cap` row says it), so the archive never
/// holds a list that the restore would refuse — the last copy that fits stays. The tempo map is
/// kept only when it is not the default one (the default map removes the document key, and an
/// absent field restores as "keep what the document holds"). (Faults `drop`: the copies are
/// emptied at the record, `read-fail`: every read fails.)
fn read_doc_data(svc: &drumspike_app::Service, sid: &str) -> DocData {
    if crate::test_switch("DS_ARA_DOC_FAULT").as_deref() == Ok("read-fail") {
        return (None, None, None);
    }
    let markers = svc
        .markers_get(sid)
        .ok()
        .and_then(|m| m["markers"].as_array().cloned())
        .and_then(|list| allowed_markers(&list))
        .and_then(|list| {
            // #568 P3: one rule on both sides — a list above the caps is not taken at the
            // record either: the restore would refuse it whole and the markers would be lost
            // at the reopen. The last copy that fits stays and one row says it.
            if hostile_markers(&list) {
                session()
                    .log(json!({"event": "doc_record_over_cap", "what": "markers", "count": list.len()}).to_string());
                None
            } else {
                Some(list)
            }
        });
    let rows = svc
        .row_heights_get(sid)
        .ok()
        .and_then(|r| r["heights"].as_object().cloned())
        .and_then(|map| allowed_rows(&map));
    let tempo = svc
        .tempo_map_get(sid)
        .ok()
        .filter(|got| got["default"].as_bool() != Some(true))
        .and_then(|got| got["map"].as_object().cloned())
        .map(Value::Object);
    (markers, rows, Some(tempo))
}

// ---------------------------------------------------------------- archiving

/// The document archive ID of this plugin's factory.
const ARCHIVE_ID: &str = "com.cherryblossomvalley.drumspike.ara.archive.v1";

/// The name the archive stores: never an absolute path. The ARA name of a source may be
/// the host's file path; a stored absolute path would carry the host's folders into the
/// archive (and the committed fixture). A name with a path separator is reduced to its
/// final component; a clean name is kept as it is.
fn archive_name_of(name: &str) -> String {
    if name.starts_with('/') || name.contains('\\') || name.contains('/') {
        std::path::Path::new(name)
            .file_name()
            .map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
    } else {
        name.to_string()
    }
}

/// The archived source of a host source: the persistent ID first, then the name. The
/// archive stores the reduced name (`archive_name_of`), so the host's own name (it may be
/// a path, with no persistent ID) is reduced the same way before the compare. An entry that
/// an earlier source took (`used`, by position) is not taken again: two sources of one name
/// and no persistent ID get two different entries.
fn find_archived<'a>(
    sources: &'a [state::ArchiveSource],
    persistent_id: &str,
    name: &str,
    used: &[usize],
) -> Option<&'a state::ArchiveSource> {
    let reduced = archive_name_of(name);
    let free = |i: usize| !used.contains(&i);
    sources
        .iter()
        .enumerate()
        .find(|(i, a)| free(*i) && !a.persistent_id.is_empty() && a.persistent_id == persistent_id)
        .or_else(|| sources.iter().enumerate().find(|(i, a)| free(*i) && a.name == reduced))
        .map(|(_, a)| a)
}

/// The upper bound for an archive the host hands over: a hostile or broken host value
/// must not become an unbounded allocation.
const MAX_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;

unsafe fn store_archive(
    _c: ARADocumentControllerRef,
    writer: ARAArchiveWriterHostRef,
    bytes: &std::cell::Cell<usize>,
) -> ARABool {
    {
        let s = session();
        let ctl = controller_of(_c);
        // #767: the detected copies of the Compare switch are read before the locks of the events and the settings (the lock of the
        // Compare state is held by a switch while it calls the service)
        let compare_copies: HashMap<String, Vec<Value>> = ctl
            .sources
            .lock()
            .map(|list| {
                list.iter()
                    .filter_map(|src| {
                        let track = src.track.lock().ok().and_then(|t| t.clone())?;
                        let copy = ctl.doc.page.detected_copy(&track)?;
                        Some((track, copy))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // #922: a restored source with no result has no track: its settings are those the restore kept by source. They are
        // copied before the locks below (the order of a round is `kept_seq`, then `settings`)
        let kept = ctl.doc.kept_seq.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let waiting = ctl
            .doc
            .restore_memory
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .no_result
            .clone();
        // the events and the settings are read under both locks (the order everywhere: events, then
        // settings), so the archive never holds a new role with old hits
        let events_guard = ctl.doc.events.lock().unwrap_or_else(|e| e.into_inner());
        let settings_guard = ctl.doc.settings.lock().unwrap_or_else(|e| e.into_inner());
        let sources: Vec<state::ArchiveSource> = {
            let Ok(list) = ctl.sources.lock() else { return 0 };
            let live: Vec<String> = list
                .iter()
                .filter_map(|x| x.track.lock().ok().and_then(|t| t.clone()))
                .collect();
            list.iter()
                .map(|src| {
                    let p = src.props();
                    // #927: the name of a restored source with no result, unless it now means other hits or another source
                    let waiting_name = || {
                        waiting
                            .get(&src.seq)
                            .filter(|n| !events_guard.contains_key(*n) && !live.contains(n))
                            .cloned()
                    };
                    state::ArchiveSource {
                        persistent_id: p.persistent_id,
                        name: archive_name_of(&p.name),
                        sample_rate: match src.notes_rate.load(Ordering::SeqCst) {
                            0 => p.sample_rate,
                            bits => f64::from_bits(bits), // #930: the rate of the notes
                        },
                        notes: src.notes.lock().map(|n| n.clone()).unwrap_or_default(),
                        track: src
                            .track
                            .lock()
                            .ok()
                            .and_then(|t| t.clone())
                            .or_else(waiting_name)
                            .unwrap_or_default(),
                        // F6 (#582): while the host's new samples wait for their round, the hits are those of the OLD audio:
                        // the archive says so (stale) and carries no hash, so a restore analyses the source again
                        stale: archive_marks(src).0,
                        settings: match src.track.lock().ok().and_then(|t| t.clone()) {
                            Some(track) => settings_guard.get(&track).and_then(Value::as_object).cloned(),
                            None => kept.get(&src.seq).cloned(),
                        }
                        .unwrap_or_default(),
                        sample_count: p.sample_count,
                        content_hash: archive_marks(src).1,
                        detected: src.detected.lock().unwrap_or_else(|e| e.into_inner()).clone(),
                        compare: src
                            .track
                            .lock()
                            .ok()
                            .and_then(|t| t.clone())
                            .and_then(|t| compare_copies.get(&t).map(|c| state::compare_copy_to(c))),
                    }
                })
                .collect()
        };
        // the events of the project of this document (not of the last job of the process)
        let events = events_guard.clone();
        drop(settings_guard);
        drop(events_guard);
        archive_progress(_c, false, 0.25);
        // #935: the archive takes the id out of this process: its folder is locked from now on
        ctl.doc.hold_folder(&ctl.doc.id());
        // #568: the document data are read after the events and the settings (the order of the locks)
        let blob = state::encode(&state::ArchiveState {
            version: state::ARCHIVE_VERSION,
            archive_id: ARCHIVE_ID.into(),
            doc_id: ctl.doc.id(),
            events,
            sources,
            export: ctl.doc.export.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            markers: ctl.doc.markers.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            row_heights: ctl.doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            tempo_map: ctl.doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        });
        archive_progress(_c, false, 0.5);
        if ctl.host.is_null() {
            return 0;
        }
        let table = (*ctl.host).archivingControllerInterface;
        if table.is_null() {
            return 0;
        }
        let a = &*table;
        let Some(write_bytes) = a.writeBytesToArchive else {
            return 0;
        };
        let host_ref = (*ctl.host).archivingControllerHostRef;
        bytes.set(blob.len());
        let ok = write_bytes(host_ref, writer, 0, blob.len(), blob.as_ptr());
        ok as ARABool
    }
}

/// #911: the progress of a store or a restore (0 to 1) on the host's archiving controller. The call is made only when the
/// host's struct reaches it, and only from inside the archive call (ARA allows no other place). `DS_ARA_PROGRESS_FAULT=no-store`
/// or `no-restore` sends none for that direction (the check's fault runs).
unsafe fn archive_progress(c: ARADocumentControllerRef, unarchiving: bool, value: f32) {
    let ctl = controller_of(c);
    let fault = if unarchiving { "no-restore" } else { "no-store" };
    if ctl.host.is_null() || crate::test_switch("DS_ARA_PROGRESS_FAULT").as_deref() == Ok(fault) {
        return;
    }
    let table = (*ctl.host).archivingControllerInterface;
    let host_ref = (*ctl.host).archivingControllerHostRef;
    tell_archive_progress(table, host_ref, unarchiving, value);
}

unsafe fn tell_archive_progress(
    table: *const ARAArchivingControllerInterface,
    host_ref: ARAArchivingControllerHostRef,
    unarchiving: bool,
    value: f32,
) {
    if table.is_null() {
        return;
    }
    let offset = if unarchiving {
        std::mem::offset_of!(ARAArchivingControllerInterface, notifyDocumentUnarchivingProgress)
    } else {
        std::mem::offset_of!(ARAArchivingControllerInterface, notifyDocumentArchivingProgress)
    };
    let declared = std::ptr::addr_of!((*table).structSize).read_unaligned();
    if !size_covers(declared, offset, std::mem::size_of::<usize>()) {
        return;
    }
    let call = if unarchiving {
        std::ptr::addr_of!((*table).notifyDocumentUnarchivingProgress).read_unaligned()
    } else {
        std::ptr::addr_of!((*table).notifyDocumentArchivingProgress).read_unaligned()
    };
    if let Some(call) = call {
        call(host_ref, value);
    }
}

/// One report row for every store call (`kind`: `objects` or `document`, the older call of Reaper 7), also when the
/// call returns early: the check reads which call the host made and what it wrote.
unsafe fn store_call(kind: &str, c: ARADocumentControllerRef, w: ARAArchiveWriterHostRef) -> ARABool {
    let bytes = std::cell::Cell::new(0usize);
    archive_progress(c, false, 0.0);
    let ok = if kind == "document" && crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("old-archive-zero") {
        0
    } else {
        store_archive(c, w, &bytes)
    };
    archive_progress(c, false, 1.0); // also after a failure: the host's progress display ends
    session().log(json!({"event": "archive_store", "kind": kind, "bytes": bytes.get(), "ok": ok != 0}).to_string());
    ok
}

unsafe extern "C" fn dc_storeObjectsToArchive(
    c: ARADocumentControllerRef,
    writer: ARAArchiveWriterHostRef,
    _filter: *const ARAStoreObjectsFilter,
) -> ARABool {
    guard("storeObjectsToArchive", 0, move || store_call("objects", c, writer))
}

/// The audio of a source is not the stored one: the archive knows the sample count (not 0) and it differs.
fn audio_changed(stored: i64, now: i64) -> bool {
    stored > 0 && now > 0 && stored != now
}

/// #568 B1: the pending count of the document data is raised before the first copy of a
/// restore is written (P1) and lowered when the restore set no copy, after the apply of the
/// worker, and when the project failed to open (P2). A lower on zero is a no-op: the
/// `restore-drop` fault and a worker without copies never underflow it.
fn doc_pending_raise(c: &AtomicUsize) {
    c.fetch_add(1, Ordering::SeqCst);
}

fn doc_pending_lower(c: &AtomicUsize) {
    let _ = c.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
}

#[must_use]
fn doc_pending_is(c: &AtomicUsize) -> bool {
    c.load(Ordering::SeqCst) > 0
}

/// #568 P2: the pending state of a restore whose project failed to open (or whose worker
/// panicked) is cleared with one report row — left set, no later change of markers, row
/// heights or tempo would reach the archive, with no trace. A clear on zero writes no row.
fn doc_pending_clear_failed(doc: &DocShared, why: &str) {
    if doc_pending_is(&doc.restore_pending) {
        doc_pending_lower(&doc.restore_pending);
        session().log(json!({"event": "restore_pending_cleared", "why": why}).to_string());
    }
}

/// #568: the copies of the document data of one restore, with the pending count of B1 around
/// them (P1): the count is raised BEFORE the first copy is written — a record that runs while
/// the copies are written sees the pending state and does not read the old service (with the
/// count set after the copies, the first version, such a record overwrites the fresh copy
/// with the values of before and the markers are gone at the next store) — and lowered again
/// when the restore set no copy. Two restores that overlap count twice. `between_copies` runs
/// right after the first copy was written: production passes a no-op, the unit test of P1
/// places its record there. Returns whether a copy was set.
fn restore_set_doc_copies(doc: &DocShared, st: &state::ArchiveState, s: &Session, between_copies: &dyn Fn()) -> bool {
    let mut copies_set = false;
    let mut first = true;
    if crate::test_switch("DS_ARA_DOC_FAULT").as_deref() != Ok("restore-drop") {
        doc_pending_raise(&doc.restore_pending);
        if !st.markers.is_empty() {
            match if hostile_markers(&st.markers) {
                None
            } else {
                allowed_markers(&st.markers)
            } {
                Some(good) => {
                    *doc.markers.lock().unwrap_or_else(|e| e.into_inner()) = good;
                    copies_set = true;
                    if first {
                        first = false;
                        between_copies();
                    }
                }
                None => {
                    s.log(json!({"event": "restore_refused", "what": "markers", "count": st.markers.len()}).to_string())
                }
            }
        }
        if !st.row_heights.is_empty() {
            match allowed_rows(&st.row_heights) {
                Some(good) => {
                    *doc.row_heights.lock().unwrap_or_else(|e| e.into_inner()) = good;
                    copies_set = true;
                    if first {
                        first = false;
                        between_copies();
                    }
                }
                None => s.log(
                    json!({"event": "restore_refused", "what": "row heights", "count": st.row_heights.len()})
                        .to_string(),
                ),
            }
        }
        if let Some(map) = &st.tempo_map {
            if drumspike_core::tempo::TempoMap::from_json(map).is_ok() {
                *doc.tempo_map.lock().unwrap_or_else(|e| e.into_inner()) = st.tempo_map.clone();
                copies_set = true;
                if first {
                    between_copies();
                }
            } else {
                s.log(json!({"event": "restore_refused", "what": "tempo map"}).to_string());
            }
        }
        if !copies_set {
            doc_pending_lower(&doc.restore_pending);
        }
    }
    copies_set
}

/// #686: what the host's `ARARestoreObjectsFilter` names. No filter (NULL, or a struct the plugin cannot read) names
/// everything the archive holds; a filter names the document data (`documentData`) and the audio sources whose IDs it
/// lists. `sources`: `(archive ID, current ID)` per named source; without a mapping both are the same.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RestoreScope {
    /// A filter was given and read.
    filtered: bool,
    /// The archived document data (document ID, export settings, markers, row heights, tempo map) are restored.
    document_data: bool,
    sources: Vec<(String, String)>,
}

impl RestoreScope {
    /// No filter: everything the archive holds.
    fn all() -> RestoreScope {
        RestoreScope {
            filtered: false,
            document_data: true,
            sources: Vec::new(),
        }
    }

    /// The archived source a live source with this persistent ID is restored from, when the filter names it.
    fn archive_id_of(&self, current: &str) -> Option<&str> {
        if current.is_empty() {
            return None;
        }
        self.sources
            .iter()
            .find(|(_, now)| now == current)
            .map(|(archived, _)| archived.as_str())
    }
}

/// The most IDs of a filter the plugin reads (a hostile or broken host value must not become an unbounded read).
const MAX_FILTER_IDS: usize = 100_000;

/// Reads a filter of the host. A NULL filter and a struct too short to hold the list of source IDs name everything
/// (the rule of ARA for NULL); the ID mapping is read only when the declared `structSize` covers it.
unsafe fn restore_scope(f: *const ARARestoreObjectsFilter) -> RestoreScope {
    if f.is_null() {
        return RestoreScope::all();
    }
    let declared = std::ptr::addr_of!((*f).structSize).read_unaligned();
    let covers = |offset: usize, size: usize| size_covers(declared, offset, size);
    let ptr_size = std::mem::size_of::<usize>();
    if !covers(
        std::mem::offset_of!(ARARestoreObjectsFilter, documentData),
        std::mem::size_of::<ARABool>(),
    ) || !covers(
        std::mem::offset_of!(ARARestoreObjectsFilter, audioSourceIDsCount),
        std::mem::size_of::<usize>(),
    ) || !covers(
        std::mem::offset_of!(ARARestoreObjectsFilter, audioSourceArchiveIDs),
        ptr_size,
    ) {
        return RestoreScope::all();
    }
    let document_data = std::ptr::addr_of!((*f).documentData).read_unaligned() != 0;
    let count = std::ptr::addr_of!((*f).audioSourceIDsCount).read_unaligned();
    let archive_ids = std::ptr::addr_of!((*f).audioSourceArchiveIDs).read_unaligned();
    if count > MAX_FILTER_IDS || (count > 0 && archive_ids.is_null()) {
        return RestoreScope::all();
    }
    let current_ids = if covers(
        std::mem::offset_of!(ARARestoreObjectsFilter, audioSourceCurrentIDs),
        ptr_size,
    ) {
        std::ptr::addr_of!((*f).audioSourceCurrentIDs).read_unaligned()
    } else {
        std::ptr::null()
    };
    let mut sources = Vec::with_capacity(count);
    for i in 0..count {
        let archived = text(archive_ids.add(i).read_unaligned());
        let now = if current_ids.is_null() {
            archived.clone()
        } else {
            text(current_ids.add(i).read_unaligned())
        };
        sources.push((archived, now));
    }
    RestoreScope {
        filtered: true,
        document_data,
        sources,
    }
}

unsafe fn restore_archive(
    c: ARADocumentControllerRef,
    reader: ARAArchiveReaderHostRef,
    filter: *const ARARestoreObjectsFilter,
    bytes_read: &std::cell::Cell<usize>,
) -> ARABool {
    {
        let s = session();
        let ctl = controller_of(c);
        if ctl.host.is_null() {
            return 0;
        }
        let table = (*ctl.host).archivingControllerInterface;
        if table.is_null() {
            return 0;
        }
        let a = &*table;
        let Some(get_size) = a.getArchiveSize else { return 0 };
        let Some(read_bytes) = a.readBytesFromArchive else {
            return 0;
        };
        let host_ref = (*ctl.host).archivingControllerHostRef;
        let size = get_size(host_ref, reader);
        bytes_read.set(size);
        if size == 0 || size > MAX_ARCHIVE_BYTES {
            return 0;
        }
        let mut bytes = vec![0u8; size];
        if read_bytes(host_ref, reader, 0, size, bytes.as_mut_ptr()) == 0 {
            return 0;
        }
        archive_progress(c, true, 0.25);
        let Ok(st) = state::decode(&bytes) else { return 0 };
        archive_progress(c, true, 0.5);
        let fault = crate::test_switch("DS_ARA_RESTORE_FAULT").unwrap_or_default();
        // #686: what the host asks for. A restore changes only the objects the filter names (no filter: all the
        // archive holds); a source that is live in the project already (it has a track) keeps its state, and no
        // live source leaves the project because the archive does not name it. (Fault `ignore-filter`: the way
        // before, the filter is not read and the archive replaces the project.)
        let scope = if fault == "ignore-filter" {
            RestoreScope::all()
        } else {
            restore_scope(filter)
        };
        let live_any = fault != "ignore-filter"
            && ctl.sources.lock().is_ok_and(|l| {
                l.iter()
                    .any(|x| !x.removed.load(Ordering::SeqCst) && x.track.lock().is_ok_and(|t| t.is_some()))
            });
        // #693 (path 1): a round of the document is running (its sources have no track yet). The restore must neither
        // switch the project to another folder (the round writes in this one) nor replace the project (the worker
        // runs the restore after the round and merges: the tracks of the round stay). A source the archive names and
        // that has no track yet is restored all the same: the archive wins for it, as at a session load.
        // (`DS_ARA_RESTORE_FAULT=ignore-round`: the way before.)
        let round_running = fault != "ignore-round"
            && ctl.sources.lock().is_ok_and(|l| {
                l.iter()
                    .any(|x| !x.removed.load(Ordering::SeqCst) && x.life.in_round.load(Ordering::SeqCst))
            });
        let busy = live_any || round_running;
        // #930: an earlier call of a restore in parts left a file with no result: it has no track, but its name and
        // settings are in the document and must stay
        let held = {
            let memory = ctl.doc.restore_memory.lock().unwrap_or_else(|e| e.into_inner());
            let kept = ctl.doc.kept_seq.lock().unwrap_or_else(|e| e.into_inner());
            ctl.sources.lock().is_ok_and(|l| {
                l.iter().any(|x| {
                    !x.removed.load(Ordering::SeqCst)
                        && (memory.no_result.contains_key(&x.seq) || kept.contains_key(&x.seq))
                })
            })
        };
        // The stored document id names the project folder again. It comes from a file the
        // user may have damaged or edited: only the form the plugin makes (16 lowercase hex
        // digits) is taken, anything else gets the fresh id the document already has, and
        // the report says so. An id another live document of this process holds (a session
        // file that was copied, or one that is open twice) is not taken either: the second
        // claimant keeps its fresh id and its folder starts from the archive data. An
        // archive of M1a has no id, and a fresh one stays. (Fault `newid`: the stored id is
        // ignored.)
        let mut id: Option<String> = None;
        let mut old_id: Option<String> = None;
        // (#686: a project with live tracks keeps its id and its folder, and so does a restore that does not name the document data)
        if !st.doc_id.is_empty() && fault != "newid" && scope.document_data && !busy {
            if !service::accept_doc_id(&st.doc_id) {
                s.log(json!({"event": "doc_id_refused", "value": st.doc_id}).to_string());
            } else if !claim_id(&ctl.doc.id(), &st.doc_id) {
                s.log(json!({"event": "doc_id_taken", "value": st.doc_id}).to_string());
            } else if !ctl.doc.hold_folder(&st.doc_id) {
                // #935: another process works in this folder: this document stays a copy of its own, under its fresh id
                claim_id(&st.doc_id, &ctl.doc.id());
                s.log(json!({"event": "doc_id_elsewhere", "value": st.doc_id}).to_string());
                ctl.doc.separate_copy.store(true, Ordering::SeqCst);
                ctl.doc.states_changed();
            } else {
                if ctl.doc.separate_copy.swap(false, Ordering::SeqCst) {
                    ctl.doc.states_changed();
                }
                let before = ctl.doc.id();
                *ctl.doc.id.lock().unwrap_or_else(|e| e.into_inner()) = st.doc_id.clone();
                id = Some(st.doc_id.clone());
                if before != st.doc_id {
                    old_id = Some(before);
                }
            }
        }
        // #693 (path 3), #697: document data that the page changed in this document are newer than the archive: the restore
        // leaves them as they are. A document the page did not change takes the data of the archive, also when it has live
        // tracks: a session load restores per source first (filter, no document data) and then once for the data alone.
        // (`DS_ARA_RESTORE_FAULT=doc-data-replaces`: the archive always wins; `live-tracks-keep`: the rule of #693, any live
        // track keeps the data.)
        let edited = ctl.doc.data_edited.load(Ordering::SeqCst);
        let take_doc = take_document_data(scope.document_data, live_any, edited, &fault);
        if take_doc {
            ctl.doc.data_edited.store(false, Ordering::SeqCst);
        }
        if scope.document_data && !take_doc {
            s.log(
                json!({"event": "restore_kept_live_data", "fields": ["export", "markers", "row_heights", "tempo_map"],
                    "why": if fault == "live-tracks-keep" { "the project has live tracks" } else { "the page changed the document data after the last restore" }})
                .to_string(),
            );
        }
        if take_doc {
            *ctl.doc.export.lock().unwrap_or_else(|e| e.into_inner()) = st.export.clone();
        }
        // #568: the document data are taken value by value through an allow-list (the rule of the
        // service `markers_set` and `row_heights_set`), so the restore never takes a list that
        // the page could not set; on top of it the limits of a hostile archive apply (an entry
        // over the size cap, a list over the count cap). One damaged entry refuses the WHOLE
        // field, like the service refuses the whole call — the refusal, an empty list and an
        // absent field all keep what the document holds (the copies of a live document are not
        // wiped), and one `restore_refused` row says how many entries the field carried. The
        // pending count of B1 is raised around the copies (P1). (Fault `restore-drop`: nothing
        // is taken, the way of an earlier plugin.)
        if take_doc {
            restore_set_doc_copies(&ctl.doc, &st, s, &|| {});
        } else {
            // the worker lowers the pending count once per restore: keep the count balanced
            doc_pending_raise(&ctl.doc.restore_pending);
        }
        // the events of the archive that name a track the plugin can keep (a name that is
        // no path); the others are dropped and the report says how many
        let events_ok: Vec<(&String, &Value)> = st
            .events
            .iter()
            .filter(|(k, _)| service::accept_track_name(k))
            .collect();
        if events_ok.len() != st.events.len() {
            s.log(
                json!({"event": "restore_refused", "what": "events keyed by a bad track name",
                    "count": st.events.len() - events_ok.len()})
                .to_string(),
            );
        }
        let mut restored: Vec<service::RestoredTrack> = Vec::new();
        let mut used: Vec<usize> = Vec::new();
        let mut no_result: Vec<(String, serde_json::Map<String, Value>)> = Vec::new();
        let mut kept_seq: HashMap<usize, serde_json::Map<String, Value>> = HashMap::new();
        let mut kept_live: Vec<String> = Vec::new();
        // #922: the track name of the archive to the track name in the project, for what the settings name
        let mut names: HashMap<String, String> = HashMap::new();
        // #927: the same by archive ID, and the sources that this call restores (by creation index, with their track name)
        let mut by_id: HashMap<String, String> = HashMap::new();
        let mut brought: Vec<(usize, &state::ArchiveSource)> = Vec::new();
        let mut waiting: HashMap<usize, String> = HashMap::new();
        let mut earlier: Vec<(String, String)> = Vec::new();
        let memory_names = ctl
            .doc
            .restore_memory
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .no_result
            .clone();
        if let Ok(list) = ctl.sources.lock() {
            for (done, src) in list.iter().enumerate() {
                // one step per source, from 0.5 to 0.9
                archive_progress(c, true, 0.5 + 0.4 * done as f32 / list.len() as f32);
                let p = src.props();
                // two sources of one name and no persistent ID match two different entries
                let found = if scope.filtered {
                    // a filter names the sources by ID: the archived entry of the ID it maps to this source
                    scope.archive_id_of(&p.persistent_id).and_then(|archived| {
                        st.sources
                            .iter()
                            .enumerate()
                            .find(|(i, x)| !used.contains(i) && x.persistent_id == archived)
                            .map(|(_, x)| x)
                    })
                } else {
                    find_archived(&st.sources, &p.persistent_id, &p.name, &used)
                };
                if found.is_none() {
                    // #927: a file that this call does not restore but an earlier one did: it has its name of now
                    let now = src
                        .track
                        .lock()
                        .ok()
                        .and_then(|t| t.clone())
                        .or_else(|| memory_names.get(&src.seq).cloned());
                    let archived = st.sources.iter().find(|x| x.persistent_id == p.persistent_id);
                    if let (true, Some(now), Some(a)) = (busy || held, now, archived) {
                        if !a.track.is_empty() && !p.persistent_id.is_empty() {
                            earlier.push((a.track.clone(), now));
                        }
                    }
                }
                if let Some(a) = found {
                    if live_any && src.track.lock().is_ok_and(|t| t.is_some()) {
                        // #686: a live source of the project (it has a track: its hits are the work of the user or
                        // of a round) is never replaced by the older state of an archive, also when the filter names it
                        kept_live.push(p.name.clone());
                        if let Some(now) = src.track.lock().ok().and_then(|t| t.clone()) {
                            // a restored source of this name wins (it inserts)
                            by_id.insert(a.persistent_id.clone(), now.clone());
                            names.entry(a.track.clone()).or_insert(now);
                        }
                        continue;
                    }
                    let at = st.sources.iter().position(|x| std::ptr::eq(x, a)).unwrap_or(0);
                    used.push(at);
                    // the track of the source: stored (M1b1), else derived from the stored
                    // name the way the analysis named it (an archive of M1a); a stored name
                    // that is a path is not trusted
                    let track = if a.track.is_empty() || !service::accept_track_name(&a.track) {
                        if !a.track.is_empty() {
                            s.log(
                                json!({"event": "restore_refused", "what": "bad track name", "value": a.track})
                                    .to_string(),
                            );
                        }
                        drumspike_app::tracks::safe_name(&service::stem_of(&a.name), at)
                    } else {
                        a.track.clone()
                    };
                    // F5 (#572): a source with no EVENTS ENTRY for its track has no result: the archive was written
                    // in the window of a round (notes and a track name, no events), or its round failed. It is not
                    // complete, has no notes, and the next round with its audio analyses it; the report says so. A
                    // track that was analysed and has no hit has its key with an empty list and is not this case.
                    // The settings of the user stay in the document until the first round (see below). (Fault
                    // `result`: the old way, every archived source has its result.)
                    let has_entry = events_ok.iter().any(|(k, _)| **k == track);
                    // #693 (path 4): a restored track never takes the name of the live track of another source (the
                    // stored events are found by the stored name, the project keeps the distinct one). (Fault `same-name`:
                    // the way before.)
                    let stored = track.clone();
                    let track = if (live_any || held) && fault != "same-name" {
                        let mut taken: Vec<String> = list
                            .iter()
                            .filter(|x| !Arc::ptr_eq(x, src))
                            .filter_map(|x| x.track.lock().ok().and_then(|t| t.clone()))
                            .collect();
                        taken.extend(restored.iter().map(|t| t.track.clone()));
                        taken.extend(no_result.iter().map(|(t, _)| t.clone()));
                        taken.extend(
                            memory_names
                                .iter()
                                .filter(|(q, _)| **q != src.seq)
                                .map(|(_, t)| t.clone()),
                        );
                        let name = service::distinct_track_name(&track, &taken);
                        if name != track {
                            s.log(
                                json!({"event": "restore_renamed", "name": a.name, "stored": track, "track": name})
                                    .to_string(),
                            );
                        }
                        name
                    } else {
                        track
                    };
                    names.insert(stored.clone(), track.clone());
                    by_id.insert(a.persistent_id.clone(), track.clone());
                    brought.push((src.seq, a));
                    if fault != "result" && !has_entry {
                        s.log(json!({"event": "restore_no_result", "name": a.name, "track": track}).to_string());
                        waiting.insert(src.seq, track.clone());
                        if !a.settings.is_empty() {
                            kept_seq.insert(src.seq, a.settings.clone());
                            no_result.push((track, a.settings.clone()));
                        }
                        continue;
                    }
                    if let Ok(mut n) = src.notes.lock() {
                        *n = a.notes.clone();
                    }
                    src.has_events.store(true, Ordering::SeqCst);
                    // a stale track needs a new analysis: the next round with audio takes it. So does a source
                    // whose sample count is not the one stored: its audio changed while the session was
                    // closed, and the stored hits and settings are those of other audio (R4; the hand edits stay)
                    // #930: so do notes of another rate, which also stay hidden until then
                    let other_rate = a.sample_rate > 0.0 && a.sample_rate != p.sample_rate;
                    src.notes_rate
                        .store(if other_rate { a.sample_rate.to_bits() } else { 0 }, Ordering::SeqCst);
                    let stale = a.stale || other_rate || audio_changed(a.sample_count, p.sample_count);
                    src.stale.store(stale, Ordering::SeqCst);
                    src.analysis_failed.store(stale, Ordering::SeqCst);
                    // F6 (#582): the hash of the stored audio, and the mark that the project record of this track has
                    // no file identity until the audio is read (a restored record points at a cache file that does not
                    // exist yet). A source whose audio is read already is judged at once.
                    *src.restored_hash.lock().unwrap_or_else(|e| e.into_inner()) =
                        u64::from_str_radix(&a.content_hash, 16).ok();
                    src.restored_count.store(a.sample_count, Ordering::SeqCst);
                    src.repair_tries.store(0, Ordering::SeqCst);
                    src.repair_busy.store(0, Ordering::SeqCst);
                    src.repair_late.store(false, Ordering::SeqCst);
                    src.repair_late_row.store(false, Ordering::SeqCst);
                    src.repair.store(true, Ordering::SeqCst);
                    if let Some((_, events)) = events_ok.iter().find(|(k, _)| **k == stored) {
                        if let Ok(mut t) = src.track.lock() {
                            *t = Some(track.clone());
                        }
                        // #693: until the worker has written the track, a round that publishes leaves this source alone
                        if fault != "ignore-round" {
                            src.restore_owed.store(true, Ordering::SeqCst);
                        }
                        // #678: the detected list of the archive, so a hit the user deleted before the save stays deleted in the
                        // rounds after the restore. An archive of an earlier plugin has none: the times of the stored hits stand
                        // in (a delete made from now on is known). A stale track has none: its next round is a new analysis.
                        *src.detected.lock().unwrap_or_else(|e| e.into_inner()) = (!stale).then(|| {
                            a.detected
                                .clone()
                                .unwrap_or_else(|| service::times_of(events.as_array().map_or(&[][..], Vec::as_slice)))
                        });
                        let mut snapshot = src.snapshot();
                        if snapshot.wav.as_os_str().is_empty() {
                            // where the reader would write it: nothing is decoded now
                            snapshot.wav = ctl.doc.wav_path(src.seq, &p.name, 0);
                        }
                        // #767: the detected copy of the Compare switch comes back with the hits (a stale track has none: its
                        // hits are those of other audio, and its next round is a new analysis). An archive of an earlier plugin
                        // has none: Compare is dim until the next analysis.
                        if !stale {
                            if let Some(copy) = state::compare_copy_from(a.compare.as_ref()) {
                                ctl.doc.page.restore_detected(&track, copy);
                            }
                        }
                        restored.push(service::RestoredTrack {
                            snapshot,
                            track,
                            events: if fault == "empty" { json!([]) } else { (*events).clone() },
                            settings: a.settings.clone(),
                        });
                    }
                }
            }
        }
        // #922: only now is the table complete (a follower can come before its leader)
        for (archived, now) in earlier {
            names.entry(archived).or_insert(now);
        }
        // #927: a name with no file in this table waits for the call that restores its file
        let mut pending: Vec<PendingRef> = Vec::new();
        for (seq, a) in brought.iter().copied() {
            for written in service::track_name_refs(&a.settings) {
                if names.contains_key(&written) {
                    continue;
                }
                if let Some(leader) = st
                    .sources
                    .iter()
                    .find(|x| x.track == written && !x.persistent_id.is_empty())
                {
                    pending.push(PendingRef {
                        seq,
                        leader_id: leader.persistent_id.clone(),
                        written,
                    });
                }
            }
        }
        for settings in restored
            .iter_mut()
            .map(|t| &mut t.settings)
            .chain(no_result.iter_mut().map(|(_, settings)| settings))
            .chain(kept_seq.values_mut())
        {
            service::map_track_names(settings, &names);
        }
        s.log(
            json!({"event": "restore_filter", "filtered": scope.filtered, "document_data": scope.document_data,
                "filter_sources": scope.sources.len(), "mapped": scope.sources.iter().any(|(a, n)| a != n),
                "live_project": live_any, "round_running": round_running, "restored": restored.len(), "kept_live": kept_live})
            .to_string(),
        );
        // #686: with live tracks the maps of the document keep their entries; the restored tracks are written over them
        let merge = busy || held;
        // #927: the names that waited for a file of this call
        let fixes: Vec<service::RefFix> = {
            let mut memory = ctl.doc.restore_memory.lock().unwrap_or_else(|e| e.into_inner());
            if !merge {
                *memory = RestoreMemory::default();
            }
            let mut fixes = Vec::new();
            memory.pending.retain(|p| {
                if brought.iter().any(|(seq, _)| *seq == p.seq) {
                    return false; // restored again: its settings are those of this call
                }
                let Some(now) = by_id.get(&p.leader_id) else {
                    return true;
                };
                fixes.push(service::RefFix {
                    seq: p.seq,
                    from: p.written.clone(),
                    to: now.clone(),
                });
                false
            });
            memory.pending.extend(pending);
            for (seq, _) in &brought {
                memory.no_result.remove(seq);
            }
            memory.no_result.extend(waiting);
            fixes
        };
        // the tracks in the order of the stored events
        let order: Vec<&String> = st.events.keys().collect();
        restored.sort_by_key(|t| order.iter().position(|k| **k == t.track).unwrap_or(usize::MAX));
        // The events of the document are set here, on the calling thread, not by the
        // worker: the worker is shared by all documents and may be busy for minutes, and a
        // host that stores the document right after the restore (an autosave) must get the
        // events, or the next restore would find none. (Fault `late-events`: the worker
        // sets them, as the first version did.)
        if fault != "late-events" {
            let mut events = ctl.doc.events.lock().unwrap_or_else(|e| e.into_inner());
            let mut m = if merge { events.clone() } else { serde_json::Map::new() };
            for t in &restored {
                m.insert(t.track.clone(), t.events.clone());
            }
            *events = m;
        }
        // the settings too: an archive stored right after the restore carries them
        {
            let mut settings = ctl.doc.settings.lock().unwrap_or_else(|e| e.into_inner());
            let mut m = if merge {
                settings.clone()
            } else {
                serde_json::Map::new()
            };
            for t in &restored {
                if !t.settings.is_empty() {
                    m.insert(t.track.clone(), Value::Object(t.settings.clone()));
                }
            }
            // the settings of a source with no result stay in the document (and so in the next archive) until
            // its first round: the project has no track for it, and a round reads the settings of the service
            for (track, settings) in &no_result {
                m.insert(track.clone(), Value::Object(settings.clone()));
            }
            // #927: the followers of earlier calls, for a store that comes before the worker
            for fix in &fixes {
                let track = ctl
                    .sources
                    .lock()
                    .ok()
                    .and_then(|l| l.iter().find(|x| x.seq == fix.seq).cloned())
                    .and_then(|x| x.track.lock().ok().and_then(|t| t.clone()))
                    .or_else(|| memory_names.get(&fix.seq).cloned());
                if let Some(own) = track.and_then(|t| m.get_mut(&t)).and_then(Value::as_object_mut) {
                    service::map_track_names(own, &HashMap::from([(fix.from.clone(), fix.to.clone())]));
                }
            }
            *settings = m;
        }
        {
            let mut kept = ctl.doc.kept_seq.lock().unwrap_or_else(|e| e.into_inner());
            if merge {
                kept.extend(kept_seq);
            } else {
                *kept = kept_seq;
            }
            for fix in &fixes {
                if let Some(own) = kept.get_mut(&fix.seq) {
                    service::map_track_names(own, &HashMap::from([(fix.from.clone(), fix.to.clone())]));
                }
            }
        }
        send(
            s,
            Msg::Restore {
                doc: ctl.doc.clone(),
                id,
                old: old_id,
                tracks: restored,
                fixes,
                merge,
                tries: 0,
            },
        );
        // F6 (#582): a source whose audio was read before the restore has no read to come: its content is judged now,
        // by the worker, after the restore (the messages keep their order)
        if let Ok(list) = ctl.sources.lock() {
            for src in list.iter().filter(|x| x.repair.load(Ordering::SeqCst) && has_wav(x)) {
                send(s, Msg::Ready(src.clone()));
            }
        }
        // the fault switch of the no-decode check: decode one source during the restore
        // on purpose, so the gate's "no read row, no cache WAV" proof can fail
        if crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("decode") {
            let first = ctl.sources.lock().ok().and_then(|l| l.first().cloned());
            if let Some(src) = first {
                unsafe { start_read(&src) };
                loop {
                    let done =
                        src.wav.lock().map(|w| w.is_some()).unwrap_or(false) || src.failed.load(Ordering::SeqCst);
                    if done {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                unsafe { stop_worker(&src) };
            }
        }
        let row = format!(
            "{{\"event\":\"service\",\"restored\":true,\"version\":{},\"doc\":\"{}\",\"events\":{}}}",
            st.version,
            ctl.doc.id(),
            serde_json::to_string(&st.events).unwrap_or_else(|_| "{}".into()),
        );
        if let Ok(mut sr) = s.service_row.lock() {
            *sr = Some(row);
        }
        s.write_out();
        1
    }
}

/// One report row for every restore call (`kind`: `objects`, or `document` for the older end call of Reaper 7), also
/// when the call returns early.
unsafe fn restore_call(
    kind: &str,
    c: ARADocumentControllerRef,
    r: ARAArchiveReaderHostRef,
    filter: *const ARARestoreObjectsFilter,
) -> ARABool {
    let bytes = std::cell::Cell::new(0usize);
    // the older calls: the first progress call was made by `beginRestoringDocumentFromArchive` (the rule of ARA)
    if kind != "document" {
        archive_progress(c, true, 0.0);
    }
    let ok = if kind == "document" && crate::test_switch("DS_ARA_RESTORE_FAULT").as_deref() == Ok("old-archive-zero") {
        0
    } else {
        restore_archive(c, r, filter, &bytes)
    };
    archive_progress(c, true, 1.0);
    session().log(json!({"event": "archive_restore", "kind": kind, "bytes": bytes.get(), "ok": ok != 0}).to_string());
    ok
}

unsafe extern "C" fn dc_restoreObjectsFromArchive(
    c: ARADocumentControllerRef,
    reader: ARAArchiveReaderHostRef,
    filter: *const ARARestoreObjectsFilter,
) -> ARABool {
    guard("restoreObjectsFromArchive", 0, move || {
        restore_call("objects", c, reader, filter)
    })
}

// ---------------------------------------------------------------- the CLAP plugin

const PLUGIN_ID: *const c_char = cs!("com.cherryblossomvalley.drumspike.ara");

const EXT_ARA_FACTORY: &[u8] = b"org.ara-audio.ara.factory/2";
const EXT_ARA_FACTORY_DRAFT: &[u8] = b"org.ara-audio.ara.factory.draft/2";
const EXT_ARA_PLUGIN: &[u8] = b"org.ara-audio.ara.pluginextension/2";
const EXT_ARA_PLUGIN_DRAFT: &[u8] = b"org.ara-audio.ara.pluginextension.draft/2";

static FEATURES: SyncPtr<[*const c_char; 4]> = SyncPtr([
    cs!("audio-effect"),
    cs!("ara:supported"),
    cs!("ara:required"),
    std::ptr::null(),
]);

static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: PLUGIN_ID,
    name: cs!("Drum Spike ARA"),
    vendor: cs!("Cherry Blossom Valley"),
    url: cs!("https://github.com/Cherry-Blossom-Valley/drumspike"),
    manual_url: cs!(""),
    support_url: cs!(""),
    version: version_cs!(),
    description: cs!("Drum hit detection on the DAW's tracks (ARA)"),
    features: &FEATURES.0 as *const [*const c_char; 4] as *const *const c_char,
};

/// The CLAP ARA factory extension (`get_factory("org.ara-audio.ara.factory/2")`); the
/// test host reads it to reach the ARA factory.
#[repr(C)]
pub struct clap_ara_factory {
    pub get_factory_count: Option<unsafe extern "C" fn(*const clap_ara_factory) -> u32>,
    pub get_ara_factory: Option<unsafe extern "C" fn(*const clap_ara_factory, u32) -> *const ARAFactory>,
    pub get_plugin_id: Option<unsafe extern "C" fn(*const clap_ara_factory, u32) -> *const c_char>,
}
#[repr(C)]
pub struct clap_ara_plugin_extension {
    pub get_factory: Option<unsafe extern "C" fn(*const clap_plugin) -> *const ARAFactory>,
    pub bind_to_document_controller: Option<
        unsafe extern "C" fn(
            *const clap_plugin,
            ARADocumentControllerRef,
            ARAPlugInInstanceRoleFlags,
            ARAPlugInInstanceRoleFlags,
        ) -> *const ARAPlugInExtensionInstance,
    >,
}

unsafe extern "C" fn araf_count(_f: *const clap_ara_factory) -> u32 {
    guard("ara_factory_count", 0, move || 1)
}
unsafe extern "C" fn araf_get(_f: *const clap_ara_factory, i: u32) -> *const ARAFactory {
    guard("ara_factory_get", std::ptr::null(), move || {
        if i == 0 {
            &FACTORY.0
        } else {
            std::ptr::null()
        }
    })
}
unsafe extern "C" fn araf_id(_f: *const clap_ara_factory, i: u32) -> *const c_char {
    guard("ara_factory_id", std::ptr::null(), move || {
        if i == 0 {
            PLUGIN_ID
        } else {
            std::ptr::null()
        }
    })
}
static ARA_FACTORY_EXT: clap_ara_factory = clap_ara_factory {
    get_factory_count: Some(araf_count),
    get_ara_factory: Some(araf_get),
    get_plugin_id: Some(araf_id),
};

struct Plugin {
    clap: clap_plugin,
    ext: ARAPlugInExtensionInstance,
    sample_rate: Mutex<f64>,
    /// The document the ARA bind call joined this instance to (the editor shows its service).
    doc: Mutex<Option<Arc<DocShared>>>,
    /// The editor; made and dropped on the host's main thread only.
    editor: std::cell::RefCell<Option<editor::Editor>>,
    /// #805: the editor of a parent view with no window yet: the shield only, the web view comes with the window.
    waiting: std::cell::RefCell<Option<editor::Waiting>>,
    /// The name the host gave in `clap_host.name` (M1b7: the text of a missing playback control names it).
    host_name: String,
    /// The size the editor asks for, packed (width << 32 | height): read by any thread the host calls
    /// `get_size` from.
    gui_size: std::sync::atomic::AtomicU64,
    /// #599: the document this instance counts as an open editor of (set at `gui.set_parent`, taken at `gui.destroy` and when the instance goes).
    attached: Mutex<Option<Arc<DocShared>>>,
    /// #599: the editor of this instance is in a window (set at `gui.set_parent`, cleared at `gui.destroy`), even when the document was not known yet: the bind counts it.
    shown: AtomicBool,
    /// #640: the playback renderer of this instance, set by the bind when the host assigned the role (the audio thread reads it).
    render: std::sync::OnceLock<Arc<RenderInstance>>,
    /// #989: the channels of the main input and of the main output: 1 (mono) or 2 (stereo).
    channels: AtomicU32,
    /// #989: between `activate` and `deactivate`: the ports cannot be changed.
    active: AtomicBool,
}

impl Plugin {
    /// The editor of this instance is shown in a window: it counts for its document (once).
    pub(crate) fn note_attached(&self) {
        self.shown.store(true, Ordering::SeqCst);
        self.count_editor();
    }

    /// Counts this instance's editor for its document once, when both the window and the document are known (the bind can come after the window).
    pub(crate) fn count_editor(&self) {
        if !self.shown.load(Ordering::SeqCst) {
            return;
        }
        let doc = self.doc.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(doc) = doc else { return };
        let mut a = self.attached.lock().unwrap_or_else(|e| e.into_inner());
        if a.is_none() {
            *a = Some(doc.clone());
            drop(a);
            doc.editor_opened();
        }
    }

    /// The window of this instance's editor closed (or the instance goes): it no longer counts.
    pub(crate) fn note_detached(&self) {
        self.shown.store(false, Ordering::SeqCst);
        let doc = self.attached.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(doc) = doc {
            doc.editor_closed();
        }
    }
}

unsafe extern "C" fn pext_factory(_p: *const clap_plugin) -> *const ARAFactory {
    guard("pext_factory", std::ptr::null(), move || &FACTORY.0)
}
unsafe extern "C" fn pext_bind(
    p: *const clap_plugin,
    dc: ARADocumentControllerRef,
    known: ARAPlugInInstanceRoleFlags,
    assigned: ARAPlugInInstanceRoleFlags,
) -> *const ARAPlugInExtensionInstance {
    guard("bind_to_document_controller", std::ptr::null(), move || {
        let plugin = (*p).plugin_data as *mut Plugin;
        if !dc.is_null() {
            *(*plugin).doc.lock().unwrap_or_else(|e| e.into_inner()) = Some(controller_of(dc).doc.clone());
            (*plugin).count_editor(); // #599: a window that was shown before the document was known counts now
        }
        let me = plugin as *mut c_void;
        let has = |role: u32| assigned & role as i32 != 0;
        if has(kARAPlaybackRendererRole) {
            let r = Arc::new(RenderInstance::default());
            if (*plugin).render.set(r.clone()).is_ok() && !dc.is_null() {
                controller_of(dc)
                    .doc
                    .renderers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(r);
            }
        }
        (*plugin).ext = ARAPlugInExtensionInstance {
            structSize: std::mem::size_of::<ARAPlugInExtensionInstance>(),
            plugInExtensionRef: std::ptr::null_mut(),
            plugInExtensionInterface: std::ptr::null(),
            playbackRendererRef: if has(kARAPlaybackRendererRole) {
                me as _
            } else {
                std::ptr::null_mut()
            },
            playbackRendererInterface: if has(kARAPlaybackRendererRole) {
                &PR_INTERFACE.0
            } else {
                std::ptr::null()
            },
            editorRendererRef: if has(kARAEditorRendererRole) {
                me as _
            } else {
                std::ptr::null_mut()
            },
            editorRendererInterface: if has(kARAEditorRendererRole) {
                &ER_INTERFACE.0
            } else {
                std::ptr::null()
            },
            editorViewRef: if has(kARAEditorViewRole) {
                me as _
            } else {
                std::ptr::null_mut()
            },
            editorViewInterface: if has(kARAEditorViewRole) {
                &EV_INTERFACE.0
            } else {
                std::ptr::null()
            },
        };
        session().log(format!(
            "{{\"event\":\"bind_to_document_controller\",\"known_roles\":{known},\"assigned_roles\":{assigned}}}"
        ));
        &(*plugin).ext
    })
}
static ARA_PLUGIN_EXT: clap_ara_plugin_extension = clap_ara_plugin_extension {
    get_factory: Some(pext_factory),
    bind_to_document_controller: Some(pext_bind),
};

unsafe extern "C" fn ports_count(_p: *const clap_plugin, _is_input: bool) -> u32 {
    guard("ports_count", 1u32, move || 1u32)
}

unsafe extern "C" fn ports_get(
    p: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    guard("ports_get", false, move || {
        if index != 0 {
            return false;
        }
        let mut name = [0 as c_char; 256];
        for (i, b) in (if is_input { "In" } else { "Out" }).bytes().enumerate() {
            name[i] = b as c_char;
        }
        let channels = (*((*p).plugin_data as *const Plugin)).channels.load(Ordering::SeqCst);
        *info = clap_audio_port_info {
            id: if is_input { 0 } else { 1 },
            name,
            flags: CLAP_AUDIO_PORT_IS_MAIN,
            channel_count: channels,
            port_type: if channels == 2 {
                CLAP_PORT_STEREO.as_ptr()
            } else {
                CLAP_PORT_MONO.as_ptr()
            },
            in_place_pair: if is_input { 1 } else { 0 },
        };
        true
    })
}

/// #989: the channel count a port configuration asks for, when the plugin can take it: the main input and the main
/// output, both mono or both stereo. `None`: refused. The one rule of the CLAP extension and of the AAX factory info.
unsafe fn requested_channels(requests: *const clap_audio_port_configuration_request, count: u32) -> Option<u32> {
    if requests.is_null() || count != 2 {
        return None;
    }
    let both = std::slice::from_raw_parts(requests, 2);
    let channels = both[0].channel_count;
    let port_type = match channels {
        1 => CLAP_PORT_MONO,
        2 => CLAP_PORT_STEREO,
        _ => return None,
    };
    let fits = |r: &clap_audio_port_configuration_request| {
        r.port_index == 0
            && r.channel_count == channels
            && !r.port_type.is_null()
            && CStr::from_ptr(r.port_type) == port_type
    };
    (both[0].is_input != both[1].is_input && both.iter().all(fits)).then_some(channels)
}

unsafe extern "C" fn ports_can_apply(
    _p: *const clap_plugin,
    requests: *const clap_audio_port_configuration_request,
    count: u32,
) -> bool {
    guard("ports_can_apply", false, move || {
        requested_channels(requests, count).is_some()
    })
}

/// The host asked for the change, so it gets no rescan call (`clap/ext/configurable-audio-ports.h`).
unsafe extern "C" fn ports_apply(
    p: *const clap_plugin,
    requests: *const clap_audio_port_configuration_request,
    count: u32,
) -> bool {
    guard("ports_apply", false, move || {
        let plugin: &Plugin = &*((*p).plugin_data as *const Plugin);
        if plugin.active.load(Ordering::SeqCst) {
            return false;
        }
        let Some(channels) = requested_channels(requests, count) else {
            return false;
        };
        plugin.channels.store(channels, Ordering::SeqCst);
        true
    })
}

static CONFIGURABLE_AUDIO_PORTS: clap_plugin_configurable_audio_ports = clap_plugin_configurable_audio_ports {
    can_apply_configuration: Some(ports_can_apply),
    apply_configuration: Some(ports_apply),
};

/// #805: the plugin takes no MIDI, so it offers no `clap.note-ports`: the AU wrapper then has no MIDI input to show. Only the
/// gate build, with the test switch `DS_ARA_NOTE_PORTS_FAULT=input`, offers one input port, so the stage `au-midi` can be shown to fail.
fn offers_note_input() -> bool {
    test_switch("DS_ARA_NOTE_PORTS_FAULT").as_deref() == Ok("input")
}

unsafe extern "C" fn note_ports_count(_p: *const clap_plugin, is_input: bool) -> u32 {
    u32::from(is_input)
}

unsafe extern "C" fn note_ports_get(
    _p: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_sys::ext::note_ports::clap_note_port_info,
) -> bool {
    if index != 0 || !is_input || info.is_null() {
        return false;
    }
    let mut name = [0 as c_char; clap_sys::string_sizes::CLAP_NAME_SIZE];
    for (d, b) in name.iter_mut().zip(b"fault".iter()) {
        *d = *b as c_char;
    }
    *info = clap_sys::ext::note_ports::clap_note_port_info {
        id: 0,
        supported_dialects: clap_sys::ext::note_ports::CLAP_NOTE_DIALECT_MIDI,
        preferred_dialect: clap_sys::ext::note_ports::CLAP_NOTE_DIALECT_MIDI,
        name,
    };
    true
}

static NOTE_PORTS_FAULT: clap_sys::ext::note_ports::clap_plugin_note_ports =
    clap_sys::ext::note_ports::clap_plugin_note_ports {
        count: Some(note_ports_count),
        get: Some(note_ports_get),
    };

static AUDIO_PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports {
    count: Some(ports_count),
    get: Some(ports_get),
};

unsafe extern "C" fn p_init(_p: *const clap_plugin) -> bool {
    guard("init", true, move || {
        start_worker(session());
        true
    })
}

unsafe extern "C" fn p_destroy(p: *const clap_plugin) {
    guard("destroy", (), move || {
        let plugin = &*((*p).plugin_data as *mut Plugin);
        plugin.note_detached();
        if let (Some(r), Some(doc)) = (
            plugin.render.get(),
            plugin.doc.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        ) {
            doc.renderers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|x| !Arc::ptr_eq(x, r));
        }
        drop(Box::from_raw((*p).plugin_data as *mut Plugin));
    })
}

unsafe extern "C" fn p_activate(p: *const clap_plugin, sr: f64, _min: u32, _max: u32) -> bool {
    guard("activate", false, move || {
        let plugin: &Plugin = &*((*p).plugin_data as *mut Plugin);
        *plugin.sample_rate.lock().unwrap_or_else(|e| e.into_inner()) = sr;
        PROCESS_RATE_BITS.store(sr.to_bits(), Ordering::Relaxed);
        transport::read_switches(); // off the audio thread: the process call reads atomics only
        render::read_switches();
        PORTS_FAULT.store(
            match test_switch("DS_ARA_PORTS_FAULT").as_deref() {
                Ok("swap") => 1,
                Ok("drop") => 2,
                _ => 0,
            },
            Ordering::Relaxed,
        );
        // #666: the sources are converted to this rate (off the audio thread; a clip added before the activation too)
        if let Some(r) = plugin.render.get() {
            // #1018: a render may start right after this call, so the audio still being read is waited for (bounded)
            if let Some((ms, pending, end)) = r.wait_for_reads() {
                session().log_deferred(
                    json!({"event": "activate_wait", "ms": ms, "pending": pending, "reason": end.name()}).to_string(),
                );
            }
            r.rebuild();
        }
        let _ = transport::now_us(); // makes the clock the process call stamps with
        plugin.active.store(true, Ordering::SeqCst);
        true
    })
}

unsafe extern "C" fn p_deactivate(p: *const clap_plugin) {
    guard("deactivate", (), move || {
        let plugin: &Plugin = &*((*p).plugin_data as *mut Plugin);
        plugin.active.store(false, Ordering::SeqCst);
        transport::clear(p as u64)
    })
}
unsafe extern "C" fn p_start(_p: *const clap_plugin) -> bool {
    guard("start_processing", true, move || true)
}
unsafe extern "C" fn p_stop(_p: *const clap_plugin) {
    guard("stop_processing", (), move || {})
}
unsafe extern "C" fn p_reset(p: *const clap_plugin) {
    guard("reset", (), move || transport::clear(p as u64))
}

// ---- the evidence rows (M1b4): what a host sends. They change no behaviour.

/// The time since the first call of this function, in ms.
fn mono_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

const UNSET: u64 = u64::MAX;

/// True for the first call, and then at most once per `gap_ms` (the rate limit of the rows
/// that a host may send many times a second).
fn rate_gate(last: &AtomicU64, now_ms: u64, gap_ms: u64) -> bool {
    let prev = last.load(Ordering::SeqCst);
    (prev == UNSET || now_ms.saturating_sub(prev) >= gap_ms)
        && last
            .compare_exchange(prev, now_ms, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
}

/// The rows of one kind of host call, one a second at most. A row that the limit holds back is
/// not lost: the newest one waits and the worker writes it when the second is over.
struct RateRows {
    last: AtomicU64,
    pending: Mutex<Option<String>>,
}

impl RateRows {
    const fn new() -> Self {
        RateRows {
            last: AtomicU64::new(UNSET),
            pending: Mutex::new(None),
        }
    }

    /// The row to write now, or `None` when it must wait (the newest waiting row is kept).
    fn offer(&self, row: String, now_ms: u64, gap_ms: u64) -> Option<String> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if rate_gate(&self.last, now_ms, gap_ms) {
            *pending = None;
            Some(row)
        } else {
            *pending = Some(row);
            None
        }
    }

    /// The waiting row, when the second is over.
    fn flush(&self, now_ms: u64, gap_ms: u64) -> Option<String> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_some() && rate_gate(&self.last, now_ms, gap_ms) {
            pending.take()
        } else {
            None
        }
    }
}

static SELECTION_ROWS: RateRows = RateRows::new();
static HIDE_ROWS: RateRows = RateRows::new();
static APPLIED_ROWS: RateRows = RateRows::new();

/// What the audio thread saw. It only sets atomics here: the row is written by the worker
/// ([`Session::poll_evidence`]), never on the audio thread. 0: not seen, 1: seen, 2: written.
static PROCESS_SEEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static PROCESS_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PROCESS_RATE_BITS: AtomicU64 = AtomicU64::new(0);
static TRANSPORT_SEEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static TRANSPORT_FLAGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The position as the host gave it: CLAP seconds in fixed point (2^31 per second).
static TRANSPORT_SECONDS_BITS: AtomicU64 = AtomicU64::new(0);

/// The audio thread's part of the evidence: a few atomic stores, no lock, no allocation.
/// #640: what the host gives a plugin as input, for the report (atomics only; the worker writes the rows). `INPUT_STATE`:
/// 0 nothing yet, 1 the first block was seen, 2 logged. `PEAK_STATE`: 0 searching, 1 found, 2 logged, 3 not found in the
/// first `PEAK_BLOCKS` blocks (logged as such).
static INPUT_STATE: AtomicU32 = AtomicU32::new(0);
static INPUT_PORTS: AtomicU32 = AtomicU32::new(0);
static INPUT_CHANNELS: AtomicU32 = AtomicU32::new(0);
static PEAK_STATE: AtomicU32 = AtomicU32::new(0);
static PEAK_BITS: AtomicU32 = AtomicU32::new(0);
static PEAK_BLOCK: AtomicU64 = AtomicU64::new(0);
static PROCESS_BLOCKS: AtomicU64 = AtomicU64::new(0);
const PEAK_BLOCKS: u64 = 4096;

unsafe fn note_input(pr: &clap_process) {
    let block = PROCESS_BLOCKS.fetch_add(1, Ordering::Relaxed);
    if pr.audio_inputs.is_null() || pr.audio_inputs_count == 0 {
        if INPUT_STATE.load(Ordering::Relaxed) == 0 {
            INPUT_PORTS.store(0, Ordering::Relaxed);
            INPUT_CHANNELS.store(0, Ordering::Relaxed);
            INPUT_STATE.store(1, Ordering::Release);
        }
        return;
    }
    let input = &*pr.audio_inputs;
    if INPUT_STATE.load(Ordering::Relaxed) == 0 {
        INPUT_PORTS.store(pr.audio_inputs_count, Ordering::Relaxed);
        INPUT_CHANNELS.store(input.channel_count, Ordering::Relaxed);
        INPUT_STATE.store(1, Ordering::Release);
    }
    if PEAK_STATE.load(Ordering::Relaxed) != 0 {
        return;
    }
    if block >= PEAK_BLOCKS {
        PEAK_STATE.store(3, Ordering::Release);
        return;
    }
    if input.data32.is_null() {
        return;
    }
    let mut peak = 0f32;
    for c in 0..input.channel_count as usize {
        let src = *input.data32.add(c);
        if src.is_null() {
            continue;
        }
        for v in std::slice::from_raw_parts(src, pr.frames_count as usize) {
            peak = peak.max(v.abs());
        }
    }
    if peak > 0.0 {
        PEAK_BITS.store(peak.to_bits(), Ordering::Relaxed);
        PEAK_BLOCK.store(block, Ordering::Relaxed);
        PEAK_STATE.store(1, Ordering::Release);
    }
}

unsafe fn note_process(process: *const clap_process) {
    let pr = &*process;
    note_input(pr);
    if PROCESS_SEEN.load(Ordering::Relaxed) == 0 {
        PROCESS_FRAMES.store(pr.frames_count, Ordering::Relaxed);
        PROCESS_SEEN.store(1, Ordering::Release);
    }
    if TRANSPORT_SEEN.load(Ordering::Relaxed) == 0 && !pr.transport.is_null() {
        let t = &*pr.transport;
        TRANSPORT_FLAGS.store(t.flags, Ordering::Relaxed);
        TRANSPORT_SECONDS_BITS.store(t.song_pos_seconds as u64, Ordering::Relaxed);
        TRANSPORT_SEEN.store(1, Ordering::Release);
    }
}

impl Session {
    /// Write the rows `process_first` and `transport_seen` once, when the audio thread saw
    /// them. Called by the worker, never by the audio thread.
    fn poll_evidence(&self) {
        use clap_sys::events::*;
        let mut wrote = false;
        let writer = format!("{:?}", std::thread::current().id());
        if PROCESS_SEEN
            .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.log(
                json!({
                    "event": "process_first",
                    "sample_rate": f64::from_bits(PROCESS_RATE_BITS.load(Ordering::Relaxed)),
                    "frames": PROCESS_FRAMES.load(Ordering::Relaxed),
                    "writer_thread": writer,
                })
                .to_string(),
            );
            wrote = true;
        }
        if TRANSPORT_SEEN
            .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let f = TRANSPORT_FLAGS.load(Ordering::Relaxed);
            self.log(
                json!({
                    "event": "transport_seen",
                    // M1b5: where the position of the page comes from. ARA gives a plugin no
                    // transport, so the process call is the only source.
                    "source": "clap_process",
                    "has_seconds": f & CLAP_TRANSPORT_HAS_SECONDS_TIMELINE != 0,
                    "has_beats": f & CLAP_TRANSPORT_HAS_BEATS_TIMELINE != 0,
                    "has_tempo": f & CLAP_TRANSPORT_HAS_TEMPO != 0,
                    "is_playing": f & CLAP_TRANSPORT_IS_PLAYING != 0,
                    "position_seconds": (TRANSPORT_SECONDS_BITS.load(Ordering::Relaxed) as i64) as f64 / 2_147_483_648.0,
                    "writer_thread": writer,
                })
                .to_string(),
            );
            wrote = true;
        }
        if INPUT_STATE
            .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.log(
                json!({
                    "event": "process_input",
                    "input_ports": INPUT_PORTS.load(Ordering::Relaxed),
                    "input_channels": INPUT_CHANNELS.load(Ordering::Relaxed),
                    "writer_thread": writer,
                })
                .to_string(),
            );
            wrote = true;
        }
        for (from, found) in [(1u32, true), (3u32, false)] {
            if PEAK_STATE
                .compare_exchange(from, 2, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                self.log(
                    json!({
                        "event": "process_input_peak",
                        "found": found,
                        "peak": found.then(|| f64::from(f32::from_bits(PEAK_BITS.load(Ordering::Relaxed)))),
                        "block": found.then(|| PEAK_BLOCK.load(Ordering::Relaxed)),
                        "blocks_scanned": if found { PEAK_BLOCK.load(Ordering::Relaxed) + 1 } else { PEAK_BLOCKS },
                        "writer_thread": writer,
                    })
                    .to_string(),
                );
                wrote = true;
            }
        }
        // the rows that the rate limit held back, and the rows the host's main thread left
        for pending in [
            SELECTION_ROWS.flush(mono_ms(), 1000),
            HIDE_ROWS.flush(mono_ms(), 1000),
            APPLIED_ROWS.flush(mono_ms(), 1000),
        ]
        .into_iter()
        .flatten()
        {
            self.log(pending);
            wrote = true;
        }
        if ROWS_DIRTY.swap(false, Ordering::SeqCst) || wrote {
            self.write_out();
        }
    }
}

// ---- the state extension (M1b4): LUNA asks every plugin for its state when it makes an
// instance, and logs "loadPreset failed" when the plugin has none. The ARA archive holds the
// data, so the state is only a small versioned blob.

const STATE_MAGIC: &[u8; 6] = b"DSARA\0";
const STATE_VERSION: u32 = 1;

fn state_blob() -> Vec<u8> {
    let mut b = STATE_MAGIC.to_vec();
    b.extend_from_slice(&STATE_VERSION.to_le_bytes());
    b
}

/// Load never fails the host's instance creation: an empty stream, a newer version and
/// garbage are all accepted and ignored. `DS_ARA_STATE_FAULT=strict` (the check's fault run)
/// refuses what is not a blob of version 1.
fn state_accepts(bytes: &[u8]) -> bool {
    if crate::test_switch("DS_ARA_STATE_FAULT").as_deref() == Ok("strict") {
        return bytes == state_blob().as_slice();
    }
    true
}

/// M1b10: one report row for every call of the host to the state (evidence for the next run in a
/// real host: LUNA logs "loadPreset failed" and the report did not say whether LUNA calls the state
/// at all). The calls are on the host's main thread, never on the audio thread; a host saves the
/// state a few times in a session, so the report is written at once.
fn state_row(kind: &str, bytes: usize, ok: bool) {
    if crate::test_switch("DS_ARA_STATE_FAULT").as_deref() == Ok("no-rows") {
        return; // the fault run: the call of the host is not reported
    }
    // a row from the host's main thread: the worker writes the file (a state call never waits for the
    // report lock that the worker holds while it writes)
    session().log_deferred(json!({"event": "state_call", "kind": kind, "bytes": bytes, "ok": ok}).to_string());
}

unsafe extern "C" fn state_save(_p: *const clap_plugin, stream: *const clap_sys::stream::clap_ostream) -> bool {
    let ok = state_save_inner(stream);
    state_row("save", state_blob().len(), ok);
    ok
}

unsafe fn state_save_inner(stream: *const clap_sys::stream::clap_ostream) -> bool {
    guard("state_save", false, move || {
        let Some(write) = (*stream).write else { return false };
        let blob = state_blob();
        let mut done = 0usize;
        while done < blob.len() {
            let n = write(
                stream,
                blob[done..].as_ptr() as *const c_void,
                (blob.len() - done) as u64,
            );
            if n <= 0 {
                return false;
            }
            done += n as usize;
        }
        true
    })
}

unsafe extern "C" fn state_load(_p: *const clap_plugin, stream: *const clap_sys::stream::clap_istream) -> bool {
    let (ok, bytes) = state_load_inner(stream);
    state_row("load", bytes, ok);
    ok
}

/// The answer of a load and the number of bytes the host's stream gave.
unsafe fn state_load_inner(stream: *const clap_sys::stream::clap_istream) -> (bool, usize) {
    guard("state_load", (false, 0), move || {
        let Some(read) = (*stream).read else {
            return (state_accepts(&[]), 0);
        };
        let mut got: Vec<u8> = Vec::new();
        let mut buf = [0u8; 256];
        // a bound: no state of this plugin is larger, and a host stream must not hold the thread
        while got.len() < 65_536 {
            let n = read(stream, buf.as_mut_ptr() as *mut c_void, buf.len() as u64);
            if n <= 0 {
                break;
            }
            got.extend_from_slice(&buf[..(n as usize).min(buf.len())]);
        }
        (state_accepts(&got), got.len())
    })
}

static STATE_EXT: clap_sys::ext::state::clap_plugin_state = clap_sys::ext::state::clap_plugin_state {
    save: Some(state_save),
    load: Some(state_load),
};

/// #994: the fault switch `DS_ARA_PORTS_FAULT` of the pass-through: 1 = `swap`, 2 = `drop`, 0 = off. Set by `activate`,
/// off the audio thread; `process` reads the atomic only.
static PORTS_FAULT: AtomicU32 = AtomicU32::new(0);

/// The audio thread. An instance with the playback renderer role plays the clips the host added to it at the song
/// position of the block (#640; silence when the transport does not play or gives no seconds); an instance without it
/// passes the main input through, channel by channel (silence without an input). Nothing else is touched. The analysis runs on its
/// own threads and is never reached here, except under the fault switch, which runs it inside `process` on purpose
/// (the overrun proof).
unsafe extern "C" fn p_process(p: *const clap_plugin, process: *const clap_process) -> clap_process_status {
    guard("process", CLAP_PROCESS_CONTINUE, move || {
        let s = session();
        if s.fault && !s.fault_ran.swap(true, Ordering::SeqCst) {
            s.run_fault_job();
        }
        note_process(process);
        // M1b5: the transport for the page, atomics only (see transport.rs)
        let rate = f64::from_bits(PROCESS_RATE_BITS.load(Ordering::Relaxed));
        transport::note(process, rate, p as u64);
        let pr = &*process;
        let frames = pr.frames_count as usize;
        let renderer = if p.is_null() {
            None
        } else {
            (*((*p).plugin_data as *mut Plugin)).render.get()
        };
        // #640: the song position of the block, when the host plays and gives seconds
        let song_pos = if pr.transport.is_null() {
            None
        } else {
            let t = &*pr.transport;
            let want =
                clap_sys::events::CLAP_TRANSPORT_IS_PLAYING | clap_sys::events::CLAP_TRANSPORT_HAS_SECONDS_TIMELINE;
            (t.flags & want == want).then(|| t.song_pos_seconds as f64 / 2_147_483_648.0)
        };
        // #740: the preview voice plays through this instance while the host does not play (see `render::Preview`)
        let daw_plays =
            !pr.transport.is_null() && (*pr.transport).flags & clap_sys::events::CLAP_TRANSPORT_IS_PLAYING != 0;
        let preview = match (renderer, render::preview_if_made()) {
            (Some(r), Some(pv)) => {
                let own = render::Listener {
                    table: &r.published,
                    wait: &r.preview_wait,
                };
                pv.begin_block(p as u64, transport::now_us(), daw_plays, own, frames, rate)
                    .then_some(pv)
            }
            _ => None,
        };
        if pr.audio_outputs_count > 0 {
            let out = &*pr.audio_outputs;
            let input = if pr.audio_inputs_count > 0 {
                &*pr.audio_inputs
            } else {
                std::ptr::null()
            };
            for c in 0..out.channel_count as usize {
                let dst = *out.data32.add(c);
                if dst.is_null() {
                    continue;
                }
                if let Some(r) = renderer {
                    let buf = std::slice::from_raw_parts_mut(dst, frames);
                    buf.fill(0.0);
                    if let Some(pos) = song_pos {
                        r.published.with(|table| render::add_channel(table, rate, pos, c, buf));
                    }
                    if let Some(pv) = preview {
                        pv.add_channel(rate, c, buf);
                    }
                    continue;
                }
                // #994: the fault switch `DS_ARA_PORTS_FAULT` (read at `activate`): the second channel goes to the first
                // output and the other way round (`swap`), or the second output is silent (`drop`)
                let from = match (PORTS_FAULT.load(Ordering::Relaxed), c) {
                    (1, 0) => 1,
                    (1, 1) => 0,
                    _ => c,
                };
                let src: *const f32 = if !input.is_null() && ((*input).channel_count as usize) > from {
                    *(*input).data32.add(from)
                } else {
                    std::ptr::null()
                };
                if src.is_null() || (PORTS_FAULT.load(Ordering::Relaxed) == 2 && c == 1) {
                    std::ptr::write_bytes(dst, 0, frames);
                } else if !std::ptr::eq(src, dst) {
                    // a host may process in place (the same buffer in and out): nothing to copy then, and the
                    // two ranges of one buffer must never go to `copy_nonoverlapping`
                    std::ptr::copy(src, dst, frames);
                }
            }
        }
        if let Some(pv) = preview {
            pv.end_block(frames);
        }
        CLAP_PROCESS_CONTINUE
    })
}

unsafe extern "C" fn p_get_extension(_p: *const clap_plugin, id: *const c_char) -> *const c_void {
    guard("get_extension", std::ptr::null(), move || {
        let id = CStr::from_ptr(id).to_bytes();
        if id == CLAP_EXT_AUDIO_PORTS.to_bytes() {
            return &AUDIO_PORTS as *const _ as *const c_void;
        }
        if id == CLAP_EXT_CONFIGURABLE_AUDIO_PORTS.to_bytes()
            || id == CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT.to_bytes()
        {
            return &CONFIGURABLE_AUDIO_PORTS as *const _ as *const c_void;
        }
        if id == clap_sys::ext::note_ports::CLAP_EXT_NOTE_PORTS.to_bytes() && offers_note_input() {
            return &NOTE_PORTS_FAULT as *const _ as *const c_void;
        }
        if id == EXT_ARA_PLUGIN || id == EXT_ARA_PLUGIN_DRAFT {
            return &ARA_PLUGIN_EXT as *const _ as *const c_void;
        }
        if id == clap_sys::ext::gui::CLAP_EXT_GUI.to_bytes() {
            return &editor::PLUGIN_GUI as *const _ as *const c_void;
        }
        if id == clap_sys::ext::state::CLAP_EXT_STATE.to_bytes() {
            return &STATE_EXT as *const _ as *const c_void;
        }
        std::ptr::null()
    })
}

unsafe extern "C" fn p_on_main_thread(_p: *const clap_plugin) {
    guard("on_main_thread", (), move || {})
}

// #640: the playback renderer plays the clips the host adds to it (see render.rs)
unsafe extern "C" fn pr_addPlaybackRegion(rendererRef: ARAPlaybackRendererRef, r: ARAPlaybackRegionRef) {
    guard("addPlaybackRegion", (), move || {
        pr_change(rendererRef, r, true);
    })
}
unsafe extern "C" fn pr_removePlaybackRegion(rendererRef: ARAPlaybackRendererRef, r: ARAPlaybackRegionRef) {
    guard("removePlaybackRegion", (), move || {
        pr_change(rendererRef, r, false);
    })
}

/// #640: the host adds a clip to a renderer or takes it away. The region is read only when it is live (a ref of a destroyed
/// region reaches nothing). The table is built here, on the host's thread, never on the audio thread.
unsafe fn pr_change(rendererRef: ARAPlaybackRendererRef, r: ARAPlaybackRegionRef, add: bool) {
    let plugin = &*(rendererRef as *const Plugin);
    let Some(render) = plugin.render.get() else { return };
    let doc = plugin.doc.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let live = doc.as_ref().is_some_and(|d| {
        d.live_regions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&(r as usize))
    });
    let (id, src) = if live {
        let region = &*(r as *const PlaybackRegion);
        (region.id, region.src.clone())
    } else {
        (0, None)
    };
    {
        let mut m = render.members.lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|(x, _)| *x != id);
        if add {
            if let Some(src) = src {
                m.push((id, src));
            }
        }
    }
    let count = if add {
        render.added.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        render.removed.fetch_add(1, Ordering::SeqCst) + 1
    };
    render.rebuild();
    session().log(
        json!({
            "event": "renderer_region",
            "action": if add { "add" } else { "remove" },
            "renderer": format!("{:x}", rendererRef as usize),
            "region": id,
            "live": live,
            "count": count,
            "added": render.added.load(Ordering::SeqCst),
            "removed": render.removed.load(Ordering::SeqCst),
            "clips": render.members.lock().unwrap_or_else(|e| e.into_inner()).len(),
        })
        .to_string(),
    );
}
static PR_INTERFACE: SyncPtr<ARAPlaybackRendererInterface> = SyncPtr(ARAPlaybackRendererInterface {
    structSize: std::mem::size_of::<ARAPlaybackRendererInterface>(),
    addPlaybackRegion: Some(pr_addPlaybackRegion),
    removePlaybackRegion: Some(pr_removePlaybackRegion),
});

unsafe extern "C" fn er_addPlaybackRegion(
    _editorRendererRef: ARAEditorRendererRef,
    _playbackRegionRef: ARAPlaybackRegionRef,
) {
    guard("er_addPlaybackRegion", (), move || {})
}
unsafe extern "C" fn er_removePlaybackRegion(
    _editorRendererRef: ARAEditorRendererRef,
    _playbackRegionRef: ARAPlaybackRegionRef,
) {
    guard("er_removePlaybackRegion", (), move || {})
}
unsafe extern "C" fn er_addRegionSequence(
    _editorRendererRef: ARAEditorRendererRef,
    _regionSequenceRef: ARARegionSequenceRef,
) {
    guard("er_addRegionSequence", (), move || {})
}
unsafe extern "C" fn er_removeRegionSequence(
    _editorRendererRef: ARAEditorRendererRef,
    _regionSequenceRef: ARARegionSequenceRef,
) {
    guard("er_removeRegionSequence", (), move || {})
}
static ER_INTERFACE: SyncPtr<ARAEditorRendererInterface> = SyncPtr(ARAEditorRendererInterface {
    structSize: std::mem::size_of::<ARAEditorRendererInterface>(),
    addPlaybackRegion: Some(er_addPlaybackRegion),
    removePlaybackRegion: Some(er_removePlaybackRegion),
    addRegionSequence: Some(er_addRegionSequence),
    removeRegionSequence: Some(er_removeRegionSequence),
});

/// The most ids of a selection or of a hide list that the plugin reads from one call (a hostile or broken host).
const VIEW_LIST_MAX: usize = 4096;

/// The document of the plugin instance that the host's editor view ref names (the ref is the plugin, see `pext_bind`).
unsafe fn doc_of_view(editor_view_ref: ARAEditorViewRef) -> Option<Arc<DocShared>> {
    if editor_view_ref.is_null() {
        return None;
    }
    let plugin = &*(editor_view_ref as *const Plugin);
    plugin.doc.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

impl DocShared {
    /// M1b13: the host selected something (a callback of the host, main thread): keep it, and tell the page when what it shows
    /// changed. Returns the payload for the report row. The fault `keep-range` drops an empty selection, so the page keeps its
    /// range; the fault `round` makes every source count as changed.
    fn selection_set(&self, raw: selection::RawSel) -> Value {
        let fault = selection::Fault::read();
        if fault.keep_range && !raw.names_track() && raw.range.is_none() {
            let (payload, n) = self.selection_step(|_, _, _| {});
            if let Some(n) = n {
                self.selection_send(&payload, n);
            }
            return payload;
        }
        let (payload, n) = self.selection_step(|v, facts, order| {
            // a selection that names a track of the plugin is the one a later range alone maps through
            if raw.names_track() && !selection::tracks_named(&raw, facts, order).is_empty() {
                v.named = raw.clone();
            }
            v.raw = raw;
            v.seen = true;
        });
        if let Some(n) = n {
            self.selection_send(&payload, n);
        }
        if fault.round {
            let list: Vec<Arc<SourceState>> = self
                .members
                .lock()
                .map(|m| m.iter().filter_map(std::sync::Weak::upgrade).collect())
                .unwrap_or_default();
            for s in &list {
                touch(s);
            }
        }
        payload
    }

    /// M1b13: the host hides these region sequences (every call replaces the list).
    fn selection_hide(&self, hidden: Vec<u64>) -> Value {
        let (payload, n) = self.selection_step(|v, _, _| v.hidden = hidden);
        if let Some(n) = n {
            self.selection_send(&payload, n);
        }
        payload
    }
}

/// The ids of a list of refs of the host: a counter for a region sequence (never a pointer), and the id of a live playback
/// region for a region (a ref that is not in the live set is not read).
unsafe fn read_refs<T>(base: *const *mut T, count: usize) -> Vec<usize> {
    if base.is_null() || count == 0 {
        return Vec::new();
    }
    (0..count.min(VIEW_LIST_MAX))
        .map(|i| base.add(i).read_unaligned() as usize)
        .collect()
}

/// A selection of the host (M1b4 rows, M1b13 follow): the plugin copies the ids and the range during the call (the host's
/// pointers are valid only then), keeps them, and tells the page what they mean. The callback blocks on nothing and writes no
/// file: the row is kept and the worker writes it. The row names the counts, the names of the selected DAW tracks, the range of
/// the host and what the plugin made of it; the first call and then one a second.
unsafe extern "C" fn ev_notifySelection(editorViewRef: ARAEditorViewRef, selection: *const ARAViewSelection) {
    guard("notifySelection", (), move || {
        let doc = doc_of_view(editorViewRef);
        let mut raw = selection::RawSel::default();
        let (mut regions, mut sequences, mut range) = (0usize, 0usize, false);
        if !selection.is_null() {
            // the struct of the host must reach the field before the plugin reads it
            let declared = std::ptr::addr_of!((*selection).structSize).read_unaligned();
            let end = |off: usize| off + std::mem::size_of::<usize>();
            if declared >= end(std::mem::offset_of!(ARAViewSelection, playbackRegionRefsCount)) {
                regions = std::ptr::addr_of!((*selection).playbackRegionRefsCount).read_unaligned();
            }
            if declared >= end(std::mem::offset_of!(ARAViewSelection, regionSequenceRefsCount)) {
                sequences = std::ptr::addr_of!((*selection).regionSequenceRefsCount).read_unaligned();
            }
            if declared >= end(std::mem::offset_of!(ARAViewSelection, timeRange)) {
                let tr = std::ptr::addr_of!((*selection).timeRange).read_unaligned();
                range = !tr.is_null();
                if range {
                    let start = std::ptr::addr_of!((*tr).start).read_unaligned();
                    let duration = std::ptr::addr_of!((*tr).duration).read_unaligned();
                    raw.range = Some((start, duration));
                }
            }
            if declared >= end(std::mem::offset_of!(ARAViewSelection, regionSequenceRefs)) {
                let base = std::ptr::addr_of!((*selection).regionSequenceRefs).read_unaligned();
                raw.sequences = read_refs(base, sequences).into_iter().map(|r| r as u64).collect();
            }
            if declared >= end(std::mem::offset_of!(ARAViewSelection, playbackRegionRefs)) {
                let base = std::ptr::addr_of!((*selection).playbackRegionRefs).read_unaligned();
                if let Some(d) = &doc {
                    let live = d.live_regions.lock().unwrap_or_else(|e| e.into_inner());
                    raw.regions = read_refs(base, regions)
                        .into_iter()
                        .filter(|r| live.contains(r))
                        .map(|r| (*(r as *const PlaybackRegion)).id)
                        .collect();
                }
            }
        }
        let names: Vec<String> = doc
            .as_ref()
            .map(|d| {
                let seqs = d.sequences.lock().unwrap_or_else(|e| e.into_inner());
                raw.sequences
                    .iter()
                    .filter_map(|id| seqs.get(id).and_then(|q| q.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let (start, duration) = raw.range.unzip();
        let resolved = doc.as_ref().map(|d| d.selection_set(raw)).unwrap_or(Value::Null);
        let mut row = json!({"event": "view_selection", "playback_regions": regions, "region_sequences": sequences, "time_range": range,
            "sequence_names": names, "range_start_s": start, "range_duration_s": duration,
            "tracks": resolved["tracks"], "none": resolved["none"], "ranges": resolved["ranges"], "range_why": resolved["range_why"]});
        if selection::Fault::read().no_row {
            // the fault run: the row has the counts of M1b4 only
            row = json!({"event": "view_selection", "playback_regions": regions, "region_sequences": sequences, "time_range": range});
        }
        let row = row.to_string();
        // the callback only keeps the row; the worker writes the file (S1)
        if let Some(row) = SELECTION_ROWS.offer(row, mono_ms(), 1000) {
            session().log_deferred(row);
        }
    })
}
unsafe extern "C" fn ev_notifyHideRegionSequences(
    editorViewRef: ARAEditorViewRef,
    regionSequenceRefsCount: ARASize,
    regionSequenceRefs: *const ARARegionSequenceRef,
) {
    guard("notifyHideRegionSequences", (), move || {
        let hidden: Vec<u64> = read_refs(regionSequenceRefs as *const *mut c_void, regionSequenceRefsCount)
            .into_iter()
            .map(|r| r as u64)
            .collect();
        let resolved = doc_of_view(editorViewRef)
            .map(|d| d.selection_hide(hidden))
            .unwrap_or(Value::Null);
        let row = json!({"event": "view_hide_sequences", "count": regionSequenceRefsCount, "hidden_tracks": resolved["hidden"]}).to_string();
        if let Some(row) = HIDE_ROWS.offer(row, mono_ms(), 1000) {
            session().log_deferred(row);
        }
    })
}
static EV_INTERFACE: SyncPtr<ARAEditorViewInterface> = SyncPtr(ARAEditorViewInterface {
    structSize: std::mem::size_of::<ARAEditorViewInterface>(),
    notifySelection: Some(ev_notifySelection),
    notifyHideRegionSequences: Some(ev_notifyHideRegionSequences),
});

unsafe extern "C" fn f_count(_f: *const clap_plugin_factory) -> u32 {
    guard("plugin_factory_count", 0, move || 1)
}
unsafe extern "C" fn f_desc(_f: *const clap_plugin_factory, i: u32) -> *const clap_plugin_descriptor {
    guard("plugin_factory_descriptor", std::ptr::null(), move || {
        if i == 0 {
            &DESCRIPTOR
        } else {
            std::ptr::null()
        }
    })
}
/// The name of the host (`clap_host.name`), copied: the text for the page and the report.
unsafe fn host_name_of(host: *const clap_host) -> String {
    if host.is_null() || (*host).name.is_null() {
        return String::new();
    }
    CStr::from_ptr((*host).name)
        .to_string_lossy()
        .chars()
        .take(64)
        .collect()
}

unsafe extern "C" fn f_create(
    _f: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    guard("create_plugin", std::ptr::null(), move || {
        if CStr::from_ptr(id) != CStr::from_ptr(PLUGIN_ID) {
            return std::ptr::null();
        }
        let p = Box::into_raw(Box::new(Plugin {
            clap: clap_plugin {
                desc: &DESCRIPTOR,
                plugin_data: std::ptr::null_mut(),
                init: Some(p_init),
                destroy: Some(p_destroy),
                activate: Some(p_activate),
                deactivate: Some(p_deactivate),
                start_processing: Some(p_start),
                stop_processing: Some(p_stop),
                reset: Some(p_reset),
                process: Some(p_process),
                get_extension: Some(p_get_extension),
                on_main_thread: Some(p_on_main_thread),
            },
            ext: std::mem::zeroed(),
            sample_rate: Mutex::new(0.0),
            doc: Mutex::new(None),
            editor: std::cell::RefCell::new(None),
            waiting: std::cell::RefCell::new(None),
            host_name: host_name_of(host),
            gui_size: std::sync::atomic::AtomicU64::new((1000u64 << 32) | 640),
            attached: Mutex::new(None),
            shown: AtomicBool::new(false),
            render: std::sync::OnceLock::new(),
            channels: AtomicU32::new(1),
            active: AtomicBool::new(false),
        }));
        (*p).clap.plugin_data = p as *mut c_void;
        &(*p).clap
    })
}

static PLUGIN_FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(f_count),
    get_plugin_descriptor: Some(f_desc),
    create_plugin: Some(f_create),
};

/// The CLAP entry of the CLAP 1.x spec (`clap/entry.h`): the version, then `init`,
/// `deinit` and `get_factory`. No name/vendor/... strings: the spec has none - not in
/// clap-sys 0.5.0, not in the CLAP 1.1.9 headers, not on free-audio/clap main. A draft
/// with strings sat here and sent every spec-conforming host (clap-validator, the
/// wrapped VST3, the ARATestHost) into a string constant: SIGSEGV before the first log
/// line, while ara-host only worked because it read the same wrong struct.
#[repr(C)]
pub struct ClapEntry {
    pub clap_version: clap_sys::version::clap_version,
    pub init: Option<unsafe extern "C" fn(plugin_path: *const c_char) -> bool>,
    pub deinit: Option<unsafe extern "C" fn()>,
    pub get_factory: Option<unsafe extern "C" fn(factory_id: *const c_char) -> *const c_void>,
}
// the host may call the entry from any thread
unsafe impl Send for ClapEntry {}
unsafe impl Sync for ClapEntry {}

unsafe extern "C" fn e_init(plugin_path: *const c_char) -> bool {
    guard("entry init", true, move || {
        editor::set_bundle_hint(plugin_path);
        prepare::reset_stop(); // #597: a load of the library in a process that unloaded it before starts with no stop sign
        true
    })
}
unsafe extern "C" fn e_deinit() {
    guard("entry deinit", (), unload_worker)
}
unsafe extern "C" fn e_get_factory(id: *const c_char) -> *const c_void {
    guard("entry get_factory", std::ptr::null(), move || {
        let id = CStr::from_ptr(id).to_bytes();
        if id == CLAP_PLUGIN_FACTORY_ID.to_bytes() {
            return &PLUGIN_FACTORY as *const _ as *const c_void;
        }
        if id == EXT_ARA_FACTORY || id == EXT_ARA_FACTORY_DRAFT {
            return &ARA_FACTORY_EXT as *const _ as *const c_void;
        }
        if id == aax_codes::FACTORY_INFO_ID {
            return &aax_codes::FACTORY_INFO as *const _ as *const c_void; // #833
        }
        std::ptr::null()
    })
}

/// The CLAP entry the loader looks for (the bundle carries it in its binary).
#[no_mangle]
#[used]
pub static clap_entry: ClapEntry = ClapEntry {
    clap_version: CLAP_VERSION,
    init: Some(e_init),
    deinit: Some(e_deinit),
    get_factory: Some(e_get_factory),
};

/// M1d4: the shown state of one source fact (for the retry).
fn source_state_of(f: &firstopen::SrcFact, lim: &firstopen::Limits) -> firstopen::State {
    firstopen::source_state(f, lim, firstopen::Fault::default()).0
}

#[cfg(test)]
mod tests {
    /// #880: the largest group of clips that overlap by more than half of the shorter clip: the same range twice, a loop part inside a clip,
    /// a crossfade (a few milliseconds) that is no sharing, a chain, a split edge and a clip with no length.
    #[test]
    fn alias_group_is_the_largest_connected_overlap() {
        let rec = |a: f64, d: f64| service::RegionRec {
            start_mod: a,
            dur_mod: d,
            start_play: 0.0,
        };
        assert_eq!(alias_group(&[], false), 0);
        assert_eq!(alias_group(&[rec(0.0, 10.0)], false), 1);
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(0.0, 10.0)], false), 2);
        // a loop part inside a clip (the part is all overlap)
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(0.0, 4.0)], false), 2);
        // a crossfade of 20 ms between two edited clips
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(9.98, 10.02)], false), 1);
        // a third clip over the second half of two clips of the same range
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(0.0, 10.0), rec(5.0, 10.0)], false), 2);
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(0.0, 10.0), rec(4.0, 10.0)], false), 3);
        // exactly half is not more than half
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(5.0, 10.0)], false), 1);
        // a chain: 0-10, 3-13, 6-16: each pair of neighbours overlaps by 7 of 10, the ends not at all: connected, three
        assert_eq!(alias_group(&[rec(6.0, 10.0), rec(0.0, 10.0), rec(3.0, 10.0)], false), 3);
        // the chain breaks where the overlap is no more than half: 0-10, 6-16 share (4 of 10: no), so none
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(6.0, 10.0)], false), 1);
        // the largest group wins over a smaller one that lies elsewhere
        assert_eq!(
            alias_group(
                &[
                    rec(0.0, 2.0),
                    rec(0.0, 2.0),
                    rec(20.0, 1.0),
                    rec(20.0, 1.0),
                    rec(20.0, 1.0)
                ],
                false
            ),
            3
        );
        // a split: the parts meet at the edge, also with a float error of the split point
        assert_eq!(alias_group(&[rec(0.0, 3.5), rec(3.5, 6.5)], false), 1);
        assert_eq!(
            alias_group(&[rec(0.0, 0.1 + 0.2), rec(0.1 + 0.2 - 1e-12, 5.0)], false),
            1
        );
        // the fault run takes the ranges as closed: the split pair and the crossfade pair count as two
        assert_eq!(alias_group(&[rec(0.0, 3.5), rec(3.5, 6.5)], true), 2);
        assert_eq!(alias_group(&[rec(0.0, 10.0), rec(9.98, 10.02)], true), 2);
        // a clip with no length is none
        assert_eq!(alias_group(&[rec(0.0, 0.0), rec(0.0, 5.0)], false), 1);
        // hundreds of clips in a row that only meet at edges stay single
        let row: Vec<_> = (0..500).map(|k| rec(f64::from(k), 1.0)).collect();
        assert_eq!(alias_group(&row, false), 1);
    }

    /// #867: Started first, Updated values that never fall, Completed (1) last; one Started and one Completed per analysis.
    #[test]
    fn progress_is_balanced_and_never_falls() {
        let (st_s, st_u, st_c) = (
            kARAAnalysisProgressStarted as ARAAnalysisProgressState,
            kARAAnalysisProgressUpdated as ARAAnalysisProgressState,
            kARAAnalysisProgressCompleted as ARAAnalysisProgressState,
        );
        let mut st = ProgressState::default();
        assert!(
            progress_step(&mut st, false, 0.1, false).is_empty(),
            "no analysis: nothing to tell"
        );
        assert_eq!(progress_step(&mut st, true, 0.1, false), vec![(st_s, 0.0), (st_u, 0.1)]);
        assert!(
            progress_step(&mut st, true, 0.1, false).is_empty(),
            "same value: no row"
        );
        assert_eq!(progress_step(&mut st, true, 0.5, false), vec![(st_u, 0.5)]);
        assert!(
            progress_step(&mut st, true, 0.2, false).is_empty(),
            "a lower value is not sent"
        );
        assert_eq!(progress_step(&mut st, false, 0.5, false), vec![(st_c, 1.0)]);
        assert!(progress_step(&mut st, false, 0.5, false).is_empty(), "Completed once");
        // a new analysis (new samples) starts again
        assert_eq!(progress_step(&mut st, true, 0.1, false)[0], (st_s, 0.0));
    }

    /// #867: an analysis that ends before the first call still gets an Updated before Completed, and a failed one ends the same
    /// way; the fault run drops the Completed.
    #[test]
    fn progress_short_and_faulty_analysis() {
        let mut st = ProgressState::default();
        let rows = progress_step(&mut st, true, 0.1, false);
        assert_eq!(rows.len(), 2);
        let mut st = ProgressState {
            active: true,
            last: 0.0,
            updated: false,
        };
        let rows = progress_step(&mut st, false, 0.1, false);
        assert_eq!(rows.len(), 2, "Updated then Completed");
        assert_eq!(
            rows[1],
            (kARAAnalysisProgressCompleted as ARAAnalysisProgressState, 1.0)
        );
        let mut st = ProgressState {
            active: true,
            last: 0.5,
            updated: true,
        };
        assert!(
            progress_step(&mut st, false, 0.5, true).is_empty(),
            "the fault run sends no Completed"
        );
        assert!(!st.active);
    }

    use super::*;

    /// #805: with the switch off (every build without the fault run) the plugin has no note-ports extension, so the AU has no MIDI input.
    #[test]
    fn the_plugin_offers_no_note_ports_with_the_switch_off() {
        assert!(!offers_note_input());
        let id = std::ffi::CString::new(clap_sys::ext::note_ports::CLAP_EXT_NOTE_PORTS.to_bytes()).unwrap();
        let ext = unsafe { p_get_extension(std::ptr::null(), id.as_ptr()) };
        assert!(ext.is_null());
        let audio = std::ffi::CString::new(CLAP_EXT_AUDIO_PORTS.to_bytes()).unwrap();
        assert!(!unsafe { p_get_extension(std::ptr::null(), audio.as_ptr()) }.is_null());
    }

    #[test]
    fn notes_map_with_the_regions_of_the_round_not_the_live_ones() {
        let rec = |a: f64, d: f64| service::RegionRec {
            start_mod: a,
            dur_mod: d,
            start_play: 0.0,
        };
        let round = (vec![rec(0.0, 1.0)], 48_000.0);
        let live = (vec![rec(0.0, 0.5)], 48_000.0);
        assert_eq!(regions_for_notes(Some(&round), live.clone()).0[0].dur_mod, 1.0);
        assert_eq!(regions_for_notes(None, live).0[0].dur_mod, 0.5);
        // the same list of events gives the same notes through both paths: a hit at 0.75 s
        // is a note with the round's regions and none with the live ones
        let list = vec![json!({"t": 0.75, "v": 100})];
        assert_eq!(service::notes_for(&list, &round.0, round.1, i64::MAX).len(), 1);
        assert_eq!(service::notes_for(&list, &[rec(0.0, 0.5)], 48_000.0, i64::MAX).len(), 0);
    }

    /// #697: the load order of LUNA: per-source restores with live tracks, then the document data alone: the data are taken unless
    /// the page changed them.
    #[test]
    fn the_document_data_of_a_load_are_taken_and_a_page_edit_is_kept() {
        assert!(
            take_document_data(true, true, false, ""),
            "live tracks, no page edit: the archive's data arrive"
        );
        assert!(
            take_document_data(true, false, true, ""),
            "no live track: a session load"
        );
        assert!(
            !take_document_data(true, true, true, ""),
            "live tracks and a page edit: the live data stay"
        );
        assert!(
            !take_document_data(false, false, false, ""),
            "the restore does not name them"
        );
        assert!(
            !take_document_data(true, true, false, "live-tracks-keep"),
            "the fault: the rule of the first #693"
        );
        assert!(take_document_data(true, true, true, "doc-data-replaces"));
    }

    /// B1: a failed read is `None` and keeps what the document holds; a read that succeeded is
    /// applied only when nobody changed the copy since it was made.
    #[test]
    fn a_failed_read_keeps_the_copy_and_a_changed_copy_is_never_overwritten() {
        let mut cur = vec![json!({"t": 1.0})];
        let before = cur.clone();
        let mut refused = None;
        merge_doc_data(&mut cur, &before, None, &mut refused);
        assert_eq!(cur, vec![json!({"t": 1.0})], "a failed read keeps the copy");
        let fresh = vec![json!({"t": 2.0})];
        merge_doc_data(&mut cur, &before, Some(fresh), &mut refused);
        assert_eq!(cur, vec![json!({"t": 2.0})], "a read that succeeded applies");
        let mut cur = vec![json!({"t": 1.0})];
        let before = vec![json!({"t": 0.0})];
        let fresh = vec![json!({"t": 2.0})];
        merge_doc_data(&mut cur, &before, Some(fresh), &mut refused);
        assert_eq!(
            cur,
            vec![json!({"t": 1.0})],
            "a copy changed since the read is left alone"
        );
        // the tempo copy: a failed read keeps, the default map of the service removes the copy
        let mut cur: Option<Value> = Some(json!({"bpm": 95.0}));
        let before = cur.clone();
        let mut refused = None;
        merge_doc_data(&mut cur, &before, None, &mut refused);
        assert_eq!(cur.clone().and_then(|v| v["bpm"].as_f64()), Some(95.0));
        merge_doc_data(&mut cur, &before, Some(None), &mut refused);
        assert_eq!(cur, None, "the default map of the service removes the copy");
    }

    /// B1: a field that the restore refused keeps its copy while a read still answers the value
    /// the service held at the refusal; a read that answers something else is the change of the
    /// user, is applied and ends the refusal.
    #[test]
    fn a_refused_field_keeps_its_copy_until_the_user_changes_it() {
        // the archive's markers are in the copies; the service refused the field and holds none
        let mut cur = vec![json!({"t": 1.0})];
        let before = cur.clone();
        let mut refused = Some(Vec::new());
        // a record while the service still holds the value of the refusal: the copy stays
        merge_doc_data(&mut cur, &before, Some(Vec::new()), &mut refused);
        assert_eq!(
            cur,
            vec![json!({"t": 1.0})],
            "the empty read of the refused field keeps the copy"
        );
        assert_eq!(
            refused,
            Some(Vec::new()),
            "the refusal holds while the read is the same"
        );
        // the user sets markers: the read differs from the value of the refusal, it is applied
        let fresh = vec![json!({"t": 2.0})];
        merge_doc_data(&mut cur, &before, Some(fresh.clone()), &mut refused);
        assert_eq!(cur, fresh, "the change of the user is applied");
        assert_eq!(refused, None, "the refusal is over");
        // and a later read applies again: the refusal is gone
        let mut cur = fresh;
        let before = cur.clone();
        let mut refused = None;
        merge_doc_data(&mut cur, &before, Some(Vec::new()), &mut refused);
        assert!(cur.is_empty(), "an ordinary empty read applies once more");
        // a refused field whose service held a value (a live document): that value is no change
        // of the user either — the copy of the archive stays
        let mut cur = vec![json!({"t": 9.0})];
        let before = cur.clone();
        let mut refused = Some(vec![json!({"t": 3.0})]);
        merge_doc_data(&mut cur, &before, Some(vec![json!({"t": 3.0})]), &mut refused);
        assert_eq!(
            cur,
            vec![json!({"t": 9.0})],
            "the pre-restore value of the service is no change"
        );
        assert_eq!(refused, Some(vec![json!({"t": 3.0})]));
    }

    // ------------------------------------------------------------- #568 P1 to P3

    /// A temp service with one open empty project (the reads and the sets of the test answer
    /// it; nothing is written below the cache folder of the plugin).
    fn temp_service(tag: &str) -> (drumspike_app::Service, String, PathBuf) {
        use drumspike_app::{Service, ServiceConfig};
        use drumspike_core::project::{new_project, save_project};
        let root = std::env::temp_dir().join(format!("ds-ara-568-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut p = new_project(&root, "Doc").unwrap();
        save_project(&mut p).unwrap();
        let svc = Service::new(ServiceConfig::default());
        svc.set_home(root.join("home"));
        let sid = svc.project_open(&p.dir.display().to_string()).unwrap()["sid"]
            .as_str()
            .unwrap()
            .to_string();
        (svc, sid, root)
    }

    /// P1: a record that runs while the copies of the restore are being written sees the
    /// pending state (raised before the first copy) and does not read the old service. With
    /// the first version — the count set after the copies — this record reads the empty
    /// service, overwrites the fresh copy and the test fails (red).
    #[test]
    fn a_record_between_the_copies_cannot_overwrite_the_fresh_copy() {
        let doc = DocShared::new();
        let (svc, sid, root) = temp_service("p1");
        let merged = Arc::new(AtomicBool::new(false));
        let d = doc.clone();
        let flag = merged.clone();
        let record = std::thread::spawn(move || {
            // the record runs as soon as the first copy of the restore is written
            let t0 = std::time::Instant::now();
            loop {
                if !d.markers.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
                    break;
                }
                assert!(
                    t0.elapsed() < std::time::Duration::from_secs(30),
                    "the restore never wrote its first copy"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let _ = d.record_page_edit(&svc, &sid);
            flag.store(true, Ordering::SeqCst);
        });
        let st = state::ArchiveState {
            version: state::ARCHIVE_VERSION,
            archive_id: String::new(),
            doc_id: String::new(),
            events: serde_json::Map::new(),
            sources: Vec::new(),
            export: serde_json::Map::new(),
            markers: vec![json!({"t": 1.0}), json!({"t": 2.0})],
            row_heights: serde_json::Map::new(),
            tempo_map: None,
        };
        // the restore writes its first copy and waits (the hook; a no-op in production) until
        // the record of the window has run
        let hook_flag = merged.clone();
        let wait_record = move || {
            let t0 = std::time::Instant::now();
            while !hook_flag.load(Ordering::SeqCst) {
                assert!(
                    t0.elapsed() < std::time::Duration::from_secs(30),
                    "the record of the window never ran"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        assert!(restore_set_doc_copies(&doc, &st, session(), &wait_record));
        record.join().unwrap();
        assert_eq!(
            *doc.markers.lock().unwrap_or_else(|e| e.into_inner()),
            st.markers,
            "the copy of the archive stayed: the record of the window read nothing"
        );
        assert!(
            doc_pending_is(&doc.restore_pending),
            "the apply of the worker is still pending"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// P1: two restores that overlap count twice — the apply of the first one does not
    /// release the window of the second — and a lower on zero is a no-op (no underflow).
    #[test]
    fn two_overlapping_restores_count_twice_and_a_lower_on_zero_is_a_no_op() {
        let c = AtomicUsize::new(0);
        doc_pending_raise(&c);
        doc_pending_raise(&c);
        assert!(doc_pending_is(&c), "two restores are pending");
        doc_pending_lower(&c);
        assert!(
            doc_pending_is(&c),
            "the apply of the first restore must not release the window of the second"
        );
        doc_pending_lower(&c);
        assert!(!doc_pending_is(&c), "the second apply ends the pending state");
        doc_pending_lower(&c);
        assert!(!doc_pending_is(&c), "a lower on zero does not underflow");
    }

    /// P2: the clear of a failed restore lowers the count and writes one row; a second clear
    /// on zero writes no row.
    #[test]
    fn a_failed_restore_clears_the_pending_state_with_one_row() {
        let doc = DocShared::new();
        doc_pending_raise(&doc.restore_pending);
        doc_pending_clear_failed(&doc, "the project failed to open: no folder");
        assert!(
            !doc_pending_is(&doc.restore_pending),
            "the failed restore left no pending state"
        );
        let rows = session().rows.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            rows.iter()
                .any(|r| r.contains("restore_pending_cleared") && r.contains("the project failed to open")),
            "one row says the clear"
        );
        drop(rows);
        doc_pending_clear_failed(&doc, "again");
        let rows = session().rows.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            !rows
                .iter()
                .any(|r| r.contains("restore_pending_cleared") && r.contains("again")),
            "a clear on zero writes no row"
        );
    }

    /// P3: one rule on both sides — a list above the caps is not taken at the record either:
    /// the read answers none, the last copy that fits stays, and one row per refused read
    /// names the field and its count.
    #[test]
    fn a_list_above_the_caps_is_not_taken_at_the_record() {
        let (svc, sid, root) = temp_service("p3");
        // the page sets a list above the count cap: the service takes it
        let long: Vec<Value> = (0..=MAX_MARKERS).map(|i| json!({ "t": i as f64 })).collect();
        assert!(
            svc.markers_set(&sid, &long).is_ok(),
            "the service takes a list above the caps"
        );
        let (markers, _rows, _tempo) = read_doc_data(&svc, &sid);
        assert_eq!(markers, None, "a list above the count cap is not taken at the record");
        // one entry above the size cap
        let big = json!({"t": 1.0, "note": "x".repeat(MAX_MARKER_ENTRY + 1)});
        assert!(
            svc.markers_set(&sid, &[big]).is_ok(),
            "the service takes an entry above the size cap"
        );
        let (markers, _rows, _tempo) = read_doc_data(&svc, &sid);
        assert_eq!(markers, None, "an entry above the size cap is not taken at the record");
        // a list that fits is taken
        assert!(svc.markers_set(&sid, &[json!({"t": 1.0})]).is_ok());
        let (markers, _rows, _tempo) = read_doc_data(&svc, &sid);
        assert_eq!(markers, Some(vec![json!({"t": 1.0})]), "a list that fits is taken");
        // the record keeps the last copy that fits: a refused read is none and keeps it
        let mut cur = vec![json!({"t": 0.5})];
        let before = cur.clone();
        let mut refused = None;
        merge_doc_data(&mut cur, &before, None, &mut refused);
        assert_eq!(cur, vec![json!({"t": 0.5})], "the last copy that fits stays");
        // one row per refused read, with the count of the field
        let rows = session().rows.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            rows.iter()
                .any(|r| r.contains("doc_record_over_cap") && r.contains("10001")),
            "one row for the list over the count cap"
        );
        assert!(
            rows.iter()
                .any(|r| r.contains("doc_record_over_cap") && r.contains("\"count\":1")),
            "one row for the entry over the size cap"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// B2 + M2: the allow-list of the markers is the rule of `markers_set` (an object with a
    /// numeric `t` — the service takes a negative `t` too — and an optional string `note`); one
    /// damaged entry refuses the WHOLE list, and the limits of a hostile archive refuse at the
    /// restore only.
    #[test]
    fn the_marker_allow_list_is_the_one_of_the_service_and_refuses_the_whole_list() {
        let good = vec![
            json!({"t": 1.5, "note": "check the flam"}),
            json!({"t": 0.5, "id": "m1"}),
        ];
        assert_eq!(allowed_markers(&good).map(|l| l.len()), Some(2));
        // a note that is no string refuses the whole list, like markers_set
        let mixed = vec![json!({"t": 1.0, "note": "ok"}), json!({"t": 2.0, "note": 5})];
        assert_eq!(allowed_markers(&mixed), None);
        assert_eq!(allowed_markers(&[json!({"no_t": 1})]), None, "no numeric t");
        // M2: the service takes a negative t, so the plugin does not refuse it — one such marker
        // in the page must not stop the later markers of the user from reaching the archive
        assert_eq!(
            allowed_markers(&[json!({"t": -1.0})]).map(|l| l.len()),
            Some(1),
            "a negative t is the rule of the service"
        );
        // the limits of a hostile archive are the rule of the restore, not of the read
        assert!(
            hostile_markers(&[json!({"t": 1.0, "note": "x".repeat(MAX_MARKER_ENTRY + 1)})]),
            "an entry over the size cap is hostile"
        );
        let many: Vec<Value> = (0..=MAX_MARKERS).map(|i| json!({ "t": i as f64 })).collect();
        assert!(hostile_markers(&many), "a list over the count cap is hostile");
        assert!(!hostile_markers(&good), "the rule of the service alone is not hostile");
        // an empty list is allowed by the helper; the restore skips it (an absent field keeps
        // what the document holds), and the read side stores it as an absent field
        assert_eq!(allowed_markers(&[]), Some(Vec::new()));
    }

    /// B2: the row heights refuse the whole map on one damaged entry, like `row_heights_set`.
    #[test]
    fn the_row_height_allow_list_refuses_the_whole_map_on_one_damaged_entry() {
        let good = serde_json::Map::from_iter([("Kick In".to_string(), json!(1.5))]);
        assert_eq!(allowed_rows(&good).map(|m| m.len()), Some(1));
        let bad = serde_json::Map::from_iter([("Kick In".to_string(), json!(1.5)), ("Bad".to_string(), json!("tall"))]);
        assert_eq!(allowed_rows(&bad), None);
    }

    fn entry(id: &str, name: &str) -> state::ArchiveSource {
        state::ArchiveSource {
            persistent_id: id.into(),
            name: name.into(),
            sample_rate: 48_000.0,
            notes: Vec::new(),
            track: String::new(),
            stale: false,
            settings: serde_json::Map::new(),
            sample_count: 0,
            content_hash: String::new(),
            detected: None,
            compare: None,
        }
    }

    /// #686: what a host filter names, read from the struct the host built.
    #[test]
    fn a_restore_filter_names_its_sources_and_a_null_filter_names_all() {
        unsafe {
            assert_eq!(restore_scope(std::ptr::null()), RestoreScope::all());
            let (a, b, x) = (c"id-a", c"id-b", c"now-b");
            let archive = [a.as_ptr(), b.as_ptr()];
            let current = [a.as_ptr(), x.as_ptr()];
            let mut f: ARARestoreObjectsFilter = std::mem::zeroed();
            f.structSize = std::mem::size_of::<ARARestoreObjectsFilter>();
            f.documentData = 0;
            f.audioSourceIDsCount = 2;
            f.audioSourceArchiveIDs = archive.as_ptr();
            let named = restore_scope(&f);
            assert!(named.filtered && !named.document_data);
            assert_eq!(
                named.archive_id_of("id-b"),
                Some("id-b"),
                "no mapping: the IDs are the same"
            );
            assert_eq!(named.archive_id_of("id-c"), None, "a source the filter does not name");
            assert_eq!(
                named.archive_id_of(""),
                None,
                "a source with no ID is named by no filter"
            );
            // the mapping of the archive IDs to the IDs of the current graph
            f.audioSourceCurrentIDs = current.as_ptr();
            f.documentData = 1;
            let mapped = restore_scope(&f);
            assert!(mapped.document_data);
            assert_eq!(mapped.archive_id_of("now-b"), Some("id-b"));
            assert_eq!(
                mapped.archive_id_of("id-b"),
                None,
                "the old ID of a mapped source names nothing"
            );
            // an older struct that ends before the list names everything; one that ends before the mapping has none
            f.structSize = std::mem::offset_of!(ARARestoreObjectsFilter, audioSourceIDsCount);
            assert_eq!(restore_scope(&f), RestoreScope::all());
            f.structSize = std::mem::offset_of!(ARARestoreObjectsFilter, audioSourceCurrentIDs);
            assert_eq!(restore_scope(&f).archive_id_of("now-b"), None);
            // a filter that names no source names none
            f.structSize = std::mem::size_of::<ARARestoreObjectsFilter>();
            f.audioSourceIDsCount = 0;
            f.audioSourceArchiveIDs = std::ptr::null();
            assert!(restore_scope(&f).filtered);
            // a count with no list, and a hostile count, read as no filter
            f.audioSourceIDsCount = 3;
            assert_eq!(restore_scope(&f), RestoreScope::all());
            f.audioSourceArchiveIDs = archive.as_ptr();
            f.audioSourceIDsCount = MAX_FILTER_IDS + 1;
            assert_eq!(restore_scope(&f), RestoreScope::all());
        }
    }

    #[test]
    fn a_path_name_with_no_persistent_id_finds_its_archived_source() {
        let stored = [entry("a", "kick.wav"), entry("b", "snare.wav")];
        let found = find_archived(&stored, "", "/some/folder/snare.wav", &[]).expect("matched by name");
        assert_eq!(found.name, "snare.wav");
        assert!(find_archived(&stored, "", "/some/folder/tom.wav", &[]).is_none());
    }

    fn m(note: i64) -> serde_json::Map<String, Value> {
        json!({"note": note}).as_object().unwrap().clone()
    }

    /// Round 3 A: a source with no result that does not take part in a round keeps its values for its own first round.
    #[test]
    fn a_source_with_no_result_that_is_not_in_a_round_keeps_its_values() {
        let mut kept = HashMap::from([(1usize, m(41))]);
        // A (seq 0) has a track and takes part; B (seq 1) has none and waits for its audio
        let live = [(0usize, Some("a".to_string())), (1, None)];
        let settings = json!({"a": {"note": 36}}).as_object().unwrap().clone();
        let out = kept_for_round(&mut kept, &live, &[0], &settings);
        assert_eq!(out.get(&1), Some(&m(41)), "B keeps its archive values");
        assert!(kept.contains_key(&1), "and the entry stays for B's own round");
        // a source that is gone loses its entry
        let out = kept_for_round(&mut kept, &[(0, Some("a".into()))], &[0], &settings);
        assert!(!out.contains_key(&1) && kept.is_empty());
    }

    /// Round 3 B: after the round that used an entry, the document settings win, and the stale archive entry never comes back.
    #[test]
    fn a_used_entry_is_removed_and_the_newer_document_values_win_after_a_forget() {
        let mut kept = HashMap::from([(1usize, m(41))]);
        let none = serde_json::Map::new();
        // B's first round: no track yet, the archive values serve
        assert_eq!(
            kept_for_round(&mut kept, &[(1, None)], &[1], &none).get(&1),
            Some(&m(41))
        );
        // the round made the track; the user set 45; a failure path forgets the record and B is new again
        let settings = json!({"b": {"note": 45}}).as_object().unwrap().clone();
        let out = kept_for_round(&mut kept, &[(1, Some("b".into()))], &[1], &settings);
        assert_eq!(
            out.get(&1),
            Some(&m(45)),
            "the document settings win over the archive entry"
        );
        assert!(kept.is_empty(), "the used entry is gone");
        let out = kept_for_round(&mut kept, &[(1, Some("b".into()))], &[1], &settings);
        assert_eq!(out.get(&1), Some(&m(45)));
    }

    /// Round 4: a source that had its round and whose document values are gone never gets the old archive entry again.
    #[test]
    fn a_source_with_a_track_and_no_document_values_never_gets_the_old_archive_entry() {
        let mut kept = HashMap::from([(1usize, m(41)), (2usize, m(38))]);
        let none = serde_json::Map::new();
        let out = kept_for_round(&mut kept, &[(1, Some("b".into())), (2, None)], &[1, 2], &none);
        assert_eq!(
            out.get(&1),
            None,
            "no stale archive values for a source that had its round"
        );
        assert_eq!(out.get(&2), Some(&m(38)), "a source without a round keeps its entry");
        assert_eq!(kept.len(), 1, "only the used-up entry is gone");
        assert!(kept.contains_key(&2));
    }

    /// Round 3 D: a change of the export settings between the read and the write is not overwritten by the older read.
    #[test]
    fn an_older_read_of_the_export_settings_never_overwrites_a_newer_change() {
        let old = json!({"midi_mode": "per_track"}).as_object().unwrap().clone();
        let newer = json!({"midi_mode": "single"}).as_object().unwrap().clone();
        let read = json!({"midi_mode": "per_track", "compensate": true})
            .as_object()
            .unwrap()
            .clone();
        let mut cur = old.clone();
        merge_export(&mut cur, &old, Some(read.clone()));
        assert_eq!(cur, read, "nobody changed it: the read is taken");
        let mut cur = newer.clone();
        merge_export(&mut cur, &old, Some(read));
        assert_eq!(cur, newer, "the page changed it after the read: the change stays");
    }

    #[test]
    fn the_persistent_id_wins_over_the_name() {
        let stored = [entry("a", "kick.wav"), entry("b", "snare.wav")];
        let found = find_archived(&stored, "a", "/x/snare.wav", &[]).expect("matched by id");
        assert_eq!(found.name, "kick.wav");
    }

    #[test]
    fn the_cache_folder_default_is_the_one_the_readme_names() {
        let home = std::env::var("HOME").unwrap_or_default();
        if !home.is_empty() {
            assert_eq!(
                cache_default(),
                PathBuf::from(home).join("Library/Caches/DrumSpike/ARA")
            );
        }
    }

    #[test]
    fn two_sources_of_one_name_without_persistent_id_get_two_entries() {
        let stored = [entry("", "kick.wav"), entry("", "kick.wav")];
        let first = find_archived(&stored, "", "/a/kick.wav", &[]).expect("first");
        let at = stored.iter().position(|x| std::ptr::eq(x, first)).unwrap();
        let second = find_archived(&stored, "", "/b/kick.wav", &[at]).expect("second");
        assert!(!std::ptr::eq(first, second));
        assert!(find_archived(&stored, "", "/c/kick.wav", &[0, 1]).is_none());
    }

    #[test]
    fn a_second_document_cannot_take_an_id_a_live_document_holds() {
        let a = fresh_id();
        let b = fresh_id();
        assert_ne!(a, b);
        // b may not take a's id; a keeps it
        assert!(!claim_id(&b, &a));
        assert!(claim_id(&a, &a));
        // when a ends, its id is free for b
        release_id(&a);
        assert!(claim_id(&b, &a));
        release_id(&a);
    }

    // ---------------------------------------------------------- #935: two DAW processes, one document id

    const LOCK_DIR: &str = "DS_TEST_LOCK_DIR";
    /// The source file of both processes: its cache file has the same name in one folder.
    const LOCK_WAV: &str = "kick.wav";

    /// Every file below `root` with its bytes.
    fn files_below(root: &std::path::Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut out = std::collections::BTreeMap::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(dir) = todo.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if e.path().is_dir() {
                    todo.push(e.path());
                } else {
                    out.insert(e.path(), std::fs::read(e.path()).unwrap_or_default());
                }
            }
        }
        out
    }

    /// This test binary again, as a process of its own that runs one ignored test.
    fn lock_process(test: &str, dir: &std::path::Path) -> std::process::Command {
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.args([&format!("tests::{test}"), "--exact", "--ignored", "--test-threads=1"])
            .env("DS_ARA_CACHE", dir.join("cache"))
            .env(LOCK_DIR, dir);
        c
    }

    /// The first process: it takes a document id (by a store, or by the restore of a stored id), writes its audio file
    /// and project, and keeps the document open until it is killed.
    #[test]
    #[ignore = "a process of two_daw_processes_never_share_a_document_folder"]
    fn lock_process_first() {
        let Ok(dir) = std::env::var(LOCK_DIR).map(PathBuf::from) else {
            return;
        };
        let (ctl, blob) = archive_controller(&[("A", LOCK_WAV, None)]);
        if let Ok(stored_before) = std::fs::read(dir.join("restore-first")) {
            *blob.lock().unwrap() = stored_before;
            let c = ctl as *const Controller as ARADocumentControllerRef;
            let ok = unsafe { restore_archive(c, std::ptr::null_mut(), std::ptr::null(), &std::cell::Cell::new(0)) };
            assert_ne!(ok, 0);
        } else {
            store_blob(ctl, blob);
        }
        let wav = ctl.doc.wav_path(0, LOCK_WAV, 0);
        std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
        std::fs::write(&wav, b"audio of the first process").unwrap();
        let project = service::folder_of(&ctl.doc.cache, &ctl.doc.id()).join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("project.drumspike"), b"project of the first process").unwrap();
        std::fs::write(dir.join("archive"), blob.lock().unwrap().as_slice()).unwrap();
        std::fs::write(dir.join("ready"), ctl.doc.id()).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    /// The second process: it restores the archive, caches its audio and loses the source again, with the worker.
    #[test]
    #[ignore = "a process of two_daw_processes_never_share_a_document_folder"]
    fn lock_process_second() {
        let Ok(dir) = std::env::var(LOCK_DIR).map(PathBuf::from) else {
            return;
        };
        start_worker(session());
        let (ctl, blob) = archive_controller(&[("A", LOCK_WAV, None)]);
        *blob.lock().unwrap() = std::fs::read(dir.join("archive")).unwrap();
        let c = ctl as *const Controller as ARADocumentControllerRef;
        let ok = unsafe { restore_archive(c, std::ptr::null_mut(), std::ptr::null(), &std::cell::Cell::new(0)) };
        assert_ne!(ok, 0);
        let copy = ctl.doc.states_now()["copy"] == true;
        std::fs::write(dir.join("second"), format!("{} {copy}", ctl.doc.id())).unwrap();
        let src = ctl.sources.lock().unwrap()[0].clone();
        let wav = ctl.doc.wav_path(0, LOCK_WAV, 0);
        std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
        std::fs::write(&wav, b"audio of the second process").unwrap();
        *src.wav.lock().unwrap() = Some(wav.clone());
        destroy_source(ctl, "A"); // the removal deletes the audio file of the source
        let (ack, done) = channel::<()>();
        assert!(send(
            session(),
            Msg::Close {
                doc: ctl.doc.clone(),
                ack
            }
        ));
        done.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        assert!(!wav.exists(), "the removal ran");
    }

    #[test]
    fn two_daw_processes_never_share_a_document_folder() {
        struct First(std::process::Child);
        impl Drop for First {
            fn drop(&mut self) {
                let _ = self.0.kill(); // the process this test started, by its handle
                let _ = self.0.wait();
            }
        }
        // the first process holds its id because it stored it, or because it restored it
        for held_by in ["store", "restore"] {
            let dir = std::env::temp_dir().join(format!("ds-935-{held_by}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            if held_by == "restore" {
                let (ctl, blob) = archive_controller(&[("A", LOCK_WAV, None)]);
                store_blob(ctl, blob); // an id that no process holds: its folder is in another cache
                std::fs::write(dir.join("restore-first"), blob.lock().unwrap().as_slice()).unwrap();
            }
            let mut first = First(lock_process("lock_process_first", &dir).spawn().unwrap());
            let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !std::fs::read_to_string(dir.join("ready")).is_ok_and(|s| s.len() == 16) {
                assert!(first.0.try_wait().unwrap().is_none(), "the first process ended");
                assert!(std::time::Instant::now() < until, "the first process is not ready");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let id = std::fs::read_to_string(dir.join("ready")).unwrap();
            let folder = service::folder_of(&dir.join("cache"), &id);
            let before = files_below(&folder);
            assert!(before.len() >= 2, "{before:?}");
            let second = |fault: bool| {
                let mut c = lock_process("lock_process_second", &dir);
                if fault {
                    c.env("DS_ARA_LOCK_FAULT", "off");
                }
                assert!(c.status().unwrap().success(), "{held_by}: the second process failed");
                let said = std::fs::read_to_string(dir.join("second")).unwrap();
                let (id, copy) = said.split_once(' ').unwrap();
                (id.to_string(), copy == "true")
            };

            let (other, copy) = second(false);
            assert_ne!(other, id, "{held_by}: the second process keeps a fresh id");
            assert!(copy, "{held_by}: the page is told");
            assert_eq!(
                files_below(&folder),
                before,
                "{held_by}: a file of the first process changed"
            );

            // the fault run (only a build with the switches reads it): without the lock the first one loses files
            #[cfg(feature = "test-switches")]
            {
                let (taken, _) = second(true);
                assert_eq!(taken, id);
                let audio = folder.join("audio").join("000-kick.wav");
                assert!(
                    !audio.exists(),
                    "{held_by}: the fault run left the audio of the first process"
                );
            }

            drop(first); // killed, no clean-up of its own: the kernel releases its lock
            let (taken, copy) = second(false);
            assert_eq!(
                (taken, copy),
                (id, false),
                "{held_by}: the lock of a dead process is free"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    fn bare_source(doc: &Arc<DocShared>, seq: usize) -> Arc<SourceState> {
        Arc::new(SourceState {
            seq,
            doc: doc.clone(),
            track: Mutex::new(None),
            removed: AtomicBool::new(false),
            props: Mutex::new(SourceProps::default()),
            host: SyncPtr(std::ptr::null()),
            host_ref: SyncPtr(std::ptr::null_mut()),
            reader: Mutex::new(SyncPtr(std::ptr::null_mut())),
            worker: Mutex::new(None),
            joining: AtomicUsize::new(0),
            cancel: AtomicBool::new(false),
            wav: Mutex::new(None),
            failed: AtomicBool::new(false),
            regions: Mutex::new(Vec::new()),
            notes: Mutex::new(Vec::new()),
            tempo_cache: Mutex::new(None),
            detected: Mutex::new(None),
            progress: Mutex::new(ProgressState::default()),
            has_events: AtomicBool::new(false),
            notes_rate: AtomicU64::new(0),
            requested: AtomicBool::new(true),
            hits_changed: AtomicBool::new(false),
            analysis_failed: AtomicBool::new(false),
            wav_len: AtomicU64::new(0),
            audio: Mutex::new(None),
            audio_gen: AtomicU64::new(0),
            reanalyse: AtomicBool::new(false),
            access: AtomicBool::new(false),
            old_wavs: Mutex::new(Vec::new()),
            read_retry_at: Mutex::new(None),
            read_tries: std::sync::atomic::AtomicU32::new(0),
            stale: AtomicBool::new(false),
            content_hash: Mutex::new(None),
            restored_hash: Mutex::new(None),
            restored_count: std::sync::atomic::AtomicI64::new(0),
            repair: AtomicBool::new(false),
            repair_tries: std::sync::atomic::AtomicU32::new(0),
            repair_busy: std::sync::atomic::AtomicU32::new(0),
            repair_late: AtomicBool::new(false),
            repair_late_row: AtomicBool::new(false),
            restore_owed: AtomicBool::new(false),
            requested_at: Mutex::new(None),
            label_role_seen: Mutex::new(None),
            role_touch_pending: AtomicBool::new(false),
            mods: std::sync::atomic::AtomicUsize::new(0),
            alias: std::sync::atomic::AtomicUsize::new(0),
            life: Life::new(),
        })
    }

    // ---------------------------------------------------------- #933: the joins of the readers and the locks

    /// Wait (at most 5 s) until `done` answers true.
    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done() {
            assert!(std::time::Instant::now() < until, "timed out: {what}");
            std::thread::yield_now();
        }
    }

    #[test]
    fn only_a_source_whose_read_runs_and_that_has_no_audio_yet_is_waited_for() {
        let doc = DocShared::new();
        let a = bare_source(&doc, 0);
        a.access.store(true, Ordering::SeqCst);
        assert!(!read_pending(&a), "no read runs");
        a.joining.store(1, Ordering::SeqCst); // counts as a running read
        assert!(read_pending(&a));
        a.access.store(false, Ordering::SeqCst);
        assert!(!read_pending(&a), "samples access is off");
        a.access.store(true, Ordering::SeqCst);
        a.failed.store(true, Ordering::SeqCst);
        assert!(!read_pending(&a), "the read failed (a retry is not waited for)");
        a.failed.store(false, Ordering::SeqCst);
        a.removed.store(true, Ordering::SeqCst);
        assert!(!read_pending(&a), "the source is gone");
        a.removed.store(false, Ordering::SeqCst);
        *a.audio.lock().unwrap() = Some(Arc::new(render::SourceAudio::default()));
        assert!(!read_pending(&a), "the audio is here");
    }

    #[test]
    fn a_read_that_is_joined_counts_as_running_and_its_lock_is_free() {
        let doc = DocShared::new();
        let a = bare_source(&doc, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let me = a.clone();
        let reader = std::thread::spawn(move || {
            wait_for("the cancel", || me.cancel.load(Ordering::SeqCst));
            // a try lock: the old code holds the worker lock here, `reader_running` would hang
            let free = me.worker.try_lock().is_ok();
            tx.send((free, free && reader_running(&me))).unwrap();
        });
        *a.worker.lock().unwrap() = Some(reader);
        unsafe { stop_worker(&a) };
        let (free, running) = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(free, "the worker lock is held across the join");
        assert!(running, "a read that is joined still runs");
        assert!(!reader_running(&a), "after the join it has ended");
    }

    /// Three threads: the main thread joins the reader of A, the reader of B scans the folder of the temporary id,
    /// the reader of A commits its file.
    #[test]
    fn a_join_a_folder_scan_and_a_commit_do_not_wait_on_each_other() {
        use std::sync::mpsc::channel;
        let cache = std::env::temp_dir().join(format!("ds-933-{}", std::process::id()));
        let doc = DocShared::new_in(cache.clone());
        let a = bare_source(&doc, 0);
        let b = bare_source(&doc, 1);
        *doc.members.lock().unwrap() = vec![Arc::downgrade(&a), Arc::downgrade(&b)];
        let old = fresh_id();
        release_id(&old); // the id of a folder that no document holds any more: else the scan keeps it at once
        let folder = service::folder_of(&cache, &old);
        std::fs::create_dir_all(service::audio_dir_of(&cache, &old)).unwrap();

        let (scan_go_tx, scan_go) = channel::<()>();
        let (scanned_tx, scanned) = channel::<()>();
        let (scan_done_tx, scan_done) = channel::<()>();
        let (d, o, me) = (doc.clone(), old.clone(), b.clone());
        std::thread::spawn(move || {
            scan_go.recv().unwrap();
            session().drop_temp_folder(&d, &o, &d.id(), Some(&me));
            let _ = scanned_tx.send(()); // the reader of A may have gone on already
            scan_done_tx.send(()).unwrap();
        });
        let me = a.clone();
        let reader = std::thread::spawn(move || {
            wait_for("the cancel", || me.cancel.load(Ordering::SeqCst));
            scan_go_tx.send(()).unwrap();
            // until the scan has ended, or (the old code) holds our audio-file lock while it waits
            wait_for("the scan", || {
                scanned.try_recv().is_ok() || matches!(me.wav.try_lock(), Err(std::sync::TryLockError::WouldBlock))
            });
            drop(me.wav.lock().unwrap()); // the commit
        });
        *a.worker.lock().unwrap() = Some(reader);
        let (joined_tx, joined) = channel::<()>();
        let me = a.clone();
        std::thread::spawn(move || {
            unsafe { stop_worker(&me) };
            joined_tx.send(()).unwrap();
        });
        let limit = std::time::Duration::from_secs(5);
        joined
            .recv_timeout(limit)
            .expect("deadlock: the join of reader A did not return");
        scan_done
            .recv_timeout(limit)
            .expect("deadlock: the folder scan did not return");
        assert!(
            folder.is_dir(),
            "the folder went while the read of A was still being joined"
        );
        assert_eq!(
            doc.temp_pending.lock().unwrap().as_deref(),
            Some(old.as_str()),
            "the scan ran and deferred the folder"
        );
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_folder_scan_that_waits_for_the_worker_lock_holds_no_audio_file_lock() {
        let cache = std::env::temp_dir().join(format!("ds-933-scan-{}", std::process::id()));
        let doc = DocShared::new_in(cache.clone());
        let a = bare_source(&doc, 0);
        *doc.members.lock().unwrap() = vec![Arc::downgrade(&a)];
        let old = fresh_id();
        release_id(&old);
        std::fs::create_dir_all(service::audio_dir_of(&cache, &old)).unwrap();
        let held = a.worker.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (d, o) = (doc.clone(), old.clone());
        std::thread::spawn(move || {
            session().drop_temp_folder(&d, &o, &d.id(), None);
            tx.send(()).unwrap();
        });
        wait_for("the scan starts", || doc.temp_pending.lock().unwrap().is_some());
        // the scan stands at the worker lock of A now or in a moment; A's file lock must stay free all the while
        let until = std::time::Instant::now() + std::time::Duration::from_millis(200);
        while std::time::Instant::now() < until {
            assert!(a.wav.try_lock().is_ok(), "the scan holds the audio-file lock of A");
            std::thread::yield_now();
        }
        drop(held);
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("the scan did not return");
        let _ = std::fs::remove_dir_all(&cache);
    }

    // ---------------------------------------------------------- #934: which instance plays an audition

    #[test]
    fn an_audition_goes_to_the_renderer_that_holds_the_source_of_the_hit() {
        let doc = DocShared::new();
        let (kick, snare) = (bare_source(&doc, 0), bare_source(&doc, 1));
        *kick.track.lock().unwrap() = Some("Kick".to_string());
        *snare.track.lock().unwrap() = Some("Snare".to_string());
        *snare.audio.lock().unwrap() = Some(Arc::new(render::SourceAudio {
            rate: 1000.0,
            channels: vec![vec![0.5; 1000]],
        }));
        *doc.members.lock().unwrap() = vec![Arc::downgrade(&kick), Arc::downgrade(&snare)];
        let (first, second) = (RenderInstance::default(), RenderInstance::default());
        first.members.lock().unwrap().push((1, kick.clone()));
        second.members.lock().unwrap().push((2, snare.clone()));
        first.rebuild();
        second.rebuild();
        let (audio, key) = doc.audition_source("Snare").expect("the snare");
        assert_eq!(doc.audition_source("Kick").err(), Some("no-audio"));
        assert_eq!(doc.audition_source("Tom").err(), Some("no-source"));
        let pv = render::Preview::new();
        pv.start(audio, 1.0, 0, key);
        let block = |r: &RenderInstance, id: u64| {
            let own = render::Listener {
                table: &r.published,
                wait: &r.preview_wait,
            };
            pv.begin_block(id, 0, false, own, 64, 48_000.0)
        };
        assert!(!block(&first, 1), "the kick instance processes first and waits");
        assert!(block(&second, 2), "the snare instance claims at once");
    }

    // ---------------------------------------------------------- #922: the names a restore gives

    /// A host's archive: the bytes the plugin reads or writes.
    type Blob = Mutex<Vec<u8>>;

    unsafe extern "C" fn blob_size(h: ARAArchivingControllerHostRef, _r: ARAArchiveReaderHostRef) -> ARASize {
        (*(h as *const Blob)).lock().unwrap().len() as ARASize
    }

    unsafe extern "C" fn blob_read(
        h: ARAArchivingControllerHostRef,
        _r: ARAArchiveReaderHostRef,
        position: ARASize,
        length: ARASize,
        buffer: *mut ARAByte,
    ) -> ARABool {
        let b = (*(h as *const Blob)).lock().unwrap();
        std::ptr::copy_nonoverlapping(b.as_ptr().add(position), buffer, length);
        1
    }

    unsafe extern "C" fn blob_write(
        h: ARAArchivingControllerHostRef,
        _w: ARAArchiveWriterHostRef,
        _position: ARASize,
        length: ARASize,
        buffer: *const ARAByte,
    ) -> ARABool {
        *(*(h as *const Blob)).lock().unwrap() = std::slice::from_raw_parts(buffer, length).to_vec();
        1
    }

    /// A document controller with a host that has only the archive calls, and the sources
    /// `(persistent id, name, live track)`. It lives to the end of the test process.
    fn archive_controller(sources: &[(&str, &str, Option<&str>)]) -> (&'static Controller, &'static Blob) {
        let blob: &'static Blob = Box::leak(Box::new(Mutex::new(Vec::new())));
        let table: &'static mut ARAArchivingControllerInterface = Box::leak(Box::new(unsafe { std::mem::zeroed() }));
        table.structSize = std::mem::size_of::<ARAArchivingControllerInterface>() as _;
        table.getArchiveSize = Some(blob_size);
        table.readBytesFromArchive = Some(blob_read);
        table.writeBytesToArchive = Some(blob_write);
        let host: &'static mut ARADocumentControllerHostInstance = Box::leak(Box::new(unsafe { std::mem::zeroed() }));
        host.archivingControllerInterface = table;
        host.archivingControllerHostRef = blob as *const Blob as ARAArchivingControllerHostRef;
        let doc = DocShared::new();
        let list = sources
            .iter()
            .enumerate()
            .map(|(seq, (id, name, track))| {
                let src = bare_source(&doc, seq);
                *src.props.lock().unwrap() = SourceProps {
                    name: (*name).into(),
                    persistent_id: (*id).into(),
                    sample_count: 48_000,
                    sample_rate: 48_000.0,
                    channels: 1,
                };
                *src.track.lock().unwrap() = track.map(str::to_string);
                src
            })
            .collect();
        let ctl = Box::leak(Box::new(Controller {
            host,
            instance: unsafe { std::mem::zeroed() },
            sources: Mutex::new(list),
            doc,
        }));
        (ctl, blob)
    }

    fn stored(id: &str, track: &str, settings: Value) -> state::ArchiveSource {
        state::ArchiveSource {
            persistent_id: id.into(),
            name: format!("{track}.wav"),
            sample_rate: 48_000.0,
            notes: Vec::new(),
            track: track.into(),
            stale: false,
            settings: settings.as_object().cloned().unwrap_or_default(),
            sample_count: 48_000,
            content_hash: String::new(),
            detected: None,
            compare: None,
        }
    }

    fn restore_blob(ctl: &'static Controller, blob: &Blob, sources: Vec<state::ArchiveSource>, events: &[&str]) {
        restore_blob_filtered(ctl, blob, sources, events, None);
    }

    /// As [`restore_blob`]; `only` is the filter of the host: the persistent IDs that the call restores.
    fn restore_blob_filtered(
        ctl: &'static Controller,
        blob: &Blob,
        sources: Vec<state::ArchiveSource>,
        events: &[&str],
        only: Option<&str>,
    ) {
        *blob.lock().unwrap() = state::encode(&state::ArchiveState {
            version: state::ARCHIVE_VERSION,
            archive_id: ARCHIVE_ID.into(),
            doc_id: String::new(),
            events: events
                .iter()
                .map(|t| ((*t).to_string(), json!([{"t": 0.3, "v": 90}])))
                .collect(),
            sources,
            export: Default::default(),
            markers: Default::default(),
            row_heights: Default::default(),
            tempo_map: None,
        });
        let c = ctl as *const Controller as ARADocumentControllerRef;
        let id = std::ffi::CString::new(only.unwrap_or_default()).unwrap();
        let ids = [id.as_ptr()];
        let mut filter: ARARestoreObjectsFilter = unsafe { std::mem::zeroed() };
        filter.structSize = std::mem::size_of::<ARARestoreObjectsFilter>();
        filter.audioSourceIDsCount = 1;
        filter.audioSourceArchiveIDs = ids.as_ptr();
        let filter = only.map_or(std::ptr::null(), |_| &filter as *const ARARestoreObjectsFilter);
        let ok = unsafe { restore_archive(c, std::ptr::null_mut(), filter, &std::cell::Cell::new(0)) };
        assert_ne!(ok, 0, "the restore took the archive");
    }

    fn store_blob(ctl: &'static Controller, blob: &Blob) -> state::ArchiveState {
        let c = ctl as *const Controller as ARADocumentControllerRef;
        let ok = unsafe { store_archive(c, std::ptr::null_mut(), &std::cell::Cell::new(0)) };
        assert_ne!(ok, 0, "the store wrote the archive");
        state::decode(&blob.lock().unwrap()).unwrap()
    }

    /// The host destroys the source of `id`, as the DAW does for a deleted file.
    fn destroy_source(ctl: &'static Controller, id: &str) {
        let src = ctl
            .sources
            .lock()
            .unwrap()
            .iter()
            .find(|s| s.props().persistent_id == id)
            .unwrap()
            .clone();
        let r = Box::into_raw(Box::new(SyncPtr(src))) as ARAAudioSourceRef;
        unsafe { dc_destroyAudioSource(ctl as *const Controller as ARADocumentControllerRef, r) };
    }

    /// #930: a file with no result restored in a call of its own keeps its name and settings when the next call
    /// restores another file.
    #[test]
    fn a_file_with_no_result_restored_first_keeps_its_name_and_settings() {
        let (ctl, blob) = archive_controller(&[("A", "kick.wav", None), ("B", "sub.wav", None)]);
        for only in ["A", "B"] {
            let sources = vec![
                stored("A", "kick", json!({"role": "kick"})),
                stored("B", "sub", json!({"role": "snare"})),
            ];
            restore_blob_filtered(ctl, blob, sources, &["sub"], Some(only));
        }
        let again = store_blob(ctl, blob);
        let a = again.sources.iter().find(|s| s.persistent_id == "A").unwrap();
        assert_eq!(a.track, "kick");
        assert_eq!(a.settings.get("role"), Some(&json!("kick")));
    }

    /// #930: delete and undo of a file with no result does not rename it.
    #[test]
    fn a_file_with_no_result_that_comes_back_after_a_delete_keeps_its_name() {
        let (ctl, blob) = archive_controller(&[("Z", "o.wav", Some("z")), ("A", "kick.wav", None)]);
        let sources = || vec![stored("A", "kick", json!({"role": "kick"}))];
        restore_blob_filtered(ctl, blob, sources(), &[], Some("A"));
        destroy_source(ctl, "A");
        let again = bare_source(&ctl.doc, 7);
        again.props.lock().unwrap().persistent_id = "A".into();
        again.props.lock().unwrap().name = "kick.wav".into();
        ctl.sources.lock().unwrap().push(again);
        restore_blob_filtered(ctl, blob, sources(), &[], Some("A"));
        let stored_now = store_blob(ctl, blob);
        let a = stored_now.sources.iter().find(|s| s.persistent_id == "A").unwrap();
        assert_eq!(a.track, "kick");
    }

    /// #1031: the notes are adjusted while an edit is in force, also on a follower of the edited track; the tempo stays
    /// detected; a new list of a job that has the hits as they are gives detected again and tells the host.
    #[test]
    fn the_notes_grade_follows_the_edits_of_the_user() {
        let doc = DocShared::new();
        let (kick, sub) = (bare_source(&doc, 0), bare_source(&doc, 1));
        *doc.members.lock().unwrap() = vec![Arc::downgrade(&kick), Arc::downgrade(&sub)];
        for (s, name) in [(&kick, "kick"), (&sub, "sub")] {
            *s.track.lock().unwrap() = Some(name.to_string());
            s.has_events.store(true, Ordering::SeqCst);
        }
        *kick.detected.lock().unwrap() = Some(vec![1.0, 2.0]);
        doc.settings
            .lock()
            .unwrap()
            .insert("sub".into(), json!({"follows": "kick"}));
        let set = |list: Value| {
            let mut ev = doc.events.lock().unwrap();
            ev.insert("kick".into(), list.clone());
            ev.insert("sub".into(), list);
        };
        let r = Box::into_raw(Box::new(SyncPtr(kick.clone()))) as ARAAudioSourceRef;
        let grade = |t: ARAContentType| unsafe { dc_getAudioSourceContentGrade(std::ptr::null_mut(), r, t) };
        let notes = kARAContentTypeNotes as ARAContentType;
        let (detected, adjusted) = (
            kARAContentGradeDetected as ARAContentGrade,
            kARAContentGradeAdjusted as ARAContentGrade,
        );

        set(json!([{"t": 1.0}, {"t": 2.0}]));
        assert_eq!((grade(notes), notes_grade(&sub)), (detected, detected));
        set(json!([{"t": 1.0}])); // a delete
        assert_eq!((grade(notes), notes_grade(&sub)), (adjusted, adjusted));
        assert_eq!(grade(kARAContentTypeTempoEntries as ARAContentType), detected);
        assert!(doc.pending.lock().unwrap().is_empty());

        doc.follow_detected(vec![(0, vec![1.0])]);
        assert_eq!((grade(notes), notes_grade(&sub)), (detected, detected));
        assert!(
            doc.pending.lock().unwrap().iter().any(|x| Arc::ptr_eq(x, &kick)),
            "the host is told that the content changed"
        );
        unsafe { drop(Box::from_raw(r as *mut SyncPtr<Arc<SourceState>>)) };
    }

    /// #930: after a new sample rate the hits of the old audio are not served at the new rate.
    #[test]
    fn a_new_sample_rate_hides_the_notes_until_the_new_analysis() {
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        *src.props.lock().unwrap() = SourceProps {
            name: "k".into(),
            persistent_id: "A".into(),
            sample_count: 96_000,
            sample_rate: 48_000.0,
            channels: 1,
        };
        *src.notes.lock().unwrap() = vec![[48_000.0, 1.0]];
        src.has_events.store(true, Ordering::SeqCst);
        let r = Box::into_raw(Box::new(SyncPtr(src.clone()))) as ARAAudioSourceRef;
        let (name, id) = (
            std::ffi::CString::new("k").unwrap(),
            std::ffi::CString::new("A").unwrap(),
        );
        let mut p: ARAAudioSourceProperties = unsafe { std::mem::zeroed() };
        p.name = name.as_ptr();
        p.persistentID = id.as_ptr();
        p.sampleCount = 192_000;
        p.sampleRate = 96_000.0;
        p.channelCount = 1;
        unsafe { dc_updateAudioSourceProperties(std::ptr::null_mut(), r, &p) };
        assert!(!content_available(&src, kARAContentTypeNotes as ARAContentType));
        assert!(source_notes(&src, None).is_empty(), "no hit at a wrong time");
        assert!(
            doc.pending.lock().unwrap().iter().any(|x| Arc::ptr_eq(x, &src)),
            "the host is told that the content changed"
        );
    }

    fn follower_of(leader: &str) -> Value {
        json!({"role": "kick", "follows": leader,
            "learn": {"row": [{"id": "m1", "from": leader, "kind": "not", "fps": [[0.5]], "atk": [1.0]}]}})
    }

    /// #922: the restored leader takes another name (a live track of other audio has its name): the follow and the
    /// Learn copies of the other restored files name the restored leader, not the live track.
    #[test]
    fn a_restore_that_renames_a_track_renames_what_the_settings_name() {
        let (ctl, blob) = archive_controller(&[
            ("Z", "other.wav", Some("kick")),
            ("A", "kick.wav", None),
            ("B", "sub.wav", None),
        ]);
        restore_blob(
            ctl,
            blob,
            vec![
                stored("A", "kick", json!({"role": "kick"})),
                stored("B", "sub", follower_of("kick")),
            ],
            &["kick", "sub"],
        );
        let st = ctl.doc.settings.lock().unwrap().clone();
        assert!(st.contains_key("kick_2"), "the leader is renamed: {st:?}");
        assert_eq!(st["sub"]["follows"], "kick_2");
        assert_eq!(st["sub"]["learn"]["row"][0]["from"], "kick_2");
    }

    /// #922: the leader is live in the project under another name (it is kept): the restored follower names it.
    #[test]
    fn a_restored_follower_of_a_kept_live_file_takes_its_name_of_now() {
        let (ctl, blob) = archive_controller(&[("A", "kick.wav", Some("kick_in")), ("B", "sub.wav", None)]);
        restore_blob(
            ctl,
            blob,
            vec![
                stored("A", "kick", json!({"role": "kick"})),
                stored("B", "sub", follower_of("kick")),
            ],
            &["kick", "sub"],
        );
        let st = ctl.doc.settings.lock().unwrap().clone();
        assert_eq!(st["sub"]["follows"], "kick_in");
        assert_eq!(st["sub"]["learn"]["row"][0]["from"], "kick_in");
    }

    /// #922: a restored file with no result has no track yet: a store keeps its settings, with the new names.
    #[test]
    fn a_store_keeps_the_settings_of_a_restored_file_with_no_result() {
        let (ctl, blob) = archive_controller(&[
            ("Z", "other.wav", Some("kick")),
            ("A", "kick.wav", None),
            ("B", "sub.wav", None),
        ]);
        restore_blob(
            ctl,
            blob,
            vec![
                stored("A", "kick", json!({"role": "kick"})),
                stored("B", "sub", follower_of("kick")),
            ],
            &["kick"],
        );
        let again = store_blob(ctl, blob);
        let sub = again.sources.iter().find(|s| s.persistent_id == "B").unwrap();
        assert_eq!(Value::Object(sub.settings.clone()), follower_of("kick_2"));
    }

    /// #927: the host restores a follower and its leader in two calls, and the leader takes another name. In both
    /// orders the follow and the Learn copies name the restored leader. A follower with no result does so too.
    #[test]
    fn a_follower_and_its_renamed_leader_restored_in_two_calls_stay_linked() {
        for (calls, events) in [
            (["B", "A"], &["kick", "sub"][..]),
            (["A", "B"], &["kick", "sub"][..]),
            (["B", "A"], &["kick"][..]),
            (["A", "B"], &["kick"][..]),
        ] {
            let (ctl, blob) = archive_controller(&[
                ("Z", "other.wav", Some("kick")),
                ("A", "kick.wav", None),
                ("B", "sub.wav", None),
            ]);
            for only in calls {
                let sources = vec![
                    stored("A", "kick", json!({"role": "kick"})),
                    stored("B", "sub", follower_of("kick")),
                ];
                restore_blob_filtered(ctl, blob, sources, events, Some(only));
            }
            let st = ctl.doc.settings.lock().unwrap().clone();
            assert_eq!(st["sub"], follower_of("kick_2"), "calls {calls:?}, events {events:?}");
            let again = store_blob(ctl, blob);
            let sub = again.sources.iter().find(|s| s.persistent_id == "B").unwrap();
            assert_eq!(
                Value::Object(sub.settings.clone()),
                follower_of("kick_2"),
                "calls {calls:?}, events {events:?}"
            );
        }
    }

    /// #927: a restored file with no result is stored with its track name.
    #[test]
    fn a_store_keeps_the_track_name_of_a_restored_file_with_no_result() {
        let (ctl, blob) = archive_controller(&[("A", "kick.wav", None), ("B", "renamed.wav", None)]);
        let sources = vec![
            stored("A", "kick", json!({"role": "kick"})),
            stored("B", "sub", follower_of("kick")),
        ];
        restore_blob(ctl, blob, sources, &["kick"]);
        let again = store_blob(ctl, blob);
        let sub = again.sources.iter().find(|s| s.persistent_id == "B").unwrap();
        assert_eq!(sub.track, "sub");
    }

    /// A source with a track and `n` regions on region sequence `seq_id` (named in the document).
    fn named_source(doc: &Arc<DocShared>, seq: usize, track: &str, seq_id: u64, n: usize) -> Arc<SourceState> {
        let src = bare_source(doc, seq);
        src.requested.store(false, Ordering::SeqCst); // a touch of it sends nothing to the worker
        *src.track.lock().unwrap() = Some(track.to_string());
        let mut regions = src.regions.lock().unwrap();
        for i in 0..n {
            regions.push(RegionSlot {
                id: seq as u64 * 10_000 + i as u64 + 1,
                rec: service::RegionRec {
                    start_mod: 0.0,
                    dur_mod: 1.0,
                    start_play: i as f64,
                },
                sequence: seq_id,
                name: Some(format!("take {i}")),
            });
        }
        drop(regions);
        doc.members.lock().unwrap().push(Arc::downgrade(&src));
        src
    }

    /// M1d4 (#578): a document with two DAW tracks, each one source; the first has a track and hits, the second has no track yet.
    fn first_open_doc() -> (Arc<DocShared>, Arc<SourceState>, Arc<SourceState>) {
        let doc = DocShared::new();
        for (id, name, order) in [(7u64, "Kick In", 0), (8, "Snare Top", 1)] {
            doc.sequences.lock().unwrap().insert(
                id,
                SeqInfo {
                    name: Some(name.into()),
                    order: Some(order),
                    colour: None,
                },
            );
        }
        let a = named_source(&doc, 0, "t0", 7, 1);
        let b = named_source(&doc, 1, "t1", 8, 1);
        *b.track.lock().unwrap() = None; // no track yet: the page has no row of it
        for s in [&a, &b] {
            s.props.lock().unwrap().name = format!("{:032x}", s.seq + 1);
            s.props.lock().unwrap().sample_rate = 48000.0;
            s.props.lock().unwrap().sample_count = 48000;
        }
        (doc, a, b)
    }

    fn state_of_row(doc: &Arc<DocShared>, id: &str) -> Value {
        let v = doc.states_now();
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == json!(id))
            .cloned()
            .unwrap_or(Value::Null)
    }

    #[test]
    fn region_notes_are_the_clip_hits_in_song_time() {
        // hits at 0.5 s, 1.0 s, 2.0 s of a 1000 Hz source; the clip is [0.4, 1.4) of the source, plays from 10 s, stretched x2
        let hits = [[500.0, 0.5], [1000.0, 0.6], [2000.0, 0.7]];
        let rec = service::RegionRec {
            start_mod: 0.4,
            dur_mod: 1.0,
            start_play: 10.0,
        };
        let notes = region_notes(&hits, 1000.0, &rec, 2.0, None, false);
        let pos: Vec<f64> = notes.iter().map(|n| n.startPosition).collect();
        assert_eq!(pos.len(), 2);
        assert!((pos[0] - 10.2).abs() < 1e-9 && (pos[1] - 11.2).abs() < 1e-9, "{pos:?}");
        // the end of the clip is open: a hit at 1.4 s is not in it
        let edge = region_notes(&[[1400.0, 0.5]], 1000.0, &rec, 2.0, None, false);
        assert!(edge.is_empty());
        // a range in song time keeps the notes that intersect it
        let ranged = region_notes(&hits, 1000.0, &rec, 2.0, Some((11.0, 1.0)), false);
        assert_eq!(ranged.len(), 1);
        assert!((ranged[0].startPosition - 11.2).abs() < 1e-9);
        // the fault: source time
        let fault = region_notes(&hits, 1000.0, &rec, 2.0, None, true);
        assert!((fault[0].startPosition - 0.5).abs() < 1e-9);
        // a clip with no length has no notes
        let none = region_notes(
            &hits,
            1000.0,
            &service::RegionRec { dur_mod: 0.0, ..rec },
            2.0,
            None,
            false,
        );
        assert!(none.is_empty());
    }

    /// #854: the hits of a kick pattern at `bpm` with bar 1 at `bar1` s (`bars` bars of 4/4), as `[sample, volume]` at 48 kHz.
    fn kick_pattern(bpm: f64, bar1: f64, bars: usize) -> Vec<[f64; 2]> {
        let beat = 60.0 / bpm;
        let mut out = Vec::new();
        for b in 0..bars {
            let t0 = bar1 + b as f64 * 4.0 * beat;
            // four on the floor with a push before beat 3 (a kick-only part: the beat is clear)
            for (off, v) in [(0.0, 1.0), (1.0, 0.7), (2.0, 0.7), (3.0, 0.7), (3.5, 0.9)] {
                out.push([((t0 + off * beat) * 48000.0).round(), v]);
            }
        }
        out
    }

    #[test]
    fn the_tempo_of_a_kick_pattern_is_a_whole_bpm_with_bar_1() {
        let hits = kick_pattern(120.0, 0.5, 6);
        let t = detect_tempo(&hits, 48000.0, Some("kick")).expect("a tempo");
        assert_eq!(t.bpm, 120.0, "{t:?}");
        assert!((t.bar1_s - 0.5).abs() < 0.001, "{t:?}");
        assert_eq!((t.numerator, t.denominator), (4, 4));
        // too few hits: no tempo (no empty reader either)
        assert!(detect_tempo(&hits[..4], 48000.0, Some("kick")).is_none());
        assert!(detect_tempo(&[], 48000.0, None).is_none());
        assert!(detect_tempo(&hits, 0.0, None).is_none());
    }

    #[test]
    fn a_second_tempo_query_reads_the_cache_and_new_notes_detect_again() {
        let (_doc, a, _b) = first_open_doc();
        a.has_events.store(true, Ordering::SeqCst);
        *a.track.lock().unwrap() = None;
        *a.label_role_seen.lock().unwrap() = Some("kick");
        *a.notes.lock().unwrap() = kick_pattern(120.0, 0.5, 6);
        let first = source_tempo(&a).expect("a tempo");
        assert!(content_available(&a, kARAContentTypeTempoEntries as ARAContentType));
        assert!(content_available(&a, kARAContentTypeBarSignatures as ARAContentType));
        // the cache holds the result; plant another value in it: a second query with the same input must return the planted
        // value (it did not detect again)
        let planted = TempoInfo { bpm: 77.0, ..first };
        a.tempo_cache.lock().unwrap().as_mut().expect("cached").3 = Some(planted);
        assert_eq!(source_tempo(&a), Some(planted));
        assert!(content_available(&a, kARAContentTypeTempoEntries as ARAContentType));
        // a change of the role detects again
        *a.label_role_seen.lock().unwrap() = Some("snare");
        assert_eq!(source_tempo(&a), Some(first));
        a.tempo_cache.lock().unwrap().as_mut().unwrap().3 = Some(planted);
        // new notes (a slower part) change the key and the result
        *a.notes.lock().unwrap() = kick_pattern(100.0, 0.5, 6);
        let second = source_tempo(&a).expect("a tempo");
        assert_eq!(second.bpm, 100.0, "new notes detect again, the planted value is gone");
        assert_eq!(a.tempo_cache.lock().unwrap().as_ref().unwrap().3, Some(second));
        // a part with too few hits is cached as no tempo
        *a.notes.lock().unwrap() = kick_pattern(100.0, 0.5, 1);
        assert!(source_tempo(&a).is_none());
        assert!(a.tempo_cache.lock().unwrap().as_ref().unwrap().3.is_none());
    }

    #[test]
    fn the_tempo_content_is_two_entries_and_one_bar_signature_in_song_time() {
        let info = TempoInfo {
            bpm: 120.0,
            bar1_s: 0.5,
            numerator: 4,
            denominator: 4,
        };
        // source time: bar 1 at 0.5 s, a 7 s source holds 4 bars (the last ends at 8.5 s)
        let (tempi, sigs) = tempo_content(&info, 7.0, &|t| t);
        assert_eq!(tempi.len(), 2);
        assert_eq!((tempi[0].timePosition, tempi[0].quarterPosition), (0.5, 0.0));
        assert_eq!((tempi[1].timePosition, tempi[1].quarterPosition), (8.5, 16.0));
        assert_eq!(sigs.len(), 1);
        assert_eq!((sigs[0].numerator, sigs[0].denominator, sigs[0].position), (4, 4, 0.0));
        // a clip [0.4, 1.4) that plays from 10 s, stretched x2: bar 1 at 10.2 s, the tempo is half as fast
        let rec = service::RegionRec {
            start_mod: 0.4,
            dur_mod: 1.0,
            start_play: 10.0,
        };
        let (tempi, _) = region_tempo(&info, 7.0, &rec, 2.0, false);
        assert!((tempi[0].timePosition - 10.2).abs() < 1e-9, "{}", tempi[0].timePosition);
        assert!((tempi[1].timePosition - (10.0 + (8.5 - 0.4) * 2.0)).abs() < 1e-9);
        // the fault: source time
        let (tempi, _) = region_tempo(&info, 7.0, &rec, 2.0, true);
        assert_eq!(tempi[0].timePosition, 0.5);
        // a reader holds one kind
        let r = Reader::of_tempo(
            kARAContentTypeBarSignatures as ARAContentType,
            Some(tempo_content(&info, 7.0, &|t| t)),
        );
        assert_eq!(r.len(), 1);
        assert_eq!(
            Reader::of_tempo(kARAContentTypeTempoEntries as ARAContentType, None).len(),
            0
        );
    }

    #[test]
    fn a_source_with_no_track_has_a_state_with_its_daw_name() {
        let (doc, _a, _b) = first_open_doc();
        let v = doc.states_now();
        assert_eq!(v["doc"]["state"], json!("waiting"));
        let r = state_of_row(&doc, "q8");
        assert_eq!(r["name"], json!("Snare Top"), "the DAW name, not the machine name: {r}");
        assert_eq!(r["text"], json!("Snare Top: waiting for the audio from your DAW"));
        assert!(!r["text"].as_str().unwrap().contains("00000000"));
    }

    /// #629: a hit deleted or a sensitivity change in the page changes the notes of a source; the line "The track is ready: N hits" then
    /// shows the new count at once (the page was told the states again), not only after a close and a reopen.
    #[test]
    fn a_page_edit_that_changes_the_notes_tells_the_page_the_new_hit_count() {
        let (doc, a, _b) = first_open_doc();
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        a.has_events.store(true, Ordering::SeqCst);
        *a.notes.lock().unwrap() = vec![[1.0, 0.5]; 12];
        doc.states_changed();
        let pushed_hits = |doc: &Arc<DocShared>| -> Value {
            let last = doc.states_pushed.lock().unwrap().clone().unwrap();
            serde_json::from_str::<Value>(&last).unwrap()["doc"]["hits"].clone()
        };
        assert_eq!(pushed_hits(&doc), json!(12));
        let mut notes = HashMap::new();
        notes.insert(a.seq, vec![[1.0, 0.5]; 11]);
        doc.apply_synced(serde_json::Map::new(), notes);
        assert_eq!(pushed_hits(&doc), json!(11), "the page was told the new count");
    }

    /// #806: the record of a page edit (the request thread, before the host stores) sets the notes of a source too, and the line
    /// "The track is ready: N hits" must show that count: it kept the number of the temporary picks of the rebuild.
    #[test]
    fn the_record_of_a_page_edit_tells_the_page_the_new_hit_count() {
        use drumspike_app::{Service, ServiceConfig};
        use drumspike_core::project::{add_track, new_project, save_project};
        let root = std::env::temp_dir().join(format!("ds-ara-806-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut p = new_project(&root, "Doc").unwrap();
        add_track(&mut p, "kick", None, "kick", 36, None).unwrap();
        save_project(&mut p).unwrap();
        let svc = Service::new(ServiceConfig::default());
        svc.set_home(root.join("home"));
        let sid = svc.project_open(&p.dir.display().to_string()).unwrap()["sid"]
            .as_str()
            .unwrap()
            .to_string();
        let (doc, a, _b) = first_open_doc();
        *a.track.lock().unwrap() = Some("kick".into());
        a.has_events.store(true, Ordering::SeqCst);
        *a.notes.lock().unwrap() = vec![[0.1, 0.5]; 12];
        doc.states_changed();
        let pushed_hits = |doc: &Arc<DocShared>| -> Value {
            let last = doc.states_pushed.lock().unwrap().clone().unwrap();
            serde_json::from_str::<Value>(&last).unwrap()["doc"]["hits"].clone()
        };
        assert_eq!(pushed_hits(&doc), json!(12));
        let hits: Vec<Value> = [0.1, 0.2, 0.3].iter().map(|t| json!({"t": t, "v": 90})).collect();
        svc.events_set(&sid, "kick", &json!(hits)).unwrap();
        assert!(
            doc.record_page_edit(&svc, &sid).unwrap(),
            "the record changed the document"
        );
        let n = a.notes.lock().unwrap().len();
        assert_eq!(n, 3, "the notes follow the hits");
        assert_eq!(pushed_hits(&doc), json!(n), "the page was told the new count");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #709: a review confirmation changes a hit's mark and no note. The host stores the archive of an audio file only when
    /// told, so the source is told all the same; a sync that changes nothing tells no one.
    #[test]
    fn a_page_edit_that_changes_a_mark_and_no_note_tells_the_host() {
        let (doc, a, _b) = first_open_doc();
        a.has_events.store(true, Ordering::SeqCst);
        *a.notes.lock().unwrap() = vec![[1.0, 0.5]];
        let name = "kick".to_string();
        *a.track.lock().unwrap() = Some(name.clone());
        let events = |reviewed: bool| -> serde_json::Map<String, Value> {
            let mut hit = json!({"t": 1.0, "v": 64});
            if reviewed {
                hit["reviewed"] = json!(true);
            }
            let mut m = serde_json::Map::new();
            m.insert(name.clone(), json!([hit]));
            m
        };
        let notes = || HashMap::from([(a.seq, vec![[1.0, 0.5]])]);
        doc.apply_synced(events(false), notes());
        doc.pending.lock().unwrap().clear();
        doc.apply_synced(events(false), notes());
        assert_eq!(doc.pending.lock().unwrap().len(), 0, "nothing changed: no notice");
        let (changed, _line) = doc.apply_synced(events(true), notes());
        assert!(changed.is_empty(), "no note changed");
        let pending = doc.pending.lock().unwrap();
        assert_eq!(pending.len(), 1, "the host is told about the source");
        assert!(Arc::ptr_eq(&pending[0], &a));
    }

    /// #908: a host whose interface struct ends before the region call (ARA 1) gets the modification notice and no region call.
    #[test]
    fn a_host_struct_without_the_region_call_gets_no_region_notice() {
        static MODS: AtomicUsize = AtomicUsize::new(0);
        static REGIONS: AtomicUsize = AtomicUsize::new(0);
        static FLAGS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
        unsafe extern "C" fn a_mod(
            _h: ARAModelUpdateControllerHostRef,
            _m: ARAAudioModificationHostRef,
            _r: *const ARAContentTimeRange,
            f: ARAContentUpdateFlags,
        ) {
            FLAGS.lock().unwrap().push(f);
            MODS.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn a_region(
            _h: ARAModelUpdateControllerHostRef,
            _r: ARAPlaybackRegionHostRef,
            _t: *const ARAContentTimeRange,
            f: ARAContentUpdateFlags,
        ) {
            FLAGS.lock().unwrap().push(f);
            REGIONS.fetch_add(1, Ordering::SeqCst);
        }
        let mut iface: ARAModelUpdateControllerInterface = unsafe { std::mem::zeroed() };
        iface.notifyAudioModificationContentChanged = Some(a_mod);
        iface.notifyPlaybackRegionContentChanged = Some(a_region);
        iface.structSize = std::mem::offset_of!(ARAModelUpdateControllerInterface, notifyPlaybackRegionContentChanged);
        let tell = |i: &ARAModelUpdateControllerInterface| unsafe {
            tell_objects(
                i,
                std::ptr::null_mut(),
                &[std::ptr::null_mut()],
                &[std::ptr::null_mut()],
            )
        };
        tell(&iface);
        assert_eq!((MODS.load(Ordering::SeqCst), REGIONS.load(Ordering::SeqCst)), (1, 0));
        iface.structSize = std::mem::size_of::<ARAModelUpdateControllerInterface>();
        tell(&iface);
        assert_eq!((MODS.load(Ordering::SeqCst), REGIONS.load(Ordering::SeqCst)), (2, 1));
        // #1017: the sound (1), the tuning (8) and the harmonies (16) are unchanged; the notes and the timing are not
        assert_eq!(*FLAGS.lock().unwrap(), vec![25; 3]);
    }

    /// #1017: the plugin adds no head and no tail to a region; it says so in both values, and takes a missing pointer.
    #[test]
    fn a_region_has_no_head_and_no_tail() {
        let (mut head, mut tail) = (7.0, 7.0);
        unsafe {
            let (c, r) = (std::ptr::null_mut(), std::ptr::null_mut());
            dc_getPlaybackRegionHeadAndTailTime(c, r, &mut head, &mut tail);
            assert_eq!((head, tail), (0.0, 0.0));
            (head, tail) = (7.0, 7.0);
            dc_getPlaybackRegionHeadAndTailTime(c, r, &mut head, std::ptr::null_mut());
            dc_getPlaybackRegionHeadAndTailTime(c, r, std::ptr::null_mut(), &mut tail);
        }
        assert_eq!((head, tail), (0.0, 0.0));
    }

    /// #911: a host whose archiving struct ends before a progress call gets no such call.
    #[test]
    fn a_host_struct_without_a_progress_call_gets_no_progress() {
        static STORE: AtomicUsize = AtomicUsize::new(0);
        static RESTORE: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn a_store(_h: ARAArchivingControllerHostRef, _v: f32) {
            STORE.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn a_restore(_h: ARAArchivingControllerHostRef, _v: f32) {
            RESTORE.fetch_add(1, Ordering::SeqCst);
        }
        let mut iface: ARAArchivingControllerInterface = unsafe { std::mem::zeroed() };
        iface.notifyDocumentArchivingProgress = Some(a_store);
        iface.notifyDocumentUnarchivingProgress = Some(a_restore);
        let tell = |i: &ARAArchivingControllerInterface| unsafe {
            tell_archive_progress(i, std::ptr::null_mut(), false, 0.5);
            tell_archive_progress(i, std::ptr::null_mut(), true, 0.5);
            (STORE.load(Ordering::SeqCst), RESTORE.load(Ordering::SeqCst))
        };
        iface.structSize = std::mem::offset_of!(ARAArchivingControllerInterface, notifyDocumentArchivingProgress);
        assert_eq!(tell(&iface), (0, 0));
        iface.structSize = std::mem::offset_of!(ARAArchivingControllerInterface, notifyDocumentUnarchivingProgress);
        assert_eq!(tell(&iface), (1, 0));
        iface.structSize = std::mem::size_of::<ARAArchivingControllerInterface>();
        assert_eq!(tell(&iface), (2, 1));
    }

    #[test]
    fn a_failed_row_says_why_and_a_second_press_of_retry_starts_one_job() {
        let (doc, a, b) = first_open_doc();
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        a.has_events.store(true, Ordering::SeqCst);
        *a.notes.lock().unwrap() = vec![[1.0, 0.5]; 12];
        b.failed.store(true, Ordering::SeqCst);
        set_fail(&b, firstopen::Fail::Read);
        let r = state_of_row(&doc, "q8");
        assert_eq!(r["state"], json!("failed"));
        assert_eq!(r["retry"], json!(true));
        assert!(
            r["text"].as_str().unwrap().contains("did not hand over the audio"),
            "{r}"
        );
        assert_eq!(state_of_row(&doc, "q7")["text"], json!("Kick In: 12 hits"));
        assert_eq!(doc.states_now()["doc"]["text"], json!("1 of 2 tracks needs attention."));
        // access is on, so the read is planned for the host's main thread
        b.access.store(true, Ordering::SeqCst);
        let one = doc.retry_rows(&["q8".to_string()]);
        assert_eq!(one["started"], json!(["q8"]), "{one}");
        assert_eq!(state_of_row(&doc, "q8")["state"], json!("asking"));
        assert!(b.read_retry_at.lock().unwrap().is_some());
        let two = doc.retry_rows(&["q8".to_string()]);
        assert_eq!(two["started"], json!([]), "a second press starts nothing: {two}");
        assert_eq!(state_of_row(&doc, "q8")["state"], json!("asking"));
        // the finished row needs no retry and its settings were not touched
        let done = doc.retry_rows(&["q7".to_string()]);
        assert_eq!(done["started"], json!([]));
        assert_eq!(a.notes.lock().unwrap().len(), 12);
        assert!(a.life.retry_at.load(Ordering::SeqCst) == 0);
    }

    #[test]
    fn a_retry_while_the_old_job_is_alive_is_refused() {
        let (doc, _a, b) = first_open_doc();
        set_fail(&b, firstopen::Fail::Round);
        doc.auto_retry.store(0, Ordering::SeqCst); // the worker has given up: the row is failed
        b.life.in_round.store(true, Ordering::SeqCst); // the old round is in fact still running
        let r = doc.retry_rows(&["q8".to_string()]);
        assert_eq!(r["started"], json!([]), "{r}");
        assert!(
            r["refused"][0]["reason"].as_str().unwrap().contains("still working"),
            "{r}"
        );
        assert!(
            b.life.fail.lock().unwrap().is_some(),
            "the failure stays until the real result"
        );
    }

    #[test]
    fn a_late_audio_brings_the_real_state_back_and_a_failed_row_keeps_its_hits() {
        let (doc, a, b) = first_open_doc();
        set_fail(&b, firstopen::Fail::Late);
        assert_eq!(state_of_row(&doc, "q8")["state"], json!("offline"));
        // the audio arrives late: the read starts and ends
        clear_read_fail(&b);
        *b.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/b.wav"));
        assert_eq!(state_of_row(&doc, "q8")["state"], json!("analysing"));
        // a failed row that had hits keeps them and says they are from before
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        a.has_events.store(true, Ordering::SeqCst);
        *a.notes.lock().unwrap() = vec![[1.0, 0.5]; 3];
        set_fail(&a, firstopen::Fail::Round);
        doc.auto_retry.store(now1() + 60_000, Ordering::SeqCst);
        assert_eq!(
            state_of_row(&doc, "q7")["state"],
            json!("analysing"),
            "the worker tries again by itself {}",
            doc.states_now()
        );
        doc.auto_retry.store(0, Ordering::SeqCst);
        let r = state_of_row(&doc, "q7");
        assert_eq!(r["state"], json!("failed"));
        assert_eq!(r["hits"], json!(3));
        assert_eq!(r["old_hits"], json!(true));
        assert!(
            r["tip"].as_str().unwrap().ends_with("The hits shown are from before."), // #689: the long explanation is the tooltip
            "{r}"
        );
    }

    #[test]
    fn a_row_that_never_gets_audio_can_be_retried_again_after_the_wait_limit() {
        // M1: offline -> Retry -> asking -> offline -> Retry again: the press is over after the wait limit, two fast presses are still one job
        let (doc, _a, b) = first_open_doc();
        b.access.store(true, Ordering::SeqCst);
        set_fail(&b, firstopen::Fail::Late);
        let first = doc.retry_rows(&["q8".to_string()]);
        assert_eq!(first["started"], json!(["q8"]), "{first}");
        let fast = doc.retry_rows(&["q8".to_string()]);
        assert_eq!(fast["started"], json!([]), "a fast second press starts nothing: {fast}");
        // the press is older than the wait limit (the clock moves 31 s): the press is over, a new one is accepted, its fast repeat is not
        let later = now1() + 31_000;
        let third = doc.retry_rows_at(&["q8".to_string()], later);
        assert_eq!(
            third["started"],
            json!(["q8"]),
            "a press after the limit is accepted: {third}"
        );
        let again = doc.retry_rows_at(&["q8".to_string()], later + 100);
        assert_eq!(again["started"], json!([]), "and its fast repeat is refused: {again}");
    }

    #[test]
    fn a_re_analysis_long_after_the_first_one_is_not_failed_and_a_deferral_does_not_count() {
        let (doc, a, _b) = first_open_doc();
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        a.has_events.store(true, Ordering::SeqCst);
        a.life.ready_at.store(1, Ordering::SeqCst); // the first analysis ended long ago
        clear_after_success(&a);
        assert_eq!(a.life.ready_at.load(Ordering::SeqCst), 0, "success ends the clock");
        // a later re-analysis: its clock starts at its round, not at the old time
        a.has_events.store(false, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let _flag = RoundFlag::set(vec![a.clone()], false);
        let at = a.life.ready_at.load(Ordering::SeqCst);
        assert!(
            at > 1 && now1() - at < 1000,
            "the clock starts at the round start: {at}"
        );
        let facts = doc.state_facts();
        assert!(facts.iter().find(|(f, _)| f.row == "q7").unwrap().0.analysing_ms < 1000);
    }

    #[test]
    fn retry_only_ends_when_a_request_has_nothing_to_do_and_when_the_source_leaves() {
        let (_doc, a, _b) = first_open_doc();
        a.has_events.store(true, Ordering::SeqCst);
        a.life.retry_only.store(true, Ordering::SeqCst);
        a.life.retry_at.store(5, Ordering::SeqCst);
        let mut st = WorkerState::default();
        assert!(!session().absorb(Msg::Request(a.clone()), &mut st));
        assert!(
            !a.life.retry_only.load(Ordering::SeqCst),
            "a request with nothing to do ends the Retry mark"
        );
        assert_eq!(a.life.retry_at.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_source_on_two_dao_tracks_is_in_both_rows_and_both_are_gated() {
        let (doc, a, _b) = first_open_doc();
        doc.sequences.lock().unwrap().insert(
            9,
            SeqInfo {
                name: Some("Bus".into()),
                order: Some(2),
                colour: None,
            },
        );
        a.regions.lock().unwrap().push(RegionSlot {
            id: 99,
            rec: service::RegionRec {
                start_mod: 0.0,
                dur_mod: 1.0,
                start_play: 5.0,
            },
            sequence: 9,
            name: None,
        });
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        a.has_events.store(true, Ordering::SeqCst);
        *a.notes.lock().unwrap() = vec![[1.0, 0.5]; 4];
        set_fail(&a, firstopen::Fail::Read);
        let v = doc.states_now();
        let ids: Vec<&str> = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert!(
            ids.contains(&"q7") && ids.contains(&"q9"),
            "the source is in the row of each sequence: {ids:?}"
        );
        assert_eq!(state_of_row(&doc, "q9")["state"], json!("failed"));
        let gated: Vec<String> = doc.rows_not_done().into_iter().map(|(id, _)| id).collect();
        assert!(
            gated.contains(&"q7".to_string()) && gated.contains(&"q9".to_string()),
            "{gated:?}"
        );
        // the hits of the source count once in the document
        set_fail(&a, firstopen::Fail::Read);
        *a.life.fail.lock().unwrap() = None;
        a.analysis_failed.store(false, Ordering::SeqCst);
        assert_eq!(doc.states_now()["doc"]["hits"], json!(4));
    }

    /// A track that sits on two DAW track rows (the sequences 7 and 9), with its audio, failed.
    fn on_two_rows() -> (Arc<DocShared>, Arc<SourceState>) {
        let (doc, a, _b) = first_open_doc();
        doc.sequences.lock().unwrap().insert(
            9,
            SeqInfo {
                name: Some("Bus".into()),
                order: Some(2),
                colour: None,
            },
        );
        a.regions.lock().unwrap().push(RegionSlot {
            id: 99,
            rec: service::RegionRec {
                start_mod: 0.0,
                dur_mod: 1.0,
                start_play: 5.0,
            },
            sequence: 9,
            name: None,
        });
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        (doc, a)
    }

    /// #593: a restored track that has audio, is not done and never got a round has no clock; the first read of the state starts it, and after the limit the row
    /// fails with a reason and a Retry instead of "analysing" for ever. A done track has no clock.
    #[test]
    fn a_track_with_audio_that_never_got_a_round_fails_after_the_limit_with_a_reason_and_retry() {
        let (doc, a, _b) = first_open_doc();
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        assert_eq!(a.life.ready_at.load(Ordering::SeqCst), 0, "no round ran: no clock");
        assert_eq!(state_of_row(&doc, "q7")["state"], json!("analysing"));
        let started = a.life.ready_at.load(Ordering::SeqCst);
        assert!(started != 0, "the first read of the state starts the clock");
        let later = now1() + 601_000;
        let st = firstopen::build(
            &doc.state_facts_at(later)
                .into_iter()
                .map(|(f, _)| f)
                .collect::<Vec<_>>(),
            &firstopen::Limits::read(),
            firstopen::Fault::default(),
        );
        let row = st.row("q7").unwrap();
        assert_eq!(row.state, firstopen::State::Failed, "{row:?}");
        assert_eq!(row.fail, Some(firstopen::Fail::TimedOut));
        assert!(row.retry(), "and it has the Retry");
        assert!(firstopen::row_text(row, firstopen::Fault::default()).contains("took too long"));
        assert_eq!(
            a.life.ready_at.load(Ordering::SeqCst),
            started,
            "the second read keeps the first time"
        );
        // a track that is done has no clock
        a.has_events.store(true, Ordering::SeqCst);
        assert_eq!(state_of_row(&doc, "q7")["state"], json!("done"));
        assert_eq!(a.life.ready_at.load(Ordering::SeqCst), 0);
    }

    /// #593: a Retry round stamps the analysis clock of every track that takes part and ends it for every one of them; a round that is no Retry leaves it as it was.
    #[test]
    fn the_clock_of_every_track_of_a_retry_round_ends_with_the_round() {
        let (_doc, a, b) = first_open_doc();
        {
            let _flag = RoundFlag::set(vec![a.clone(), b.clone()], true);
            assert!(a.life.ready_at.load(Ordering::SeqCst) != 0 && b.life.ready_at.load(Ordering::SeqCst) != 0);
        }
        assert_eq!(a.life.ready_at.load(Ordering::SeqCst), 0);
        assert_eq!(
            b.life.ready_at.load(Ordering::SeqCst),
            0,
            "the track that was not analysed too"
        );
        {
            let _flag = RoundFlag::set(vec![a.clone()], false);
        }
        assert!(
            a.life.ready_at.load(Ordering::SeqCst) != 0,
            "an ordinary round keeps its clock (the success ends it)"
        );
    }

    /// #593: "Retry all" with a track on two DAW track rows: the second row shows no refusal for the job that the first row started.
    #[test]
    fn retry_all_shows_no_refusal_for_the_second_row_of_the_same_track() {
        let (doc, a) = on_two_rows();
        set_fail(&a, firstopen::Fail::Read);
        let r = doc.retry_rows(&["q7".to_string(), "q9".to_string()]);
        assert_eq!(r["refused"], json!([]), "{r}");
        assert_eq!(r["started"], json!(["q7", "q9"]), "{r}");
        // one job: the track started once
        assert!(a.life.retry_at.load(Ordering::SeqCst) != 0);
        // a second press at once is still refused for both rows
        let again = doc.retry_rows(&["q7".to_string(), "q9".to_string()]);
        assert_eq!(again["started"], json!([]), "{again}");
    }

    /// #599 round 2 (S2): an editor that was shown BEFORE the document was known (the bind comes later) is counted at the bind; its close counts it out once.
    #[test]
    fn an_editor_shown_before_the_bind_is_counted_at_the_bind_and_out_at_its_close() {
        let (doc, _a, _b) = first_open_doc();
        unsafe {
            let clap = f_create(std::ptr::null(), std::ptr::null(), PLUGIN_ID);
            // checked reads of both pointers: the factory answers null when it refuses, and a plugin without its data is no plugin
            let data = clap.as_ref().expect("the factory made the plugin").plugin_data;
            let plugin: &Plugin = data.cast::<Plugin>().as_ref().expect("the plugin has its data");
            plugin.note_attached(); // gui.set_parent: the window is up, the document is not known
            assert!(doc.prep.get().is_none_or(|p| p.open_editors() == 0), "not counted yet");
            *plugin.doc.lock().unwrap() = Some(doc.clone()); // the bind
            plugin.count_editor();
            plugin.count_editor(); // a second call counts nothing more
            assert_eq!(doc.prep().open_editors(), 1, "counted at the bind");
            plugin.note_detached();
            assert_eq!(doc.prep().open_editors(), 0, "counted out at the close");
            plugin.note_detached();
            assert_eq!(doc.prep().open_editors(), 0, "and only once");
            p_destroy(clap);
        }
    }

    /// #599: "Retry all" with a track on two DAW track rows whose job cannot start for a real reason (the old round of the track still runs): the refusal shows
    /// for BOTH rows with its reason; the rule that the second row shows no refusal for the job that the first row started does not hide a refusal.
    #[test]
    fn retry_all_shows_the_refusal_of_a_track_that_cannot_start_for_a_real_reason() {
        let (doc, a) = on_two_rows();
        set_fail(&a, firstopen::Fail::Read);
        a.life.in_round.store(true, Ordering::SeqCst); // the old round of the track is in fact still running
        let r = doc.retry_rows(&["q7".to_string(), "q9".to_string()]);
        assert_eq!(r["started"], json!([]), "no job starts: {r}");
        let refused = r["refused"].as_array().unwrap();
        assert_eq!(refused.len(), 2, "both rows show the refusal: {r}");
        for (row, id) in refused.iter().zip(["q7", "q9"]) {
            assert_eq!(row["id"], json!(id), "{r}");
            assert!(
                row["reason"].as_str().unwrap().contains("still working"),
                "the reason shows: {r}"
            );
        }
        assert_eq!(
            a.life.retry_at.load(Ordering::SeqCst),
            0,
            "nothing was marked as started"
        );
        // the round ends: the same press starts the track once and the second row shows no refusal
        a.life.in_round.store(false, Ordering::SeqCst);
        let ok = doc.retry_rows(&["q7".to_string(), "q9".to_string()]);
        assert_eq!(ok["started"], json!(["q7", "q9"]), "{ok}");
        assert_eq!(ok["refused"], json!([]), "{ok}");
    }

    /// #593 round 2 (S2): a row that holds a failed source and a done one counts as started when the failed one was started in this press.
    #[test]
    fn a_second_row_with_a_done_source_beside_the_failed_one_shows_no_refusal() {
        let (doc, a) = on_two_rows();
        // the second row (sequence 9) holds the done source b as well
        let b = named_source(&doc, 2, "t2", 9, 1);
        b.props.lock().unwrap().name = format!("{:032x}", b.seq + 1);
        b.props.lock().unwrap().sample_rate = 48000.0;
        b.props.lock().unwrap().sample_count = 48000;
        *b.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/b.wav"));
        b.has_events.store(true, Ordering::SeqCst);
        set_fail(&a, firstopen::Fail::Read);
        let r = doc.retry_rows(&["q7".to_string(), "q9".to_string()]);
        assert_eq!(r["refused"], json!([]), "{r}");
        assert_eq!(r["started"], json!(["q7", "q9"]), "{r}");
    }

    /// #593 round 2 (S3): the wait of a deferred round is not analysis time: after 11 minutes of deferral the track is not failed; the clock starts after the wait.
    #[test]
    fn a_deferred_round_does_not_run_the_analysis_clock() {
        let (doc, a, _b) = first_open_doc();
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        let state_at = |at: u64| {
            let st = firstopen::build(
                &doc.state_facts_at(at).into_iter().map(|(f, _)| f).collect::<Vec<_>>(),
                &firstopen::Limits::read(),
                firstopen::Fault::default(),
            );
            st.row("q7").unwrap().state
        };
        let t0 = now1();
        assert_eq!(state_at(t0), firstopen::State::Analysing);
        a.life.deferred.store(true, Ordering::SeqCst);
        assert_eq!(
            state_at(t0 + 11 * 60_000),
            firstopen::State::Analysing,
            "11 minutes of deferral are not analysis time"
        );
        a.life.deferred.store(false, Ordering::SeqCst);
        let after = t0 + 11 * 60_000;
        assert_eq!(
            state_at(after),
            firstopen::State::Analysing,
            "the clock starts after the wait"
        );
        assert_eq!(
            state_at(after + 601_000),
            firstopen::State::Failed,
            "and runs from there"
        );
    }

    /// #593 round 2 (S4): a source that the worker leaves out of a round, or that was removed while its round waited, loses its mark `deferred`.
    #[test]
    fn the_mark_deferred_ends_for_a_source_left_out_and_for_a_removed_one() {
        let (_doc, a, b) = first_open_doc();
        a.has_events.store(true, Ordering::SeqCst); // done: needs no analysis
        a.life.deferred.store(true, Ordering::SeqCst);
        b.life.deferred.store(true, Ordering::SeqCst);
        let kept = keep_needing(vec![a.clone(), b.clone()]);
        assert_eq!(kept.len(), 1);
        assert!(!a.life.deferred.load(Ordering::SeqCst), "left out: the mark ends");
        assert!(b.life.deferred.load(Ordering::SeqCst), "kept: its round still waits");
        b.removed.store(true, Ordering::SeqCst);
        let mut requested = Vec::new();
        requeue_deferred(&mut requested, vec![b.clone()]);
        assert!(requested.is_empty());
        assert!(!b.life.deferred.load(Ordering::SeqCst), "removed: the mark ends");
    }

    /// #593: a press of Retry, later than the wait limit, while a round of the track waits in the queue is refused.
    #[test]
    fn a_retry_while_a_deferred_round_waits_is_refused() {
        let (doc, a, _b) = first_open_doc();
        *a.wav.lock().unwrap() = Some(PathBuf::from("/nonexistent/a.wav"));
        // a failed round (the worker gave up), then a press later than the wait limit, while a round of the track waits in the queue
        set_fail(&a, firstopen::Fail::Round);
        doc.auto_retry.store(0, Ordering::SeqCst);
        let later = now1() + 700_000;
        a.life.deferred.store(true, Ordering::SeqCst);
        let r = doc.retry_rows_at(&["q7".to_string()], later);
        assert_eq!(r["started"], json!([]), "{r}");
        assert!(
            r["refused"][0]["reason"].as_str().unwrap().contains("still working"),
            "{r}"
        );
        // the round runs (or the wait ends): the press is accepted
        a.life.deferred.store(false, Ordering::SeqCst);
        let r = doc.retry_rows_at(&["q7".to_string()], later);
        assert_eq!(r["started"], json!(["q7"]), "{r}");
    }

    #[test]
    fn a_panic_in_the_gate_fails_closed_so_no_handle_is_ready() {
        let (doc, _a, _b) = first_open_doc();
        assert_eq!(doc.rows_not_done_with(true), vec![("*".to_string(), true)]);
        assert!(doc.rows_not_done_with(false).iter().all(|(id, _)| id != "*"));
    }

    #[test]
    fn a_panic_in_the_state_path_answers_with_the_last_good_list() {
        let (doc, _a, _b) = first_open_doc();
        let good = doc.states_now();
        let again = doc.states_answer(true);
        assert_eq!(again["rows"], good["rows"], "the last good list goes out");
        assert_eq!(again["stale"], json!(true));
        // with no good list the page gets one error line, never an empty answer
        let (doc2, _x, _y) = first_open_doc();
        let none = doc2.states_answer(true);
        assert!(
            none["error"].as_str().unwrap().contains("could not read the state"),
            "{none}"
        );
    }

    #[test]
    fn five_hundred_regions_in_one_edit_cycle_compute_the_names_once() {
        let doc = DocShared::new();
        doc.sequences.lock().unwrap().insert(
            7,
            SeqInfo {
                name: Some("Kick".into()),
                order: Some(0),
                colour: None,
            },
        );
        let id = doc.id();
        let _src = named_source(&doc, 0, "t0", 7, 0);
        doc.edit_begin();
        for i in 0..500 {
            _src.regions.lock().unwrap().push(RegionSlot {
                id: i + 1,
                rec: service::RegionRec {
                    start_mod: 0.0,
                    dur_mod: 1.0,
                    start_play: i as f64,
                },
                sequence: 7,
                name: None,
            });
            doc.names_touched();
        }
        assert_eq!(
            doc.name_computes.load(Ordering::SeqCst),
            0,
            "nothing is computed inside the cycle"
        );
        doc.edit_end();
        assert_eq!(
            doc.name_computes.load(Ordering::SeqCst),
            1,
            "one computation at the end of the cycle"
        );
        let rows = session()
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.contains("track_names") && r.contains(&id))
            .count();
        assert_eq!(rows, 1, "one row for the one change");
        // a host with no edit cycle gets the names at once
        doc.names_touched();
        assert_eq!(doc.name_computes.load(Ordering::SeqCst), 2);
    }

    /// The events of the page log that are selection messages, in order.
    fn selection_events(doc: &Arc<DocShared>) -> Vec<Value> {
        doc.page.log.poll(0, std::time::Duration::from_millis(1))["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "plugin-selection")
            .cloned()
            .collect()
    }

    fn two_track_doc() -> (Arc<DocShared>, Arc<SourceState>, Arc<SourceState>) {
        let doc = DocShared::new();
        for (id, name, order) in [(7u64, "Kick", 0), (8, "Snare", 1)] {
            doc.sequences.lock().unwrap().insert(
                id,
                SeqInfo {
                    name: Some(name.into()),
                    order: Some(order),
                    colour: None,
                },
            );
        }
        let k = named_source(&doc, 0, "kick", 7, 1);
        let s = named_source(&doc, 1, "snare", 8, 2);
        (doc, k, s)
    }

    fn wait_gate() {
        std::thread::sleep(std::time::Duration::from_millis(selection::PUSH_GAP_MS * 3));
    }

    #[test]
    fn a_selection_of_the_host_reaches_the_page_once_per_change_and_a_region_ref_is_read_only_when_it_is_live() {
        let (doc, _k, _s) = two_track_doc();
        assert_eq!(selection_events(&doc).len(), 0, "the host said nothing yet");
        let raw = selection::RawSel {
            sequences: vec![8],
            range: Some((1.25, 0.5)),
            ..selection::RawSel::default()
        };
        let p = doc.selection_set(raw.clone());
        assert_eq!(p["tracks"], json!(["snare"]));
        assert_eq!(
            p["ranges"],
            json!([{"t0": 1.25, "t1": 1.75}]),
            "the range goes to the page as it is, in song time"
        );
        assert_eq!(selection_events(&doc).len(), 1);
        doc.selection_set(raw);
        assert_eq!(
            selection_events(&doc).len(),
            1,
            "the same selection twice sends one event"
        );
        wait_gate();
        // the kick and the snare are hidden: one more event with the two keys; an unknown sequence in the list changes nothing
        doc.selection_hide(vec![7, 8, 99]);
        let evs = selection_events(&doc);
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[1]["payload"]["hidden"], json!(["kick", "snare"]));
        assert_eq!(evs[1]["payload"]["n"], json!(2));
        doc.selection_hide(vec![7, 8]);
        assert_eq!(
            selection_events(&doc).len(),
            2,
            "the same hide list twice sends one event"
        );
        // a region that left the document: its ref is not in the live set, so it is not read
        assert!(doc.live_regions.lock().unwrap().is_empty());
        // the pull of a page that opened later sees the same state
        let now = doc.selection_now();
        assert_eq!(
            (now["n"].clone(), now["hidden"].clone()),
            (json!(2), json!(["kick", "snare"]))
        );
        // a rename or a region change that moves no selection sends nothing
        doc.names_touched();
        assert_eq!(selection_events(&doc).len(), 2);
    }

    fn reload_events(doc: &Arc<DocShared>) -> usize {
        doc.page.log.poll(0, std::time::Duration::from_millis(1))["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "plugin-reload")
            .count()
    }

    /// #795: three sources on three DAW tracks with the places `places` (sequence ids 7, 8, 9; tracks "k", "s", "t"; the DAW track
    /// names are the track names, so no display name changes).
    fn order_doc(places: [i32; 3]) -> (Arc<DocShared>, Vec<Arc<SourceState>>) {
        let doc = DocShared::new();
        for (i, (id, name)) in [(7u64, "k"), (8, "s"), (9, "t")].into_iter().enumerate() {
            doc.sequences.lock().unwrap().insert(
                id,
                SeqInfo {
                    name: Some(name.into()),
                    order: Some(places[i]),
                    colour: None,
                },
            );
        }
        // the document holds its sources weakly: the caller keeps them
        let sources = [(7u64, "k"), (8, "s"), (9, "t")]
            .into_iter()
            .enumerate()
            .map(|(i, (id, t))| named_source(&doc, i, t, id, 1))
            .collect();
        (doc, sources)
    }

    #[test]
    fn the_daw_track_order_gives_the_page_order_and_a_move_of_a_daw_track_tells_the_page_once_with_no_round() {
        // rule 1 and 5 of #795: places 2, 0, 1 give the page order s, t, k
        let (doc, _sources) = order_doc([2, 0, 1]);
        assert_eq!(doc.daw_order_list(), ["s", "t", "k"]);
        assert_eq!(doc.daw_order()["k"], 2);
        doc.names_touched(); // the first list: no move, the page reads it with its first tracks_get
        assert_eq!(reload_events(&doc), 0);
        // the host moves its tracks: places 1, 2, 0 (an updateRegionSequenceProperties of each sequence)
        for (id, place) in [(7u64, 1), (8, 2), (9, 0)] {
            doc.sequences.lock().unwrap().get_mut(&id).unwrap().order = Some(place);
        }
        doc.names_touched();
        assert_eq!(doc.daw_order_list(), ["t", "k", "s"]);
        assert_eq!(reload_events(&doc), 1, "the page is told once");
        doc.names_touched();
        assert_eq!(reload_events(&doc), 1, "the same order again tells nothing");
        assert_eq!(
            doc.role_touches.load(Ordering::SeqCst),
            0,
            "no source counts as changed: no round"
        );
    }

    #[test]
    fn a_host_that_gives_no_order_gives_no_daw_order_and_no_reload() {
        // rule 3 of #795: orderIndex i32::MAX (none given) and a struct too short (None)
        let (doc, _sources) = order_doc([i32::MAX, i32::MAX, i32::MAX]);
        assert!(doc.daw_order().is_empty());
        assert!(doc.daw_order_list().is_empty());
        doc.sequences.lock().unwrap().get_mut(&8).unwrap().order = None;
        doc.names_touched();
        assert_eq!(reload_events(&doc), 0);
    }

    /// #1012: another tempo map of the host tells the page, also with no change of the rows; the same map tells nothing.
    #[test]
    fn a_new_tempo_map_of_the_host_is_told_to_the_page_once() {
        let (doc, _k, _s) = two_track_doc();
        let told = || {
            doc.page.log.poll(0, std::time::Duration::from_millis(1))["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["event"] == "plugin-tempo")
                .count()
        };
        let set = |bpm: f64| {
            doc.musical.lock().unwrap().tempo = Some(tempo_ara::Converted {
                map: drumspike_core::tempo::TempoMap {
                    bpm,
                    ..Default::default()
                },
                notes: Vec::new(),
                q0: 0.0,
            });
            doc.announce_tempo();
        };
        let before = told();
        set(91.0);
        assert_eq!(told(), before + 1, "a new map");
        doc.announce_tempo();
        set(91.0);
        assert_eq!(told(), before + 1, "the same map");
        set(92.0);
        assert_eq!(told(), before + 2, "another map");
    }

    fn region_events(doc: &Arc<DocShared>) -> Vec<Value> {
        doc.page.log.poll(0, std::time::Duration::from_millis(1))["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "plugin-regions")
            .cloned()
            .collect()
    }

    #[test]
    fn a_burst_of_region_changes_sends_few_rows_and_the_last_state_always_arrives() {
        let (doc, _k, s) = two_track_doc();
        // a host without an edit cycle changes a region 500 times in a tight loop: the rows are built once for each change, the page gets few messages
        let started = std::time::Instant::now();
        for i in 0..500 {
            s.regions.lock().unwrap()[0].rec.start_play = 10.0 + f64::from(i);
            doc.rows_changed();
        }
        wait_gate();
        // the gate sends at most one message per push gap: the bound follows the time from the first change to the end of
        // the wait (a busy machine makes the loop slower, so more gaps pass): one for each gap that began, the first and the last
        let windows = started
            .elapsed()
            .as_millis()
            .div_ceil(u128::from(selection::PUSH_GAP_MS))
            + 2;
        let evs = region_events(&doc);
        assert!(
            evs.len() as u128 <= windows.min(50),
            "{} messages for 500 changes in {windows} push windows",
            evs.len()
        );
        assert_eq!(
            doc.rows_pushes.load(Ordering::SeqCst),
            500,
            "every change was offered to the gate once"
        );
        let last = evs.last().unwrap();
        assert_eq!(last["payload"]["gen"], json!(500), "the last state arrives");
        assert_eq!(last["payload"]["doc"], json!(doc.id()));
        let clips = last["payload"]["rows"][1]["clips"].as_array().unwrap();
        assert!(
            clips.iter().any(|c| c["s"].as_f64() == Some(10.0 + 499.0)),
            "and it is the newest rows: {clips:?}"
        );
    }

    #[test]
    fn two_threads_that_report_a_change_in_either_order_leave_the_newest_rows_with_the_highest_number() {
        // the main thread and the worker both call rows_changed: whatever the order, the page ends with the rows of the state now, and the numbers never
        // go back (the rows are built, compared and numbered under one lock)
        for main_first in [true, false] {
            let (doc, _k, s) = two_track_doc();
            let work = |d: Arc<DocShared>, s: Arc<SourceState>, base: f64| {
                std::thread::spawn(move || {
                    for i in 0..100 {
                        s.regions.lock().unwrap()[0].rec.start_play = base + f64::from(i);
                        d.rows_changed();
                    }
                })
            };
            let (a, b) = if main_first {
                (
                    work(doc.clone(), s.clone(), 1000.0),
                    work(doc.clone(), s.clone(), 2000.0),
                )
            } else {
                let b = work(doc.clone(), s.clone(), 2000.0);
                (work(doc.clone(), s.clone(), 1000.0), b)
            };
            a.join().unwrap();
            b.join().unwrap();
            doc.rows_changed(); // the last change has been reported: the state now
            wait_gate();
            let evs = region_events(&doc);
            let last = evs.last().unwrap();
            assert_eq!(
                last["payload"]["rows"],
                doc.rows_now()["rows"],
                "main first: {main_first}: the page shows the rows of the state now"
            );
            let gens: Vec<u64> = evs.iter().map(|e| e["payload"]["gen"].as_u64().unwrap()).collect();
            assert!(gens.windows(2).all(|w| w[0] < w[1]), "the numbers only go up: {gens:?}");
        }
    }

    #[test]
    fn a_new_document_starts_its_counter_again_and_names_itself() {
        let (d1, _k, _s) = two_track_doc();
        let (d2, _k2, _s2) = two_track_doc();
        d1.rows_changed();
        d2.rows_changed();
        assert_eq!(
            d1.rows_now()["gen"],
            d2.rows_now()["gen"],
            "both count from the same start"
        );
        assert_ne!(
            d1.rows_now()["doc"],
            d2.rows_now()["doc"],
            "the page tells them apart by the id of the document"
        );
    }

    #[test]
    fn a_burst_of_ranges_sends_few_messages_and_the_newest_state_always_comes() {
        let (doc, _k, _s) = two_track_doc();
        for i in 0..200 {
            doc.selection_set(selection::RawSel {
                sequences: vec![8],
                range: Some((1.0 + f64::from(i) * 0.002, 0.25)),
                ..selection::RawSel::default()
            });
        }
        wait_gate();
        let evs = selection_events(&doc);
        assert!(evs.len() <= 6, "{} messages for 200 changes", evs.len());
        let last = evs.last().unwrap();
        assert_eq!(
            last["payload"]["n"],
            json!(200),
            "the last state is the one that arrived last"
        );
        let t0 = last["payload"]["ranges"][0]["t0"].as_f64().unwrap();
        assert!((t0 - (1.0 + 199.0 * 0.002)).abs() < 1e-9, "{t0}");
    }

    #[test]
    fn a_callback_and_the_end_of_a_round_in_either_order_leave_the_newest_payload() {
        // the state of the host's view changes in one order or the other against a change of the regions; the payload that
        // the page has last is always the one of the state now (the compare and the number are under one lock)
        for host_first in [true, false] {
            let (doc, _k, s) = two_track_doc();
            let raw = selection::RawSel {
                sequences: vec![8],
                range: Some((1.25, 0.5)),
                ..selection::RawSel::default()
            };
            let move_regions = |s: &Arc<SourceState>| {
                s.regions.lock().unwrap()[1].rec.start_mod = 0.5;
                doc.selection_changed();
            };
            if host_first {
                doc.selection_set(raw.clone());
                move_regions(&s);
            } else {
                move_regions(&s);
                doc.selection_set(raw.clone());
            }
            let fresh = doc.selection_step(|_, _, _| {});
            assert_eq!(fresh.1, None, "nothing is newer than what the page has");
            assert_eq!(
                fresh.0["ranges"],
                json!([{"t0": 1.25, "t1": 1.75}]),
                "host first: {host_first}"
            );
            assert_eq!(doc.view_pushed.lock().unwrap().as_ref(), Some(&fresh.0));
        }
        // two threads, one for the host and one for the worker, never leave an older payload in place
        let (doc, _k, s) = two_track_doc();
        let (d1, d2, s2) = (doc.clone(), doc.clone(), s.clone());
        let a = std::thread::spawn(move || {
            for i in 0..300 {
                d1.selection_set(selection::RawSel {
                    sequences: vec![8],
                    range: Some((1.0 + f64::from(i % 7) * 0.1, 0.2)),
                    ..selection::RawSel::default()
                });
            }
        });
        let b = std::thread::spawn(move || {
            for i in 0..300 {
                s2.regions.lock().unwrap()[1].rec.start_mod = f64::from(i % 5) * 0.1;
                d2.selection_changed();
            }
        });
        a.join().unwrap();
        b.join().unwrap();
        let fresh = doc.selection_step(|_, _, _| {});
        assert_eq!(
            fresh.1, None,
            "the last payload the page got is the one of the state now"
        );
    }

    #[test]
    fn five_hundred_regions_in_one_edit_cycle_compute_the_selection_once() {
        let (doc, k, _s) = two_track_doc();
        let before = doc.selection_computes.load(Ordering::SeqCst);
        doc.edit_begin();
        for i in 0..500 {
            k.regions.lock().unwrap().push(RegionSlot {
                id: 100 + i,
                rec: service::RegionRec {
                    start_mod: 0.0,
                    dur_mod: 1.0,
                    start_play: i as f64,
                },
                sequence: 7,
                name: None,
            });
            doc.names_touched();
        }
        assert_eq!(
            doc.selection_computes.load(Ordering::SeqCst),
            before,
            "nothing inside the cycle"
        );
        doc.edit_end();
        assert_eq!(
            doc.selection_computes.load(Ordering::SeqCst),
            before + 1,
            "one computation at the end of the cycle"
        );
        // a call of the host computes once, not once for the facts, once for the state and once for the answer
        let before = doc.selection_computes.load(Ordering::SeqCst);
        doc.selection_set(selection::RawSel {
            sequences: vec![7],
            ..selection::RawSel::default()
        });
        assert_eq!(doc.selection_computes.load(Ordering::SeqCst), before + 1);
    }

    #[test]
    fn a_region_whose_sequence_is_destroyed_falls_back_to_its_own_name() {
        let doc = DocShared::new();
        doc.sequences.lock().unwrap().insert(
            3,
            SeqInfo {
                name: Some("Snare".into()),
                order: Some(0),
                colour: None,
            },
        );
        let _src = named_source(&doc, 0, "t0", 3, 1);
        assert_eq!(doc.display_names()["t0"], "Snare");
        doc.sequences.lock().unwrap().remove(&3);
        assert_eq!(
            doc.display_names()["t0"],
            "take 0",
            "no sequence any more: the name of the region"
        );
        // a ref of a sequence that never existed finds nothing, too
        _src.regions.lock().unwrap()[0].sequence = 999;
        assert_eq!(doc.display_names()["t0"], "take 0");
    }

    #[test]
    fn the_role_label_of_a_source_is_the_clip_name_when_the_daw_track_name_gives_no_role() {
        // #772: LUNA calls both tracks "Drums"; the clip says what the file is
        let doc = DocShared::new();
        doc.sequences.lock().unwrap().insert(
            3,
            SeqInfo {
                name: Some("Drums".into()),
                order: Some(0),
                colour: None,
            },
        );
        let src = named_source(&doc, 0, "t0", 3, 1);
        let label = |s: &Arc<SourceState>| s.label_in(&doc.sequences.lock().unwrap().clone());
        assert_eq!(
            label(&src).as_deref(),
            Some("Drums"),
            "the clip name 'take 0' gives no role"
        );
        src.regions.lock().unwrap()[0].name = Some("Kick In".into());
        assert_eq!(label(&src).as_deref(), Some("Kick In"));
        assert_eq!(src.snapshot().label_role(), Some("kick"));
        // a second clip with another role: the DAW name stays
        src.regions.lock().unwrap().push(RegionSlot {
            id: 99,
            rec: service::RegionRec {
                start_mod: 0.0,
                dur_mod: 1.0,
                start_play: 5.0,
            },
            sequence: 3,
            name: Some("Snare Top".into()),
        });
        assert_eq!(label(&src).as_deref(), Some("Drums"));
        // the DAW track name gives a role: it wins
        doc.sequences.lock().unwrap().get_mut(&3).unwrap().name = Some("Snare".into());
        src.regions.lock().unwrap().truncate(1);
        assert_eq!(label(&src).as_deref(), Some("Snare"));
        assert_eq!(doc.daw_names().len(), 0);
    }

    /// A sequence named `name` with one source `t0` on it that a round waits for (a touch is really made).
    fn rename_setup(name: &str) -> (Arc<DocShared>, Arc<SourceState>) {
        let doc = DocShared::new();
        doc.sequences.lock().unwrap().insert(
            1,
            SeqInfo {
                name: Some(name.into()),
                order: Some(0),
                colour: None,
            },
        );
        let src = named_source(&doc, 0, "t0", 1, 1);
        src.regions.lock().unwrap()[0].name = None;
        src.requested.store(true, Ordering::SeqCst);
        (doc, src)
    }

    fn rename(doc: &Arc<DocShared>, name: &str) {
        doc.sequences.lock().unwrap().get_mut(&1).unwrap().name = Some(name.into());
    }

    #[test]
    fn a_rename_storm_marks_a_source_for_a_new_role_once() {
        let (doc, src) = rename_setup("Mystery");
        let sent = std::cell::Cell::new(0usize);
        let deliver = |_: &Arc<SourceState>| sent.set(sent.get() + 1);
        for i in 0..200 {
            rename(&doc, if i % 2 == 0 { "Snare" } else { "Kick" });
            doc.touch_role_changes_with(&deliver);
        }
        assert_eq!(
            sent.get(),
            1,
            "200 renames, one touch sent: one round after the settle time"
        );
        assert_eq!(doc.role_touches.load(Ordering::SeqCst), 1);
        // a round took its snapshot (it saw the last name, Kick): the same role marks nothing
        let _ = src.snapshot();
        doc.touch_role_changes_with(&deliver);
        assert_eq!(sent.get(), 1);
        rename(&doc, "Hi-Hat");
        doc.touch_role_changes_with(&deliver);
        assert_eq!(sent.get(), 2, "a new role after the snapshot is marked again");
    }

    #[test]
    fn a_rename_between_the_clear_and_the_read_of_a_snapshot_is_not_swallowed() {
        let (doc, src) = rename_setup("Mystery");
        let sent = std::cell::Cell::new(0usize);
        let deliver = |_: &Arc<SourceState>| sent.set(sent.get() + 1);
        rename(&doc, "Snare");
        doc.touch_role_changes_with(&deliver);
        assert_eq!(sent.get(), 1);
        assert!(src.role_touch_pending.load(Ordering::SeqCst));
        // the worker takes the snapshot: the mark is cleared first, then the name is read
        let snap = src.snapshot();
        assert!(
            !src.role_touch_pending.load(Ordering::SeqCst),
            "the snapshot cleared the mark"
        );
        assert_eq!(snap.label.as_deref(), Some("Snare"));
        // a rename right after the clear (the main thread ran between the two steps): the mark is free, the
        // new name is touched, and the next snapshot has it
        rename(&doc, "Hi-Hat");
        doc.touch_role_changes_with(&deliver);
        assert_eq!(sent.get(), 2, "the rename is touched, not swallowed");
        assert_eq!(src.snapshot().label.as_deref(), Some("Hi-Hat"));
    }

    #[test]
    fn a_touch_that_sends_nothing_leaves_no_mark_behind() {
        let (doc, src) = rename_setup("Mystery");
        src.requested.store(false, Ordering::SeqCst); // no round waits for this source
        let sent = std::cell::Cell::new(0usize);
        let deliver = |_: &Arc<SourceState>| sent.set(sent.get() + 1);
        rename(&doc, "Snare");
        doc.touch_role_changes_with(&deliver);
        assert_eq!(sent.get(), 0);
        assert!(
            !src.role_touch_pending.load(Ordering::SeqCst),
            "nothing was sent: no mark"
        );
        // a round waits now: the next name is touched
        src.requested.store(true, Ordering::SeqCst);
        rename(&doc, "Kick");
        doc.touch_role_changes_with(&deliver);
        assert_eq!(sent.get(), 1, "the later rename is not swallowed");
    }

    #[test]
    fn the_name_fields_of_a_short_struct_are_not_read_and_a_bad_name_is_cleaned() {
        unsafe {
            // a struct that ends before the name: no name, no order, and no read past its size
            let mut seq: ARARegionSequenceProperties = std::mem::zeroed();
            seq.structSize = std::mem::offset_of!(ARARegionSequenceProperties, name);
            seq.name = 0xdead as *const c_char; // never read
            seq.orderIndex = 9;
            assert_eq!(sequence_name(&seq), None);
            assert_eq!(sequence_order(&seq), None, "an unknown order, not 0");
            let mut reg: ARAPlaybackRegionProperties = std::mem::zeroed();
            reg.structSize = std::mem::offset_of!(ARAPlaybackRegionProperties, regionSequenceRef);
            reg.name = 0xdead as *const c_char;
            assert_eq!(region_labels(&reg), (0, None));
            // a name with invalid UTF-8 is copied with the replacement character, and NULL is no name
            let bad = std::ffi::CString::new(vec![b'K', 0xff, b'i']).unwrap();
            let mut full: ARARegionSequenceProperties = std::mem::zeroed();
            full.structSize = std::mem::size_of::<ARARegionSequenceProperties>();
            full.name = bad.as_ptr();
            full.orderIndex = 4;
            assert_eq!(sequence_name(&full).as_deref(), Some("K\u{fffd}i"));
            assert_eq!(sequence_order(&full), Some(4));
            full.name = std::ptr::null();
            assert_eq!(sequence_name(&full), None);
            assert_eq!(sequence_name(std::ptr::null()), None);
        }
    }

    #[test]
    fn audio_that_changed_while_the_session_was_closed_is_known_by_the_sample_count() {
        assert!(audio_changed(96_000, 48_000), "another length: the audio changed");
        assert!(!audio_changed(96_000, 96_000));
        assert!(
            !audio_changed(0, 96_000),
            "an archive of an earlier plugin stores no count"
        );
        assert!(!audio_changed(96_000, 0), "the host gave no count");
    }

    #[test]
    fn a_region_change_bumps_the_region_counter_and_a_role_touch_from_a_name_does_not() {
        let (doc, src) = rename_setup("Mystery");
        let before = doc.region_gen.load(Ordering::SeqCst);
        rename(&doc, "Snare");
        doc.touch_role_changes_with(&|_| {});
        assert_eq!(doc.region_gen.load(Ordering::SeqCst), before, "a name moves no region");
        src.requested.store(false, Ordering::SeqCst);
        touch(&src);
        assert_eq!(
            doc.region_gen.load(Ordering::SeqCst),
            before + 1,
            "a region change does, also for a source nobody waits for"
        );
    }

    #[test]
    fn a_source_past_its_deadline_does_not_make_the_worker_spin() {
        let doc = DocShared::new();
        let late = bare_source(&doc, 0);
        let reading = bare_source(&doc, 1);
        let now = std::time::Instant::now();
        *late.requested_at.lock().unwrap() = now.checked_sub(std::time::Duration::from_secs(40));
        *reading.requested_at.lock().unwrap() = Some(now);
        assert_eq!(
            deadline_left(&late),
            Some(std::time::Duration::ZERO),
            "past its deadline"
        );
        let wait = wait_left(&[late.clone(), reading.clone()]).expect("the other source still waits");
        assert!(
            !wait.is_zero() && wait <= std::time::Duration::from_secs(30),
            "{wait:?}"
        );
        // the document is not ready while the other source reads; with only the late one it is
        let st = WorkerState {
            requested: vec![late.clone(), reading],
            ..WorkerState::default()
        };
        assert!(ready_documents(&st).is_empty());
        assert_eq!(wait_left(std::slice::from_ref(&late)), None, "nothing to wait for");
        let st = WorkerState {
            requested: vec![late],
            ..WorkerState::default()
        };
        assert_eq!(ready_documents(&st).len(), 1);
        release_id(&doc.id());
    }

    #[test]
    fn a_second_init_gets_a_worker_when_the_first_has_ended() {
        let s = session();
        start_worker(s);
        assert!(WORKER_RUNNING.load(Ordering::SeqCst));
        assert!(send(s, Msg::Quit));
        let t0 = std::time::Instant::now();
        while WORKER_RUNNING.load(Ordering::SeqCst) && t0.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!WORKER_RUNNING.load(Ordering::SeqCst), "the worker ended on Quit");
        // the sender is still there with a dead receiver: the new init must not trust it
        start_worker(s);
        assert!(WORKER_RUNNING.load(Ordering::SeqCst));
        assert!(send(s, Msg::Quit));
    }

    /// Held by every test that calls `p_process` (it sets process-global flags).
    static EVIDENCE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn the_selection_rows_are_rate_limited() {
        let last = AtomicU64::new(UNSET);
        assert!(rate_gate(&last, 0, 1000), "the first call writes a row");
        assert!(!rate_gate(&last, 10, 1000));
        assert!(!rate_gate(&last, 999, 1000));
        assert!(rate_gate(&last, 1000, 1000), "one row a second");
        assert!(!rate_gate(&last, 1500, 1000));
        assert!(rate_gate(&last, 2600, 1000));
    }

    #[test]
    fn the_newest_row_of_a_burst_is_not_lost() {
        let rows = RateRows::new();
        assert_eq!(rows.offer("a".into(), 0, 1000).as_deref(), Some("a"));
        assert_eq!(rows.offer("b".into(), 100, 1000), None);
        assert_eq!(rows.offer("c".into(), 200, 1000), None, "held back");
        assert_eq!(rows.flush(500, 1000), None, "the second is not over");
        assert_eq!(
            rows.flush(1000, 1000).as_deref(),
            Some("c"),
            "the newest one is written when it is"
        );
        assert_eq!(rows.flush(3000, 1000), None, "nothing waits any more");
        assert_eq!(rows.offer("d".into(), 3100, 1000).as_deref(), Some("d"));
    }

    #[test]
    fn without_a_report_file_the_rows_are_a_small_ring() {
        // on a list of its own: a flood of the shared list of the process would push out the
        // rows that other tests of this run are about to read
        let mut rows = Vec::new();
        for i in 0..(RING_ROWS * 2) {
            ring_push(&mut rows, format!("{{\"event\":\"ring_test\",\"i\":{i}}}"), true);
        }
        assert_eq!(rows.len(), RING_ROWS);
        assert!(
            rows[0].contains(&format!("\"i\":{RING_ROWS}}}")),
            "the oldest rows went"
        );
        let mut all = Vec::new();
        for i in 0..(RING_ROWS * 2) {
            ring_push(&mut all, i.to_string(), false);
        }
        assert_eq!(all.len(), RING_ROWS * 2, "with a report file every row stays");
    }

    #[test]
    fn a_round_for_a_cancelled_read_is_not_forced() {
        let doc = DocShared::new();
        let cancelled = bare_source(&doc, 0);
        cancelled.failed.store(true, Ordering::SeqCst);
        assert!(
            !round_forced(std::slice::from_ref(&cancelled)),
            "no new audio: no forced round"
        );
        assert!(!round_forced(&[]));
        *cancelled.wav.lock().unwrap() = Some(PathBuf::from("x.wav"));
        assert!(round_forced(&[cancelled]), "a source with audio forces the round");
    }

    #[test]
    fn a_source_queued_by_its_read_and_then_restored_leaves_the_queue() {
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        let mut st = WorkerState::default();
        assert!(!session().absorb(Msg::Reading(src.clone()), &mut st));
        assert_eq!(st.requested.len(), 1, "the read queued it");
        // the restore gives it its result (what restore_objects does)
        src.has_events.store(true, Ordering::SeqCst);
        drop_done(&mut st, &doc);
        assert!(
            st.requested.is_empty(),
            "a restored source with a result is not analysed"
        );
        // its read ends later: still not queued
        assert!(!session().absorb(Msg::Ready(src.clone()), &mut st));
        assert!(st.requested.is_empty());
    }

    /// A source as a restore leaves it: a track with hits, its audio not read yet.
    fn restored_source(doc: &Arc<DocShared>, hash: Option<u64>, count: i64) -> Arc<SourceState> {
        let src = bare_source(doc, 0);
        src.requested.store(false, Ordering::SeqCst);
        src.has_events.store(true, Ordering::SeqCst);
        src.repair.store(true, Ordering::SeqCst);
        *src.restored_hash.lock().unwrap() = hash;
        src.restored_count.store(count, Ordering::SeqCst);
        src
    }

    #[test]
    fn the_verdict_on_the_audio_of_a_restored_source_never_guesses_for_an_unknown_content() {
        let doc = DocShared::new();
        let read = |src: &Arc<SourceState>, hash: u64, count: i64| {
            *src.content_hash.lock().unwrap() = Some(hash);
            src.props.lock().unwrap().sample_count = count;
        };
        let a = restored_source(&doc, Some(7), 1000);
        read(&a, 7, 2000);
        assert_eq!(a.audio_verdict(), Verdict::Same, "the hash decides when both are known");
        read(&a, 8, 1000);
        assert_eq!(a.audio_verdict(), Verdict::Differs);
        let b = restored_source(&doc, None, 1000);
        read(&b, 8, 1000);
        assert_eq!(
            b.audio_verdict(),
            Verdict::Same,
            "no hash: the same count is the same audio"
        );
        read(&b, 8, 2000);
        assert_eq!(
            b.audio_verdict(),
            Verdict::Differs,
            "no hash: another count is other audio"
        );
        let c = restored_source(&doc, None, 0);
        read(&c, 8, 1000);
        assert_eq!(
            c.audio_verdict(),
            Verdict::Unknown,
            "no hash and no count: nobody compared it"
        );
        let mut st = WorkerState::default();
        assert!(!session().absorb(Msg::Ready(c.clone()), &mut st));
        assert!(c.stale.load(Ordering::SeqCst) && !c.repair.load(Ordering::SeqCst));
        assert_eq!(st.requested.len(), 1, "one round analyses it");
    }

    #[test]
    fn the_repair_counts_the_wait_and_the_busy_state_apart_with_a_limit_and_one_row() {
        // #586: a busy service gives up after about 10 s with ONE row; the wait for the restore has its own count
        use std::sync::atomic::AtomicU32;
        let (wait, busy) = (AtomicU32::new(0), AtomicU32::new(0));
        let mut again = 0;
        let mut rows = 0;
        for _ in 0..1000 {
            match repair_plan(Repair::Busy, &wait, &busy) {
                RepairPlan::Again => again += 1,
                RepairPlan::GiveUp(why) => {
                    assert_eq!(why, "busy");
                    rows += 1;
                }
                RepairPlan::Nothing => {}
            }
        }
        assert_eq!(again, REPAIR_BUSY_TRIES, "bounded: 100 tries of 100 ms are about 10 s");
        assert_eq!(rows, 1, "one row when it gives up, not one per later read");
        assert_eq!(wait.load(Ordering::SeqCst), 0, "the busy tries did not use up the wait");
        // the wait for the restore still has its whole time, and its own row
        assert_eq!(repair_plan(Repair::Wait, &wait, &busy), RepairPlan::Again);
        for _ in 1..REPAIR_WAIT_TRIES {
            assert_eq!(repair_plan(Repair::Wait, &wait, &busy), RepairPlan::Again);
        }
        assert_eq!(repair_plan(Repair::Wait, &wait, &busy), RepairPlan::GiveUp("wait"));
        assert_eq!(repair_plan(Repair::Wait, &wait, &busy), RepairPlan::Nothing);
        // the other way round: many waits leave the busy count alone
        let (wait, busy) = (AtomicU32::new(0), AtomicU32::new(0));
        for _ in 0..50 {
            repair_plan(Repair::Wait, &wait, &busy);
        }
        assert_eq!(repair_plan(Repair::Busy, &wait, &busy), RepairPlan::Again);
        assert_eq!(busy.load(Ordering::SeqCst), 1);
        // a result that is final plans nothing
        for r in [Repair::Done, Repair::Stop, Repair::Skip, Repair::Stale] {
            assert_eq!(repair_plan(r, &wait, &busy), RepairPlan::Nothing);
        }
    }

    #[test]
    fn a_repair_that_gave_up_on_a_busy_service_makes_one_late_try_per_trigger_and_never_loops() {
        // #605: the repair gives up after the busy limit (one row). The late try then runs once per trigger
        // (`late_repair`: the end of a round, the end of the wait for a job of the page), is busy again at most one more
        // row, and brings the track online when the service is free. The fault run: `DS_ARA_RESTORE_FAULT=no-late-try`
        // fails this test with "no late try after the trigger".
        let (_cache, svc, snap) = service::tests::changed_restored_track("late-try");
        let doc = DocShared::new();
        *doc.lock_svc() = svc;
        let src = restored_source(&doc, Some(7), 1000);
        *src.content_hash.lock().unwrap() = Some(7);
        *src.wav.lock().unwrap() = Some(snap.wav.clone());
        doc.members.lock().unwrap().push(Arc::downgrade(&src));
        let rows = |ev: &str| -> usize {
            let id = doc.id();
            session()
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.contains(ev) && r.contains(&id))
                .count()
        };
        let calls = || service::busy_test::CALLS.with(|c| c.get());
        service::busy_test::reset(u32::MAX);
        // nothing is owed before the give-up: a trigger costs no call
        session().late_repair(&doc);
        assert_eq!(calls(), 0, "a trigger before the give-up costs no call");
        // the count stands at the limit (as after 100 busy tries), so this ONE call gives up. No loop over
        // `repair_and_retry`: every `RepairPlan::Again` would start a `defer_msg` thread that sends `Msg::Ready` to the
        // live worker of the process, where the thread-local busy seam does not apply. This call sends none.
        src.repair_busy.store(REPAIR_BUSY_TRIES, Ordering::SeqCst);
        session().repair_and_retry(&src); // the try that reaches the limit: ONE row
        assert_eq!(rows("\"gave up\""), 1);
        assert!(src.repair_late.load(Ordering::SeqCst), "the give-up owes one late try");
        // a later read of the audio finds the service busy again: still one row, the late try stays owed
        session().repair_and_retry(&src);
        assert_eq!(rows("\"gave up\""), 1);
        let before = calls();
        // trigger 1: ONE try, busy again: at most one more row, still owed
        session().late_repair(&doc);
        assert!(calls() > before, "no late try after the trigger");
        assert_eq!(calls(), before + 1, "one try per trigger, no sleep");
        assert_eq!(service::busy_test::SLEEPS.with(|c| c.get()), 0);
        assert_eq!(rows("\"gave up\""), 2, "the late try wrote the one more row");
        assert!(src.repair_late.load(Ordering::SeqCst) && src.repair.load(Ordering::SeqCst));
        // trigger 2: ONE more try, no third row
        session().late_repair(&doc);
        assert_eq!(calls(), before + 2);
        assert_eq!(rows("\"gave up\""), 2, "at most one more row");
        // no trigger, no call: nothing polls
        assert_eq!(calls(), before + 2);
        // the service is free: the next trigger repairs the track and owes nothing
        service::busy_test::reset(0);
        session().late_repair(&doc);
        assert!(
            !src.repair.load(Ordering::SeqCst),
            "the late try brought the track online: no late try after the trigger"
        );
        assert!(!src.repair_late.load(Ordering::SeqCst));
        assert_eq!(rows("track_repair_late"), 1);
        assert_eq!(rows("\"event\":\"track_repair\""), 1);
        // an online track costs nothing at the next trigger
        let after = calls();
        session().late_repair(&doc);
        assert_eq!(calls(), after, "a repaired track makes no call");
    }

    #[test]
    fn the_mark_stays_until_the_track_answers_ok_and_a_read_before_the_restore_waits() {
        // S2: the audio is read before the service has the track (no restore has reached it): nothing is cleared
        let doc = DocShared::new();
        let src = restored_source(&doc, Some(7), 1000);
        *src.content_hash.lock().unwrap() = Some(7);
        assert_eq!(session().repair_restored(&src), Repair::Wait, "no audio file yet");
        *src.wav.lock().unwrap() = Some(std::env::temp_dir().join("drumspike-ara-no-such.wav"));
        assert_eq!(
            session().repair_restored(&src),
            Repair::Wait,
            "no track in the project yet"
        );
        assert!(src.repair.load(Ordering::SeqCst), "the mark is kept for the retry");
        // a source with no mark is left alone
        src.repair.store(false, Ordering::SeqCst);
        assert_eq!(session().repair_restored(&src), Repair::Skip);
    }

    #[test]
    fn an_archive_taken_while_new_samples_wait_for_their_round_carries_no_hash_and_restores_as_one_round() {
        // S6: content update, read commit (the new hash is there), archive before the round ended
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        src.has_events.store(true, Ordering::SeqCst);
        *src.content_hash.lock().unwrap() = Some(9);
        assert_eq!(
            archive_marks(&src),
            (false, format!("{:016x}", 9u64)),
            "a settled source stores its hash"
        );
        src.reanalyse.store(true, Ordering::SeqCst);
        let (stale, hash) = archive_marks(&src);
        assert!(stale && hash.is_empty(), "the hits are of the old audio");
        // the restore of that archive: stale, no hash: one round when the audio is read
        let back = restored_source(&doc, None, 0);
        back.stale.store(stale, Ordering::SeqCst);
        back.analysis_failed.store(stale, Ordering::SeqCst);
        *back.content_hash.lock().unwrap() = Some(9);
        let mut st = WorkerState::default();
        assert!(!session().absorb(Msg::Ready(back.clone()), &mut st));
        assert_eq!(st.requested.len(), 1);
        assert!(needs_analysis(&back));
    }

    #[test]
    fn a_restored_stale_source_is_analysed_again_when_its_audio_is_read() {
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        src.requested.store(false, Ordering::SeqCst);
        // what a restore of a stale track sets
        src.has_events.store(true, Ordering::SeqCst);
        src.stale.store(true, Ordering::SeqCst);
        src.analysis_failed.store(true, Ordering::SeqCst);
        let mut st = WorkerState::default();
        assert!(!session().absorb(Msg::Ready(src.clone()), &mut st));
        assert_eq!(st.requested.len(), 1, "no request needed");
        assert!(needs_analysis(&src));
    }

    #[test]
    fn new_samples_make_a_source_with_a_result_need_a_round_until_it_is_done() {
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        src.has_events.store(true, Ordering::SeqCst);
        assert!(!needs_analysis(&src));
        src.reanalyse.store(true, Ordering::SeqCst);
        assert!(needs_analysis(&src), "the content update marked it");
        let mut st = WorkerState::default();
        assert!(!session().absorb(Msg::Reading(src.clone()), &mut st));
        assert_eq!(st.requested.len(), 1, "the read of the new audio queues it");
    }

    /// #984: the page is told "audio changed" only for a track that had a finished analysis. A host can report a content
    /// change before the first read of a source: the first analysis of the track says nothing.
    #[test]
    fn a_content_change_before_the_first_analysis_is_not_reported_and_one_after_it_is() {
        let cache = std::env::temp_dir().join(format!("ds-ara-984-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let doc = DocShared::new_in(cache.clone());
        let src = bare_source(&doc, 0);
        {
            let mut p = src.props.lock().unwrap();
            p.name = "kick.wav".into();
            p.persistent_id = "kick".into();
            p.sample_rate = 48000.0;
            p.sample_count = 96000;
        }
        doc.members.lock().unwrap().push(Arc::downgrade(&src));
        let host_ref = SyncPtr(src.clone());
        let change = || unsafe {
            dc_updateAudioSourceContent(
                std::ptr::null_mut(),
                std::ptr::addr_of!(host_ref) as ARAAudioSourceRef,
                std::ptr::null(),
                0,
            );
        };
        // what a read of the host's samples commits: a WAV of the generation of now, with clicks at `hits`
        let read = |hits: &[usize]| {
            let path = doc.wav_path(0, "kick.wav", src.audio_gen.load(Ordering::SeqCst));
            let mut samples = vec![0.0f32; 96000];
            for &at in hits {
                for i in 0..2400 {
                    samples[at + i] = 0.9 * (-(i as f32) / 400.0).exp() * (i as f32 * 0.02).sin();
                }
            }
            let mut w = wav::WavWriter::create(&path, 48000, 1, samples.len()).unwrap();
            w.write_interleaved_f32(&samples).unwrap();
            w.commit().unwrap();
            src.wav_len.store(wav::file_len(samples.len(), 1), Ordering::SeqCst);
            *src.wav.lock().unwrap() = Some(path);
        };
        let round = || {
            session().run_job(
                &doc,
                std::slice::from_ref(&src),
                "request",
                false,
                false,
                std::time::Duration::ZERO,
            )
        };
        let mut seen = 0;
        let mut reported = || {
            let poll = doc.page.log.poll(seen, std::time::Duration::from_millis(1));
            let events = poll["events"].as_array().unwrap().clone();
            seen = poll["next"].as_u64().unwrap_or(seen);
            events
                .iter()
                .filter(|e| e["event"] == "plugin-reload")
                .map(|e| e["payload"]["audio"].clone())
                .collect::<Vec<_>>()
        };

        change(); // before the first read
        read(&[9600, 48000]);
        round();
        assert!(src.has_events.load(Ordering::SeqCst), "the first analysis ended");
        let first = reported();
        assert!(!first.is_empty(), "the page is told to reload");
        assert!(first.iter().all(|a| *a == json!([])), "no track changed: {first:?}");

        change(); // the track has a finished analysis: this one is real
        read(&[24000, 72000]);
        round();
        let track = src.track.lock().unwrap().clone().expect("a track");
        let second = reported();
        assert!(second.contains(&json!([track])), "{second:?}");
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn an_old_retry_time_never_touches_a_healthy_read() {
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        let past = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
        src.access.store(true, Ordering::SeqCst);
        // no time planned: nothing is due
        assert!(due_read_retries(std::slice::from_ref(&src)).is_empty());
        // a time that is due, a reader that still runs (the new read): not touched, the time stays
        *src.read_retry_at.lock().unwrap() = past;
        let running = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(300)));
        *src.worker.lock().unwrap() = Some(running);
        assert!(due_read_retries(std::slice::from_ref(&src)).is_empty());
        assert!(
            src.read_retry_at.lock().unwrap().is_some(),
            "the time is kept for the next call"
        );
        // the reader has ended: the retry is due and taken
        let ended = src.worker.lock().unwrap().take().unwrap();
        ended.join().unwrap();
        let done = std::thread::spawn(|| {});
        *src.worker.lock().unwrap() = Some(done);
        while !src.worker.lock().unwrap().as_ref().unwrap().is_finished() {
            std::thread::yield_now();
        }
        assert_eq!(due_read_retries(std::slice::from_ref(&src)).len(), 1);
        assert!(src.read_retry_at.lock().unwrap().is_none(), "taken");
        // the host turned the access off: the time is void
        *src.read_retry_at.lock().unwrap() = past;
        src.access.store(false, Ordering::SeqCst);
        assert!(due_read_retries(std::slice::from_ref(&src)).is_empty());
        assert!(src.read_retry_at.lock().unwrap().is_none());
    }

    #[test]
    fn a_due_retry_starts_with_no_host_call_and_never_twice() {
        // #805: the kick (the main queue, no `notifyModelUpdates`) takes a due time and starts the read once
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        src.access.store(true, Ordering::SeqCst);
        // nothing planned: nothing starts
        assert!(!kick_due_read(&src));
        // planned for later: not due, the time stays
        let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
        plan_read_retry(&src, later);
        assert!(!kick_due_read(&src));
        assert!(src.read_retry_at.lock().unwrap().is_some());
        // due: the first trigger starts it, a second trigger (the other path) finds nothing
        plan_read_retry(&src, std::time::Instant::now());
        assert!(kick_due_read(&src), "a due retry starts");
        assert!(!kick_due_read(&src), "no second start");
        assert!(
            due_read_retries(std::slice::from_ref(&src)).is_empty(),
            "notifyModelUpdates finds nothing either"
        );
        // a source with its audio, a source whose access is off and a removed source start nothing
        plan_read_retry(&src, std::time::Instant::now());
        src.access.store(false, Ordering::SeqCst);
        assert!(!kick_due_read(&src));
        src.access.store(true, Ordering::SeqCst);
        plan_read_retry(&src, std::time::Instant::now());
        src.removed.store(true, Ordering::SeqCst);
        assert!(!kick_due_read(&src));
        assert!(
            src.read_retry_at.lock().unwrap().is_none(),
            "a dead time is taken, not kept"
        );
    }

    #[test]
    fn a_retry_press_plans_its_read_for_now() {
        // #805: the press sets the time to now, so the kick that follows it is due at once
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        src.access.store(true, Ordering::SeqCst);
        plan_read_retry(&src, std::time::Instant::now());
        assert!(due_read_retries(std::slice::from_ref(&src)).len() == 1);
    }

    #[test]
    fn a_failed_read_says_why() {
        // #805: the row of a failed read names the cause (here: the source has no host)
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        let dir = std::env::temp_dir().join(format!("ds-why-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let out = read_samples(&src, &dir.join("a.wav"), 100, 48000.0, 1);
        assert!(!out.ok);
        assert!(out.why.contains("no host"), "{}", out.why);
        // a file that cannot be made is a writer failure
        std::fs::write(dir.join("plain"), b"x").unwrap();
        let out = read_samples(&src, &dir.join("plain").join("a.wav"), 100, 48000.0, 1);
        assert!(out.why.starts_with("writer:"), "{}", out.why);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_round_for_another_reason_leaves_a_source_that_waits_for_new_audio_alone() {
        let doc = DocShared::new();
        let a = bare_source(&doc, 0);
        a.has_events.store(true, Ordering::SeqCst);
        assert!(!waits_for_new_audio(&a), "no update: not waiting");
        a.reanalyse.store(true, Ordering::SeqCst);
        assert!(!waits_for_new_audio(&a), "no read, no retry: the deadline rule applies");
        // state 2: the read failed, a retry is planned
        *a.read_retry_at.lock().unwrap() = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        assert!(waits_for_new_audio(&a));
        // state 1: a read runs
        *a.read_retry_at.lock().unwrap() = None;
        let running = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(200)));
        *a.worker.lock().unwrap() = Some(running);
        assert!(waits_for_new_audio(&a));
        a.worker.lock().unwrap().take().unwrap().join().unwrap();
        assert!(!waits_for_new_audio(&a));
    }

    #[test]
    fn access_off_in_state_two_leaves_the_source_failed_not_incomplete_for_ever() {
        let doc = DocShared::new();
        let a = bare_source(&doc, 0);
        a.has_events.store(true, Ordering::SeqCst);
        a.reanalyse.store(true, Ordering::SeqCst);
        // state 2: the read failed once and a retry was planned; the host now turns the access off
        // (the retry time is cleared by the handler first)
        assert!(leave_for_access_off(&a), "state 2 goes to state 4");
        assert!(
            a.analysis_failed.load(Ordering::SeqCst),
            "complete for the host: the wait ends"
        );
        assert_eq!(doc.pending.lock().unwrap().len(), 1, "the host is told");
        assert!(!leave_for_access_off(&a), "once only");
        // a source with its audio, or one that is not waiting, is left alone
        let b = bare_source(&doc, 1);
        assert!(!leave_for_access_off(&b));
        let c = bare_source(&doc, 2);
        c.reanalyse.store(true, Ordering::SeqCst);
        *c.wav.lock().unwrap() = Some(PathBuf::from("x.wav"));
        assert!(!leave_for_access_off(&c));
    }

    #[test]
    fn a_snapshot_is_never_torn_by_a_content_update() {
        // the update takes the WAV and raises the generation under the lock the snapshot reads under:
        // a snapshot that is ready holds the path of ITS generation, never (old path, new generation)
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        let path_of = |g: u64| doc.wav_path(0, "", g);
        *src.wav.lock().unwrap() = Some(path_of(0));
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (src, stop) = (src.clone(), stop.clone());
            let doc = doc.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    {
                        let mut w = src.wav.lock().unwrap();
                        src.audio_gen.fetch_add(1, Ordering::SeqCst);
                        *w = None; // what the update does
                    }
                    let mut w = src.wav.lock().unwrap();
                    let g = src.audio_gen.load(Ordering::SeqCst);
                    *w = Some(doc.wav_path(0, "", g)); // what the commit of the new read does
                }
            })
        };
        for _ in 0..20_000 {
            let snap = src.snapshot();
            assert_eq!(
                snap.wav,
                path_of(snap.audio_gen),
                "path and generation belong together (ready: {})",
                snap.ready
            );
        }
        stop.store(true, Ordering::SeqCst);
        writer.join().unwrap();
    }

    #[test]
    fn a_failed_round_is_retried_three_times_then_the_plugin_gives_up() {
        let doc = DocShared::new();
        let src = bare_source(&doc, 0);
        *src.wav.lock().unwrap() = Some(PathBuf::from("x.wav"));
        src.analysis_failed.store(true, Ordering::SeqCst);
        doc.members.lock().unwrap().push(Arc::downgrade(&src));
        let s = session();
        let mut st = WorkerState::default();
        s.plan_retry(&doc, &mut st);
        assert_eq!(
            (st.retry.len(), st.retry[0].tries),
            (1, 1),
            "the first retry is planned"
        );
        for want in [2, 3] {
            st.retry[0].due = None; // the retry ran and failed again
            s.plan_retry(&doc, &mut st);
            assert_eq!(st.retry[0].tries, want);
            assert!(st.retry[0].due.is_some());
        }
        st.retry[0].due = None;
        s.plan_retry(&doc, &mut st);
        assert!(
            st.retry[0].gave_up && st.retry[0].due.is_none(),
            "after three tries: stop"
        );
        // a retry that works ends the count
        src.analysis_failed.store(false, Ordering::SeqCst);
        st.retry[0].gave_up = false;
        s.plan_retry(&doc, &mut st);
        assert!(st.retry.is_empty());
        // anything that changes for the document starts the count again
        src.analysis_failed.store(true, Ordering::SeqCst);
        s.plan_retry(&doc, &mut st);
        assert_eq!(st.retry.len(), 1);
        assert!(!s.absorb(Msg::Touch(doc.clone()), &mut st));
        assert!(st.retry.is_empty(), "a change of the document resets the retry count");
    }

    #[test]
    fn process_writes_no_row_on_the_audio_thread() {
        // the evidence flags are process-global: one test at a time may call `process`
        let _one = EVIDENCE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _slot = transport::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for flag in [&PROCESS_SEEN, &TRANSPORT_SEEN] {
            flag.store(0, Ordering::SeqCst);
        }
        let s = session();
        let rows_with = |ev: &str| -> usize {
            s.rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.contains(&format!("\"event\":\"{ev}\"")))
                .count()
        };
        let before = (rows_with("process_first"), rows_with("transport_seen"));
        let mut transport: clap_sys::events::clap_event_transport = unsafe { std::mem::zeroed() };
        transport.flags =
            clap_sys::events::CLAP_TRANSPORT_HAS_SECONDS_TIMELINE | clap_sys::events::CLAP_TRANSPORT_IS_PLAYING;
        let mut process: clap_process = unsafe { std::mem::zeroed() };
        process.frames_count = 64;
        process.transport = &transport;
        let audio_thread = format!("{:?}", std::thread::current().id());
        unsafe { p_process(std::ptr::null(), &process) };
        // the audio thread wrote no row (the worker of another test may have written it already,
        // so look at the thread that wrote it, not at the time)
        let writer = std::thread::spawn(move || {
            session().poll_evidence();
            format!("{:?}", std::thread::current().id())
        })
        .join()
        .unwrap();
        assert_ne!(writer, audio_thread);
        assert_eq!(
            (rows_with("process_first"), rows_with("transport_seen")),
            (before.0 + 1, before.1 + 1)
        );
        // a second call writes nothing more
        unsafe { p_process(std::ptr::null(), &process) };
        s.poll_evidence();
        assert_eq!(rows_with("process_first"), before.0 + 1);
    }

    #[test]
    fn the_state_saves_a_small_blob_and_loads_anything() {
        assert_eq!(state_blob().len(), 10);
        assert!(state_accepts(&state_blob()));
        assert!(state_accepts(&[]), "an empty stream");
        let mut newer = STATE_MAGIC.to_vec();
        newer.extend_from_slice(&99u32.to_le_bytes());
        assert!(state_accepts(&newer), "an unknown newer version");
        assert!(state_accepts(b"garbage"));
    }

    #[test]
    fn a_clean_name_still_matches() {
        let stored = [entry("", "kick.wav")];
        assert!(find_archived(&stored, "", "kick.wav", &[]).is_some());
    }
}

/// #989: the port configurations, asked the way a host asks: through the extensions of an instance.
#[cfg(test)]
mod port_tests {
    use super::{f_create, p_activate, p_deactivate, p_destroy, p_get_extension, PLUGIN_ID, PROCESS_RATE_BITS};
    use clap_sys::ext::audio_ports::*;
    use clap_sys::ext::configurable_audio_ports::*;
    use clap_sys::plugin::clap_plugin;
    use std::ffi::CStr;
    use std::sync::atomic::Ordering;

    struct Instance(*const clap_plugin);
    impl Drop for Instance {
        fn drop(&mut self) {
            unsafe { p_destroy(self.0) }
        }
    }

    impl Instance {
        fn new() -> Self {
            Instance(unsafe { f_create(std::ptr::null(), std::ptr::null(), PLUGIN_ID) })
        }

        fn config(&self) -> &'static clap_plugin_configurable_audio_ports {
            let id = CLAP_EXT_CONFIGURABLE_AUDIO_PORTS;
            let ext = unsafe { p_get_extension(self.0, id.as_ptr()) };
            unsafe { ext.cast::<clap_plugin_configurable_audio_ports>().as_ref() }.expect("the extension")
        }

        /// What `can_apply_configuration` and `apply_configuration` answer.
        fn ask(&self, requests: &[clap_audio_port_configuration_request]) -> (bool, bool) {
            let (c, n) = (self.config(), requests.len() as u32);
            unsafe {
                (
                    c.can_apply_configuration.unwrap()(self.0, requests.as_ptr(), n),
                    c.apply_configuration.unwrap()(self.0, requests.as_ptr(), n),
                )
            }
        }

        /// The channel count and the port type of the input and of the output.
        fn ports(&self) -> [(u32, String); 2] {
            let ext = unsafe { p_get_extension(self.0, CLAP_EXT_AUDIO_PORTS.as_ptr()) };
            let ports = unsafe { ext.cast::<clap_plugin_audio_ports>().as_ref() }.expect("the audio ports");
            [true, false].map(|is_input| unsafe {
                let mut info: clap_audio_port_info = std::mem::zeroed();
                assert!(ports.get.unwrap()(self.0, 0, is_input, &mut info));
                let kind = CStr::from_ptr(info.port_type).to_string_lossy().into_owned();
                (info.channel_count, kind)
            })
        }
    }

    fn request(is_input: bool, channels: u32) -> clap_audio_port_configuration_request {
        let port_type = match channels {
            1 => CLAP_PORT_MONO.as_ptr(),
            2 => CLAP_PORT_STEREO.as_ptr(),
            _ => c"surround".as_ptr(),
        };
        clap_audio_port_configuration_request {
            is_input,
            port_index: 0,
            channel_count: channels,
            port_type,
            port_details: std::ptr::null(),
        }
    }

    fn pair(input: u32, output: u32) -> [clap_audio_port_configuration_request; 2] {
        [request(true, input), request(false, output)]
    }

    fn mono() -> [(u32, String); 2] {
        [(1, "mono".into()), (1, "mono".into())]
    }

    fn stereo() -> [(u32, String); 2] {
        [(2, "stereo".into()), (2, "stereo".into())]
    }

    #[test]
    fn a_host_can_set_stereo_and_mono_again_and_the_port_info_follows() {
        let a = Instance::new();
        assert_eq!(a.ports(), mono(), "a new instance is mono");
        assert_eq!(a.ask(&pair(2, 2)), (true, true));
        assert_eq!(a.ports(), stereo());
        assert_eq!(a.ask(&pair(1, 1)), (true, true));
        assert_eq!(a.ports(), mono());
    }

    #[test]
    fn every_other_configuration_is_refused_and_changes_nothing() {
        let a = Instance::new();
        assert_eq!(a.ask(&pair(2, 2)), (true, true));
        let mut side = pair(2, 2);
        side[0].port_index = 1;
        let mut wrong_type = pair(2, 2);
        wrong_type[1].port_type = CLAP_PORT_MONO.as_ptr();
        let mut no_type = pair(1, 1);
        no_type[0].port_type = std::ptr::null();
        let two_inputs = [request(true, 1), request(true, 1)];
        let three = [request(true, 1), request(false, 1), request(false, 1)];
        for (what, r) in [
            ("3 channels", &pair(3, 3)[..]),
            ("no channel", &pair(0, 0)[..]),
            ("mono in, stereo out", &pair(1, 2)[..]),
            ("stereo in, mono out", &pair(2, 1)[..]),
            ("a second port", &side[..]),
            ("a type that does not fit", &wrong_type[..]),
            ("no type", &no_type[..]),
            ("two inputs", &two_inputs[..]),
            ("the output only", &pair(1, 1)[1..]),
            ("three requests", &three[..]),
        ] {
            assert_eq!(a.ask(r), (false, false), "{what}");
            assert_eq!(a.ports(), stereo(), "{what}");
        }
    }

    #[test]
    fn an_active_instance_keeps_its_ports() {
        let a = Instance::new();
        // the current rate again: other tests read this process-global value
        let rate = f64::from_bits(PROCESS_RATE_BITS.load(Ordering::Relaxed));
        assert!(unsafe { p_activate(a.0, rate, 1, 512) });
        assert!(!a.ask(&pair(2, 2)).1);
        assert_eq!(a.ports(), mono());
        unsafe { p_deactivate(a.0) };
        assert!(a.ask(&pair(2, 2)).1);
        assert_eq!(a.ports(), stereo());
    }

    #[test]
    fn each_instance_keeps_its_own_channel_count() {
        let (a, b) = (Instance::new(), Instance::new());
        assert_eq!(a.ask(&pair(2, 2)), (true, true));
        assert_eq!((a.ports(), b.ports()), (stereo(), mono()));
        let c = Instance::new();
        assert_eq!(c.ports(), mono(), "a later instance starts mono");
    }
}
