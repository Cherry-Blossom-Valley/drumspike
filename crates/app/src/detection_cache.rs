//! #959: the detection results of the analysis jobs of one service, so that a later job does not detect an unchanged
//! track again. A host that hands over one drum track after the other gets one job per track, and each of them
//! analyses the tracks a session step can change once more.
//!
//! An entry holds what [`crate::jobs::DetectorSlot::analyze_kept`] answers for the built-in detector: the hits, the
//! detector record and the candidate list. It holds no audio. The key is a SHA-256 over everything that goes into
//! that call ([`input`], [`key`]): the decoded samples themselves (not a path, a size or a time), the rate, the role,
//! the mix mode, every parameter, the Learn of the track and the rules of the service. Everything after the detection
//! (the Learn filter, the loudness cut, the store, the session steps) runs in every job. A detector plugin is never
//! answered from here: its executable is not part of the key.
//!
//! The store is bounded by [`BUDGET_BYTES`]; the entry that was used longest ago leaves first.

use std::sync::Mutex;

use drumspike_core::analyze::{Analysis, AnalyzeParams};
use drumspike_core::detect::onset::Candidate;
use drumspike_core::refine::Hit;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::ServiceConfig;
use crate::jobs::DspKept;
use crate::registry::lock;

/// The most bytes the kept results use together (a track of 5 minutes is well under 1 MiB).
pub(crate) const BUDGET_BYTES: usize = 32 * 1024 * 1024;

/// A SHA-256 over the inputs of a detection.
pub(crate) type Key = [u8; 32];

/// One kept detection.
#[derive(Clone)]
pub(crate) struct Detection {
    /// The hits as the detector slot answered them.
    pub(crate) analysis: Analysis,
    /// The `detector` record.
    pub(crate) record: Value,
    /// The candidate list with its parameters.
    pub(crate) dsp: DspKept,
}

impl Detection {
    /// The bytes of the two lists and a fixed allowance for the rest.
    fn bytes(&self) -> usize {
        4096 + self.analysis.events.capacity() * size_of::<Hit>() + self.dsp.cands.capacity() * size_of::<Candidate>()
    }
}

/// The part of the key that the preparation of a track knows. `texts` are the role, the mix mode, the track's params
/// and its Learn; each goes in with its length, so no two lists give the same bytes.
pub(crate) fn input(samples: &[f32], sr: u32, texts: &[&str]) -> Key {
    let mut h = Sha256::new();
    h.update(sr.to_le_bytes());
    h.update((samples.len() as u64).to_le_bytes());
    let mut buf = [0u8; 4 * 4096];
    for chunk in samples.chunks(4096) {
        for (b, s) in buf.as_chunks_mut::<4>().0.iter_mut().zip(chunk) {
            *b = s.to_le_bytes();
        }
        h.update(&buf[..4 * chunk.len()]);
    }
    for t in texts {
        h.update((t.len() as u64).to_le_bytes());
        h.update(t.as_bytes());
    }
    h.finalize().into()
}

/// The key of a detection: [`input`], the parameters as the detector gets them (with the refine rule) and the
/// configuration of the service.
pub(crate) fn key(input: &Key, params: &AnalyzeParams, cfg: &ServiceConfig) -> Key {
    let mut h = Sha256::new();
    h.update(input);
    // the whole configuration, also the pins that only a session step reads: a new field is in the key at once
    h.update(format!("{params:?}|{cfg:?}").as_bytes());
    h.finalize().into()
}

/// The kept detections of a service, the one used last at the end.
#[derive(Default)]
pub(crate) struct DetectionCache {
    entries: Mutex<Vec<(Key, Detection)>>,
    /// The detections answered from the store (for the tests).
    #[cfg(test)]
    pub(crate) reused: std::sync::atomic::AtomicUsize,
    /// The comparison run of the tests: nothing is answered from the store.
    #[cfg(test)]
    pub(crate) off: std::sync::atomic::AtomicBool,
}

impl DetectionCache {
    pub(crate) fn get(&self, key: &Key) -> Option<Detection> {
        #[cfg(test)]
        if self.off.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let mut entries = lock(&self.entries);
        let at = entries.iter().position(|(k, _)| k == key)?;
        let entry = entries.remove(at);
        let found = entry.1.clone();
        entries.push(entry);
        #[cfg(test)]
        self.reused.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(found)
    }

    pub(crate) fn put(&self, key: Key, detection: Detection) {
        let mut entries = lock(&self.entries);
        entries.retain(|(k, _)| *k != key);
        entries.push((key, detection));
        let mut bytes: usize = entries.iter().map(|(_, d)| d.bytes()).sum();
        while bytes > BUDGET_BYTES && !entries.is_empty() {
            bytes -= entries.remove(0).1.bytes();
        }
    }
}

#[cfg(test)]
mod tests;
