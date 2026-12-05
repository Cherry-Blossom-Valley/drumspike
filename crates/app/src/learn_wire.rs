//! #610: the copies of Learn marks on the wire. `learn.row` holds the feature vectors of the copied examples (`fps`, `atk`).
//! They are 141 KB per file at 63 examples, and no page reads a number of them. Every answer that carries a `learn` object
//! (and the track list) therefore shows each entry LIGHT: `{id, from, kind, at, n, dim, ref}`. The full entry stays in the
//! document and in the store of the open project. `ref` is the content id of the full entry (SHA-256, 32 hex digits).
//! The page sends a light entry back (the undo and redo of a Learn step), and [`LearnStore::expand`] puts the stored full
//! entry in its place. No audio is read and no vector is measured, so an undo gives the old bytes of the project.
//!
//! A full entry (an agent, an old page) is accepted and stored as sent. An unknown `ref` is a 409 and nothing is stored.
//! The store lives as long as the open project and drops no entry: the page's undo stack may need any of them. It grows by
//! about 2.2 KB per copied example, and peers with equal vectors share one entry.
//! A `learn` object without `row` passes through both functions unchanged, so the standalone answers keep their bytes.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::error::AppError;

/// The text of the 409 for a `ref` the service does not hold. The page shows its own line for it.
pub const GONE: &str = "the Learn data of the DAW track is no longer in memory";

/// The full `learn.row` entries of one open project, by content id.
#[derive(Default)]
pub struct LearnStore {
    entries: Mutex<HashMap<String, Value>>,
}

/// Feed a value into the hash: a tag per type, strings and keys with their length, numbers as their exact bits. Equal content
/// (as parsed) gives equal bytes, and no JSON text is made (#610: the text of 63 vectors cost about 0.4 ms an entry).
fn feed(h: &mut Sha256, v: &Value) {
    match v {
        Value::Null => h.update([0]),
        Value::Bool(b) => h.update([1, u8::from(*b)]),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                h.update([2]);
                h.update(i.to_le_bytes());
            } else if let Some(u) = n.as_u64() {
                h.update([3]);
                h.update(u.to_le_bytes());
            } else {
                h.update([4]);
                h.update(n.as_f64().unwrap_or(f64::NAN).to_bits().to_le_bytes());
            }
        }
        Value::String(s) => {
            h.update([5]);
            h.update((s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        }
        Value::Array(a) => {
            h.update([6]);
            h.update((a.len() as u64).to_le_bytes());
            a.iter().for_each(|x| feed(h, x));
        }
        Value::Object(m) => {
            h.update([7]);
            h.update((m.len() as u64).to_le_bytes());
            for (k, x) in m {
                h.update((k.len() as u64).to_le_bytes());
                h.update(k.as_bytes());
                feed(h, x);
            }
        }
    }
}

/// The content id of a full entry: the first 32 hex digits of the SHA-256 of its content.
fn ref_of(entry: &Value) -> String {
    let mut h = Sha256::new();
    feed(&mut h, entry);
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn is_full(e: &Value) -> bool {
    e.get("fps").is_some_and(Value::is_array)
}

impl std::fmt::Debug for LearnStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LearnStore({} entries)", self.size().0) // never the vectors
    }
}

impl LearnStore {
    /// The wire form of a `learn` object: each full `row` entry is kept in the store and shown light. An object without a
    /// `row`, and an entry that is already light or has no `fps` list, pass through unchanged.
    #[must_use]
    pub fn light(&self, mut learn: Value) -> Value {
        let Some(row) = learn.get_mut("row").and_then(Value::as_array_mut) else {
            return learn;
        };
        let mut store = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for e in row.iter_mut().filter(|e| is_full(e)) {
            let fps = e["fps"].as_array().map_or(&[][..], Vec::as_slice);
            let (n, dim) = (fps.len(), fps.first().and_then(Value::as_array).map_or(0, Vec::len));
            let id = ref_of(e);
            let mut l = Map::new();
            for k in ["id", "from", "kind", "at"] {
                if let Some(v) = e.get(k) {
                    l.insert(k.into(), v.clone());
                }
            }
            l.insert("n".into(), n.into());
            l.insert("dim".into(), dim.into());
            l.insert("ref".into(), id.clone().into());
            let full = std::mem::replace(e, Value::Object(l));
            store.entry(id).or_insert(full);
        }
        learn
    }

    /// The stored form of a `learn` object that the page sent: each light entry becomes the stored full entry. All or
    /// nothing: an error means nothing was changed.
    ///
    /// # Errors
    ///
    /// A 409 for a `ref` the store does not hold ([`GONE`]); a 400 when `id`, `from`, `kind`, `at`, `n` or `dim` of a light
    /// entry differ from the stored entry (the page changed it: it must send `fps`).
    pub fn expand(&self, learn: &Value) -> Result<Value, AppError> {
        let mut out = learn.clone();
        let Some(row) = out.get_mut("row").and_then(Value::as_array_mut) else {
            return Ok(out);
        };
        let store = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for e in row
            .iter_mut()
            .filter(|e| e.as_object().is_some_and(|o| !o.contains_key("fps")))
        {
            let Some(r) = e.get("ref").and_then(Value::as_str) else {
                continue;
            };
            let Some(full) = store.get(r) else {
                return Err(AppError::conflict(format!("{GONE} ({r})")));
            };
            let same = ["id", "from", "kind", "at"]
                .iter()
                .all(|k| e.get(*k).is_none_or(|v| Some(v) == full.get(*k)))
                && e.get("n")
                    .is_none_or(|n| n.as_u64() == full["fps"].as_array().map(|a| a.len() as u64))
                && e.get("dim")
                    .is_none_or(|d| d.as_u64() == full["fps"].get(0).and_then(Value::as_array).map(|a| a.len() as u64));
            if !same {
                return Err(AppError::bad(format!(
                    "`learn.row` entry {r}: it differs from the stored copy; send its `fps` to change it"
                )));
            }
            *e = full.clone();
        }
        Ok(out)
    }

    /// The number of entries and their JSON bytes (a measure for the tests).
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let s = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (s.len(), s.values().map(|v| v.to_string().len()).sum())
    }
}
