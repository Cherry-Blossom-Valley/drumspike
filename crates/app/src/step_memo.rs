//! #959: the results of the slow passes of the session steps, kept between the analysis jobs of one service: the
//! re-detection of the cross-track bleed rule and of the ghost gate, the two measures of the tom bleed rule, and what
//! the flam rule reads from the attack envelopes (never the envelopes). A
//! later job whose audio, hits and settings of a pass did not change takes the kept result (a removed hat leaves the
//! toms and the snares as they were). The steps themselves run in every job: only these pure calls of the core are
//! answered from here.
//!
//! The key of a pass is a SHA-256 over every argument of the call. A signal goes in as a digest of its samples (not
//! a path, a size or a time). The store holds no audio and is bounded by [`BUDGET_BYTES`]; the entry that was used
//! longest ago leaves first.

use std::any::Any;
use std::sync::{Arc, Mutex, Weak};

use drumspike_core::detect::attribution::AttributionError;
use drumspike_core::detect::flam::{FlamParams, Second};
use drumspike_core::detect::onset::{self, Candidate, OnsetError, OnsetHit, OnsetParams};
use drumspike_core::detect::tom_bleed::{
    PairMic, SourceMic, TomBleed, TomBleedParams, TomMic, tom_bleed_with, tom_pairs,
};
use drumspike_core::refine::RefineRule;
use drumspike_core::rules::{ResearchOverrides, RuleSet};
use sha2::{Digest, Sha256};

use crate::media::Decoded;
use crate::registry::lock;

/// The most bytes the kept results use together.
pub(crate) const BUDGET_BYTES: usize = 16 * 1024 * 1024;

/// The samples one part of a signal digest covers.
const CHUNK: usize = 1 << 20;

/// The most threads one signal digest uses.
const DIGEST_WORKERS: usize = 4;

pub(crate) type Key = [u8; 32];

type Kept = Arc<dyn Any + Send + Sync>;

/// What a re-detection pass answers.
pub(crate) type Onsets = (Vec<OnsetHit>, Vec<Candidate>, f32);

/// What the flam rule reads from one target's own audio and hits.
#[derive(Clone)]
pub(crate) struct FlamPass {
    pub(crate) late_db: Option<f64>,
    pub(crate) share: Option<f64>,
    /// The second strokes with no source (`bleed` false); empty on a late-peaking mic.
    pub(crate) strokes: Vec<Second>,
}

/// What one source says about the strokes of a [`FlamPass`].
#[derive(Clone)]
pub(crate) struct FlamSource {
    /// Its transfer gain into the target; `None`: it takes no part.
    pub(crate) gain: Option<f64>,
    /// Per stroke: the source explains it.
    pub(crate) bleed: Vec<bool>,
}

/// The SHA-256 of a key: every part goes in with its length, so no two lists of parts give the same bytes.
struct KeyHash(Sha256);

impl KeyHash {
    fn new(pass: &str) -> KeyHash {
        let mut h = KeyHash(Sha256::new());
        h.part(pass.as_bytes());
        h
    }

    fn part(&mut self, bytes: &[u8]) {
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }

    fn done(self) -> Key {
        self.0.finalize().into()
    }
}

/// The digest of a signal: its rate, its length and the SHA-256 of each [`CHUNK`] of samples (on a few threads).
fn signal_digest(x: &[f32], sr: u32) -> Key {
    let chunks: Vec<&[f32]> = x.chunks(CHUNK).collect();
    let one = |chunk: &[f32]| -> Key {
        let mut h = Sha256::new();
        let mut buf = [0u8; 4 * 4096];
        for part in chunk.chunks(4096) {
            for (b, s) in buf.as_chunks_mut::<4>().0.iter_mut().zip(part) {
                *b = s.to_le_bytes();
            }
            h.update(&buf[..4 * part.len()]);
        }
        h.finalize().into()
    };
    let per_worker = chunks.len().div_ceil(DIGEST_WORKERS).max(1);
    let parts: Vec<Key> = std::thread::scope(|s| {
        let workers: Vec<_> = chunks
            .chunks(per_worker)
            .map(|own| s.spawn(move || own.iter().map(|c| one(c)).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    let mut h = KeyHash::new("signal");
    h.part(&sr.to_le_bytes());
    h.part(&(x.len() as u64).to_le_bytes());
    for p in &parts {
        h.part(p);
    }
    h.done()
}

struct Entry {
    key: Key,
    bytes: usize,
    value: Kept,
}

/// The kept passes of a service.
#[derive(Default)]
pub(crate) struct StepMemo {
    /// The one used last at the end.
    entries: Mutex<Vec<Entry>>,
    /// The digests of the decodes that still live, so a job hashes a held file once.
    digests: Mutex<Vec<(Weak<Decoded>, Key)>>,
    /// The passes answered from the store (for the tests).
    #[cfg(test)]
    pub(crate) reused: std::sync::atomic::AtomicUsize,
    /// The comparison run of the tests: nothing is answered from the store.
    #[cfg(test)]
    pub(crate) off: std::sync::atomic::AtomicBool,
}

impl StepMemo {
    fn digest(&self, dec: &Arc<Decoded>) -> Key {
        let weak = Arc::downgrade(dec);
        // a `Weak` keeps the address of its decode taken, so an equal pointer is the same decode
        if let Some((_, key)) = lock(&self.digests).iter().find(|(w, _)| w.ptr_eq(&weak)) {
            return *key;
        }
        let key = signal_digest(&dec.samples, dec.sr);
        let mut digests = lock(&self.digests);
        digests.retain(|(w, _)| w.strong_count() > 0);
        digests.push((weak, key));
        key
    }

    fn get<T: Clone + 'static>(&self, key: &Key) -> Option<T> {
        #[cfg(test)]
        if self.off.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let mut entries = lock(&self.entries);
        let at = entries.iter().position(|e| &e.key == key)?;
        let entry = entries.remove(at);
        let found = entry.value.downcast_ref::<T>().cloned();
        entries.push(entry);
        #[cfg(test)]
        self.reused.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        found
    }

    fn put(&self, key: Key, bytes: usize, value: Kept) {
        let mut entries = lock(&self.entries);
        entries.retain(|e| e.key != key);
        entries.push(Entry { key, bytes, value });
        let mut total: usize = entries.iter().map(|e| e.bytes).sum();
        while total > BUDGET_BYTES && !entries.is_empty() {
            total -= entries.remove(0).bytes;
        }
    }

    /// The key of a target's [`FlamPass`]: its audio, the hits the rule looks at, the parameters and the placement.
    pub(crate) fn flam_key(
        &self,
        dec: &Arc<Decoded>,
        hits: &[f64],
        p: &FlamParams,
        version: u32,
        rule: RefineRule,
    ) -> Key {
        let mut h = KeyHash::new("flam");
        h.part(&self.digest(dec));
        h.part(format!("{p:?}|{version}|{rule:?}").as_bytes());
        h.part(format!("{hits:?}").as_bytes());
        h.done()
    }

    /// The key of a [`FlamSource`]: everything of the target's pass, and the source's audio.
    pub(crate) fn flam_source_key(&self, pass: &Key, source: &Arc<Decoded>) -> Key {
        let mut h = KeyHash::new("flam-source");
        h.part(pass);
        h.part(&self.digest(source));
        h.done()
    }

    pub(crate) fn flam_pass(&self, key: &Key) -> Option<FlamPass> {
        self.get(key)
    }

    pub(crate) fn keep_flam_pass(&self, key: Key, pass: &FlamPass) {
        let bytes = 1024 + pass.strokes.len() * size_of::<Second>();
        self.put(key, bytes, Arc::new(pass.clone()));
    }

    pub(crate) fn flam_source(&self, key: &Key) -> Option<FlamSource> {
        self.get(key)
    }

    pub(crate) fn keep_flam_source(&self, key: Key, source: &FlamSource) {
        self.put(key, 1024 + source.bleed.len(), Arc::new(source.clone()));
    }

    /// [`onset::detect_onsets_and_cands_excluding`], or with `soft`
    /// [`onset::detect_onsets_and_cands_soft_excluding`], on `dec`.
    pub(crate) fn onsets(
        &self,
        soft: bool,
        dec: &Arc<Decoded>,
        p: &OnsetParams,
        exclude: &[usize],
        rules: &RuleSet,
        research: &ResearchOverrides,
    ) -> Result<Onsets, OnsetError> {
        let mut h = KeyHash::new(if soft { "onsets-soft" } else { "onsets" });
        h.part(&self.digest(dec));
        h.part(format!("{p:?}|{rules:?}|{research:?}").as_bytes());
        h.part(format!("{exclude:?}").as_bytes());
        let key = h.done();
        if let Some(found) = self.get::<Onsets>(&key) {
            return Ok(found);
        }
        let detect = if soft {
            onset::detect_onsets_and_cands_soft_excluding
        } else {
            onset::detect_onsets_and_cands_excluding
        };
        let out = detect(&dec.samples, dec.sr, p, exclude, rules, research)?;
        let bytes = 4096 + out.0.capacity() * size_of::<OnsetHit>() + out.1.capacity() * size_of::<Candidate>();
        self.put(key, bytes, Arc::new(out.clone()));
        Ok(out)
    }

    /// [`tom_bleed_with`]; `toms` and `sources` pair each mic with the decode its signal borrows.
    pub(crate) fn tom_bleed(
        &self,
        toms: &[(TomMic, &Arc<Decoded>)],
        sources: &[(SourceMic, &Arc<Decoded>)],
        sr: u32,
        p: &TomBleedParams,
    ) -> Result<TomBleed, AttributionError> {
        let mut h = KeyHash::new("tom-bleed");
        h.part(format!("{sr}|{p:?}|{}", toms.len()).as_bytes());
        let mut hits = 0;
        for (m, dec) in toms {
            // every field by name: a new one does not compile until it is in the key
            let TomMic {
                drum,
                signal: _,
                hits: at,
            } = m;
            h.part(&self.digest(dec));
            h.part(drum.as_bytes());
            h.part(format!("{at:?}").as_bytes());
            hits += at.len();
        }
        for (m, dec) in sources {
            let SourceMic {
                kind,
                signal: _,
                hits: at,
            } = m;
            h.part(&self.digest(dec));
            h.part(format!("{kind:?}|{at:?}").as_bytes());
        }
        let key = h.done();
        if let Some(found) = self.get::<TomBleed>(&key) {
            return Ok(found);
        }
        let mics: Vec<TomMic> = toms.iter().map(|(m, _)| m.clone()).collect();
        let srcs: Vec<SourceMic> = sources.iter().map(|(m, _)| m.clone()).collect();
        let out = tom_bleed_with(&mics, &srcs, sr, p)?;
        // per hit: the excess, the marks and their names, and the excess over the sources
        self.put(key, 4096 + hits * 256, Arc::new(out.clone()));
        Ok(out)
    }

    /// [`tom_pairs`]; `mics` pairs each mic with the decode its signal borrows.
    pub(crate) fn tom_pairs(&self, mics: &[(PairMic, &Arc<Decoded>)], sr: u32, p: &TomBleedParams) -> Vec<Vec<bool>> {
        let mut h = KeyHash::new("tom-pairs");
        h.part(format!("{sr}|{p:?}").as_bytes());
        for (m, dec) in mics {
            let PairMic {
                drum,
                signal: _,
                times,
                output,
                target,
                guarded,
            } = m;
            h.part(&self.digest(dec));
            h.part(drum.as_bytes());
            h.part(format!("{times:?}|{output:?}|{target:?}|{guarded}").as_bytes());
        }
        let key = h.done();
        if let Some(found) = self.get::<Vec<Vec<bool>>>(&key) {
            return found;
        }
        let input: Vec<PairMic> = mics.iter().map(|(m, _)| m.clone()).collect();
        let out = tom_pairs(&input, sr, p);
        let bytes = 4096 + out.iter().map(Vec::capacity).sum::<usize>();
        self.put(key, bytes, Arc::new(out.clone()));
        out
    }
}

#[cfg(test)]
mod tests;
