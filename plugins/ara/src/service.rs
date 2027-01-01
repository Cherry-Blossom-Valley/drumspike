//! The Drum Spike service of one ARA document: one `drumspike_app::Service` and one project
//! folder for the life of the document controller (M1b1). The project keeps every source
//! that was analysed as a track (one track per audio source, the host's playback regions
//! as the segments of P1); a later request adds its sources to the open project and the
//! earlier tracks are not touched; `destroyAudioSource` removes the track; a restore from
//! the ARA archive opens a project with the stored events and decodes nothing.
//!
//! Where things live (all below the one cache folder the README names):
//!
//! ```text
//! <cache>/documents/<id>/audio/<seq>-<stem>.wav   the source audio of this document
//! <cache>/documents/<id>/project/                 the project folder (the document, the Analysis cache)
//! <cache>/documents/<id>/service/                 the home folder of the service
//! ```
//!
//! `<id>` is made by the plugin once per document and stored in the ARA archive, so a
//! restore in a new process finds the same folder. Two documents never share a folder, a
//! source numbering or a file name.
//!
//! The track's timeline is the audio source's own timeline (ARA content is per source,
//! in the source's time): a playback region plays the slice
//! `[startInModificationTime, startInModificationTime + durationInModificationTime)` of
//! the source, so its segment places that slice at its own modification position. A
//! source with no playback regions is a plain track (the whole file from its first
//! sample).
//!
//! Every method of [`DocService`] runs on the plugin's worker thread, never on the audio
//! thread and never on the request caller's thread (the one exception is the deliberate
//! `DS_ARA_FAULT=in-process` run of the check).
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// #806 (the check's scenario `slow-candidates`): true while the window after the candidates job is held open. A page command
/// that writes the project in that time logs the row `window_page_cmd` (editor.rs, `changed_after`), so the check sees it ran inside.
pub(crate) static CANDIDATES_WINDOW: AtomicBool = AtomicBool::new(false);

use drumspike_app::roles::{default_note, guess_role, guess_role_matched, role_color};
use drumspike_app::tracks::safe_name;
use drumspike_app::{Service, ServiceConfig};
use drumspike_core::project::{build_source, document_path, write_document, Document, Segment, Source, Track, FORMAT};
use serde_json::{json, Map, Value};

/// The services made and dropped in this process (the report names both; the gate: one
/// service per document controller, dropped with it).
pub static SERVICES_MADE: AtomicUsize = AtomicUsize::new(0);
/// See [`SERVICES_MADE`].
pub static SERVICES_DROPPED: AtomicUsize = AtomicUsize::new(0);

/// The value of a test switch of the check (a real host sets none of them).
fn switch(name: &str) -> Option<String> {
    crate::test_switch(name).ok().filter(|v| !v.is_empty())
}

/// True for an id of exactly the form the plugin makes: 16 lowercase hex digits. The id
/// becomes a folder name, and it comes from a file the user may have damaged or edited: any
/// other value (a path, `..`, an empty string) is refused.
#[must_use]
pub fn valid_doc_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// [`valid_doc_id`], except under `DS_ARA_ID_FAULT=trust` (the check's fault run: the old
/// behaviour that trusted the archive).
#[must_use]
pub fn accept_doc_id(id: &str) -> bool {
    valid_doc_id(id) || (switch("DS_ARA_ID_FAULT").as_deref() == Some("trust") && !id.is_empty())
}

/// True for a track name that is safe to keep from an archive: not empty, no path
/// separator, no `..`, no control character, at most 200 bytes.
#[must_use]
pub fn valid_track_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.contains(['/', '\\', '\0'])
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

/// [`valid_track_name`], except under `DS_ARA_ID_FAULT=trust` (the check's fault run).
#[must_use]
pub fn accept_track_name(name: &str) -> bool {
    valid_track_name(name) || (switch("DS_ARA_ID_FAULT").as_deref() == Some("trust") && !name.is_empty())
}

/// The folder of one document below the cache folder. `DS_ARA_FOLDER_FAULT=shared` makes
/// every document use one folder (the check's fault run of the two-documents line). An id
/// that is not [`accept_doc_id`] never reaches the file system: it maps to one fixed name.
#[must_use]
pub fn folder_of(cache: &Path, id: &str) -> PathBuf {
    let name = if switch("DS_ARA_FOLDER_FAULT").as_deref() == Some("shared") {
        "shared"
    } else if accept_doc_id(id) {
        id
    } else {
        "refused-id"
    };
    cache.join("documents").join(name)
}

/// Where the audio of the sources of a document is cached.
#[must_use]
pub fn audio_dir_of(cache: &Path, id: &str) -> PathBuf {
    folder_of(cache, id).join("audio")
}

/// The cached WAV of one source: `<seq>-<stem>.wav` in the audio folder of the document.
#[must_use]
pub fn wav_of(cache: &Path, id: &str, seq: usize, name: &str) -> PathBuf {
    wav_of_gen(cache, id, seq, name, 0)
}

/// The WAV of one generation of the audio of a source: generation 0 is the first read, each
/// content update of the host makes a new one (the old file stays until the new one is committed).
#[must_use]
pub fn wav_of_gen(cache: &Path, id: &str, seq: usize, name: &str, gen: u64) -> PathBuf {
    let tag = if gen == 0 { String::new() } else { format!(".g{gen}") };
    audio_dir_of(cache, id).join(format!("{seq:03}-{}{tag}.wav", stem_of(name)))
}

/// A new document id: 64 random bits as hex (the plugin makes it once per document; the
/// archive stores it).
#[must_use]
pub fn new_doc_id() -> String {
    use std::io::Read;
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let mut bytes = [0u8; 8];
    let got = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok();
    if !got {
        // no random device: the clock, the process and a counter still differ per document
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let mix = nanos ^ (u64::from(std::process::id()) << 32) ^ (COUNTER.fetch_add(1, Ordering::SeqCst) as u64);
        bytes = mix.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One playback region of a source, as the document controller recorded it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionRec {
    /// `startInModificationTime`.
    pub start_mod: f64,
    /// `durationInModificationTime`.
    pub dur_mod: f64,
    /// `startInPlaybackTime` (carried for the renderer; the analysis does not use it).
    pub start_play: f64,
}

/// What the job needs from one source (a snapshot, taken under the plugin's lock).
#[derive(Debug, Clone)]
pub struct SourceSnapshot {
    /// The creation index of the source (stable key for the results, unique per document).
    pub seq: usize,
    /// The ARA name of the source (its file path in the test host).
    pub name: String,
    /// The persistent ID of the source.
    pub persistent_id: String,
    /// Sample rate.
    pub sample_rate: f64,
    /// Sample count.
    pub sample_count: i64,
    /// The cached WAV file of the source (written by the reader thread).
    pub wav: PathBuf,
    /// This process wrote the WAV (a reader committed it). A WAV left from an earlier
    /// session, or the path of a restored track, is not trusted.
    pub ready: bool,
    /// The size the committed WAV must have (header and samples); a file of another size is
    /// not the one the reader wrote.
    pub wav_len: u64,
    /// The generation of the audio (a content update of the host makes a new one).
    pub audio_gen: u64,
    /// #692: the hash of the samples the cached WAV holds (`None`: no read of this process has ended). A content update
    /// with the same samples gives the same hash.
    pub content: Option<u64>,
    /// The playback regions of the source.
    pub regions: Vec<RegionRec>,
    /// M1b10: the name the DAW shows for the track of the source (the name of the region sequence
    /// of the first region, else the name of that region), when the host gave one. The role guess
    /// reads it before the name of the audio source.
    pub label: Option<String>,
    /// #577: the `orderIndex` of the DAW track of the source (`i32::MAX`: unknown); new tracks of one round get start values in this order.
    pub order: i32,
}

impl SourceSnapshot {
    /// The role the DAW name gives (`guess_role` of the label), when it gives one.
    #[must_use]
    pub fn label_role(&self) -> Option<&'static str> {
        self.label.as_deref().and_then(guess_role)
    }

    /// The same source with the same regions, properties and generation of the audio (the WAV
    /// file is not compared). `self` is the older snapshot: a new name that gives no role is no
    /// change (the role stays), a new name that gives another role is one.
    #[must_use]
    pub fn same_as(&self, other: &SourceSnapshot) -> bool {
        self.same_but_label(other) && (other.label_role().is_none() || self.label_role() == other.label_role())
    }

    /// [`SourceSnapshot::same_as`] without the role that the DAW name gives.
    #[must_use]
    pub fn same_but_label(&self, other: &SourceSnapshot) -> bool {
        self.name == other.name
            && self.persistent_id == other.persistent_id
            && self.sample_rate == other.sample_rate
            && self.sample_count == other.sample_count
            && self.audio_gen == other.audio_gen
            && self.same_regions(other)
    }

    /// #840: the same audio and role, whatever the regions: the track record and the hits do not change (#845: the
    /// whole file is analysed), so a change of the regions alone needs no analysis.
    fn same_audio(&self, other: &SourceSnapshot) -> bool {
        self.name == other.name
            && self.persistent_id == other.persistent_id
            && self.sample_rate == other.sample_rate
            && self.sample_count == other.sample_count
            && self.audio_gen == other.audio_gen
            && (other.label_role().is_none() || self.label_role() == other.label_role())
    }

    /// The regions the analysis uses: the modification range of each. A move in playback
    /// time alone (`start_play`) changes nothing in the events or the notes.
    /// `DS_ARA_TOUCH_FAULT=playback-time` (the check's fault run) compares it too.
    fn same_regions(&self, other: &SourceSnapshot) -> bool {
        let strict = switch("DS_ARA_TOUCH_FAULT").as_deref() == Some("playback-time");
        self.regions.len() == other.regions.len()
            && self
                .regions
                .iter()
                .zip(&other.regions)
                .all(|(a, b)| self.cut_samples(a) == other.cut_samples(b) && (!strict || a.start_play == b.start_play))
    }

    /// #837: the modification range of a region cut to the length of the source: `(start, duration)` in seconds (see [`cut_range`]).
    #[must_use]
    pub fn cut_range(&self, r: &RegionRec) -> (f64, f64) {
        cut_range(self.sample_rate, self.sample_count, r)
    }

    /// The cut range of a region in whole samples: what [`SourceSnapshot::same_regions`] compares.
    fn cut_samples(&self, r: &RegionRec) -> (i64, i64) {
        cut_samples(self.sample_rate, self.sample_count, r)
    }

    /// Why the audio of the source cannot be analysed now, or `None` when it can.
    #[must_use]
    pub fn audio_problem(&self) -> Option<&'static str> {
        if !self.ready {
            return Some("no audio yet (the host has not delivered it in this session)");
        }
        match std::fs::metadata(&self.wav) {
            Ok(m) if m.len() == self.wav_len => None,
            Ok(_) => Some("the cached audio is not the file the reader wrote (size)"),
            Err(_) => Some("the cached audio is missing"),
        }
    }
}

/// F6 (#582): what the repair of one restored track found and did (a row of the report).
#[derive(Debug, Clone)]
pub struct RepairRow {
    /// The track name.
    pub track: String,
    /// The status of the source before (`ok`, `changed`, `missing`).
    pub before: String,
    /// The status after.
    pub after: String,
    /// The record was made again (false: the track was online already).
    pub repointed: bool,
    /// The hits of the track as the service holds them, one JSON line.
    pub events_json: String,
    /// The role of the track.
    pub role: String,
    /// The note of the track (-1: none).
    pub note: i64,
}

/// What one analysis round produced.
#[derive(Debug, Clone)]
pub struct JobResult {
    /// The events of every track of the project, `{track: [events]}`, as the service gave
    /// them (the bytes the check compares).
    pub events: Map<String, Value>,
    /// The decode counter of the service (per file).
    pub decode_counts: HashMap<PathBuf, usize>,
    /// The analysis wall time of the round.
    pub analysis_ms: u64,
    /// The notes of every source of the project: `(sample in the source, volume)` per hit.
    pub notes: HashMap<usize, Vec<[f64; 2]>>,
    /// The track name of every source added by the round.
    pub track_of: HashMap<usize, String>,
    /// The tracks the round added, in order.
    pub added: Vec<String>,
    /// The tracks the round analysed (together: every track whose audio is here).
    pub analysed: Vec<String>,
    /// #953: the tracks whose stored analysis the round kept: an analysis would give the same hits.
    pub reused: Vec<String>,
    /// #840: the round took new clip ranges only (a trim, a split, a tempo change of the host) and analysed no track;
    /// it is still a round of its own (a job row with the new clips), not an idle one.
    pub regions_only: bool,
    /// The tracks of the project after the round.
    pub project_tracks: Vec<String>,
    /// Tracks that were not analysed in this round and whose events differ (the gate: 0).
    pub earlier_changed: usize,
    /// Tracks the service could not analyse (track, message): no events, no notes.
    pub errors: Vec<(String, String)>,
    /// Tracks left out of the round (track, why): the result is then partial.
    pub skipped: Vec<(String, String)>,
    /// Tracks with an error that keep the events of an earlier round (stale, not fresh).
    pub stale: Vec<String>,
    /// A round ran. False: nothing had changed (no new source, no changed source, nothing removed).
    pub ran: bool,
    /// F6: the repair of a restored track's record failed with a permanent error (the round went on).
    pub repair_error: Option<String>,
    /// The tracks of the project after the round with the creation index of their source.
    pub tracks: Vec<(String, usize)>,
    /// The regions and the rate each source of the project has in the snapshot the notes were
    /// made with (R6): the plugin maps the notes of a page edit with exactly these, also for a
    /// changed source without audio whose snapshot was kept.
    pub regions: HashMap<usize, (Vec<RegionRec>, f64)>,
    /// M1b10: the tracks whose role was asked of the audio in this round: (track, bytes read from the WAV, the
    /// role the hint gave).
    pub role_audio: Vec<(String, usize, Option<String>)>,
    /// #610: the copies of Learn marks that the archive named without their vectors and the first round of a source left
    /// out, as `<track>: <mark id> of <origin file>` (none for an archive of this build).
    pub dropped_copies: Vec<String>,
    /// #678: per analysed track, how many detected hits the round removed again because the user had deleted them
    /// (only tracks with a detected list of an earlier round; 0 when no delete was hit).
    pub deletes_kept: Vec<(String, usize)>,
    /// #678: the detected list of every source after the round (the archive stores it), by creation index.
    pub detected: HashMap<usize, Vec<f64>>,
}

impl JobResult {
    /// The result is partial: a track was left out of the round (no audio here) or could not
    /// be analysed. The other tracks are analysed together; the left-out ones keep what the
    /// project had.
    #[must_use]
    pub fn partial(&self) -> bool {
        !self.skipped.is_empty() || !self.errors.is_empty()
    }
}

impl JobResult {
    /// The answer of a round that did nothing.
    fn noop(project_tracks: Vec<String>) -> JobResult {
        JobResult {
            events: Map::new(),
            decode_counts: HashMap::new(),
            analysis_ms: 0,
            notes: HashMap::new(),
            track_of: HashMap::new(),
            added: Vec::new(),
            analysed: Vec::new(),
            reused: Vec::new(),
            regions_only: false,
            project_tracks,
            earlier_changed: 0,
            errors: Vec::new(),
            skipped: Vec::new(),
            stale: Vec::new(),
            ran: false,
            repair_error: None,
            tracks: Vec::new(),
            regions: HashMap::new(),
            role_audio: Vec::new(),
            dropped_copies: Vec::new(),
            deletes_kept: Vec::new(),
            detected: HashMap::new(),
        }
    }
}

/// #678: two times closer than this (seconds) are the same hit time: far below one sample of any rate.
const SAME_TIME: f64 = 1e-6;

/// Whether two lists of hit times name the same hits.
fn same_times(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < SAME_TIME)
}

/// The times of the hits of an event list.
#[must_use]
pub fn times_of(list: &[Value]) -> Vec<f64> {
    list.iter().filter_map(|e| e.get("t").and_then(Value::as_f64)).collect()
}

/// #678: the deletes of a track: the times of its detected list (the hits the last round gave, and the deletes
/// that round carried) that have no hit in the user's events. A hit that was moved away leaves one at its old place.
#[must_use]
pub fn deletes_of(detected: &[f64], user: &[f64]) -> Vec<f64> {
    detected
        .iter()
        .copied()
        .filter(|d| !user.iter().any(|u| (u - d).abs() < SAME_TIME))
        .collect()
}

/// #1031: whether the events of a track hold an edit of the user: a hit that the user placed, moved, edited or
/// switched (`is_kept` of the app), or a hit of the detected list that is gone (a delete). An undone edit leaves
/// neither; `detected` `None` (no list): only the hits themselves tell.
#[must_use]
pub fn edit_in_force(events: &[Value], detected: Option<&[f64]>) -> bool {
    events.iter().any(is_hand_hit) || detected.is_some_and(|d| !deletes_of(d, &times_of(events)).is_empty())
}

/// #678: the events of a round without the hits the user had deleted: a hit within the merge window of the app
/// (20 ms) of a delete leaves, unless the user placed or keeps it (`is_kept`) or the user's events held a hit at
/// exactly its time before the round. Returns the list and the count of removed hits.
#[must_use]
pub fn drop_deleted(round: &[Value], deletes: &[f64], user: &[f64]) -> (Vec<Value>, usize) {
    let left: Vec<Value> = round
        .iter()
        .filter(|e| {
            let Some(t) = e.get("t").and_then(Value::as_f64) else {
                return true;
            };
            e.as_object().is_some_and(drumspike_app::edit::is_kept)
                || user.iter().any(|u| (u - t).abs() < SAME_TIME)
                || !deletes
                    .iter()
                    .any(|d| (d - t).abs() < drumspike_app::edit::MERGE_WINDOW)
        })
        .cloned()
        .collect();
    let removed = round.len() - left.len();
    (left, removed)
}

/// One source the archive restore brings back: its snapshot, its track name and the stored
/// events of that track.
#[derive(Debug, Clone)]
pub struct RestoredTrack {
    /// The source (its WAV is where the reader would write it; nothing is decoded).
    pub snapshot: SourceSnapshot,
    /// The track name.
    pub track: String,
    /// The stored events of the track.
    pub events: Value,
    /// M1b10: the settings of the user that the archive holds for the track (empty: the role is guessed).
    pub settings: Map<String, Value>,
}

/// The keys of a track answer of the service that are not settings of the user: what the service computes
/// (`status`, `offline`, `n_events`, `source_mode`, `layer_status`) and what the plugin makes from the
/// source on every restore (`sr`, `n_samples`, `duration`).
const NOT_SETTINGS: [&str; 8] = [
    "status",
    "offline",
    "n_events",
    "source_mode",
    "layer_status",
    "sr",
    "n_samples",
    "duration",
];

/// The keys of a track record that are settings of the user, in ONE place (the restore lays only these over
/// a track; a key of an archive that is in no list is dropped): the typed fields of the record and the keys
/// the app keeps in `extra` (`detector`, `learn`, `layer`, `sampler`; the shift is in `params`). The unit test
/// `every_key_of_a_track_answer_is_a_setting_or_computed` fails when the answer of the service gets a key that
/// is in neither this list nor [`NOT_SETTINGS`].
pub const SETTINGS: [&str; 14] = [
    "role",
    "role_source",
    "role_match",
    "note",
    "color",
    "params",
    "mix_mode",
    "volume_db",
    "pan",
    "follows",
    "detector",
    "learn",
    "layer",
    "sampler",
];

/// #922: EVERY reference to a track name inside the stored settings of a track, listed and mapped in this ONE place:
/// `follows` (the leader) and `learn.row[].from` (the audio file that a Learn copy came from). A setting of
/// [`SETTINGS`] that gets a track name is added here. `names` maps a name of the archive to the name of the project;
/// each reference is mapped once (a new name that is also an old name does not chain).
pub fn map_track_names(settings: &mut Map<String, Value>, names: &HashMap<String, String>) {
    each_track_name(settings, |v| {
        if let Some(new) = v.as_str().and_then(|old| names.get(old)) {
            *v = Value::from(new.as_str());
        }
    });
}

/// #927: the track names that the settings name (see [`map_track_names`]), each one once.
#[must_use]
pub fn track_name_refs(settings: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    each_track_name(&mut settings.clone(), |v| {
        if let Some(name) = v.as_str().filter(|n| !n.is_empty()) {
            if !out.iter().any(|o| o == name) {
                out.push(name.to_string());
            }
        }
    });
    out
}

fn each_track_name(settings: &mut Map<String, Value>, mut f: impl FnMut(&mut Value)) {
    if let Some(leader) = settings.get_mut("follows") {
        f(leader);
    }
    let row = settings.get_mut("learn").and_then(|l| l.get_mut("row"));
    for copy in row.and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(from) = copy.get_mut("from") {
            f(from);
        }
    }
}

/// #927: a source that an EARLIER restore call brought back names a leader that this call restores under another name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefFix {
    /// The follower, by source creation index.
    pub seq: usize,
    /// The name its settings hold.
    pub from: String,
    /// The name of the leader now.
    pub to: String,
}

/// The table of [`map_track_names`] for the tracks a restore of the service renamed ([`RestoreResult::renamed`]).
#[must_use]
pub fn renamed_names(renamed: &[(usize, String, String)]) -> HashMap<String, String> {
    renamed.iter().map(|(_, old, new)| (old.clone(), new.clone())).collect()
}

/// The settings of the tracks `names` as the service holds them now (N10), by track name: the answer of
/// `tracks_get_full` (#610: the archive outlives the service, so the Learn copies come with their vectors; the answer of
/// `tracks_get` shows them light, and a new service could not read a light entry) without the computed keys. The events,
/// segments and source are not in it. `None` when the service cannot answer (the caller keeps what it had).
pub fn settings_of(svc: &Service, sid: &str, names: &[String]) -> Option<Map<String, Value>> {
    let all = if switch("DS_ARA_ARCHIVE_FAULT").as_deref() == Some("light") {
        svc.tracks_get(sid).ok()? // the fault run: the archive keeps the answer of the track list as it is
    } else {
        svc.tracks_get_full(sid).ok()?
    };
    let mut out = Map::new();
    for n in names {
        if let Some(obj) = all["tracks"][n.as_str()].as_object() {
            let kept: Map<String, Value> = obj
                .iter()
                .filter(|(k, _)| !NOT_SETTINGS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            out.insert(n.clone(), Value::Object(kept));
        }
    }
    Some(out)
}

/// The settings to keep after a read (R1): a failed read (`fresh` is None) keeps the old map; a track that is
/// missing from the answer keeps its old entry; an entry leaves only with its track (`names`: the tracks of the
/// document now).
#[must_use]
pub fn merge_settings(
    old: &Map<String, Value>,
    fresh: Option<Map<String, Value>>,
    names: &[String],
) -> Map<String, Value> {
    let Some(fresh) = fresh else {
        return old.clone();
    };
    let mut out = Map::new();
    for n in names {
        if let Some(v) = fresh.get(n).or_else(|| old.get(n)) {
            out.insert(n.clone(), v.clone());
        }
    }
    out
}

/// The type a setting must have (the record keeps a key of another type in `extra`, where it would shadow
/// the setting): a text, an integer, a number or an object. A key of another type is not laid over.
fn setting_type_ok(key: &str, v: &Value) -> bool {
    match key {
        "role" | "role_source" | "role_match" | "color" | "mix_mode" | "follows" => v.is_string(),
        "note" => v.is_i64(),
        "volume_db" | "pan" => v.is_number(),
        _ => v.is_object(),
    }
}

/// The settings of an archive laid over `base` (the record a track gets from its layout, or from a guess)
/// (R2): only the keys of [`SETTINGS`], and the role keys only when the archive holds a role. When the
/// result is not a valid track record (a wrong type in a hostile archive) there is no overlay (`None`).
fn overlay_settings(base: &Value, settings: &Map<String, Value>) -> Option<Value> {
    overlay_settings_report(base, settings).map(|(v, _)| v)
}

/// [`overlay_settings`] and the copies of Learn marks it left out (#610): an archive entry of `learn.row` without vectors
/// (a light entry of an archive that an earlier build wrote; its `ref` names a store that this service does not have) is no
/// copy. The track is made without it, and the report names it as `<mark id> of <origin file>`. Nothing else of the track
/// is lost, and the page shows the "does not follow" hint for the audio file (the origin still holds the mark).
fn overlay_settings_report(base: &Value, settings: &Map<String, Value>) -> Option<(Value, Vec<String>)> {
    let mut left_out: Vec<String> = Vec::new();
    let has_role = settings.get("role").is_some_and(Value::is_string);
    let mut v = base.clone();
    for (k, val) in settings {
        if !SETTINGS.contains(&k.as_str()) || !setting_type_ok(k, val) {
            continue;
        }
        if !has_role && ["role", "note", "role_source", "role_match"].contains(&k.as_str()) {
            continue;
        }
        v[k.as_str()] = val.clone();
    }
    if let Some(row) = v
        .get_mut("learn")
        .and_then(|l| l.get_mut("row"))
        .and_then(Value::as_array_mut)
    {
        row.retain(|e| {
            let full = e.get("fps").is_some();
            if !full {
                left_out.push(format!(
                    "{} of {}",
                    e.get("id").and_then(Value::as_str).unwrap_or("?"),
                    e.get("from").and_then(Value::as_str).unwrap_or("?")
                ));
            }
            full
        });
        if row.is_empty() {
            if let Some(l) = v.get_mut("learn").and_then(Value::as_object_mut) {
                l.shift_remove("row");
            }
        }
    }
    serde_json::from_value::<Track>(v.clone())
        .is_ok()
        .then_some((v, left_out))
}

/// What a restore produced.
#[derive(Debug, Clone)]
pub struct RestoreResult {
    /// #930: a follower got its leader back: the events of the project are newer than `events`.
    pub relinked: bool,
    /// The events of every track as the open project holds them.
    pub events: Map<String, Value>,
    /// The tracks of the project.
    pub project_tracks: Vec<String>,
    /// The decode counter of the service after the restore (the gate: empty).
    pub decode_counts: HashMap<PathBuf, usize>,
    /// #610: the copies of Learn marks that the archive named without their vectors and the restore left out, as
    /// `<track>: <mark id> of <origin file>` (none for an archive of this build).
    pub dropped_copies: Vec<String>,
    /// #693: restored tracks that took another name because a live track of another source has the name:
    /// `(creation index of the source, name of the archive, name in the project)`.
    pub renamed: Vec<(usize, String, String)>,
    /// #797: the creation index of every restored source whose track took the role of its label (the stored role was not the user's and
    /// the label gives another one). Its hits are found again in the next round, once.
    pub redetect: Vec<usize>,
}

/// The service and the project of one document.
pub struct DocService {
    cache: PathBuf,
    id: String,
    svc: Option<Service>,
    sid: Option<String>,
    /// The tracks of the project in order: the track name and the creation index of its source.
    tracks: Vec<(String, usize)>,
    /// The events of every track as of the last round.
    events: Map<String, Value>,
    /// The source of every track by creation index (its regions and rate map the events
    /// back into the source).
    snaps: HashMap<usize, SourceSnapshot>,
    /// A source left the project: the tracks that are left need a round.
    dirty: bool,
    /// #797: the sources of restored tracks that took the role of their label: the next round with their audio finds the hits again
    /// (once; the round takes them out).
    role_redetect: std::collections::HashSet<usize>,
    /// F6: a repointed record is in the open project but the project was not saved yet (the save failed or is due).
    save_owed: bool,
    /// #586: a record was pointed at its new file and the call that did it ended with an error (the save was busy): the
    /// next call that ends well tells the page to read the project again, as the call that failed could not.
    reload_owed: bool,
    /// The test round that fails once (`DS_ARA_SCENARIO=fail-first-round`) has failed.
    failed_once: bool,
    /// How many rounds `DS_ARA_SCENARIO=fail-rounds:<n>` has failed.
    failed_rounds: usize,
    /// M1d4 (#578): the creation indexes of the sources whose tracks the next round analyses (a Retry of a failed track); `None`: every track.
    only: Option<Vec<usize>>,
    canceller: Canceller,
    /// The editor's way to the service (see [`PageHandle`]).
    page: std::sync::Arc<PageHandle>,
    /// A test aid: the next record changes of a changed source in a round fail (R2).
    pub fail_rewrites: usize,
    /// #577 (Q4): the settings that the archive holds for a source that has no result yet (F5). The first round makes the new
    /// record of that track and lays them over it, so the values of the session win over any start value.
    kept: HashMap<usize, Map<String, Value>>,
    /// #927: see [`DocService::fix_refs`].
    ref_fixes: Vec<RefFix>,
    /// #930: the followers that lost their leader because the host removed a file: the persistent ID of the follower
    /// to that of the leader. [`DocService::relink`] links them again when both files are back.
    lost_follows: HashMap<String, String>,
    /// #678: the detected list of every track by the creation index of its source: the times of the hits the last
    /// round gave (before the deletes of the user were removed again) and the deletes it carried. A source without
    /// an entry has no known deletes: its next round is a plain round with keep-my-edits.
    detected: HashMap<usize, Vec<f64>>,
    /// #692: the hash of the audio each detected list was made on (a source that has no entry has an unknown one).
    detected_on: HashMap<usize, u64>,
    /// #953: per source, the key of its track record as the last round left it ([`Service::reusable_analysis`]); a
    /// round that fails leaves the map empty.
    analysis_keys: HashMap<usize, String>,
    /// #678: the sources whose hits are those of other audio or of a failed round (the caller names them before a
    /// round): their detected list ends.
    new_audio: Vec<usize>,
}

/// The home folder of the service of a document: inside the document's folder, so inside
/// the cache folder. `DS_ARA_HOME_FAULT=1` puts it below the user's home instead (the
/// check's fault run of the home line).
fn home_of(cache: &Path, id: &str) -> PathBuf {
    if switch("DS_ARA_HOME_FAULT").as_deref() == Some("1") {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
            .join("Library")
            .join("Application Support")
            .join("DrumSpike")
    } else {
        folder_of(cache, id).join("service")
    }
}

/// #692: one analysis the page started: the track it analyses (`None`: all tracks of the project) and, for a re-analysis
/// of a selection, its range in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct PageJob {
    pub track: Option<String>,
    pub range: Option<(f64, f64)>,
}

/// The way the editor window reaches the service of a document (M1b2): a clone of the
/// service (it is one `Arc`, shared with the worker) and the log of its events. The worker
/// holds the `DocService` lock for a whole round, so the editor must never wait for that
/// lock: it asks this handle, which has a lock of its own that nobody holds for long.
#[derive(Default)]
pub struct PageHandle {
    svc: std::sync::Mutex<Option<Service>>,
    /// The sid of the document's open project (the editor and the worker ask whether a job of
    /// the page runs without taking the `DocService` lock).
    sid: std::sync::Mutex<Option<String>>,
    /// #568: a job of the page is queued or running as far as the shell saw (set at
    /// `analyze_start`, cleared when a status call answers `done`). The close of the last editor
    /// uses it to decide whether a watcher has to record the result of the job (the page can no
    /// longer do it); the watcher asks the service for the real state.
    page_job: std::sync::atomic::AtomicBool,
    /// #692: what the running jobs of the page analyse (an `analyze_start` or a `reanalyze_selection`); a job that
    /// answers `done` moves its entry to `ended`, where the worker takes it before the next sync.
    jobs: std::sync::Mutex<Vec<PageJob>>,
    /// #692 (path 3): the plugin changed the hit list of a track (a round, a restore) at this count; the page read the list
    /// of the track at this count. An edit by index is safe only on a list the page read after the last change.
    list_tick: std::sync::atomic::AtomicU64,
    list_changed: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    list_read: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    ended: std::sync::Mutex<Vec<PageJob>>,
    /// #745: the Compare view (see [`CompareState`]) and whether a round of the plugin runs (a swap waits for it).
    compare: std::sync::Mutex<CompareState>,
    round_active: std::sync::atomic::AtomicBool,
    /// The events of the service (`project-dirty`, `track-layer`) as a numbered log; the page
    /// reads them with its own number, so an editor that opens later misses none it needs.
    pub log: std::sync::Arc<drumspike_app::bridge::EventLog>,
}

/// #745: marks a round of the plugin as running for as long as it lives.
struct RoundGuard(std::sync::Arc<PageHandle>);

impl RoundGuard {
    fn new(page: &std::sync::Arc<PageHandle>) -> RoundGuard {
        page.round(true);
        RoundGuard(std::sync::Arc::clone(page))
    }
}

impl Drop for RoundGuard {
    fn drop(&mut self) {
        self.0.round(false);
    }
}

/// #745: the Compare switch of the page (as in Melodyne). `detected` holds, per track, the hits as the last round or job of the page
/// gave them (the hits the user placed by hand are not in it); `stash` holds the hits of the user while the service shows the
/// detected ones. While `on`, the service answers with the detected hits, so the lanes, the files of the delivery and the exports follow;
/// the archive and the notes read the stash (`compare_stash`), so a save never takes the detected hits for the work of the user.
#[derive(Default)]
pub struct CompareState {
    on: bool,
    detected: HashMap<String, Vec<Value>>,
    stash: HashMap<String, Value>,
}

/// The value of the fault switch of the Compare view (`DS_ARA_COMPARE_FAULT`), empty when none.
#[must_use]
pub fn compare_fault() -> String {
    switch("DS_ARA_COMPARE_FAULT").unwrap_or_default()
}

/// A hit that the user placed or kept by hand is not a detected hit.
fn is_hand_hit(e: &Value) -> bool {
    e.as_object().is_some_and(drumspike_app::edit::is_kept)
}

impl PageHandle {
    /// #745: the detected hits of a track after a round or a job of the page. `range`: only the hits inside it are new (a re-analysis
    /// of a selection); the rest of the old list stays.
    pub fn set_detected(&self, track: &str, events: &[Value], range: Option<(f64, f64)>) {
        let new: Vec<Value> = events.iter().filter(|e| !is_hand_hit(e)).cloned().collect();
        let mut c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        let first = c.detected.is_empty();
        let list = match (range, c.detected.get(track)) {
            (Some((a, b)), Some(old)) => {
                let inside = |e: &Value| e.get("t").and_then(Value::as_f64).is_some_and(|t| t >= a && t <= b);
                let mut l: Vec<Value> = old.iter().filter(|e| !inside(e)).cloned().collect();
                l.extend(new.into_iter().filter(|e| inside(e)));
                l.sort_by(|x, y| {
                    let t = |e: &Value| e.get("t").and_then(Value::as_f64).unwrap_or(0.0);
                    t(x).total_cmp(&t(y))
                });
                l
            }
            _ => new,
        };
        c.detected.insert(track.to_string(), list);
        drop(c);
        // #771: the page asks Compare once, when it starts; the first detected copy (a run of the page in a project that was restored
        // with none) is told to the page, or its switch stays dim
        if first && compare_fault() != "no-event" {
            self.log.push("plugin-compare", self.compare_json(""));
        }
    }

    /// #767: the detected copy of a track for the archive (`None`: the track has none).
    #[must_use]
    pub fn detected_copy(&self, track: &str) -> Option<Vec<Value>> {
        self.compare
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .detected
            .get(track)
            .cloned()
    }

    /// #767: the detected copy that the archive held comes back with the restore, so Compare works after the DAW opened the project
    /// again. (`DS_ARA_COMPARE_FAULT=no-restore`: the copy is dropped, the way of #745.)
    pub fn restore_detected(&self, track: &str, events: Vec<Value>) {
        if compare_fault() == "no-restore" {
            return;
        }
        let mut c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        c.detected.insert(track.to_string(), events);
    }

    /// #745: the track has no detected copy any more (its source is gone, or its round ended with an error).
    pub fn forget_detected(&self, track: &str) {
        let mut c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        c.detected.remove(track);
        c.stash.remove(track);
    }

    /// #745: true while the page shows the detected hits.
    #[must_use]
    pub fn compare_on(&self) -> bool {
        self.compare.lock().unwrap_or_else(|e| e.into_inner()).on
    }

    /// #745: the hits of the user of a track while Compare shows the detected ones (`None`: Compare is off, or the track was not swapped).
    /// The archive and the notes read them in place of the service.
    #[must_use]
    pub fn compare_stash(&self, track: &str) -> Option<Value> {
        let c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        if c.on {
            c.stash.get(track).cloned()
        } else {
            None
        }
    }

    /// #745: a round of the plugin starts (`true`) or ends: a swap does not start while one runs.
    pub(crate) fn round(&self, active: bool) {
        self.round_active.store(active, Ordering::SeqCst);
    }

    /// The state of the Compare view as the page reads it: `available` (some track has a detected copy), `on`, how many tracks the
    /// hand edits differ on (`edits`) and why the switch does nothing (`reason`).
    #[must_use]
    pub fn compare_json(&self, reason: &str) -> Value {
        let c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        let edits = c
            .stash
            .iter()
            .filter(|(t, mine)| c.detected.get(*t).is_none_or(|d| mine.as_array() != Some(d)))
            .count();
        json!({"available": !c.detected.is_empty(), "on": c.on, "tracks": c.detected.len(), "edits": edits, "reason": reason})
    }

    /// #745: switch the Compare view. On: every track with a detected copy swaps its hits for the detected ones (the hits of the user
    /// wait in the stash). Off: the stash goes back. Nothing is lost: an error on the way puts back what was swapped.
    ///
    /// # Errors
    ///
    /// `(status, text)`: 409 while a round or a job runs, 503 after the document closed, 500 when the service refuses a swap.
    pub fn compare_set(&self, on: bool) -> Result<Value, (u16, String)> {
        let (Some(svc), Some(sid)) = (self.service(), self.sid()) else {
            return Err((503, "the document of this editor is closed".into()));
        };
        let mut c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        if c.on == on {
            drop(c);
            return Ok(self.compare_json(""));
        }
        if on {
            if self.round_active.load(Ordering::SeqCst) || self.job_running() {
                drop(c);
                return Ok(self.compare_json("busy"));
            }
            if c.detected.is_empty() {
                drop(c);
                return Ok(self.compare_json("no-detected"));
            }
            let names: Vec<String> = c.detected.keys().cloned().collect();
            let mut done: Vec<(String, Value)> = Vec::new();
            for name in names {
                let step = (|| -> Result<Option<Value>, String> {
                    let Ok(ev) = svc.events_get(&sid, &name) else {
                        return Ok(None);
                    }; // a track the project no longer has
                    let mine = ev["events"].clone();
                    if compare_fault() != "no-swap" {
                        let shown = Value::Array(c.detected[&name].clone());
                        retry_busy(|| svc.events_set(&sid, &name, &shown)).map_err(err)?;
                    }
                    Ok(Some(mine))
                })();
                match step {
                    Ok(Some(mine)) => done.push((name, mine)),
                    Ok(None) => {}
                    Err(e) => {
                        for (n, mine) in done.into_iter().rev() {
                            let _ = retry_busy(|| svc.events_set(&sid, &n, &mine));
                        }
                        return Err((500, format!("Compare could not show the detected hits: {e}")));
                    }
                }
            }
            c.stash = done.into_iter().collect();
            c.on = true;
            let names: Vec<String> = c.stash.keys().cloned().collect();
            drop(c);
            self.mark_lists_changed(&names);
        } else {
            let names = self.compare_end_locked(&mut c, &svc, &sid);
            drop(c);
            self.mark_lists_changed(&names);
        }
        Ok(self.compare_json(""))
    }

    /// Put the hits of the user back (the lock of the state is held). Returns the tracks that were swapped. A track that is gone
    /// has nothing to put back. (`DS_ARA_COMPARE_FAULT=no-stash`: the hits of the user are not put back.)
    fn compare_end_locked(&self, c: &mut CompareState, svc: &Service, sid: &str) -> Vec<String> {
        let stash = std::mem::take(&mut c.stash);
        c.on = false;
        let mut names = Vec::new();
        for (name, mine) in stash {
            if compare_fault() != "no-stash" {
                let _ = retry_busy(|| svc.events_set(sid, &name, &mine));
            }
            names.push(name);
        }
        names
    }

    /// #745: the Compare view ends because the plugin changes the hits (a round starts, a restore): the hits of the user come back first,
    /// then the page is told. Does nothing while Compare is off.
    pub fn compare_end(&self, why: &str) {
        let (Some(svc), Some(sid)) = (self.service(), self.sid()) else {
            return;
        };
        let mut c = self.compare.lock().unwrap_or_else(|e| e.into_inner());
        if !c.on {
            return;
        }
        let names = self.compare_end_locked(&mut c, &svc, &sid);
        drop(c);
        self.mark_lists_changed(&names);
        self.log.push("plugin-compare", self.compare_json(why));
        self.log.push("plugin-reload", json!({"doc": "", "audio": []}));
    }
}

impl PageHandle {
    /// The service of the document, or `None` after the document closed.
    #[must_use]
    pub fn service(&self) -> Option<Service> {
        self.svc.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set_sid(&self, sid: Option<String>) {
        *self.sid.lock().unwrap_or_else(|e| e.into_inner()) = sid;
    }

    /// True while an analysis job of the project is queued or running (the app allows one job
    /// at a time, and a job blocks the removal of tracks). Takes no `DocService` lock.
    #[must_use]
    pub fn job_running(&self) -> bool {
        let (Some(svc), Some(sid)) = (
            self.service(),
            self.sid.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        ) else {
            return false;
        };
        matches!(svc.analyze_status(&sid)["state"].as_str(), Some("queued" | "running"))
    }

    /// The sid of the document's open project.
    #[must_use]
    pub fn sid(&self) -> Option<String> {
        self.sid.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// #568: the shell saw a job of the page start (`true`) or one answer `done` (`false`).
    pub fn note_page_job(&self, running: bool) {
        self.page_job.store(running, Ordering::SeqCst);
    }

    /// #692: the plugin changed the hit lists of these tracks (a round or a restore made new ones).
    pub fn mark_lists_changed(&self, tracks: &[String]) {
        if tracks.is_empty() {
            return;
        }
        let at = self.list_tick.fetch_add(1, Ordering::SeqCst) + 1;
        let mut m = self.list_changed.lock().unwrap_or_else(|e| e.into_inner());
        for t in tracks {
            m.insert(t.clone(), at);
        }
    }

    /// #692: the count to take BEFORE the page's read of a list starts (a change during the read leaves the list stale).
    #[must_use]
    pub fn list_count(&self) -> u64 {
        self.list_tick.load(Ordering::SeqCst)
    }

    /// #692: the page read the list of this track (`at` is the count taken before the read).
    pub fn note_list_read(&self, track: &str, at: u64) {
        let mut m = self.list_read.lock().unwrap_or_else(|e| e.into_inner());
        let e = m.entry(track.to_string()).or_insert(0);
        *e = (*e).max(at);
    }

    /// #692: the plugin changed the list of this track after the page read it last.
    #[must_use]
    pub fn list_is_stale(&self, track: &str) -> bool {
        let changed = self
            .list_changed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(track)
            .copied()
            .unwrap_or(0);
        changed
            > self
                .list_read
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(track)
                .copied()
                .unwrap_or(0)
    }

    /// #692: a job of the page started: the tracks it analyses (`None`: all) and, for a selection, its range.
    pub fn note_page_job_start(&self, job: PageJob) {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).push(job);
    }

    /// #692: the jobs of the page that ran answered `done`.
    pub fn note_page_job_done(&self) {
        let mut j = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        self.ended
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(std::mem::take(&mut *j));
    }

    /// #692: the jobs of the page that ended since the last call (the worker's sync takes them).
    pub fn take_ended_jobs(&self) -> Vec<PageJob> {
        std::mem::take(&mut *self.ended.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// #568: a job of the page may still be queued or running (the cheap shell hint; the watcher
    /// asks the service for the real state before it records).
    #[must_use]
    pub fn page_job_maybe(&self) -> bool {
        self.page_job.load(Ordering::SeqCst)
    }

    pub(crate) fn set(&self, svc: Option<Service>) {
        *self.svc.lock().unwrap_or_else(|e| e.into_inner()) = svc;
    }
}

/// The page handle of an editor whose plugin instance is bound to no ARA document (a host
/// without ARA): a service of its own with no project, its home below the cache folder.
#[must_use]
pub fn unbound_page(cache: &Path) -> std::sync::Arc<PageHandle> {
    let page = std::sync::Arc::new(PageHandle::default());
    let svc = Service::new(ServiceConfig::from_env(Path::new("/")));
    let home = cache.join("editor-unbound");
    svc.stop_recording_recent(); // #959: nothing in the plugin needs the recent list; its write costs a full fsync
    svc.set_home(home.join("service"));
    svc.set_projects_dir(home.join("projects"));
    let log = std::sync::Arc::clone(&page.log);
    svc.set_emitter(std::sync::Arc::new(move |name: &str, payload: Value| {
        log.push(name, payload)
    }));
    page.set(Some(svc));
    page
}

/// A new service with its home inside the document's folder; its events go to the log of
/// the page handle, and the handle holds a clone of it.
fn make_service(cache: &Path, id: &str, page: &PageHandle) -> Service {
    let svc = Service::new(ServiceConfig::from_env(Path::new("/")));
    SERVICES_MADE.fetch_add(1, Ordering::SeqCst);
    svc.stop_recording_recent(); // #959: nothing in the plugin needs the recent list; its write costs a full fsync
    point_service(&svc, cache, id);
    let log = std::sync::Arc::clone(&page.log);
    svc.set_emitter(std::sync::Arc::new(move |name: &str, payload: Value| {
        log.push(name, payload)
    }));
    page.set(Some(svc.clone()));
    svc
}

/// Point the service at the folder of the document: its home (the app data of the service) and the
/// default folder of new projects (never used: the plugin writes the document itself).
fn point_service(svc: &Service, cache: &Path, id: &str) {
    svc.set_home(home_of(cache, id));
    svc.set_projects_dir(folder_of(cache, id).join("projects"));
}

/// How the thread that destroys a controller reaches the running job of its project: the
/// worker holds the document while it analyses.
#[derive(Clone, Default)]
pub struct Canceller(
    std::sync::Arc<std::sync::Mutex<Option<(Service, String)>>>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
);

impl Canceller {
    /// Ask the running analysis of the project to stop. The flag stays set: a round that has
    /// not started its analysis yet sees it and ends at once.
    pub fn cancel(&self) {
        self.1.store(true, Ordering::SeqCst);
        let live = self.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some((svc, sid)) = live {
            let _ = svc.job_cancel(&sid);
        }
    }

    fn cancelled(&self) -> bool {
        self.1.load(Ordering::SeqCst)
    }

    fn set(&self, live: Option<(Service, String)>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = live;
    }
}

/// A job of the page may start between the worker's check and its call (S1): the app answers
/// 409. The call is tried again for at most 1 s (R4: the worker holds the document lock meanwhile);
/// a 409 after that goes back to the worker, which puts the round or the removal back in the
/// queue like a job of the page.
fn retry_busy<T>(f: impl FnMut() -> Result<T, drumspike_app::AppError>) -> Result<T, drumspike_app::AppError> {
    call_busy(true, f)
}

/// [`retry_busy`] with the choice (#586): `retry` false makes ONE try and gives a 409 back at once. The repair of a
/// restored track uses that: it runs on the worker with the service lock held, so it must never sleep there; the
/// worker plans the next try itself, 100 ms later.
fn call_busy<T>(
    retry: bool,
    mut f: impl FnMut() -> Result<T, drumspike_app::AppError>,
) -> Result<T, drumspike_app::AppError> {
    let mut tries = 0;
    loop {
        #[cfg(test)]
        let answer = busy_test::call(&mut f);
        #[cfg(not(test))]
        let answer = f();
        match answer {
            Err(e)
                if retry
                    && e.code == 409
                    && tries < 10
                    && switch("DS_ARA_ROUND_FAULT").as_deref() != Some("no-page-wait") =>
            {
                tries += 1;
                #[cfg(test)]
                busy_test::SLEEPS.with(|c| c.set(c.get() + 1));
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// The test seam of the busy path: a service call that answers 409 as often as a test says (this thread only).
#[cfg(test)]
pub(crate) mod busy_test {
    use std::cell::Cell;
    thread_local! {
        /// Calls that still answer 409 (`u32::MAX`: for ever).
        pub static FORCE_BUSY: Cell<u32> = const { Cell::new(0) };
        /// Calls that pass before the forced answers begin.
        pub static SKIP: Cell<u32> = const { Cell::new(0) };
        /// Calls made (also the forced ones).
        pub static CALLS: Cell<u32> = const { Cell::new(0) };
        /// Sleeps of the retry loop.
        pub static SLEEPS: Cell<u32> = const { Cell::new(0) };
    }

    pub fn call<T>(f: &mut impl FnMut() -> Result<T, drumspike_app::AppError>) -> Result<T, drumspike_app::AppError> {
        CALLS.with(|c| c.set(c.get() + 1));
        if SKIP.with(|k| {
            let n = k.get();
            k.set(n.saturating_sub(1));
            n > 0
        }) {
            return passed(f());
        }
        let busy = FORCE_BUSY.with(|b| {
            let n = b.get();
            if n > 0 && n != u32::MAX {
                b.set(n - 1);
            }
            n > 0
        });
        if busy {
            return Err(drumspike_app::AppError::conflict("a job of the page is running"));
        }
        passed(f())
    }

    fn passed<T>(answer: Result<T, drumspike_app::AppError>) -> Result<T, drumspike_app::AppError> {
        if answer.is_ok() {
            AFTER.with_borrow(|a| a.iter().for_each(|a| a()));
        }
        answer
    }

    pub fn reset(force: u32) {
        reset_after(0, force);
    }

    thread_local! {
        /// Runs after every call that passed: what a page command on another thread can meet there.
        #[allow(clippy::type_complexity)]
        pub static AFTER: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    }

    /// The first `skip` calls pass, then `force` calls answer 409.
    pub fn reset_after(skip: u32, force: u32) {
        SKIP.with(|k| k.set(skip));
        FORCE_BUSY.with(|b| b.set(force));
        CALLS.with(|c| c.set(0));
        SLEEPS.with(|c| c.set(0));
    }
}

/// The app answers a track it does not have with a 400 "unknown track" (a 404 for a project it
/// does not have).
fn is_missing_track(e: &drumspike_app::AppError) -> bool {
    e.code == 404 || (e.code == 400 && e.message.contains("unknown track"))
}

/// #693: a track name that no name of `taken` has (compared without case, as the project does): `base`, else `base_2`,
/// `base_3` ...
#[must_use]
pub fn distinct_track_name(base: &str, taken: &[String]) -> String {
    let used = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    let mut name = base.to_string();
    let mut k = 1;
    while used(&name) {
        k += 1;
        name = format!("{base}_{k}");
    }
    name
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl DocService {
    /// The service of a new document (made with the document controller).
    #[must_use]
    pub fn new(cache: PathBuf, id: String) -> DocService {
        let page = std::sync::Arc::new(PageHandle::default());
        let svc = make_service(&cache, &id, &page);
        DocService {
            cache,
            id,
            svc: Some(svc),
            sid: None,
            tracks: Vec::new(),
            events: Map::new(),
            snaps: HashMap::new(),
            dirty: false,
            role_redetect: std::collections::HashSet::new(),
            save_owed: false,
            reload_owed: false,
            failed_once: false,
            failed_rounds: 0,
            only: None,
            canceller: Canceller::default(),
            page,
            fail_rewrites: 0,
            kept: HashMap::new(),
            ref_fixes: Vec::new(),
            lost_follows: HashMap::new(),
            detected: HashMap::new(),
            detected_on: HashMap::new(),
            analysis_keys: HashMap::new(),
            new_audio: Vec::new(),
        }
    }

    /// #678: the detected lists that the archive held, by creation index (after [`Self::restore`], which forgets the
    /// old ones): the deletes of the user hold across a save and a restore.
    pub fn keep_detected(&mut self, detected: HashMap<usize, Vec<f64>>) {
        self.detected = detected;
    }

    /// #686: the detected lists of the sources a merge restore brought back; the lists of the live sources stay.
    pub fn add_detected(&mut self, detected: HashMap<usize, Vec<f64>>) {
        self.detected.extend(detected);
    }

    /// #678: the sources whose stored hits are not the result of an analysis of their audio of now (other audio
    /// after a restore, a round that ended with an error): the next round ends their deletes.
    pub fn new_audio_sources(&mut self, seqs: Vec<usize>) {
        self.new_audio = seqs;
    }

    /// #577 (Q4, S7, S8): the settings that the document holds for a source (by its creation index) that has no track in the project yet: a source
    /// the archive holds with no result, or a source whose track record was lost in a round (`forget_track`). The caller replaces the whole map
    /// before each round; `analyse` lays an entry over the new record of exactly that source and drops the entries of sources that are gone.
    /// A source that is not in the map (a new clip, a source that the DAW removed and made again) gets the user defaults.
    pub fn only_sources(&mut self, only: Option<Vec<usize>>) {
        self.only = only;
    }

    /// #927: the names to change in the tracks of earlier restore calls; the next restore does it.
    pub fn fix_refs(&mut self, fixes: Vec<RefFix>) {
        self.ref_fixes = fixes;
    }

    pub fn keep_settings(&mut self, kept: HashMap<usize, Map<String, Value>>) {
        self.kept = kept;
    }

    /// The handle the editor window uses to reach the service without the document lock.
    #[must_use]
    pub fn page_handle(&self) -> std::sync::Arc<PageHandle> {
        std::sync::Arc::clone(&self.page)
    }

    /// The handle that cancels the running job from another thread.
    #[must_use]
    pub fn canceller(&self) -> Canceller {
        self.canceller.clone()
    }

    /// The document id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The folder of the document.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        folder_of(&self.cache, &self.id)
    }

    /// The project folder of the document.
    #[must_use]
    pub fn project_dir(&self) -> PathBuf {
        self.folder().join("project")
    }

    /// The home folder of the service.
    #[must_use]
    pub fn home(&self) -> PathBuf {
        self.svc
            .as_ref()
            .and_then(Service::home)
            .unwrap_or_else(|| self.folder().join("service"))
    }

    /// The tracks of the project, in order.
    #[must_use]
    pub fn track_names(&self) -> Vec<String> {
        self.tracks.iter().map(|(n, _)| n.clone()).collect()
    }

    /// The track of a source (by its creation index).
    #[must_use]
    pub fn track_of(&self, seq: usize) -> Option<String> {
        self.tracks.iter().find(|(_, s)| *s == seq).map(|(n, _)| n.clone())
    }

    /// Take the id the archive stored (a restore): the document keeps that folder from now
    /// on. The project of the old id, when it was open, is closed first.
    pub fn set_id(&mut self, id: &str) {
        if id == self.id {
            return;
        }
        self.close_project();
        self.id = id.to_string();
        // the service stays the one made with the controller; its home follows the id
        if let Some(svc) = &self.svc {
            point_service(svc, &self.cache, id);
        }
    }

    fn service(&self) -> Result<Service, String> {
        self.svc.clone().ok_or_else(|| "the document is closed".to_string())
    }

    /// Open the project of the document (an empty one when the folder has none yet).
    fn ensure_open(&mut self) -> Result<String, String> {
        if let Some(sid) = &self.sid {
            return Ok(sid.clone());
        }
        let svc = self.service()?;
        let dir = self.project_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let doc_path = document_path(&dir);
        if !doc_path.exists() {
            write_document(&empty_document(&dir), &doc_path).map_err(|e| format!("{}: {e}", doc_path.display()))?;
        }
        let opened = svc.project_open(&dir.display().to_string()).map_err(err)?;
        let sid = opened["sid"].as_str().unwrap_or_default().to_string();
        self.sid = Some(sid.clone());
        self.page.set_sid(Some(sid.clone()));
        self.canceller.set(Some((svc, sid.clone())));
        Ok(sid)
    }

    /// The names the tracks of a round get: the file stem, made unique within the project.
    fn names_for(&self, sources: &[SourceSnapshot]) -> Vec<String> {
        let mut taken: Vec<String> = self.tracks.iter().map(|(n, _)| n.to_lowercase()).collect();
        let mut out = Vec::with_capacity(sources.len());
        for (i, s) in sources.iter().enumerate() {
            let base = safe_name(&stem_of(&s.name), self.tracks.len() + i);
            let mut name = base.clone();
            let mut k = 1;
            while taken.contains(&name.to_lowercase()) {
                k += 1;
                name = format!("{base}_{k}");
            }
            taken.push(name.to_lowercase());
            out.push(name);
        }
        out
    }

    /// M1b10: a source whose only change is the role that its DAW name gives is no change when the track
    /// record would keep its role: the user set it (`role_source` is `user`) or it is the role already. The
    /// new snapshot is kept at once, so such a name starts no analysis (the touch ends as a round that does
    /// nothing). The record is read with `tracks_get`; when it cannot be read the source stays changed.
    fn without_role_noops<'a>(&mut self, changed: Vec<&'a SourceSnapshot>) -> Vec<&'a SourceSnapshot> {
        let role_only =
            |me: &DocService, s: &SourceSnapshot| me.snaps.get(&s.seq).is_some_and(|old| old.same_but_label(s));
        if !changed.iter().any(|s| role_only(self, s)) {
            return changed;
        }
        let (Some(sid), Some(svc)) = (self.sid.clone(), self.svc.clone()) else {
            return changed;
        };
        let Ok(all) = svc.tracks_get(&sid) else {
            return changed;
        };
        let mut keep = Vec::with_capacity(changed.len());
        for s in changed {
            if role_only(self, s) {
                let track = self.tracks.iter().find(|(_, q)| *q == s.seq).map(|(n, _)| n.clone());
                let rec = track.as_ref().map(|n| &all["tracks"][n.as_str()]);
                let blocked = rec.is_some_and(|r| {
                    (r["role_source"].as_str() == Some("user")
                        && switch("DS_ARA_NAMES_FAULT").as_deref() != Some("role-hand"))
                        || s.label_role().is_none_or(|new| r["role"].as_str() == Some(new))
                });
                if blocked {
                    self.snaps.insert(s.seq, s.clone());
                    continue;
                }
            }
            keep.push(s);
        }
        keep
    }

    /// One analysis round over the sources of the document in `snaps` (every source that took
    /// part in an analysis, with a fresh snapshot): a source without a track gets one (a
    /// source is one track for its life, keyed by its creation index, so a retry never makes
    /// a second track), a source whose regions or properties changed gets its track record
    /// made again, then the tracks whose audio is here are analysed together, the events of
    /// every track are read and the project is saved.
    ///
    /// The rule: whenever the set of analysed tracks of a document changes, the result of all
    /// tracks is the result of one analysis of all those tracks together (the service
    /// reference). The session steps of the service (cross bleed, ghost gate, tom bleed,
    /// flam) run over the tracks of one job only, so a job over the new tracks alone would
    /// never let a track see the other microphones. The decode is cached by the service.
    /// #953: a track that no session step can change, and that is as the last round left it, is
    /// not analysed again (`reused`): its analysis would give the same hits.
    ///
    /// A track whose audio is not here (a track restored from the archive whose source the
    /// host has not delivered again, or a WAV that is not the one the reader wrote) is left
    /// out and named in `skipped`: the result is partial and says so. A track the service
    /// cannot analyse is named in `errors` and has no events and no notes.
    ///
    /// Without `force` the round does nothing when nothing changed (`ran` is false).
    ///
    /// # Errors
    ///
    /// A message when the project cannot be opened, a track cannot be added, the service
    /// refuses the analysis or the analysis is cancelled. The tracks stay; the next round
    /// takes them again.
    pub fn analyse(&mut self, snaps: &[SourceSnapshot], force: bool) -> Result<JobResult, String> {
        // #959: the service verifies every source several times in one round; a file that is younger than the settle time of
        // the head cache is hashed once per round
        let _memo = drumspike_core::project::head_memo_scope();
        let started = std::time::Instant::now();
        // #745: a round reads the hits of the user from the service and publishes them, so the Compare view ends first: the hits of the
        // user are back in the service, and a Compare switch of the page waits until the round is over
        let _round = RoundGuard::new(&self.page);
        self.page.compare_end("a round of the plugin started: Compare is off");
        // M1d4: a Retry names the sources it is for; the other tracks are not analysed again (the fault run `retry-all-tracks` ignores it)
        let only = self
            .only
            .take()
            .filter(|_| switch("DS_ARA_FIRSTOPEN_FAULT").as_deref() != Some("retry-all-tracks"));
        let new_audio = std::mem::take(&mut self.new_audio);
        if self.canceller.cancelled() {
            return Err("the analysis was cancelled before it started".into());
        }
        if switch("DS_ARA_SERVICE_FAULT").as_deref() == Some("per-job") {
            // the fault run: a new service for every job (the M1a way)
            self.close_service();
            self.svc = Some(make_service(&self.cache, &self.id, &self.page));
        }
        // F6 (#582): a restored track whose audio is read now gets the record of the new cache file first
        // (the round may find nothing else to do, and an analysis of an offline track fails)
        let ready: Vec<(usize, PathBuf)> = snaps
            .iter()
            .filter(|s| s.ready && s.audio_problem().is_none())
            .map(|s| (s.seq, s.wav.clone()))
            .collect();
        let mut repair_error = None;
        if !ready.is_empty() && self.snaps.values().any(|o| !o.ready) {
            match self.repoint(&ready) {
                Ok(_) => {}
                // a job of the page is running: the round is deferred like any other 409
                Err(e) if e.starts_with("409") => return Err(e),
                // anything else: the round goes on (the track may be analysed by another record); the report says so
                Err(e) => repair_error = Some(e),
            }
        }
        let duplicate = switch("DS_ARA_RETRY_FAULT").as_deref() == Some("duplicate");
        let known: Vec<usize> = self.tracks.iter().map(|(_, s)| *s).collect();
        let new: Vec<&SourceSnapshot> = snaps.iter().filter(|s| duplicate || !known.contains(&s.seq)).collect();
        let changed: Vec<&SourceSnapshot> = snaps
            .iter()
            .filter(|s| !duplicate && self.snaps.get(&s.seq).is_some_and(|old| !old.same_as(s)))
            .collect();
        let changed = self.without_role_noops(changed);
        // #797: a restored track that took the role of its label has its hits found again in the first round that has its audio:
        // this round (it runs even when nothing else changed). The mark is taken here, once; a source with no audio keeps it.
        let redo: Vec<usize> = snaps
            .iter()
            .filter(|s| self.role_redetect.contains(&s.seq) && s.audio_problem().is_none())
            .map(|s| s.seq)
            .collect();
        for seq in &redo {
            self.role_redetect.remove(seq);
        }
        if !redo.is_empty() {
            self.dirty = true; // until the round has run to its end
        }
        if !force && new.is_empty() && changed.is_empty() && !self.dirty {
            let mut idle = JobResult::noop(self.track_names());
            idle.repair_error = repair_error;
            return Ok(idle);
        }
        // #678: a delete ends with the audio it was made on (a new generation, another length or rate), with a
        // source the caller names (other audio after a restore, a failed round) and with a Retry of the track
        for s in snaps {
            // #692 (path 2): a content update of the host with the same samples (undo of an audio edit, a relink to the
            // same file) makes a new generation but the same hash: the audio is the same, the deletes stay
            let same_samples = s.content.is_some()
                && switch("DS_ARA_DELETES_FAULT").as_deref() != Some("no-hash")
                && self.snaps.get(&s.seq).is_some_and(|old| old.content == s.content);
            let other_audio = self.snaps.get(&s.seq).is_some_and(|old| {
                (old.audio_gen != s.audio_gen && !same_samples)
                    || old.sample_count != s.sample_count
                    || old.sample_rate != s.sample_rate
            });
            if other_audio {
                self.detected.remove(&s.seq);
            }
        }
        for seq in new_audio.iter() {
            self.detected.remove(seq);
        }
        // a Retry of a track (#692, path 2) ends its deletes only when the audio is not the one its list was made on
        for seq in only.iter().flatten() {
            let on = self.detected_on.get(seq).copied();
            let now = snaps.iter().find(|s| s.seq == *seq).and_then(|s| s.content);
            if on.is_none() || on != now || switch("DS_ARA_DELETES_FAULT").as_deref() == Some("no-hash") {
                self.detected.remove(seq);
            }
        }
        // #953: taken here, so a round that does not run to its end leaves no key
        let keys_before = std::mem::take(&mut self.analysis_keys);
        let sid = self.ensure_open()?;
        let svc = self.service()?;
        if switch("DS_ARA_TRACKS_FAULT").as_deref() == Some("forget") && !self.tracks.is_empty() {
            // the fault run: the earlier tracks leave the project (the M1a way)
            let names = self.track_names();
            svc.tracks_remove(&sid, &names, false).map_err(err)?;
            self.tracks.clear();
            self.events.clear();
            self.detected.clear();
        }
        let dir = self.project_dir();
        // #840: only the clips of sources that are here changed (a trim, a split, a tempo change of the host): the track records
        // and the hits stay (#845), the round only takes the new regions for the notes and the export, with no analysis.
        // `DS_ARA_TRIM_FAULT=analyse` (the check's fault run) analyses all tracks again, as before; the cut segments of
        // `DS_ARA_CUT_FAULT=segments` depend on the regions and are analysed again too.
        let regions_only = !force
            && new.is_empty()
            && !changed.is_empty()
            && redo.is_empty()
            && only.is_none()
            && new_audio.is_empty()
            && !self.dirty
            && switch("DS_ARA_TRIM_FAULT").as_deref() != Some("analyse")
            && switch("DS_ARA_CUT_FAULT").as_deref() != Some("segments")
            // the fault run of editor-regions-keep drops the hand data in the rebuild of the record: it takes that path
            && switch("DS_ARA_EDITOR_FAULT").as_deref() != Some("drop-track-data")
            && changed
                .iter()
                .all(|s| s.audio_problem().is_none() && self.snaps.get(&s.seq).is_some_and(|old| old.same_audio(s)));
        // a changed source: its track record is made again (the new segments), in its place
        for s in changed.iter().filter(|_| !regions_only) {
            let Some(at) = self.tracks.iter().position(|(_, seq)| *seq == s.seq) else {
                continue;
            };
            if s.audio_problem().is_some() {
                // a track without audio here (restored, not delivered yet) keeps its stored
                // events: its record is not made again (that would drop them); the notes
                // follow the new regions through the snapshot
                continue;
            }
            let name = self.tracks[at].0.clone();
            // M1: the track record is made again with the new segments, and EVERYTHING the user
            // set on the track stays: the record is changed where it is (hits, role, note, mix,
            // params, Learn data, layer, follow, every other key), and only its `segments` and
            // `source` are replaced by the new ones. Hits that now lie outside the new regions
            // stay in the event list (as the app keeps them); the notes leave them out.
            // One call that keeps the track in the project: a page command on the request thread
            // takes no lock of this service and must never find the track gone.
            let fresh = serde_json::to_value(track_layout(s, &dir)).unwrap_or(Value::Null);
            let drop_data = switch("DS_ARA_EDITOR_FAULT").as_deref() == Some("drop-track-data");
            let change = |obj: &mut Map<String, Value>| {
                if drop_data {
                    // the fault run: the old behaviour, the hand data are gone
                    *obj = fresh.as_object().cloned().unwrap_or_default();
                    return;
                }
                // what the analysis of this round writes again (the audio may have changed)
                for key in ["sr", "n_samples", "duration"] {
                    obj.remove(key);
                }
                for key in ["segments", "source"] {
                    match fresh.get(key) {
                        Some(v) => {
                            obj.insert(key.to_string(), v.clone());
                        }
                        None => {
                            obj.remove(key);
                        }
                    }
                }
                // M1b10: the DAW name gives another role than the track has, and the user did not
                // set the role (`role_source` is `user` only for a role set by hand in the page):
                // the role is guessed again, with its default note when the note is still the
                // default note of the old role
                apply_label_role(obj, s);
            };
            let changed_record = if self.fail_rewrites > 0 {
                self.fail_rewrites -= 1;
                Err(drumspike_app::AppError::internal("test: the record is refused"))
            } else {
                retry_busy(|| svc.tracks_rewrite(&sid, &name, change))
            };
            match changed_record {
                Ok(()) => {}
                Err(e) if is_missing_track(&e) => {
                    // R2: the project has no such track (it went behind the plugin's back): the
                    // source is a new track at the next round
                    self.forget_track(&name, s.seq);
                    return Err(format!(
                        "the track {name} is not in the project any more; it is made again at the next round"
                    ));
                }
                // a busy service: the code stays in front, the round is deferred
                Err(e) if e.code == 409 => return Err(err(e)),
                // R2: the old record stays, and the next round sees the change again
                Err(e) => {
                    return Err(format!(
                        "the new record of {name} was refused ({e}); the old record stays"
                    ))
                }
            }
            if drop_data {
                self.events.shift_remove(&name);
            }
        }
        let new_sources: Vec<SourceSnapshot> = new.iter().map(|s| (*s).clone()).collect();
        let names = self.names_for(&new_sources);
        // a new track takes its place by the creation index of its source, so the order of the
        // project (and of the events) is the order of the sources however the requests came
        let mut placed: Vec<(String, usize)> = self.tracks.clone();
        let mut rows: Vec<Value> = Vec::with_capacity(new_sources.len());
        let mut track_of = HashMap::new();
        let mut role_audio: Vec<(String, usize, Option<String>)> = Vec::new();
        // #577: ONE snapshot of the user defaults for the round, and the notes the tracks of each role use now
        if switch("DS_ARA_DEFAULTS_FAULT").as_deref() != Some("keep-gone") {
            self.kept.retain(|seq, _| snaps.iter().any(|s| s.seq == *seq)); // S7: a removed source leaves no values behind
        }
        let defaults = crate::userdefaults::current();
        let mut used: HashMap<String, Vec<i64>> = HashMap::new();
        if let Ok(all) = svc.tracks_get(&sid) {
            for (_, tr) in all["tracks"].as_object().into_iter().flatten() {
                if let (Some(r), Some(n)) = (tr["role"].as_str(), tr["note"].as_i64()) {
                    used.entry(r.to_string()).or_default().push(n);
                }
            }
        }
        let mut fresh: Vec<bool> = Vec::new();
        let mut dropped_copies: Vec<String> = Vec::new();
        for (s, name) in new_sources.iter().zip(&names) {
            let at = placed.iter().position(|(_, q)| *q > s.seq).unwrap_or(placed.len());
            placed.insert(at, (name.clone(), s.seq));
            let (track, bytes) = make_track_audited(s, &dir);
            if let Some(b) = bytes {
                role_audio.push((name.clone(), b, track.role_source.as_ref().and(track.role.clone())));
            }
            let mut record = serde_json::to_value(track).unwrap_or(Value::Null);
            let is_kept = self.kept.contains_key(&s.seq);
            fresh.push(!is_kept);
            // #577 (Q4): a source that the archive held with no result: the settings of the session win over the new record
            // (`DS_ARA_DEFAULTS_FAULT=lose-kept` is the fault run: they are dropped, as main did)
            if let Some(kept) = self.kept.remove(&s.seq) {
                if switch("DS_ARA_DEFAULTS_FAULT").as_deref() != Some("lose-kept") {
                    if let Some((v, left)) = overlay_settings_report(&record, &kept) {
                        dropped_copies.extend(left.into_iter().map(|l| format!("{name}: {l}")));
                        record = v;
                    }
                }
            }
            rows.push(json!({"name": name, "index": at, "order_index": at, "track": record}));
            track_of.insert(s.seq, name.clone());
        }
        // #577: the user defaults reach NEW tracks only (a source that the archive held keeps its session values), one after the other in
        // the order of the DAW tracks, so several new toms take the notes of the list in turn
        let mut order: Vec<usize> = (0..new_sources.len()).collect();
        order.sort_by_key(|&i| (new_sources[i].order, new_sources[i].seq));
        for i in order {
            if !fresh[i] {
                continue;
            }
            let role = rows[i]["track"]["role"].as_str().unwrap_or("other").to_string();
            let mut record = rows[i]["track"].clone();
            apply_defaults(&mut record, &role, &defaults, &mut used);
            rows[i]["track"] = record;
        }
        if !rows.is_empty() {
            svc.tracks_restore(&sid, &Value::Array(rows)).map_err(err)?;
        }
        self.tracks = placed;
        for s in snaps {
            // a changed source without audio here keeps its old snapshot: its track record is
            // not made again now, so the change must still be seen when the audio comes
            let keep_old = s.audio_problem().is_some() && self.snaps.get(&s.seq).is_some_and(|old| !old.same_as(s));
            if !keep_old {
                self.snaps.insert(s.seq, s.clone());
            }
        }
        self.dirty = true; // until a round has run to its end
        self.relink(); // #930: a leader can come back as a new source
        if switch("DS_ARA_SCENARIO").as_deref() == Some("slow-setup") {
            // the check's scenario: a slow setup, so a cancel arrives before the analysis starts
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        if switch("DS_ARA_SCENARIO").as_deref() == Some("fail-first-round") && !self.failed_once {
            self.failed_once = true;
            return Err("test: the round fails once".into());
        }
        // `fail-rounds:<n>`: the first n rounds fail (the automatic retry of the plugin)
        if let Some(n) =
            switch("DS_ARA_SCENARIO").and_then(|v| v.strip_prefix("fail-rounds:").and_then(|n| n.parse::<usize>().ok()))
        {
            if self.failed_rounds < n {
                self.failed_rounds += 1;
                return Err(format!("test: round {} of {n} fails", self.failed_rounds));
            }
        }
        // the tracks of the round: every track whose audio is here (the fault run brings
        // back the M1a way: the new tracks only)
        let only_new = switch("DS_ARA_ROUND_FAULT").as_deref() == Some("new-only");
        let mut analysed: Vec<String> = Vec::new();
        let mut reused: Vec<String> = Vec::new();
        let mut skipped: Vec<(String, String)> = Vec::new();
        // the fault runs of the trim and of the cut segments analyse all tracks
        let keys_now = if switch("DS_ARA_TRIM_FAULT").as_deref() == Some("analyse")
            || switch("DS_ARA_CUT_FAULT").as_deref() == Some("segments")
        {
            HashMap::new()
        } else {
            svc.reusable_analysis(&sid).map_err(err)?
        };
        for (name, seq) in self.tracks.iter().filter(|_| !regions_only) {
            if only_new && !names.contains(name) {
                continue;
            }
            if only.as_ref().is_some_and(|o| !o.contains(seq)) {
                continue;
            }
            match self.snaps.get(seq).map(SourceSnapshot::audio_problem) {
                Some(None) => {
                    let same = !new_audio.contains(seq)
                        && !redo.contains(seq)
                        && !changed.iter().any(|s| s.seq == *seq)
                        && keys_now.get(name).is_some_and(|k| keys_before.get(seq) == Some(k))
                        // no delete and no other hand on the hits: they are the detected ones
                        && match self.detected.get(seq) {
                            Some(d) => {
                                let ev = svc.events_get(&sid, name).map_err(err)?;
                                same_times(d, &times_of(ev["events"].as_array().map_or(&[][..], Vec::as_slice)))
                            }
                            None => false,
                        };
                    if same {
                        reused.push(name.clone());
                    } else {
                        analysed.push(name.clone());
                    }
                }
                Some(Some(why)) => skipped.push((name.clone(), why.to_string())),
                None => skipped.push((name.clone(), "no source".to_string())),
            }
        }
        let mut errors: Vec<(String, String)> = Vec::new();
        let mut deletes_kept: Vec<(String, usize)> = Vec::new();
        if !analysed.is_empty() {
            if self.canceller.cancelled() {
                return Err("the analysis was cancelled before it started".into());
            }
            // F1: a round keeps the hits the user placed in the page (the app's own
            // "keep my edits": they stay in the new events and win within 20 ms over the
            // detected ones). `DS_ARA_EDITOR_FAULT=drop-edits` brings back the plain analysis.
            let keep = switch("DS_ARA_EDITOR_FAULT").as_deref() != Some("drop-edits");
            // #678: the user's events before the round: what is not in them of the detected list is a delete
            let mut user: HashMap<String, Vec<f64>> = HashMap::new();
            for name in &analysed {
                let ev = svc.events_get(&sid, name).map_err(err)?;
                user.insert(
                    name.clone(),
                    times_of(ev["events"].as_array().map_or(&[][..], Vec::as_slice)),
                );
            }
            retry_busy(|| svc.analyze_start_keep(&sid, Some(analysed.clone()), None, None, None, keep, false))
                .map_err(err)?;
            let mut idle_since: Option<std::time::Instant> = None;
            let st = loop {
                let st = svc.analyze_status(&sid);
                if self.canceller.cancelled() {
                    let _ = svc.job_cancel(&sid);
                }
                match st["state"].as_str() {
                    Some("done") => break st,
                    // the service has no such state today (a cancelled job ends as `done`
                    // with per-track states); the arm stays so a later service that has one
                    // ends the round instead of polling for ever
                    Some("cancelled" | "cancelling") => return Err("the analysis was cancelled".into()),
                    Some("idle") => {
                        // a job that never shows up: not for ever
                        let since = *idle_since.get_or_insert_with(std::time::Instant::now);
                        if since.elapsed() > std::time::Duration::from_secs(10) {
                            return Err("the service reports no job for this round".into());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    _ => {
                        idle_since = None;
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
            };
            if self.canceller.cancelled() {
                return Err("the analysis was cancelled".into());
            }
            // the per-track result: a track the service could not analyse is not complete
            if switch("DS_ARA_ERRORS_FAULT").as_deref() != Some("swallow") {
                for name in &analysed {
                    let t = &st["tracks"][name.as_str()];
                    if t["state"] == "error" {
                        errors.push((name.clone(), t["error"].as_str().unwrap_or("error").to_string()));
                    }
                }
            }
            // #678: a hit the user deleted stays deleted. The analysis gave the detected hits again (keep-my-edits
            // of the app keeps only what the user placed): those at a delete leave, and the detected list of the
            // track becomes the result of this round plus the deletes (so a delete holds in every later round).
            // A track with an error keeps its list as it is (its events are not of this round); a follower has the
            // hits of its leader and no list.
            let records = svc.tracks_get(&sid).map_err(err)?;
            for name in &analysed {
                let Some(seq) = self.tracks.iter().find(|(n, _)| n == name).map(|(_, q)| *q) else {
                    continue;
                };
                if errors.iter().any(|(n, _)| n == name) {
                    self.page.forget_detected(name); // #745: its detected hits are those of other audio
                    continue;
                }
                if records["tracks"][name.as_str()]["follows"]
                    .as_str()
                    .is_some_and(|f| !f.is_empty())
                {
                    self.detected.remove(&seq);
                    self.page.forget_detected(name);
                    continue;
                }
                let ev = svc.events_get(&sid, name).map_err(err)?;
                let round: Vec<Value> = ev["events"].as_array().cloned().unwrap_or_default();
                // #745: the hits as detected (the hits the user placed are not among them) for the Compare view
                self.page.set_detected(name, &round, None);
                let mut detected = times_of(&round);
                if let (true, Some(before), Some(user)) = (keep, self.detected.get(&seq), user.get(name)) {
                    let deletes = deletes_of(before, user);
                    let (left, removed) = drop_deleted(&round, &deletes, user);
                    if removed > 0 {
                        let left = Value::Array(left);
                        retry_busy(|| svc.events_set(&sid, name, &left)).map_err(err)?;
                    }
                    let carried = deletes_of(&deletes, &detected);
                    detected.extend(carried);
                    deletes_kept.push((name.clone(), removed));
                }
                self.detected.insert(seq, detected);
                match snaps.iter().find(|s| s.seq == seq).and_then(|s| s.content) {
                    Some(h) => {
                        self.detected_on.insert(seq, h);
                    }
                    None => {
                        self.detected_on.remove(&seq);
                    }
                }
            }
        }
        let mut all = Map::new();
        for (name, _) in &self.tracks {
            let ev = svc.events_get(&sid, name).map_err(err)?;
            all.insert(name.clone(), ev["events"].clone());
        }
        // tracks that were not analysed again (the fault run, a track without audio) must
        // not change; an analysed track may change when the set of tracks changed
        let earlier_changed = self
            .events
            .iter()
            .filter(|(n, v)| !analysed.contains(n) && all.get(n.as_str()) != Some(*v))
            .count();
        self.events = all.clone();
        svc.project_save(&sid).map_err(err)?;
        self.dirty = false;
        if regions_only {
            self.analysis_keys = keys_before;
        } else {
            let mut keys = svc.reusable_analysis(&sid).map_err(err)?;
            self.analysis_keys = self
                .tracks
                .iter()
                .filter(|(n, _)| (analysed.contains(n) || reused.contains(n)) && !errors.iter().any(|(e, _)| e == n))
                // a kept track keeps its old key: a page edit inside this round is seen by the next one
                .filter_map(|(n, seq)| {
                    let now = keys.remove(n)?;
                    let kept = keys_before.get(seq).filter(|_| reused.contains(n));
                    Some((*seq, kept.cloned().unwrap_or(now)))
                })
                .collect();
        }
        let analysis_ms = started.elapsed().as_millis() as u64;
        // A track with an error that had events before keeps them (the service leaves them in
        // the document) and so do its notes: they are STALE, from an earlier round, and the
        // result says so (`stale`); they are never presented as the result of this round.
        let stale: Vec<String> = errors
            .iter()
            .filter(|(n, _)| {
                all.get(n.as_str())
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
            })
            .map(|(n, _)| n.clone())
            .collect();
        let notes = self.notes_of(&all);
        Ok(JobResult {
            events: all,
            decode_counts: svc.decode_counts(),
            analysis_ms,
            notes,
            track_of,
            added: names,
            analysed,
            reused,
            regions_only,
            project_tracks: self.track_names(),
            earlier_changed,
            errors,
            skipped,
            stale,
            ran: true,
            repair_error,
            tracks: self.tracks.clone(),
            regions: self
                .snaps
                .iter()
                .map(|(q, x)| (*q, (x.regions.clone(), x.sample_rate)))
                .collect(),
            role_audio,
            dropped_copies,
            deletes_kept,
            detected: self.detected.clone(),
        })
    }

    /// #692 (path 1): a job of the page ended (a re-analyze, other detection settings, a re-analysis of a selection). The
    /// events of its tracks are now an analysis the plugin's rounds did not make, so the detected list follows them: a
    /// hit that only the new analysis has and that the user deletes is a delete the next round knows. A whole-track job
    /// replaces the list; a selection replaces the part of the list inside its range and keeps the rest.
    ///
    /// # Errors
    ///
    /// A message when the service cannot answer. `Ok`: the tracks whose detected list followed the jobs (#771: the report names them).
    pub fn page_job_ended(&mut self, jobs: &[PageJob]) -> Result<Vec<String>, String> {
        let (Some(svc), Some(sid)) = (self.svc.clone(), self.sid.clone()) else {
            return Ok(Vec::new());
        };
        if jobs.is_empty() || switch("DS_ARA_DELETES_FAULT").as_deref() == Some("no-job-list") {
            return Ok(Vec::new());
        }
        let mut ended = Vec::new();
        let records = svc.tracks_get(&sid).map_err(err)?;
        for (name, seq) in self.tracks.clone() {
            if records["tracks"][name.as_str()]["follows"]
                .as_str()
                .is_some_and(|f| !f.is_empty())
            {
                continue;
            }
            let mine: Vec<&PageJob> = jobs
                .iter()
                .filter(|j| j.track.as_deref().is_none_or(|t| t == name))
                .collect();
            if mine.is_empty() {
                continue;
            }
            let ev = svc.events_get(&sid, &name).map_err(err)?;
            // #745: the hits of the new analysis are the detected ones of the Compare view (a selection: inside its range only)
            if switch("DS_ARA_PAGE_FAULT").as_deref() == Some("no-job-end") {
                continue; // the fault: the end of a job of the page leaves the detected copy as it was
            }
            ended.push(name.clone());
            self.page.set_detected(
                &name,
                ev["events"].as_array().map_or(&[][..], Vec::as_slice),
                if mine.iter().any(|j| j.range.is_none()) {
                    None
                } else {
                    mine.iter()
                        .filter_map(|j| j.range)
                        .fold(None, |acc: Option<(f64, f64)>, (a, b)| {
                            Some(acc.map_or((a, b), |(x, y)| (x.min(a), y.max(b))))
                        })
                },
            );
            let now = times_of(ev["events"].as_array().map_or(&[][..], Vec::as_slice));
            let mut list: Vec<f64> = if mine.iter().any(|j| j.range.is_none()) {
                now
            } else {
                let mut keep = self.detected.get(&seq).cloned().unwrap_or_default();
                keep.retain(|t| !mine.iter().any(|j| j.range.is_some_and(|(a, b)| *t >= a && *t <= b)));
                keep.extend(
                    now.into_iter()
                        .filter(|t| mine.iter().any(|j| j.range.is_some_and(|(a, b)| *t >= a && *t <= b))),
                );
                keep
            };
            list.sort_by(f64::total_cmp);
            self.detected.insert(seq, list);
        }
        Ok(ended)
    }

    /// #1031: the detected lists of the named tracks, by the creation index of their source.
    #[must_use]
    pub fn detected_of(&self, tracks: &[String]) -> Vec<(usize, Vec<f64>)> {
        self.tracks
            .iter()
            .filter(|(n, _)| tracks.contains(n))
            .filter_map(|(_, seq)| Some((*seq, self.detected.get(seq)?.clone())))
            .collect()
    }

    /// The page changed the project (an edit, a job of the page): read the events of every
    /// track again and save the project. `Some((events, notes))` when the events differ from
    /// the last known ones; the notes follow the events.
    ///
    /// # Errors
    ///
    /// A message when the project cannot be saved.
    #[allow(clippy::type_complexity)]
    pub fn sync_page_edits(&mut self) -> Result<SyncOutcome, String> {
        let (Some(svc), Some(sid)) = (self.svc.clone(), self.sid.clone()) else {
            return Ok((None, false));
        };
        let mut all = Map::new();
        for (name, _) in &self.tracks {
            // an error is not swallowed: a track the project no longer has is reported (the host
            // owns the track set, so this means the project changed behind the plugin's back)
            let ev = svc
                .events_get(&sid, name)
                .map_err(|e| format!("events_get {name}: {e}"))?;
            // #745: while Compare shows the detected hits, the archive and the notes keep the hits of the user
            let mine = self.page.compare_stash(name).unwrap_or_else(|| ev["events"].clone());
            all.insert(name.clone(), mine);
        }
        let mut saved = false;
        if svc.project_get(&sid).is_ok_and(|p| p["dirty"] == true) {
            svc.project_save(&sid).map_err(err)?;
            saved = true;
        }
        if all == self.events {
            return Ok((None, saved));
        }
        self.events = all.clone();
        let notes = self.notes_of(&all);
        Ok((Some((all, notes)), saved))
    }

    /// The notes of every source of the project from the events: the hits that are not out
    /// of the output (the app's own `policy::is_out`: cut, bleed, filtered or deactivated,
    /// unless kept), mapped back into the source.
    fn notes_of(&self, events: &Map<String, Value>) -> HashMap<usize, Vec<[f64; 2]>> {
        let mut notes: HashMap<usize, Vec<[f64; 2]>> = HashMap::new();
        for (name, seq) in &self.tracks {
            let Some(s) = self.snaps.get(seq) else { continue };
            let list = events.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
            notes.insert(*seq, notes_for(&list, &s.regions, s.sample_rate, s.sample_count));
        }
        notes
    }

    /// The track is not in the project (any more): the plugin's list forgets it.
    fn forget_track(&mut self, name: &str, seq: usize) {
        self.tracks.retain(|(n, _)| n != name);
        self.snaps.remove(&seq);
        self.detected.remove(&seq);
        self.page.forget_detected(name); // #745
        self.events.shift_remove(name);
    }

    /// The track of a destroyed source leaves the project (and the project is saved).
    /// Answers the tracks that are left.
    ///
    /// # Errors
    ///
    /// A message when the service refuses the removal or the save.
    pub fn remove(&mut self, seq: usize) -> Result<Vec<String>, String> {
        let Some(name) = self.track_of(seq) else {
            return Ok(self.track_names());
        };
        if let (Some(svc), Some(sid)) = (&self.svc, &self.sid) {
            // #930: what this track follows, before it leaves the project
            let leader = svc
                .tracks_get(sid)
                .ok()
                .and_then(|all| all["tracks"][name.as_str()]["follows"].as_str().map(str::to_string));
            match retry_busy(|| svc.tracks_remove(sid, std::slice::from_ref(&name), false)) {
                Ok(out) => {
                    let own = self.persistent_id_of(&name);
                    let mut links: Vec<(Option<String>, Option<String>)> = out["unfollowed"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|f| (self.persistent_id_of(f), own.clone()))
                        .collect();
                    if let Some(leader) = leader {
                        links.push((own.clone(), self.persistent_id_of(&leader)));
                    }
                    self.lost_follows
                        .extend(links.into_iter().filter_map(|(f, l)| Some((f?, l?))));
                    svc.project_save(sid).map_err(err)?;
                }
                // R2: no such track: it is gone already (no retries for a ghost)
                Err(e) if is_missing_track(&e) => {}
                Err(e) => return Err(err(e)),
            }
        }
        self.tracks.retain(|(n, _)| *n != name);
        self.snaps.remove(&seq);
        self.detected.remove(&seq);
        self.page.forget_detected(&name); // #745
        self.dirty = true;
        self.events.shift_remove(&name);
        Ok(self.track_names())
    }

    fn persistent_id_of(&self, name: &str) -> Option<String> {
        let (_, seq) = self.tracks.iter().find(|(n, _)| n == name)?;
        let id = &self.snaps.get(seq)?.persistent_id;
        (!id.is_empty()).then(|| id.clone())
    }

    /// #930: a follower that lost its leader in a delete follows it again when both files are in the project (the
    /// undo of the DAW). A follower that has a leader by now keeps that one; a link the service refuses now (no audio
    /// of the follower yet) waits for the next call. True when a link came back.
    fn relink(&mut self) -> bool {
        if self.lost_follows.is_empty() {
            return false;
        }
        let (Some(svc), Some(sid)) = (self.svc.clone(), self.sid.clone()) else {
            return false;
        };
        let Ok(all) = svc.tracks_get(&sid) else { return false };
        let track_of_id = |id: &str| {
            self.tracks
                .iter()
                .find(|(_, seq)| self.snaps.get(seq).is_some_and(|s| s.persistent_id == id))
                .cloned()
        };
        let mut done: Vec<String> = Vec::new();
        let mut linked: Vec<usize> = Vec::new();
        for (follower_id, leader_id) in &self.lost_follows {
            let (Some((follower, seq)), Some((leader, _))) = (track_of_id(follower_id), track_of_id(leader_id)) else {
                continue;
            };
            if all["tracks"][follower.as_str()]["follows"]
                .as_str()
                .is_some_and(|f| !f.is_empty())
            {
                done.push(follower_id.clone());
            } else if retry_busy(|| svc.track_set_follow(&sid, &follower, Some(&leader))).is_ok() {
                done.push(follower_id.clone());
                linked.push(seq);
            }
        }
        for id in done {
            self.lost_follows.remove(&id);
        }
        for seq in &linked {
            self.detected.remove(seq); // a follower has the hits of its leader and no list of its own
        }
        !linked.is_empty()
    }

    /// Restore: write the project document from the sources and the stored events, open it.
    /// No audio file is decoded (the decode counter of the service is part of the answer).
    ///
    /// # Errors
    ///
    /// A message when the document cannot be written or opened.
    pub fn restore(&mut self, tracks: &[RestoredTrack]) -> Result<RestoreResult, String> {
        self.restore_with(tracks, false)
    }

    /// #686: a restore into a project that has live tracks. The tracks of `tracks` are written over the tracks
    /// of the same name (or added); every other track of the project, its events, its hit lists and its sources
    /// stay as they are. With no track in the project this is the full restore of `restore`.
    ///
    /// # Errors
    ///
    /// A message when the document cannot be written or opened.
    pub fn restore_merge(&mut self, tracks: &[RestoredTrack]) -> Result<RestoreResult, String> {
        if self.tracks.is_empty() {
            return self.restore_with(tracks, false);
        }
        if tracks.is_empty() && self.ref_fixes.iter().all(|f| f.from == f.to) {
            // nothing to write: the answer holds the events the open project has now (the page may have edited them)
            let sid = self.ensure_open()?;
            let svc = self.service()?;
            let mut events = Map::new();
            for (name, _) in &self.tracks {
                let ev = svc.events_get(&sid, name).map_err(err)?;
                events.insert(name.clone(), ev["events"].clone());
            }
            return Ok(RestoreResult {
                relinked: false,
                events,
                project_tracks: self.track_names(),
                decode_counts: svc.decode_counts(),
                dropped_copies: Vec::new(),
                renamed: Vec::new(),
                redetect: Vec::new(),
            });
        }
        self.restore_with(tracks, true)
    }

    /// #693 (path 1): the restore that the worker runs for a call of the host. `merge` is what the host's call decided
    /// (the project had a live source then). A round may have made tracks between that call and now (or run while the
    /// host called): a project that has tracks now takes the merge too, so a round and a restore never replace each
    /// other's tracks. A source that had no track when the host called and has one from the round now is restored: the
    /// archive wins for it, as it does at a session load. (`DS_ARA_RESTORE_FAULT=ignore-round`: the way before.)
    ///
    /// # Errors
    ///
    /// As [`DocService::restore`].
    pub fn restore_after(&mut self, tracks: &[RestoredTrack], merge: bool) -> Result<RestoreResult, String> {
        self.page.compare_end("the document was restored: Compare is off"); // #745: the restore reads and writes the hits of the user
        let ignore_round = switch("DS_ARA_RESTORE_FAULT").as_deref() == Some("ignore-round");
        if merge || (!self.tracks.is_empty() && !ignore_round) {
            self.restore_merge(tracks)
        } else {
            self.restore(tracks)
        }
    }

    /// #693 (path 5): a restore closes the project to write the document again. It must never throw away the edits of
    /// the user to do it: while a job of the page runs (the close would drop it, and its result) and when the project
    /// has unsaved edits that cannot be saved (the forced close would drop them), the restore stops with a message and the
    /// project stays open as it is. A message that starts with `409` is "try again later" (the worker puts the restore
    /// back in the queue). (`DS_ARA_RESTORE_FAULT=force-close`: the way before, the save error is ignored.)
    pub fn ready_to_close(&mut self) -> Result<(), String> {
        if switch("DS_ARA_RESTORE_FAULT").as_deref() == Some("force-close") {
            return Ok(());
        }
        let (Some(svc), Some(sid)) = (self.svc.clone(), self.sid.clone()) else {
            return Ok(());
        };
        let running = call_busy(false, || {
            if matches!(svc.analyze_status(&sid)["state"].as_str(), Some("queued" | "running")) {
                Err(drumspike_app::AppError::conflict("a job of the page is running"))
            } else {
                Ok(())
            }
        });
        if let Err(e) = running {
            return Err(format!(
                "{e}: the restore waits, a job of the page would be dropped by closing the project"
            ));
        }
        if svc.project_get(&sid).is_ok_and(|p| p["dirty"] == true) {
            if let Err(e) = svc.project_save(&sid) {
                return Err(format!(
                    "the project has unsaved edits that cannot be saved ({e}): the restore keeps them and changes nothing"
                ));
            }
        }
        Ok(())
    }

    fn restore_with(&mut self, tracks: &[RestoredTrack], merge: bool) -> Result<RestoreResult, String> {
        self.ready_to_close()?;
        self.close_project();
        let ref_fixes = std::mem::take(&mut self.ref_fixes);
        // #693 (path 4): a restored track whose name a live track of ANOTHER source has gets a distinct name; it never
        // takes the place of the live track (the plugin keeps the source of a track: the name is only a label)
        let mut renamed: Vec<(usize, String, String)> = Vec::new();
        let renamed_tracks: Vec<RestoredTrack>;
        let tracks = if merge && switch("DS_ARA_RESTORE_FAULT").as_deref() != Some("same-name") {
            let mut taken: Vec<String> = self.tracks.iter().map(|(n, _)| n.clone()).collect();
            let mut out = Vec::with_capacity(tracks.len());
            for t in tracks {
                let mut t = t.clone();
                let own = self
                    .tracks
                    .iter()
                    .any(|(n, s)| n.eq_ignore_ascii_case(&t.track) && *s == t.snapshot.seq);
                if !own && taken.iter().any(|n| n.eq_ignore_ascii_case(&t.track)) {
                    let name = distinct_track_name(&t.track, &taken);
                    renamed.push((t.snapshot.seq, t.track.clone(), name.clone()));
                    t.track = name;
                }
                taken.push(t.track.clone());
                out.push(t);
            }
            // #922: what the restored settings name takes the new names too
            let names = renamed_names(&renamed);
            for t in &mut out {
                map_track_names(&mut t.settings, &names);
            }
            renamed_tracks = out;
            &renamed_tracks[..]
        } else {
            tracks
        };
        let dir = self.project_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // #686: a merge starts from the project the close above saved (the live tracks with the edits of the user);
        // a project that cannot be read gives the full restore, as before
        let mut base = None;
        if merge {
            base = std::fs::read_to_string(document_path(&dir))
                .ok()
                .and_then(|t| Document::from_json(&t).ok());
        }
        let merge = base.is_some();
        let mut doc = base.unwrap_or_else(|| empty_document(&dir));
        // #568 D2: the project on disk (the close above saved it) holds document data that the archive may not carry
        // (an older archive, or a second restore in a new process): they stay; the fields of the archive override them
        // after this call (`restore_document_data`, `restore_export`)
        if !merge {
            carry_document_data(&mut doc, &document_path(&dir));
        }
        // #927: the followers of earlier calls; a leader that this call renamed once more counts with its last name
        let last = renamed_names(&renamed);
        for fix in ref_fixes.iter().filter(|_| merge) {
            let to = last.get(&fix.to).unwrap_or(&fix.to).clone();
            let Some((name, _)) = self.tracks.iter().find(|(_, s)| *s == fix.seq) else {
                continue;
            };
            let Some(track) = doc.tracks_mut().get_mut(name) else {
                continue;
            };
            let mut value = serde_json::to_value(&*track).map_err(err)?;
            if let Some(settings) = value.as_object_mut() {
                map_track_names(settings, &HashMap::from([(fix.from.clone(), to)]));
            }
            *track = serde_json::from_value(value).map_err(err)?;
        }
        let mut dropped_copies: Vec<String> = Vec::new();
        let mut redetect: Vec<usize> = Vec::new();
        for t in tracks {
            // the archive holds the settings of the user for this track: they come back as they were and
            // no role is guessed when the archive holds one (`DS_ARA_NAMES_FAULT=restore-guess` guesses again,
            // as before M1b10); without a role in it the role is guessed and the other settings come over it
            let use_settings =
                !t.settings.is_empty() && switch("DS_ARA_NAMES_FAULT").as_deref() != Some("restore-guess");
            let has_role = t.settings.get("role").is_some_and(Value::is_string);
            let layout = || serde_json::to_value(track_layout(&t.snapshot, &dir)).map_err(err);
            let guessed = || serde_json::to_value(make_track(&t.snapshot, &dir)).map_err(err);
            let overlaid = if !use_settings {
                None
            } else if has_role {
                overlay_settings_report(&layout()?, &t.settings)
            } else {
                overlay_settings_report(&guessed()?, &t.settings)
            }
            .map(|(v, left)| {
                dropped_copies.extend(left.into_iter().map(|l| format!("{}: {l}", t.track)));
                v
            });
            let mut track = match overlaid {
                Some(v) => v,
                None => guessed()?,
            };
            // #577 fault runs: a restore reads the user defaults (always: for every track; session-loses: over the stored settings)
            let f = switch("DS_ARA_DEFAULTS_FAULT").unwrap_or_default();
            if f == "always" || f == "session-loses" {
                let role = track["role"].as_str().unwrap_or("other").to_string();
                let mut used = HashMap::new();
                apply_defaults(&mut track, &role, &crate::userdefaults::current(), &mut used);
            }
            // #797: the role of the label (the DAW track name, else the clip name) beats a role that the user did not choose: the same path
            // as a rename of the DAW track (`apply_label_role`: role, `role_source` "guess", `role_match`, the note and the colour when they
            // were the defaults). A role of the user and a label with no role change nothing. It is made once, here: a second restore of
            // the saved project finds the role equal. (`DS_ARA_RESTORE_FAULT=no-restore-role`: the way before.)
            if switch("DS_ARA_RESTORE_FAULT").as_deref() != Some("no-restore-role") {
                if let Some(obj) = track.as_object_mut() {
                    if apply_label_role(obj, &t.snapshot) {
                        redetect.push(t.snapshot.seq);
                    }
                }
            }
            // #569: a restored track whose stored settings hold a role but no colour gets the colour of that role
            if !track["color"].as_str().is_some_and(|c| !c.is_empty()) {
                let colour = role_color(track["role"].as_str().unwrap_or("other"));
                track["color"] = json!(colour);
            }
            track["events"] = t.events.clone();
            // what the analysis would have recorded about the file (no decode needed)
            track["sr"] = json!(t.snapshot.sample_rate as i64);
            track["n_samples"] = json!(t.snapshot.sample_count);
            track["duration"] = json!(t.snapshot.sample_count as f64 / t.snapshot.sample_rate.max(1.0));
            let track: Track = serde_json::from_value(track).map_err(err)?;
            if merge {
                // a track that a round made for this source under another name leaves the document: a source has one track
                for (n, _) in self
                    .tracks
                    .iter()
                    .filter(|(n, s)| *s == t.snapshot.seq && *n != t.track)
                {
                    doc.tracks_mut().shift_remove(n);
                    if let Some(o) = doc.order.as_mut() {
                        o.retain(|x| x != n);
                    }
                }
            }
            let order = doc.order.get_or_insert_with(Vec::new);
            if !order.contains(&t.track) {
                order.push(t.track.clone());
            }
            doc.tracks_mut().insert(t.track.clone(), track);
        }
        let doc_path = document_path(&dir);
        write_document(&doc, &doc_path).map_err(|e| format!("{}: {e}", doc_path.display()))?;
        let sid = self.ensure_open()?;
        let svc = self.service()?;
        if merge {
            // a restored track takes the place of the entry of its name or of its source
            for t in tracks {
                self.tracks.retain(|(n, s)| *n != t.track && *s != t.snapshot.seq);
                self.tracks.push((t.track.clone(), t.snapshot.seq));
                self.snaps.insert(t.snapshot.seq, t.snapshot.clone());
            }
        } else {
            self.tracks = tracks.iter().map(|t| (t.track.clone(), t.snapshot.seq)).collect();
            self.snaps = tracks.iter().map(|t| (t.snapshot.seq, t.snapshot.clone())).collect();
            self.detected.clear(); // #678: the caller gives the lists of the archive (`keep_detected`)
        }
        let mut events = Map::new();
        for (name, _) in &self.tracks {
            let ev = svc.events_get(&sid, name).map_err(err)?;
            events.insert(name.clone(), ev["events"].clone());
        }
        self.events = events.clone();
        self.dirty = false;
        self.role_redetect.extend(redetect.iter().copied());
        // #930: after `events` is set, so the next sync of the page's edits sees the new hits of the follower
        let relinked = self.relink();
        Ok(RestoreResult {
            relinked,
            events,
            project_tracks: self.track_names(),
            decode_counts: svc.decode_counts(),
            dropped_copies,
            renamed,
            redetect,
        })
    }

    /// M1d3 (#577): the export settings of an archive go back into the project. Each key passes the checks of `export_last_set` (the
    /// same call the page makes), so a hostile archive gets the refusals of a hostile page. Returns the names of the refused keys.
    pub fn restore_export(&mut self, export: &Map<String, Value>) -> Vec<String> {
        let (Ok(sid), Ok(svc)) = (self.ensure_open(), self.service()) else {
            return vec!["export".into()];
        };
        let mut refused = Vec::new();
        let mut args = json!({"sid": sid});
        for k in ["formats", "midi_mode", "compensate"] {
            if let Some(v) = export.get(k) {
                args[k] = v.clone();
            }
        }
        // `formats` is required by the call: without a valid list nothing is set, and the other keys are named
        if args.get("formats").is_none() || svc.export_last_set(&sid, &args).is_err() {
            // try the formats alone to name the refused key
            let only = json!({"sid": sid, "formats": export.get("formats").cloned().unwrap_or(Value::Null)});
            if svc.export_last_set(&sid, &only).is_err() {
                refused.push("formats".to_string());
            } else {
                for k in ["midi_mode", "compensate"] {
                    let mut one = only.clone();
                    if let Some(v) = export.get(k) {
                        one[k] = v.clone();
                        if svc.export_last_set(&sid, &one).is_err() {
                            refused.push(k.to_string());
                        }
                    }
                }
                // the last accepted combination stands: set the good keys again
                let mut good = only.clone();
                for k in ["midi_mode", "compensate"] {
                    if let Some(v) = export.get(k) {
                        let mut t = only.clone();
                        t[k] = v.clone();
                        if svc.export_last_set(&sid, &t).is_ok() {
                            good[k] = v.clone();
                        }
                    }
                }
                let _ = svc.export_last_set(&sid, &good);
            }
        }
        if let Some(b) = export.get("compensate").and_then(Value::as_bool) {
            let _ = svc.export_compensate_set(&sid, b);
        }
        refused
    }

    /// #568: the document-level data of an archive go back into the project. Each field passes the
    /// same call the page makes (`markers_set`, `row_heights_set`, `tempo_map_set`), so a hostile
    /// archive gets the refusals of a hostile page. Returns the names of the refused fields.
    pub fn restore_document_data(
        &mut self,
        markers: &[Value],
        row_heights: &Map<String, Value>,
        tempo_map: Option<&Value>,
    ) -> Vec<String> {
        let (Ok(sid), Ok(svc)) = (self.ensure_open(), self.service()) else {
            let mut refused = Vec::new();
            if !markers.is_empty() {
                refused.push("markers".into());
            }
            if !row_heights.is_empty() {
                refused.push("row_heights".into());
            }
            if tempo_map.is_some() {
                refused.push("tempo_map".into());
            }
            return refused;
        };
        let mut refused = Vec::new();
        if !markers.is_empty() && svc.markers_set(&sid, markers).is_err() {
            refused.push("markers".to_string());
        }
        if !row_heights.is_empty() && svc.row_heights_set(&sid, &Value::Object(row_heights.clone())).is_err() {
            refused.push("row_heights".to_string());
        }
        if let Some(map) = tempo_map {
            if svc.tempo_map_set(&sid, map).is_err() {
                refused.push("tempo_map".to_string());
            }
        }
        refused
    }

    /// F6 (#582): point the project record of restored tracks at the cache file that the reader wrote.
    ///
    /// A restore writes the project record of a track when the cache file does not exist (a new document
    /// of the DAW, a new file number): the record has a path and no size or head hash, so the service
    /// calls the track offline (changed) as soon as the file is there, and nothing repairs it. `wavs` has
    /// `(source index, the cache file)` of sources whose audio is read now. For each track of the project
    /// whose status is not `ok`, the record gets the new file
    /// (`segments` and `source` only: the hits and every setting of the user stay) and the project is
    /// saved. A track that is online already is left as it is. Runs inside a round (before it looks for
    /// changes) and alone after the read of a restored source with the same content.
    ///
    /// # Errors
    ///
    /// A message when the service refuses the new record (the old one is put back) or the save.
    pub fn repoint(&mut self, wavs: &[(usize, PathBuf)]) -> Result<Vec<RepairRow>, String> {
        self.repoint_with(wavs, true)
    }

    /// [`Self::repoint`] for the repair after a read (#586): every call of the service is tried ONCE. A busy service
    /// (409) comes back as the error text that starts with `409`, at once; nothing sleeps with the service lock held.
    ///
    /// # Errors
    ///
    /// As [`Self::repoint`].
    pub fn repoint_once(&mut self, wavs: &[(usize, PathBuf)]) -> Result<Vec<RepairRow>, String> {
        self.repoint_with(wavs, false)
    }

    fn repoint_with(&mut self, wavs: &[(usize, PathBuf)], retry: bool) -> Result<Vec<RepairRow>, String> {
        let mut rows = Vec::new();
        if switch("DS_ARA_RESTORE_FAULT").as_deref() == Some("no-repair") {
            return Ok(rows);
        }
        let (Some(svc), Some(sid)) = (self.svc.clone(), self.sid.clone()) else {
            return Ok(rows);
        };
        let dir = self.project_dir();
        for (seq, wav) in wavs {
            let Some(old) = self.snaps.get(seq) else { continue };
            if !wav.is_file() {
                continue;
            }
            let Some(name) = self.track_of(*seq) else { continue };
            let mut s = old.clone();
            s.wav = wav.clone();
            s.ready = true;
            let all = svc.tracks_get(&sid).map_err(err)?;
            let record = &all["tracks"][name.as_str()];
            let before = record["status"].as_str().unwrap_or("missing").to_string();
            let mut repointed = false;
            if before != "ok" {
                // one call that keeps the track in the project: a page command on the request thread takes no
                // lock of this service and must never find the track gone
                let fresh = track_layout(&s, &dir);
                call_busy(retry, || {
                    svc.tracks_repoint(&sid, &name, fresh.segments.clone(), fresh.source.clone())
                })
                .map_err(err)?;
                repointed = true;
                self.save_owed = true;
                self.reload_owed = true;
            }
            let all = svc.tracks_get(&sid).map_err(err)?;
            let record = &all["tracks"][name.as_str()];
            let events = svc.events_get(&sid, &name).map_err(err)?;
            rows.push(RepairRow {
                track: name.clone(),
                before,
                after: record["status"].as_str().unwrap_or("missing").to_string(),
                repointed: repointed || self.reload_owed,
                events_json: serde_json::to_string(&events["events"]).unwrap_or_default(),
                role: record["role"].as_str().unwrap_or_default().to_string(),
                note: record["note"].as_i64().unwrap_or(-1),
            });
        }
        // a save that failed stays owed: the next call finds the track `ok` in memory and saves again
        if self.save_owed {
            call_busy(retry, || svc.project_save(&sid)).map_err(err)?;
            self.save_owed = false;
        }
        self.reload_owed = false;
        Ok(rows)
    }

    /// #630: the detection candidates of the tracks that a restore made. A restore from the archive holds the hits but not the
    /// candidates (they live in the cache folder, and a session that moved to another computer has an empty one), so the Sensitivity
    /// slider changes no hit until a manual Analyze All. Here the candidates are made again from the audio the host delivered:
    /// one analysis over every online track that has no follower role (the session steps need the tracks together, as in a round),
    /// then the hits of every track are put back as they were BEFORE the analysis, so edited, hand-added and hand-deleted hits and
    /// every velocity stay exactly as the archive held them. Nothing runs when every online track has its candidates.
    /// Returns `(track, hits as JSON)` of every track whose candidates were made. (`DS_ARA_RESTORE_FAULT=no-candidates`: the old behaviour, nothing happens.)
    ///
    /// # Errors
    ///
    /// A message when the service refuses a call; a busy service (a job of the page) comes back as text that starts with `409`,
    /// at once, and the caller tries again later. The hits of the tracks are put back also when the analysis of one track fails.
    pub fn rebuild_candidates(&mut self) -> Result<Vec<(String, String)>, String> {
        if switch("DS_ARA_RESTORE_FAULT").as_deref() == Some("no-candidates") {
            return Ok(Vec::new());
        }
        let (Some(svc), Some(sid)) = (self.svc.clone(), self.sid.clone()) else {
            return Ok(Vec::new());
        };
        let all = svc.tracks_get(&sid).map_err(err)?;
        let mut names: Vec<String> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        for (name, _) in &self.tracks {
            if all["tracks"][name.as_str()]["status"] != "ok" {
                continue; // no audio here yet: its own repair triggers this step again
            }
            let h = svc.track_histograms(&sid, name, None).map_err(err)?;
            match h["detection"]["state"].as_str() {
                Some("follows") | None => {}
                Some("missing") => {
                    names.push(name.clone());
                    missing.push(name.clone());
                }
                Some(_) => names.push(name.clone()),
            }
        }
        if missing.is_empty() {
            return Ok(Vec::new());
        }
        // #806: the job stores the candidates and no event, so the hits of the user are in the project, the archive and the
        // page the whole time, and a cancel, a failed track or a closed document has nothing to put back.
        // (`DS_ARA_RESTORE_FAULT=candidates-replace`: the way before, a full analysis whose picks are the events until the
        // end, and the hits put back at the end.)
        let replace = switch("DS_ARA_RESTORE_FAULT").as_deref() == Some("candidates-replace");
        let mut before: Vec<(String, Value)> = Vec::new();
        if replace {
            for name in &names {
                before.push((name.clone(), svc.events_get(&sid, name).map_err(err)?["events"].clone()));
            }
            call_busy(false, || {
                svc.analyze_start_keep(&sid, Some(names.clone()), None, None, None, true, false)
            })
            .map_err(err)?;
        } else {
            call_busy(false, || svc.analyze_candidates(&sid, names.clone(), None)).map_err(err)?;
        }
        let mut idle_since: Option<std::time::Instant> = None;
        let st = loop {
            let st = svc.analyze_status(&sid);
            if self.canceller.cancelled() {
                let _ = svc.job_cancel(&sid);
            }
            match st["state"].as_str() {
                Some("done") => break st,
                Some("cancelled" | "cancelling") => break st,
                Some("idle") => {
                    let since = *idle_since.get_or_insert_with(std::time::Instant::now);
                    if since.elapsed() > std::time::Duration::from_secs(10) {
                        return Err("the service reports no job for the candidates".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                _ => {
                    idle_since = None;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        // the check's scenario: the window after the job, held open so a store of the host can run in it; the row tells the host
        // that the window is open
        if let Some(ms) = switch("DS_ARA_SCENARIO")
            .and_then(|v| v.strip_prefix("slow-candidates:").and_then(|n| n.parse::<u64>().ok()))
        {
            // the hits as the project holds them in the window: what the page reads, and what an archive stored now holds
            let hits: Map<String, Value> = names
                .iter()
                .filter_map(|n| Some((n.clone(), svc.events_get(&sid, n).ok()?["events"].clone())))
                .collect();
            CANDIDATES_WINDOW.store(true, Ordering::SeqCst);
            crate::session().log(json!({"event": "candidates_window", "tracks": names, "hits": hits}).to_string());
            crate::session().write_out();
            std::thread::sleep(std::time::Duration::from_millis(ms));
            CANDIDATES_WINDOW.store(false, Ordering::SeqCst);
        }
        // the hits go back as the archive held them (the fault path stored its own picks over them)
        for (name, events) in &before {
            retry_busy(|| svc.events_set(&sid, name, events))
                .map_err(|e| format!("the hits of {name} could not be put back: {e}"))?;
        }
        let mut done = Vec::new();
        for name in &missing {
            if st["tracks"][name.as_str()]["state"] != "error" {
                let now = svc.events_get(&sid, name).map_err(err)?;
                done.push((name.clone(), now["events"].to_string()));
            }
        }
        call_busy(true, || svc.project_save(&sid)).map_err(err)?;
        Ok(done)
    }

    /// Save the project when it has unsaved changes, then close it.
    fn close_project(&mut self) {
        self.canceller.set(None);
        self.page.set_sid(None);
        if let (Some(svc), Some(sid)) = (&self.svc, self.sid.take()) {
            if svc.project_get(&sid).is_ok_and(|p| p["dirty"] == true) {
                let _ = svc.project_save(&sid);
            }
            let _ = svc.project_close(&sid, true);
        }
    }

    fn close_service(&mut self) {
        self.close_project();
        self.page.set(None);
        if self.svc.take().is_some() {
            SERVICES_DROPPED.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// The document controller ends: save and close the project, drop the service.
    pub fn shutdown(&mut self) {
        self.close_service();
    }
}

/// The keys of a project document that hold document-level data and that a restore must not lose (#568 D2): the
/// markers, the row heights, the tempo map and the two export settings. All are in `extra` of the document.
const CARRIED_KEYS: [&str; 5] = [
    drumspike_app::markers::DOC_KEY,
    drumspike_app::rowheights::DOC_KEY,
    drumspike_core::tempo::DOC_KEY,
    drumspike_app::shell::LAST_KEY,
    drumspike_app::export::EXPORT_COMPENSATE_KEY,
];

/// Copy the document-level data of the project file at `path` into `doc` (nothing when the file is absent or does
/// not parse: then the restore starts from an empty document as before).
fn carry_document_data(doc: &mut Document, path: &Path) {
    let Some(old) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| Document::from_json(&t).ok())
    else {
        return;
    };
    for key in CARRIED_KEYS {
        if let Some(v) = old.extra.get(key) {
            doc.extra.insert(key.to_string(), v.clone());
        }
    }
}

/// The document of a project with no track yet.
fn empty_document(dir: &Path) -> Document {
    Document {
        format: FORMAT,
        name: Some(
            dir.file_name()
                .map_or_else(|| "ara".into(), |s| s.to_string_lossy().into_owned()),
        ),
        created: None,
        modified: None,
        settings: None,
        order: Some(Vec::new()),
        tracks: Some(indexmap::IndexMap::new()),
        view: None,
        extra: Default::default(),
    }
}

/// The role of a new track and where it comes from (M1b10): the DAW name first, then the name of
/// the audio source, then (as the scan of the app does, only for a name that gives no role) the
/// model-free suggestion from the audio, at last `other`. The second item is the `role_source` of
/// the track (`guess` from a name, `audio` from the audio; `None` for `other`), the third the words
/// of the name that matched.
/// The fourth item is the number of bytes read from the WAV when the audio was asked (None: it was not).
#[allow(clippy::type_complexity)]
fn pick_role(s: &SourceSnapshot) -> (&'static str, Option<&'static str>, Option<String>, Option<usize>) {
    if let Some((role, words)) = s.label.as_deref().and_then(guess_role_matched) {
        return (role, Some("guess"), Some(words), None);
    }
    // #690: a DAW name of a room, a bus or a mix says "not a close mic": the role stays open, the audio is not asked
    if s.label.as_deref().is_some_and(drumspike_app::roles::is_excluded_name) {
        return ("other", None, None, None);
    }
    let stem = stem_of(&s.name);
    if let Some((role, words)) = guess_role_matched(&stem) {
        return (role, Some("guess"), Some(words), None);
    }
    if s.ready && audio_hint_wanted(&stem) {
        let (hint, bytes) = audio_role(&s.wav);
        if let Some(role) = hint {
            return (role, Some("audio"), None, Some(bytes));
        }
        return ("other", None, None, Some(bytes));
    }
    ("other", None, None, None)
}

thread_local! {
    /// How often this thread asked the audio for a role (the unit test proves a name that gives a role never does).
    static AUDIO_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A Drum Spike export gets no role from its audio (the app's rule of the scan).
fn audio_hint_wanted(stem: &str) -> bool {
    !drumspike_app::roles::is_export_name(stem)
}

/// The suggestion of `role_from_audio` for the first 30 s of the cached WAV: the app's hint mode
/// (only a role whose confidence bar exists comes back). Only the header and those 30 s are read from
/// the file (`wav::read_head_mono`), never the whole file; the second item is the number of bytes read.
/// A file that cannot be read gives no hint.
fn audio_role(wav: &Path) -> (Option<&'static str>, usize) {
    const SUGGEST_S: usize = 30;
    AUDIO_ASKS.with(|n| n.set(n.get() + 1));
    let Some((mono, sr, bytes)) = crate::wav::read_head_mono(wav, SUGGEST_S) else {
        return (None, 0);
    };
    (
        drumspike_core::role::role_from_audio(&mono, sr).map(drumspike_core::role::Role::as_str),
        bytes,
    )
}

/// #577: the start values of a NEW track of `role` from the user defaults: the first note of the role's list that no other track of the
/// role uses (`used` grows), and the detection settings. A role with no entry keeps the built-in note. A record that is not an object
/// is left alone.
fn apply_defaults(
    record: &mut Value,
    role: &str,
    defaults: &crate::userdefaults::Loaded,
    used: &mut HashMap<String, Vec<i64>>,
) {
    let Some(obj) = record.as_object_mut() else { return };
    let list = used.entry(role.to_string()).or_default();
    if let Some(entry) = defaults.checked.roles.get(role) {
        if let Some(n) = crate::userdefaults::pick_note(&entry.notes, list) {
            obj.insert("note".into(), Value::from(i64::from(n)));
        }
        if !entry.params.is_empty() {
            let mut p = obj
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (k, v) in &entry.params {
                p.insert(k.clone(), v.clone());
            }
            obj.insert("params".into(), Value::Object(p));
        }
    }
    if let Some(n) = obj.get("note").and_then(Value::as_i64) {
        list.push(n);
    }
}

/// The notes that a new track of `role` would start with now: the user default list, else the built-in note.
fn start_notes(role: &str, name: &str) -> Vec<i64> {
    let d = crate::userdefaults::current();
    match d.checked.roles.get(role) {
        Some(e) if !e.notes.is_empty() => e.notes.iter().map(|n| i64::from(*n)).collect(),
        _ => vec![default_note(role, name)],
    }
}

/// The name that decides the role of a new track (the DAW name when it gives a role, else the name of
/// the source): the built-in note of a tom follows the number in it (#796).
fn role_name_of(s: &SourceSnapshot) -> String {
    match s.label.as_deref() {
        Some(l) if guess_role_matched(l).is_some() => l.to_string(),
        _ => stem_of(&s.name),
    }
}

/// The record of a track (`obj`, JSON) gets the role that the DAW name of `s` gives, unless the
/// user set the role. Returns whether the role changed.
fn apply_label_role(obj: &mut Map<String, Value>, s: &SourceSnapshot) -> bool {
    if switch("DS_ARA_NAMES_FAULT").as_deref() == Some("role-hand") {
        // the fault run: the guess overwrites a role the user set
    } else if obj.get("role_source").and_then(Value::as_str) == Some("user") {
        return false;
    }
    if switch("DS_ARA_NAMES_FAULT").as_deref() == Some("role-frozen") {
        return false; // the fault run: the role is guessed once and never again
    }
    let Some(label) = s.label.as_deref() else {
        return false;
    };
    let Some((new_role, words)) = guess_role_matched(label) else {
        return false;
    };
    let current = obj.get("role").and_then(Value::as_str).unwrap_or("other").to_string();
    if current == new_role {
        return false;
    }
    // #577: "the default note of the old role" is the note that a NEW track of that role would get now (user list, else built-in); a note
    // that is none of them was set by the user and stays
    let note_is_default = obj
        .get("note")
        .and_then(Value::as_i64)
        .is_some_and(|n| n == default_note(&current, label) || start_notes(&current, label).contains(&n));
    // #569: a colour that is none or the colour of the old role follows the role; a colour the user set stays
    let own_colour = obj
        .get("color")
        .and_then(Value::as_str)
        .is_some_and(|c| !c.is_empty() && !c.eq_ignore_ascii_case(role_color(&current)));
    if !own_colour {
        obj.insert("color".into(), Value::from(role_color(new_role)));
    }
    obj.insert("role".into(), Value::from(new_role));
    obj.insert("role_source".into(), Value::from("guess"));
    obj.insert("role_match".into(), Value::from(words));
    if note_is_default {
        obj.insert("note".into(), Value::from(start_notes(new_role, label)[0]));
    }
    true
}

/// The track of one NEW source: the layout (below) and the role from the DAW name, the name of the
/// source or the audio. A remake of a track record (a region change) takes only the layout: the role is
/// not asked again there, so the audio is not read for nothing.
fn make_track(s: &SourceSnapshot, dir: &Path) -> Track {
    make_track_audited(s, dir).0
}

/// [`make_track`] and the bytes read from the WAV for the role (None: the audio was not asked).
fn make_track_audited(s: &SourceSnapshot, dir: &Path) -> (Track, Option<usize>) {
    let (role, role_source, role_match, bytes) = pick_role(s);
    let mut t = track_layout(s, dir);
    t.role = Some(role.to_string());
    t.color = Some(role_color(role).to_string()); // #569: the colour of the role, as the app writes it
    t.note = Some(default_note(role, &role_name_of(s)));
    t.role_source = role_source.map(str::to_string);
    t.role_match = role_match;
    (t, bytes)
}

/// #837: the modification range of a region cut to the length of the source (`count / rate`), `(start, duration)` in seconds. A range
/// that ends after the end of the file holds no more audio than the file: a host that lengthens a clip with the tempo changes no audio.
#[must_use]
pub fn cut_range(rate: f64, count: i64, r: &RegionRec) -> (f64, f64) {
    if !rate.is_finite() || rate <= 0.0 || count <= 0 || !r.start_mod.is_finite() || !r.dur_mod.is_finite() {
        return (r.start_mod, r.dur_mod);
    }
    let len = count as f64 / rate;
    let start = r.start_mod.clamp(0.0, len);
    let end = (r.start_mod + r.dur_mod).clamp(start, len);
    (start, end - start)
}

/// #843: the host scaled this clip with a tempo change: every time of the new record and the new song length is the old
/// one times `ratio` (old BPM / new BPM), and the host gives no timestretch flag. LUNA does so for a track with Warp on:
/// it plays the clip stretched, while the plugin plays and places it 1:1. A ratio of 1, a flag, a time that is not finite
/// or one time that differs (a trim, a move) is no such scale.
#[must_use]
pub fn tempo_scaled(old: &RegionRec, old_play: f64, new: &RegionRec, new_play: f64, ratio: f64, flag: bool) -> bool {
    let near = |a: f64, b: f64| a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0);
    !flag
        && ratio.is_finite()
        && ratio > 0.0
        && (ratio - 1.0).abs() > 1e-9
        && near(new.start_mod, old.start_mod * ratio)
        && near(new.dur_mod, old.dur_mod * ratio)
        && near(new.start_play, old.start_play * ratio)
        && near(new_play, old_play * ratio)
}

/// The cut range of a region in whole samples `(start, end)`: two ranges with the same answer hold the same audio.
#[must_use]
pub fn cut_samples(rate: f64, count: i64, r: &RegionRec) -> (i64, i64) {
    let (s, d) = cut_range(rate, count, r);
    ((s * rate).round() as i64, ((s + d) * rate).round() as i64)
}

/// The track of one source without a role: always the whole file (#845). The clip ranges do not cut the audio of the
/// analysis: the levels and the threshold of a track come from the whole recording, so a trim, a tempo change that
/// shortens a clip or a second clip never changes a hit inside a clip (the ARA model of Melodyne: one analysis per
/// audio source, a clip selects what it shows and plays). The rows and the export select the hits of each clip by its
/// range. `DS_ARA_CUT_FAULT=segments` (the check's fault run) brings back the cut segments of #837.
fn track_layout(s: &SourceSnapshot, dir: &Path) -> Track {
    let segments: Option<Vec<Segment>> =
        if s.regions.is_empty() || switch("DS_ARA_CUT_FAULT").as_deref() != Some("segments") {
            None
        } else {
            Some(
                s.regions
                    .iter()
                    .map(|r| {
                        let (start, length) = s.cut_range(r);
                        Segment {
                            start,
                            offset: start,
                            length,
                            source: Some(Some(wav_source(&s.wav, dir))),
                            extra: Default::default(),
                        }
                    })
                    .collect(),
            )
        };
    Track {
        mix_mode: Some("average".into()),
        source: segments.is_none().then(|| Some(wav_source(&s.wav, dir))),
        events: Some(Vec::new()),
        segments,
        ..Track::default()
    }
}

/// The file stem of a source name (the ARA name of the test host is the file path), as ONE
/// safe path component for every input. The name comes from the host: it may be empty, hold
/// `..` as its last component (then `file_stem` is `None`), or be an absolute path. The
/// result has no separator and is never empty, `.` or `..`; any other character than a
/// letter, a digit, `-`, `_`, `.` or a space becomes `_`; at most 100 characters. It names the
/// cached WAV and gives the role guess, never a folder. `DS_ARA_ID_FAULT=trust` (the check's
/// fault run) brings back the old stem.
#[must_use]
pub fn stem_of(name: &str) -> String {
    let raw = Path::new(name)
        .file_stem()
        .map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned());
    if switch("DS_ARA_ID_FAULT").as_deref() == Some("trust") {
        return raw;
    }
    let safe: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect();
    if safe.is_empty() || safe.chars().all(|c| c == '.') {
        "source".to_string()
    } else {
        safe
    }
}

/// What a sync of the page's edits found: the new events and notes when they differ from the last
/// known ones, and whether the project was saved (R3).
pub type SyncOutcome = (Option<(Map<String, Value>, HashMap<usize, Vec<[f64; 2]>>)>, bool);

/// The notes of one source from the events of its track: the hits that are not out of the
/// output (the app's own `policy::is_out`), mapped back into the source; a hit at or after
/// `sample_count` is left out.
#[must_use]
pub fn notes_for(list: &[Value], regions: &[RegionRec], rate: f64, sample_count: i64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(list.len());
    for ev in list.iter().filter(|e| !drumspike_app::policy::is_out(e)) {
        let t = ev.get("t").and_then(Value::as_f64).unwrap_or(f64::NAN);
        let v = ev.get("v").and_then(Value::as_i64).unwrap_or(100);
        // a hand-placed hit beyond the end of the source (new, shorter audio) stays in the project
        // but is no note: the host would get a note past the end of the source
        if let Some(sample) = source_sample(t, regions, rate).filter(|s| sample_count <= 0 || *s < sample_count) {
            out.push([sample as f64, (v.clamp(0, 127) as f64) / 127.0]);
        }
    }
    out
}

/// The source sample of a timeline event `t`. The track's timeline is the source's own
/// timeline (each region places the slice `[startInModificationTime, ..)` at its own
/// modification position), so the event's sample is `t * rate`; a region must hold `t`
/// (#845: the whole file is analysed, a hit in a gap or a trimmed-away part is no note).
#[must_use]
pub fn source_sample(t: f64, regions: &[RegionRec], rate: f64) -> Option<i64> {
    let in_a_region = regions.iter().any(|r| t >= r.start_mod && t < r.start_mod + r.dur_mod);
    if !regions.is_empty() && !in_a_region {
        return None;
    }
    Some((t * rate).round() as i64)
}

/// The source record of a cached WAV (size and head hash included, so the service
/// resolves it).
fn wav_source(wav: &Path, project_dir: &Path) -> Source {
    build_source(wav, project_dir, "referenced").unwrap_or_else(|_| Source {
        mode: Some("referenced".into()),
        path: Some(wav.display().to_string()),
        ..Source::default()
    })
}

/// The events object as one JSON line value (the bytes the check compares).
#[must_use]
pub fn events_line(events: &serde_json::Map<String, Value>) -> String {
    serde_json::to_string(&json!(events)).unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    /// #1031: each edit of the page is in force, its undo is not, and a new analysis that has the hits of the list is not.
    #[test]
    fn an_edit_of_the_user_is_in_force_until_it_is_undone_or_a_new_analysis_replaces_it() {
        let detected = [1.0, 2.0, 3.0];
        let round: Vec<Value> = detected.iter().map(|t| json!({"t": t, "v": 90})).collect();
        let edited = |op: Value| {
            drumspike_app::edit::apply_ops(round.clone(), &[op], Some(48_000), None)
                .unwrap()
                .0
        };
        let in_force = |events: &[Value]| edit_in_force(events, Some(&detected));
        assert!(!in_force(&round), "the hits of the round");
        for (name, op) in [
            ("add", json!({"op": "add", "t": 1.5})),
            ("delete", json!({"op": "delete", "index": 1})),
            ("move", json!({"op": "move", "index": 1, "t": 2.01})),
            (
                "velocity",
                json!({"op": "velocity", "index": 1, "v": 5, "edited": true}),
            ),
            (
                "switch off",
                json!({"op": "toggle", "index": 1, "keep": false, "deactivated": true}),
            ),
        ] {
            assert!(in_force(&edited(op)), "{name}");
        }
        let moved = edited(json!({"op": "move", "index": 1, "t": 2.01}));
        let (back, _) = drumspike_app::edit::apply_ops(
            moved,
            &[json!({"op": "move", "index": 1, "t": 2.0, "was": {"orig": null}})],
            Some(48_000),
            None,
        )
        .unwrap();
        assert!(!in_force(&back), "the undo of a move");
        let off = edited(json!({"op": "toggle", "index": 1, "keep": false, "deactivated": true}));
        let (on, _) = drumspike_app::edit::apply_ops(
            off,
            &[json!({"op": "toggle", "index": 1, "keep": false, "deactivated": false})],
            Some(48_000),
            None,
        )
        .unwrap();
        assert!(!in_force(&on), "the undo of a switch");
        assert!(
            !edit_in_force(&edited(json!({"op": "delete", "index": 1})), Some(&[1.0, 3.0])),
            "a new analysis without the hit"
        );
        assert!(!edit_in_force(&round, None), "no list: only the hits tell");
    }

    /// #745: the detected copy of a track keeps no hit the user placed, a re-analysis of a selection replaces only the part inside its range,
    /// and a track that is forgotten has no copy.
    #[test]
    fn the_detected_copy_has_no_hand_hits_and_a_selection_job_changes_only_its_range() {
        let page = PageHandle::default();
        let hit = |t: f64| json!({"t": t, "v": 90});
        page.set_detected(
            "kick",
            &[
                hit(1.0),
                hit(2.0),
                json!({"t": 2.5, "v": 100, "added": true, "edited": true}),
                hit(3.0),
            ],
            None,
        );
        let c = page.compare.lock().unwrap();
        assert_eq!(
            times_of(&c.detected["kick"]),
            [1.0, 2.0, 3.0],
            "an edited hit is not a detected one"
        );
        drop(c);
        page.set_detected("kick", &[hit(1.5), hit(2.2), hit(2.4), hit(9.0)], Some((2.1, 2.5)));
        let c = page.compare.lock().unwrap();
        assert_eq!(
            times_of(&c.detected["kick"]),
            [1.0, 2.0, 2.2, 2.4, 3.0],
            "inside 2.1 to 2.5 the new hits, the rest as it was"
        );
        drop(c);
        let j = page.compare_json("");
        assert_eq!(
            (j["available"].as_bool(), j["on"].as_bool(), j["tracks"].as_u64()),
            (Some(true), Some(false), Some(1))
        );
        // #767: the copy goes to the archive and comes back after a restore
        let copy = page.detected_copy("kick").unwrap();
        page.forget_detected("kick");
        assert!(page.detected_copy("kick").is_none());
        page.restore_detected("kick", copy.clone());
        assert_eq!(page.detected_copy("kick"), Some(copy));
        page.forget_detected("kick");
        assert_eq!(page.compare_json("no-detected")["available"], json!(false));
        assert!(page.compare_stash("kick").is_none() && !page.compare_on());
    }

    use super::*;

    #[test]
    fn source_sample_maps_the_timeline_back_into_the_file() {
        let regions = vec![
            RegionRec {
                start_mod: 0.0,
                dur_mod: 1.0,
                start_play: 0.0,
            },
            RegionRec {
                start_mod: 2.0,
                dur_mod: 0.5,
                start_play: 5.0,
            },
        ];
        let rate = 48_000.0;
        // the timeline is the source's own: an event at t sits at sample t * rate
        assert_eq!(source_sample(0.25, &regions, rate), Some(12_000));
        assert_eq!(source_sample(2.1, &regions, rate), Some(100_800));
        // a gap between the regions has no audio
        assert_eq!(source_sample(1.5, &regions, rate), None);
        // without regions the whole file exists
        assert_eq!(source_sample(0.25, &[], rate), Some(12_000));
    }

    /// A mono 48 kHz WAV with decaying 60 Hz bursts at `hits` (seconds), `secs` long.
    fn write_drum_wav(path: &Path, hits: &[f64], secs: f64) {
        let loud: Vec<(f64, f64)> = hits.iter().map(|h| (*h, 0.9)).collect();
        write_drum_wav_amp(path, &loud, secs);
    }

    /// [`write_drum_wav`] with an amplitude for each hit (a weak hit is a candidate that the slider turns on).
    fn write_drum_wav_amp(path: &Path, hits: &[(f64, f64)], secs: f64) {
        let rate = 48_000u32;
        let n = (f64::from(rate) * secs) as usize;
        let mut w = crate::wav::WavWriter::create(path, rate, 1, n).unwrap();
        let mut lcg = 12345u32;
        let samples: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                let mut v = 0.0f64;
                for (h, amp) in hits {
                    let dt = t - h;
                    if (0.0..0.25).contains(&dt) {
                        v += (2.0 * std::f64::consts::PI * 60.0 * dt).sin() * (-dt * 30.0).exp() * amp;
                    }
                }
                lcg = lcg.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                v += (f64::from(lcg) / f64::from(0x7fff_ffffu32) - 0.5) * 0.003;
                v as f32
            })
            .collect();
        w.write_interleaved_f32(&samples).unwrap();
        w.commit().unwrap();
    }

    fn labelled(label: Option<&str>) -> SourceSnapshot {
        SourceSnapshot {
            seq: 0,
            name: "0123456789abcdef0123456789abcdef".into(),
            persistent_id: String::new(),
            sample_rate: 48_000.0,
            sample_count: 0,
            wav: PathBuf::from("/nonexistent.wav"),
            ready: false,
            wav_len: 0,
            audio_gen: 0,
            content: None,
            regions: Vec::new(),
            label: label.map(str::to_string),
            order: i32::MAX,
        }
    }

    #[test]
    fn the_daw_name_gives_the_role_when_the_source_name_is_hex() {
        for (label, role, note) in [
            ("Kick In", "kick", 36),
            ("Snare Top", "snare", 38),
            ("Hi-Hat", "hat", 42),
        ] {
            let t = make_track(&labelled(Some(label)), Path::new("/p"));
            assert_eq!((t.role.as_deref(), t.note), (Some(role), Some(note)), "{label}");
            assert_eq!(t.role_source.as_deref(), Some("guess"));
        }
        // the names of the stage `editor-names` give no role
        assert_eq!(guess_role("Drum A"), None);
        assert_eq!(guess_role("Drum Big"), None);
        let none = make_track(&labelled(Some("Mystery")), Path::new("/p"));
        assert_eq!(
            none.role.as_deref(),
            Some("other"),
            "a name with no role and no audio: other"
        );
        assert_eq!(
            make_track(&labelled(None), Path::new("/p")).role.as_deref(),
            Some("other")
        );
    }

    /// #690: generic studio names (English, German, the owner's scheme) and the role the DAW name must give; `None` = open.
    const DAW_NAMES: [(&str, Option<&str>); 49] = [
        ("Kick", Some("kick")),
        ("Kick In", Some("kick")),
        ("Kick Out", Some("kick")),
        ("Kick Sub", Some("kick")),
        ("Bass Drum", Some("kick")),
        ("BD", Some("kick")),
        ("Bassdrum innen", Some("kick")),
        ("K In", Some("kick")),
        ("Snare", Some("snare")),
        ("Snare Top", Some("snare")),
        ("Snare Bottom", Some("snare")),
        ("SN Top", Some("snare")),
        ("S Bot", Some("snare")),
        ("Snr", Some("snare")),
        ("SD", Some("snare")),
        ("Kleine Trommel", Some("snare")),
        ("Tom 1", Some("tom")),
        ("Tom 2", Some("tom")),
        ("Floor Tom", Some("tom")),
        ("Rack Tom", Some("tom")),
        ("T1", Some("tom")),
        ("T4", Some("tom")),
        ("Hi Tom", Some("tom")),
        ("Toms", Some("tom")),
        ("Hi-Hat", Some("hat")),
        ("HH", Some("hat")),
        ("Hihat", Some("hat")),
        ("Hats", Some("hat")),
        ("OH L", Some("cymbal")),
        ("OH R", Some("cymbal")),
        ("OH", Some("cymbal")),
        ("Overheads", Some("cymbal")),
        ("Ride", Some("cymbal")),
        ("Crash", Some("cymbal")),
        ("Cymbals", Some("cymbal")),
        ("Snare Room", None),
        ("Drum Bus", None),
        ("Mix", None),
        ("Bass", None),
        ("Kickstart Synth", None),
        ("Tomato", None),
        ("Audio 1", None),
        ("Vocals", None),
        ("Room Far", None),
        ("Fußtrommel", Some("kick")),
        ("Standtom", Some("tom")),
        ("Hängetom 1", Some("tom")),
        ("Crashbecken", Some("cymbal")),
        ("Große Trommel", Some("kick")),
    ];

    #[test]
    fn the_daw_name_table_gives_the_role_of_forty_generic_studio_names() {
        for (label, want) in DAW_NAMES {
            let t = make_track(&labelled(Some(label)), Path::new("/p"));
            assert_eq!(t.role.as_deref(), Some(want.unwrap_or("other")), "{label}");
            assert_eq!(
                t.role_source.is_some(),
                want.is_some(),
                "{label}: a guessed role names its source"
            );
        }
        // the plugin reads the table of the app: one table, no second list
        for (label, want) in DAW_NAMES {
            assert_eq!(guess_role(label), want, "{label}");
        }
    }

    #[test]
    fn a_room_bus_or_mix_name_asks_no_audio() {
        let mut s = labelled(Some("Mix"));
        s.ready = true;
        let before = AUDIO_ASKS.with(std::cell::Cell::get);
        assert_eq!(pick_role(&s).0, "other");
        assert_eq!(
            AUDIO_ASKS.with(std::cell::Cell::get),
            before,
            "the name says no close mic: the audio is not asked"
        );
    }

    #[test]
    fn the_audio_is_asked_for_a_role_only_when_neither_name_gives_one() {
        let asks = || AUDIO_ASKS.with(std::cell::Cell::get);
        let mut s = labelled(Some("Kick In"));
        s.ready = true;
        let before = asks();
        assert_eq!(pick_role(&s).0, "kick");
        assert_eq!(asks(), before, "a DAW name that gives a role never asks the audio");
        s.label = Some("Mystery".into());
        s.name = "snare_top.wav".into();
        assert_eq!(pick_role(&s).0, "snare");
        assert_eq!(asks(), before, "a source name that gives a role never asks the audio");
        s.name = "0123456789abcdef0123456789abcdef".into();
        assert_eq!(pick_role(&s).0, "other");
        assert_eq!(
            asks(),
            before + 1,
            "no name gives a role: the audio is asked once (here the file is missing: no hint)"
        );
        s.ready = false;
        let _ = pick_role(&s);
        assert_eq!(asks(), before + 1, "a source whose audio is not here is not asked");
    }

    #[test]
    fn a_new_track_has_the_colour_of_its_role() {
        let (t, _) = make_track_audited(&labelled(Some("Snare Bottom")), Path::new("."));
        assert_eq!(t.role.as_deref(), Some("snare"));
        assert_eq!(t.color.as_deref(), Some(role_color("snare")));
    }

    #[test]
    fn a_new_daw_name_changes_an_automatic_role_and_never_a_role_of_the_user() {
        let snare = labelled(Some("Snare Bottom"));
        let mut auto = json!({"role": "other", "note": 36, "role_source": "guess"});
        assert!(apply_label_role(auto.as_object_mut().unwrap(), &snare));
        assert_eq!(
            (auto["role"].as_str(), auto["note"].as_i64()),
            (Some("snare"), Some(38))
        );
        let mut by_hand = json!({"role": "cymbal", "note": 49, "role_source": "user"});
        assert!(!apply_label_role(by_hand.as_object_mut().unwrap(), &snare));
        assert_eq!(by_hand["role"], "cymbal");
        // a note the user changed stays
        let mut note = json!({"role": "other", "note": 40, "role_source": "guess"});
        assert!(apply_label_role(note.as_object_mut().unwrap(), &snare));
        assert_eq!(
            (note["role"].as_str(), note["note"].as_i64()),
            (Some("snare"), Some(40))
        );
        // #569: the colour follows the role; a colour of the user stays
        assert_eq!(auto["color"], role_color("snare"));
        let mut mine = json!({"role": "other", "note": 36, "role_source": "guess", "color": "#112233"});
        assert!(apply_label_role(mine.as_object_mut().unwrap(), &snare));
        assert_eq!(mine["color"], "#112233");
        let mut same = json!({"role": "other", "note": 36, "role_source": "guess", "color": role_color("other")});
        assert!(apply_label_role(same.as_object_mut().unwrap(), &snare));
        assert_eq!(same["color"], role_color("snare"));
        // a name with no role leaves the role as it is
        let mut keep = json!({"role": "kick", "note": 36});
        assert!(!apply_label_role(
            keep.as_object_mut().unwrap(),
            &labelled(Some("Mystery"))
        ));
        assert!(!labelled(Some("Kick In")).same_as(&labelled(Some("Snare Bottom"))));
        assert!(
            !labelled(Some("Mystery")).same_as(&labelled(Some("Snare Bottom"))),
            "no role before, a role now"
        );
        assert!(
            labelled(Some("Kick In")).same_as(&labelled(Some("Mystery"))),
            "a name with no role leaves the role"
        );
        assert!(
            labelled(Some("Kick In")).same_as(&labelled(Some("Kick Inside"))),
            "a rename that keeps the role is no change"
        );
    }

    #[test]
    fn a_remake_of_a_track_record_never_asks_the_audio_for_a_role() {
        let cache = scratch("role-remake");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let hex = "0123456789abcdef0123456789abcdef";
        let mut src = snapshot_of(&cache, &id, 0, hex);
        let asks = || AUDIO_ASKS.with(std::cell::Cell::get);
        let before = asks();
        let first = doc.analyse(std::slice::from_ref(&src), false).unwrap();
        assert_eq!(
            asks(),
            before + 1,
            "a new track with no role in any name asks the audio once"
        );
        assert_eq!(first.role_audio.len(), 1, "the round says it");
        assert!(
            first.role_audio[0].1 > 44 && first.role_audio[0].1 <= 44 + 30 * 48_000 * 4,
            "bytes read: {:?}",
            first.role_audio
        );
        // a region change makes the track record again: the role is not asked again
        src.regions = vec![RegionRec {
            start_mod: 0.0,
            dur_mod: 1.0,
            start_play: 0.0,
        }];
        let second = doc.analyse(std::slice::from_ref(&src), false).unwrap();
        assert!(second.ran);
        assert_eq!(asks(), before + 1, "a remake computes no role and reads no audio");
        assert!(second.role_audio.is_empty());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_new_daw_name_starts_no_round_when_the_role_is_the_users_or_the_same() {
        let cache = scratch("role-noop");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let hex = "0123456789abcdef0123456789abcdef";
        let mut src = snapshot_of(&cache, &id, 0, hex);
        src.label = Some("Kick In".into());
        let _ = doc.analyse(std::slice::from_ref(&src), false).unwrap();
        // Kick -> Mystery -> Kick: no role change, no round
        src.label = Some("Mystery".into());
        assert!(!doc.analyse(std::slice::from_ref(&src), false).unwrap().ran);
        src.label = Some("Kick Inside".into());
        assert!(
            !doc.analyse(std::slice::from_ref(&src), false).unwrap().ran,
            "the same role again"
        );
        // the user sets the role by hand: a name that gives another role changes nothing and starts no round
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let name = doc.tracks[0].0.clone();
        svc.track_set_role(&sid, &name, "cymbal", None, None, None, None)
            .unwrap();
        src.label = Some("Snare Bottom".into());
        assert!(
            !doc.analyse(std::slice::from_ref(&src), false).unwrap().ran,
            "a role of the user: no round"
        );
        assert_eq!(svc.tracks_get(&sid).unwrap()["tracks"][name.as_str()]["role"], "cymbal");
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_daw_name_that_gives_the_role_the_track_already_has_starts_no_round() {
        let cache = scratch("role-same");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        // the role snare comes from the name of the source
        let mut src = snapshot_of(&cache, &id, 0, "snare_top.wav");
        let _ = doc.analyse(std::slice::from_ref(&src), false).unwrap();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let name = doc.tracks[0].0.clone();
        assert_eq!(svc.tracks_get(&sid).unwrap()["tracks"][name.as_str()]["role"], "snare");
        // the DAW name gives snare: the source counts as changed, the record keeps its role: the change is dropped
        src.label = Some("Snare".into());
        assert!(
            !doc.snaps[&0].same_as(&src),
            "a name that gives a role to a source with none is a change"
        );
        assert!(
            !doc.analyse(std::slice::from_ref(&src), false).unwrap().ran,
            "the role is already snare: no round"
        );
        assert_eq!(
            doc.snaps[&0].label.as_deref(),
            Some("Snare"),
            "the new snapshot is kept"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn kick_then_mystery_then_snare_changes_an_automatic_role_once() {
        let cache = scratch("role-chain");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut src = snapshot_of(&cache, &id, 0, "0123456789abcdef0123456789abcdef");
        src.label = Some("Kick In".into());
        let _ = doc.analyse(std::slice::from_ref(&src), false).unwrap();
        src.label = Some("Mystery".into());
        assert!(!doc.analyse(std::slice::from_ref(&src), false).unwrap().ran);
        src.label = Some("Snare".into());
        assert!(doc.analyse(std::slice::from_ref(&src), false).unwrap().ran);
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let name = doc.tracks[0].0.clone();
        let t = svc.tracks_get(&sid).unwrap();
        assert_eq!(
            (
                t["tracks"][name.as_str()]["role"].as_str(),
                t["tracks"][name.as_str()]["note"].as_i64()
            ),
            (Some("snare"), Some(38))
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_record_from_before_this_change_has_no_role_source_and_counts_as_automatic() {
        // the record of an archive of M1b9: a role from the hex name (other), a note, hits the user edited
        let mut rec = json!({"role": "other", "note": 36, "events": [{"t": 0.5, "v": 100, "edited": true}]});
        let snare = labelled(Some("Snare Top"));
        assert!(
            apply_label_role(rec.as_object_mut().unwrap(), &snare),
            "the role is guessed once"
        );
        assert_eq!(
            (rec["role"].as_str(), rec["note"].as_i64(), rec["role_source"].as_str()),
            (Some("snare"), Some(38), Some("guess"))
        );
        assert_eq!(rec["events"][0]["edited"], true, "every hit stays, the edited ones too");
        assert!(!apply_label_role(rec.as_object_mut().unwrap(), &snare), "and only once");
        // a note that was not the default note stays
        let mut own = json!({"role": "other", "note": 40});
        assert!(apply_label_role(own.as_object_mut().unwrap(), &snare));
        assert_eq!(own["note"].as_i64(), Some(40));
    }

    fn snapshot_of(cache: &Path, id: &str, seq: usize, name: &str) -> SourceSnapshot {
        let wav = wav_of(cache, id, seq, name);
        write_drum_wav(&wav, &[0.2, 0.9, 1.5], 2.5);
        SourceSnapshot {
            seq,
            name: name.into(),
            persistent_id: String::new(),
            sample_rate: 48_000.0,
            sample_count: 120_000,
            wav_len: std::fs::metadata(&wav).map_or(0, |m| m.len()),
            wav,
            ready: true,
            audio_gen: 0,
            content: None,
            regions: Vec::new(),
            label: None,
            order: i32::MAX,
        }
    }

    /// #577 (Q4): a source that the archive holds with no result keeps the settings of the session in its first round.
    #[test]
    fn a_source_held_without_a_result_keeps_its_session_settings_in_its_first_round() {
        let cache = scratch("kept");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut kept = HashMap::new();
        let mut m = Map::new();
        m.insert("role".into(), json!("tom"));
        m.insert("role_source".into(), json!("user"));
        m.insert("note".into(), json!(41));
        m.insert("params".into(), json!({"min_gap_ms": 77}));
        kept.insert(0, m);
        doc.keep_settings(kept);
        // the file name says snare, the session says tom with note 41: the session wins
        let src = snapshot_of(&cache, &id, 0, "snare.wav");
        doc.analyse(std::slice::from_ref(&src), false).unwrap();
        let svc = doc.service().unwrap();
        let sid = doc.sid.clone().unwrap();
        let got = settings_of(&svc, &sid, &["snare".to_string()]).unwrap();
        assert_eq!(got["snare"]["role"], "tom");
        assert_eq!(got["snare"]["note"], 41);
        assert_eq!(got["snare"]["params"]["min_gap_ms"], 77);
    }

    /// S7: a source that is gone before its first round leaves no values behind; a new source of the same name is a new track.
    #[test]
    fn the_kept_values_of_a_removed_source_never_reach_a_new_source_of_the_same_name() {
        let cache = scratch("kept-gone");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut m = Map::new();
        m.insert("role".into(), json!("tom"));
        m.insert("role_source".into(), json!("user"));
        m.insert("note".into(), json!(41));
        doc.keep_settings(HashMap::from([(0, m)]));
        // source 0 is removed; source 1 has the same file name and arrives
        let again = snapshot_of(&cache, &id, 1, "snare.wav");
        doc.analyse(std::slice::from_ref(&again), false).unwrap();
        let svc = doc.service().unwrap();
        let sid = doc.sid.clone().unwrap();
        let got = settings_of(&svc, &sid, &["snare".to_string()]).unwrap();
        assert_eq!(
            got["snare"]["role"], "snare",
            "a new track: the role of its name, not the old session"
        );
        assert_eq!(got["snare"]["note"], 38);
        assert!(doc.kept.is_empty(), "the entry of the gone source was dropped");
    }

    /// S8: a source whose record was lost in a round and comes back as new gets the values the document holds (the caller passes them by its
    /// seq); S9: a restore that comes after a first round replaces the project, and the values it brings win over the start values of that round.
    #[test]
    fn a_restore_after_a_first_round_wins_and_the_values_of_the_document_win_for_the_same_source() {
        let cache = scratch("kept-late");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let src = snapshot_of(&cache, &id, 0, "snare.wav");
        doc.analyse(std::slice::from_ref(&src), false).unwrap(); // a round that saw the source before the restore: built-in values
        let mut m = Map::new();
        m.insert("role".into(), json!("tom"));
        m.insert("role_source".into(), json!("user"));
        m.insert("note".into(), json!(41));
        // the restore (no track with a result) resets the project and the tracks of the service; the values wait for the source
        doc.restore(&[]).unwrap();
        doc.keep_settings(HashMap::from([(0, m)]));
        doc.analyse(std::slice::from_ref(&src), false).unwrap();
        let svc = doc.service().unwrap();
        let sid = doc.sid.clone().unwrap();
        let got = settings_of(&svc, &sid, &["snare".to_string()]).unwrap();
        assert_eq!(
            (got["snare"]["role"].as_str(), got["snare"]["note"].as_i64()),
            (Some("tom"), Some(41))
        );
    }

    fn defaults_with(text: &str) -> crate::userdefaults::Loaded {
        let d = scratch("ud");
        std::fs::write(d.join("defaults.json"), text).unwrap();
        crate::userdefaults::load_at(&d)
    }

    #[test]
    fn new_toms_take_the_notes_of_the_list_in_turn_and_the_last_when_the_list_is_used() {
        let d = defaults_with(
            r#"{"v":1,"roles":{"tom":{"notes":[50,48,47],"params":{"min_gap_ms":33}},"snare":{"note":40}}}"#,
        );
        let mut used: HashMap<String, Vec<i64>> = HashMap::new();
        used.entry("tom".into()).or_default().push(50); // a tom of the document uses 50
        let mut got = Vec::new();
        for _ in 0..5 {
            let mut rec = json!({"role": "tom", "note": 48, "params": {"refine": true}});
            apply_defaults(&mut rec, "tom", &d, &mut used);
            assert_eq!(rec["params"]["min_gap_ms"], 33);
            assert_eq!(rec["params"]["refine"], true, "a key the default does not name stays");
            got.push(rec["note"].as_i64().unwrap());
        }
        assert_eq!(got, [48, 47, 47, 47, 47]);
        let mut snare = json!({"role": "snare", "note": 38});
        apply_defaults(&mut snare, "snare", &d, &mut used);
        assert_eq!(snare["note"], 40);
        // a role with no entry keeps the built-in note and its params
        let mut hat = json!({"role": "hat", "note": 42});
        apply_defaults(&mut hat, "hat", &d, &mut used);
        assert_eq!(hat, json!({"role": "hat", "note": 42}));
    }

    #[test]
    fn a_role_that_the_daw_name_changes_keeps_a_note_the_user_set() {
        // the note equals the built-in note of the old role: it follows the new role
        let snare = SourceSnapshot {
            label: Some("Snare".into()),
            ..labelled(Some("Snare"))
        };
        let mut rec = json!({"role": "other", "note": 36});
        assert!(apply_label_role(rec.as_object_mut().unwrap(), &snare));
        assert_eq!(rec["note"], 38);
        let mut own = json!({"role": "other", "note": 41});
        assert!(apply_label_role(own.as_object_mut().unwrap(), &snare));
        assert_eq!(own["note"], 41, "a note that was set by hand stays");
    }

    #[test]
    fn the_export_settings_of_an_archive_are_range_checked_like_a_hostile_page() {
        let cache = scratch("exp");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut good = Map::new();
        good.insert("formats".into(), json!(["midi", "spikes"]));
        good.insert("midi_mode".into(), json!("single"));
        good.insert("compensate".into(), json!(false));
        assert!(doc.restore_export(&good).is_empty());
        let svc = doc.service().unwrap();
        let sid = doc.sid.clone().unwrap();
        let got = svc.export_last_get(&sid).unwrap();
        assert_eq!(got["export_last"]["midi_mode"], "single");
        assert_eq!(got["export_last"]["compensate"], false);
        assert_eq!(got["export_compensate"], false);
        // hostile values: each is refused and named, the good key stays
        let mut doc2 = DocService::new(scratch("exp2"), new_doc_id());
        let mut bad = Map::new();
        bad.insert("formats".into(), json!(["midi", "../../x"]));
        bad.insert("midi_mode".into(), json!("evil"));
        bad.insert("compensate".into(), json!("yes"));
        bad.insert("dest".into(), json!("/etc"));
        let refused = doc2.restore_export(&bad);
        assert!(refused.contains(&"formats".to_string()), "{refused:?}");
        let sid2 = doc2.sid.clone().unwrap();
        assert!(
            doc2.service().unwrap().export_last_get(&sid2).unwrap()["export_last"].is_null(),
            "nothing was set"
        );
        let mut half = Map::new();
        half.insert("formats".into(), json!(["audio"]));
        half.insert("midi_mode".into(), json!("evil"));
        half.insert("dest".into(), json!("/etc"));
        let refused = doc2.restore_export(&half);
        assert_eq!(refused, ["midi_mode"]);
        let last = doc2.service().unwrap().export_last_get(&sid2).unwrap();
        assert_eq!(last["export_last"]["formats"], json!(["audio"]));
        assert!(
            last["export_last"]["dest"].is_null(),
            "a dest of an archive is never taken"
        );
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drumspike-ara-test-{tag}-{}", new_doc_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn document_ids_and_folders_are_made_apart() {
        let cache = Path::new("/c");
        let (a, b) = (new_doc_id(), new_doc_id());
        assert_ne!(a, b);
        assert_eq!(a.len(), 16);
        assert_ne!(folder_of(cache, &a), folder_of(cache, &b));
        assert_eq!(folder_of(cache, &a), cache.join("documents").join(&a));
        assert_ne!(wav_of(cache, &a, 0, "kick.wav"), wav_of(cache, &b, 0, "kick.wav"));
    }

    #[test]
    fn a_later_round_gives_the_result_of_all_tracks_together_and_a_removal_analyses_the_rest_again() {
        let cache = scratch("rounds");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        assert_eq!(first.project_tracks, ["kick"]);
        assert_eq!(first.analysed, ["kick"]);
        assert!(
            first.events["kick"].as_array().is_some_and(|e| !e.is_empty()),
            "the detector found hits"
        );
        let snare = snapshot_of(&cache, &id, 1, "snare.wav");
        let second = doc.analyse(&[kick.clone(), snare.clone()], false).unwrap();
        assert_eq!(second.project_tracks, ["kick", "snare"]);
        assert_eq!(
            second.analysed,
            ["snare"],
            "no step changes the kick: its analysis is kept"
        );
        assert_eq!(second.reused, ["kick"]);
        assert_eq!(second.earlier_changed, 0);
        assert!(second.notes.contains_key(&0) && second.notes.contains_key(&1));
        // the result of the two rounds is the result of one analysis of both together
        let cache2 = scratch("rounds-ref");
        let id2 = new_doc_id();
        let mut one = DocService::new(cache2.clone(), id2.clone());
        let together = one
            .analyse(
                &[
                    snapshot_of(&cache2, &id2, 0, "kick.wav"),
                    snapshot_of(&cache2, &id2, 1, "snare.wav"),
                ],
                false,
            )
            .unwrap();
        assert_eq!(
            serde_json::to_string(&second.events).unwrap(),
            serde_json::to_string(&together.events).unwrap(),
            "byte for byte"
        );
        // the document on disk holds both tracks
        let text = std::fs::read_to_string(document_path(&doc.project_dir())).unwrap();
        let on_disk: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(on_disk["tracks"].as_object().unwrap().len(), 2);
        // a destroyed source leaves the project and the document; the rest is analysed again
        assert_eq!(doc.remove(0).unwrap(), ["snare"]);
        let rest = doc.analyse(std::slice::from_ref(&snare), false).unwrap();
        assert!(rest.ran, "a removal makes the next round run");
        assert_eq!(rest.analysed, ["snare"]);
        assert!(rest.added.is_empty());
        // nothing changed: no round
        assert!(!doc.analyse(&[snare], false).unwrap().ran);
        let text = std::fs::read_to_string(document_path(&doc.project_dir())).unwrap();
        let on_disk: Value = serde_json::from_str(&text).unwrap();
        assert!(on_disk["tracks"].get("kick").is_none() && on_disk["tracks"].get("snare").is_some());
        doc.shutdown();
        one.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        let _ = std::fs::remove_dir_all(&cache2);
    }

    /// R2: the new record of a changed source is refused: the OLD record stays, the round reports it,
    /// and the next round works.
    #[test]
    fn a_refused_record_keeps_the_old_one_and_the_next_round_works() {
        let cache = scratch("record-refused");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        let hits = first.events["kick"].as_array().unwrap().len();
        kick.regions = vec![RegionRec {
            start_mod: 0.0,
            dur_mod: 2.0,
            start_play: 0.0,
        }];
        kick.audio_gen += 1; // #840: other audio (a change of the regions alone makes no new record)
        doc.fail_rewrites = 1;
        let e = doc.analyse(std::slice::from_ref(&kick), false).unwrap_err();
        assert!(e.contains("the old record stays"), "{e}");
        assert_eq!(doc.track_names(), vec!["kick".to_string()]);
        let again = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        assert!(
            again.ran,
            "the change is still seen: the next round makes the new record"
        );
        assert!(again.events["kick"].as_array().unwrap().len() >= hits - 1);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// R2: a removal of a track that the project does not have counts as removed (no retries).
    #[test]
    fn the_removal_of_a_track_the_project_lacks_counts_as_removed() {
        let cache = scratch("remove-404");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        // the track goes behind the plugin's back
        let (svc, sid) = (doc.service().unwrap(), doc.sid.clone().unwrap());
        svc.tracks_remove(&sid, &["kick".to_string()], false).unwrap();
        let left = doc.remove(0).unwrap();
        assert!(left.is_empty());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_round_without_tracks_does_nothing() {
        let cache = scratch("empty");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id);
        let r = doc.analyse(&[], false).unwrap();
        assert!(r.analysed.is_empty() && r.events.is_empty());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn two_documents_keep_their_own_folders_and_numbering() {
        let cache = scratch("two");
        let (ida, idb) = (new_doc_id(), new_doc_id());
        let mut a = DocService::new(cache.clone(), ida.clone());
        let mut b = DocService::new(cache.clone(), idb.clone());
        let ra = a.analyse(&[snapshot_of(&cache, &ida, 0, "kick.wav")], false).unwrap();
        let rb = b.analyse(&[snapshot_of(&cache, &idb, 0, "kick.wav")], false).unwrap();
        assert_ne!(a.folder(), b.folder());
        assert!(wav_of(&cache, &ida, 0, "kick.wav").is_file() && wav_of(&cache, &idb, 0, "kick.wav").is_file());
        // the same audio in two documents gives the same events: nothing is shared
        assert_eq!(ra.events["kick"], rb.events["kick"]);
        assert_eq!(a.home(), a.folder().join("service"));
        a.shutdown();
        b.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_restore_opens_the_project_with_the_stored_events_and_decodes_nothing() {
        let cache = scratch("restore");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let snap = snapshot_of(&cache, &id, 0, "kick.wav");
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        doc.shutdown();
        // a new service on the same id (the new process): the WAV is gone, the events stay
        std::fs::remove_file(&snap.wav).unwrap();
        let mut again = DocService::new(cache.clone(), id.clone());
        let restored = again
            .restore(&[RestoredTrack {
                snapshot: snap,
                track: "kick".into(),
                events: stored.events["kick"].clone(),
                settings: Map::new(),
            }])
            .unwrap();
        assert_eq!(restored.events["kick"].to_string(), stored.events["kick"].to_string());
        assert!(restored.decode_counts.is_empty(), "{:?}", restored.decode_counts);
        assert_eq!(restored.project_tracks, ["kick"]);
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #568 D2: a restore of an archive that carries no document data keeps what the project on disk holds (a second
    /// restore in a new process); the fields that the archive carries override.
    #[test]
    fn a_restore_keeps_the_document_data_of_the_project_for_fields_the_archive_lacks() {
        let cache = scratch("restore-keep");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let snap = snapshot_of(&cache, &id, 0, "kick.wav");
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        svc.markers_set(&sid, &[json!({"t": 1.5, "note": "keep"})]).unwrap();
        svc.row_heights_set(&sid, &json!({"kick": 2.0})).unwrap();
        svc.tempo_map_set(
            &sid,
            &json!({"bpm": 95.0, "steps": [], "meter": [4, 4], "changes": [], "bar1_s": 0.0}),
        )
        .unwrap();
        let mut export = Map::new();
        export.insert("formats".into(), json!(["midi"]));
        export.insert("compensate".into(), json!(false));
        assert!(doc.restore_export(&export).is_empty());
        doc.shutdown();
        let t = || RestoredTrack {
            snapshot: snap.clone(),
            track: "kick".into(),
            events: stored.events["kick"].clone(),
            settings: Map::new(),
        };
        // a new service (a new process) restores an archive with none of these fields
        let mut again = DocService::new(cache.clone(), id.clone());
        again.restore(&[t()]).unwrap();
        let (svc2, sid2) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        assert_eq!(svc2.markers_get(&sid2).unwrap()["markers"][0]["note"], "keep");
        assert_eq!(svc2.row_heights_get(&sid2).unwrap()["heights"]["kick"], 2.0);
        assert_eq!(svc2.tempo_map_get(&sid2).unwrap()["map"]["bpm"], 95.0);
        let last = svc2.export_last_get(&sid2).unwrap();
        assert_eq!(last["export_last"]["formats"], json!(["midi"]));
        assert_eq!(last["export_compensate"], false);
        // a field of the archive overrides the kept one
        again.restore_document_data(
            &[],
            &Map::new(),
            Some(&json!({"bpm": 80.0, "steps": [], "meter": [4, 4], "changes": [], "bar1_s": 0.0})),
        );
        assert_eq!(
            again.service().unwrap().tempo_map_get(&sid2).unwrap()["map"]["bpm"],
            80.0
        );
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_restore_puts_back_what_the_user_set_and_guesses_nothing_for_a_track_the_archive_holds() {
        let cache = scratch("restore-settings");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let hex = "0123456789abcdef0123456789abcdef";
        let mut snap = snapshot_of(&cache, &id, 0, hex);
        snap.label = Some("Kick In".into());
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        let name = doc.tracks[0].0.clone();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        // the user sets a role, a note and a volume by hand
        svc.track_set_role(&sid, &name, "cymbal", Some(60), None, None, None)
            .unwrap();
        svc.track_set_mix(&sid, &name, Some(-3.0), None).unwrap();
        let settings = settings_of(&svc, &sid, std::slice::from_ref(&name)).unwrap();
        let held = settings[name.as_str()].as_object().unwrap();
        assert_eq!(held["role_source"], "user");
        assert!(!held.contains_key("events") && !held.contains_key("segments") && !held.contains_key("status"));
        doc.shutdown();
        // a new service (the new process) and a DAW name that would give another role
        snap.label = Some("Snare Top".into());
        let mut again = DocService::new(cache.clone(), id.clone());
        let t = |settings: Map<String, Value>| RestoredTrack {
            snapshot: snap.clone(),
            track: name.clone(),
            events: stored.events[name.as_str()].clone(),
            settings,
        };
        again.restore(&[t(held.clone())]).unwrap();
        let (svc2, sid2) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        let rec = svc2.tracks_get(&sid2).unwrap();
        let rec = &rec["tracks"][name.as_str()];
        assert_eq!(
            (rec["role"].as_str(), rec["note"].as_i64(), rec["role_source"].as_str()),
            (Some("cymbal"), Some(60), Some("user"))
        );
        assert_eq!(rec["volume_db"], -3.0);
        assert_eq!(
            svc2.events_get(&sid2, &name).unwrap()["events"].to_string(),
            stored.events[name.as_str()].to_string(),
            "the hits are the stored ones"
        );
        again.shutdown();
        // an archive of an earlier plugin holds no settings: the role is guessed, as it always was
        let mut old = DocService::new(cache.clone(), id.clone());
        old.restore(&[t(Map::new())]).unwrap();
        let (svc3, sid3) = (old.svc.clone().unwrap(), old.sid.clone().unwrap());
        assert_eq!(
            svc3.tracks_get(&sid3).unwrap()["tracks"][name.as_str()]["role"],
            "snare"
        );
        old.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    /// #610: two audio files of one DAW track, the first holds a mark, the second a copy of it. Returns the document, the
    /// two track names, their snapshots and the stored events.
    fn two_files_with_copies(
        tag: &str,
    ) -> (
        DocService,
        PathBuf,
        String,
        [String; 2],
        [SourceSnapshot; 2],
        Vec<Value>,
    ) {
        let cache = scratch(tag);
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let snaps = [
            snapshot_of(&cache, &id, 0, "kick a.wav"),
            snapshot_of(&cache, &id, 1, "kick b.wav"),
        ];
        let stored = doc.analyse(&snaps, false).unwrap();
        let names = [doc.tracks[0].0.clone(), doc.tracks[1].0.clone()];
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        svc.track_learn_mark(&sid, &names[0], "this", Some((0.0, 2.0)), None)
            .unwrap();
        svc.track_learn_adopt_with(&sid, &names[1], &names[0], None, true)
            .unwrap();
        let events = names.iter().map(|n| stored.events[n.as_str()].clone()).collect();
        (doc, cache, id, names, snaps, events)
    }

    fn restored_of(
        names: &[String; 2],
        snaps: &[SourceSnapshot; 2],
        events: &[Value],
        settings: [Map<String, Value>; 2],
    ) -> Vec<RestoredTrack> {
        settings
            .into_iter()
            .enumerate()
            .map(|(i, settings)| RestoredTrack {
                snapshot: snaps[i].clone(),
                track: names[i].clone(),
                events: events[i].clone(),
                settings,
            })
            .collect()
    }

    /// #610 F1: the archive outlives the service. The track list shows the copies of Learn marks without their vectors; an
    /// archive that kept that answer would name a store that a new service does not have, and the copies would be lost.
    #[test]
    fn an_archive_keeps_the_copies_with_their_vectors_and_a_new_service_restores_them() {
        let (mut doc, cache, id, names, snaps, events) = two_files_with_copies("copies");
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let shown = svc.tracks_get(&sid).unwrap()["tracks"][names[1].as_str()]["learn"].clone();
        assert!(shown["row"][0].get("fps").is_none(), "the list shows the copy light");
        let held = svc.tracks_get_full(&sid).unwrap()["tracks"][names[1].as_str()]["learn"].clone();
        let n = held["row"][0]["fps"].as_array().unwrap().len();
        assert!(n >= 2, "the copy holds its vectors: {n}");
        let archive = settings_of(&svc, &sid, &names).unwrap();
        assert_eq!(
            archive[names[1].as_str()]["learn"],
            held,
            "the archive holds the full entry"
        );
        doc.shutdown();
        let mut again = DocService::new(cache.clone(), id);
        let got = again
            .restore(&restored_of(
                &names,
                &snaps,
                &events,
                [
                    map(archive[names[0].as_str()].clone()),
                    map(archive[names[1].as_str()].clone()),
                ],
            ))
            .unwrap();
        assert!(got.dropped_copies.is_empty(), "{:?}", got.dropped_copies);
        let (svc2, sid2) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        assert_eq!(
            svc2.tracks_get_full(&sid2).unwrap()["tracks"][names[1].as_str()]["learn"],
            held,
            "the vectors of the new service are the stored ones"
        );
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #610 G2: the first round of a source that the archive held with no result lays the settings over the new record. A
    /// light entry in them is dropped, and the round's result names it.
    #[test]
    fn a_light_entry_in_the_kept_settings_of_a_first_round_is_dropped_and_reported() {
        let cache = scratch("kept-light");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut m = Map::new();
        m.insert("volume_db".into(), json!(-5.0));
        m.insert(
            "learn".into(),
            json!({"on": true, "threshold": 0.5, "auto": true, "method": "patch-2", "marks": [],
                "row": [{"id": "m7", "from": "kick", "kind": "not", "at": [0.2], "n": 1, "dim": 191,
                         "ref": "00000000000000000000000000000000"}]}),
        );
        doc.keep_settings(HashMap::from([(0, m)]));
        let src = snapshot_of(&cache, &id, 0, "snare.wav");
        let got = doc.analyse(std::slice::from_ref(&src), false).unwrap();
        assert_eq!(got.dropped_copies, vec!["snare: m7 of kick".to_string()]);
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let rec = svc.tracks_get_full(&sid).unwrap();
        assert!(
            rec["tracks"]["snare"]["learn"].get("row").is_none(),
            "the copy without vectors is gone"
        );
        assert_eq!(
            rec["tracks"]["snare"]["volume_db"], -5.0,
            "the rest of the settings is kept"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #610 F1, the defence: an archive entry without vectors (light, an unknown `ref`) does not lose the track. The track is
    /// restored without that copy, the report names it, and nothing else of the track is lost.
    #[test]
    fn a_light_entry_in_an_archive_drops_only_that_copy_and_the_report_names_it() {
        let (mut doc, cache, id, names, snaps, events) = two_files_with_copies("light");
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        svc.track_set_mix(&sid, &names[1], Some(-4.0), None).unwrap();
        let mut archive = settings_of(&svc, &sid, &names).unwrap();
        let e = archive[names[1].as_str()]["learn"]["row"][0].clone();
        archive[names[1].as_str()]["learn"]["row"][0] = json!({"id": e["id"], "from": e["from"], "kind": e["kind"], "at": e["at"],
            "n": 3, "dim": 191, "ref": "00000000000000000000000000000000"});
        doc.shutdown();
        let mut again = DocService::new(cache.clone(), id);
        let got = again
            .restore(&restored_of(
                &names,
                &snaps,
                &events,
                [
                    map(archive[names[0].as_str()].clone()),
                    map(archive[names[1].as_str()].clone()),
                ],
            ))
            .unwrap();
        assert_eq!(got.project_tracks.len(), 2, "no track is lost");
        assert_eq!(
            got.dropped_copies,
            vec![format!(
                "{}: {} of {}",
                names[1],
                e["id"].as_str().unwrap(),
                e["from"].as_str().unwrap()
            )]
        );
        let (svc2, sid2) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        let rec = svc2.tracks_get_full(&sid2).unwrap();
        let rec = &rec["tracks"][names[1].as_str()];
        assert!(rec["learn"].get("row").is_none(), "the copy without vectors is gone");
        assert_eq!(rec["volume_db"], -4.0, "the rest of the track is kept");
        assert_eq!(
            svc2.events_get(&sid2, &names[1]).unwrap()["events"],
            events[1],
            "so are its hits"
        );
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_failed_read_or_a_missing_track_keeps_the_old_settings() {
        let old = map(json!({"a": {"role": "snare"}, "b": {"role": "kick"}, "gone": {"role": "hat"}}));
        let names = ["a".to_string(), "b".to_string()];
        // the read failed: the old map stays whole
        assert_eq!(merge_settings(&old, None, &names), old);
        // `b` is not in the answer: its old entry stays; `a` is replaced; `gone` leaves with its track
        let fresh = map(json!({"a": {"role": "tom"}}));
        let merged = merge_settings(&old, Some(fresh), &names);
        assert_eq!(
            Value::Object(merged),
            json!({"a": {"role": "tom"}, "b": {"role": "kick"}})
        );
    }

    #[test]
    fn every_key_of_a_track_answer_is_a_setting_or_computed() {
        let cache = scratch("keys");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut snap = snapshot_of(&cache, &id, 0, "kick.wav");
        snap.label = Some("Kick In".into());
        let _ = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        svc.track_set_mix(&sid, "kick", Some(-3.0), Some(0.5)).unwrap();
        let all = svc.tracks_get(&sid).unwrap();
        for key in all["tracks"]["kick"].as_object().unwrap().keys() {
            assert!(
                SETTINGS.contains(&key.as_str()) || NOT_SETTINGS.contains(&key.as_str()),
                "the answer of the service has a key `{key}` that is neither a setting nor computed: decide it in service.rs"
            );
        }
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn the_overlay_takes_only_settings_and_all_of_them_and_survives_a_hostile_archive() {
        let base = json!({"role": "other", "note": 36, "mix_mode": "average", "source": {"kind": "wav"}, "segments": [{"start": 0.0}]});
        let hostile = map(json!({
            "role": "cymbal", "note": 60, "role_source": "user", "role_match": null, "color": "#112233",
            "params": {"min_gap_ms": 30, "shift_samples": 12}, "mix_mode": "ffmpeg", "volume_db": -3.0, "pan": 0.5,
            "follows": "kick", "detector": {"detector": "rust-dsp"}, "learn": {"marks": [1]}, "layer": {"file": "x.wav"},
            "sampler": {"o": 1}, "status": "offline", "offline": true, "source": null, "segments": "x", "events": 5,
            "sr": 1, "n_samples": 2, "duration": 3.0, "zz_unknown": 1
        }));
        let v = overlay_settings(&base, &hostile).expect("a valid record");
        for (k, want) in [
            ("role", json!("cymbal")),
            ("note", json!(60)),
            ("role_source", json!("user")),
            ("color", json!("#112233")),
            ("params", json!({"min_gap_ms": 30, "shift_samples": 12})),
            ("mix_mode", json!("ffmpeg")),
            ("volume_db", json!(-3.0)),
            ("pan", json!(0.5)),
            ("follows", json!("kick")),
            ("detector", json!({"detector": "rust-dsp"})),
            ("learn", json!({"marks": [1]})),
            ("layer", json!({"file": "x.wav"})),
            ("sampler", json!({"o": 1})),
        ] {
            assert_eq!(v[k], want, "{k}");
        }
        assert_eq!(v["source"], base["source"], "the source is never laid over");
        assert_eq!(v["segments"], base["segments"], "the segments neither");
        for k in [
            "status",
            "offline",
            "events",
            "sr",
            "n_samples",
            "duration",
            "zz_unknown",
        ] {
            assert!(v.get(k).is_none(), "{k} is not a setting");
        }
        // a wrong type (a note that is a string, a pan that is a list) is not laid over; the rest is
        let v = overlay_settings(
            &base,
            &map(json!({"role": "snare", "note": "high", "pan": [1], "volume_db": -6.0})),
        )
        .unwrap();
        assert_eq!(
            (v["role"].as_str(), v["note"].as_i64(), v["volume_db"].as_f64()),
            (Some("snare"), Some(36), Some(-6.0))
        );
        assert!(v.get("pan").is_none());
    }

    #[test]
    fn a_settings_map_with_no_role_guesses_the_role_and_takes_the_rest() {
        let cache = scratch("restore-norole");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut snap = snapshot_of(&cache, &id, 0, "0123456789abcdef0123456789abcdef");
        snap.label = Some("Snare Top".into());
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        let name = doc.tracks[0].0.clone();
        doc.shutdown();
        let mut again = DocService::new(cache.clone(), id.clone());
        again
            .restore(&[RestoredTrack {
                snapshot: snap,
                track: name.clone(),
                events: stored.events[name.as_str()].clone(),
                settings: map(json!({"volume_db": -3.0, "note": 77, "status": "offline"})),
            }])
            .unwrap();
        let (svc, sid) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        let t = svc.tracks_get(&sid).unwrap();
        let t = &t["tracks"][name.as_str()];
        assert_eq!(
            (t["role"].as_str(), t["note"].as_i64()),
            (Some("snare"), Some(38)),
            "a guessed role with its note, not no role"
        );
        assert_eq!(t["volume_db"], -3.0, "the other setting comes over it");
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn an_automatic_role_from_an_archive_follows_a_new_daw_name_after_the_restore() {
        let cache = scratch("restore-follow");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut snap = snapshot_of(&cache, &id, 0, "0123456789abcdef0123456789abcdef");
        snap.label = Some("Kick In".into());
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        let name = doc.tracks[0].0.clone();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let settings = settings_of(&svc, &sid, std::slice::from_ref(&name)).unwrap();
        let held = settings[name.as_str()].as_object().unwrap().clone();
        assert_eq!(held["role"], "kick");
        doc.shutdown();
        let mut again = DocService::new(cache.clone(), id.clone());
        again
            .restore(&[RestoredTrack {
                snapshot: snap.clone(),
                track: name.clone(),
                events: stored.events[name.as_str()].clone(),
                settings: held,
            }])
            .unwrap();
        // the DAW name changes after the restore: the automatic role follows, with one round
        snap.label = Some("Snare Bottom".into());
        assert!(again.analyse(std::slice::from_ref(&snap), false).unwrap().ran);
        let (svc2, sid2) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        assert_eq!(
            svc2.tracks_get(&sid2).unwrap()["tracks"][name.as_str()]["role"],
            "snare"
        );
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #797: a track of an archive (stored with `role`, `role_source`, `note`), restored with the live snapshot that has the label `label`.
    /// Returns the open document and the record of the track after the restore, and the result.
    fn restore_with_label(
        tag: &str,
        stored: (&str, Option<&str>, i64),
        label: Option<&str>,
    ) -> (DocService, SourceSnapshot, Value, RestoreResult) {
        let cache = scratch(tag);
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut snap = snapshot_of(&cache, &id, 0, "0123456789abcdef0123456789abcdef");
        let first = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        let name = doc.tracks[0].0.clone();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let mut held = settings_of(&svc, &sid, std::slice::from_ref(&name)).unwrap()[name.as_str()]
            .as_object()
            .unwrap()
            .clone();
        held.insert("role".into(), json!(stored.0));
        match stored.1 {
            Some(src) => held.insert("role_source".into(), json!(src)),
            None => held.remove("role_source"),
        };
        held.insert("note".into(), json!(stored.2));
        doc.shutdown();
        let mut again = DocService::new(cache, id);
        snap.label = label.map(str::to_string);
        let result = again
            .restore(&[RestoredTrack {
                snapshot: snap.clone(),
                track: name.clone(),
                events: first.events[name.as_str()].clone(),
                settings: held,
            }])
            .unwrap();
        let (svc2, sid2) = (again.svc.clone().unwrap(), again.sid.clone().unwrap());
        let rec = svc2.tracks_get(&sid2).unwrap()["tracks"][name.as_str()].clone();
        (again, snap, rec, result)
    }

    #[test]
    fn a_restored_track_takes_the_role_of_its_label_and_the_next_round_finds_its_hits_again_once() {
        // rule 1 and 3 of #797: the archive holds tom (from the audio), the DAW now says "Kick In"
        let (mut doc, snap, rec, result) =
            restore_with_label("restore-role", ("tom", Some("audio"), 48), Some("Kick In"));
        assert_eq!(rec["role"], "kick");
        assert_eq!(rec["role_source"], "guess");
        assert_eq!(rec["role_match"], "kick");
        assert_eq!(rec["note"], 36, "the note was the default note of tom: it follows");
        assert_eq!(rec["color"], role_color("kick"));
        assert_eq!(result.redetect, [0], "the restore names the source whose role changed");
        assert!(
            doc.analyse(std::slice::from_ref(&snap), false).unwrap().ran,
            "one round finds the hits again"
        );
        // rule 4: no loop
        assert!(!doc.analyse(std::slice::from_ref(&snap), false).unwrap().ran);
        doc.shutdown();
    }

    #[test]
    fn a_role_the_user_chose_and_a_hand_set_note_stay_after_a_restore() {
        // rule 2
        let (mut doc, snap, rec, result) =
            restore_with_label("restore-role-user", ("tom", Some("user"), 48), Some("Kick In"));
        assert_eq!(
            (rec["role"].as_str(), rec["role_source"].as_str()),
            (Some("tom"), Some("user"))
        );
        assert!(result.redetect.is_empty());
        assert!(
            !doc.analyse(std::slice::from_ref(&snap), false).unwrap().ran,
            "no round for a role the user chose"
        );
        doc.shutdown();
        let (mut doc, _snap, rec, result) =
            restore_with_label("restore-role-note", ("tom", Some("audio"), 77), Some("Kick In"));
        assert_eq!(
            (rec["role"].as_str(), rec["note"].as_i64()),
            (Some("kick"), Some(77)),
            "a note that is no default stays"
        );
        assert_eq!(result.redetect, [0]);
        doc.shutdown();
    }

    #[test]
    fn a_role_with_no_source_follows_the_label_and_a_label_without_a_role_changes_nothing() {
        // the older build stored role "other" with no source
        let (mut doc, _s, rec, result) =
            restore_with_label("restore-role-none", ("other", None, 36), Some("Snare Top"));
        assert_eq!(
            (rec["role"].as_str(), rec["role_source"].as_str()),
            (Some("snare"), Some("guess"))
        );
        assert_eq!(result.redetect, [0]);
        doc.shutdown();
        // rule 5: "Drums" gives no role; no label gives none either
        for (tag, label) in [("restore-role-drums", Some("Drums")), ("restore-role-nolabel", None)] {
            let (mut doc, snap, rec, result) = restore_with_label(tag, ("tom", Some("audio"), 48), label);
            assert_eq!(rec["role"], "tom", "{tag}");
            assert!(result.redetect.is_empty(), "{tag}");
            assert!(!doc.analyse(std::slice::from_ref(&snap), false).unwrap().ran, "{tag}");
            doc.shutdown();
        }
    }

    #[test]
    fn the_same_label_after_a_restore_changes_nothing_the_second_time() {
        // rule 4: the saved session holds kick/guess, the label says "Kick In": nothing to do
        let (mut doc, snap, rec, result) =
            restore_with_label("restore-role-again", ("kick", Some("guess"), 36), Some("Kick In"));
        assert_eq!(rec["role"], "kick");
        assert!(result.redetect.is_empty());
        assert!(!doc.analyse(std::slice::from_ref(&snap), false).unwrap().ran);
        doc.shutdown();
    }

    #[test]
    fn a_restored_track_without_audio_answers_the_offline_error_not_a_panic() {
        let cache = scratch("offline");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let snap = snapshot_of(&cache, &id, 0, "kick.wav");
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        doc.shutdown();
        std::fs::remove_file(&snap.wav).unwrap(); // the new process has no audio yet
        let mut again = DocService::new(cache.clone(), id);
        again
            .restore(&[RestoredTrack {
                snapshot: snap.clone(),
                track: "kick".into(),
                events: stored.events["kick"].clone(),
                settings: Map::new(),
            }])
            .unwrap();
        // the project opens and answers the events without audio
        let svc = again.svc.clone().unwrap();
        let sid = again.sid.clone().unwrap();
        assert_eq!(
            svc.events_get(&sid, "kick").unwrap()["events"].to_string(),
            stored.events["kick"].to_string()
        );
        // a call that needs the audio answers the app's error, it does not panic
        let started = svc.analyze_start(&sid, Some(vec!["kick".into()]), None, None);
        let answer = match started {
            Err(e) => e.message,
            Ok(_) => loop {
                let st = svc.analyze_status(&sid);
                if st["state"] == "done" {
                    break st["tracks"]["kick"]["error"].as_str().unwrap_or("no error").to_string();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            },
        };
        assert!(
            answer.to_lowercase().contains("offline")
                || answer.to_lowercase().contains("not found")
                || answer.to_lowercase().contains("no such"),
            "the app's own error: {answer}"
        );
        // the round of the plugin skips a track without audio and keeps its stored events
        let mut restored_snap = snap;
        restored_snap.ready = false;
        let round = again.analyse(&[restored_snap], true).unwrap();
        assert!(round.analysed.is_empty());
        assert_eq!(
            round.skipped.len(),
            1,
            "the restored track without audio is named: {:?}",
            round.skipped
        );
        assert_eq!(round.events["kick"].to_string(), stored.events["kick"].to_string());
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_restored_track_is_pointed_at_the_new_cache_file_and_keeps_its_hits() {
        // F6 (#582): the record of a restored track is made when the cache file does not exist; when the reader has
        // written the file, the service called the track offline (changed) until the record is pointed at it
        let cache = scratch("repoint");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let snap = snapshot_of(&cache, &id, 0, "kick.wav");
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        doc.shutdown();
        let bytes = std::fs::read(&snap.wav).unwrap();
        std::fs::remove_file(&snap.wav).unwrap(); // the new document has no file of this source yet
        let mut again = DocService::new(cache.clone(), id);
        let mut restored_snap = snap.clone();
        restored_snap.ready = false;
        again
            .restore(&[RestoredTrack {
                snapshot: restored_snap,
                track: "kick".into(),
                events: stored.events["kick"].clone(),
                settings: Map::new(),
            }])
            .unwrap();
        std::fs::write(&snap.wav, bytes).unwrap(); // the reader wrote the file
        let status = |d: &DocService| {
            let svc = d.svc.clone().unwrap();
            svc.tracks_get(d.sid.as_ref().unwrap()).unwrap()["tracks"]["kick"]["status"]
                .as_str()
                .unwrap_or("")
                .to_string()
        };
        assert_eq!(
            status(&again),
            "changed",
            "the defect: the file is there, the record knows no identity"
        );
        let rows = again.repoint(&[(0, snap.wav.clone())]).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].before.as_str(), rows[0].after.as_str(), rows[0].repointed),
            ("changed", "ok", true)
        );
        assert_eq!(status(&again), "ok");
        assert_eq!(rows[0].events_json, stored.events["kick"].to_string(), "the hits stay");
        // a track that is online is left as it is
        let rows = again.repoint(&[(0, snap.wav.clone())]).unwrap();
        assert!(!rows[0].repointed && rows[0].after == "ok");
        assert!(!again.save_owed, "the save of the repointed record passed");
        // S4: a save that failed stays owed; the next call finds the track `ok` in memory and still saves
        again.save_owed = true;
        let rows = again.repoint(&[(0, snap.wav.clone())]).unwrap();
        assert!(!rows[0].repointed && !again.save_owed, "the owed save was made");
        // a source with no track gives no row (the caller keeps its mark and asks again)
        assert!(again.repoint(&[(5, snap.wav.clone())]).unwrap().is_empty());
        // S5: the text of a busy service starts with the code, the way the round deferral reads it
        assert!(err(drumspike_app::AppError::conflict("a job of the page is running")).starts_with("409"));
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// A restored track whose cache file is back but whose record has no identity (status `changed`), with its service.
    pub(crate) fn changed_restored_track(name: &str) -> (std::path::PathBuf, DocService, SourceSnapshot) {
        let cache = scratch(name);
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let snap = snapshot_of(&cache, &id, 0, "kick.wav");
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        doc.shutdown();
        let bytes = std::fs::read(&snap.wav).unwrap();
        std::fs::remove_file(&snap.wav).unwrap();
        let mut again = DocService::new(cache.clone(), id);
        let mut restored_snap = snap.clone();
        restored_snap.ready = false;
        again
            .restore(&[RestoredTrack {
                snapshot: restored_snap,
                track: "kick".into(),
                events: stored.events["kick"].clone(),
                settings: Map::new(),
            }])
            .unwrap();
        std::fs::write(&snap.wav, bytes).unwrap();
        (cache, again, snap)
    }

    #[test]
    fn the_repair_makes_one_try_on_a_busy_service_and_never_sleeps() {
        // #586: the repair runs on the worker with the service lock held; a 409 must come back at once, and the
        // retry helper (up to 10 sleeps of 100 ms) stays for the round's own calls
        let (cache, mut doc, snap) = changed_restored_track("repair-busy");
        busy_test::reset(u32::MAX);
        let e = doc.repoint_once(&[(0, snap.wav.clone())]).unwrap_err();
        assert!(e.starts_with("409"), "the worker reads the code in front: {e}");
        assert_eq!(busy_test::SLEEPS.with(|c| c.get()), 0, "the retry helper never slept");
        assert_eq!(busy_test::CALLS.with(|c| c.get()), 1, "one try");
        // the same call through the retry helper (the round): bounded at 10 sleeps, 11 tries
        busy_test::reset(u32::MAX);
        let e = doc.repoint(&[(0, snap.wav.clone())]).unwrap_err();
        assert!(e.starts_with("409"));
        assert_eq!(
            busy_test::SLEEPS.with(|c| c.get()),
            10,
            "the round keeps its bounded retry"
        );
        assert_eq!(busy_test::CALLS.with(|c| c.get()), 11);
        // nothing was changed by the busy tries: the track is still the restored one, and a free service repairs it
        busy_test::reset(0);
        let rows = doc.repoint_once(&[(0, snap.wav.clone())]).unwrap();
        assert_eq!(
            (rows[0].before.as_str(), rows[0].after.as_str(), rows[0].repointed),
            ("changed", "ok", true)
        );
        assert_eq!(busy_test::SLEEPS.with(|c| c.get()), 0);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn the_page_knows_the_track_between_every_two_calls_of_the_repair() {
        // a page command runs on the request thread with no `DocService` lock: between two calls of the repair it must
        // find the track (it was removed and restored: `events_get` answered 400 "unknown track" in between)
        let (cache, mut doc, snap) = changed_restored_track("repair-known");
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen2 = std::rc::Rc::clone(&seen);
        busy_test::reset(0);
        busy_test::AFTER.set(Some(Box::new(move || {
            seen2
                .borrow_mut()
                .push(svc.events_get(&sid, "kick").map(|_| ()).map_err(|e| e.message));
        })));
        let rows = doc.repoint_once(&[(0, snap.wav.clone())]);
        busy_test::AFTER.set(None);
        assert!(rows.unwrap()[0].repointed);
        assert!(!seen.borrow().is_empty(), "the repair made no call");
        assert_eq!(*seen.borrow(), vec![Ok(()); seen.borrow().len()]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn the_page_knows_the_track_between_every_two_calls_of_a_round_with_a_changed_source() {
        // the same page command as above, in a round that makes the record of a changed source again
        let cache = scratch("changed-known");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut kick = snapshot_of(&cache, &id, 0, "kick.wav");
        doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        kick.audio_gen += 1; // other audio: the record is made again
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen2 = std::rc::Rc::clone(&seen);
        busy_test::reset(0);
        busy_test::AFTER.set(Some(Box::new(move || {
            seen2
                .borrow_mut()
                .push(svc.events_get(&sid, "kick").map(|_| ()).map_err(|e| e.message));
        })));
        let round = doc.analyse(std::slice::from_ref(&kick), false);
        busy_test::AFTER.set(None);
        assert!(round.unwrap().ran);
        assert!(!seen.borrow().is_empty(), "the round made no call");
        assert_eq!(*seen.borrow(), vec![Ok(()); seen.borrow().len()]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_save_that_is_busy_after_the_repair_is_saved_and_announced_by_the_next_try() {
        // #586: the record is pointed, the save answers 409 (one try): the call fails with the code in front; the next
        // call finds the track ok, saves, and still reports the repoint so the page reads the project again
        let (cache, mut doc, snap) = changed_restored_track("repair-busy-save");
        let wavs = [(0, snap.wav.clone())];
        // the first busy-aware call (the repoint of the record) passes, the second (the save) answers 409
        busy_test::reset_after(1, u32::MAX);
        let e = doc.repoint_once(&wavs).unwrap_err();
        assert!(e.starts_with("409"), "{e}");
        assert_eq!(busy_test::SLEEPS.with(|c| c.get()), 0, "one try, no sleep");
        assert!(
            doc.save_owed && doc.reload_owed,
            "the pointed record waits for its save and its reload"
        );
        busy_test::reset(0);
        let rows = doc.repoint_once(&wavs).unwrap();
        assert!(
            rows[0].after == "ok" && rows[0].repointed,
            "the next try saves and still tells the page (it could not be told before)"
        );
        assert!(!doc.save_owed && !doc.reload_owed);
        // a track that is online and has nothing owed is not announced again
        let rows = doc.repoint_once(&wavs).unwrap();
        assert!(!rows[0].repointed);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #630: the hits and the audio of a restored document, with no candidates (an empty cache folder).
    fn restored_without_candidates(
        name: &str,
        edit: impl Fn(&mut Vec<Value>),
    ) -> (std::path::PathBuf, DocService, Vec<Value>) {
        let cache = scratch(name);
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut snap = snapshot_of(&cache, &id, 0, "kick.wav");
        // three loud hits and three weak ones: the slider decides the weak ones
        write_drum_wav_amp(
            &snap.wav,
            &[
                (0.2, 0.9),
                (0.9, 0.9),
                (1.5, 0.9),
                (2.0, 0.05),
                (2.5, 0.03),
                (3.0, 0.02),
            ],
            3.6,
        );
        snap.sample_count = 3 * 57_600;
        snap.wav_len = std::fs::metadata(&snap.wav).map_or(0, |m| m.len());
        let stored = doc.analyse(std::slice::from_ref(&snap), false).unwrap();
        doc.shutdown();
        let mut hits = stored.events["kick"].as_array().cloned().unwrap();
        edit(&mut hits);
        let bytes = std::fs::read(&snap.wav).unwrap();
        std::fs::remove_file(&snap.wav).unwrap();
        let mut again = DocService::new(cache.clone(), id);
        let mut restored_snap = snap.clone();
        restored_snap.ready = false;
        again
            .restore(&[RestoredTrack {
                snapshot: restored_snap,
                track: "kick".into(),
                events: json!(hits),
                settings: Map::new(),
            }])
            .unwrap();
        std::fs::write(&snap.wav, bytes).unwrap();
        again.repoint(&[(0, snap.wav.clone())]).unwrap();
        // the empty cache folder of a session that moved: the candidates are not there
        let dir = again.project_dir().join(drumspike_core::project::ANALYSIS_DIR);
        let _ = std::fs::remove_dir_all(dir);
        (cache, again, hits)
    }

    fn pick_count(doc: &DocService, v: f64) -> Result<u64, String> {
        let p = json!({"thresholds": drumspike_app::sensitivity::thresholds_of(v), "sensitivity": v,
                       "min_gap_ms": 20, "refine": true, "shift_samples": 0, "vel_lo_db": -40, "vel_hi_db": -6});
        let svc = doc.svc.clone().unwrap();
        svc.track_repick(doc.sid.as_ref().unwrap(), "kick", p.as_object(), false)
            .map(|r| r["n_events"].as_u64().unwrap_or(0))
            .map_err(err)
    }

    #[test]
    fn after_a_restore_the_candidates_are_made_again_and_the_slider_changes_the_hits() {
        // #630: a restored document holds the hits and no candidates: the slider moved and no hit changed
        let (cache, mut doc, hits) = restored_without_candidates("candidates-again", |_| {});
        let e = pick_count(&doc, 5.0).unwrap_err();
        assert!(
            e.contains("re-analyze it once"),
            "the defect: no candidates after the restore: {e}"
        );
        let made = doc.rebuild_candidates().unwrap();
        assert_eq!(made.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["kick"]);
        let (tight, loose) = (pick_count(&doc, 5.0).unwrap(), pick_count(&doc, 150.0).unwrap());
        assert!(
            tight < loose,
            "a looser slider gives more hits: {tight} against {loose}"
        );
        // the hits are those of the archive, byte for byte
        let svc = doc.svc.clone().unwrap();
        let now = svc.events_get(doc.sid.as_ref().unwrap(), "kick").unwrap()["events"].clone();
        assert_eq!(now, json!(hits), "the restore step changes no hit");
        // nothing to do the second time
        assert!(doc.rebuild_candidates().unwrap().is_empty());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn the_candidates_step_leaves_edited_added_and_deleted_hits_as_they_are() {
        let edit = |h: &mut Vec<Value>| {
            h.remove(0); // a deleted detected hit must not come back
            h[0]["v"] = json!(7); // a velocity the user set
            h.push(json!({"t": 3.3, "v": 100, "added": true})); // a hit added by hand
            h.push(json!({"t": 1.2, "v": 90, "edited": true, "keep": true})); // a hit the user keeps
            h.sort_by(|a, b| a["t"].as_f64().partial_cmp(&b["t"].as_f64()).unwrap());
        };
        let (cache, mut doc, hits) = restored_without_candidates("candidates-edits", edit);
        doc.rebuild_candidates().unwrap();
        let svc = doc.svc.clone().unwrap();
        let now = svc.events_get(doc.sid.as_ref().unwrap(), "kick").unwrap()["events"].clone();
        assert_eq!(
            now,
            json!(hits),
            "every hit, edited, added or deleted, is as the archive held it"
        );
        assert!(pick_count(&doc, 150.0).is_ok(), "the slider works");
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// What a reader of the service (a store of the host, the page) sees of the hits of `track` while `work` runs: every
    /// distinct list the poller read, and the result of `work`.
    fn hits_seen_during<T: Send>(doc: &mut DocService, work: impl FnOnce(&mut DocService) -> T) -> (Vec<Value>, T) {
        let svc = doc.svc.clone().unwrap();
        let sid = doc.sid.clone().unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let poller = {
            let (stop, seen) = (stop.clone(), seen.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    if let Ok(e) = svc.events_get(&sid, "kick") {
                        let mut s = seen.lock().unwrap();
                        if !s.contains(&e["events"]) {
                            s.push(e["events"].clone());
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            })
        };
        let out = work(doc);
        std::thread::sleep(std::time::Duration::from_millis(20));
        stop.store(true, Ordering::SeqCst);
        poller.join().unwrap();
        let seen = seen.lock().unwrap().clone();
        (seen, out)
    }

    #[test]
    fn the_hits_of_the_user_are_in_the_project_the_whole_time_the_candidates_are_made() {
        // #806: the analysis of the rebuild stored its picks as the events until the end; a store of the host in that
        // window kept the picks, and the page showed them
        let edit = |h: &mut Vec<Value>| {
            h.remove(0);
            h[0]["v"] = json!(7);
        };
        let (cache, mut doc, hits) = restored_without_candidates("candidates-window", edit);
        let (seen, made) = hits_seen_during(&mut doc, |d| d.rebuild_candidates().unwrap());
        assert_eq!(made.len(), 1, "the candidates were made");
        assert_eq!(
            seen,
            vec![json!(hits)],
            "every read of the hits, before, during and after the job, is the list of the archive"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn an_edit_of_the_user_while_the_candidates_are_made_survives() {
        // #806: add, move, delete, mark and velocity are the same call for the service (events_set): one hit added in the window
        let (cache, mut doc, hits) = restored_without_candidates("candidates-edit", |_| {});
        let svc = doc.svc.clone().unwrap();
        let sid = doc.sid.clone().unwrap();
        let mut want = hits.clone();
        want.push(json!({"t": 3.4, "v": 99, "added": true}));
        want.sort_by(|a, b| a["t"].as_f64().partial_cmp(&b["t"].as_f64()).unwrap());
        // the scenario holds the window after the job open for 400 ms (only `rebuild_candidates` reads it)
        // SAFETY: no other test reads this value, and the others compare a scenario by equality
        unsafe { std::env::set_var("DS_ARA_SCENARIO", "slow-candidates:400") };
        let (_, made) = hits_seen_during(&mut doc, |d| {
            let editor = {
                let (svc, sid, want) = (svc.clone(), sid.clone(), want.clone());
                std::thread::spawn(move || {
                    // the job is done, the window is open: edit as the page does
                    for _ in 0..4000 {
                        if svc.analyze_status(&sid)["state"] == "done" {
                            svc.events_set(&sid, "kick", &json!(want)).unwrap();
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    panic!("the job never ended");
                })
            };
            let made = d.rebuild_candidates().unwrap();
            editor.join().unwrap();
            made
        });
        unsafe { std::env::remove_var("DS_ARA_SCENARIO") };
        assert_eq!(made.len(), 1);
        let now = svc.events_get(&sid, "kick").unwrap()["events"].clone();
        assert_eq!(now, json!(want), "the hit the user added in the window is still there");
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_cancelled_candidates_job_leaves_the_hits_of_the_user() {
        let (cache, mut doc, hits) = restored_without_candidates("candidates-cancel", |h| h[0]["v"] = json!(5));
        doc.canceller().cancel();
        let (seen, _) = hits_seen_during(&mut doc, |d| {
            let _ = d.rebuild_candidates();
        });
        assert_eq!(
            seen,
            vec![json!(hits)],
            "a cancel leaves the hits as they were, at every moment"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn only_an_id_of_the_generated_form_is_accepted() {
        assert!(valid_doc_id(&new_doc_id()));
        assert!(valid_doc_id("0123456789abcdef"));
        for bad in [
            "",
            "../x",
            "/etc",
            "0123456789ABCDEF",
            "0123456789abcde",
            "0123456789abcdef0",
            "0123456789abcdeg",
            "..",
            "a/b",
            "0123456789abcde\\",
        ] {
            assert!(!valid_doc_id(bad), "{bad:?}");
        }
        // an id that is not accepted never reaches the file system
        let cache = Path::new("/c");
        assert_eq!(folder_of(cache, "../x"), cache.join("documents").join("refused-id"));
        assert_eq!(folder_of(cache, "/abs"), cache.join("documents").join("refused-id"));
        assert_eq!(
            folder_of(cache, "0123456789abcdef"),
            cache.join("documents").join("0123456789abcdef")
        );
    }

    #[test]
    fn a_track_name_from_an_archive_has_no_path_in_it() {
        assert!(valid_track_name("kick"));
        assert!(valid_track_name("m1a_kick_48k_mono"));
        for bad in ["", "../x", "a/b", "a\\b", "..", "a..b", "x\0y", "x\ny"] {
            assert!(!valid_track_name(bad), "{bad:?}");
        }
        assert!(!valid_track_name(&"k".repeat(201)));
    }

    #[test]
    fn audio_that_is_not_the_one_the_reader_wrote_is_not_analysed() {
        let cache = scratch("audio");
        let id = new_doc_id();
        let mut snap = snapshot_of(&cache, &id, 0, "kick.wav");
        assert_eq!(snap.audio_problem(), None);
        snap.wav_len += 1; // a file of another size: a leftover of an earlier session
        assert!(snap.audio_problem().is_some_and(|w| w.contains("size")));
        snap.wav_len -= 1;
        snap.ready = false; // not written in this session
        assert!(snap.audio_problem().is_some_and(|w| w.contains("no audio yet")));
        snap.ready = true;
        std::fs::remove_file(&snap.wav).unwrap();
        assert!(snap.audio_problem().is_some_and(|w| w.contains("missing")));
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_failed_round_leaves_one_track_per_source_and_the_retry_makes_no_second_track() {
        let cache = scratch("retry");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        // a round that is cancelled before the analysis starts
        let canceller = doc.canceller();
        canceller.cancel();
        assert!(doc.analyse(std::slice::from_ref(&kick), false).is_err());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #953: the host asks for one source after the other. A round must not analyse a track again that no session step
    /// can change.
    #[test]
    fn sources_requested_one_after_the_other_are_analysed_once_each() {
        let cache = scratch("once");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let names = ["kick.wav", "hat.wav", "kick2.wav", "hat2.wav", "kick3.wav", "hat3.wav"];
        let mut snaps = Vec::new();
        let mut analysed = 0;
        for (i, name) in names.iter().enumerate() {
            snaps.push(snapshot_of(&cache, &id, i, name));
            let round = doc.analyse(&snaps, true).unwrap();
            analysed += round.analysed.len();
            assert_eq!(round.events.len(), i + 1, "every track is in the result");
        }
        assert_eq!(analysed, names.len(), "tracks analysed in all rounds");
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #953: one request after the other, in any order, gives the hits of one round with all sources.
    #[test]
    fn the_hits_do_not_depend_on_the_order_of_the_requests() {
        const SOURCES: [(&str, &[f64]); 5] = [
            ("kick.wav", &[0.2, 0.9, 1.5, 2.1]),
            ("snare.wav", &[0.45, 1.05, 1.75, 2.35]),
            ("tom1.wav", &[0.3, 0.452, 1.2, 1.752]),
            ("tom2.wav", &[0.6, 1.052, 1.9, 2.352]),
            ("hat.wav", &[0.1, 0.7, 1.3, 2.0]),
        ];
        let snap = |cache: &Path, id: &str, i: usize| snapshot_hits(cache, id, i, SOURCES[i].0, SOURCES[i].1, 3.0);
        let cache = scratch("order-ref");
        let id = new_doc_id();
        let mut one = DocService::new(cache.clone(), id.clone());
        let all: Vec<SourceSnapshot> = (0..SOURCES.len()).map(|i| snap(&cache, &id, i)).collect();
        let reference = serde_json::to_string(&one.analyse(&all, true).unwrap().events).unwrap();
        one.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [2, 4, 0, 3, 1], [1, 0, 4, 2, 3]] {
            let cache = scratch("order");
            let id = new_doc_id();
            let mut doc = DocService::new(cache.clone(), id.clone());
            let mut have: Vec<usize> = Vec::new();
            let mut last = String::new();
            for i in order {
                have.push(i);
                have.sort_unstable();
                let snaps: Vec<SourceSnapshot> = have.iter().map(|&i| snap(&cache, &id, i)).collect();
                last = serde_json::to_string(&doc.analyse(&snaps, true).unwrap().events).unwrap();
            }
            assert_eq!(last, reference, "byte for byte, order {order:?}");
            doc.shutdown();
            let _ = std::fs::remove_dir_all(&cache);
        }
    }

    fn together_reference(names: &[&str]) -> String {
        let cache = scratch("ref");
        let id = new_doc_id();
        let mut one = DocService::new(cache.clone(), id.clone());
        let snaps: Vec<SourceSnapshot> = names
            .iter()
            .enumerate()
            .map(|(i, n)| snapshot_of(&cache, &id, i, n))
            .collect();
        let r = one.analyse(&snaps, false).unwrap();
        one.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        serde_json::to_string(&r.events).unwrap()
    }

    #[test]
    fn a_track_that_cannot_be_read_is_reported_and_the_others_equal_the_reference_of_the_two() {
        let cache = scratch("bad");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let bad = snapshot_of(&cache, &id, 1, "snare.wav");
        let tom = snapshot_of(&cache, &id, 2, "tom.wav");
        // garbage over the header; the size stays, so only the decoder can tell
        {
            use std::io::{Seek, Write};
            let mut f = std::fs::OpenOptions::new().write(true).open(&bad.wav).unwrap();
            f.seek(std::io::SeekFrom::Start(0)).unwrap();
            f.write_all(b"NOTAWAVE-NOTAWAVE-NOTAWAVE").unwrap();
        }
        let r = doc.analyse(&[kick, bad, tom], false).unwrap();
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert_eq!(r.errors[0].0, "snare");
        assert!(r.partial());
        // the bad track has no notes and no events; it is not complete with an empty list
        assert!(r.notes[&1].is_empty());
        assert!(r.events["snare"].as_array().is_none_or(Vec::is_empty));
        // the two good tracks equal the reference of the two together
        let mut good = Map::new();
        for n in ["kick", "tom"] {
            good.insert(n.to_string(), r.events[n].clone());
        }
        assert_eq!(
            serde_json::to_string(&good).unwrap(),
            together_reference(&["kick.wav", "tom.wav"])
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_change_of_the_regions_of_an_earlier_source_makes_a_new_round_with_the_new_regions() {
        let cache = scratch("regions");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut kick = snapshot_of(&cache, &id, 0, "kick.wav");
        kick.regions = vec![RegionRec {
            start_mod: 0.0,
            dur_mod: 1.0,
            start_play: 0.0,
        }];
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        let before = first.events["kick"].as_array().unwrap().len();
        // #845: the same source with a longer region: a new round (the export maps by the regions of the round), and the
        // hits are those of the whole file both times, byte for byte (a trim changes no hit)
        kick.regions[0].dur_mod = 2.0;
        let second = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        assert!(second.ran, "a changed source starts a round");
        // #840: only the region changed: no track is analysed again, the round carries the new region for the notes
        assert!(
            second.analysed.is_empty(),
            "a trim analyses nothing: {:?}",
            second.analysed
        );
        assert_eq!(second.regions[&0].0[0].dur_mod, 2.0, "the round holds the new region");
        assert!(
            second.notes[&0].len() > first.notes[&0].len(),
            "the longer region holds more notes: {} after, {} before",
            second.notes[&0].len(),
            first.notes[&0].len()
        );
        assert_eq!(
            before, 3,
            "the whole file is analysed: all three hits, also those after the region"
        );
        assert_eq!(
            serde_json::to_string(&first.events["kick"]).unwrap(),
            serde_json::to_string(&second.events["kick"]).unwrap(),
            "a trim changes no hit"
        );
        let text = std::fs::read_to_string(document_path(&doc.project_dir())).unwrap();
        let on_disk: Value = serde_json::from_str(&text).unwrap();
        assert!(
            on_disk["tracks"]["kick"].get("segments").is_none_or(Value::is_null),
            "no segments: the whole file"
        );
        assert!(on_disk["tracks"]["kick"]["source"].is_object());
        // the same snapshot again: nothing changed, no round
        assert!(!doc.analyse(&[kick], false).unwrap().ran);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_hand_edit_survives_a_content_update_and_the_notes_stop_at_the_new_end() {
        let cache = scratch("update");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        let n = first.events["kick"].as_array().unwrap().len();
        assert!(n >= 3, "the first audio has three hits");
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        // the user moves the last hit to 2.0 s
        svc.events_edit(&sid, "kick", &[json!({"op": "move", "index": n - 1, "t": 2.0})])
            .unwrap();
        // the host gives new audio, shorter (1.25 s) with other hits: generation 1
        let mut new = kick.clone();
        new.audio_gen = 1;
        new.wav = wav_of_gen(&cache, &id, 0, "kick.wav", 1);
        write_drum_wav(&new.wav, &[0.2, 0.6], 1.25);
        new.sample_count = 60_000;
        new.wav_len = std::fs::metadata(&new.wav).map_or(0, |m| m.len());
        let second = doc.analyse(&[new], false).unwrap();
        assert!(second.ran, "new audio starts a round");
        let times: Vec<f64> = second.events["kick"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["t"].as_f64())
            .collect();
        assert!(
            times.iter().any(|t| (t - 2.0).abs() < 1e-9),
            "the hand-placed hit stays: {times:?}"
        );
        assert!(
            !times.iter().any(|t| (t - 0.9).abs() < 0.05),
            "a hit of the old audio is gone: {times:?}"
        );
        let notes = &second.notes[&0];
        assert!(!notes.is_empty());
        assert!(
            notes.iter().all(|[sample, _]| *sample < 60_000.0),
            "no note past the end of the new audio: {notes:?}"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_round_names_the_tracks_that_took_part_and_marks_a_result_without_audio_partial() {
        let cache = scratch("partial");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let mut snare = snapshot_of(&cache, &id, 1, "snare.wav");
        snare.ready = false; // restored: the host has not delivered the audio again
        let r = doc.analyse(&[kick, snare], false).unwrap();
        assert_eq!(r.analysed, ["kick"]);
        assert_eq!(r.skipped.len(), 1);
        assert_eq!(r.skipped[0].0, "snare");
        assert!(r.skipped[0].1.contains("no audio"));
        assert!(r.partial());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_track_takes_its_place_by_the_creation_index_of_its_source() {
        let cache = scratch("order");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let snare = snapshot_of(&cache, &id, 1, "snare.wav");
        // the snare is analysed first (the kick failed to read), the kick comes in a retry
        doc.analyse(std::slice::from_ref(&snare), false).unwrap();
        let r = doc.analyse(&[kick, snare], false).unwrap();
        assert_eq!(r.project_tracks, ["kick", "snare"]);
        assert_eq!(r.events.keys().collect::<Vec<_>>(), ["kick", "snare"]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_name_that_exists_gets_a_suffix() {
        let cache = scratch("names");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let a = snapshot_of(&cache, &id, 0, "/x/kick.wav");
        let b = snapshot_of(&cache, &id, 1, "/y/kick.wav");
        // two files with one stem: the second track gets its own name
        assert_eq!(
            doc.analyse(std::slice::from_ref(&a), false).unwrap().project_tracks,
            ["kick"]
        );
        assert_eq!(doc.analyse(&[a, b], false).unwrap().project_tracks, ["kick", "kick_2"]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_host_source_name_never_makes_a_path_out_of_the_audio_folder() {
        let cache = Path::new("/c");
        let id = "0123456789abcdef";
        for name in [
            "../../x/..",
            "a/..",
            "..",
            ".",
            "/abs/path/..",
            "x/../../../../../escape/..",
            "",
            "/",
            "a\\..\\b",
            "k\0ick",
        ] {
            let stem = stem_of(name);
            assert!(!stem.is_empty() && stem != "." && stem != "..", "{name:?} -> {stem:?}");
            assert!(!stem.contains(['/', '\\', '\0']), "{name:?} -> {stem:?}");
            let wav = wav_of(cache, id, 3, name);
            assert_eq!(
                wav.parent(),
                Some(audio_dir_of(cache, id).as_path()),
                "{name:?} -> {wav:?}"
            );
            assert!(
                wav.components().all(|c| !matches!(c, std::path::Component::ParentDir)),
                "{name:?} -> {wav:?}"
            );
        }
        // a clean name is kept
        assert_eq!(stem_of("/a/b/kick_48k.wav"), "kick_48k");
        assert_eq!(stem_of("m1a_kick.wav"), "m1a_kick");
    }

    #[test]
    fn a_move_in_playback_time_alone_is_no_change() {
        let cache = scratch("move");
        let id = new_doc_id();
        let mut a = snapshot_of(&cache, &id, 0, "kick.wav");
        a.regions = vec![RegionRec {
            start_mod: 0.0,
            dur_mod: 1.0,
            start_play: 0.0,
        }];
        let mut b = a.clone();
        b.regions[0].start_play = 5.0;
        assert!(a.same_as(&b), "only the playback time moved");
        b.regions[0].dur_mod = 2.0;
        assert!(!a.same_as(&b), "the modification range changed");
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #837: a tempo change that lengthens a clip past the end of the file changes no audio: no round (#845: the track
    /// is the whole file). A range that grows inside the audio is a change.
    #[test]
    fn a_range_that_grows_past_the_end_of_the_source_is_no_change() {
        let cache = scratch("pastend");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut kick = snapshot_of(&cache, &id, 0, "kick.wav"); // 2.5 s of audio
        kick.regions = vec![RegionRec {
            start_mod: 0.0,
            dur_mod: 2.5,
            start_play: 0.0,
        }];
        assert!(doc.analyse(std::slice::from_ref(&kick), false).unwrap().ran);
        let mut longer = kick.clone();
        longer.regions[0].dur_mod = 3.3; // the tempo change: longer than the file
        longer.regions[0].start_play = 4.0; // and the clip moved
        assert!(kick.same_as(&longer));
        assert!(longer.same_as(&kick), "undo is no change either");
        let r = doc.analyse(std::slice::from_ref(&longer), false).unwrap();
        assert!(!r.ran, "no new round");
        let mut inside = kick.clone();
        inside.regions[0].dur_mod = 2.0;
        assert!(!kick.same_as(&inside), "a real trim is a change");
        assert_eq!(kick.cut_range(&longer.regions[0]), (0.0, 2.5));
        let text = std::fs::read_to_string(document_path(&doc.project_dir())).unwrap();
        let on_disk: Value = serde_json::from_str(&text).unwrap();
        assert!(
            on_disk["tracks"]["kick"].get("segments").is_none_or(Value::is_null),
            "#845: the whole file, no segments"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #837: the numbers of a real tempo change in a DAW: the clip of a 304.86 s file became 403.81 s long, moved it was 406.48 s long.
    /// The same audio each time, so the update of the region wakes no round. A trim by one sample is a change.
    #[test]
    fn the_range_of_a_clip_is_compared_as_the_audio_that_it_holds() {
        let r = |start_mod: f64, dur_mod: f64| RegionRec {
            start_mod,
            dur_mod,
            start_play: 0.0,
        };
        let (rate, count) = (48_000.0, 14_633_168);
        let whole = cut_samples(rate, count, &r(0.0, 304.857_666_667));
        assert_eq!(whole, (0, count));
        for longer in [403.810_222_223, 406.476_888_889] {
            assert_eq!(cut_samples(rate, count, &r(0.0, longer)), whole);
        }
        assert_ne!(
            cut_samples(rate, count, &r(0.0, (count - 1) as f64 / rate)),
            whole,
            "one sample less"
        );
        assert_ne!(cut_samples(rate, count, &r(1.0 / rate, 400.0)), whole, "a later start");
        // no length is known yet: the range stays as the host gave it
        assert_eq!(cut_range(rate, 0, &r(1.0, 400.0)), (1.0, 400.0));
        assert_eq!(cut_range(0.0, count, &r(1.0, 400.0)), (1.0, 400.0));
    }

    #[test]
    fn a_clip_that_the_host_scales_with_the_tempo_is_a_host_stretch() {
        let rec = |a: f64, d: f64, p: f64| RegionRec {
            start_mod: a,
            dur_mod: d,
            start_play: p,
        };
        let old = rec(0.0, 304.857666667, 0.0);
        let q = 120.0 / 126.0;
        // LUNA with Warp on, 120 -> 126 BPM: every time times old / new
        assert!(tempo_scaled(
            &old,
            304.857666667,
            &rec(0.0, 290.340634921, 0.0),
            290.340634921,
            q,
            false
        ));
        // slower, a clip that starts later in the song and in the source
        let later = rec(2.0, 100.0, 8.0);
        let k = 120.0 / 90.0;
        assert!(tempo_scaled(
            &later,
            100.0,
            &rec(2.0 * k, 100.0 * k, 8.0 * k),
            100.0 * k,
            k,
            false
        ));
        // the timestretch flag: the host says it itself
        assert!(!tempo_scaled(
            &old,
            304.857666667,
            &rec(0.0, 290.340634921, 0.0),
            290.340634921,
            q,
            true
        ));
        // a trim at another ratio, a move only, no tempo change, a time that is not finite
        assert!(!tempo_scaled(
            &old,
            304.857666667,
            &rec(0.0, 250.0, 0.0),
            250.0,
            q,
            false
        ));
        assert!(!tempo_scaled(&later, 100.0, &rec(2.0, 100.0, 9.0), 100.0, k, false));
        assert!(!tempo_scaled(&old, 304.857666667, &old, 304.857666667, 1.0, false));
        assert!(!tempo_scaled(
            &old,
            f64::NAN,
            &rec(0.0, 290.340634921, 0.0),
            290.340634921,
            q,
            false
        ));
        // the song length alone not scaled: no
        assert!(!tempo_scaled(
            &old,
            304.857666667,
            &rec(0.0, 290.340634921, 0.0),
            304.857666667,
            q,
            false
        ));
    }

    #[test]
    fn a_change_of_a_source_without_audio_is_not_lost() {
        let cache = scratch("lost");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let mut kick = snapshot_of(&cache, &id, 0, "kick.wav");
        kick.regions = vec![RegionRec {
            start_mod: 0.0,
            dur_mod: 1.0,
            start_play: 0.0,
        }];
        doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        // the regions change while the audio is not here (ready false): the round skips the track
        let mut changed = kick.clone();
        changed.regions[0].dur_mod = 2.0;
        let mut offline = changed.clone();
        offline.ready = false;
        doc.analyse(std::slice::from_ref(&offline), false).unwrap();
        // the audio comes back: the change is still seen (a round), the track is the whole file (#845)
        let r = doc.analyse(std::slice::from_ref(&changed), false).unwrap();
        assert!(r.ran, "the change was kept for the round with audio");
        let text = std::fs::read_to_string(document_path(&doc.project_dir())).unwrap();
        let on_disk: Value = serde_json::from_str(&text).unwrap();
        assert!(on_disk["tracks"]["kick"]["source"].is_object());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_track_with_an_error_keeps_its_old_events_and_says_they_are_stale() {
        let cache = scratch("stale");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_of(&cache, &id, 0, "kick.wav");
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        let old = first.events["kick"].clone();
        assert!(old.as_array().is_some_and(|e| !e.is_empty()));
        {
            use std::io::{Seek, Write};
            let mut f = std::fs::OpenOptions::new().write(true).open(&kick.wav).unwrap();
            f.seek(std::io::SeekFrom::Start(0)).unwrap();
            f.write_all(b"NOTAWAVE-NOTAWAVE-NOTAWAVE").unwrap();
        }
        let second = doc.analyse(std::slice::from_ref(&kick), true).unwrap();
        assert_eq!(second.errors.len(), 1, "{:?}", second.errors);
        assert_eq!(second.stale, ["kick"]);
        assert_eq!(second.events["kick"], old, "the old events stay, marked stale");
        assert!(second.partial());
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// A source with drum hits at `hits` (seconds) in a file of `secs`.
    fn snapshot_hits(cache: &Path, id: &str, seq: usize, name: &str, hits: &[f64], secs: f64) -> SourceSnapshot {
        let mut s = snapshot_of(cache, id, seq, name);
        write_drum_wav(&s.wav, hits, secs);
        s.sample_count = (48_000.0 * secs) as i64;
        s.wav_len = std::fs::metadata(&s.wav).map_or(0, |m| m.len());
        s
    }

    /// #678: a document with one analysed track `kick` (hits at 0.2, 0.9, 1.5 and 2.1 s) that the user edited as
    /// the page does: the hit at 0.2 deleted, the hit at 0.9 moved to 1.2, the velocity of the hit at 1.5 set to
    /// 33, a hit added at 2.6. Returns the document, the source, the events after the edits and the detected list
    /// of the round (what the archive stores).
    fn edited_kick(tag: &str) -> (PathBuf, String, DocService, SourceSnapshot, Value, Vec<f64>) {
        let cache = scratch(tag);
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = snapshot_hits(&cache, &id, 0, "kick.wav", &[0.2, 0.9, 1.5, 2.1], 3.0);
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        let times = times_of(first.events["kick"].as_array().unwrap());
        let at = |t: f64| {
            times
                .iter()
                .position(|x| (x - t).abs() < 0.05)
                .unwrap_or_else(|| panic!("the detector found no hit near {t}: {times:?}"))
        };
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        svc.events_edit(
            &sid,
            "kick",
            &[
                json!({"op": "delete", "index": at(0.2)}),
                json!({"op": "move", "index": at(0.9), "t": 1.2}),
                json!({"op": "velocity", "index": at(1.5), "v": 33, "edited": true}),
                json!({"op": "add", "t": 2.6}),
            ],
        )
        .unwrap();
        let edited = svc.events_get(&sid, "kick").unwrap()["events"].clone();
        let detected = first.detected[&0].clone();
        (cache, id, doc, kick, edited, detected)
    }

    fn snare_of(cache: &Path, id: &str) -> SourceSnapshot {
        snapshot_hits(cache, id, 1, "snare.wav", &[0.45, 1.05, 1.75, 2.35], 3.0)
    }

    /// #930: `snare` follows `kick`; the host removes the file of `kick` and brings it back (delete, undo), by a
    /// restore call or by a new round: `snare` follows `kick` again.
    fn follow_after_delete_and_undo(tag: &str, by_restore: bool) -> (Value, Value, Value) {
        let (cache, id, mut doc, mut kick, _, _) = edited_kick(tag);
        kick.persistent_id = "K".into();
        let mut snare = snare_of(&cache, &id);
        snare.persistent_id = "S".into();
        let first = doc.analyse(&[kick.clone(), snare.clone()], false).unwrap();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        svc.track_set_follow(&sid, "snare", Some("kick")).unwrap();
        doc.sync_page_edits().unwrap();
        let before = svc.events_get(&sid, "snare").unwrap()["events"].clone();
        doc.remove(0).unwrap();
        doc.analyse(std::slice::from_ref(&snare), false).unwrap();
        let mut back = kick.clone();
        back.seq = 2;
        if by_restore {
            back.ready = false;
            let older = RestoredTrack {
                snapshot: back,
                track: "kick".into(),
                events: first.events["kick"].clone(),
                settings: Map::new(),
            };
            doc.restore_merge(std::slice::from_ref(&older)).unwrap();
            doc.sync_page_edits().unwrap();
        } else {
            doc.analyse(&[snare, back], false).unwrap();
        }
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let follows = svc.tracks_get(&sid).unwrap()["tracks"]["snare"]["follows"].clone();
        let after = svc.events_get(&sid, "snare").unwrap()["events"].clone();
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        (follows, before, after)
    }

    #[test]
    fn a_leader_that_is_restored_after_a_delete_has_its_follower_again() {
        let (follows, before, after) = follow_after_delete_and_undo("follow-undo-restore", true);
        assert_eq!(follows, "kick");
        assert_eq!(
            times_of(after.as_array().unwrap()),
            times_of(before.as_array().unwrap())
        );
    }

    #[test]
    fn a_leader_that_comes_back_in_a_round_after_a_delete_has_its_follower_again() {
        let (follows, _, after) = follow_after_delete_and_undo("follow-undo-round", false);
        assert_eq!(follows, "kick");
        assert!(!after.as_array().unwrap().is_empty());
    }

    /// #678: an edit of the user survives a round that the user did not ask for.
    #[test]
    fn a_hit_the_user_deleted_stays_deleted_when_another_source_joins() {
        let (cache, id, mut doc, kick, edited, _) = edited_kick("deletes-join");
        let snare = snare_of(&cache, &id);
        let second = doc.analyse(&[kick.clone(), snare.clone()], false).unwrap();
        assert_eq!(second.analysed, ["kick", "snare"], "the round analyses both tracks");
        assert_eq!(
            second.events["kick"], edited,
            "the deleted, the moved, the added hit and the velocity are as before the round"
        );
        // the hit at 0.2 and the old place of the moved hit (0.9)
        assert_eq!(second.deletes_kept, [("kick".to_string(), 2)], "the round reports it");
        // and in every later round, also with no new delete
        let third = doc.analyse(&[kick, snare], true).unwrap();
        assert_eq!(third.events["kick"], edited, "a delete holds in the round after");
        assert_eq!(third.deletes_kept, [("kick".to_string(), 2), ("snare".to_string(), 0)]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// The document of [`edited_kick`] after a save and a restore in a new service, with the detected list of the
    /// archive (`Some`) or without one, then a round in which a second source joins. Returns the events of `kick`
    /// before the save and after the round.
    fn restored_then_joined(tag: &str, with_list: bool) -> (Value, Value) {
        let (cache, id, mut doc, kick, edited, detected) = edited_kick(tag);
        doc.shutdown();
        let mut again = DocService::new(cache.clone(), id.clone());
        let mut restored_snap = kick.clone();
        restored_snap.ready = false;
        again
            .restore(&[RestoredTrack {
                snapshot: restored_snap,
                track: "kick".into(),
                events: edited.clone(),
                settings: Map::new(),
            }])
            .unwrap();
        if with_list {
            again.keep_detected(HashMap::from([(0, detected)]));
        }
        let round = again.analyse(&[kick, snare_of(&cache, &id)], false).unwrap();
        assert_eq!(
            round.analysed,
            ["kick", "snare"],
            "the restored track is analysed with the new one"
        );
        again.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        (edited, round.events["kick"].clone())
    }

    /// #678: the deletes hold after a save and a restore of the document.
    #[test]
    fn a_hit_the_user_deleted_stays_deleted_after_a_restore_when_another_source_joins() {
        let (edited, after) = restored_then_joined("deletes-restore", true);
        assert_eq!(
            after, edited,
            "the events of the archive are the events after the round"
        );
        // the control: without the detected list of the archive the plugin knows no delete, and the hit is back
        let (edited, after) = restored_then_joined("deletes-restore-control", false);
        let back = times_of(after.as_array().unwrap());
        assert!(
            back.iter().any(|t| (t - 0.2).abs() < 0.05) && after != edited,
            "the control must show the defect: {back:?}"
        );
    }

    /// #686: a restore of an older archive into a project that has live tracks. `merge`: the restore writes over the
    /// tracks it names; `false` is the full restore of a session load (the control: it drops the live track).
    fn restore_older_snare(tag: &str, merge: bool) -> (Value, Vec<String>, Value, Vec<String>) {
        let (cache, id, mut doc, kick, edited, _) = edited_kick(tag);
        let snare = snare_of(&cache, &id);
        let mut as_stored = snare.clone();
        as_stored.ready = false;
        let older = RestoredTrack {
            snapshot: as_stored,
            track: "snare".into(),
            events: json!([{"t": 0.45, "v": 90}, {"t": 1.05, "v": 80}]),
            settings: Map::new(),
        };
        let result = if merge {
            doc.restore_merge(std::slice::from_ref(&older))
        } else {
            doc.restore(std::slice::from_ref(&older))
        }
        .unwrap();
        let tracks = result.project_tracks.clone();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let kick_now = svc
            .events_get(&sid, "kick")
            .map(|e| e["events"].clone())
            .unwrap_or(Value::Null);
        let snare_now = svc.events_get(&sid, "snare").unwrap()["events"].clone();
        let _ = kick;
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        (edited, tracks, kick_now, vec![snare_now.to_string()])
    }

    /// #686: the restore of an archive that holds other tracks changes only those: the live track keeps its hand edits
    /// (the deleted, the moved, the added hit and the velocity), the track of the archive is added.
    #[test]
    fn a_restore_into_a_project_with_live_tracks_keeps_the_live_track_and_its_edits() {
        let (edited, tracks, kick_now, snare_now) = restore_older_snare("restore-live", true);
        assert_eq!(
            tracks,
            ["kick", "snare"],
            "the live track stays and the restored track joins it"
        );
        assert_eq!(kick_now, edited, "the live track has its edits");
        assert!(
            snare_now[0].contains("0.45"),
            "the restored track has the stored events: {snare_now:?}"
        );
        // the control: the full restore of a session load starts from the archive and holds only its tracks
        let (_, tracks, kick_now, _) = restore_older_snare("restore-live-control", false);
        assert_eq!(
            tracks,
            ["snare"],
            "the full restore holds the tracks of the archive only"
        );
        assert_eq!(
            kick_now,
            Value::Null,
            "the control must show the defect: the live track is gone"
        );
    }

    /// #686: a merge that names no track changes nothing, and a merge into an empty project is the full restore.
    #[test]
    fn a_restore_that_names_no_track_changes_nothing_and_an_empty_project_restores_in_full() {
        let (cache, id, mut doc, _kick, edited, _) = edited_kick("restore-empty-merge");
        let before = doc.track_names();
        let result = doc.restore_merge(&[]).unwrap();
        assert_eq!(result.project_tracks, before);
        assert_eq!(result.events["kick"], edited);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        let cache = scratch("restore-empty-project");
        let mut fresh = DocService::new(cache.clone(), id);
        let snare = snare_of(&cache, &new_doc_id());
        let t = RestoredTrack {
            snapshot: snare,
            track: "snare".into(),
            events: json!([{"t": 0.45, "v": 90}]),
            settings: Map::new(),
        };
        let result = fresh.restore_merge(std::slice::from_ref(&t)).unwrap();
        assert_eq!(result.project_tracks, ["snare"]);
        fresh.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_delete_is_a_detected_time_without_a_hit_and_only_a_detected_hit_leaves_for_it() {
        let detected = [0.2, 0.9, 1.5];
        let user = [0.9, 1.2];
        assert_eq!(deletes_of(&detected, &user), [0.2, 1.5]);
        let round = [
            json!({"t": 0.2, "v": 90}),                 // detected again at a delete: leaves
            json!({"t": 0.21, "v": 90, "added": true}), // the user placed it: stays
            json!({"t": 0.9, "v": 90}),                 // no delete here
            json!({"t": 1.2, "v": 80}),                 // in the user's events before the round, 1.5 is far
            json!({"t": 1.51, "v": 70}),                // within 20 ms of the delete at 1.5: leaves
            json!({"t": 1.53, "v": 70}),                // 30 ms away: a new hit, stays
        ];
        let (left, removed) = drop_deleted(&round, &deletes_of(&detected, &user), &user);
        assert_eq!(removed, 2);
        assert_eq!(times_of(&left), [0.21, 0.9, 1.2, 1.53]);
        // a hit that the user's events held at exactly that time is never removed, however near a delete lies
        let (left, removed) = drop_deleted(&[json!({"t": 0.21, "v": 90})], &[0.2], &[0.21]);
        assert_eq!((left.len(), removed), (1, 0));
    }

    /// #678: a delete ends with the audio it was made on.
    #[test]
    fn new_audio_of_a_source_ends_its_deletes() {
        let (cache, id, mut doc, kick, _, _) = edited_kick("deletes-audio");
        let mut new = kick.clone();
        new.audio_gen = 1;
        new.wav = wav_of_gen(&cache, &id, 0, "kick.wav", 1);
        write_drum_wav(&new.wav, &[0.2, 0.9, 1.5, 2.1], 3.0);
        new.wav_len = std::fs::metadata(&new.wav).map_or(0, |m| m.len());
        let second = doc.analyse(&[new], false).unwrap();
        let times = times_of(second.events["kick"].as_array().unwrap());
        assert!(
            times.iter().any(|t| (t - 0.2).abs() < 0.05),
            "the new audio is analysed without the deletes of the old: {times:?}"
        );
        assert!(second.deletes_kept.is_empty(), "{:?}", second.deletes_kept);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// A source as the archive of an older session holds it: its audio is not read yet.
    fn stored_source(cache: &Path, id: &str, seq: usize, name: &str) -> SourceSnapshot {
        let mut s = snare_of(cache, id);
        s.seq = seq;
        s.name = name.to_string();
        s.ready = false;
        s
    }

    /// #693 (path 4): the archive names a source whose track has the name of a live track of ANOTHER source. The live track
    /// keeps its name, its source and its hits; the restored one gets a distinct name and keeps its stored hits.
    #[test]
    fn a_restored_track_with_the_name_of_a_live_track_of_another_source_never_replaces_it() {
        let (cache, id, mut doc, _kick, edited, _) = edited_kick("restore-same-name");
        let other = stored_source(&cache, &id, 5, "kick_other.wav");
        let older = RestoredTrack {
            snapshot: other,
            track: "kick".into(),
            events: json!([{"t": 0.3, "v": 90}, {"t": 0.8, "v": 80}]),
            settings: Map::new(),
        };
        let result = doc.restore_merge(std::slice::from_ref(&older)).unwrap();
        assert_eq!(
            result.project_tracks.len(),
            2,
            "both tracks are in the project: {:?}",
            result.project_tracks
        );
        assert_eq!(result.events["kick"], edited, "the live track keeps its hits");
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let live = svc.events_get(&sid, "kick").unwrap()["events"].clone();
        assert_eq!(live, edited, "the open project holds the live hits under the live name");
        assert_eq!(
            doc.tracks.iter().find(|(n, _)| n == "kick").map(|(_, s)| *s),
            Some(0),
            "the name stays with its source"
        );
        assert_eq!(result.renamed, [(5, "kick".to_string(), "kick_2".to_string())]);
        assert_eq!(
            times_of(result.events["kick_2"].as_array().unwrap()),
            [0.3, 0.8],
            "the restored hits"
        );
        assert_eq!(doc.track_of(5).as_deref(), Some("kick_2"));
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #922: the restore of the service gives a track another name: the follow and the Learn copies follow it.
    #[test]
    fn a_renamed_restore_renames_the_follow_and_the_learn_copies() {
        let (cache, id, mut doc, _kick, _edited, _) = edited_kick("restore-rename-refs");
        let settings = json!({"role": "kick", "follows": "kick",
            "learn": {"row": [{"id": "m1", "from": "kick", "kind": "not", "fps": [[0.5]], "atk": [1.0]}]}});
        let restored = |seq: usize, track: &str, settings: &Value| RestoredTrack {
            snapshot: stored_source(&cache, &id, seq, &format!("{track}_other.wav")),
            track: track.into(),
            events: json!([{"t": 0.3, "v": 90}]),
            settings: settings.as_object().cloned().unwrap_or_default(),
        };
        let tracks = [
            restored(5, "kick", &json!({"role": "kick"})),
            restored(6, "sub", &settings),
        ];
        let result = doc.restore_merge(&tracks).unwrap();
        assert_eq!(result.renamed, [(5, "kick".to_string(), "kick_2".to_string())]);
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let got = svc.tracks_get_full(&sid).unwrap()["tracks"]["sub"].clone();
        assert_eq!(got["follows"], "kick_2");
        assert_eq!(got["learn"]["row"][0]["from"], "kick_2");
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #927: a follower that an earlier restore call wrote into the project takes the new name of its leader.
    #[test]
    fn a_later_restore_renames_the_follow_of_a_track_in_the_project() {
        let (cache, id, mut doc, _kick, _edited, _) = edited_kick("restore-rename-later");
        let restored = |seq: usize, track: &str, settings: Value| RestoredTrack {
            snapshot: stored_source(&cache, &id, seq, &format!("{track}_other.wav")),
            track: track.into(),
            events: json!([{"t": 0.3, "v": 90}]),
            settings: settings.as_object().cloned().unwrap_or_default(),
        };
        let follower = json!({"role": "kick", "follows": "kick",
            "learn": {"row": [{"id": "m1", "from": "kick", "kind": "not", "fps": [[0.5]], "atk": [1.0]}]}});
        doc.restore_merge(&[restored(6, "sub", follower)]).unwrap();
        // the second call brings no track with a result: the fix alone writes the project
        doc.fix_refs(vec![RefFix {
            seq: 6,
            from: "kick".into(),
            to: "kick_2".into(),
        }]);
        doc.restore_merge(&[]).unwrap();
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let got = svc.tracks_get_full(&sid).unwrap()["tracks"]["sub"].clone();
        assert_eq!(got["follows"], "kick_2");
        assert_eq!(got["learn"]["row"][0]["from"], "kick_2");
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #693 (path 4): two restored tracks of one call with one name get two names.
    #[test]
    fn two_restored_tracks_of_one_name_get_two_names() {
        let taken = vec!["kick".to_string()];
        assert_eq!(distinct_track_name("snare", &taken), "snare");
        assert_eq!(
            distinct_track_name("Kick", &taken),
            "Kick_2",
            "the project compares without case"
        );
        let taken = vec!["kick".to_string(), "kick_2".to_string()];
        assert_eq!(distinct_track_name("kick", &taken), "kick_3");
    }

    /// #693 (path 1, the service half): the worker's restore into a project that has tracks now keeps them, whatever the
    /// host's call decided before the round ended; the track of the archive joins them.
    #[test]
    fn a_restore_after_a_round_made_tracks_keeps_them_and_adds_the_restored_one() {
        let (cache, id, mut doc, _kick, edited, _) = edited_kick("restore-after-round");
        let older = RestoredTrack {
            snapshot: stored_source(&cache, &id, 1, "snare.wav"),
            track: "snare".into(),
            events: json!([{"t": 0.45, "v": 90}]),
            settings: Map::new(),
        };
        // the host's call saw no live track (merge false); the round has made `kick` since
        let result = doc.restore_after(std::slice::from_ref(&older), false).unwrap();
        assert_eq!(result.project_tracks, ["kick", "snare"], "the track of the round stays");
        assert_eq!(result.events["kick"], edited);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
        // without tracks (a session load) the restore is the full one
        let cache = scratch("restore-after-empty");
        let mut fresh = DocService::new(cache.clone(), new_doc_id());
        let snare = stored_source(&cache, "x", 1, "snare.wav");
        let t = RestoredTrack {
            snapshot: snare,
            track: "snare".into(),
            events: json!([{"t": 0.45, "v": 90}]),
            settings: Map::new(),
        };
        let result = fresh.restore_after(std::slice::from_ref(&t), false).unwrap();
        assert_eq!(result.project_tracks, ["snare"]);
        fresh.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #693 (path 5): unsaved edits that cannot be saved. The restore used to ignore the save error and close the project
    /// by force, so the edits were gone; now it stops with a message and the open project keeps them.
    #[test]
    fn a_restore_never_closes_a_project_with_edits_it_cannot_save() {
        use std::os::unix::fs::PermissionsExt;
        let (cache, id, mut doc, _kick, edited, _) = edited_kick("restore-unsaved");
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        assert!(svc.project_get(&sid).unwrap()["dirty"] == true, "the edits are unsaved");
        let dir = doc.project_dir();
        let allowed = std::fs::metadata(&dir).unwrap().permissions();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let older = RestoredTrack {
            snapshot: stored_source(&cache, &id, 1, "snare.wav"),
            track: "snare".into(),
            events: json!([{"t": 0.45, "v": 90}]),
            settings: Map::new(),
        };
        let result = doc.restore_merge(std::slice::from_ref(&older));
        std::fs::set_permissions(&dir, allowed).unwrap();
        let message = result.as_ref().err().cloned().unwrap_or_default();
        let sid = doc.ensure_open().unwrap();
        let now = svc.events_get(&sid, "kick").unwrap()["events"].clone();
        assert_eq!(
            now, edited,
            "the edits of the user are still there (the restore said: {result:?})"
        );
        assert!(
            message.contains("unsaved edits"),
            "the restore says why it stopped: {message:?}"
        );
        assert!(doc.track_of(1).is_none(), "the restore changed nothing");
        // with the folder writable again the same restore goes through and saves the edits first
        let result = doc.restore_merge(std::slice::from_ref(&older)).unwrap();
        assert_eq!(result.events["kick"], edited);
        assert_eq!(result.project_tracks, ["kick", "snare"]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #693 (path 5): a restore that finds a job of the page running waits (a 409) and drops nothing.
    #[test]
    fn a_restore_waits_for_a_job_of_the_page_and_says_409() {
        let (cache, id, mut doc, _kick, edited, _) = edited_kick("restore-job");
        let older = RestoredTrack {
            snapshot: stored_source(&cache, &id, 1, "snare.wav"),
            track: "snare".into(),
            events: json!([{"t": 0.45, "v": 90}]),
            settings: Map::new(),
        };
        busy_test::reset(1);
        let busy = doc.restore_merge(std::slice::from_ref(&older));
        busy_test::reset(0);
        let message = busy.err().unwrap_or_default();
        assert!(
            message.starts_with("409"),
            "the worker puts it back in the queue on a 409: {message:?}"
        );
        let sid = doc.sid.clone().unwrap();
        let svc = doc.svc.clone().unwrap();
        assert_eq!(
            svc.events_get(&sid, "kick").unwrap()["events"],
            edited,
            "the project stays open as it was"
        );
        let ok = doc.restore_merge(std::slice::from_ref(&older)).unwrap();
        assert_eq!(ok.project_tracks, ["kick", "snare"]);
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #692: the page sets a detection setting (the sensitivity), starts an analysis as the editor does and waits for its end.
    fn page_analyse(doc: &DocService, sensitivity: f64) {
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let mut params = Map::new();
        params.insert("sensitivity".into(), json!(sensitivity));
        svc.track_params_set(&sid, "kick", &params, false).unwrap();
        svc.analyze_start_keep(&sid, Some(vec!["kick".into()]), None, None, None, true, true)
            .unwrap();
        for _ in 0..4000 {
            if svc.analyze_status(&sid)["state"] == "done" {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the job of the page did not end");
    }

    /// #692: a kick with three loud hits and three weak ones (the sensitivity of the page decides the weak ones).
    fn weak_kick(cache: &Path, id: &str) -> SourceSnapshot {
        let mut snap = snapshot_of(cache, id, 0, "kick.wav");
        write_drum_wav_amp(
            &snap.wav,
            &[
                (0.2, 0.9),
                (0.9, 0.9),
                (1.5, 0.9),
                (2.0, 0.05),
                (2.5, 0.03),
                (3.0, 0.02),
            ],
            3.6,
        );
        snap.sample_count = 3 * 57_600;
        snap.wav_len = std::fs::metadata(&snap.wav).map_or(0, |m| m.len());
        snap
    }

    /// #692 (path 1): a re-analyze of the page with another setting gives a list that the plugin's `detected` list does not
    /// hold. A hit that only the new list has and that the user deletes was no delete for the next round: it came back.
    #[test]
    fn a_delete_after_a_page_re_analyze_holds_in_the_next_round() {
        let cache = scratch("deletes-page-job");
        let id = new_doc_id();
        let mut doc = DocService::new(cache.clone(), id.clone());
        let kick = weak_kick(&cache, &id);
        let first = doc.analyse(std::slice::from_ref(&kick), false).unwrap();
        let before = times_of(first.events["kick"].as_array().unwrap());
        // the page raises the sensitivity and re-analyzes: weak hits join the list
        page_analyse(&doc, 150.0);
        // the worker's sync after the end of the job (the plugin tells the service which tracks the job analysed)
        doc.page_job_ended(&[PageJob {
            track: Some("kick".into()),
            range: None,
        }])
        .unwrap(); // FIX-CALL
        let (svc, sid) = (doc.svc.clone().unwrap(), doc.sid.clone().unwrap());
        let list = svc.events_get(&sid, "kick").unwrap()["events"].clone();
        let times = times_of(list.as_array().unwrap());
        let only_new = times
            .iter()
            .position(|t| !before.iter().any(|b| (b - t).abs() < 0.03))
            .unwrap_or_else(|| panic!("the new list has no hit the old one lacks: {times:?} against {before:?}"));
        svc.events_edit(&sid, "kick", &[json!({"op": "delete", "index": only_new})])
            .unwrap();
        let edited = svc.events_get(&sid, "kick").unwrap()["events"].clone();
        doc.sync_page_edits().unwrap();
        // a second source joins: the round analyses both tracks again (with the settings of the track)
        let snare = snare_of(&cache, &id);
        let second = doc.analyse(&[kick, snare], false).unwrap();
        assert_eq!(second.analysed, ["kick", "snare"]);
        assert_eq!(
            second.events["kick"], edited,
            "the hit the user deleted after the re-analyze is back, or another hit changed"
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #692 (path 2): the host updates the content of a source with the same samples (a new generation, the same hash): the
    /// deletes of the user hold in the next round. Other samples end them (the rule of #678).
    #[test]
    fn a_content_update_with_the_same_samples_keeps_the_deletes_and_other_samples_end_them() {
        let (cache, id, mut doc, kick, edited, _) = edited_kick("deletes-same-samples");
        doc.sync_page_edits().unwrap();
        let mut known = kick.clone();
        known.content = Some(7);
        // the round after the edits knows the hash of the audio its list was made on
        let again = doc.analyse(&[known.clone()], true).unwrap();
        assert_eq!(again.events["kick"], edited);
        let mut same = known.clone();
        same.audio_gen += 1;
        let after = doc.analyse(&[same.clone()], false).unwrap();
        assert_eq!(after.events["kick"], edited, "the same samples: every delete holds");
        assert_eq!(after.deletes_kept, [("kick".to_string(), 2)]);
        let mut other = same.clone();
        other.audio_gen += 1;
        other.content = Some(8);
        let end = doc.analyse(&[other], false).unwrap();
        assert!(
            end.deletes_kept.is_empty(),
            "other samples end the deletes: {:?}",
            end.deletes_kept
        );
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #692 (path 2): a Retry of a track whose audio is the one its list was made on keeps the deletes.
    #[test]
    fn a_retry_of_a_track_with_the_same_samples_keeps_its_deletes() {
        let (cache, id, mut doc, kick, edited, _) = edited_kick("deletes-retry");
        doc.sync_page_edits().unwrap();
        let mut known = kick.clone();
        known.content = Some(7);
        doc.analyse(&[known.clone()], true).unwrap();
        doc.only_sources(Some(vec![0]));
        let retried = doc.analyse(&[known], true).unwrap();
        assert_eq!(retried.events["kick"], edited, "the Retry brings no deleted hit back");
        assert_eq!(retried.deletes_kept, [("kick".to_string(), 2)]);
        let _ = id;
        doc.shutdown();
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn stem_of_takes_the_file_stem_of_a_path() {
        assert_eq!(stem_of("/a/b/kick_48k.wav"), "kick_48k");
        assert_eq!(stem_of("kick.wav"), "kick");
    }
}
