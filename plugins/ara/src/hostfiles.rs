//! The folder of the DAW session (#1042): where the audio files of a drag go.
//!
//! A DAW that gets an audio file by drag may LINK it where it is (it copies only a file of another format). A file in the
//! cache of the plugin then goes offline when the cache is cleared. So an audio file of a drag goes into the session of the
//! DAW: into its folder `Audio Files` when the session has one, else into a folder `Drum Spike` inside the session folder.
//!
//! ARA gives a plugin no path of the session. But the plugin runs inside the host, and a host holds its session file (and
//! the audio of its tracks) open: the open files of this process name the session folder. Nothing is read from them.
//! A host that runs the plugin in another process shows no session file: then the folder is `Music/Drum Spike/Dragged`
//! of the user (never a cache), or, in a run whose cache the environment chose (a test run), the cache as before.
use std::path::{Path, PathBuf};

/// The folder of the session's own audio files, as Pro Tools and Logic name it.
pub const AUDIO_FILES: &str = "Audio Files";
/// The folder the plugin makes inside a session folder that has no [`AUDIO_FILES`].
pub const OWN_FOLDER: &str = "Drum Spike";
/// File extensions of a session file, and of a session that is a bundle (a folder with that extension).
const SESSION_EXT: [&str; 4] = ["ptx", "ptf", "luna", "logicx"];
const AUDIO_EXT: [&str; 4] = ["wav", "aif", "aiff", "bwf"];

/// How the folder of a drag was found (a word of the report).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// `Audio Files` of the session.
    AudioFiles,
    /// `Drum Spike` inside the session folder.
    OwnFolder,
    /// No session found: the user's `Music/Drum Spike/Dragged`.
    Music,
    /// No session found in a run with a chosen cache: the cache folder.
    Cache,
}

impl How {
    pub fn word(self) -> &'static str {
        match self {
            How::AudioFiles => "audio-files",
            How::OwnFolder => "own-folder",
            How::Music => "music",
            How::Cache => "cache",
        }
    }
}

/// The paths of the open files of this process. No file is read; a descriptor without a path is left out.
pub fn open_paths() -> Vec<PathBuf> {
    if let Ok(list) = crate::test_switch("DS_ARA_HOST_FILES") {
        return list.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let mut out = Vec::new();
    // SAFETY: a plain libc call without arguments
    let max = unsafe { libc::getdtablesize() }.clamp(0, 65536);
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    for fd in 0..max {
        // SAFETY: `F_GETPATH` writes at most `PATH_MAX` bytes into the buffer; a closed descriptor answers -1
        let rc = unsafe { libc::fcntl(fd, libc::F_GETPATH, buf.as_mut_ptr()) };
        if rc == -1 {
            continue;
        }
        let len = buf.iter().position(|b| *b == 0).unwrap_or(0);
        if let Ok(s) = std::str::from_utf8(&buf[..len]) {
            if s.starts_with('/') && s.len() > 1 {
                out.push(PathBuf::from(s));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn ext_in(p: &Path, list: &[&str]) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A path that is never a session: inside an application, a library or a cache, or a system place.
fn foreign(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.contains(".app/")
        || s.contains("/Library/")
        || s.contains("/Caches/")
        || ["/System/", "/usr/", "/private/etc/", "/etc/", "/dev/", "/Applications/"]
            .iter()
            .any(|pre| s.starts_with(pre))
}

/// The session folder that the open files name, when exactly one is named. Pure: `paths` are the open files.
///
/// 1. A session file (`x.ptx`), or a file inside a session bundle (`x.logicx/...`): the folder that holds it.
/// 2. Else an audio file inside a folder `Audio Files`: the folder above.
///
/// Several different folders: the one that also has an open audio file below it; else none (the plugin does not guess).
pub fn session_dir_from(paths: &[PathBuf]) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    fn add(found: &mut Vec<PathBuf>, d: Option<&Path>) {
        if let Some(d) = d.filter(|d| d.parent().is_some()) {
            if !found.iter().any(|f| f == d) {
                found.push(d.to_path_buf());
            }
        }
    }
    for p in paths.iter().filter(|p| p.is_absolute() && !foreign(p)) {
        // the outermost component with a session extension: the file itself, or the bundle the file is in
        let mut at = Some(p.as_path());
        let mut top: Option<&Path> = None;
        while let Some(a) = at {
            if ext_in(a, &SESSION_EXT) {
                top = Some(a);
            }
            at = a.parent();
        }
        add(&mut found, top.and_then(Path::parent));
    }
    if found.is_empty() {
        for p in paths
            .iter()
            .filter(|p| p.is_absolute() && !foreign(p) && ext_in(p, &AUDIO_EXT))
        {
            let dir = p.parent();
            if dir.and_then(Path::file_name).is_some_and(|n| n == AUDIO_FILES) {
                add(&mut found, dir.and_then(Path::parent));
            }
        }
    }
    match found.len() {
        0 => None,
        1 => found.pop(),
        _ => {
            let with_audio: Vec<&PathBuf> = found
                .iter()
                .filter(|d| paths.iter().any(|p| ext_in(p, &AUDIO_EXT) && p.starts_with(d)))
                .collect();
            (with_audio.len() == 1).then(|| with_audio[0].clone())
        }
    }
}

/// The folder for the audio files of a drag inside the session folder `session`: its `Audio Files` when that is a folder,
/// else `Drum Spike` (made by the caller).
pub fn audio_dir_in(session: &Path, is_dir: &dyn Fn(&Path) -> bool) -> (PathBuf, How) {
    let audio = session.join(AUDIO_FILES);
    if is_dir(&audio) {
        (audio, How::AudioFiles)
    } else {
        (session.join(OWN_FOLDER), How::OwnFolder)
    }
}

thread_local! {
    /// For the unit tests of a take: the open files of "the host" on this thread.
    static TEST_PATHS: std::cell::RefCell<Option<Vec<PathBuf>>> = const { std::cell::RefCell::new(None) };
}

/// For a unit test: the open files the next calls on this thread see (`None`: the real ones).
pub fn set_test_paths(paths: Option<Vec<PathBuf>>) {
    TEST_PATHS.with(|t| *t.borrow_mut() = paths);
}

/// Where the audio files of a drag go. `cache_dragged` is the folder inside the cache (the place before #1042).
/// The folder is not made here.
pub fn drag_audio_dir(cache_dragged: &Path) -> (PathBuf, How) {
    let test = TEST_PATHS.with(|t| t.borrow().clone());
    // a unit test that names no open files keeps its files in its own cache folder (never in a folder of the user)
    if cfg!(test) && test.is_none() {
        return (cache_dragged.to_path_buf(), How::Cache);
    }
    let paths = test.unwrap_or_else(open_paths);
    if let Some(session) = session_dir_from(&paths) {
        return audio_dir_in(&session, &|p| p.is_dir());
    }
    // a cache that the environment chose is a test run: its files stay in its folder
    let chosen_cache = std::env::var_os("DS_ARA_CACHE").is_some_and(|v| !v.is_empty());
    // a unit test never writes into a folder of the user
    match std::env::var_os("HOME").filter(|h| !h.is_empty() && !chosen_cache && !cfg!(test)) {
        Some(home) => (
            PathBuf::from(home).join("Music").join(OWN_FOLDER).join("Dragged"),
            How::Music,
        ),
        None => (cache_dragged.to_path_buf(), How::Cache),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_session_file_names_its_folder() {
        let open = p(&[
            "/Applications/Host.app/Contents/Resources/x.ptx",
            "/Volumes/H/u/Library/Caches/DrumSpike/ARA/documents/a/audio/k.wav",
            "/Volumes/D/Song/Audio Files/Kick.wav",
            "/Volumes/D/Song/Song.ptx",
            "/Volumes/D/Song/WaveCache.wfm",
        ]);
        assert_eq!(session_dir_from(&open), Some(PathBuf::from("/Volumes/D/Song")));
    }

    #[test]
    fn a_file_inside_a_session_bundle_names_the_folder_of_the_bundle() {
        let open = p(&["/Volumes/D/Proj/Proj.logicx/Alternatives/000/ProjectData"]);
        assert_eq!(session_dir_from(&open), Some(PathBuf::from("/Volumes/D/Proj")));
        let open = p(&["/Volumes/D/S/S.luna/db/main.sqlite", "/Volumes/D/S/S.luna"]);
        assert_eq!(session_dir_from(&open), Some(PathBuf::from("/Volumes/D/S")));
    }

    #[test]
    fn without_a_session_file_an_audio_file_in_audio_files_names_the_folder_above() {
        let open = p(&["/Volumes/D/Song/Audio Files/Kick.wav", "/Volumes/D/Other/take.wav"]);
        assert_eq!(session_dir_from(&open), Some(PathBuf::from("/Volumes/D/Song")));
    }

    #[test]
    fn nothing_or_two_sessions_without_a_decision_give_no_folder() {
        assert_eq!(
            session_dir_from(&p(&["/Volumes/D/take.wav", "/private/etc/hosts"])),
            None
        );
        assert_eq!(
            session_dir_from(&p(&["/Volumes/D/A/A.ptx", "/Volumes/D/B/B.ptx"])),
            None
        );
        // the session whose audio is open wins
        let open = p(&[
            "/Volumes/D/A/A.ptx",
            "/Volumes/D/B/B.ptx",
            "/Volumes/D/B/Audio Files/s.wav",
        ]);
        assert_eq!(session_dir_from(&open), Some(PathBuf::from("/Volumes/D/B")));
    }

    #[test]
    fn a_path_in_a_cache_a_library_or_an_application_is_never_a_session() {
        let open = p(&[
            "/Volumes/H/u/Library/Application Support/X/last.ptx",
            "/Volumes/H/u/Library/Caches/X/Audio Files/a.wav",
            "/Applications/Host.app/Contents/Demo/Demo.ptx",
        ]);
        assert_eq!(session_dir_from(&open), None);
    }

    #[test]
    fn audio_files_is_used_when_it_is_there_and_an_own_folder_when_not() {
        let s = Path::new("/Volumes/D/Song");
        assert_eq!(audio_dir_in(s, &|_| true), (s.join("Audio Files"), How::AudioFiles));
        assert_eq!(audio_dir_in(s, &|_| false), (s.join("Drum Spike"), How::OwnFolder));
    }
}
