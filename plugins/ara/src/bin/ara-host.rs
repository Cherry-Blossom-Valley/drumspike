//! The test host of the ARA plugin (`ara-host`): loads the CLAP bundle with dlopen,
//! speaks ARA 2 to it from the host side (the audio access controller and the archive
//! controller are the two interfaces the plugin calls back into), builds documents from
//! WAV files, and drives the modes of the check:
//!
//! ```text
//! ara-host <bundle> session  --files <wav>...                     analyse whole files
//! ara-host <bundle> regions  --file <wav> --region <a>,<d>,<p>... the regions fixture
//!                             [--update-region <i>:<a>,<d>,<p>] [--destroy-region <i>]
//! ara-host <bundle> store    --files <wav>... --archive <file>    store the ARA archive
//! ara-host <bundle> store-old / restore-old   the same with the older document calls (#662)
//! ara-host <bundle> restore  --archive <file> --files <wav>...    restore in a NEW process
//! ara-host <bundle> restore  ... --no-persistent-id               sources without a persistent ID
//! ara-host <bundle> blocks   --files <wav>... [--frames N]        the audio-thread check
//! ara-host <bundle> tables                                        the interface-table walk
//! ara-host <bundle> version                                       the version of the ARA factory and of the CLAP descriptor
//! ara-host <bundle> state                                         save and load the plugin state (M1b4)
//! ara-host <bundle> grow     --files <wav>... [--batch N] [--destroy I]
//!                             the sources arrive in batches of N: each batch is added,
//!                             analysed and waited for before the next one; then source I
//!                             (an index) is destroyed (M1b1: one service and one project
//!                             for the whole document)
//!                             [--gap-ms G]: no wait between the batches, G ms between the
//!                             requests, one wait for all at the end (a DAW sets the plugin
//!                             on one track after the other)
//! ara-host <bundle> close-busy --files synth:<secs>... [--lead-ms N] [--wait-round]  destroy the controller
//!                             while its analysis runs; prints the time of the destroy call
//! ara-host <bundle> docs     --files <wav>... --files2 <wav>...   two document controllers
//!                             in one process: the first document works, then the second
//! ara-host <bundle> editor ... --transport script|loop|null|none|deactivate   the host transport (M1b5):
//!                             `script`: stop at 2.5 s, play, stop, locate, play, locate while
//!                             playing, stop, locate before and after the region; `loop`: play
//!                             from 0 and wrap every 2.5 s; `null`: process calls with no
//!                             transport; `none`: no process call at all. The thread of the
//!                             process calls starts when the page has booted and prints the row
//!                             `transport_script` (the host's own truth, on the wall clock).
//!                             `deactivate`: plays 2 s, then deactivates the plugin with no stopped
//!                             process call (the segments end with a stopped one at that time).
//!                             `--regions-all a,d,p`: every source gets this one region.
//! ara-host busy-user [--seconds N]   (#670) the helper of the busy-user gate mode: a regular app with its own small
//!                             window that is the active app and the key window, held in front until the
//!                             gate ends it (or N seconds, default 3600); no bundle, no plugin
//! ara-host <bundle> editor ... --host-activate   (#670) the old way, for the self-test of the focus check only: the
//!                             test window becomes the key window and the host the active app
//! ara-host <bundle> render   --file <wav> --region <a>,<d>,<p>... [--frames N] [--out-channels N]
//!                             the playback renderer (#640): one instance with the playback renderer role plays the
//!                             clips at the song position; the output is compared with the source audio sample by
//!                             sample; a second instance without the role passes its input through
//! ```
//!
//! Options of the modes that request an analysis (M1b4, the finding from LUNA):
//! `--no-request`: the host enables the samples access and never calls
//! `requestAudioSourceContentAnalysis`; `--request-order read-first|request-first`: the
//! request comes after the audio was read and analysed, or 300 ms before the audio;
//! `--slow-read <k>:<ms>`: the audio of source k comes ms later than the audio of the others;
//! `--cancel-read <phase>`: the host turns the access off 100 ms after it turned it on in that
//! phase; `grow ... --update-content <k>:<wav>`: after the analysis the host replaces the samples
//! of source k and sends `updateAudioSourceContent` (`--update-add <wav>`: with the access of
//! the source off, and a new source analysed before the access is on again;
//! `--update-twice`: a second update at once; `--update-fail-reads <n>`: the first n reads of the
//! new audio fail); `--add-late <wav>`: a source is added at the end and the host waits for all; `grow ... --linger-ms <n>`: the host keeps
//! pumping for n ms at the end;
//! `restore ... --enable-access`: after the restore the host enables the samples access of
//! every source (no request) and waits 3 s. `--fail-reads <k>:<n>` (#586): the first n reads of source k fail;
//! `grow ... --update-props <k>:<wav>` (#868): after the analysis the host sends only `updateAudioSourceProperties` for source k (the rate and length of the WAV; the same audio resampled), access off, in an edit cycle.
//! `--no-model-updates` (#805): the host never calls `notifyModelUpdates` (its pump runs the main run loop instead; Logic Pro
//! makes no such call).
//! `restore ... --read-first` (#805): the host turns the samples access of every source on BEFORE the restore (Logic Pro reads
//! first); with `--slow-read 0:<ms>` the read still runs while the plugin restores.
//! `--reread <k>`: after 1.5 s the host turns the samples access of source k off and on again (a good read follows).
//! `--store-in-window <file>` (#806): instead of the 3 s wait the host waits for the row `candidates_window` of the plugin (the
//! window of the candidate rebuild, held open by `DS_ARA_SCENARIO=slow-candidates:<ms>`), stores the archive there into `<file>`
//! and waits for the end of the rebuild.
//! `restore-readd --files ... --archive <file> --readd <k>` (#586): after the restore the host destroys source k
//! before any audio was read and adds the same file again in the same document; the access of the others is turned on.
//!
//! `restore-live --files <wav>... --pids <id>... --archive <file> --live <n> --out-pre <file> --out-post <file>
//! [--filter <archive id>... --doc-data --no-edit]` (#686): the first n sources are added and analysed, the host waits for the
//! hand edits of the plugin (`DS_ARA_SCENARIO=hand-edit`) and stores the archive (`--out-pre`); the other sources are
//! added, the archive of `--archive` is restored with the filter (none: a NULL filter) and the archive is stored again
//! (`--out-post`). `--pids` gives the persistent IDs of the sources by index.
//!
//! `restore-order --files <wav>... --pids <id>... --archive <file> --out-post <file> --filter <archive id>...` (#697): the order of a
//! session load: one filtered restore per source with no document data, then one restore of the document data alone.
//! `restore-during --files <wav>... --pids <id>... --archive <file> --out-post <file> [--filter <archive id>...]` (#693): all
//! sources are added and their analysis is requested; while the first round runs (`DS_ARA_SCENARIO=slow-setup`) the archive
//! is restored with the filter (none: a NULL filter); the host waits for the end of the round and of the restore and
//! stores the archive (`--out-post`).
//!
//! `edit-notice --files <wav>... --out-pre <file> --out-post <file>` (#693): the sources are analysed; the plugin makes
//! edits that change no hit (`DS_ARA_SCENARIO=settings-edit`); the host pumps its model update calls and prints every
//! change notice it gets under the phase `edit` (`host_content_changed`, `host_document_data_changed`). `--row <event>`
//! (#711): the plugin row that ends the wait for the edit (default `settings_edit`; `mark_edit` for `DS_ARA_SCENARIO=mark-edit`).
//!
//! `clone-mod --file <wav> [--clone-at <song seconds>]` (#872): the source is analysed, the host waits for the hand edit of the plugin
//! (`DS_ARA_SCENARIO=hand-edit`), clones the audio modification (`cloneAudioModification`), puts a full-length region on the clone at
//! `--clone-at` (default 20 s), and prints the notes of both modifications and of both regions (`host_clone_notes`: `which` is
//! `original`, `clone`, `region0`, `region1`; positions in seconds) once the plugin has answered.
//!
//! `resize --file <wav>` (#878): the source is analysed; the host reads the notes of its one full-length playback region (`host_resize_notes`,
//! `which` `whole`), then trims the SAME region in place (`updatePlaybackRegionProperties`, no destroy, no create) and reads it again after each
//! trim: `start-hit` (the start edge exactly on the sample of the 2nd hit), `end-hit` (and the end edge exactly on the sample of the
//! next to last hit), `between` (both edges between two hits), `whole-again` (the full range again). What stays of the clip plays at the song
//! time it had (the song position follows the start). `from`/`to` are the edges in seconds of the source, `from_sample`/`to_sample` in samples.
//!
//! `stretch --file <wav>` (#878): the source is analysed; the host updates the one region in place to a clip that plays `--ratio`-times
//! as long as it is in the source (default the ratios 2 and 0.5 one after the other): `full-<k>` (the whole file, moved to 3 s in the song) and
//! `edge-<k>` (the clip from the 2nd hit to the next to last hit, both edges exactly on a hit sample), then `whole-again`. Rows `host_stretch_notes`
//! with the clip (`a`, `d`, `p`, `play` in seconds) and the notes (song time).
//!
//! `split --file <wav>` (#876): the source is analysed; the host prints the notes of its one full-length playback region (`host_split_notes`,
//! `which` `whole`), then makes two splits one after the other: the region is destroyed and two regions that meet at the split point
//! take its place (`<split>-a`, `<split>-b`, the same modification, the song position of a part is its start in the source). The split
//! `between` lies in the middle of the 2nd and the 3rd hit, the split `hit` exactly on the sample of the 4th hit. After each split the
//! parts are destroyed and the whole region is made again (`whole-after-<split>`). `at` is the split point in seconds, `at_sample` in samples.
//!
//! `alias --file <wav>` (#880): the source is analysed (one full-length region); the host adds a second region of the same range, a third
//! that overlaps them in part (`host_alias_step`, `which` `same`, `partial`), destroys the third and the second again (`back`), destroys the
//! first (`none`) and makes a split pair that meets at an edge (`split`), then
//! replaces the split pair by two clips that overlap by 5 ms, a crossfade (`crossfade`). The plugin's rows say the count of each step (`alias_count`).
//!
//! `alias-move --file <wav>` (#884): the source is analysed; the one region is trimmed to the first 0.4 of the file and a second one of the
//! same length is added that starts at 0.5 (`host_alias_move_step`, `which` `apart`). The second region is then updated in place: its range
//! moved onto the first (`onto`), its start trimmed so that the overlap is under half of it (`under`), trimmed back (`back`) and moved away
//! (`away`). The song position follows the source position.
//!
//! A file `synth:<secs>` is a source the host makes itself (a kick-like figure, 48 kHz mono):
//! long sources for the modes that need an analysis that takes seconds.
//!
//! The host implements the model update controller: every `notifyAudioSourceContentChanged`
//! of the plugin is printed as a `host_content_changed` row (it comes only inside the
//! host's `notifyModelUpdates` calls, which the host makes while it waits).
//!
//! Region spec: `<startInModificationTime>,<durationInModificationTime>,<startInPlaybackTime>`
//! in seconds. Every mode prints one JSON object per line (the read and service rows of
//! the plugin come through `DS_ARA_OUT`); the report of `blocks` is the last stdout line
//! and its exit code is 0 only with 0 overruns and a written event file. The host itself
//! never writes below the cache folder of the plugin.
//!
//! usage: ara-host <path-to-.clap-bundle> <mode> [options]

use clap_sys::factory::plugin_factory::{clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID};
use clap_sys::host::clap_host;
use clap_sys::plugin::clap_plugin;
use clap_sys::process::clap_process;
use clap_sys::version::CLAP_VERSION;
use drumspike_ara::ara::*;
use drumspike_ara::ClapEntry;
use libloading::os::unix::{Library, Symbol};
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[path = "ara-host/editor_mode.rs"]
mod editor_mode;

macro_rules! cs {
    ($s:literal) => {
        concat!($s, "\0").as_ptr() as *const c_char
    };
}

pub(crate) struct SyncPtr<T>(pub T);
unsafe impl<T> Sync for SyncPtr<T> {}
unsafe impl<T> Send for SyncPtr<T> {}

const PLUGIN_CLAP_ID: &[u8] = b"com.cherryblossomvalley.drumspike.ara\0";
const ARA_PLUGIN_EXT_ID: &[u8] = b"org.ara-audio.ara.pluginextension/2\0";
const FRAMES: usize = 512;

/// `--no-persistent-id`: the host gives every source and modification an empty persistent
/// ID, as a host that has none does. A restore then has only the name to match on, and the
/// name is the host's own (here the file path), not the reduced name the archive stores.
static NO_REGIONS: AtomicBool = AtomicBool::new(false);
/// `--regions-all a,d,p` (M1b5): every source gets this one region instead of the back-to-back layout,
/// so the sources of a session sit at the same place of the song (the usual drum session).
static REGIONS_ALL: Mutex<Option<(f64, f64, f64)>> = Mutex::new(None);
/// `--regions-step s` (M1b7): with `--regions-all`, source k lies k * s seconds later in the song
/// (tracks with different offsets).
static REGIONS_STEP: Mutex<f64> = Mutex::new(0.0);
/// #852: the length in the song of a region by index (`--stretch <i>:<seconds>` of `regions`): a clip the host stretches.
static PLAY_LENS: Mutex<Vec<(usize, f64)>> = Mutex::new(Vec::new());
static NO_PERSISTENT_ID: AtomicBool = AtomicBool::new(false);
/// `--pids <id>...` (#686): the persistent IDs of the sources by index (default `ara-host-source-<i>`).
static PIDS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// `--names <n>...`: the ARA names the host gives the sources, by creation index, instead of
/// the file paths (hostile names for the check: `a/..`, an empty name).
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// `--seq-names <n>...` (M1b10): the host makes one ARA region sequence (a DAW track) per name,
/// by index, with that name (`-`: a sequence with no name). `--seq-of <j>...`: the sequence of
/// source i is `j[i]` (default: i), so two sources may lie on one DAW track. `--region-names
/// <n>...`: the name of the playback region of source i (`-`: none). No `--seq-names`: no region
/// sequence at all, as before.
static SEQ_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SEQ_OF: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static REGION_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// #725 `--seq-colours <r,g,b>...` (floats 0 to 1, `-`: none): the colour of the DAW track j; `--recolour-seq <j>=<r,g,b>` (mode `song`) changes it
/// after the page's first report (`updateRegionSequenceProperties`); `--rename-region <i>=<name>` (mode `song`) renames the playback region i
/// (`updatePlaybackRegionProperties`). The table holds the colour the host has NOW, so every update of a sequence carries it.
static SEQ_COLOURS: Mutex<Vec<Option<[f32; 3]>>> = Mutex::new(Vec::new());
/// #795 `--seq-order <n>...`: the `orderIndex` of the DAW track j (default j); `--reorder-seq <j>=<n>...` (mode `names`) gives DAW tracks new places after the
/// page's first report (`updateRegionSequenceProperties`). The table holds the place the host has NOW, so every update of a sequence carries it.
static SEQ_ORDER: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn order_of_seq(j: usize) -> i32 {
    SEQ_ORDER.lock().unwrap().get(j).copied().unwrap_or(j as i32)
}

fn parse_colour(v: &str) -> Option<[f32; 3]> {
    let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (p.len() == 3).then(|| [p[0], p[1], p[2]])
}
/// `--rename-seq <j>=<name>` in the modes `restore`: the names arrive AFTER the restore (a real host may make
/// them late), and `--linger-ms <n>`: the host keeps pumping that long at the end (a late round would show).
static RENAMES_AFTER_RESTORE: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());
static LINGER_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `--no-access <k>`: the host never enables the samples access of the k-th source of a
/// request (and still requests its analysis): its audio never comes.
/// `--no-model-updates` (#805): the host never calls `notifyModelUpdates` (Logic Pro does not); its pump runs the main run
/// loop instead, as a real host's main thread does (the plugin's own main-queue work runs there).
static NO_MODEL_UPDATES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source_handled: bool) -> i32;
}

static NO_ACCESS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

/// `--no-request` (M1b4): the host enables the samples access and never calls
/// `requestAudioSourceContentAnalysis`, as LUNA does. It still asks whether the analysis is
/// incomplete and reads the notes.
static NO_REQUEST: AtomicBool = AtomicBool::new(false);

/// `--request-order read-first|request-first` (M1b4): with `read-first` the host enables the
/// samples access of every source and asks for the analysis only after the analysis is complete
/// (the audio was read before the request); with `request-first` it asks first and enables the
/// access 300 ms later (the request was before the audio). 0 is the old way: access, then the
/// request at once.
static REQUEST_ORDER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// `--slow-read <k>:<ms>` (M1b4): the first read of source k takes ms more, so its audio comes
/// after the audio of the other sources (the reads run on the plugin's reader threads).
static SLOW_READ: Mutex<Option<(usize, u64)>> = Mutex::new(None);

/// `--update-fail-reads <n>` (with `--update-content`): the first n reads of the new audio fail
/// (the host's read call answers false), so the plugin has to read again.
static FAIL_READS: Mutex<Option<(usize, usize)>> = Mutex::new(None);

/// `--cancel-read <phase>` (M1b4): for the sources enabled in that phase the host turns the
/// samples access off again 100 ms after it turned it on (the read is cancelled while it runs;
/// use it with `--slow-read`).
static CANCEL_READ_PHASE: Mutex<Option<String>> = Mutex::new(None);

/// How long `analyse` waits for the plugin (seconds; `--wait N` changes it, the check gives
/// the new document modes a short bound so a broken plugin fails fast).
static WAIT_SECS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(300);
/// `store --wait-edit` (#732): the archive is taken after the hand edit of the scenario `hand-edit` reached the document (its `hand_edit` and `page_sync` rows), not at the end of the analysis.
static WAIT_EDIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const SAMPLE_RATE: f64 = 48_000.0;

/// One audio source of the host: the samples per channel, loaded from the WAV.
struct HostSource {
    name: CString,
    rate: u32,
    channels: Vec<Vec<f32>>,
}

/// What the host keeps of one playback region besides its ref (M1b10): the source it belongs to,
/// its region sequence, its name and the times it was made with (a move to another sequence is an
/// update with the same times).
struct RegionMeta {
    seq: Option<usize>,
    name: Option<CString>,
    times: (f64, f64, f64),
}

/// The state the ARA callbacks read and write (the controller host refs point at it).
#[derive(Default)]
struct HostState {
    sources: Vec<HostSource>,
    /// The bytes written per archive writer (one entry per writer index).
    writers: Vec<Vec<u8>>,
    /// The bytes of the loaded archive (the readers read it).
    loaded: Vec<u8>,
    /// The playback regions in creation order (the update and destroy calls of the
    /// regions mode address them by index).
    regions: Vec<ARAPlaybackRegionRef>,
    /// The region sequences made so far, by index (null: not made yet).
    sequences: Vec<ARARegionSequenceRef>,
    /// One entry per entry of `regions`.
    region_meta: Vec<RegionMeta>,
}

/// The bundle binary of a `.clap` bundle path.
fn binary_of(path: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(path);
    if p.is_dir() {
        let macos = p.join("Contents").join("MacOS");
        let bin = std::fs::read_dir(&macos)
            .ok()
            .and_then(|d| d.flatten().next())
            .map(|e| e.path());
        return bin.unwrap_or_else(|| p.to_path_buf());
    }
    p.to_path_buf()
}

/// The bundle path (the `init` argument): two levels above the binary.
fn bundle_of(path: &str) -> String {
    let p = std::path::Path::new(path);
    if p.is_dir() {
        return p.display().to_string();
    }
    p.ancestors()
        .nth(2)
        .map(|a| a.display().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

// ---------------------------------------------------------------- the WAV loader

/// A RIFF walk over `fmt ` and `data`: the samples per channel as f32 (float 32 as it
/// is, the PCM widths scaled to full scale).
fn load_wav(path: &str) -> Result<(u32, Vec<Vec<f32>>), String> {
    let raw = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if raw.len() < 12 || &raw[0..4] != b"RIFF" || &raw[8..12] != b"WAVE" {
        return Err(format!("{path}: not a RIFF/WAVE file"));
    }
    let (mut rate, mut channels, mut bits, mut tag) = (0u32, 0u16, 0u16, 0u16);
    let mut data: Option<&[u8]> = None;
    let mut i = 12usize;
    while i + 8 <= raw.len() {
        let id = &raw[i..i + 4];
        let size = u32::from_le_bytes(raw[i + 4..i + 8].try_into().unwrap()) as usize;
        let body = raw
            .get(i + 8..i + 8 + size)
            .ok_or_else(|| format!("{path}: truncated {id:?} chunk"))?;
        match id {
            b"fmt " => {
                tag = u16::from_le_bytes(body[0..2].try_into().unwrap());
                channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
                rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
                if tag == 0xFFFE && body.len() >= 40 {
                    // WAVE_FORMAT_EXTENSIBLE: the sub-format is the real tag
                    tag = u16::from_le_bytes(body[24..26].try_into().unwrap());
                }
            }
            b"data" => data = Some(body),
            _ => {}
        }
        i += 8 + size + (size & 1);
    }
    let data = data.ok_or_else(|| format!("{path}: no data chunk"))?;
    let bytes_per = usize::from(bits / 8);
    let frames = data.len() / (bytes_per * usize::from(channels));
    let mut out: Vec<Vec<f32>> = vec![Vec::with_capacity(frames); usize::from(channels)];
    for (c, out_c) in out.iter_mut().enumerate().take(usize::from(channels)) {
        for f in 0..frames {
            let at = f * bytes_per * usize::from(channels) + c * bytes_per;
            let v = match (tag, bits) {
                (3, 32) => f32::from_le_bytes(data[at..at + 4].try_into().unwrap()),
                (1, 16) => (i16::from_le_bytes(data[at..at + 2].try_into().unwrap()) as f32) / 32768.0,
                (1, 24) => {
                    let b = [data[at], data[at + 1], data[at + 2], 0];
                    let x = i32::from_le_bytes(b) >> 8;
                    x as f32 / 8_388_608.0
                }
                (1, 32) => (i32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as f32) / 2_147_483_648.0,
                _ => return Err(format!("{path}: unsupported format tag {tag} with {bits} bits")),
            };
            out_c.push(v);
        }
    }
    Ok((rate, out))
}

// ---------------------------------------------------------------- the ARA host side

static AUDIO_ACCESS: SyncPtr<ARAAudioAccessControllerInterface> = SyncPtr(ARAAudioAccessControllerInterface {
    structSize: std::mem::size_of::<ARAAudioAccessControllerInterface>(),
    createAudioReaderForSource: Some(aa_create_reader),
    readAudioSamples: Some(aa_read),
    destroyAudioReader: Some(aa_destroy_reader),
});

/// The reader ref carries the index of the source.
unsafe extern "C" fn aa_create_reader(
    _ctl: ARAAudioAccessControllerHostRef,
    source: ARAAudioSourceHostRef,
    _all: ARABool,
) -> ARAAudioReaderHostRef {
    Box::into_raw(Box::new(source as usize)) as ARAAudioReaderHostRef
}

unsafe extern "C" fn aa_destroy_reader(_ctl: ARAAudioAccessControllerHostRef, reader: ARAAudioReaderHostRef) {
    drop(Box::from_raw(reader as *mut usize));
}

/// The block read: the samples of `samplesToRead` frames from `samplePosition`, one
/// buffer per channel.
unsafe extern "C" fn aa_read(
    _ctl: ARAAudioAccessControllerHostRef,
    reader: ARAAudioReaderHostRef,
    sample_position: ARASamplePosition,
    samples_to_read: ARASampleCount,
    buffers: *const *mut c_void,
) -> ARABool {
    let idx = *(reader as *mut usize);
    if sample_position == 0 {
        let mut fail = FAIL_READS.lock().unwrap();
        if let Some((k, left)) = fail.as_mut() {
            if *k == idx && *left > 0 {
                *left -= 1;
                return 0;
            }
        }
        drop(fail);
        let slow = *SLOW_READ.lock().unwrap();
        if let Some((k, ms)) = slow.filter(|(k, _)| *k == idx) {
            let _ = k;
            std::thread::sleep(Duration::from_millis(ms));
        }
    }
    let state = &*(_ctl as *const HostState);
    let Some(src) = state.sources.get(idx) else { return 0 };
    for (c, chan) in src.channels.iter().enumerate() {
        let buf = *buffers.add(c) as *mut f32;
        if buf.is_null() {
            continue;
        }
        for i in 0..samples_to_read.max(0) as usize {
            let at = sample_position.max(0) as usize + i;
            let v = chan.get(at).copied().unwrap_or(0.0);
            *buf.add(i) = v;
        }
    }
    1
}

static ARCHIVING: SyncPtr<ARAArchivingControllerInterface> = SyncPtr(ARAArchivingControllerInterface {
    structSize: std::mem::size_of::<ARAArchivingControllerInterface>(),
    getArchiveSize: Some(ar_size),
    readBytesFromArchive: Some(ar_read),
    writeBytesToArchive: Some(ar_write),
    notifyDocumentArchivingProgress: Some(ar_store_progress),
    notifyDocumentUnarchivingProgress: Some(ar_restore_progress),
    getDocumentArchiveID: Some(ar_id),
});

/// The phase label of the rows the model update callbacks print.
static PHASE: Mutex<String> = Mutex::new(String::new());

fn set_phase(p: &str) {
    *PHASE.lock().unwrap() = p.to_string();
}

static MODEL_UPDATE: SyncPtr<ARAModelUpdateControllerInterface> = SyncPtr(ARAModelUpdateControllerInterface {
    structSize: std::mem::size_of::<ARAModelUpdateControllerInterface>(),
    notifyAudioSourceAnalysisProgress: Some(mu_progress),
    notifyAudioSourceContentChanged: Some(mu_source_changed),
    notifyAudioModificationContentChanged: Some(mu_other_changed),
    notifyPlaybackRegionContentChanged: Some(mu_region_changed),
    notifyDocumentDataChanged: Some(mu_document_changed),
});

unsafe extern "C" fn mu_document_changed(_ctl: ARAModelUpdateControllerHostRef) {
    println!(
        "{{\"event\":\"host_document_data_changed\",\"phase\":{:?}}}",
        PHASE.lock().unwrap().as_str()
    );
}

unsafe extern "C" fn mu_progress(
    _ctl: ARAModelUpdateControllerHostRef,
    source: ARAAudioSourceHostRef,
    state: ARAAnalysisProgressState,
    value: f32,
) {
    // #867: one row per call (the host ref of a source is its index)
    println!(
        "{{\"event\":\"host_progress\",\"phase\":{:?},\"index\":{},\"state\":{},\"value\":{}}}",
        PHASE.lock().unwrap().as_str(),
        source as usize,
        state as u32,
        value
    );
}

/// The content of a source changed: the row names the source (the host ref is its index).
unsafe extern "C" fn mu_source_changed(
    ctl: ARAModelUpdateControllerHostRef,
    source: ARAAudioSourceHostRef,
    _range: *const ARAContentTimeRange,
    flags: ARAContentUpdateFlags,
) {
    let state = &*(ctl as *const HostState);
    let idx = source as usize;
    let name = state
        .sources
        .get(idx)
        .map(|s| s.name.to_string_lossy().into_owned())
        .unwrap_or_default();
    println!(
        "{{\"event\":\"host_content_changed\",\"phase\":{:?},\"index\":{idx},\"name\":{name:?},\"flags\":{flags}}}",
        PHASE.lock().unwrap().as_str()
    );
}

/// #908: a modification notice, a row of its own; `index` is the source index (the host ref the host gave the modification).
unsafe extern "C" fn mu_other_changed(
    _ctl: ARAModelUpdateControllerHostRef,
    m: ARAAudioModificationHostRef,
    range: *const ARAContentTimeRange,
    flags: ARAContentUpdateFlags,
) {
    println!(
        "{{\"event\":\"host_modification_changed\",\"phase\":{:?},\"index\":{},\"flags\":{flags},\"range_null\":{}}}",
        PHASE.lock().unwrap().as_str(),
        m as usize,
        range.is_null()
    );
}

/// #908: a region notice; `index` is the number of the region (the host ref the host gave it).
unsafe extern "C" fn mu_region_changed(
    _ctl: ARAModelUpdateControllerHostRef,
    r: ARAPlaybackRegionHostRef,
    range: *const ARAContentTimeRange,
    flags: ARAContentUpdateFlags,
) {
    println!(
        "{{\"event\":\"host_region_changed\",\"phase\":{:?},\"index\":{},\"flags\":{flags},\"range_null\":{}}}",
        PHASE.lock().unwrap().as_str(),
        r as usize,
        range.is_null()
    );
}

unsafe extern "C" fn ar_size(_ctl: ARAArchivingControllerHostRef, _reader: ARAArchiveReaderHostRef) -> ARASize {
    let state = &*(_ctl as *const HostState);
    state.loaded.len() as ARASize
}

unsafe extern "C" fn ar_read(
    _ctl: ARAArchivingControllerHostRef,
    _reader: ARAArchiveReaderHostRef,
    position: ARASize,
    length: ARASize,
    buffer: *mut u8,
) -> ARABool {
    let state = &*(_ctl as *const HostState);
    let start = position;
    let end = start + length;
    if end > state.loaded.len() {
        return 0;
    }
    std::ptr::copy_nonoverlapping(state.loaded[start..end].as_ptr(), buffer, length);
    1
}

unsafe extern "C" fn ar_write(
    _ctl: ARAArchivingControllerHostRef,
    writer: ARAArchiveWriterHostRef,
    position: ARASize,
    length: ARASize,
    buffer: *const u8,
) -> ARABool {
    let state = &mut *(_ctl as *mut HostState);
    let idx = writer as usize;
    if state.writers.len() <= idx {
        state.writers.resize(idx + 1, Vec::new());
    }
    let blob = &mut state.writers[idx];
    let end = position + length;
    if blob.len() < end {
        blob.resize(end, 0);
    }
    blob[position..end].copy_from_slice(std::slice::from_raw_parts(buffer, length));
    1
}

/// #911: one row per archive progress call, so the check counts them per direction.
unsafe extern "C" fn ar_store_progress(_ctl: ARAArchivingControllerHostRef, value: f32) {
    println!("{{\"event\":\"host_archive_progress\",\"kind\":\"store\",\"value\":{value}}}");
}

unsafe extern "C" fn ar_restore_progress(_ctl: ARAArchivingControllerHostRef, value: f32) {
    println!("{{\"event\":\"host_archive_progress\",\"kind\":\"restore\",\"value\":{value}}}");
}

/// The document archive ID of the factory (the plugin reads its own ID back).
unsafe extern "C" fn ar_id(_ctl: ARAArchivingControllerHostRef, _reader: ARAArchiveReaderHostRef) -> ARAPersistentID {
    factory().documentArchiveID
}

static ARA_FACTORY: SyncPtr<Mutex<*const ARAFactory>> = SyncPtr(Mutex::new(std::ptr::null()));

fn factory() -> &'static ARAFactory {
    unsafe { &*(*ARA_FACTORY.0.lock().unwrap()) }
}

/// `initializeARAWithConfiguration` runs once per process, however many document
/// controllers the host makes.
static ARA_INITIALISED: AtomicBool = AtomicBool::new(false);

// ------------------------------------------------------------ the playback controller (M1b7)

#[link(name = "System")]
extern "C" {
    fn pthread_main_np() -> i32;
}

/// `--playback full|ignore|partial` of the editor mode: `none` (the default) gives no playback
/// controller (the instance's pointer stays null); `full`: the three calls, recorded, and the
/// transport of the host moves; `ignore`: recorded, the transport stays; `partial`: the host
/// declares an interface struct that ends before `requestSetPlaybackPosition` (a host that
/// does not offer the call).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PbMode {
    None,
    Full,
    Ignore,
    Partial,
    /// #817: start, stop and position, and no cycle calls (the struct ends before `requestSetCycleRange`).
    NoCycle,
}

static PB_MODE: Mutex<PbMode> = Mutex::new(PbMode::None);

/// `--playback-delay <ms>`: the host starts to play this long after it got the request (a slow host).
static PB_DELAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_playback_delay(ms: u64) {
    PB_DELAY_MS.store(ms, Ordering::SeqCst);
}

/// The transport of the test host when the playback controller moves it: the position of the next
/// block and whether the host plays. The process thread (`--transport follow`) reads it every block.
pub struct PbState {
    pub playing: bool,
    pub song: f64,
    /// `--snap <s>`: a position request lands on the nearest multiple of this many seconds (a DAW
    /// grid). 0: exactly where asked.
    pub snap: f64,
}

pub static PB_STATE: Mutex<PbState> = Mutex::new(PbState {
    playing: false,
    song: 0.0,
    snap: 0.0,
});

/// One request of the plugin, as the host recorded it.
pub struct PbReq {
    pub kind: &'static str,
    pub seconds: Option<f64>,
    /// #817: the duration of `cycle-range`, 1 or 0 for `cycle`.
    pub extra: Option<f64>,
    pub wall_ms: f64,
    /// The song position of the host right after the request (where it landed, or where it stands).
    pub landed: f64,
    pub playing_after: bool,
    pub main_thread: bool,
}

pub static PB_LOG: Mutex<Vec<PbReq>> = Mutex::new(Vec::new());

pub fn set_playback(mode: PbMode, snap: f64) {
    *PB_MODE.lock().unwrap() = mode;
    PB_STATE.lock().unwrap().snap = snap;
}

/// #817: the loop of the test host. A cycle request is applied like a position request (the grid `--snap` applies to the start and the
/// end), and the process thread reports it in the transport in beats only, through the tempo entries of the test host (as the VST3
/// wrapper does: the seconds of the loop stay 0).
pub struct CycleState {
    pub active: bool,
    pub start: f64,
    pub dur: f64,
}

pub static PB_CYCLE: Mutex<CycleState> = Mutex::new(CycleState {
    active: false,
    start: 0.0,
    dur: 0.0,
});

/// `--cycle <start>,<duration>[,off]`: the host has this loop before the page asks for anything.
pub fn set_cycle_initial(arg: &str) {
    let p: Vec<&str> = arg.split(',').collect();
    if p.len() >= 2 {
        let mut c = PB_CYCLE.lock().unwrap();
        c.start = p[0].parse().unwrap_or(0.0);
        c.dur = p[1].parse().unwrap_or(0.0);
        c.active = p.get(2) != Some(&"off");
    }
}

/// The song time of a quarter position (the inverse of the tempo entries of the test host).
fn quarter_of_time(t: f64) -> f64 {
    let e = tempo_entries();
    let i = e
        .iter()
        .rposition(|x| x.timePosition <= t)
        .unwrap_or(0)
        .min(e.len() - 2);
    let (a, b) = (&e[i], &e[i + 1]);
    a.quarterPosition
        + (t - a.timePosition) * (b.quarterPosition - a.quarterPosition) / (b.timePosition - a.timePosition)
}

/// The loop for the transport of a process call: `(start beats, end beats, active)` in CLAP fixed point, or `None` (no range set).
pub fn cycle_beats_fixed() -> Option<(i64, i64, bool)> {
    let c = PB_CYCLE.lock().unwrap();
    (c.dur > 0.0).then(|| {
        let fix = |q: f64| (q * 2_147_483_648.0).round() as i64;
        (
            fix(quarter_of_time(c.start)),
            fix(quarter_of_time(c.start + c.dur)),
            c.active,
        )
    })
}

fn pb_note(kind: &'static str, seconds: Option<f64>, extra: Option<f64>) {
    let main_thread = unsafe { pthread_main_np() == 1 };
    let mode = *PB_MODE.lock().unwrap();
    let mut st = PB_STATE.lock().unwrap();
    if mode == PbMode::Full || mode == PbMode::Partial || mode == PbMode::NoCycle {
        match kind {
            "cycle-range" => {
                // the grid applies to both ends, so the host lands elsewhere than it was asked
                if let (Some(a), Some(d)) = (seconds, extra) {
                    let g = |t: f64| {
                        if st.snap > 0.0 {
                            (t / st.snap).round() * st.snap
                        } else {
                            t
                        }
                    };
                    let (s, e) = (g(a), g(a + d));
                    let mut c = PB_CYCLE.lock().unwrap();
                    c.start = s;
                    c.dur = e - s;
                }
            }
            "cycle" => PB_CYCLE.lock().unwrap().active = extra == Some(1.0),
            "play" => {
                let delay = PB_DELAY_MS.load(Ordering::SeqCst);
                if delay == 0 {
                    st.playing = true;
                } else {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(delay));
                        PB_STATE.lock().unwrap().playing = true;
                    });
                }
            }
            "stop" => st.playing = false,
            _ => {
                if let Some(t) = seconds {
                    st.song = if st.snap > 0.0 {
                        (t / st.snap).round() * st.snap
                    } else {
                        t
                    };
                }
            }
        }
    }
    let wall_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    PB_LOG.lock().unwrap().push(PbReq {
        kind,
        seconds,
        extra,
        wall_ms,
        landed: st.song,
        playing_after: st.playing,
        main_thread,
    });
}

unsafe extern "C" fn pb_start(_r: ARAPlaybackControllerHostRef) {
    pb_note("play", None, None);
}
unsafe extern "C" fn pb_stop(_r: ARAPlaybackControllerHostRef) {
    pb_note("stop", None, None);
}
unsafe extern "C" fn pb_position(_r: ARAPlaybackControllerHostRef, t: ARATimePosition) {
    pb_note("locate", Some(t), None);
}
unsafe extern "C" fn pb_cycle_range(_r: ARAPlaybackControllerHostRef, s: ARATimePosition, d: ARATimeDuration) {
    pb_note("cycle-range", Some(s), Some(d));
}
unsafe extern "C" fn pb_cycle(_r: ARAPlaybackControllerHostRef, e: ARABool) {
    pb_note("cycle", None, Some(if e != 0 { 1.0 } else { 0.0 }));
}

static PLAYBACK_FULL: SyncPtr<ARAPlaybackControllerInterface> = SyncPtr(ARAPlaybackControllerInterface {
    structSize: std::mem::size_of::<ARAPlaybackControllerInterface>(),
    requestStartPlayback: Some(pb_start),
    requestStopPlayback: Some(pb_stop),
    requestSetPlaybackPosition: Some(pb_position),
    requestSetCycleRange: Some(pb_cycle_range),
    requestEnableCycle: Some(pb_cycle),
});

/// The struct size ends before `requestSetPlaybackPosition`: the pointer is there, the host does
/// not offer the call.
static PLAYBACK_PARTIAL: SyncPtr<ARAPlaybackControllerInterface> = SyncPtr(ARAPlaybackControllerInterface {
    structSize: std::mem::offset_of!(ARAPlaybackControllerInterface, requestSetPlaybackPosition),
    requestStartPlayback: Some(pb_start),
    requestStopPlayback: Some(pb_stop),
    requestSetPlaybackPosition: Some(pb_position),
    requestSetCycleRange: Some(pb_cycle_range),
    requestEnableCycle: Some(pb_cycle),
});

/// #817: the struct ends before `requestSetCycleRange`: the host offers start, stop and position, no loop.
static PLAYBACK_NO_CYCLE: SyncPtr<ARAPlaybackControllerInterface> = SyncPtr(ARAPlaybackControllerInterface {
    structSize: std::mem::offset_of!(ARAPlaybackControllerInterface, requestSetCycleRange),
    requestStartPlayback: Some(pb_start),
    requestStopPlayback: Some(pb_stop),
    requestSetPlaybackPosition: Some(pb_position),
    requestSetCycleRange: Some(pb_cycle_range),
    requestEnableCycle: Some(pb_cycle),
});

/// The row `playback_record`: what the host was asked, in the order it was asked, and where its
/// transport stands now. The check compares it with the song positions it computes itself.
pub fn playback_row(mode: &str, snap: f64) -> String {
    let log = PB_LOG.lock().unwrap();
    let st = PB_STATE.lock().unwrap();
    let list: Vec<String> = log
        .iter()
        .map(|r| {
            format!(
                "{{\"kind\":{:?},\"seconds\":{},\"extra\":{},\"samples\":{},\"wall_ms\":{:.3},\"landed_song\":{:.6},\"playing_after\":{},\"main_thread\":{}}}",
                r.kind,
                r.seconds.map_or("null".to_string(), |v| format!("{v:.9}")),
                r.extra.map_or("null".to_string(), |v| format!("{v:.9}")),
                r.seconds.map_or("null".to_string(), |v| ((v * SAMPLE_RATE).round() as i64).to_string()),
                r.wall_ms,
                r.landed,
                r.playing_after,
                r.main_thread
            )
        })
        .collect();
    format!(
        "{{\"event\":\"playback_record\",\"mode\":{mode:?},\"snap\":{snap},\"rate\":{SAMPLE_RATE},\"requests\":[{}],\"final_playing\":{},\"final_song\":{:.6}}}",
        list.join(","),
        st.playing,
        st.song
    )
}

// ---- M1c1: the content access controller of the host (the musical context: tempo entries and bar signatures)

/// `--musical tempo`: the host offers two tempos (120 BPM for 10 s, then 100 BPM) and two bar signatures (4/4, then 3/4 from
/// bar 5). `--musical no-tempo`: the controller is there and says it has no tempo or bar content. `--musical leak`:
/// like `tempo`, and the host counts what it was asked. 0: no controller (the default).
static MUSICAL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// What the plugin did through the controller: availability questions, readers created, destroyed, events read.
pub static CA_AVAILABLE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static CA_CREATED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static CA_DESTROYED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static CA_COUNTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static CA_EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub static CA_OFF_MAIN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static CONTENT_ACCESS: SyncPtr<ARAContentAccessControllerInterface> = SyncPtr(ARAContentAccessControllerInterface {
    structSize: std::mem::size_of::<ARAContentAccessControllerInterface>(),
    isMusicalContextContentAvailable: Some(ca_available),
    getMusicalContextContentGrade: Some(ca_grade),
    createMusicalContextContentReader: Some(ca_create),
    isAudioSourceContentAvailable: None,
    getAudioSourceContentGrade: None,
    createAudioSourceContentReader: None,
    getContentReaderEventCount: Some(ca_count),
    getContentReaderDataForEvent: Some(ca_data),
    destroyContentReader: Some(ca_destroy),
});

static TEMPO_ENTRIES: [ARAContentTempoEntry; 3] = [
    ARAContentTempoEntry {
        timePosition: 0.0,
        quarterPosition: 0.0,
    },
    ARAContentTempoEntry {
        timePosition: 10.0,
        quarterPosition: 20.0,
    },
    ARAContentTempoEntry {
        timePosition: 40.0,
        quarterPosition: 70.0,
    },
];
/// `--quarter-offset` (#817): the same tempos, with the quarter positions 4 higher: song 0 s = quarter 4 (a host whose musical timeline
/// does not start at quarter 0). The transport of the process calls counts the same quarters.
static TEMPO_ENTRIES_OFFSET: [ARAContentTempoEntry; 3] = [
    ARAContentTempoEntry {
        timePosition: 0.0,
        quarterPosition: QUARTER_OFFSET,
    },
    ARAContentTempoEntry {
        timePosition: 10.0,
        quarterPosition: 20.0 + QUARTER_OFFSET,
    },
    ARAContentTempoEntry {
        timePosition: 40.0,
        quarterPosition: 70.0 + QUARTER_OFFSET,
    },
];
const QUARTER_OFFSET: f64 = 4.0;
static QUARTER_OFFSET_ON: AtomicBool = AtomicBool::new(false);

/// #1012: the tempo after [`switch_tempo`]: 90 BPM all the way.
static TEMPO_ENTRIES_SWITCHED: [ARAContentTempoEntry; 3] = [
    ARAContentTempoEntry {
        timePosition: 0.0,
        quarterPosition: 0.0,
    },
    ARAContentTempoEntry {
        timePosition: 10.0,
        quarterPosition: 15.0,
    },
    ARAContentTempoEntry {
        timePosition: 40.0,
        quarterPosition: 60.0,
    },
];
static TEMPO_SWITCHED: AtomicBool = AtomicBool::new(false);
/// The plugin's ref of the musical context the host made (0: none).
static MUSICAL_CONTEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// #1012: the host changes its tempo map in an edit cycle; no source, region or sequence changes.
unsafe fn switch_tempo(inst: Inst) {
    let context = MUSICAL_CONTEXT.load(Ordering::SeqCst) as ARAMusicalContextRef;
    if context.is_null() {
        eprintln!("--tempo-switch: no musical context (needs --musical tempo)");
        return;
    }
    TEMPO_SWITCHED.store(true, Ordering::SeqCst);
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref);
    }
    (dc.updateMusicalContextContent.expect("updateMusicalContextContent"))(
        dc_ref,
        context,
        std::ptr::null(),
        0, // everything changed
    );
    if let Some(f) = dc.endEditing {
        f(dc_ref);
    }
}

fn tempo_entries() -> &'static [ARAContentTempoEntry; 3] {
    if TEMPO_SWITCHED.load(Ordering::SeqCst) {
        return &TEMPO_ENTRIES_SWITCHED;
    }
    if QUARTER_OFFSET_ON.load(Ordering::SeqCst) {
        &TEMPO_ENTRIES_OFFSET
    } else {
        &TEMPO_ENTRIES
    }
}

static BAR_SIGNATURES: [ARAContentBarSignature; 2] = [
    ARAContentBarSignature {
        numerator: 4,
        denominator: 4,
        position: 0.0,
    },
    ARAContentBarSignature {
        numerator: 3,
        denominator: 4,
        position: 16.0,
    },
];

fn ca_main_note() {
    if unsafe { libc_main() } != 1 {
        CA_OFF_MAIN.fetch_add(1, Ordering::SeqCst);
    }
}

#[link(name = "System")]
extern "C" {
    #[link_name = "pthread_main_np"]
    fn libc_main() -> i32;
}

unsafe extern "C" fn ca_available(
    _c: ARAContentAccessControllerHostRef,
    _m: ARAMusicalContextHostRef,
    _t: ARAContentType,
) -> ARABool {
    ca_main_note();
    CA_AVAILABLE.fetch_add(1, Ordering::SeqCst);
    ARABool::from(MUSICAL.load(Ordering::SeqCst) != 2)
}
unsafe extern "C" fn ca_grade(
    _c: ARAContentAccessControllerHostRef,
    _m: ARAMusicalContextHostRef,
    _t: ARAContentType,
) -> ARAContentGrade {
    kARAContentGradeApproved as ARAContentGrade
}
unsafe extern "C" fn ca_create(
    _c: ARAContentAccessControllerHostRef,
    _m: ARAMusicalContextHostRef,
    t: ARAContentType,
    range: *const ARAContentTimeRange,
) -> ARAContentReaderHostRef {
    ca_main_note();
    CA_CREATED.fetch_add(1, Ordering::SeqCst);
    // a null range is the whole context: the plugin passes null
    let kind = if range.is_null() { t } else { 0 };
    Box::into_raw(Box::new(kind)) as ARAContentReaderHostRef
}
unsafe extern "C" fn ca_count(_c: ARAContentAccessControllerHostRef, r: ARAContentReaderHostRef) -> ARAInt32 {
    CA_COUNTS.fetch_add(1, Ordering::SeqCst);
    match *(r as *const ARAContentType) {
        x if x == kARAContentTypeTempoEntries as ARAContentType => tempo_entries().len() as ARAInt32,
        x if x == kARAContentTypeBarSignatures as ARAContentType => BAR_SIGNATURES.len() as ARAInt32,
        _ => 0,
    }
}
unsafe extern "C" fn ca_data(
    _c: ARAContentAccessControllerHostRef,
    r: ARAContentReaderHostRef,
    i: ARAInt32,
) -> *const c_void {
    CA_EVENTS.fetch_add(1, Ordering::SeqCst);
    match *(r as *const ARAContentType) {
        x if x == kARAContentTypeTempoEntries as ARAContentType => tempo_entries()
            .get(i as usize)
            .map_or(std::ptr::null(), |e| e as *const _ as *const c_void),
        x if x == kARAContentTypeBarSignatures as ARAContentType => BAR_SIGNATURES
            .get(i as usize)
            .map_or(std::ptr::null(), |e| e as *const _ as *const c_void),
        _ => std::ptr::null(),
    }
}
unsafe extern "C" fn ca_destroy(_c: ARAContentAccessControllerHostRef, r: ARAContentReaderHostRef) {
    CA_DESTROYED.fetch_add(1, Ordering::SeqCst);
    drop(Box::from_raw(r as *mut ARAContentType));
}

/// The row of the counters, for the summary line of a run.
pub fn content_counters() -> String {
    format!(
        "{{\"mode\":{},\"available\":{},\"created\":{},\"destroyed\":{},\"counts\":{},\"events\":{},\"off_main\":{}}}",
        MUSICAL.load(Ordering::SeqCst),
        CA_AVAILABLE.load(Ordering::SeqCst),
        CA_CREATED.load(Ordering::SeqCst),
        CA_DESTROYED.load(Ordering::SeqCst),
        CA_COUNTS.load(Ordering::SeqCst),
        CA_EVENTS.load(Ordering::SeqCst),
        CA_OFF_MAIN.load(Ordering::SeqCst)
    )
}

/// The host makes one musical context (inside an edit cycle) when it offers a content controller.
unsafe fn make_musical_context(inst: Inst, state: *mut HostState) {
    if MUSICAL.load(Ordering::SeqCst) == 0 {
        return;
    }
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref);
    }
    let props = ARAMusicalContextProperties {
        structSize: std::mem::size_of::<ARAMusicalContextProperties>(),
        ..Default::default()
    };
    let context =
        (dc.createMusicalContext.expect("createMusicalContext"))(dc_ref, state as ARAMusicalContextHostRef, &props);
    MUSICAL_CONTEXT.store(context as usize, Ordering::SeqCst);
    if let Some(f) = dc.endEditing {
        f(dc_ref);
    }
}

/// The host instance: the two mandatory interfaces, the optional ones stay null (the
/// plugin must check before calling them). The playback controller is given only with
/// `--playback` (`set_playback`).
fn host_instance(state: *mut HostState) -> ARADocumentControllerHostInstance {
    let (pb_ref, pb_iface): (ARAPlaybackControllerHostRef, *const ARAPlaybackControllerInterface) =
        match *PB_MODE.lock().unwrap() {
            PbMode::None => (std::ptr::null_mut(), std::ptr::null()),
            PbMode::Full | PbMode::Ignore => (state as ARAPlaybackControllerHostRef, &PLAYBACK_FULL.0),
            PbMode::Partial => (state as ARAPlaybackControllerHostRef, &PLAYBACK_PARTIAL.0),
            PbMode::NoCycle => (state as ARAPlaybackControllerHostRef, &PLAYBACK_NO_CYCLE.0),
        };
    ARADocumentControllerHostInstance {
        structSize: std::mem::size_of::<ARADocumentControllerHostInstance>(),
        audioAccessControllerHostRef: state as ARAAudioAccessControllerHostRef,
        audioAccessControllerInterface: &AUDIO_ACCESS.0,
        archivingControllerHostRef: state as ARAArchivingControllerHostRef,
        archivingControllerInterface: &ARCHIVING.0,
        contentAccessControllerHostRef: if MUSICAL.load(Ordering::SeqCst) == 0 {
            std::ptr::null_mut()
        } else {
            state as ARAContentAccessControllerHostRef
        },
        contentAccessControllerInterface: if MUSICAL.load(Ordering::SeqCst) == 0 {
            std::ptr::null()
        } else {
            &CONTENT_ACCESS.0
        },
        modelUpdateControllerHostRef: state as ARAModelUpdateControllerHostRef,
        modelUpdateControllerInterface: &MODEL_UPDATE.0,
        playbackControllerHostRef: pb_ref,
        playbackControllerInterface: pb_iface,
    }
}

/// A dense kick-like figure of `secs` seconds at 48 kHz: a decaying 60 Hz burst every 40 ms,
/// with a level that varies (many hits, so the analysis takes long; the source index shifts
/// the pattern, so every source differs).
fn synth_samples(i: usize, secs: f64) -> Vec<f32> {
    let rate = 48_000.0f64;
    let n = (rate * secs) as usize;
    let mut out = vec![0f32; n];
    let step = (rate * 0.04) as usize;
    let first = (rate * (0.1 + 0.03 * i as f64)) as usize;
    let burst = (rate * 0.035) as usize;
    let mut at = first;
    let mut k_hit = 0usize;
    let mut lcg = 12345u32 + i as u32;
    while at < n {
        for k in 0..burst.min(n - at) {
            let dt = k as f64 / rate;
            let level = 0.5 + 0.4 * (((k_hit * 7 + i) % 5) as f64 / 4.0);
            out[at + k] = ((2.0 * std::f64::consts::PI * 60.0 * dt).sin() * (-dt * 60.0).exp() * level) as f32;
        }
        k_hit += 1;
        at += step;
    }
    for v in out.iter_mut() {
        lcg = lcg.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
        *v += ((f64::from(lcg) / f64::from(0x7fff_ffffu32) - 0.5) * 0.003) as f32;
    }
    out
}

/// One CLI region spec: `startInModificationTime,durationInModificationTime,startInPlaybackTime`.
fn parse_region(spec: &str) -> Result<(f64, f64, f64), String> {
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 3 {
        return Err(format!("bad region {spec:?}: want start,length,playback"));
    }
    let f = |s: &str| s.trim().parse::<f64>().map_err(|_| format!("bad region number {s:?}"));
    Ok((f(parts[0])?, f(parts[1])?, f(parts[2])?))
}

fn args_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn args_list(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            i += 1;
            while i < args.len() && !args[i].starts_with("--") {
                out.push(args[i].clone());
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------- the interface walk

/// The function slots of an ARA interface table as (name, offset). The walk reads every
/// slot up to the structSize the plugin declares: ARA marks optional parts by structSize
/// (see ARAInterface.h, Versioned_Structs_) — a table may end early, but every slot
/// inside its declared size must carry a function. The hosts of the SDK call the slots
/// unchecked (ARA_Library/Dispatch/ARAHostDispatch.cpp), so an empty slot inside the
/// declared size is a crash on a real host, not a harmless gap.
macro_rules! fn_slots {
    ($t:ty: $($m:ident),+ $(,)?) => {
        &[$((stringify!($m), ::std::mem::offset_of!($t, $m))),+]
    };
}

/// The function pointers of the ARA factory.
static FACTORY_SLOTS: &[(&str, usize)] = fn_slots!(ARAFactory:
    initializeARAWithConfiguration, uninitializeARA, createDocumentControllerWithDocument);

/// The slots of the document controller interface (the full ARA 2.0-final table, 440
/// bytes = structSize + 54 slots).
static DC_SLOTS: &[(&str, usize)] = fn_slots!(ARADocumentControllerInterface:
    destroyDocumentController, getFactory, beginEditing, endEditing, notifyModelUpdates,
    beginRestoringDocumentFromArchive, endRestoringDocumentFromArchive, storeDocumentToArchive,
    updateDocumentProperties, createMusicalContext, updateMusicalContextProperties,
    updateMusicalContextContent, destroyMusicalContext, createAudioSource,
    updateAudioSourceProperties, updateAudioSourceContent, enableAudioSourceSamplesAccess,
    deactivateAudioSourceForUndoHistory, destroyAudioSource, createAudioModification,
    cloneAudioModification, updateAudioModificationProperties,
    deactivateAudioModificationForUndoHistory, destroyAudioModification, createPlaybackRegion,
    updatePlaybackRegionProperties, destroyPlaybackRegion, isAudioSourceContentAvailable,
    isAudioSourceContentAnalysisIncomplete, requestAudioSourceContentAnalysis,
    getAudioSourceContentGrade, createAudioSourceContentReader,
    isAudioModificationContentAvailable, getAudioModificationContentGrade,
    createAudioModificationContentReader, isPlaybackRegionContentAvailable,
    getPlaybackRegionContentGrade, createPlaybackRegionContentReader,
    getContentReaderEventCount, getContentReaderDataForEvent, destroyContentReader,
    createRegionSequence, updateRegionSequenceProperties, destroyRegionSequence,
    getPlaybackRegionHeadAndTailTime, restoreObjectsFromArchive, storeObjectsToArchive,
    getProcessingAlgorithmsCount, getProcessingAlgorithmProperties,
    getProcessingAlgorithmForAudioSource, requestProcessingAlgorithmForAudioSource,
    isLicensedForCapabilities, storeAudioSourceToAudioFileChunk,
    isAudioModificationPreservingAudioSourceSignal);

/// The slots of the role tables the plug-in extension carries (ARA 2.0-final).
static PR_SLOTS: &[(&str, usize)] = fn_slots!(ARAPlaybackRendererInterface: addPlaybackRegion, removePlaybackRegion);
static ER_SLOTS: &[(&str, usize)] = fn_slots!(ARAEditorRendererInterface:
    addPlaybackRegion, removePlaybackRegion, addRegionSequence, removeRegionSequence);
static EV_SLOTS: &[(&str, usize)] = fn_slots!(ARAEditorViewInterface: notifySelection, notifyHideRegionSequences);

/// Walk one interface table: count the slots inside the declared structSize and fail on
/// the first empty one. A structSize that ends before a slot skips it (the ARA rule).
unsafe fn walk_table(
    name: &str,
    iface: *const c_void,
    declared: usize,
    slots: &[(&str, usize)],
) -> Result<usize, String> {
    let mut checked = 0usize;
    for (slot, off) in slots {
        if off + std::mem::size_of::<*const ()>() > declared {
            continue;
        }
        checked += 1;
        let f = (iface as *const u8).add(*off) as *const *const ();
        if f.read_unaligned().is_null() {
            return Err(format!(
                "{name}: slot {slot} (offset {off}) is empty inside the declared structSize of {declared} bytes"
            ));
        }
    }
    Ok(checked)
}

/// The loaded plugin: the library keeps the code alive, the entry and the ARA factory
/// are stored.
struct Loaded {
    _lib: std::mem::ManuallyDrop<Library>,
    entry: *const ClapEntry,
}

/// The `--twin` runs (M1b12): the first bundle stays loaded when its run ends, so a second copy of the plugin lives in
/// the same process while the first one still has its classes registered.
static KEEP_LOADED: AtomicBool = AtomicBool::new(false);

impl Drop for Loaded {
    fn drop(&mut self) {
        if !KEEP_LOADED.load(Ordering::SeqCst) {
            // SAFETY: dropped once, here.
            unsafe { std::mem::ManuallyDrop::drop(&mut self._lib) };
        }
    }
}

/// dlopen the bundle, run the CLAP entry init, and take the ARA factory.
unsafe fn load(bundle: &str) -> Result<Loaded, String> {
    let bin = binary_of(bundle);
    let lib = Library::new(&bin).map_err(|e| format!("dlopen {bin:?}: {e}"))?;
    let sym: Symbol<*mut c_void> = lib.get(b"clap_entry").map_err(|e| format!("no clap_entry: {e}"))?;
    let entry = sym.into_raw() as *const ClapEntry;
    let path = CString::new(bundle_of(bundle)).unwrap();
    if !((*entry).init.expect("entry.init"))(path.as_ptr()) {
        return Err("clap_entry.init refused".into());
    }
    let ext_id = CString::new(b"org.ara-audio.ara.factory/2".to_vec()).unwrap();
    let ext = ((*entry).get_factory.expect("entry.get_factory"))(ext_id.as_ptr());
    if ext.is_null() {
        return Err("the plugin exposes no ARA factory extension".into());
    }
    let fext = &*(ext as *const drumspike_ara::clap_ara_factory);
    let n = (fext.get_factory_count.expect("get_factory_count"))(ext as *const drumspike_ara::clap_ara_factory);
    if n == 0 {
        return Err("the ARA factory extension is empty".into());
    }
    let ara = (fext.get_ara_factory.expect("get_ara_factory"))(ext as *const drumspike_ara::clap_ara_factory, 0);
    if ara.is_null() {
        return Err("the ARA factory is null".into());
    }
    *ARA_FACTORY.0.lock().unwrap() = ara;
    Ok(Loaded {
        _lib: std::mem::ManuallyDrop::new(lib),
        entry,
    })
}

/// `initializeARAWithConfiguration` and one document controller over the host state.
unsafe fn make_controller(_loaded: &Loaded, state: *mut HostState) -> Result<Inst, String> {
    let f = factory();
    let config = ARAInterfaceConfiguration {
        structSize: std::mem::size_of::<ARAInterfaceConfiguration>(),
        desiredApiGeneration: kARAAPIGeneration_2_0_Final as ARAAPIGeneration,
        assertFunctionAddress: std::ptr::null_mut(),
    };
    if !ARA_INITIALISED.swap(true, Ordering::SeqCst) {
        (f.initializeARAWithConfiguration
            .expect("initializeARAWithConfiguration"))(&config);
    }
    // one host instance per document controller (the plugin keeps the pointer for the
    // life of the controller; the host never frees it before the process ends)
    let host = Box::leak(Box::new(host_instance(state))) as *const ARADocumentControllerHostInstance;
    let dc = (f
        .createDocumentControllerWithDocument
        .expect("createDocumentControllerWithDocument"))(host, std::ptr::null());
    if dc.is_null() {
        return Err("createDocumentControllerWithDocument returned null".into());
    }
    Ok(dc)
}

/// One source and one modification per file, registered in `state`.
unsafe fn add_sources(
    inst: Inst,
    state: *mut HostState,
    files: &[String],
) -> Result<Vec<(ARAAudioSourceRef, ARAAudioModificationRef)>, String> {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let mut pairs = Vec::new();
    // the host ref of a source is its index in `state.sources`: a later batch of the same
    // document continues the numbering
    let base = (*state).sources.len();
    for (k, file) in files.iter().enumerate() {
        let i = base + k;
        let (rate, channels, name) = if let Some(secs) = file.strip_prefix("synth:") {
            let secs: f64 = secs.parse().map_err(|_| format!("bad {file:?}: want synth:<secs>"))?;
            (
                48_000u32,
                vec![synth_samples(i, secs)],
                CString::new(format!("synth_kick_{i}.wav")).unwrap(),
            )
        } else {
            let (rate, channels) = load_wav(file)?;
            let shown = NAMES.lock().unwrap().get(i).cloned().unwrap_or_else(|| file.clone());
            (rate, channels, CString::new(shown).unwrap())
        };
        let given = PIDS.lock().unwrap().get(i).cloned();
        let pid = if NO_PERSISTENT_ID.load(Ordering::SeqCst) {
            CString::default()
        } else if let Some(g) = given {
            CString::new(g).unwrap()
        } else {
            CString::new(format!("ara-host-source-{i}")).unwrap()
        };
        let props = ARAAudioSourceProperties {
            structSize: std::mem::size_of::<ARAAudioSourceProperties>(),
            name: name.as_ptr(),
            persistentID: pid.as_ptr(),
            sampleCount: channels.first().map_or(0, |c| c.len() as ARASampleCount),
            sampleRate: f64::from(rate),
            channelCount: channels.len() as ARAChannelCount,
            merits64BitSamples: 0,
            channelArrangementDataType: kARAChannelArrangementUndefined as i32,
            channelArrangement: std::ptr::null(),
        };
        let src = (dc.createAudioSource.expect("createAudioSource"))(dc_ref, i as ARAAudioSourceHostRef, &props);
        if src.is_null() {
            return Err(format!("createAudioSource failed for {file}"));
        }
        let mod_props = ARAAudioModificationProperties {
            structSize: std::mem::size_of::<ARAAudioModificationProperties>(),
            name: name.as_ptr(),
            persistentID: pid.as_ptr(),
        };
        let modification = (dc.createAudioModification.expect("createAudioModification"))(
            dc_ref,
            src,
            i as ARAAudioModificationHostRef,
            &mod_props,
        );
        if modification.is_null() {
            return Err(format!("createAudioModification failed for {file}"));
        }
        pairs.push((src, modification));
        let state = &mut *state;
        state.sources.push(HostSource { name, rate, channels });
    }
    Ok(pairs)
}

/// The instance struct the host got from `createDocumentControllerWithDocument`. The
/// ARA rule: the host holds the instance and reads the interface out of it, while the
/// calls into the plugin carry the instance's `documentControllerRef` — never the
/// instance pointer itself.
type Inst = *const ARADocumentControllerInstance;

/// The document controller ref of an instance (the handle the plugin's own functions
/// take).
unsafe fn dc_ref_of(inst: Inst) -> ARADocumentControllerRef {
    std::ptr::addr_of!((*inst).documentControllerRef).read_unaligned()
}

/// The interface the host calls: the plugin's document controller interface, out of the
/// instance struct (the ARA rule — the instance carries the ref and the interface).
unsafe fn iface_of(inst: Inst) -> &'static ARADocumentControllerInterface {
    &*std::ptr::addr_of!((*inst).documentControllerInterface).read_unaligned()
}

/// The region sequence index of source `i` (M1b10), or None when the host makes no sequences, or the
/// source has none.
fn seq_index_of(i: usize) -> Option<usize> {
    let names = SEQ_NAMES.lock().unwrap();
    if names.is_empty() {
        return None;
    }
    let j = SEQ_OF.lock().unwrap().get(i).copied().unwrap_or(i);
    (j < names.len()).then_some(j)
}

/// The name of a `--seq-names` or `--region-names` entry: `-` is no name.
fn name_of_arg(list: &Mutex<Vec<String>>, i: usize) -> Option<CString> {
    list.lock()
        .unwrap()
        .get(i)
        .filter(|n| n.as_str() != "-")
        .map(|n| CString::new(n.as_str()).unwrap())
}

/// The properties of region sequence `order`; `colour` must outlive the call (the struct points at it).
fn sequence_props(name: Option<&CString>, order: i32, colour: Option<&ARAColor>) -> ARARegionSequenceProperties {
    ARARegionSequenceProperties {
        structSize: std::mem::size_of::<ARARegionSequenceProperties>(),
        name: name.map_or(std::ptr::null(), |n| n.as_ptr()),
        orderIndex: order,
        musicalContextRef: std::ptr::null_mut(),
        color: colour.map_or(std::ptr::null(), |c| c as *const ARAColor),
    }
}

fn colour_of_seq(j: usize) -> Option<ARAColor> {
    SEQ_COLOURS
        .lock()
        .unwrap()
        .get(j)
        .copied()
        .flatten()
        .map(|[r, g, b]| ARAColor { r, g, b })
}

/// The region sequence `j` of the host: made on first use (inside the edit cycle), by `createRegionSequence`.
unsafe fn ensure_sequence(inst: Inst, state: *mut HostState, j: usize) -> ARARegionSequenceRef {
    let st = &mut *state;
    if st.sequences.len() <= j {
        st.sequences.resize(j + 1, std::ptr::null_mut());
    }
    if st.sequences.get(j).is_some_and(|r| r.is_null()) {
        let name = name_of_arg(&SEQ_NAMES, j);
        let colour = colour_of_seq(j);
        let props = sequence_props(name.as_ref(), order_of_seq(j), colour.as_ref());
        let dc = iface_of(inst);
        let r = (dc.createRegionSequence.expect("createRegionSequence"))(
            dc_ref_of(inst),
            j as ARARegionSequenceHostRef,
            &props,
        );
        if r.is_null() {
            eprintln!("createRegionSequence failed");
        }
        st.sequences[j] = r;
    }
    st.sequences[j]
}

/// A new name for region sequence `j` (a rename of the DAW track): `updateRegionSequenceProperties`.
unsafe fn rename_sequence(inst: Inst, state: *mut HostState, j: usize, name: &str) {
    let r = ensure_sequence(inst, state, j);
    let name = if name == "-" {
        None
    } else {
        Some(CString::new(name).unwrap())
    };
    let colour = colour_of_seq(j);
    let props = sequence_props(name.as_ref(), order_of_seq(j), colour.as_ref());
    let dc = iface_of(inst);
    // a host changes its model inside an edit cycle
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updateRegionSequenceProperties
        .expect("updateRegionSequenceProperties"))(dc_ref_of(inst), r, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    println!(
        "{{\"event\":\"host_sequence_renamed\",\"index\":{j},\"name\":{:?}}}",
        name.map(|n| n.to_string_lossy().into_owned())
    );
}

/// #795: the DAW track `j` gets the place `order` (`updateRegionSequenceProperties`; the name and the colour stay).
unsafe fn reorder_sequence(inst: Inst, state: *mut HostState, j: usize, order: i32) {
    let r = ensure_sequence(inst, state, j);
    {
        let mut t = SEQ_ORDER.lock().unwrap();
        while t.len() <= j {
            let k = t.len() as i32;
            t.push(k);
        }
        t[j] = order;
    }
    let name = name_of_arg(&SEQ_NAMES, j);
    let colour = colour_of_seq(j);
    let props = sequence_props(name.as_ref(), order, colour.as_ref());
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updateRegionSequenceProperties
        .expect("updateRegionSequenceProperties"))(dc_ref_of(inst), r, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    println!("{{\"event\":\"host_sequence_reordered\",\"index\":{j},\"order\":{order}}}");
}

/// #725: the colour of the DAW track `j` changes (`updateRegionSequenceProperties`; the name and the order stay).
unsafe fn recolour_sequence(inst: Inst, state: *mut HostState, j: usize, colour: [f32; 3]) {
    let r = ensure_sequence(inst, state, j);
    {
        let mut t = SEQ_COLOURS.lock().unwrap();
        if t.len() <= j {
            t.resize(j + 1, None);
        }
        t[j] = Some(colour);
    }
    let name = name_of_arg(&SEQ_NAMES, j);
    let c = colour_of_seq(j);
    let props = sequence_props(name.as_ref(), order_of_seq(j), c.as_ref());
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updateRegionSequenceProperties
        .expect("updateRegionSequenceProperties"))(dc_ref_of(inst), r, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    println!("{{\"event\":\"host_sequence_recoloured\",\"index\":{j},\"colour\":{colour:?}}}");
}

/// #725: the playback region `i` gets a new name (`updatePlaybackRegionProperties`, the times stay).
unsafe fn rename_region(inst: Inst, state: *mut HostState, i: usize, name: &str) {
    let st = &mut *state;
    let (Some(reg), Some(meta)) = (st.regions.get(i).copied(), st.region_meta.get_mut(i)) else {
        eprintln!("--rename-region {i}: no such region");
        return;
    };
    meta.name = Some(CString::new(name).unwrap());
    let (a, d, p) = meta.times;
    let props = playback_props_for(&*state, i, a, d, p);
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updatePlaybackRegionProperties
        .expect("updatePlaybackRegionProperties"))(dc_ref_of(inst), reg, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    println!("{{\"event\":\"host_region_renamed\",\"region\":{i},\"name\":{name:?}}}");
}

/// M1d1 (mode `leftovers`): the host replaces the samples of source `k` (the same length and rate, other content) and tells the plugin
/// (`updateAudioSourceContent`, everything changed), as a DAW does when the user edits the audio. It does not wait for the analysis.
unsafe fn update_source_content(doc: &HostDoc, k: usize, path: &str) -> Result<(), String> {
    let (rate, channels) = load_wav(path)?;
    let src = doc
        .pairs
        .get(k)
        .ok_or_else(|| format!("--update-content-after {k}: no such source"))?
        .0;
    {
        let st = &mut *doc.state;
        let hs = st
            .sources
            .get_mut(k)
            .ok_or_else(|| format!("--update-content-after {k}: no source"))?;
        hs.rate = rate;
        hs.channels = channels;
    }
    let dc = iface_of(doc.inst);
    (dc.updateAudioSourceContent.expect("updateAudioSourceContent"))(
        dc_ref_of(doc.inst),
        src,
        std::ptr::null(),
        kARAContentUpdateEverythingChanged as ARAContentUpdateFlags,
    );
    println!("{{\"event\":\"host_content_updated\",\"source\":{k}}}");
    Ok(())
}

/// Region `i` moves to region sequence `j`: `updatePlaybackRegionProperties` with the same times.
unsafe fn move_region(inst: Inst, state: *mut HostState, i: usize, j: usize) {
    let r = ensure_sequence(inst, state, j);
    let st = &mut *state;
    let (Some(reg), Some(meta)) = (st.regions.get(i).copied(), st.region_meta.get_mut(i)) else {
        eprintln!("--move-region {i}: no such region");
        return;
    };
    meta.seq = Some(j);
    let (a, d, p) = meta.times;
    let props = playback_props_for(&*state, i, a, d, p);
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updatePlaybackRegionProperties
        .expect("updatePlaybackRegionProperties"))(dc_ref_of(inst), reg, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    let _ = r;
    println!("{{\"event\":\"host_region_moved\",\"region\":{i},\"sequence\":{j}}}");
}

/// M1b13: the editor view of the plugin that the host bound (its ref and its interface), for the selection steps of the mode `selection`.
#[derive(Clone, Copy)]
struct ViewHandle {
    view: ARAEditorViewRef,
    iface: *const ARAEditorViewInterface,
}

/// M1b13: one step of the host's view: `seq:a,b` selects region sequences (by the index the host made them with), `reg:i,j` playback regions,
/// `range:start,duration` a time range in song seconds, `empty` an empty selection (a plain step with no token is the same); tokens join with `+`.
/// `hide:a,b` tells the plugin which sequences are hidden (`hide:` none: all are shown again); `noop` sends nothing.
/// A sequence that no source uses is made on first use (a DAW track with no clip of the plugin).
unsafe fn view_step(doc: &HostDoc, handle: ViewHandle, spec: &str) {
    let ids = |list: &str| -> Vec<usize> { list.split(',').filter_map(|v| v.trim().parse().ok()).collect() };
    if spec == "noop" {
        println!("{{\"event\":\"host_view_step\",\"spec\":{spec:?},\"sent\":false}}");
        return;
    }
    // `flood:<n>`: n selections of the snare track with a range that moves a little each time, in a tight loop (a drag in the ruler)
    if let Some(n) = spec.strip_prefix("flood:").and_then(|v| v.parse::<usize>().ok()) {
        for i in 0..n {
            view_step(doc, handle, &format!("seq:1+range:{},0.5", 3.0 + i as f64 * 0.005));
        }
        return;
    }
    let mut seqs: Vec<ARARegionSequenceRef> = Vec::new();
    let mut regs: Vec<ARAPlaybackRegionRef> = Vec::new();
    let mut range: Option<ARAContentTimeRange> = None;
    let mut hide: Option<Vec<ARARegionSequenceRef>> = None;
    for token in spec.split('+') {
        let (kind, arg) = token.split_once(':').unwrap_or((token, ""));
        match kind {
            "seq" => {
                for j in ids(arg) {
                    seqs.push(ensure_sequence(doc.inst, doc.state, j));
                }
            }
            "reg" => {
                let list: &Vec<ARAPlaybackRegionRef> = &(*doc.state).regions;
                for i in ids(arg) {
                    if let Some(r) = list.get(i) {
                        regs.push(*r);
                    }
                }
            }
            "range" => {
                let v: Vec<f64> = arg.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if v.len() == 2 {
                    range = Some(ARAContentTimeRange {
                        start: v[0],
                        duration: v[1],
                    });
                }
            }
            "hide" => {
                let mut list = Vec::new();
                for j in ids(arg) {
                    list.push(ensure_sequence(doc.inst, doc.state, j));
                }
                hide = Some(list);
            }
            _ => {}
        }
    }
    if let Some(list) = hide {
        let f = (*handle.iface)
            .notifyHideRegionSequences
            .expect("notifyHideRegionSequences");
        f(
            handle.view,
            list.len(),
            if list.is_empty() {
                std::ptr::null()
            } else {
                list.as_ptr()
            },
        );
    } else {
        let sel = ARAViewSelection {
            structSize: std::mem::size_of::<ARAViewSelection>(),
            playbackRegionRefsCount: regs.len(),
            playbackRegionRefs: if regs.is_empty() {
                std::ptr::null()
            } else {
                regs.as_ptr()
            },
            regionSequenceRefsCount: seqs.len(),
            regionSequenceRefs: if seqs.is_empty() {
                std::ptr::null()
            } else {
                seqs.as_ptr()
            },
            timeRange: range
                .as_ref()
                .map_or(std::ptr::null(), |r| r as *const ARAContentTimeRange),
        };
        let f = (*handle.iface).notifySelection.expect("notifySelection");
        f(handle.view, &sel);
    }
    println!("{{\"event\":\"host_view_step\",\"spec\":{spec:?},\"sent\":true}}");
}

/// M1c1: region `i` moves to song position `play` (its source slice and length stay): an update in playback time alone.
unsafe fn shift_region(inst: Inst, state: *mut HostState, i: usize, play: f64) {
    let st = &mut *state;
    let (Some(reg), Some(meta)) = (st.regions.get(i).copied(), st.region_meta.get_mut(i)) else {
        eprintln!("--shift-region {i}: no such region");
        return;
    };
    let (a, d, _) = meta.times;
    meta.times = (a, d, play);
    let props = playback_props_for(&*state, i, a, d, play);
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updatePlaybackRegionProperties
        .expect("updatePlaybackRegionProperties"))(dc_ref_of(inst), reg, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    println!("{{\"event\":\"host_region_shifted\",\"region\":{i},\"play\":{play}}}");
}

/// M1c1: region `i` is trimmed to the slice `[a, a + d)` of its source; what stays of it plays at the same song time as before.
unsafe fn trim_region(inst: Inst, state: *mut HostState, i: usize, a: f64, d: f64) {
    let st = &mut *state;
    let (Some(reg), Some(meta)) = (st.regions.get(i).copied(), st.region_meta.get_mut(i)) else {
        eprintln!("--trim-region {i}: no such region");
        return;
    };
    let (a0, _, p0) = meta.times;
    let play = p0 + (a - a0);
    meta.times = (a, d, play);
    let props = playback_props_for(&*state, i, a, d, play);
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updatePlaybackRegionProperties
        .expect("updatePlaybackRegionProperties"))(dc_ref_of(inst), reg, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    println!("{{\"event\":\"host_region_trimmed\",\"region\":{i},\"start\":{a},\"length\":{d}}}");
}

/// The properties of region `i` with the sequence and the name it was made with (M1b10): an update
/// that left them out would move the region to no sequence. The name pointer lives in `state`.
fn playback_props_for(state: &HostState, i: usize, a: f64, d: f64, p: f64) -> ARAPlaybackRegionProperties {
    let mut props = playback_props(a, d, p);
    if let Some((_, len)) = PLAY_LENS.lock().unwrap().iter().find(|(j, _)| *j == i) {
        props.durationInPlaybackTime = *len;
    }
    if let Some(meta) = state.region_meta.get(i) {
        if let Some(j) = meta.seq {
            props.regionSequenceRef = state.sequences.get(j).copied().unwrap_or(std::ptr::null_mut());
        }
        if let Some(n) = &meta.name {
            props.name = n.as_ptr();
        }
    }
    props
}

/// The properties of one playback region spec (shared by the create and the update call).
fn playback_props(a: f64, d: f64, p: f64) -> ARAPlaybackRegionProperties {
    ARAPlaybackRegionProperties {
        structSize: std::mem::size_of::<ARAPlaybackRegionProperties>(),
        transformationFlags: kARAPlaybackTransformationNoChanges as i32,
        startInModificationTime: a,
        durationInModificationTime: d,
        startInPlaybackTime: p,
        durationInPlaybackTime: d,
        musicalContextRef: std::ptr::null_mut(),
        regionSequenceRef: std::ptr::null_mut(),
        name: std::ptr::null(),
        color: unsafe { std::mem::zeroed() },
    }
}

/// The playback regions of one modification, inside the edit cycle; the refs land in
/// `state` (the regions mode updates and destroys them by index afterwards).
unsafe fn add_regions(
    inst: Inst,
    state: *mut HostState,
    source: usize,
    modification: ARAAudioModificationRef,
    specs: &[(f64, f64, f64)],
) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let seq = seq_index_of(source);
    if let Some(j) = seq {
        ensure_sequence(inst, state, j);
    }
    for (a, d, p) in specs {
        // the meta of the region goes in first: the properties take the sequence and the name from it
        (*state).region_meta.push(RegionMeta {
            seq,
            name: name_of_arg(&REGION_NAMES, source),
            times: (*a, *d, *p),
        });
        let props = playback_props_for(&*state, (*state).regions.len(), *a, *d, *p);
        // #908: the region's host ref is its number, so a notice says which region it is
        let number = (*state).regions.len() as ARAPlaybackRegionHostRef;
        let r = (dc.createPlaybackRegion.expect("createPlaybackRegion"))(dc_ref, modification, number, &props);
        if r.is_null() {
            eprintln!("createPlaybackRegion failed");
        }
        (*state).regions.push(r);
    }
}

/// Samples access on (the reader is created on this thread, the reads run on the
/// plugin's threads), then the analysis request, then the wait.
unsafe fn analyse(inst: Inst, pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)]) -> Result<(), String> {
    request(inst, pairs);
    wait_for(inst, pairs)
}

/// The host asks the plugin to send its pending model updates (outside of editing).
unsafe fn pump(inst: Inst) {
    if NO_MODEL_UPDATES.load(Ordering::SeqCst) {
        #[cfg(target_os = "macos")]
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.0, true);
        return;
    }
    let dc = iface_of(inst);
    if let Some(f) = dc.notifyModelUpdates {
        f(dc_ref_of(inst));
    }
}

/// The samples access on for every source of `pairs` (not the one `--no-access` names).
unsafe fn enable_access(inst: Inst, pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)]) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    for (k, (src, _)) in pairs.iter().enumerate() {
        if k != NO_ACCESS.load(Ordering::SeqCst) {
            (dc.enableAudioSourceSamplesAccess
                .expect("enableAudioSourceSamplesAccess"))(dc_ref, *src, 1);
        }
    }
    let cancel = CANCEL_READ_PHASE.lock().unwrap().clone();
    if cancel.is_some() && cancel.as_deref() == Some(PHASE.lock().unwrap().as_str()) {
        std::thread::sleep(Duration::from_millis(100));
        for (k, (src, _)) in pairs.iter().enumerate() {
            if k != NO_ACCESS.load(Ordering::SeqCst) {
                (dc.enableAudioSourceSamplesAccess
                    .expect("enableAudioSourceSamplesAccess"))(dc_ref, *src, 0);
            }
        }
    }
}

/// The analysis request for every source of `pairs`.
unsafe fn request_only(inst: Inst, pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)]) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let types = [kARAContentTypeNotes as ARAContentType];
    for (src, _) in pairs {
        (dc.requestAudioSourceContentAnalysis
            .expect("requestAudioSourceContentAnalysis"))(dc_ref, *src, types.len(), types.as_ptr());
    }
}

/// The host pumps the model updates for `ms` ms.
unsafe fn pump_for(inst: Inst, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        pump(inst);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Samples access on and the analysis request for every source of `pairs` (no wait), in the
/// order and with the options the command line names (see `NO_REQUEST`, `REQUEST_ORDER`).
unsafe fn request(inst: Inst, pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)]) {
    if NO_REQUEST.load(Ordering::SeqCst) {
        enable_access(inst, pairs);
        return;
    }
    match REQUEST_ORDER.load(Ordering::SeqCst) {
        1 => {
            // the audio first; the request only after the plugin finished the analysis
            enable_access(inst, pairs);
            if wait_for(inst, pairs).is_ok() {
                request_only(inst, pairs);
                pump_for(inst, 1500);
            }
        }
        2 => {
            // the request first; the audio 300 ms later
            request_only(inst, pairs);
            pump_for(inst, 300);
            enable_access(inst, pairs);
        }
        _ => {
            // the old way: for each source the access, then the request at once
            let dc = iface_of(inst);
            let dc_ref = dc_ref_of(inst);
            let types = [kARAContentTypeNotes as ARAContentType];
            for (k, (src, _)) in pairs.iter().enumerate() {
                if k != NO_ACCESS.load(Ordering::SeqCst) {
                    (dc.enableAudioSourceSamplesAccess
                        .expect("enableAudioSourceSamplesAccess"))(dc_ref, *src, 1);
                }
                (dc.requestAudioSourceContentAnalysis
                    .expect("requestAudioSourceContentAnalysis"))(
                    dc_ref, *src, types.len(), types.as_ptr()
                );
            }
        }
    }
}

/// Wait until the analysis of every source of `pairs` is complete; the host pumps the model
/// updates while it waits and once more at the end.
unsafe fn wait_for(inst: Inst, pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)]) -> Result<(), String> {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let wait = WAIT_SECS.load(Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(wait);
    loop {
        let incomplete = pairs.iter().any(|(s, _)| {
            (dc.isAudioSourceContentAnalysisIncomplete
                .expect("isAudioSourceContentAnalysisIncomplete"))(
                dc_ref, *s, kARAContentTypeNotes as ARAContentType
            ) != 0
        });
        if !incomplete {
            pump(inst);
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("the analysis did not finish in {wait} s"));
        }
        pump(inst);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The notes of every source through the content readers, one JSON line per source.
unsafe fn print_notes(inst: Inst, state: &HostState, pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)]) {
    print_notes_at(inst, state, pairs, 0, None);
}

/// [`print_notes`] for the sources `base..` of the host state; a `phase` puts a label on
/// the rows (the modes with more than one round print the notes of a source more than once).
unsafe fn print_notes_at(
    inst: Inst,
    state: &HostState,
    pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)],
    base: usize,
    phase: Option<&str>,
) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let label = phase.map_or(String::new(), |p| format!("\"phase\":{p:?},"));
    for (k, (s, _)) in pairs.iter().enumerate() {
        let i = base + k;
        let reader = (dc
            .createAudioSourceContentReader
            .expect("createAudioSourceContentReader"))(
            dc_ref,
            *s,
            kARAContentTypeNotes as ARAContentType,
            std::ptr::null(),
        );
        let count = (dc.getContentReaderEventCount.expect("getContentReaderEventCount"))(dc_ref, reader);
        let mut notes = Vec::new();
        for e in 0..count {
            let p = (dc.getContentReaderDataForEvent.expect("getContentReaderDataForEvent"))(dc_ref, reader, e)
                as *const ARAContentNote;
            if p.is_null() {
                continue;
            }
            let n = &*p;
            notes.push([n.startPosition, f64::from(n.volume)]);
        }
        (dc.destroyContentReader.expect("destroyContentReader"))(dc_ref, reader);
        let src = &state.sources[i];
        let exact: Vec<f64> = notes
            .iter()
            .map(|[pos, _]| (pos * f64::from(src.rate)).round())
            .collect();
        println!(
            "{{\"event\":\"host_notes\",{label}\"name\":{:?},\"rate\":{},\"count\":{},\"samples\":{:?}}}",
            src.name.to_string_lossy(),
            src.rate,
            notes.len(),
            exact
        );
    }
}

/// The regions spec callback and the mode step of the shared document builder.
type RegionsOf<'a> = &'a dyn Fn(&HostState, usize) -> Vec<(f64, f64, f64)>;
type ModeStep<'a> = &'a dyn Fn(Inst, &HostState, &[(ARAAudioSourceRef, ARAAudioModificationRef)]) -> Result<(), String>;

/// Build the document of `files` and run `step` on it; every mode shares this.
fn with_document(
    bundle: &str,
    files: &[String],
    regions_of: RegionsOf<'_>,
    loaded: Vec<u8>,
    step: ModeStep<'_>,
) -> Result<(), String> {
    let state = Box::into_raw(Box::new(HostState {
        sources: Vec::new(),
        writers: Vec::new(),
        loaded,
        regions: Vec::new(),
        ..Default::default()
    }));
    unsafe {
        let loaded = load(bundle)?;
        let inst = make_controller(&loaded, state)?;
        let dc = iface_of(inst);
        let dc_ref = dc_ref_of(inst);
        // the ARA rule: the optional interface members may be None, the host checks
        if let Some(f) = dc.beginEditing {
            f(dc_ref);
        }
        let pairs = add_sources(inst, state, files)?;
        for (i, (_, modification)) in pairs.iter().enumerate() {
            let specs = regions_of(&*state, i);
            add_regions(inst, state, i, *modification, &specs);
        }
        if let Some(f) = dc.endEditing {
            f(dc_ref);
        }
        let result = step(inst, &*state, &pairs);
        (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref);
        result
    }
}

/// The CLAP plugin instance of the bundle: create + init. The modes that need the
/// companion-API instance (blocks, tables) share this.
unsafe fn clap_plugin_of(loaded: &Loaded) -> Result<*const clap_plugin, String> {
    let entry = loaded.entry;
    let factory_id = CString::new(CLAP_PLUGIN_FACTORY_ID.to_bytes()).unwrap();
    let clap_factory =
        ((*entry).get_factory.expect("entry.get_factory"))(factory_id.as_ptr()) as *const clap_plugin_factory;
    if clap_factory.is_null() {
        return Err("no CLAP plugin factory".into());
    }
    let id = CString::new(&PLUGIN_CLAP_ID[..PLUGIN_CLAP_ID.len() - 1]).unwrap();
    let host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: std::ptr::null_mut(),
        name: cs!("ara-host"),
        vendor: cs!("Cherry Blossom Valley"),
        url: cs!("https://github.com/Cherry-Blossom-Valley/drumspike"),
        version: cs!("0.1.0"),
        get_extension: None,
        request_restart: None,
        request_process: None,
        request_callback: None,
    };
    let plugin = ((*clap_factory).create_plugin.expect("create_plugin"))(clap_factory, &host, id.as_ptr());
    if plugin.is_null() {
        return Err("create_plugin returned null".into());
    }
    if !((*plugin).init.expect("init"))(plugin) {
        return Err("plugin init refused".into());
    }
    Ok(plugin)
}

/// `version`: the version text of the ARA factory and of the CLAP plugin descriptor, one JSON line
/// (the check compares both with the version of the crate and the bundle files).
fn run_version(bundle: &str) -> i32 {
    unsafe {
        let loaded = match load(bundle) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let text = |p: *const c_char| {
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        let ara = text(factory().version);
        let factory_id = CString::new(CLAP_PLUGIN_FACTORY_ID.to_bytes()).unwrap();
        let clap_factory = ((*loaded.entry).get_factory.expect("entry.get_factory"))(factory_id.as_ptr())
            as *const clap_plugin_factory;
        if clap_factory.is_null() {
            eprintln!("no CLAP plugin factory");
            return 2;
        }
        let desc = ((*clap_factory).get_plugin_descriptor.expect("get_plugin_descriptor"))(clap_factory, 0);
        if desc.is_null() {
            eprintln!("no plugin descriptor");
            return 2;
        }
        let clap = text((*desc).version);
        println!("{{\"event\":\"version\",\"ara_factory\":{ara:?},\"clap_descriptor\":{clap:?}}}");
    }
    0
}

/// `tables`: walk every ARA interface table the plugin exposes, up to the structSize it
/// declares, and fail on an empty slot or on 0 slots checked (the gate line for the
/// empty-slot class: ARA hosts call the slots inside the declared size unchecked). The
/// factory comes from the ARA factory extension, the document controller interface from
/// the instance the host holds, and the role tables from the plugin extension bound for
/// all three roles — an assigned role with a null interface is a failure on its own.
fn run_tables(bundle: &str) -> i32 {
    let state = Box::into_raw(Box::new(HostState {
        sources: Vec::new(),
        writers: Vec::new(),
        loaded: Vec::new(),
        regions: Vec::new(),
        ..Default::default()
    }));
    unsafe {
        let loaded = match load(bundle) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let inst = match make_controller(&loaded, state) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let mut slots = 0usize;
        let mut tables: Vec<(String, usize)> = Vec::new();

        // 1. the ARA factory (its three function pointers)
        let f = factory();
        let f_declared = std::ptr::addr_of!(f.structSize).read_unaligned();
        let n = match walk_table(
            "ARAFactory",
            f as *const ARAFactory as *const c_void,
            f_declared,
            FACTORY_SLOTS,
        ) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        slots += n;
        tables.push(("ARAFactory".into(), n));

        // 2. the document controller interface, out of the instance the host holds.
        //    Under DS_ARA_TABLES_FAULT the plugin serves a table with one emptied slot:
        //    the walk must refuse it (the proof that this check can fail).
        let fault = std::env::var("DS_ARA_TABLES_FAULT").as_deref() == Ok("1");
        let dc_ptr = iface_of(inst) as *const ARADocumentControllerInterface;
        let dc_declared = std::ptr::addr_of!((*dc_ptr).structSize).read_unaligned();
        let walked_dc = walk_table("document controller", dc_ptr as *const c_void, dc_declared, DC_SLOTS);
        if fault {
            match walked_dc {
                Ok(_) => {
                    eprintln!("tables-fault: the walk passed despite the emptied slot");
                    return 2;
                }
                Err(e) => {
                    println!("{{\"event\":\"tables-fault\",\"detected\":true,\"error\":{:?}}}", e);
                    return 0;
                }
            }
        }
        let n = match walked_dc {
            Ok(n) => n,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        slots += n;
        tables.push(("documentController".into(), n));
        let dc_ref = dc_ref_of(inst);

        // 3. the plug-in extension: bind all three roles, the tables it returns must be
        //    complete (an assigned role with a null interface is a failure on its own)
        let plugin = match clap_plugin_of(&loaded) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let ext_id = CString::new(&ARA_PLUGIN_EXT_ID[..ARA_PLUGIN_EXT_ID.len() - 1]).unwrap();
        let ext = ((*plugin).get_extension.expect("get_extension"))(plugin, ext_id.as_ptr());
        if ext.is_null() {
            eprintln!("the plugin exposes no ARA plugin extension");
            return 2;
        }
        let aext = ext as *const drumspike_ara::clap_ara_plugin_extension;
        let bind = (*aext)
            .bind_to_document_controller
            .expect("bind_to_document_controller");
        let roles: ARAPlugInInstanceRoleFlags =
            (kARAPlaybackRendererRole | kARAEditorRendererRole | kARAEditorViewRole) as ARAPlugInInstanceRoleFlags;
        let pext = bind(plugin, dc_ref, roles, roles);
        if pext.is_null() {
            eprintln!("bind_to_document_controller returned null");
            return 2;
        }
        for (label, iface, slot_list) in [
            (
                "playbackRenderer",
                std::ptr::addr_of!((*pext).playbackRendererInterface).read_unaligned() as *const c_void,
                PR_SLOTS,
            ),
            (
                "editorRenderer",
                std::ptr::addr_of!((*pext).editorRendererInterface).read_unaligned() as *const c_void,
                ER_SLOTS,
            ),
            (
                "editorView",
                std::ptr::addr_of!((*pext).editorViewInterface).read_unaligned() as *const c_void,
                EV_SLOTS,
            ),
        ] {
            if iface.is_null() {
                eprintln!("the plugin bound no {label} interface for the assigned role");
                return 2;
            }
            // structSize is the first member of every ARA table (an ARASize)
            let declared = (iface as *const ARASize).read_unaligned();
            let n = match walk_table(label, iface, declared, slot_list) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("{e}");
                    return 2;
                }
            };
            slots += n;
            tables.push((label.into(), n));
        }
        ((*plugin).destroy.expect("destroy"))(plugin);
        ((*loaded.entry).deinit.expect("deinit"))();
        ((iface_of(inst).destroyDocumentController).expect("destroyDocumentController"))(dc_ref);
        if slots == 0 {
            eprintln!("tables: no slot was inside any declared structSize");
            return 2;
        }
        let list: Vec<String> = tables.iter().map(|(t, n)| format!("\"{t}\":{n}")).collect();
        println!(
            "{{\"event\":\"tables\",\"slots\":{slots},\"tables\":{{{}}}}}",
            list.join(",")
        );
        0
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("busy-user") {
        // #670: the helper of the busy-user gate mode (it takes no bundle)
        std::process::exit(editor_mode::busy_user(&args[1..]));
    }
    let Some(bundle) = args.first() else {
        eprintln!("usage: ara-host <bundle> session|regions|store|restore|blocks [...]");
        std::process::exit(64);
    };
    let mode = args.get(1).cloned().unwrap_or_default();
    let rest: Vec<String> = args[2.min(args.len())..].to_vec();
    NO_REGIONS.store(rest.iter().any(|a| a == "--no-regions"), Ordering::SeqCst);
    MUSICAL.store(
        match args_value(&rest, "--musical").as_deref() {
            Some("tempo") => 1,
            Some("no-tempo") => 2,
            _ => 0,
        },
        Ordering::SeqCst,
    );
    QUARTER_OFFSET_ON.store(rest.iter().any(|a| a == "--quarter-offset"), Ordering::SeqCst);
    NO_PERSISTENT_ID.store(rest.iter().any(|a| a == "--no-persistent-id"), Ordering::SeqCst);
    *NAMES.lock().unwrap() = args_list(&rest, "--names");
    *PIDS.lock().unwrap() = args_list(&rest, "--pids");
    *SEQ_NAMES.lock().unwrap() = args_list(&rest, "--seq-names");
    *SEQ_OF.lock().unwrap() = args_list(&rest, "--seq-of")
        .iter()
        .filter_map(|v| v.parse().ok())
        .collect();
    *REGION_NAMES.lock().unwrap() = args_list(&rest, "--region-names");
    *SEQ_ORDER.lock().unwrap() = args_list(&rest, "--seq-order")
        .iter()
        .filter_map(|v| v.parse().ok())
        .collect();
    *SEQ_COLOURS.lock().unwrap() = args_list(&rest, "--seq-colours")
        .iter()
        .map(|v| parse_colour(v))
        .collect();
    *RENAMES_AFTER_RESTORE.lock().unwrap() = args_list(&rest, "--rename-seq")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(j, n)| Some((j.parse().ok()?, n.to_string())))
        })
        .collect();
    LINGER_MS.store(
        args_value(&rest, "--linger-ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        Ordering::SeqCst,
    );
    if let Some(k) = args_value(&rest, "--no-access").and_then(|v| v.parse::<usize>().ok()) {
        NO_ACCESS.store(k, Ordering::SeqCst);
    }
    NO_REQUEST.store(rest.iter().any(|a| a == "--no-request"), Ordering::SeqCst);
    NO_MODEL_UPDATES.store(rest.iter().any(|a| a == "--no-model-updates"), Ordering::SeqCst);
    match args_value(&rest, "--request-order").as_deref() {
        Some("read-first") => REQUEST_ORDER.store(1, Ordering::SeqCst),
        Some("request-first") => REQUEST_ORDER.store(2, Ordering::SeqCst),
        _ => {}
    }
    if let Some(v) = args_value(&rest, "--cancel-read") {
        *CANCEL_READ_PHASE.lock().unwrap() = Some(v);
    }
    if let Some(v) = args_value(&rest, "--slow-read") {
        if let Some((k, ms)) = v
            .split_once(':')
            .and_then(|(k, ms)| Some((k.parse().ok()?, ms.parse().ok()?)))
        {
            *SLOW_READ.lock().unwrap() = Some((k, ms));
        }
    }
    if let Some((k, n)) = args_value(&rest, "--fail-reads").and_then(|v| {
        v.split_once(':')
            .and_then(|(k, n)| Some((k.parse().ok()?, n.parse().ok()?)))
    }) {
        *FAIL_READS.lock().unwrap() = Some((k, n));
    }
    if let Some(r) = args_value(&rest, "--regions-all").and_then(|v| parse_region(&v).ok()) {
        *REGIONS_ALL.lock().unwrap() = Some(r);
        *REGIONS_STEP.lock().unwrap() = args_value(&rest, "--regions-step")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
    }
    if let Some(w) = args_value(&rest, "--wait").and_then(|v| v.parse::<u64>().ok()) {
        WAIT_SECS.store(w, Ordering::SeqCst);
    }
    WAIT_EDIT.store(rest.iter().any(|a| a == "--wait-edit"), Ordering::SeqCst);
    let mut files = args_list(&rest, "--files");
    if files.is_empty() {
        files = args_value(&rest, "--file").into_iter().collect();
    }
    let rc = match mode.as_str() {
        "session" => run_session(bundle, &files),
        "regions" => run_regions(bundle, &files, &rest),
        "store" => run_store(bundle, &files, args_value(&rest, "--archive"), false),
        // #662: the older document calls (Reaper 7): storeDocumentToArchive; begin, objects, endRestoringDocumentFromArchive
        "store-old" => run_store(bundle, &files, args_value(&rest, "--archive"), true),
        "restore-old" => run_restore_old(
            bundle,
            &files,
            args_value(&rest, "--archive"),
            rest.iter().any(|a| a == "--read-first"),
        ),
        "restore" => run_restore(
            bundle,
            &files,
            args_value(&rest, "--archive"),
            rest.iter().any(|a| a == "--enable-access"),
            args_value(&rest, "--reread").and_then(|v| v.parse().ok()),
            args_value(&rest, "--store-in-window"),
            rest.iter().any(|a| a == "--read-first"),
        ),
        "restore-readd" => run_restore_readd(bundle, &files, &rest),
        "blocks" => run_blocks(bundle, &files, &rest),
        "render" => run_render(bundle, &files, &rest),
        "tables" => run_tables(bundle),
        "version" => run_version(bundle),
        "state" => run_state(bundle),
        "note-ports" => run_note_ports(bundle),
        "ports" => run_ports(bundle),
        "grow" => run_grow(bundle, &files, &rest),
        "clone-mod" => run_clone_mod(bundle, &files, &rest),
        "split" => run_split(bundle, &files),
        "alias" => run_alias(bundle, &files),
        "alias-move" => run_alias_move(bundle, &files),
        "resize" => run_resize(bundle, &files),
        "stretch" => run_stretch(bundle, &files, &rest),
        "close-busy" => run_close_busy(bundle, &files, &rest),
        "restore2" => run_restore2(bundle, &files, &rest),
        "restore-busy" => run_restore_busy(bundle, &files, &rest),
        "restore-live" => run_restore_live(bundle, &files, &rest),
        "restore-during" => run_restore_during(bundle, &files, &rest),
        "restore-order" => run_restore_order(bundle, &files, &rest),
        "edit-notice" => run_edit_notice(bundle, &files, &rest),
        "store-early" => run_store_early(bundle, &files, &rest),
        "editor" => match args_value(&rest, "--twin") {
            // M1b12: a second copy of the plugin in the same process (the first stays loaded)
            Some(second) => {
                KEEP_LOADED.store(true, Ordering::SeqCst);
                let first = editor_mode::run(bundle, &files, &rest);
                if let Some(out) = args_value(&rest, "--twin-out") {
                    std::env::set_var("DS_ARA_OUT", out);
                }
                if let Some(cache) = args_value(&rest, "--twin-cache") {
                    std::env::set_var("DS_ARA_CACHE", cache);
                }
                let second = editor_mode::run(&second, &files, &rest);
                println!("{{\"event\":\"twin_run\",\"first\":{first},\"second\":{second}}}");
                if first == 0 && second == 0 {
                    0
                } else {
                    2
                }
            }
            None => editor_mode::run(bundle, &files, &rest),
        },
        "docs" => run_docs(bundle, &files, &args_list(&rest, "--files2")),
        other => {
            eprintln!("unknown mode {other:?}");
            64
        }
    };
    std::process::exit(rc);
}

/// The full-length region layout (the ARA test host's: the regions sit back to back).
fn full_regions(state: &HostState, i: usize) -> Vec<(f64, f64, f64)> {
    if let Some(all) = *REGIONS_ALL.lock().unwrap() {
        return vec![(all.0, all.1, all.2 + *REGIONS_STEP.lock().unwrap() * i as f64)];
    }
    let mut position = 0.0;
    for s in state.sources.iter().take(i) {
        position += s.channels.first().map_or(0.0, |c| c.len() as f64) / f64::from(s.rate);
    }
    let duration = state.sources[i].channels.first().map_or(0.0, |c| c.len() as f64) / f64::from(state.sources[i].rate);
    vec![(0.0, duration, position)]
}

/// `session`: whole files, one full-length region per source.
fn run_session(bundle: &str, files: &[String]) -> i32 {
    if files.is_empty() {
        eprintln!("session: no --files");
        return 64;
    }
    let rc = with_document(bundle, files, &full_regions, Vec::new(), &|inst, state, pairs| {
        unsafe {
            analyse(inst, pairs)?;
        }
        unsafe {
            print_notes(inst, state, pairs);
        }
        Ok(())
    });
    match rc {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `regions`: one file, the regions of the CLI specs. `--update-region <i>:<a>,<d>,<p>`
/// rewrites the properties of the i-th created region (the ARA update call lands on that
/// region, not on the first of the source) and `--destroy-region <i>` destroys it.
fn run_regions(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    if files.len() != 1 {
        eprintln!("regions: exactly one --file");
        return 64;
    }
    let mut specs = Vec::new();
    for spec in args_list(rest, "--region") {
        match parse_region(&spec) {
            Ok(r) => specs.push(r),
            Err(e) => {
                eprintln!("{e}");
                return 64;
            }
        }
    }
    if specs.is_empty() {
        eprintln!("regions: no --region");
        return 64;
    }
    let mut updates: Vec<(usize, (f64, f64, f64))> = Vec::new();
    for spec in args_list(rest, "--update-region") {
        let Some((idx, region)) = spec.split_once(':') else {
            eprintln!("bad --update-region {spec:?}: want <index>:<start>,<length>,<playback>");
            return 64;
        };
        let Ok(i) = idx.parse::<usize>() else {
            eprintln!("bad --update-region index {idx:?}");
            return 64;
        };
        match parse_region(region) {
            Ok(r) => updates.push((i, r)),
            Err(e) => {
                eprintln!("{e}");
                return 64;
            }
        }
    }
    for spec in args_list(rest, "--stretch") {
        let parsed = spec
            .split_once(':')
            .and_then(|(i, l)| Some((i.parse::<usize>().ok()?, l.parse::<f64>().ok()?)));
        let Some(entry) = parsed else {
            eprintln!("bad --stretch {spec:?}: want <index>:<seconds in the song>");
            return 64;
        };
        PLAY_LENS.lock().unwrap().push(entry);
    }
    // #852: `--read-range <start>,<duration> ..` (song time): one more read of every region for each time range
    let mut read_ranges: Vec<(f64, f64)> = Vec::new();
    for v in args_list(rest, "--read-range") {
        let parsed = v
            .split_once(',')
            .and_then(|(a, d)| Some((a.parse::<f64>().ok()?, d.parse::<f64>().ok()?)));
        let Some(r) = parsed else {
            eprintln!("bad --read-range {v:?}: want <start>,<duration>");
            return 64;
        };
        read_ranges.push(r);
    }
    let mut destroys: Vec<usize> = Vec::new();
    for spec in args_list(rest, "--destroy-region") {
        match spec.parse::<usize>() {
            Ok(i) => destroys.push(i),
            Err(_) => {
                eprintln!("bad --destroy-region {spec:?}");
                return 64;
            }
        }
    }
    let regions_of = |_state: &HostState, i: usize| if i == 0 { specs.clone() } else { Vec::new() };
    // `--update-after`: the analysis first, then the updates, then the host waits (pumping the
    // model updates) for the plugin to analyse again
    let after = rest.iter().any(|a| a == "--update-after");
    let pump_ms = args_value(rest, "--pump-ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(3000);
    let rc = with_document(bundle, files, &regions_of, Vec::new(), &|inst, state, pairs| {
        unsafe {
            if after {
                analyse(inst, pairs)?;
                print_notes_at(inst, state, pairs, 0, Some("before-update"));
            }
            // the ARA update and destroy calls on the created regions, by index
            let dc = iface_of(inst);
            let dc_ref = dc_ref_of(inst);
            for (i, (a, d, p)) in &updates {
                let Some(r) = state.regions.get(*i) else {
                    return Err(format!("--update-region {i}: no region with that index"));
                };
                let props = playback_props_for(state, *i, *a, *d, *p);
                (dc.updatePlaybackRegionProperties
                    .expect("updatePlaybackRegionProperties"))(dc_ref, *r, &props);
            }
            for i in &destroys {
                let Some(r) = state.regions.get(*i) else {
                    return Err(format!("--destroy-region {i}: no region with that index"));
                };
                (dc.destroyPlaybackRegion.expect("destroyPlaybackRegion"))(dc_ref, *r);
            }
            if !updates.is_empty() || !destroys.is_empty() {
                println!(
                    "{{\"event\":\"regions_mutated\",\"regions\":{},\"updated\":{:?},\"destroyed\":{:?}}}",
                    state.regions.len(),
                    updates.iter().map(|(i, _)| i).collect::<Vec<_>>(),
                    destroys,
                );
            }
            if after {
                set_phase("update");
                let until = Instant::now() + Duration::from_millis(pump_ms);
                while Instant::now() < until {
                    pump(inst);
                    std::thread::sleep(Duration::from_millis(20));
                }
                pump(inst);
                print_notes_at(inst, state, pairs, 0, Some("after-update"));
                return Ok(());
            }
            analyse(inst, pairs)?;
        }
        unsafe {
            print_notes(inst, state, pairs);
            print_region_notes(inst, state, pairs, &read_ranges, &destroys);
            print_region_tempo(inst, state, pairs, &destroys);
        }
        Ok(())
    });
    match rc {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #852: the notes of one content reader as `[startPosition, volume]` in seconds.
unsafe fn read_notes(
    dc: &ARADocumentControllerInterface,
    dc_ref: ARADocumentControllerRef,
    reader: ARAContentReaderRef,
) -> Vec<f64> {
    let mut out = Vec::new();
    if reader.is_null() {
        return out;
    }
    let count = (dc.getContentReaderEventCount.expect("getContentReaderEventCount"))(dc_ref, reader);
    for e in 0..count {
        let p = (dc.getContentReaderDataForEvent.expect("getContentReaderDataForEvent"))(dc_ref, reader, e)
            as *const ARAContentNote;
        if !p.is_null() {
            out.push((*p).startPosition);
        }
    }
    (dc.destroyContentReader.expect("destroyContentReader"))(dc_ref, reader);
    out
}

/// #852: the notes of every region (song time) and of the modification of the first source through the content readers,
/// one `host_region_notes` row per read (`range` null: the whole region; `--read-range` adds one row per range and region)
/// and one `host_mod_notes` row. `positions` are seconds as the host read them.
unsafe fn print_region_notes(
    inst: Inst,
    state: &HostState,
    pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)],
    ranges: &[(f64, f64)],
    destroyed: &[usize],
) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let notes_type = kARAContentTypeNotes as ARAContentType;
    for (i, r) in state.regions.iter().enumerate() {
        // a region the run destroyed (--destroy-region) is gone in the plugin: its ref must not be used again
        if r.is_null() || destroyed.contains(&i) {
            continue;
        }
        let available = (dc
            .isPlaybackRegionContentAvailable
            .expect("isPlaybackRegionContentAvailable"))(dc_ref, *r, notes_type);
        let mut reads: Vec<Option<(f64, f64)>> = vec![None];
        reads.extend(ranges.iter().map(|r| Some(*r)));
        for rg in reads {
            let c_range = rg.map(|(start, duration)| ARAContentTimeRange { start, duration });
            let reader = (dc
                .createPlaybackRegionContentReader
                .expect("createPlaybackRegionContentReader"))(
                dc_ref,
                *r,
                notes_type,
                c_range
                    .as_ref()
                    .map_or(std::ptr::null(), |x| x as *const ARAContentTimeRange),
            );
            let positions = read_notes(dc, dc_ref, reader);
            println!(
                "{{\"event\":\"host_region_notes\",\"region\":{i},\"available\":{available},\"range\":{},\"count\":{},\"positions\":{:?}}}",
                rg.map_or("null".to_string(), |(a, d)| format!("[{a:?},{d:?}]")),
                positions.len(),
                positions
            );
        }
    }
    if let Some((_, m)) = pairs.first() {
        let available = (dc
            .isAudioModificationContentAvailable
            .expect("isAudioModificationContentAvailable"))(dc_ref, *m, notes_type);
        let reader =
            (dc.createAudioModificationContentReader
                .expect("createAudioModificationContentReader"))(dc_ref, *m, notes_type, std::ptr::null());
        let positions = read_notes(dc, dc_ref, reader);
        println!(
            "{{\"event\":\"host_mod_notes\",\"available\":{available},\"count\":{},\"positions\":{:?}}}",
            positions.len(),
            positions
        );
    }
    // #866: does each modification keep the sound of its source (the indicator of hosts such as Pro Tools)
    for (i, (_, m)) in pairs.iter().enumerate() {
        let keeps = (dc
            .isAudioModificationPreservingAudioSourceSignal
            .expect("isAudioModificationPreservingAudioSourceSignal"))(dc_ref, *m);
        println!("{{\"event\":\"host_mod_preserving\",\"modification\":{i},\"preserving\":{keeps}}}");
    }
}

/// #854: what a content reader of the tempo gave, as `(tempo entries [time, quarter], bar signatures [numerator, denominator,
/// quarter])`. `what`: 0 a playback region, 1 an audio modification, 2 an audio source; the call is the one of the type.
unsafe fn read_tempo(
    dc: &ARADocumentControllerInterface,
    dc_ref: ARADocumentControllerRef,
    what: u8,
    target: *mut std::ffi::c_void,
) -> (i32, i32, Vec<[f64; 2]>, Vec<[f64; 3]>) {
    let tempo_type = kARAContentTypeTempoEntries as ARAContentType;
    let bars_type = kARAContentTypeBarSignatures as ARAContentType;
    let available = |t: ARAContentType| -> i32 {
        match what {
            0 => (dc
                .isPlaybackRegionContentAvailable
                .expect("isPlaybackRegionContentAvailable"))(dc_ref, target as ARAPlaybackRegionRef, t),
            1 => (dc
                .isAudioModificationContentAvailable
                .expect("isAudioModificationContentAvailable"))(
                dc_ref, target as ARAAudioModificationRef, t
            ),
            _ => (dc.isAudioSourceContentAvailable.expect("isAudioSourceContentAvailable"))(
                dc_ref,
                target as ARAAudioSourceRef,
                t,
            ),
        }
    };
    let create = |t: ARAContentType| -> ARAContentReaderRef {
        match what {
            0 => (dc
                .createPlaybackRegionContentReader
                .expect("createPlaybackRegionContentReader"))(
                dc_ref,
                target as ARAPlaybackRegionRef,
                t,
                std::ptr::null(),
            ),
            1 => (dc
                .createAudioModificationContentReader
                .expect("createAudioModificationContentReader"))(
                dc_ref,
                target as ARAAudioModificationRef,
                t,
                std::ptr::null(),
            ),
            _ => (dc
                .createAudioSourceContentReader
                .expect("createAudioSourceContentReader"))(
                dc_ref, target as ARAAudioSourceRef, t, std::ptr::null()
            ),
        }
    };
    let events = |reader: ARAContentReaderRef| -> Vec<*const std::ffi::c_void> {
        if reader.is_null() {
            return Vec::new();
        }
        let n = (dc.getContentReaderEventCount.expect("getContentReaderEventCount"))(dc_ref, reader);
        (0..n)
            .map(|e| (dc.getContentReaderDataForEvent.expect("getContentReaderDataForEvent"))(dc_ref, reader, e))
            .collect()
    };
    let (avail_t, avail_b) = (available(tempo_type), available(bars_type));
    let reader = create(tempo_type);
    let tempi: Vec<[f64; 2]> = events(reader)
        .into_iter()
        .filter(|p| !p.is_null())
        .map(|p| {
            let e = &*(p as *const ARAContentTempoEntry);
            [e.timePosition, e.quarterPosition]
        })
        .collect();
    if !reader.is_null() {
        (dc.destroyContentReader.expect("destroyContentReader"))(dc_ref, reader);
    }
    let reader = create(bars_type);
    let bars: Vec<[f64; 3]> = events(reader)
        .into_iter()
        .filter(|p| !p.is_null())
        .map(|p| {
            let e = &*(p as *const ARAContentBarSignature);
            [f64::from(e.numerator), f64::from(e.denominator), e.position]
        })
        .collect();
    if !reader.is_null() {
        (dc.destroyContentReader.expect("destroyContentReader"))(dc_ref, reader);
    }
    (avail_t, avail_b, tempi, bars)
}

/// #854: one row per region (`host_region_tempo`), one for the modification of the first source (`host_mod_tempo`) and one for
/// the source (`host_source_tempo`): whether each of the two tempo types is available, the tempo entries `[time, quarter]` and
/// the bar signatures `[numerator, denominator, quarter]` as the host read them.
unsafe fn print_region_tempo(
    inst: Inst,
    state: &HostState,
    pairs: &[(ARAAudioSourceRef, ARAAudioModificationRef)],
    destroyed: &[usize],
) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let row = |event: &str, region: Option<usize>, r: (i32, i32, Vec<[f64; 2]>, Vec<[f64; 3]>)| {
        println!(
            "{{\"event\":{event:?},\"region\":{},\"available_tempo\":{},\"available_bars\":{},\"tempo\":{:?},\"bars\":{:?}}}",
            region.map_or("null".to_string(), |i| i.to_string()),
            r.0,
            r.1,
            r.2,
            r.3
        );
    };
    for (i, r) in state.regions.iter().enumerate() {
        if r.is_null() || destroyed.contains(&i) {
            continue;
        }
        row(
            "host_region_tempo",
            Some(i),
            read_tempo(dc, dc_ref, 0, *r as *mut std::ffi::c_void),
        );
    }
    if let Some((s, m)) = pairs.first() {
        row(
            "host_mod_tempo",
            None,
            read_tempo(dc, dc_ref, 1, *m as *mut std::ffi::c_void),
        );
        row(
            "host_source_tempo",
            None,
            read_tempo(dc, dc_ref, 2, *s as *mut std::ffi::c_void),
        );
    }
}

/// The unix time in nanoseconds (the phase markers of `docs`: the check compares them with
/// the modification times of the files).
fn unix_ns() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// One host document: its state, its controller instance and its sources.
struct HostDoc {
    state: *mut HostState,
    inst: Inst,
    pairs: Vec<(ARAAudioSourceRef, ARAAudioModificationRef)>,
}

impl HostDoc {
    unsafe fn new(loaded: &Loaded) -> Result<HostDoc, String> {
        HostDoc::with_archive(loaded, Vec::new())
    }

    /// A document whose host holds an archive (the restore reads it).
    unsafe fn with_archive(loaded: &Loaded, archive: Vec<u8>) -> Result<HostDoc, String> {
        let state = Box::into_raw(Box::new(HostState {
            sources: Vec::new(),
            writers: Vec::new(),
            loaded: archive,
            regions: Vec::new(),
            ..Default::default()
        }));
        let inst = make_controller(loaded, state)?;
        make_musical_context(inst, state);
        Ok(HostDoc {
            state,
            inst,
            pairs: Vec::new(),
        })
    }

    /// One batch: add the sources with one full-length region each (inside the edit
    /// cycle), then ask for the analysis and wait for it. Prints the notes of the batch
    /// through the content readers under `phase`.
    unsafe fn add_and_analyse(&mut self, files: &[String], phase: &str) -> Result<(), String> {
        let (pairs, base) = self.add_and_request(files, phase)?;
        wait_for(self.inst, &pairs)?;
        print_notes_at(self.inst, &*self.state, &pairs, base, Some(phase));
        self.pairs.extend(pairs);
        Ok(())
    }

    /// The sources are added and their analysis is requested; nothing is waited for.
    unsafe fn add_and_request(
        &mut self,
        files: &[String],
        phase: &str,
    ) -> Result<(Vec<(ARAAudioSourceRef, ARAAudioModificationRef)>, usize), String> {
        let (pairs, base) = self.add_only(files, phase)?;
        request(self.inst, &pairs);
        Ok((pairs, base))
    }

    /// The sources are added (one full-length region each); no request.
    unsafe fn add_only(
        &mut self,
        files: &[String],
        phase: &str,
    ) -> Result<(Vec<(ARAAudioSourceRef, ARAAudioModificationRef)>, usize), String> {
        set_phase(phase);
        let dc = iface_of(self.inst);
        let dc_ref = dc_ref_of(self.inst);
        let base = (*self.state).sources.len();
        if let Some(f) = dc.beginEditing {
            f(dc_ref);
        }
        let pairs = add_sources(self.inst, self.state, files)?;
        for (k, (_, modification)) in pairs.iter().enumerate() {
            if NO_REGIONS.load(Ordering::SeqCst) {
                // `--no-regions`: sources without playback regions are plain tracks
                (*self.state).regions.push(std::ptr::null_mut());
                (*self.state).region_meta.push(RegionMeta {
                    seq: None,
                    name: None,
                    times: (0.0, 0.0, 0.0),
                });
                continue;
            }
            add_regions(
                self.inst,
                self.state,
                base + k,
                *modification,
                &full_regions(&*self.state, base + k),
            );
        }
        if let Some(f) = dc.endEditing {
            f(dc_ref);
        }
        Ok((pairs, base))
    }

    /// Restore the archive the host holds; the notes are read right after.
    unsafe fn restore(&self) -> Result<(), String> {
        let dc = iface_of(self.inst);
        let ok = (dc.restoreObjectsFromArchive.expect("restoreObjectsFromArchive"))(
            dc_ref_of(self.inst),
            0 as ARAArchiveReaderHostRef,
            std::ptr::null(),
        );
        if ok == 0 {
            return Err("restoreObjectsFromArchive refused".into());
        }
        Ok(())
    }

    /// #686: restore the archive the host holds with a filter that names these archived sources (`doc_data`: the
    /// document data too).
    unsafe fn restore_filtered(&self, archive_ids: &[String], doc_data: bool) -> Result<(), String> {
        let dc = iface_of(self.inst);
        let ids: Vec<CString> = archive_ids.iter().map(|i| CString::new(i.as_str()).unwrap()).collect();
        let ptrs: Vec<*const c_char> = ids.iter().map(|c| c.as_ptr()).collect();
        let filter = ARARestoreObjectsFilter {
            structSize: std::mem::size_of::<ARARestoreObjectsFilter>(),
            documentData: ARABool::from(doc_data),
            audioSourceIDsCount: ptrs.len(),
            audioSourceArchiveIDs: if ptrs.is_empty() {
                std::ptr::null()
            } else {
                ptrs.as_ptr()
            },
            audioSourceCurrentIDs: std::ptr::null(),
            audioModificationIDsCount: 0,
            audioModificationArchiveIDs: std::ptr::null(),
            audioModificationCurrentIDs: std::ptr::null(),
        };
        let ok = (dc.restoreObjectsFromArchive.expect("restoreObjectsFromArchive"))(
            dc_ref_of(self.inst),
            0 as ARAArchiveReaderHostRef,
            &filter,
        );
        if ok == 0 {
            return Err("restoreObjectsFromArchive refused".into());
        }
        Ok(())
    }

    /// Store the archive of the document; the bytes the plugin wrote.
    unsafe fn store(&self) -> Result<Vec<u8>, String> {
        let dc = iface_of(self.inst);
        let ok = (dc.storeObjectsToArchive.expect("storeObjectsToArchive"))(
            dc_ref_of(self.inst),
            0 as ARAArchiveWriterHostRef,
            std::ptr::null(),
        );
        if ok == 0 {
            return Err("storeObjectsToArchive refused".into());
        }
        (*self.state)
            .writers
            .first()
            .cloned()
            .ok_or_else(|| "the plugin wrote no archive bytes".to_string())
    }

    /// The notes of every source of the document that was not destroyed.
    unsafe fn print_all_notes(&self, phase: &str, skip: Option<usize>) {
        for (i, pair) in self.pairs.iter().enumerate() {
            if Some(i) == skip {
                continue;
            }
            print_notes_at(self.inst, &*self.state, std::slice::from_ref(pair), i, Some(phase));
        }
    }

    /// The ARA destroy order for one source: samples access off, its playback region, its
    /// modification, then the source.
    unsafe fn destroy_source(&self, i: usize) -> Result<(), String> {
        let dc = iface_of(self.inst);
        let dc_ref = dc_ref_of(self.inst);
        let (src, modification) = *self
            .pairs
            .get(i)
            .ok_or_else(|| format!("--destroy {i}: no such source"))?;
        let st = &*self.state;
        let region = *st.regions.get(i).ok_or_else(|| format!("--destroy {i}: no region"))?;
        (dc.enableAudioSourceSamplesAccess
            .expect("enableAudioSourceSamplesAccess"))(dc_ref, src, 0);
        (dc.destroyPlaybackRegion.expect("destroyPlaybackRegion"))(dc_ref, region);
        (dc.destroyAudioModification.expect("destroyAudioModification"))(dc_ref, modification);
        (dc.destroyAudioSource.expect("destroyAudioSource"))(dc_ref, src);
        println!(
            "{{\"event\":\"host_destroyed\",\"index\":{i},\"name\":{:?}}}",
            st.sources[i].name.to_string_lossy()
        );
        Ok(())
    }

    unsafe fn close(&self) {
        let dc = iface_of(self.inst);
        (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref_of(self.inst));
    }
}

/// `grow`: the sources of one document arrive in batches (`--batch`, default all at once);
/// every batch is analysed and waited for before the next one. `--destroy I` destroys the
/// I-th source at the end.
/// #876: the notes of a playback region as `host_split_notes` (positions in seconds, song time).
unsafe fn print_split_notes(inst: Inst, which: &str, at: f64, at_sample: i64, region: ARAPlaybackRegionRef) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let reader = (dc
        .createPlaybackRegionContentReader
        .expect("createPlaybackRegionContentReader"))(
        dc_ref,
        region,
        kARAContentTypeNotes as ARAContentType,
        std::ptr::null(),
    );
    let positions = read_notes(dc, dc_ref, reader);
    println!(
        "{{\"event\":\"host_split_notes\",\"which\":{which:?},\"at\":{at:?},\"at_sample\":{at_sample},\"count\":{},\"positions\":{:?}}}",
        positions.len(),
        positions
    );
}

/// #880: `alias`, see the header. One edit cycle per step; the plugin counts in the calls themselves.
fn run_alias(bundle: &str, files: &[String]) -> i32 {
    if files.len() != 1 {
        eprintln!("alias: exactly one --file");
        return 64;
    }
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut doc = HostDoc::new(&loaded)?;
            doc.add_and_analyse(files, "source")?;
            pump_for(doc.inst, 300);
            let (a, d, _) = full_regions(&*doc.state, 0)[0];
            let (_, original) = *doc.pairs.first().ok_or("alias: no source")?;
            let dc = iface_of(doc.inst);
            let dc_ref = dc_ref_of(doc.inst);
            let step = |which: &str| {
                pump_for(doc.inst, 500);
                println!("{{\"event\":\"host_alias_step\",\"which\":{which:?}}}");
            };
            let first = (*doc.state).regions.len().checked_sub(1).ok_or("alias: no region")?;
            // two clips of the same range, then a third that overlaps both in part
            let edit = |f: &dyn Fn()| {
                if let Some(b) = dc.beginEditing {
                    b(dc_ref);
                }
                f();
                if let Some(e) = dc.endEditing {
                    e(dc_ref);
                }
            };
            let second = (*doc.state).regions.len();
            edit(&|| add_regions(doc.inst, doc.state, 0, original, &[(a, d, a + d + 1.0)]));
            step("same");
            let third = (*doc.state).regions.len();
            edit(&|| {
                add_regions(
                    doc.inst,
                    doc.state,
                    0,
                    original,
                    &[(a + d * 0.5, d * 0.5, a + 2.0 * d + 2.0)],
                )
            });
            step("partial");
            let destroy = |i: usize| {
                let r = (&(*doc.state).regions)[i];
                if !r.is_null() {
                    (dc.destroyPlaybackRegion.expect("destroyPlaybackRegion"))(dc_ref, r);
                }
            };
            edit(&|| destroy(third));
            edit(&|| destroy(second));
            step("back");
            edit(&|| destroy(first));
            step("none");
            // a split pair: the two parts meet at an edge, no overlap
            let at = a + d * 0.4;
            edit(&|| {
                add_regions(
                    doc.inst,
                    doc.state,
                    0,
                    original,
                    &[(a, at - a, a), (at, a + d - at, at)],
                )
            });
            step("split");
            // the split pair goes; two clips with a crossfade of 5 ms take its place: no sharing
            let n = (*doc.state).regions.len();
            edit(&|| {
                destroy(n - 2);
                destroy(n - 1);
            });
            let half = d * 0.5;
            edit(&|| {
                add_regions(
                    doc.inst,
                    doc.state,
                    0,
                    original,
                    &[(a, half, a), (a + half - 0.005, half + 0.005, a + half - 0.005)],
                )
            });
            step("crossfade");
            (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref);
            Ok(())
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #884: `alias-move`, see the header.
fn run_alias_move(bundle: &str, files: &[String]) -> i32 {
    if files.len() != 1 {
        eprintln!("alias-move: exactly one --file");
        return 64;
    }
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut doc = HostDoc::new(&loaded)?;
            doc.add_and_analyse(files, "source")?;
            pump_for(doc.inst, 300);
            let (a, d, _) = full_regions(&*doc.state, 0)[0];
            let (_, original) = *doc.pairs.first().ok_or("alias-move: no source")?;
            let dc = iface_of(doc.inst);
            let dc_ref = dc_ref_of(doc.inst);
            let step = |which: &str| println!("{{\"event\":\"host_alias_move_step\",\"which\":{which:?}}}");
            let len = d * 0.4;
            // two clips apart: the whole region becomes the first one, the second is new
            update_clip(doc.inst, doc.state, a, len, a, len)?;
            let second = (*doc.state).regions.len();
            if let Some(b) = dc.beginEditing {
                b(dc_ref);
            }
            add_regions(doc.inst, doc.state, 0, original, &[(a + d * 0.5, len, a + d * 0.5)]);
            if let Some(e) = dc.endEditing {
                e(dc_ref);
            }
            pump_for(doc.inst, 500);
            step("apart");
            // (name, start and length of the second clip as parts of the file)
            for (name, from, part) in [
                ("onto", 0.1, 0.4),
                ("under", 0.35, 0.15),
                ("back", 0.1, 0.4),
                ("away", 0.5, 0.4),
            ] {
                let (s, l) = (a + d * from, d * part);
                update_region(doc.inst, doc.state, second, s, l, s, l)?;
                step(name);
            }
            (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref);
            Ok(())
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #876: `split`, see the header.
fn run_split(bundle: &str, files: &[String]) -> i32 {
    if files.len() != 1 {
        eprintln!("split: exactly one --file");
        return 64;
    }
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut doc = HostDoc::new(&loaded)?;
            doc.add_and_analyse(files, "source")?;
            pump_for(doc.inst, 300);
            let (rate, _channels) = load_wav(&files[0])?;
            let rate = f64::from(rate);
            let (a, d, _) = full_regions(&*doc.state, 0)[0];
            let (_, original) = *doc.pairs.first().ok_or("split: no source")?;
            let dc = iface_of(doc.inst);
            let dc_ref = dc_ref_of(doc.inst);
            let whole = (*doc.state)
                .regions
                .first()
                .copied()
                .filter(|r| !r.is_null())
                .ok_or("split: no region")?;
            // the hits of the whole region
            let dc_r = (dc
                .createPlaybackRegionContentReader
                .expect("createPlaybackRegionContentReader"))(
                dc_ref,
                whole,
                kARAContentTypeNotes as ARAContentType,
                std::ptr::null(),
            );
            let hits = read_notes(dc, dc_ref, dc_r);
            if hits.len() < 4 {
                return Err(format!("split: only {} hit(s), want at least 4", hits.len()));
            }
            print_split_notes(doc.inst, "whole", 0.0, 0, whole);
            let sample_of = |t: f64| (t * rate).round() as i64;
            let splits = [
                ("between", (sample_of(hits[1]) + sample_of(hits[2])) / 2),
                ("hit", sample_of(hits[3])),
            ];
            let mut current = 0usize;
            for (name, at_sample) in splits {
                let at = at_sample as f64 / rate;
                // the whole region goes, two parts that meet at the split point take its place
                let old = (&(*doc.state).regions)[current];
                if let Some(f) = dc.beginEditing {
                    f(dc_ref);
                }
                (dc.destroyPlaybackRegion.expect("destroyPlaybackRegion"))(dc_ref, old);
                let first = (*doc.state).regions.len();
                add_regions(
                    doc.inst,
                    doc.state,
                    0,
                    original,
                    &[(a, at - a, a), (at, a + d - at, at)],
                );
                if let Some(f) = dc.endEditing {
                    f(dc_ref);
                }
                pump_for(doc.inst, 1500);
                for (k, part) in ["a", "b"].iter().enumerate() {
                    let regions = &(*doc.state).regions;
                    if let Some(r) = regions.get(first + k).copied().filter(|r| !r.is_null()) {
                        print_split_notes(doc.inst, &format!("{name}-{part}"), at, at_sample, r);
                    }
                }
                // the parts go, the whole region comes back
                if let Some(f) = dc.beginEditing {
                    f(dc_ref);
                }
                for k in 0..2 {
                    let r = (&(*doc.state).regions)[first + k];
                    if !r.is_null() {
                        (dc.destroyPlaybackRegion.expect("destroyPlaybackRegion"))(dc_ref, r);
                    }
                }
                current = (*doc.state).regions.len();
                add_regions(doc.inst, doc.state, 0, original, &[(a, d, 0.0)]);
                if let Some(f) = dc.endEditing {
                    f(dc_ref);
                }
                pump_for(doc.inst, 1500);
                let regions = &(*doc.state).regions;
                if let Some(r) = regions.get(current).copied().filter(|r| !r.is_null()) {
                    print_split_notes(doc.inst, &format!("whole-after-{name}"), at, at_sample, r);
                }
            }
            (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref);
            Ok(())
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #878: the notes of a playback region as `host_resize_notes` or `host_stretch_notes` (positions in seconds, song time).
unsafe fn print_clip_notes(
    inst: Inst,
    event: &str,
    which: &str,
    clip: (f64, f64, f64, f64),
    samples: (i64, i64),
    region: ARAPlaybackRegionRef,
) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let reader = (dc
        .createPlaybackRegionContentReader
        .expect("createPlaybackRegionContentReader"))(
        dc_ref,
        region,
        kARAContentTypeNotes as ARAContentType,
        std::ptr::null(),
    );
    let positions = read_notes(dc, dc_ref, reader);
    println!(
        "{{\"event\":{event:?},\"which\":{which:?},\"a\":{:?},\"d\":{:?},\"p\":{:?},\"play\":{:?},\"from_sample\":{},\"to_sample\":{},\"count\":{},\"positions\":{:?}}}",
        clip.0,
        clip.1,
        clip.2,
        clip.3,
        samples.0,
        samples.1,
        positions.len(),
        positions
    );
}

/// #878: region 0 gets the clip `(a, d, p)` and the song length `play` in place, see `update_region`.
unsafe fn update_clip(
    inst: Inst,
    state: *mut HostState,
    a: f64,
    d: f64,
    p: f64,
    play: f64,
) -> Result<ARAPlaybackRegionRef, String> {
    update_region(inst, state, 0, a, d, p, play)
}

/// Region `i` gets the clip `(a, d, p)` and the song length `play` in place (`updatePlaybackRegionProperties`, one edit cycle),
/// then the host pumps so that the plugin can settle.
unsafe fn update_region(
    inst: Inst,
    state: *mut HostState,
    i: usize,
    a: f64,
    d: f64,
    p: f64,
    play: f64,
) -> Result<ARAPlaybackRegionRef, String> {
    let st = &mut *state;
    let region = st.regions.get(i).copied().filter(|r| !r.is_null()).ok_or("no region")?;
    if let Some(meta) = st.region_meta.get_mut(i) {
        meta.times = (a, d, p);
    }
    {
        let mut lens = PLAY_LENS.lock().unwrap();
        lens.retain(|(j, _)| *j != i);
        lens.push((i, play));
    }
    let props = playback_props_for(&*state, i, a, d, p);
    let dc = iface_of(inst);
    if let Some(f) = dc.beginEditing {
        f(dc_ref_of(inst));
    }
    (dc.updatePlaybackRegionProperties
        .expect("updatePlaybackRegionProperties"))(dc_ref_of(inst), region, &props);
    if let Some(f) = dc.endEditing {
        f(dc_ref_of(inst));
    }
    pump_for(inst, 1500);
    Ok(region)
}

/// #878: the source analysed, the hits of the whole region and its clip `(a, d)`: the common start of `resize` and `stretch`.
unsafe fn clip_start(
    bundle: &str,
    files: &[String],
    mode: &str,
    event: &str,
) -> Result<(HostDoc, f64, f64, f64, Vec<f64>), String> {
    if files.len() != 1 {
        return Err(format!("{mode}: exactly one --file"));
    }
    let loaded = load(bundle)?;
    let mut doc = HostDoc::new(&loaded)?;
    doc.add_and_analyse(files, "source")?;
    pump_for(doc.inst, 300);
    let (rate, _channels) = load_wav(&files[0])?;
    let (a, d, _) = full_regions(&*doc.state, 0)[0];
    let whole = (*doc.state)
        .regions
        .first()
        .copied()
        .filter(|r| !r.is_null())
        .ok_or_else(|| format!("{mode}: no region"))?;
    let dc = iface_of(doc.inst);
    let dc_ref = dc_ref_of(doc.inst);
    let reader = (dc
        .createPlaybackRegionContentReader
        .expect("createPlaybackRegionContentReader"))(
        dc_ref,
        whole,
        kARAContentTypeNotes as ARAContentType,
        std::ptr::null(),
    );
    let hits = read_notes(dc, dc_ref, reader);
    if hits.len() < 5 {
        return Err(format!("{mode}: only {} hit(s), want at least 5", hits.len()));
    }
    print_clip_notes(
        doc.inst,
        event,
        "whole",
        (a, d, a, d),
        (0, (d * f64::from(rate)).round() as i64),
        whole,
    );
    Ok((doc, f64::from(rate), a, d, hits))
}

/// #878: `resize`, see the header.
fn run_resize(bundle: &str, files: &[String]) -> i32 {
    let result = (|| -> Result<(), String> {
        unsafe {
            let (doc, rate, a, d, hits) = clip_start(bundle, files, "resize", "host_resize_notes")?;
            let n = hits.len();
            let sample_of = |t: f64| (t * rate).round() as i64;
            let at = |s: i64| s as f64 / rate;
            let end = a + d;
            let end_sample = sample_of(end);
            let between = |i: usize| (sample_of(hits[i]) + sample_of(hits[i + 1])) / 2;
            // the song position follows the start, what stays plays where it played (the whole region sits at `a` in the song)
            let steps: [(&str, i64, i64); 3] = [
                ("start-hit", sample_of(hits[1]), end_sample),
                ("end-hit", sample_of(hits[1]), sample_of(hits[n - 2])),
                ("between", between(1), between(n - 3)),
            ];
            for (name, from, to) in steps {
                let (f, t) = (at(from), at(to));
                let region = update_clip(doc.inst, doc.state, f, t - f, f, t - f)?;
                print_clip_notes(
                    doc.inst,
                    "host_resize_notes",
                    name,
                    (f, t - f, f, t - f),
                    (from, to),
                    region,
                );
            }
            let region = update_clip(doc.inst, doc.state, a, d, a, d)?;
            print_clip_notes(
                doc.inst,
                "host_resize_notes",
                "whole-again",
                (a, d, a, d),
                (sample_of(a), end_sample),
                region,
            );
            let dc = iface_of(doc.inst);
            (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref_of(doc.inst));
            Ok(())
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #878: `stretch`, see the header.
fn run_stretch(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let ratios: Vec<f64> = match args_value(rest, "--ratio") {
        Some(v) => v.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
        None => vec![2.0, 0.5],
    };
    let result = (|| -> Result<(), String> {
        unsafe {
            let (doc, rate, a, d, hits) = clip_start(bundle, files, "stretch", "host_stretch_notes")?;
            let n = hits.len();
            let sample_of = |t: f64| (t * rate).round() as i64;
            let at = |s: i64| s as f64 / rate;
            let song = 3.0;
            for k in ratios {
                let region = update_clip(doc.inst, doc.state, a, d, song, d * k)?;
                print_clip_notes(
                    doc.inst,
                    "host_stretch_notes",
                    &format!("full-{k}"),
                    (a, d, song, d * k),
                    (0, sample_of(a + d)),
                    region,
                );
                let (from, to) = (sample_of(hits[1]), sample_of(hits[n - 2]));
                let (f, t) = (at(from), at(to));
                let region = update_clip(doc.inst, doc.state, f, t - f, song, (t - f) * k)?;
                print_clip_notes(
                    doc.inst,
                    "host_stretch_notes",
                    &format!("edge-{k}"),
                    (f, t - f, song, (t - f) * k),
                    (from, to),
                    region,
                );
            }
            let region = update_clip(doc.inst, doc.state, a, d, a, d)?;
            print_clip_notes(
                doc.inst,
                "host_stretch_notes",
                "whole-again",
                (a, d, a, d),
                (0, sample_of(a + d)),
                region,
            );
            let dc = iface_of(doc.inst);
            (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref_of(doc.inst));
            Ok(())
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #872: `clone-mod`, see the header. The notes of one reader of a modification or a playback region as `host_clone_notes`.
unsafe fn print_clone_notes(
    inst: Inst,
    which: &str,
    modification: Option<ARAAudioModificationRef>,
    region: Option<ARAPlaybackRegionRef>,
) {
    let dc = iface_of(inst);
    let dc_ref = dc_ref_of(inst);
    let notes_type = kARAContentTypeNotes as ARAContentType;
    let reader = if let Some(m) = modification {
        (dc.createAudioModificationContentReader
            .expect("createAudioModificationContentReader"))(dc_ref, m, notes_type, std::ptr::null())
    } else if let Some(r) = region {
        (dc.createPlaybackRegionContentReader
            .expect("createPlaybackRegionContentReader"))(dc_ref, r, notes_type, std::ptr::null())
    } else {
        std::ptr::null_mut()
    };
    let positions = read_notes(dc, dc_ref, reader);
    println!(
        "{{\"event\":\"host_clone_notes\",\"which\":{which:?},\"count\":{},\"positions\":{:?}}}",
        positions.len(),
        positions
    );
}

fn run_clone_mod(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    if files.len() != 1 {
        eprintln!("clone-mod: exactly one --file");
        return 64;
    }
    let at = args_value(rest, "--clone-at")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(20.0);
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut doc = HostDoc::new(&loaded)?;
            doc.add_and_analyse(files, "source")?;
            // the plugin edits the first track as the page does (the first hit deleted, the second moved, a hit added)
            let t0 = Instant::now();
            while (!report_has_row("hand_edit") || !report_has_row("page_sync"))
                && t0.elapsed() < Duration::from_secs(30)
            {
                pump_for(doc.inst, 50);
            }
            pump_for(doc.inst, 300);
            let (src, original) = *doc.pairs.first().ok_or("clone-mod: no source")?;
            let _ = src;
            let dc = iface_of(doc.inst);
            let dc_ref = dc_ref_of(doc.inst);
            let name = CString::new("ara-host-clone").unwrap();
            let pid = CString::new("ara-host-clone-0").unwrap();
            let props = ARAAudioModificationProperties {
                structSize: std::mem::size_of::<ARAAudioModificationProperties>(),
                name: name.as_ptr(),
                persistentID: pid.as_ptr(),
            };
            if let Some(f) = dc.beginEditing {
                f(dc_ref);
            }
            let clone = (dc.cloneAudioModification.expect("cloneAudioModification"))(
                dc_ref,
                original,
                1000 as ARAAudioModificationHostRef,
                &props,
            );
            if clone.is_null() {
                return Err("cloneAudioModification failed".into());
            }
            let (a, d, _) = full_regions(&*doc.state, 0)[0];
            let before = (*doc.state).regions.len();
            add_regions(doc.inst, doc.state, 0, clone, &[(a, d, at)]);
            if let Some(f) = dc.endEditing {
                f(dc_ref);
            }
            pump_for(doc.inst, 1500);
            print_clone_notes(doc.inst, "original", Some(original), None);
            print_clone_notes(doc.inst, "clone", Some(clone), None);
            let regions = &(*doc.state).regions;
            if let Some(r) = regions.first().copied().filter(|r| !r.is_null()) {
                print_clone_notes(doc.inst, "region0", None, Some(r));
            }
            if let Some(r) = regions.get(before).copied().filter(|r| !r.is_null()) {
                print_clone_notes(doc.inst, "region1", None, Some(r));
            }
            (dc.destroyDocumentController.expect("destroyDocumentController"))(dc_ref);
            Ok(())
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

fn run_grow(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    if files.is_empty() {
        eprintln!("grow: no --files");
        return 64;
    }
    let batch = args_value(rest, "--batch")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|b| *b > 0)
        .unwrap_or(files.len());
    let destroy = args_value(rest, "--destroy").and_then(|v| v.parse::<usize>().ok());
    let gap = args_value(rest, "--gap-ms").and_then(|v| v.parse::<u64>().ok());
    let pump_ms = args_value(rest, "--pump-ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut doc = HostDoc::new(&loaded)?;
            if let Some(gap) = gap {
                // the sources are requested one after the other with `gap` ms between them,
                // and waited for once at the end
                let mut all = Vec::new();
                for chunk in files.chunks(batch) {
                    let (pairs, _base) = doc.add_and_request(chunk, "burst")?;
                    all.extend(pairs);
                    std::thread::sleep(Duration::from_millis(gap));
                }
                wait_for(doc.inst, &all)?;
                doc.pairs.extend(all);
            } else {
                for (round, chunk) in files.chunks(batch).enumerate() {
                    doc.add_and_analyse(chunk, &format!("round-{}", round + 1))?;
                }
            }
            doc.print_all_notes("final", None);
            if let Some(v) = args_value(rest, "--update-content") {
                // M1b4: the host replaces the samples of source k (the same length and rate, other
                // content) and tells the plugin: updateAudioSourceContent, everything changed. The
                // samples access stays on. The host waits until the analysis is complete again.
                set_phase("update");
                let (k, path) = v
                    .split_once(':')
                    .and_then(|(k, p)| Some((k.parse::<usize>().ok()?, p.to_string())))
                    .ok_or_else(|| format!("--update-content {v}: want <k>:<wav>"))?;
                let (rate, channels) = load_wav(&path)?;
                let src = doc
                    .pairs
                    .get(k)
                    .ok_or_else(|| format!("--update-content {k}: no such source"))?
                    .0;
                {
                    let st = &mut *doc.state;
                    let hs = st
                        .sources
                        .get_mut(k)
                        .ok_or_else(|| format!("--update-content {k}: no source"))?;
                    hs.rate = rate;
                    hs.channels = channels;
                }
                let dc = iface_of(doc.inst);
                if let Some(n) = args_value(rest, "--update-fail-reads").and_then(|v| v.parse::<usize>().ok()) {
                    *FAIL_READS.lock().unwrap() = Some((k, n));
                }
                // `--update-add <wav>`: the samples access of the source is off while the host
                // updates the content; a new source is added and analysed (a round runs while the
                // new audio of source k is not read); then the access is turned on again
                let add = args_value(rest, "--update-add");
                let enable = dc
                    .enableAudioSourceSamplesAccess
                    .expect("enableAudioSourceSamplesAccess");
                if add.is_some() {
                    enable(dc_ref_of(doc.inst), src, 0);
                }
                let rounds_before = report_row_count("job");
                let with_add = add.is_some();
                (dc.updateAudioSourceContent.expect("updateAudioSourceContent"))(
                    dc_ref_of(doc.inst),
                    src,
                    std::ptr::null(),
                    kARAContentUpdateEverythingChanged as ARAContentUpdateFlags,
                );
                if rest.iter().any(|a| a == "--update-twice") {
                    // a second update at once, while the read of the first one runs (use `--slow-read`)
                    (dc.updateAudioSourceContent.expect("updateAudioSourceContent"))(
                        dc_ref_of(doc.inst),
                        src,
                        std::ptr::null(),
                        kARAContentUpdateEverythingChanged as ARAContentUpdateFlags,
                    );
                }
                if let Some(extra) = add {
                    doc.add_and_analyse(&[extra], "update-add")?;
                    set_phase("update");
                    enable(dc_ref_of(doc.inst), src, 1);
                }
                let pairs = doc.pairs.clone();
                if !with_add && rest.iter().any(|a| a == "--no-request") {
                    // #570: a host that never requests has no "incomplete" flag to wait for right after the update
                    // call (the plugin plans the new round a moment later, so a loaded machine let `wait_for` return
                    // before it). Wait for the event instead: the row of the new round in the report (false before the
                    // update above), bounded by `--wait`. No row in time is no error here: the check reads the rows.
                    let deadline = Instant::now() + Duration::from_secs(WAIT_SECS.load(Ordering::SeqCst));
                    while report_row_count("job") <= rounds_before && Instant::now() < deadline {
                        pump(doc.inst);
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                wait_for(doc.inst, &pairs)?;
                doc.print_all_notes("after-update", None);
            }
            if let Some(v) = args_value(rest, "--update-props") {
                // #868: the project rate changes. The host delivers the same audio resampled (a WAV at another rate or
                // length) and sends only `updateAudioSourceProperties` (new rate and count), with the samples access off
                // and inside an edit cycle, as the header demands. No content update follows: the plugin must see from
                // the properties alone that its analysis is for other samples. It prints the notes of every source
                // before (phase `final`) and after (phase `after-props`).
                set_phase("props");
                let (k, path) = v
                    .split_once(':')
                    .and_then(|(k, p)| Some((k.parse::<usize>().ok()?, p.to_string())))
                    .ok_or_else(|| format!("--update-props {v}: want <k>:<wav>"))?;
                let (rate, channels) = load_wav(&path)?;
                let src = doc
                    .pairs
                    .get(k)
                    .ok_or_else(|| format!("--update-props {k}: no such source"))?
                    .0;
                let (name, count) = {
                    let st = &mut *doc.state;
                    let hs = st
                        .sources
                        .get_mut(k)
                        .ok_or_else(|| format!("--update-props {k}: no source"))?;
                    hs.rate = rate;
                    hs.channels = channels;
                    (
                        hs.name.clone(),
                        hs.channels.first().map_or(0, |c| c.len() as ARASampleCount),
                    )
                };
                let pid = if NO_PERSISTENT_ID.load(Ordering::SeqCst) {
                    CString::default()
                } else if let Some(g) = PIDS.lock().unwrap().get(k).cloned() {
                    CString::new(g).unwrap()
                } else {
                    CString::new(format!("ara-host-source-{k}")).unwrap()
                };
                let channel_count = (&(*doc.state).sources)[k].channels.len() as ARAChannelCount;
                let props = ARAAudioSourceProperties {
                    structSize: std::mem::size_of::<ARAAudioSourceProperties>(),
                    name: name.as_ptr(),
                    persistentID: pid.as_ptr(),
                    sampleCount: count,
                    sampleRate: f64::from(rate),
                    channelCount: channel_count,
                    merits64BitSamples: 0,
                    channelArrangementDataType: kARAChannelArrangementUndefined as i32,
                    channelArrangement: std::ptr::null(),
                };
                let dc = iface_of(doc.inst);
                let enable = dc
                    .enableAudioSourceSamplesAccess
                    .expect("enableAudioSourceSamplesAccess");
                let rounds_before = report_row_count("job");
                enable(dc_ref_of(doc.inst), src, 0);
                if let Some(f) = dc.beginEditing {
                    f(dc_ref_of(doc.inst));
                }
                (dc.updateAudioSourceProperties.expect("updateAudioSourceProperties"))(
                    dc_ref_of(doc.inst),
                    src,
                    &props,
                );
                if let Some(f) = dc.endEditing {
                    f(dc_ref_of(doc.inst));
                }
                enable(dc_ref_of(doc.inst), src, 1);
                println!("{{\"event\":\"host_props_updated\",\"source\":{k},\"rate\":{rate},\"count\":{count}}}");
                // the host waits for the row of a new round (bounded by `--wait`); no row in time is no error here
                let deadline = Instant::now() + Duration::from_secs(WAIT_SECS.load(Ordering::SeqCst));
                while report_row_count("job") <= rounds_before && Instant::now() < deadline {
                    pump(doc.inst);
                    std::thread::sleep(Duration::from_millis(20));
                }
                let pairs = doc.pairs.clone();
                wait_for(doc.inst, &pairs)?;
                doc.print_all_notes("after-props", None);
            }
            if let Some(ms) = args_value(rest, "--linger-ms").and_then(|v| v.parse::<u64>().ok()) {
                // the host keeps running and pumping (the plugin's own retries happen now)
                set_phase("linger");
                pump_for(doc.inst, ms);
                doc.print_all_notes("after-linger", None);
            }
            if let Some(extra) = args_value(rest, "--add-late") {
                // a source is added after everything else (a round runs over the document), and the
                // host waits until every source is complete
                doc.add_and_analyse(&[extra], "late-add")?;
                let pairs = doc.pairs.clone();
                wait_for(doc.inst, &pairs)?;
                doc.print_all_notes("after-late-add", None);
            }
            if rest.iter().any(|a| a == "--rerequest") {
                // the host asks again for sources that are complete (or whose analysis
                // failed): the plugin starts a round only when something changed
                set_phase("rerequest");
                let pairs = doc.pairs.clone();
                request(doc.inst, &pairs);
                let until = Instant::now() + Duration::from_millis(pump_ms.max(1500));
                while Instant::now() < until {
                    pump(doc.inst);
                    std::thread::sleep(Duration::from_millis(20));
                }
                wait_for(doc.inst, &pairs)?;
                doc.print_all_notes("after-rerequest", None);
            }
            if let Some(k) = args_value(rest, "--enable-late").and_then(|v| v.parse::<usize>().ok()) {
                // the samples access of a source that had none comes now, after the first round
                set_phase("late");
                let dc = iface_of(doc.inst);
                let src = doc
                    .pairs
                    .get(k)
                    .ok_or_else(|| format!("--enable-late {k}: no such source"))?
                    .0;
                (dc.enableAudioSourceSamplesAccess
                    .expect("enableAudioSourceSamplesAccess"))(dc_ref_of(doc.inst), src, 1);
                let until = Instant::now() + Duration::from_millis(pump_ms.max(3000));
                while Instant::now() < until {
                    pump(doc.inst);
                    std::thread::sleep(Duration::from_millis(20));
                }
                pump(doc.inst);
                doc.print_all_notes("after-late", None);
            }
            if let Some(i) = destroy {
                set_phase("destroy");
                doc.destroy_source(i)?;
                // the plugin analyses the tracks that are left again; the host pumps the
                // model updates while it waits for that
                let until = Instant::now() + Duration::from_millis(pump_ms);
                while Instant::now() < until {
                    pump(doc.inst);
                    std::thread::sleep(Duration::from_millis(20));
                }
                pump(doc.inst);
                doc.print_all_notes("after-destroy", Some(i));
            }
            doc.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `close-busy`: the sources are requested and the controller is destroyed while the
/// analysis runs (`--lead-ms` after the requests); prints the time of the destroy call and
/// leaves the process at once (the plugin's worker still holds what it needs).
fn run_close_busy(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    if files.is_empty() {
        eprintln!("close-busy: no --files");
        return 64;
    }
    let lead = args_value(rest, "--lead-ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1500);
    let after = args_value(rest, "--after-ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let deinit = rest.iter().any(|a| a == "--deinit");
    let wait_round = rest.iter().any(|a| a == "--wait-round");
    let result = (|| -> Result<f64, String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut doc = HostDoc::new(&loaded)?;
            let (_pairs, _base) = doc.add_and_request(files, "busy")?;
            if wait_round {
                // #969: on a loaded machine the round starts late; the lead counts from its start (bounded wait)
                let w = Instant::now();
                while !report_has_row("round_start") && w.elapsed() < Duration::from_secs(30) {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            std::thread::sleep(Duration::from_millis(lead));
            let t0 = Instant::now();
            let at = unix_ns();
            doc.close();
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("{{\"event\":\"host_close\",\"ms\":{ms:.1},\"unix_ns\":{at}}}");
            if deinit {
                // the host unloads the plugin library: the entry's deinit, right after the destroy
                let t1 = Instant::now();
                if let Some(f) = (*loaded.entry).deinit {
                    f();
                }
                println!(
                    "{{\"event\":\"host_deinit\",\"ms\":{:.1},\"unix_ns\":{}}}",
                    t1.elapsed().as_secs_f64() * 1000.0,
                    unix_ns()
                );
            }
            // the host stays alive: the plugin's worker keeps running in the process
            std::thread::sleep(Duration::from_millis(after));
            Ok(ms)
        }
    })();
    match result {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `restore2`: the same archive restored into two document controllers of one process.
fn run_restore2(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let Some(archive) = args_value(rest, "--archive").and_then(|a| std::fs::read(a).ok()) else {
        eprintln!("restore2: no readable --archive");
        return 64;
    };
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut docs = Vec::new();
            for label in ["doc-1", "doc-2"] {
                let mut d = HostDoc::with_archive(&loaded, archive.clone())?;
                let (pairs, base) = d.add_only(files, label)?;
                d.restore()?;
                print_notes_at(d.inst, &*d.state, &pairs, base, Some(label));
                d.pairs.extend(pairs);
                docs.push(d);
            }
            for d in &docs {
                d.close();
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `restore-readd` (#586): the archive is restored; before any audio is read the host destroys source `--readd <k>` and
/// adds the same file again in the same document (a track that goes and comes back). The samples access of the other
/// sources is turned on; the host waits for the analysis of the new source and 3 s more.
fn run_restore_readd(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(archive), Some(k)) = (
        args_value(rest, "--archive").and_then(|a| std::fs::read(a).ok()),
        args_value(rest, "--readd").and_then(|v| v.parse::<usize>().ok()),
    ) else {
        eprintln!("restore-readd: want --archive <readable> --readd <k>");
        return 64;
    };
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::with_archive(&loaded, archive)?;
            let (pairs, _base) = d.add_only(files, "restore")?;
            d.restore()?;
            d.pairs.extend(pairs);
            let file = files
                .get(k)
                .ok_or_else(|| format!("--readd {k}: no such file"))?
                .clone();
            d.destroy_source(k)?;
            d.add_and_analyse(std::slice::from_ref(&file), "readd")?;
            let others: Vec<_> = d
                .pairs
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != k)
                .map(|(_, p)| *p)
                .collect();
            enable_access(d.inst, &others);
            pump_for(d.inst, 3000);
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `restore-live` (#686): a document that already has live sources with the hand edits of a user gets a restore of an
/// older archive of other sources, with a filter (`--filter`) or without one. The archive of the document is stored
/// before (`--out-pre`) and after (`--out-post`) the restore, and the check compares the two.
fn run_restore_live(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(archive), Some(live), Some(pre), Some(post)) = (
        args_value(rest, "--archive").and_then(|a| std::fs::read(a).ok()),
        args_value(rest, "--live").and_then(|v| v.parse::<usize>().ok()),
        args_value(rest, "--out-pre"),
        args_value(rest, "--out-post"),
    ) else {
        eprintln!("restore-live: want --archive <readable> --live <n> --out-pre <file> --out-post <file>");
        return 64;
    };
    let filter = rest
        .iter()
        .any(|a| a == "--filter")
        .then(|| args_list(rest, "--filter"));
    let doc_data = rest.iter().any(|a| a == "--doc-data");
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::with_archive(&loaded, archive)?;
            let live = live.min(files.len());
            d.add_and_analyse(&files[..live], "live")?;
            // the plugin edits the first track as the page does and saves the project
            let t0 = Instant::now();
            // `--no-edit` (#693): the run has no hand edit to wait for
            while !rest.iter().any(|a| a == "--no-edit")
                && (!report_has_row("hand_edit") || !report_has_row("page_sync"))
                && t0.elapsed() < Duration::from_secs(30)
            {
                pump_for(d.inst, 50);
            }
            pump_for(d.inst, 300);
            let before = d.store()?;
            std::fs::write(&pre, &before).map_err(|e| format!("{pre}: {e}"))?;
            (*d.state).writers.clear();
            let rows = report_row_count("doc_restored");
            let (pairs, _base) = d.add_only(&files[live..], "late")?;
            match &filter {
                Some(ids) => d.restore_filtered(ids, doc_data)?,
                None => d.restore()?,
            }
            d.pairs.extend(pairs);
            let t1 = Instant::now();
            while report_row_count("doc_restored") <= rows && t1.elapsed() < Duration::from_secs(30) {
                pump_for(d.inst, 50);
            }
            pump_for(d.inst, 500);
            let after = d.store()?;
            std::fs::write(&post, &after).map_err(|e| format!("{post}: {e}"))?;
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `restore-during` (#693): the first round of the document runs when the restore is called.
fn run_restore_during(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(archive), Some(post)) = (
        args_value(rest, "--archive").and_then(|a| std::fs::read(a).ok()),
        args_value(rest, "--out-post"),
    ) else {
        eprintln!("restore-during: want --archive <readable> --out-post <file>");
        return 64;
    };
    let filter = rest
        .iter()
        .any(|a| a == "--filter")
        .then(|| args_list(rest, "--filter"));
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::with_archive(&loaded, archive)?;
            let rows = report_row_count("doc_restored");
            let (pairs, _base) = d.add_and_request(files, "during")?;
            let t0 = Instant::now();
            while !report_has_row("round_start") && t0.elapsed() < Duration::from_secs(30) {
                pump_for(d.inst, 20);
            }
            if !report_has_row("round_start") {
                return Err("time limit: no round started within 30 s".into());
            }
            println!("{{\"event\":\"host_restore\",\"unix_ns\":{}}}", unix_ns());
            match &filter {
                Some(ids) => d.restore_filtered(ids, false)?,
                None => d.restore()?,
            }
            let t1 = Instant::now();
            while report_row_count("doc_restored") <= rows && t1.elapsed() < Duration::from_secs(30) {
                pump_for(d.inst, 50);
            }
            wait_for(d.inst, &pairs)?;
            d.pairs.extend(pairs);
            pump_for(d.inst, 500);
            let after = d.store()?;
            std::fs::write(&post, &after).map_err(|e| format!("{post}: {e}"))?;
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `restore-order` (#697): the order of a session load in LUNA, on a fresh document: the sources are created, then ONE restore
/// per archived source (a filter that names that source, no document data), then ONE restore of the document data alone
/// (a filter with the flag and no source).
fn run_restore_order(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(archive), Some(post)) = (
        args_value(rest, "--archive").and_then(|a| std::fs::read(a).ok()),
        args_value(rest, "--out-post"),
    ) else {
        eprintln!("restore-order: want --archive <readable> --out-post <file> --filter <archive id>...");
        return 64;
    };
    let ids = args_list(rest, "--filter");
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::with_archive(&loaded, archive)?;
            let (pairs, _base) = d.add_only(files, "order")?;
            d.pairs.extend(pairs);
            for id in &ids {
                let rows = report_row_count("doc_restored");
                d.restore_filtered(std::slice::from_ref(id), false)?;
                let t = Instant::now();
                while report_row_count("doc_restored") <= rows && t.elapsed() < Duration::from_secs(30) {
                    pump_for(d.inst, 50);
                }
            }
            let rows = report_row_count("doc_restored");
            d.restore_filtered(&[], true)?;
            let t = Instant::now();
            while report_row_count("doc_restored") <= rows && t.elapsed() < Duration::from_secs(30) {
                pump_for(d.inst, 50);
            }
            pump_for(d.inst, 700);
            let after = d.store()?;
            std::fs::write(&post, &after).map_err(|e| format!("{post}: {e}"))?;
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// #1031: one `host_content_grade` row: the grade of the notes of the first source, its modification and its region, and
/// the grade of the tempo of the source (1 detected, 2 adjusted).
unsafe fn print_grades(d: &HostDoc, phase: &str) {
    let dc = iface_of(d.inst);
    let dc_ref = dc_ref_of(d.inst);
    let notes = kARAContentTypeNotes as ARAContentType;
    let (Some((s, m)), Some(r)) = (d.pairs.first(), (*d.state).regions.first()) else {
        return;
    };
    println!(
        "{{\"event\":\"host_content_grade\",\"phase\":\"{phase}\",\"source\":{},\"modification\":{},\"region\":{},\"tempo\":{}}}",
        (dc.getAudioSourceContentGrade.expect("getAudioSourceContentGrade"))(dc_ref, *s, notes),
        (dc.getAudioModificationContentGrade.expect("getAudioModificationContentGrade"))(dc_ref, *m, notes),
        (dc.getPlaybackRegionContentGrade.expect("getPlaybackRegionContentGrade"))(dc_ref, *r, notes),
        (dc.getAudioSourceContentGrade.expect("getAudioSourceContentGrade"))(
            dc_ref,
            *s,
            kARAContentTypeTempoEntries as ARAContentType
        ),
    );
}

/// `edit-notice` (#693): see the header.
fn run_edit_notice(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(pre), Some(post)) = (args_value(rest, "--out-pre"), args_value(rest, "--out-post")) else {
        eprintln!("edit-notice: want --out-pre <file> --out-post <file>");
        return 64;
    };
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::new(&loaded)?;
            d.add_and_analyse(files, "analyse")?;
            // the notices of the round are over; the ones that follow are the ones of the edits
            pump_for(d.inst, 300);
            print_grades(&d, "analyse");
            set_phase("edit");
            let t0 = Instant::now();
            let row = args_value(rest, "--row").unwrap_or_else(|| "settings_edit".to_string());
            while !report_has_row(&row) && t0.elapsed() < Duration::from_secs(30) {
                pump_for(d.inst, 50);
            }
            pump_for(d.inst, 700);
            print_grades(&d, "edit");
            let after = d.store()?;
            std::fs::write(&post, &after).map_err(|e| format!("{post}: {e}"))?;
            let _ = pre;
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// How many rows of this event the plugin's report file (`DS_ARA_OUT`, rewritten atomically) holds.
fn report_row_count(event: &str) -> usize {
    let Some(path) = std::env::var("DS_ARA_OUT").ok().filter(|p| !p.is_empty()) else {
        return 0;
    };
    let needle = format!("\"event\":\"{event}\"");
    std::fs::read_to_string(path).map_or(0, |t| t.lines().filter(|l| l.contains(&needle)).count())
}

/// Whether the plugin's report file holds a row of this event.
fn report_has_row(event: &str) -> bool {
    report_row_count(event) > 0
}

/// `restore-busy`: another document starts a long analysis (`--busy synth:<secs>...`), then
/// this one restores `--archive` and stores at once (a host autosave right after the
/// restore); the archive goes to `--out`. The process leaves without closing anything.
fn run_restore_busy(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(archive), Some(out)) = (
        args_value(rest, "--archive").and_then(|a| std::fs::read(a).ok()),
        args_value(rest, "--out"),
    ) else {
        eprintln!("restore-busy: want --archive <readable> --out <file>");
        return 64;
    };
    let busy = args_list(rest, "--busy");
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut other = HostDoc::new(&loaded)?;
            other.add_and_request(&busy, "busy")?;
            // #583 (the same pattern as `editor-refuse`): wait for the row that says the worker took the round of the other
            // document (false before the request above, bounded, with a time limit text), not for a fixed 1.2 s
            let waited = Instant::now();
            while !report_has_row("round_start") {
                if waited.elapsed() > Duration::from_secs(30) {
                    return Err(
                        "time limit: the plugin wrote no round_start row for the busy document within 30 s".into(),
                    );
                }
                pump(other.inst);
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut d = HostDoc::with_archive(&loaded, archive)?;
            let (pairs, base) = d.add_only(files, "restore")?;
            println!("{{\"event\":\"host_restore\",\"unix_ns\":{}}}", unix_ns());
            d.restore()?;
            print_notes_at(d.inst, &*d.state, &pairs, base, Some("restore"));
            d.pairs.extend(pairs);
            let blob = d.store()?;
            std::fs::write(&out, &blob).map_err(|e| format!("{out}: {e}"))?;
            println!("{{\"event\":\"stored\",\"bytes\":{}}}", blob.len());
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `store-early` (F5, #572): the host asks for the analysis and stores at once, before the first round has
/// ended (`--archive`: the early archive), then waits for the round and stores again (`--out`: the late archive).
/// With `DS_ARA_SCENARIO=slow-setup` the round needs 1.5 s, so the first store is well inside it.
fn run_store_early(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let (Some(early), Some(late)) = (args_value(rest, "--archive"), args_value(rest, "--out")) else {
        eprintln!("store-early: want --archive <file> --out <file>");
        return 64;
    };
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::new(&loaded)?;
            let (pairs, _base) = d.add_and_request(files, "early")?;
            let t = Instant::now();
            let first = d.store()?;
            println!(
                "{{\"event\":\"stored_early\",\"bytes\":{},\"store_ms\":{}}}",
                first.len(),
                t.elapsed().as_millis()
            );
            std::fs::write(&early, &first).map_err(|e| format!("{early}: {e}"))?;
            wait_for(d.inst, &pairs)?;
            d.pairs.extend(pairs);
            // the host's writer 0 is written at position 0 again: start from an empty one
            (*d.state).writers.clear();
            let second = d.store()?;
            std::fs::write(&late, &second).map_err(|e| format!("{late}: {e}"))?;
            println!("{{\"event\":\"stored\",\"bytes\":{}}}", second.len());
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `docs`: two document controllers in one process. Both exist before the first one
/// works; the first document is analysed and waited for, a phase marker is printed with
/// the time, then the second one works.
fn run_docs(bundle: &str, first: &[String], second: &[String]) -> i32 {
    if first.is_empty() || second.is_empty() {
        eprintln!("docs: want --files <wav>... --files2 <wav>...");
        return 64;
    }
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut a = HostDoc::new(&loaded)?;
            let mut b = HostDoc::new(&loaded)?;
            a.add_and_analyse(first, "doc-a")?;
            println!(
                "{{\"event\":\"host_phase\",\"doc\":\"b\",\"phase\":\"start\",\"unix_ns\":{}}}",
                unix_ns()
            );
            b.add_and_analyse(second, "doc-b")?;
            println!(
                "{{\"event\":\"host_phase\",\"doc\":\"b\",\"phase\":\"done\",\"unix_ns\":{}}}",
                unix_ns()
            );
            a.close();
            b.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `store`: analyse, then write the archive of the session.
fn run_store(bundle: &str, files: &[String], archive: Option<String>, old_call: bool) -> i32 {
    let Some(archive) = archive else {
        eprintln!("store: no --archive");
        return 64;
    };
    let rc = with_document(bundle, files, &full_regions, Vec::new(), &|inst, state, pairs| unsafe {
        analyse(inst, pairs)?;
        print_notes(inst, state, pairs);
        if WAIT_EDIT.load(Ordering::SeqCst) {
            // #732: the hand edit runs after the round ends, on the plugin's own thread; wait on its rows (an event), as `restore-live` does, then let the sync settle
            let t0 = Instant::now();
            while (!report_has_row("hand_edit") || !report_has_row("page_sync"))
                && t0.elapsed() < Duration::from_secs(WAIT_SECS.load(Ordering::SeqCst))
            {
                pump_for(inst, 50);
            }
            if !report_has_row("hand_edit") || !report_has_row("page_sync") {
                return Err("the hand edit did not reach the document in time".into());
            }
            pump(inst); // the rows are the events; one more pump hands the host the updates of the sync
        }
        // one writer; the plugin writes its state blob through the archive controller
        let dc = iface_of(inst);
        let dc_ref = dc_ref_of(inst);
        let ok = if old_call {
            (dc.storeDocumentToArchive.expect("storeDocumentToArchive"))(dc_ref, 0 as ARAArchiveWriterHostRef)
        } else {
            (dc.storeObjectsToArchive.expect("storeObjectsToArchive"))(
                dc_ref,
                0 as ARAArchiveWriterHostRef,
                std::ptr::null(),
            )
        };
        if ok == 0 {
            return Err("the store call refused".into());
        }
        let blob = state.writers.first().cloned().unwrap_or_default();
        if blob.is_empty() {
            return Err("the plugin wrote no archive bytes".into());
        }
        if std::fs::write(&archive, &blob).is_err() {
            return Err(format!("{}: cannot write", archive));
        }
        println!("{{\"event\":\"stored\",\"bytes\":{}}}", blob.len());
        Ok(())
    });
    match rc {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

unsafe extern "C" fn state_write(stream: *const clap_sys::stream::clap_ostream, buf: *const c_void, size: u64) -> i64 {
    let out = &mut *((*stream).ctx as *mut Vec<u8>);
    out.extend_from_slice(std::slice::from_raw_parts(buf as *const u8, size as usize));
    size as i64
}

struct StateIn {
    bytes: Vec<u8>,
    at: usize,
}

unsafe extern "C" fn state_read(stream: *const clap_sys::stream::clap_istream, buf: *mut c_void, size: u64) -> i64 {
    let input = &mut *((*stream).ctx as *mut StateIn);
    let n = (input.bytes.len() - input.at).min(size as usize).min(7);
    std::ptr::copy_nonoverlapping(input.bytes[input.at..].as_ptr(), buf as *mut u8, n);
    input.at += n;
    n as i64
}

/// `state` (M1b4): the host saves the state of the plugin and loads it back, then loads an
/// empty stream, a blob of a newer version and garbage, as a host does when it makes an
/// instance. The plugin must accept all of them. Prints one `plugin_state` row; the exit code
/// is 0 when the plugin has the extension and every call answered true.
/// #805 `note-ports`: ask the plugin for `clap.note-ports` and print the counted result. The stage `au-midi` decides:
/// the plugin takes no MIDI, so the extension must be null (an AU made from it has no MIDI input).
fn run_note_ports(bundle: &str) -> i32 {
    unsafe {
        let lib = match load(bundle) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let plugin = match clap_plugin_of(&lib) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let id = CString::new(clap_sys::ext::note_ports::CLAP_EXT_NOTE_PORTS.to_bytes()).unwrap();
        let ext = ((*plugin).get_extension.expect("get_extension"))(plugin, id.as_ptr())
            as *const clap_sys::ext::note_ports::clap_plugin_note_ports;
        let (inputs, outputs) = if ext.is_null() {
            (0, 0)
        } else {
            let n = |is_input: bool| (*ext).count.map_or(0, |f| f(plugin, is_input));
            (n(true), n(false))
        };
        println!(
            "{}",
            serde_json::json!({"event": "note_ports", "has_ext": !ext.is_null(), "inputs": inputs, "outputs": outputs})
        );
        ((*plugin).destroy.expect("destroy"))(plugin);
        ((*lib.entry).deinit.expect("deinit"))();
    }
    0
}

/// One `process` call of the pass-through with the given channel pointers (no transport, no events). The input and the
/// output may share their pointers: the host processes in place.
unsafe fn ports_call(
    plugin: *const clap_plugin,
    steady: i64,
    input: &mut [*mut f32],
    output: &mut [*mut f32],
    frames: usize,
) {
    use clap_sys::audio_buffer::clap_audio_buffer;
    let in_buf = clap_audio_buffer {
        data32: input.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: input.len() as u32,
        latency: 0,
        constant_mask: 0,
    };
    let mut out_buf = clap_audio_buffer {
        data32: output.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: output.len() as u32,
        latency: 0,
        constant_mask: 0,
    };
    let in_events = clap_sys::events::clap_input_events {
        ctx: std::ptr::null_mut(),
        size: Some(in_events_size),
        get: Some(in_events_get),
    };
    let out_events = clap_sys::events::clap_output_events {
        ctx: std::ptr::null_mut(),
        try_push: Some(out_events_try_push),
    };
    let process = clap_process {
        steady_time: steady,
        frames_count: frames as u32,
        transport: std::ptr::null(),
        audio_inputs: &in_buf,
        audio_outputs: &mut out_buf,
        audio_inputs_count: 1,
        audio_outputs_count: 1,
        in_events: &in_events,
        out_events: &out_events,
    };
    let _ = ((*plugin).process.expect("process"))(plugin, &process);
}

/// A test signal: every channel and every frame of a block is its own value, so a swapped, dropped or shifted channel shows.
fn ports_signal(channels: usize, frames: usize, block: usize) -> Vec<Vec<f32>> {
    (0..channels)
        .map(|c| {
            (0..frames)
                .map(|i| (((block * frames + i) * (c + 3) + c * 101) % 1009) as f32 / 1009.0 - 0.5)
                .collect()
        })
        .collect()
}

/// #994 `ports`: the stereo port configuration, as a host applies it. Instance A gets stereo (`configurable-audio-ports`),
/// instance B stays mono. Both are activated and process in turn, the pass-through of A once with separate buffers and
/// once in place. One JSON row `ports` with the port info of both, the number of samples that differ from the input in each
/// pass, and `ok`; rc 0 only when all of it holds.
fn run_ports(bundle: &str) -> i32 {
    use clap_sys::ext::audio_ports::*;
    use clap_sys::ext::configurable_audio_ports::*;
    const FRAMES: usize = 480;
    const BLOCKS: usize = 40;
    unsafe fn info_of(plugin: *const clap_plugin) -> Result<[(u32, String); 2], String> {
        let ext = ((*plugin).get_extension.expect("get_extension"))(plugin, CLAP_EXT_AUDIO_PORTS.as_ptr())
            as *const clap_plugin_audio_ports;
        if ext.is_null() {
            return Err("no audio ports extension".into());
        }
        let mut both = [(0u32, String::new()), (0u32, String::new())];
        for (k, is_input) in [true, false].into_iter().enumerate() {
            let mut info: clap_audio_port_info = std::mem::zeroed();
            if !(*ext).get.expect("get")(plugin, 0, is_input, &mut info) {
                return Err("no port 0".into());
            }
            both[k] = (
                info.channel_count,
                std::ffi::CStr::from_ptr(info.port_type).to_string_lossy().into_owned(),
            );
        }
        Ok(both)
    }
    let rc = (|| -> Result<(), String> {
        unsafe {
            let lib = load(bundle)?;
            let a = clap_plugin_of(&lib)?;
            let b = clap_plugin_of(&lib)?;
            let ext = ((*a).get_extension.expect("get_extension"))(a, CLAP_EXT_CONFIGURABLE_AUDIO_PORTS.as_ptr())
                as *const clap_plugin_configurable_audio_ports;
            if ext.is_null() {
                return Err("no configurable-audio-ports extension".into());
            }
            let mono_before = info_of(a)?;
            let stereo_request = |is_input: bool| clap_audio_port_configuration_request {
                is_input,
                port_index: 0,
                channel_count: 2,
                port_type: CLAP_PORT_STEREO.as_ptr(),
                port_details: std::ptr::null(),
            };
            let requests = [stereo_request(true), stereo_request(false)];
            let can = (*ext).can_apply_configuration.expect("can_apply")(a, requests.as_ptr(), 2);
            let applied = (*ext).apply_configuration.expect("apply")(a, requests.as_ptr(), 2);
            let (a_ports, b_ports) = (info_of(a)?, info_of(b)?);
            for pl in [a, b] {
                if !((*pl).activate.expect("activate"))(pl, SAMPLE_RATE, 64, 4096)
                    || !((*pl).start_processing.expect("start_processing"))(pl)
                {
                    return Err("activate or start_processing refused".into());
                }
            }
            let (mut stereo_bad, mut inplace_bad, mut mono_bad, mut compared) = (0usize, 0usize, 0usize, 0usize);
            for block in 0..BLOCKS {
                // A: stereo, separate buffers
                let mut inp = ports_signal(2, FRAMES, block);
                let mut out = vec![vec![9.0f32; FRAMES]; 2];
                let mut ip: Vec<*mut f32> = inp.iter_mut().map(|v| v.as_mut_ptr()).collect();
                let mut op: Vec<*mut f32> = out.iter_mut().map(|v| v.as_mut_ptr()).collect();
                ports_call(a, block as i64, &mut ip, &mut op, FRAMES);
                for c in 0..2 {
                    stereo_bad += out[c]
                        .iter()
                        .zip(&inp[c])
                        .filter(|(x, y)| x.to_bits() != y.to_bits())
                        .count();
                    compared += FRAMES;
                }
                // B: mono, between two calls of A
                let mut minp = ports_signal(1, FRAMES, block + 7);
                let mut mout = vec![vec![9.0f32; FRAMES]; 1];
                let mut mip: Vec<*mut f32> = minp.iter_mut().map(|v| v.as_mut_ptr()).collect();
                let mut mop: Vec<*mut f32> = mout.iter_mut().map(|v| v.as_mut_ptr()).collect();
                ports_call(b, block as i64, &mut mip, &mut mop, FRAMES);
                mono_bad += mout[0]
                    .iter()
                    .zip(&minp[0])
                    .filter(|(x, y)| x.to_bits() != y.to_bits())
                    .count();
                // A: stereo, in place (the same two buffers are the input and the output)
                let want = ports_signal(2, FRAMES, block + 3);
                let mut buf = want.clone();
                let mut ptrs: Vec<*mut f32> = buf.iter_mut().map(|v| v.as_mut_ptr()).collect();
                let mut same = ptrs.clone();
                ports_call(a, block as i64, &mut ptrs, &mut same, FRAMES);
                for c in 0..2 {
                    inplace_bad += buf[c]
                        .iter()
                        .zip(&want[c])
                        .filter(|(x, y)| x.to_bits() != y.to_bits())
                        .count();
                }
            }
            for pl in [a, b] {
                ((*pl).stop_processing.expect("stop_processing"))(pl);
                ((*pl).deactivate.expect("deactivate"))(pl);
                ((*pl).destroy.expect("destroy"))(pl);
            }
            let stereo = (2, "stereo".to_string());
            let mono = (1, "mono".to_string());
            let ports_ok = mono_before == [mono.clone(), mono.clone()]
                && a_ports == [stereo.clone(), stereo.clone()]
                && b_ports == [mono.clone(), mono.clone()];
            let ok = can && applied && ports_ok && compared > 0 && stereo_bad == 0 && inplace_bad == 0 && mono_bad == 0;
            println!(
                "{}",
                serde_json::json!({
                    "event": "ports", "can_apply": can, "applied": applied, "ports_ok": ports_ok,
                    "mono_before": format!("{mono_before:?}"), "a_ports": format!("{a_ports:?}"), "b_ports": format!("{b_ports:?}"),
                    "frames": FRAMES * BLOCKS, "compared": compared,
                    "stereo_mismatches": stereo_bad, "inplace_mismatches": inplace_bad, "mono_mismatches": mono_bad, "ok": ok
                })
            );
            if ok {
                Ok(())
            } else {
                Err("ports: the ports or the audio differ from the expected".into())
            }
        }
    })();
    match rc {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

fn run_state(bundle: &str) -> i32 {
    unsafe {
        let lib = match load(bundle) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let plugin = match clap_plugin_of(&lib) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let id = CString::new("clap.state").unwrap();
        let ext = ((*plugin).get_extension.expect("get_extension"))(plugin, id.as_ptr())
            as *const clap_sys::ext::state::clap_plugin_state;
        if ext.is_null() {
            println!("{{\"event\":\"plugin_state\",\"has_state\":false}}");
            return 1;
        }
        let mut saved: Vec<u8> = Vec::new();
        let ostream = clap_sys::stream::clap_ostream {
            ctx: &mut saved as *mut Vec<u8> as *mut c_void,
            write: Some(state_write),
        };
        let save_ok = ((*ext).save.expect("save"))(plugin, &ostream);
        let load = |bytes: Vec<u8>| -> bool {
            let mut input = StateIn { bytes, at: 0 };
            let istream = clap_sys::stream::clap_istream {
                ctx: &mut input as *mut StateIn as *mut c_void,
                read: Some(state_read),
            };
            ((*ext).load.expect("load"))(plugin, &istream)
        };
        let mut newer = saved.clone();
        if newer.len() >= 4 {
            let at = newer.len() - 4;
            newer[at..].copy_from_slice(&99u32.to_le_bytes());
        }
        let own = load(saved.clone());
        let empty = load(Vec::new());
        let newer_ok = load(newer);
        let garbage = load(b"not a state of this plugin".to_vec());
        println!(
            "{}",
            serde_json::json!({
                "event": "plugin_state", "has_state": true, "saved_bytes": saved.len(),
                "versioned": saved.len() == 10 && saved.starts_with(b"DSARA\0"),
                "save_ok": save_ok, "load_own": own, "load_empty": empty, "load_newer": newer_ok, "load_garbage": garbage,
            })
        );
        // the plugin ends as a host ends it: the rows of the state calls (kept for the worker to write) reach the report here
        ((*plugin).destroy.expect("destroy"))(plugin);
        ((*lib.entry).deinit.expect("deinit"))();
        i32::from(!(save_ok && own && empty && newer_ok && garbage))
    }
}

/// The number of `.wav` files below `root` (the cache copies of the audio the plugin made).
fn count_wavs(root: &std::path::Path) -> usize {
    let mut n = 0;
    if let Ok(dir) = std::fs::read_dir(root) {
        for e in dir.flatten() {
            let p = e.path();
            if p.is_dir() {
                n += count_wavs(&p);
            } else if p.extension().is_some_and(|x| x == "wav") {
                n += 1;
            }
        }
    }
    n
}

/// `restore-old` (#662): the restore of Reaper 7 in a new process: `beginRestoringDocumentFromArchive` first, then the
/// host makes its objects, then `endRestoringDocumentFromArchive` (the plugin restores there). No analysis.
fn run_restore_old(bundle: &str, files: &[String], archive: Option<String>, read_first: bool) -> i32 {
    let Some(bytes) = archive.and_then(|a| std::fs::read(a).ok()) else {
        eprintln!("restore-old: no readable --archive");
        return 64;
    };
    let result = (|| -> Result<(), String> {
        unsafe {
            let loaded = load(bundle)?;
            let mut d = HostDoc::with_archive(&loaded, bytes)?;
            let dc = iface_of(d.inst);
            let r = 0 as ARAArchiveReaderHostRef;
            if (dc
                .beginRestoringDocumentFromArchive
                .expect("beginRestoringDocumentFromArchive"))(dc_ref_of(d.inst), r)
                == 0
            {
                return Err("beginRestoringDocumentFromArchive refused".into());
            }
            let (pairs, base) = d.add_only(files, "restore-old")?;
            if read_first {
                // #664: Reaper makes its audio sources and reads them BEFORE the end call: the plugin copies the audio into
                // the folder of its temporary document id. Wait until every copy is on disk (bounded), then end.
                let cache = std::env::var("DS_ARA_CACHE").unwrap_or_default();
                let docs = std::path::Path::new(&cache).join("documents");
                let base_wavs = count_wavs(&docs); // the copies of an earlier session stay: only new ones count
                enable_access(d.inst, &pairs);
                let t0 = Instant::now();
                while count_wavs(&docs) < base_wavs + pairs.len() && t0.elapsed() < Duration::from_secs(15) {
                    pump_for(d.inst, 20);
                }
                let got = count_wavs(&docs).saturating_sub(base_wavs);
                println!("{{\"event\":\"host_read_before_end\",\"wavs\":{got}}}");
            }
            if (dc
                .endRestoringDocumentFromArchive
                .expect("endRestoringDocumentFromArchive"))(dc_ref_of(d.inst), r)
                == 0
            {
                return Err("endRestoringDocumentFromArchive refused".into());
            }
            if read_first {
                // the repair of the restored tracks runs after the end call
                pump_for(d.inst, 1500);
            }
            print_notes_at(d.inst, &*d.state, &pairs, base, None);
            d.pairs.extend(pairs);
            d.close();
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `restore`: a new process loads the archive, no analysis, notes from the blob.
fn run_restore(
    bundle: &str,
    files: &[String],
    archive: Option<String>,
    with_access: bool,
    reread: Option<usize>,
    store_in_window: Option<String>,
    read_first: bool,
) -> i32 {
    let Some(archive) = archive else {
        eprintln!("restore: no --archive");
        return 64;
    };
    let bytes = match std::fs::read(&archive) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{archive}: {e}");
            return 2;
        }
    };
    if files.is_empty() {
        eprintln!("restore: no --files");
        return 64;
    }
    let rc = with_document(
        bundle,
        files,
        &full_regions,
        bytes.clone(),
        &|inst, state, pairs| unsafe {
            let dc = iface_of(inst);
            let dc_ref = dc_ref_of(inst);
            if read_first {
                // #805: the reads start under the temporary document id, before the restore
                enable_access(inst, pairs);
                pump_for(inst, 300);
            }
            // the loaded archive reaches the plugin through the archiving controller
            // callbacks, which read the host state; no request, no analysis, no decode
            let ok = (dc.restoreObjectsFromArchive.expect("restoreObjectsFromArchive"))(
                dc_ref,
                0 as ARAArchiveReaderHostRef,
                std::ptr::null(),
            );
            if ok == 0 {
                return Err("restoreObjectsFromArchive refused".into());
            }
            // M1b10: names that arrive after the restore
            for (j, name) in RENAMES_AFTER_RESTORE.lock().unwrap().iter() {
                rename_sequence(inst, state as *const HostState as *mut HostState, *j, name);
            }
            if with_access {
                // M1b4: the host reads the audio of the restored sources and never asks for an
                // analysis; they have their result, so the plugin must start no round (the
                // pump runs longer than the settle time and a round would need)
                enable_access(inst, pairs);
                if let Some(k) = reread {
                    // #586: the first read of source k failed (`--fail-reads`); the host turns the access off and on, a good read follows
                    pump_for(inst, 1500);
                    let (src, _) = pairs.get(k).ok_or_else(|| format!("--reread {k}: no such source"))?;
                    for on in [0, 1] {
                        (dc.enableAudioSourceSamplesAccess
                            .expect("enableAudioSourceSamplesAccess"))(dc_ref, *src, on);
                    }
                    println!("{{\"event\":\"host_reread\",\"source\":{k}}}");
                }
                if let Some(out) = &store_in_window {
                    // #806: a host store (an autosave) while the plugin makes the candidates again
                    let t0 = Instant::now();
                    while !report_has_row("candidates_window") && t0.elapsed() < Duration::from_secs(30) {
                        pump_for(inst, 20);
                    }
                    if !report_has_row("candidates_window") {
                        return Err("time limit: the plugin opened no candidates window within 30 s".into());
                    }
                    let ok = (dc.storeObjectsToArchive.expect("storeObjectsToArchive"))(
                        dc_ref,
                        0 as ARAArchiveWriterHostRef,
                        std::ptr::null(),
                    );
                    if ok == 0 {
                        return Err("storeObjectsToArchive refused".into());
                    }
                    let blob = state.writers.first().cloned().unwrap_or_default();
                    if blob.is_empty() || std::fs::write(out, &blob).is_err() {
                        return Err(format!("{out}: no archive bytes or cannot write"));
                    }
                    println!("{{\"event\":\"stored_in_window\",\"bytes\":{}}}", blob.len());
                    let t1 = Instant::now();
                    while !report_has_row("candidates_rebuilt") && t1.elapsed() < Duration::from_secs(30) {
                        pump_for(inst, 20);
                    }
                    pump_for(inst, 500);
                } else {
                    pump_for(inst, 3000);
                }
            }
            let linger = LINGER_MS.load(Ordering::SeqCst);
            if linger > 0 {
                pump_for(inst, linger);
            }
            print_notes(inst, state, pairs);
            Ok(())
        },
    );
    match rc {
        Ok(()) => {
            let _ = bytes;
            0
        }
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `blocks`: audio blocks while the analysis runs (the S3 overrun check). One block over
/// its own duration is an overrun; the run ends when the plugin's event file appears.
/// The source sample the host expects at song sample `n` for one clip, from its own arithmetic (the rate of the
/// fixtures is the rate of the process: one sample is one sample).
fn render_expected(chans: &[Vec<f32>], regions: &[(f64, f64, f64)], rate: f64, channel: usize, n: i64) -> f32 {
    let src = if chans.len() == 1 {
        &chans[0]
    } else if channel < chans.len() {
        &chans[channel]
    } else {
        return 0.0;
    };
    let mut sum = 0f32;
    for (a, d, p) in regions {
        let start = (p * rate).round() as i64;
        let len = (d * rate).round() as i64;
        if n >= start && n < start + len {
            let j = (a * rate).round() as i64 + (n - start);
            if j >= 0 && (j as usize) < src.len() {
                sum += src[j as usize];
            }
        }
    }
    sum
}

/// One process call: `transport` is None (no transport), or the flags and the song position in seconds.
unsafe fn render_call(
    plugin: *const clap_plugin,
    steady: i64,
    input: &mut [Vec<f32>],
    output: &mut [Vec<f32>],
    transport: Option<(u32, f64)>,
) {
    use clap_sys::audio_buffer::clap_audio_buffer;
    let frames = output[0].len();
    let mut in_ptrs: Vec<*mut f32> = input.iter_mut().map(|v| v.as_mut_ptr()).collect();
    let mut out_ptrs: Vec<*mut f32> = output.iter_mut().map(|v| v.as_mut_ptr()).collect();
    let in_buf = clap_audio_buffer {
        data32: in_ptrs.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: in_ptrs.len() as u32,
        latency: 0,
        constant_mask: 0,
    };
    let mut out_buf = clap_audio_buffer {
        data32: out_ptrs.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: out_ptrs.len() as u32,
        latency: 0,
        constant_mask: 0,
    };
    let in_events = clap_sys::events::clap_input_events {
        ctx: std::ptr::null_mut(),
        size: Some(in_events_size),
        get: Some(in_events_get),
    };
    let out_events = clap_sys::events::clap_output_events {
        ctx: std::ptr::null_mut(),
        try_push: Some(out_events_try_push),
    };
    let mut t: clap_sys::events::clap_event_transport = std::mem::zeroed();
    if let Some((flags, secs)) = transport {
        t.header.size = std::mem::size_of::<clap_sys::events::clap_event_transport>() as u32;
        t.flags = flags;
        t.song_pos_seconds = (secs * 2_147_483_648.0).round() as i64;
    }
    let process = clap_process {
        steady_time: steady,
        frames_count: frames as u32,
        transport: if transport.is_some() { &t } else { std::ptr::null() },
        audio_inputs: &in_buf,
        audio_outputs: &mut out_buf,
        audio_inputs_count: 1,
        audio_outputs_count: 1,
        in_events: &in_events,
        out_events: &out_events,
    };
    let _ = ((*plugin).process.expect("process"))(plugin, &process);
}

/// `render` (#640): the document has one source and the clips of `--region`; one plugin instance holds the playback
/// renderer role and gets the clips from the host (`addPlaybackRegion`), a second one holds the editor view role
/// only. The host plays the song from 0 s in blocks of `--frames` (default 997, so no block ends on a clip edge)
/// and compares the output of the renderer with the source audio, sample by sample, in every output channel.
/// Then the transport stops (silence), has no seconds (silence), the host removes the last clip (silence over its
/// span), and the second instance must pass its input through. One JSON row; rc 0 only when all of it holds.
fn run_render(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    if files.len() != 1 {
        eprintln!("render: exactly one --file");
        return 64;
    }
    let mut regions = Vec::new();
    for spec in args_list(rest, "--region") {
        match parse_region(&spec) {
            Ok(r) => regions.push(r),
            Err(e) => {
                eprintln!("{e}");
                return 64;
            }
        }
    }
    if regions.is_empty() {
        eprintln!("render: no --region");
        return 64;
    }
    let frames = args_value(rest, "--frames")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(997);
    let n_out = args_value(rest, "--out-channels")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(2);
    // #666: `--dump <file>` writes the first output channel of the play pass as raw f32 (little endian);
    // `--no-compare` does not compare the play passes with the source samples (a source at another rate is
    // converted: the check measures the dump instead)
    let dump = args_value(rest, "--dump");
    let compare = !rest.iter().any(|a| a == "--no-compare");
    // #1018: `--early` binds and activates at once, while the plugin may still read the source
    let early = rest.iter().any(|a| a == "--early");
    let mut activate_ms = 0u128;
    if early {
        // the reader thread of the plugin may still run when this run ends: the library stays loaded
        KEEP_LOADED.store(true, Ordering::SeqCst);
    }
    let mut dumped: Vec<f32> = Vec::new();
    let state_ptr = Box::into_raw(Box::new(HostState::default()));
    let rc = (|| -> Result<(), String> {
        unsafe {
            let lib = load(bundle)?;
            let inst = make_controller(&lib, state_ptr)?;
            let dc = iface_of(inst);
            if let Some(f) = dc.beginEditing {
                f(dc_ref_of(inst));
            }
            let pairs = add_sources(inst, state_ptr, files)?;
            add_regions(inst, state_ptr, 0, pairs[0].1, &regions);
            if let Some(f) = dc.endEditing {
                f(dc_ref_of(inst));
            }
            let state = &*state_ptr;
            let pairs = &pairs[..];
            let dc_ref = dc_ref_of(inst);
            enable_access(inst, pairs);
            // the audio of the source is read on the plugin's reader thread: wait for the row of the read
            let until = Instant::now() + Duration::from_secs(30);
            while !early && report_row_count("read") < 1 {
                if Instant::now() > until {
                    return Err("render: the plugin did not read the source in 30 s".into());
                }
                pump(inst);
                std::thread::sleep(Duration::from_millis(20));
            }
            let bind_plugin = |roles: u32| -> Result<(*const clap_plugin, *const ARAPlugInExtensionInstance), String> {
                let plugin = clap_plugin_of(&lib)?;
                let ext_id = CString::new(&ARA_PLUGIN_EXT_ID[..ARA_PLUGIN_EXT_ID.len() - 1]).unwrap();
                let ext = ((*plugin).get_extension.expect("get_extension"))(plugin, ext_id.as_ptr());
                if ext.is_null() {
                    return Err("the plugin exposes no ARA plugin extension".into());
                }
                let aext = ext as *const drumspike_ara::clap_ara_plugin_extension;
                let bind = (*aext)
                    .bind_to_document_controller
                    .expect("bind_to_document_controller");
                let flags = roles as ARAPlugInInstanceRoleFlags;
                let pext = bind(plugin, dc_ref, flags, flags);
                if pext.is_null() {
                    return Err("bind_to_document_controller returned null".into());
                }
                Ok((plugin, pext))
            };
            let (renderer, rext) = bind_plugin(kARAPlaybackRendererRole)?;
            let (passer, pext) = bind_plugin(kARAEditorViewRole)?;
            let rref = std::ptr::addr_of!((*rext).playbackRendererRef).read_unaligned();
            let riface = std::ptr::addr_of!((*rext).playbackRendererInterface).read_unaligned();
            if riface.is_null()
                || !std::ptr::addr_of!((*pext).playbackRendererInterface)
                    .read_unaligned()
                    .is_null()
            {
                return Err("the renderer role must give an interface and the other role none".into());
            }
            for r in &state.regions {
                ((*riface).addPlaybackRegion.expect("addPlaybackRegion"))(rref, *r);
            }
            let rate = SAMPLE_RATE;
            for pl in [renderer, passer] {
                let t = Instant::now();
                let active = ((*pl).activate.expect("activate"))(pl, rate, 64, 4096);
                if pl == renderer {
                    activate_ms = t.elapsed().as_millis();
                }
                if !active || !((*pl).start_processing.expect("start_processing"))(pl) {
                    return Err("activate or start_processing refused".into());
                }
            }
            let chans = &state.sources[0].channels;
            let playing =
                clap_sys::events::CLAP_TRANSPORT_IS_PLAYING | clap_sys::events::CLAP_TRANSPORT_HAS_SECONDS_TIMELINE;
            let end_s = regions.iter().map(|(_, d, p)| d + p).fold(0.0, f64::max) + 0.2;
            let total = (end_s * rate) as usize;
            let silent_in: Vec<Vec<f32>> = vec![vec![0.0; frames]; 1];
            // every pass: (name, transport, expected clips)
            let mut counts = std::collections::BTreeMap::new();
            let mut run_pass = |name: &str, regions_now: &[(f64, f64, f64)], transport: Option<u32>| {
                let (mut bad, mut nonzero, mut first_bad) = (0usize, 0usize, -1i64);
                let mut done = 0usize;
                let mut steady = 0i64;
                while done < total {
                    let n = frames.min(total - done);
                    let mut out: Vec<Vec<f32>> = vec![vec![7.0; n]; n_out];
                    let mut inp: Vec<Vec<f32>> = vec![silent_in[0][..n].to_vec()];
                    render_call(
                        renderer,
                        steady,
                        &mut inp,
                        &mut out,
                        transport.map(|f| (f, done as f64 / rate)),
                    );
                    for (c, ch) in out.iter().enumerate() {
                        for (i, v) in ch.iter().enumerate() {
                            let want = if transport == Some(playing) && !compare {
                                *v
                            } else if transport == Some(playing) {
                                render_expected(chans, regions_now, rate, c, (done + i) as i64)
                            } else {
                                0.0
                            };
                            if *v != 0.0 {
                                nonzero += 1;
                            }
                            if v.to_bits() != want.to_bits() {
                                bad += 1;
                                if first_bad < 0 {
                                    first_bad = (done + i) as i64;
                                }
                            }
                        }
                    }
                    if name == "play" {
                        dumped.extend_from_slice(&out[0]);
                    }
                    done += n;
                    steady += 1;
                }
                counts.insert(name.to_string(), (bad, nonzero, first_bad));
            };
            run_pass("play", &regions, Some(playing));
            run_pass(
                "stopped",
                &regions,
                Some(clap_sys::events::CLAP_TRANSPORT_HAS_SECONDS_TIMELINE),
            );
            run_pass(
                "no_seconds",
                &regions,
                Some(clap_sys::events::CLAP_TRANSPORT_IS_PLAYING),
            );
            run_pass("no_transport", &regions, None);
            // the host takes the last clip away: silence over its span, the others play on
            ((*riface).removePlaybackRegion.expect("removePlaybackRegion"))(
                rref,
                *state.regions.last().expect("a region"),
            );
            let kept = &regions[..regions.len() - 1];
            run_pass("after_remove", kept, Some(playing));
            // the instance without the role passes its input through, with the transport playing too
            let mut pass_bad = 0usize;
            let mut done = 0usize;
            while done < total {
                let n = frames.min(total - done);
                let mut inp: Vec<Vec<f32>> = vec![(0..n).map(|i| ((done + i) % 977) as f32 / 977.0 - 0.25).collect()];
                let mut out: Vec<Vec<f32>> = vec![vec![9.0; n]];
                render_call(
                    passer,
                    done as i64,
                    &mut inp,
                    &mut out,
                    Some((playing, done as f64 / rate)),
                );
                pass_bad += out[0]
                    .iter()
                    .zip(inp[0].iter())
                    .filter(|(a, b)| a.to_bits() != b.to_bits())
                    .count();
                done += n;
            }
            for pl in [renderer, passer] {
                ((*pl).stop_processing.expect("stop_processing"))(pl);
                ((*pl).deactivate.expect("deactivate"))(pl);
            }
            // let the worker write its rows
            pump_for(inst, 600);
            if early {
                // the row of the wait of `activate` is written at a wake of the worker (none with the fault `no-wait`)
                let until = Instant::now() + Duration::from_secs(3);
                while report_row_count("activate_wait") < 1 && Instant::now() < until {
                    pump_for(inst, 100);
                }
            }
            for pl in [renderer, passer] {
                ((*pl).destroy.expect("destroy"))(pl);
            }
            let get = |k: &str| counts.get(k).copied().unwrap_or((usize::MAX, usize::MAX, -1));
            let play = get("play");
            let row: Vec<String> = counts
                .iter()
                .map(|(k, (bad, nz, first))| {
                    format!("\"{k}\":{{\"mismatches\":{bad},\"nonzero\":{nz},\"first_mismatch\":{first}}}")
                })
                .collect();
            let after = get("after_remove");
            let ok = play.0 == 0
                && play.1 > 0
                && get("stopped") == (0, 0, -1)
                && get("no_seconds") == (0, 0, -1)
                && get("no_transport") == (0, 0, -1)
                && after.0 == 0
                && after.1 > 0
                && after.1 < play.1
                && pass_bad == 0;
            if let Some(path) = &dump {
                let raw: Vec<u8> = dumped.iter().flat_map(|v| v.to_le_bytes()).collect();
                std::fs::write(path, raw).map_err(|e| format!("render: {path}: {e}"))?;
            }
            println!(
            "{{\"event\":\"render\",\"clips\":{},\"frames\":{frames},\"out_channels\":{n_out},\"samples\":{total},\"activate_ms\":{activate_ms},\"passes\":{{{}}},\"passthrough_mismatches\":{pass_bad},\"ok\":{ok}}}",
            regions.len(),
            row.join(",")
        );
            if ok {
                Ok(())
            } else {
                Err("render: the output differs from the source audio".into())
            }
        }
    })();
    match rc {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

fn run_blocks(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    if files.is_empty() {
        eprintln!("blocks: no --files");
        return 64;
    }
    let frames = args_value(rest, "--frames")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(FRAMES);
    let max_blocks = args_value(rest, "--blocks")
        .and_then(|v| v.parse::<usize>().ok())
        // the event file is the normal end of the loop (the report of the finished
        // analysis); the cap is only the belt: the loop runs far faster than real time,
        // so a cap in blocks would cut the run before the analysis is done
        .unwrap_or(20_000_000);
    let wait_file = std::env::var("DS_ARA_OUT").ok().filter(|s| !s.is_empty());

    let state = Box::into_raw(Box::new(HostState {
        sources: Vec::new(),
        writers: Vec::new(),
        loaded: Vec::new(),
        regions: Vec::new(),
        ..Default::default()
    }));
    unsafe {
        let lib = match load(bundle) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        // the document and the analysis request first: the job runs on the plugin's own
        // threads while the blocks are processed below
        let inst = match make_controller(&lib, state) {
            Ok(dc) => dc,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let dc = iface_of(inst);
        let dc_ref = dc_ref_of(inst);
        if let Some(f) = dc.beginEditing {
            f(dc_ref);
        }
        let pairs = match add_sources(inst, state, files) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        for (i, (_, modification)) in pairs.iter().enumerate() {
            add_regions(inst, state, i, *modification, &full_regions(&*state, i));
        }
        if let Some(f) = dc.endEditing {
            f(dc_ref);
        }
        let types = [kARAContentTypeNotes as ARAContentType];
        for (src, _) in &pairs {
            (dc.enableAudioSourceSamplesAccess
                .expect("enableAudioSourceSamplesAccess"))(dc_ref, *src, 1);
            (dc.requestAudioSourceContentAnalysis
                .expect("requestAudioSourceContentAnalysis"))(dc_ref, *src, types.len(), types.as_ptr());
        }

        // the CLAP plugin instance for the audio blocks
        let plugin = match clap_plugin_of(&lib) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let entry = lib.entry;
        if !((*plugin).activate.expect("activate"))(plugin, SAMPLE_RATE, 64, 4096) {
            eprintln!("activate refused");
            return 2;
        }
        if !((*plugin).start_processing.expect("start_processing"))(plugin) {
            eprintln!("start_processing refused");
            return 2;
        }
        let mut input_data: Vec<f32> = vec![0.0; frames];
        let mut output_data: Vec<f32> = vec![0.0; frames];
        let in_buf = clap_sys::audio_buffer::clap_audio_buffer {
            data32: &mut input_data.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 1,
            latency: 0,
            constant_mask: 0,
        };
        let mut out_buf = clap_sys::audio_buffer::clap_audio_buffer {
            data32: &mut output_data.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 1,
            latency: 0,
            constant_mask: 0,
        };
        let in_events = clap_sys::events::clap_input_events {
            ctx: std::ptr::null_mut(),
            size: Some(in_events_size),
            get: Some(in_events_get),
        };
        let out_events = clap_sys::events::clap_output_events {
            ctx: std::ptr::null_mut(),
            try_push: Some(out_events_try_push),
        };
        let budget = Duration::from_secs_f64(frames as f64 / SAMPLE_RATE);
        let (mut blocks, mut overruns, mut worst) = (0usize, 0usize, Duration::ZERO);
        let mut saw_event_file = wait_file
            .as_deref()
            .map(std::path::Path::new)
            .map(|p| p.exists())
            .unwrap_or(true);
        // the wall-clock bound: a hung analysis must end the loop with rc 2, not spin
        let deadline = Instant::now() + Duration::from_secs(120);
        while blocks < max_blocks {
            let process = clap_process {
                steady_time: blocks as i64,
                frames_count: frames as u32,
                transport: std::ptr::null(),
                audio_inputs: &in_buf,
                audio_outputs: &mut out_buf,
                audio_inputs_count: 1,
                audio_outputs_count: 1,
                in_events: &in_events,
                out_events: &out_events,
            };
            let t0 = Instant::now();
            let _ = ((*plugin).process.expect("process"))(plugin, &process);
            let took = t0.elapsed();
            if took > worst {
                worst = took;
            }
            if took > budget {
                overruns += 1;
            }
            blocks += 1;
            if let Some(f) = &wait_file {
                if std::path::Path::new(f).exists() {
                    saw_event_file = true;
                    break;
                }
            } else if blocks >= 4096 {
                break;
            }
            if Instant::now() > deadline {
                break;
            }
        }
        ((*plugin).stop_processing.expect("stop_processing"))(plugin);
        ((*plugin).deactivate.expect("deactivate"))(plugin);
        ((*plugin).destroy.expect("destroy"))(plugin);
        ((*entry).deinit.expect("deinit"))();
        let budget_us = (budget.as_secs_f64() * 1e6).round() as u64;
        let worst_us = (worst.as_secs_f64() * 1e6).round() as u64;
        println!(
            "{{\"event\":\"blocks\",\"blocks\":{blocks},\"frames\":{frames},\"sample_rate\":{SAMPLE_RATE},\"overruns\":{overruns},\"worst_block_us\":{worst_us},\"budget_us\":{budget_us},\"event_file\":{saw_event_file}}}"
        );
        if overruns == 0 && saw_event_file {
            0
        } else {
            2
        }
    }
}

unsafe extern "C" fn in_events_size(_list: *const clap_sys::events::clap_input_events) -> u32 {
    0
}
unsafe extern "C" fn in_events_get(
    _list: *const clap_sys::events::clap_input_events,
    _index: u32,
) -> *const clap_sys::events::clap_event_header {
    std::ptr::null()
}
unsafe extern "C" fn out_events_try_push(
    _list: *const clap_sys::events::clap_output_events,
    _event: *const clap_sys::events::clap_event_header,
) -> bool {
    false
}
