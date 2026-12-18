//! The state the plugin keeps in the ARA archive of the session: one JSON blob with a
//! version field, the archive ID, the document id, the events object of the project and
//! the notes of every source. The blob is what `storeObjectsToArchive` writes and what
//! `restoreObjectsFromArchive` reads; a restored process sets its notes from it, opens the
//! project folder of the stored document id with the stored events and decodes no file.
//!
//! Version 1 is the only version. M1b1 added two fields, `doc_id` (the document id, which
//! names the project folder) and `track` (the track name of a source); both are optional
//! on reading (`serde(default)`), so an archive of M1a loads: it has no document id, and
//! the restore makes a fresh one. A reader of M1a ignores the new fields (no field is
//! denied), so no version bump is needed; the committed fixture
//! `fixtures/archive-v1.ara` is an archive of M1a and a test loads it.

use serde::{Deserialize, Serialize};

/// The version of the blob the current plugin writes (a restore refuses another one).
pub const ARCHIVE_VERSION: i64 = 1;

/// The notes of one source: `(sample position in the source, volume 0..1)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchiveSource {
    /// The persistent ID of the ARA audio source.
    #[serde(rename = "persistent_id")]
    pub persistent_id: String,
    /// The name of the ARA audio source (the fallback key when the ID is missing).
    pub name: String,
    /// Sample rate of the source.
    pub sample_rate: f64,
    /// One note per event: the exact sample and the volume.
    pub notes: Vec<[f64; 2]>,
    /// The track of the source in the project (empty when the source was not analysed, and
    /// in an archive of M1a: the restore then derives it from the name).
    #[serde(default)]
    pub track: String,
    /// The events of the track are STALE: its last round ended with an error and the events
    /// are from an earlier round. After a restore the track needs a new analysis (an archive
    /// without the field loads as not stale).
    #[serde(default)]
    pub stale: bool,
    /// M1b10 (N10): everything the user set on the track record, as the service holds it (role,
    /// `role_source`, note, colour, detector parameters, mix, Learn data, layer, sampler ...), without the
    /// events (they are in `events`) and without what the plugin makes from the source (segments, source,
    /// rate, length). A restore puts it back and guesses nothing for such a track. Empty (and absent in the
    /// file) in an archive of an earlier plugin: the restore then guesses the role, as it always did. The
    /// version of the archive stays 1: the field is optional in both directions (an older plugin ignores it).
    #[serde(
        default,
        deserialize_with = "lenient_map",
        skip_serializing_if = "serde_json::Map::is_empty"
    )]
    pub settings: serde_json::Map<String, serde_json::Value>,
    /// M1b10 (R4): the sample count of the source when the archive was stored (0: not stored, an archive of an
    /// earlier plugin). A restore whose source has another count knows that the audio changed while the session
    /// was closed: the track is analysed again (the rule of a stale track), the hand edits stay.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sample_count: i64,
    /// F6 (#582): the hash (FNV-1a, 16 hex digits) of the samples the plugin read when the archive was stored
    /// (empty: not read in that session, or an archive of an earlier plugin). A restore that reads the audio again
    /// compares it: the same hash keeps the hits and the settings, another one makes a new analysis.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_hash: String,
    /// #678: the detected list of the track: the times (seconds) of the hits its last round gave and of the deletes
    /// that round carried. A time of the list with no hit in the events is a hit the user deleted; a round after the
    /// restore removes it again. Absent in an archive of an earlier plugin (the restore then takes the times of the
    /// stored events: only a delete made after the restore is known). Optional in both directions and read
    /// leniently (anything that is not a list of finite numbers is "none"); the version stays 1.
    #[serde(default, deserialize_with = "lenient_times", skip_serializing_if = "Option::is_none")]
    pub detected: Option<Vec<f64>>,
    /// #767: the detected copy of the hits of the track that the Compare switch shows (#745): `{"v": 1, "events": [...]}`, the hits of
    /// the last analysis without the hits of the user. Absent in an archive of an earlier plugin (the restore then has no copy and
    /// Compare is dim until the next analysis). Optional in both directions and read leniently (see [`compare_copy_from`]); the
    /// archive version stays 1, the copy has its own `v`.
    #[serde(
        default,
        deserialize_with = "lenient_compare",
        skip_serializing_if = "Option::is_none"
    )]
    pub compare: Option<serde_json::Value>,
}

/// #767: the version of the detected copy in `compare`.
pub const COMPARE_COPY_VERSION: i64 = 1;
/// #767: the most hits of one detected copy a restore takes (a hostile archive).
const COMPARE_COPY_MAX: usize = 1_000_000;

/// #767: the field `compare` of a source for these detected hits.
#[must_use]
pub fn compare_copy_to(events: &[serde_json::Value]) -> serde_json::Value {
    serde_json::json!({"v": COMPARE_COPY_VERSION, "events": events})
}

/// #767: the detected hits of a `compare` field, or `None` when it is absent, of another version, or damaged in any way (a hit that
/// is not an object with a finite time `t`): a copy that cannot be trusted is no copy, and nothing else of the archive is lost.
#[must_use]
pub fn compare_copy_from(field: Option<&serde_json::Value>) -> Option<Vec<serde_json::Value>> {
    let obj = field?.as_object()?;
    if obj.get("v")?.as_i64()? != COMPARE_COPY_VERSION {
        return None;
    }
    let list = obj.get("events")?.as_array()?;
    let sound = list.len() <= COMPARE_COPY_MAX
        && list.iter().all(|e| {
            e.get("t")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(f64::is_finite)
        });
    sound.then(|| list.clone())
}

/// #767: `compare` is read leniently like `settings`: anything that is not an object is "none".
fn lenient_compare<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<serde_json::Value>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        v @ serde_json::Value::Object(_) => Some(v),
        _ => None,
    })
}

/// #678: `detected` is read leniently like `settings`: a damaged field never makes the whole archive fail to parse.
fn lenient_times<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<f64>>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Array(a) => a
            .iter()
            .map(|v| v.as_f64().filter(|t| t.is_finite()))
            .collect::<Option<Vec<f64>>>(),
        _ => None,
    })
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// `settings` is read leniently (R2): `null`, a list or anything that is not an object is "no settings", so a
/// damaged field never makes the whole archive (the hits too) fail to parse.
fn lenient_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<serde_json::Map<String, serde_json::Value>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    })
}

/// #568: the marker list is read leniently like `settings`: anything that is not a list is "no
/// markers", so a damaged field never makes the whole archive fail to parse. The entries are
/// allow-listed on the restore (the rule of the service `markers_set`, plus the limits of a
/// hostile archive), never here: the field is a pass-through.
fn lenient_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<serde_json::Value>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Array(a) => a,
        _ => Vec::new(),
    })
}

/// #568: the tempo map is read leniently like the other document data: only an object is a map,
/// anything else (a string, a number, a list, `null`) is "none", so a damaged field never makes the
/// whole archive fail to parse. The map itself is validated on the restore.
fn lenient_tempo<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<serde_json::Value>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        v @ serde_json::Value::Object(_) => Some(v),
        _ => None,
    })
}

/// The blob.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchiveState {
    /// The version field of the archive (the gate: the archive carries one).
    pub version: i64,
    /// The document archive ID of the factory that wrote it.
    pub archive_id: String,
    /// The id of the document: the name of its project folder below the cache folder
    /// (empty in an archive of M1a).
    #[serde(default)]
    pub doc_id: String,
    /// The events object of the last analysis, as the service wrote it (`{track: [...]}`).
    #[serde(default)]
    pub events: serde_json::Map<String, serde_json::Value>,
    /// The notes of every source.
    #[serde(default)]
    pub sources: Vec<ArchiveSource>,
    /// M1d3 (#577): the export settings of the document (`formats`, `midi_mode`, `compensate`). Optional in both directions and
    /// read leniently (a value of another type is "none"); the version stays 1. `scope`, `track` and `dest` are never stored.
    /// Absent in an archive of an earlier plugin: the restore then keeps what the document holds, as before.
    #[serde(
        default,
        deserialize_with = "lenient_map",
        skip_serializing_if = "serde_json::Map::is_empty"
    )]
    pub export: serde_json::Map<String, serde_json::Value>,
    /// #568: the review markers of the document (the `markers` key of the project, entries with a
    /// numeric `t` and an optional string `note`; every other key of an entry is carried). The
    /// version stays 1. Optional in both directions and read leniently (a value of another type
    /// is "none"). The entries are allow-listed on the restore with the rule of the service
    /// `markers_set` plus the limits of a hostile archive: one damaged entry refuses the whole
    /// field (the service refuses the whole list too), and an empty or absent field keeps what
    /// the document holds.
    #[serde(default, deserialize_with = "lenient_list", skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<serde_json::Value>,
    /// #568: the row heights of the document (the `row_heights` key of the project, a track name to
    /// a positive factor). Optional in both directions and read leniently; the entries are
    /// allow-listed on the restore with the rule of `row_heights_set`, so one damaged entry
    /// refuses the whole field, and an empty or absent field keeps what the document holds.
    #[serde(
        default,
        deserialize_with = "lenient_map",
        skip_serializing_if = "serde_json::Map::is_empty"
    )]
    pub row_heights: serde_json::Map<String, serde_json::Value>,
    /// #568: the tempo map of the document (the `tempo_map` key of the project), UNTIL the tempo of
    /// the host replaces it (#560): the stored map is what the page held when the archive was
    /// written. Optional in both directions (absent: the restore keeps what the document holds, the
    /// default map in a new one). The map is validated on the restore with the same call the page
    /// makes, so a damaged map reads as "none" and nothing else is lost.
    #[serde(default, deserialize_with = "lenient_tempo", skip_serializing_if = "Option::is_none")]
    pub tempo_map: Option<serde_json::Value>,
}

/// Serialise the state.
#[must_use]
pub fn encode(state: &ArchiveState) -> Vec<u8> {
    serde_json::to_vec(state).unwrap_or_default()
}

/// Parse a blob.
///
/// # Errors
///
/// A message when the bytes are not an [`ArchiveState`] or carry another version.
pub fn decode(bytes: &[u8]) -> Result<ArchiveState, String> {
    let state: ArchiveState =
        serde_json::from_slice(bytes).map_err(|e| format!("the archive is not a Drum Spike ARA state: {e}"))?;
    if state.version != ARCHIVE_VERSION {
        return Err(format!(
            "the archive carries version {}, this plugin reads {ARCHIVE_VERSION}",
            state.version
        ));
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_round_trips_and_carries_the_version_field() {
        let mut events = serde_json::Map::new();
        events.insert(
            "kick".into(),
            serde_json::json!([{"t": 0.25, "v": 100}, {"t": 1.5, "v": 90}]),
        );
        let state = ArchiveState {
            version: ARCHIVE_VERSION,
            archive_id: "com.cherryblossomvalley.drumspike.ara.archive.v1".into(),
            doc_id: "0123456789abcdef".into(),
            events,
            export: serde_json::Map::new(),
            markers: Vec::new(),
            row_heights: serde_json::Map::new(),
            tempo_map: None,
            sources: vec![ArchiveSource {
                persistent_id: "id-1".into(),
                name: "kick.wav".into(),
                sample_rate: 48_000.0,
                notes: vec![[12_000.0, 0.78], [72_000.0, 0.7]],
                track: "kick".into(),
                stale: true,
                settings: serde_json::Map::new(),
                sample_count: 0,
                content_hash: String::new(),
                detected: Some(vec![0.25, 0.9, 1.5]),
                compare: None,
            }],
        };
        let bytes = encode(&state);
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(
            text.contains("\"version\":1"),
            "the archive carries a version field: {text}"
        );
        let back = decode(&bytes).unwrap();
        assert_eq!(back, state);
        assert_eq!(
            back.sources[0].detected.as_deref(),
            Some(&[0.25, 0.9, 1.5][..]),
            "#678: the detected list survives store and restore"
        );
        assert!(
            back.sources[0].stale,
            "the stale mark of a track survives store and restore"
        );
    }

    #[test]
    fn an_archive_of_m1a_without_document_id_and_track_loads() {
        let bytes = br#"{"version":1,"archive_id":"x","events":{"kick":[{"t":0.1,"v":90}]},
            "sources":[{"persistent_id":"p","name":"kick.wav","sample_rate":48000.0,"notes":[[4800.0,0.7]]}]}"#;
        let st = decode(bytes).unwrap();
        assert_eq!(st.doc_id, "");
        assert_eq!(st.sources[0].track, "");
        assert!(!st.sources[0].stale, "an archive without the mark loads as not stale");
        assert_eq!(st.sources[0].notes, vec![[4800.0, 0.7]]);
        assert_eq!(st.sources[0].detected, None, "and without a detected list");
    }

    /// #678: a damaged detected list is "none" and loses nothing else of the archive.
    #[test]
    fn a_damaged_detected_list_reads_as_none_and_the_archive_loads() {
        for bad in ["null", "7", "\"x\"", "{\"a\":1}", "[0.1,\"x\"]", "[0.1,null]"] {
            let text = format!(
                r#"{{"version":1,"archive_id":"x","events":{{"k":[{{"t":0.1}}]}},"sources":[{{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[],"detected":{bad}}}]}}"#
            );
            let st = decode(text.as_bytes()).unwrap_or_else(|e| panic!("{bad}: {e}"));
            assert_eq!(st.sources[0].detected, None, "{bad}");
            assert_eq!(st.events["k"][0]["t"], 0.1, "the hits stay: {bad}");
        }
        let ok = decode(br#"{"version":1,"archive_id":"x","events":{},"sources":[{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[],"detected":[0.5,1]}]}"#).unwrap();
        assert_eq!(ok.sources[0].detected, Some(vec![0.5, 1.0]));
    }

    #[test]
    fn the_committed_fixture_of_m1a_loads() {
        let st = decode(include_bytes!("../fixtures/archive-v1.ara")).unwrap();
        assert_eq!(st.version, 1);
        assert_eq!(st.doc_id, "", "the fixture is an archive of M1a: no document id");
        assert!(!st.sources.is_empty() && !st.events.is_empty());
        assert!(st.sources.iter().all(|s| s.track.is_empty()));
    }

    #[test]
    fn a_reader_of_m1a_ignores_the_new_fields() {
        // the blob M1a read: no deny_unknown_fields, so the new fields do not refuse it
        #[derive(serde::Deserialize)]
        struct OldState {
            version: i64,
            #[allow(dead_code)]
            sources: Vec<OldSource>,
        }
        #[derive(serde::Deserialize)]
        struct OldSource {
            #[allow(dead_code)]
            name: String,
        }
        let state = ArchiveState {
            version: ARCHIVE_VERSION,
            archive_id: "x".into(),
            doc_id: "abc".into(),
            events: serde_json::Map::new(),
            export: serde_json::Map::new(),
            markers: Vec::new(),
            row_heights: serde_json::Map::new(),
            tempo_map: None,
            sources: vec![ArchiveSource {
                persistent_id: "p".into(),
                name: "kick.wav".into(),
                sample_rate: 48_000.0,
                notes: Vec::new(),
                track: "kick".into(),
                stale: false,
                settings: serde_json::Map::new(),
                sample_count: 0,
                content_hash: String::new(),
                detected: None,
                compare: None,
            }],
        };
        let old: OldState = serde_json::from_slice(&encode(&state)).unwrap();
        assert_eq!(old.version, 1);
    }

    #[test]
    fn a_damaged_settings_field_never_fails_the_archive_and_an_old_reader_ignores_a_full_one() {
        for bad in ["null", "[1,2]", "\"x\"", "7"] {
            let text = format!(
                r#"{{"version":1,"archive_id":"x","events":{{"k":[{{"t":0.1}}]}},"sources":[{{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[],"settings":{bad}}}]}}"#
            );
            let st = decode(text.as_bytes()).unwrap_or_else(|e| panic!("{bad}: {e}"));
            assert!(st.sources[0].settings.is_empty(), "{bad}: no settings");
            assert_eq!(st.events.len(), 1, "{bad}: the hits are still there");
        }
        // a reader of an earlier plugin (no `settings`, no `sample_count`) reads an archive that has both
        #[derive(serde::Deserialize)]
        struct OldSource {
            name: String,
            notes: Vec<[f64; 2]>,
        }
        #[derive(serde::Deserialize)]
        struct OldState {
            version: i64,
            sources: Vec<OldSource>,
        }
        let mut settings = serde_json::Map::new();
        settings.insert("role".into(), serde_json::json!("snare"));
        settings.insert("params".into(), serde_json::json!({"min_gap_ms": 30}));
        let state = ArchiveState {
            version: ARCHIVE_VERSION,
            archive_id: "x".into(),
            doc_id: "abc".into(),
            events: serde_json::Map::new(),
            export: serde_json::Map::new(),
            markers: Vec::new(),
            row_heights: serde_json::Map::new(),
            tempo_map: None,
            sources: vec![ArchiveSource {
                persistent_id: "p".into(),
                name: "snare.wav".into(),
                sample_rate: 48_000.0,
                notes: vec![[1.0, 0.5]],
                track: "snare".into(),
                stale: false,
                settings,
                sample_count: 96_000,
                content_hash: String::new(),
                detected: None,
                compare: None,
            }],
        };
        let bytes = encode(&state);
        let old: OldState = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            (old.version, old.sources[0].name.as_str(), old.sources[0].notes.len()),
            (1, "snare.wav", 1)
        );
        assert_eq!(decode(&bytes).unwrap(), state, "and the new reader round-trips it");
    }

    #[test]
    fn the_export_settings_round_trip_and_an_old_or_damaged_archive_loads() {
        let text = r#"{"version":1,"archive_id":"x","events":{},"sources":[],"export":{"formats":["midi"],"midi_mode":"single","compensate":false,"future":1},"later":{"a":1}}"#;
        let st = decode(text.as_bytes()).unwrap();
        assert_eq!(st.export["midi_mode"], "single");
        let back = decode(&encode(&st)).unwrap();
        assert_eq!(back, st);
        assert!(
            !String::from_utf8(encode(&st)).unwrap().contains("later"),
            "a field we do not know is not written back (the rule of the archive)"
        );
        // an archive without the field restores as today and writes none
        let old = decode(br#"{"version":1,"archive_id":"x","events":{},"sources":[]}"#).unwrap();
        assert!(old.export.is_empty());
        assert!(!String::from_utf8(encode(&old)).unwrap().contains("export"));
        for bad in ["null", "[1]", "\"x\"", "7"] {
            let t = format!(r#"{{"version":1,"archive_id":"x","events":{{"k":[]}},"sources":[],"export":{bad}}}"#);
            let st = decode(t.as_bytes()).unwrap_or_else(|e| panic!("{bad}: {e}"));
            assert!(st.export.is_empty() && st.events.len() == 1, "{bad}");
        }
        // a reader of an earlier plugin loads it
        #[derive(serde::Deserialize)]
        struct Old {
            version: i64,
        }
        let o: Old = serde_json::from_str(text).unwrap();
        assert_eq!(o.version, 1);
        // a newer version is still refused
        assert!(decode(br#"{"version":2,"archive_id":"x","export":{}}"#).is_err());
    }

    #[test]
    fn the_content_hash_round_trips_and_an_archive_without_it_loads() {
        let text = r#"{"version":1,"archive_id":"x","events":{},"sources":[{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[],"content_hash":"00000000000000ff"}]}"#;
        let st = decode(text.as_bytes()).unwrap();
        assert_eq!(st.sources[0].content_hash, "00000000000000ff");
        assert!(String::from_utf8(encode(&st)).unwrap().contains("content_hash"));
        let old = decode(br#"{"version":1,"archive_id":"x","events":{},"sources":[{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[]}]}"#).unwrap();
        assert_eq!(old.sources[0].content_hash, "");
        assert!(
            !String::from_utf8(encode(&old)).unwrap().contains("content_hash"),
            "nothing is written for a source that was not read"
        );
    }

    #[test]
    fn a_reader_of_an_earlier_plugin_loads_an_archive_with_a_content_hash() {
        #[derive(serde::Deserialize)]
        struct OldSource {
            name: String,
        }
        #[derive(serde::Deserialize)]
        struct OldState {
            version: i64,
            sources: Vec<OldSource>,
        }
        let text = r#"{"version":1,"archive_id":"x","events":{},"sources":[{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[],"content_hash":"00000000000000ff"}]}"#;
        let old: OldState = serde_json::from_str(text).unwrap();
        assert_eq!((old.version, old.sources[0].name.as_str()), (1, "k.wav"));
    }

    #[test]
    fn a_foreign_version_is_refused() {
        let bytes = br#"{"version":99,"archive_id":"x","events":{},"sources":[]}"#;
        let e = decode(bytes).unwrap_err();
        assert!(e.contains("version 99"), "{e}");
    }

    #[test]
    fn not_a_state_is_refused() {
        assert!(decode(b"not json").is_err());
    }

    #[test]
    fn the_document_data_round_trips_and_an_old_or_damaged_archive_loads() {
        // the full blob: markers, row heights and the tempo map ride as they are
        let markers = serde_json::json!([{ "t": 0.5 }, { "t": 2.5, "note": "check flam", "id": "m1" }]);
        let rows = serde_json::json!({ "Kick In": 1.5, "Snare Top": 2 });
        let tempo = serde_json::json!({ "bpm": 95.0, "steps": [{ "t": 0.0, "bpm": 95.0 }], "meter": [4, 4], "changes": [], "bar1_s": 0.0 });
        let text = format!(
            r#"{{"version":1,"archive_id":"x","events":{{"k":[{{"t":0.1}}]}},
                "sources":[{{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[]}}],
                "markers":{markers},"row_heights":{rows},"tempo_map":{tempo}}}"#
        );
        let st = decode(text.as_bytes()).unwrap();
        assert_eq!(st.markers, markers.as_array().unwrap().clone());
        assert_eq!(st.row_heights["Snare Top"], 2);
        assert_eq!(st.tempo_map.as_ref().unwrap()["bpm"], 95.0);
        let back = decode(&encode(&st)).unwrap();
        assert_eq!(back, st);
        // an unknown field beside them is not written back (the rule of the archive)
        assert!(
            !String::from_utf8(encode(&st)).unwrap().contains("later"),
            "a field we do not know is not written back"
        );
        // an archive of an earlier plugin has none of the fields: it loads and writes none
        let old = decode(br#"{"version":1,"archive_id":"x","events":{},"sources":[]}"#).unwrap();
        assert!(old.markers.is_empty() && old.row_heights.is_empty() && old.tempo_map.is_none());
        assert!(!String::from_utf8(encode(&old)).unwrap().contains("tempo_map"));
        // a damaged field of any shape reads as "none" and loses nothing else
        for (bad, field) in [
            (r#"7"#, "markers"),
            (r#""x""#, "markers"),
            (r#"{"a":1}"#, "markers"),
            (r#"[1,2]"#, "row_heights"),
            (r#""x""#, "row_heights"),
            (r#"null"#, "tempo_map"),
            (r#""fast""#, "tempo_map"),
            (r#"7"#, "tempo_map"),
        ] {
            let t = format!(
                r#"{{"version":1,"archive_id":"x","events":{{"k":[{{"t":0.1}}]}},
                    "sources":[{{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[]}}],
                    "{field}":{bad}}}"#
            );
            let st = decode(t.as_bytes()).unwrap_or_else(|e| panic!("{field} = {bad}: {e}"));
            let empty = match field {
                "markers" => st.markers.is_empty(),
                "row_heights" => st.row_heights.is_empty(),
                _ => st.tempo_map.is_none(),
            };
            assert!(
                empty && st.events.len() == 1,
                "{field} = {bad}: the field is none, the hits stay"
            );
        }
        // a reader of an earlier plugin loads an archive that has all of them
        #[derive(serde::Deserialize)]
        struct Old {
            version: i64,
        }
        let o: Old = serde_json::from_str(&text).unwrap();
        assert_eq!(o.version, 1);
        // a newer version is still refused
        assert!(decode(br#"{"version":2,"archive_id":"x","tempo_map":{}}"#).is_err());
    }

    #[test]
    fn the_detected_copy_is_versioned_and_an_old_archive_loads_with_none() {
        // #767: an archive of an earlier plugin has no `compare`: it loads and the copy is none
        let old = decode(
            br#"{"version":1,"archive_id":"x","events":{"k":[{"t":0.1}]},
                "sources":[{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[]}]}"#,
        )
        .unwrap();
        assert!(old.sources[0].compare.is_none() && compare_copy_from(old.sources[0].compare.as_ref()).is_none());
        assert!(!String::from_utf8(encode(&old)).unwrap().contains("compare"));
        // the copy round-trips
        let hits = vec![
            serde_json::json!({"t": 0.5, "v": 90}),
            serde_json::json!({"t": 1.5, "v": 70}),
        ];
        let mut st = old.clone();
        st.sources[0].compare = Some(compare_copy_to(&hits));
        let back = decode(&encode(&st)).unwrap();
        assert_eq!(compare_copy_from(back.sources[0].compare.as_ref()), Some(hits));
        // another version, a list, a hit with no time: no copy, and the rest of the archive loads
        for bad in [
            r#"{"v":2,"events":[{"t":1.0}]}"#,
            r#"{"events":[{"t":1.0}]}"#,
            r#"{"v":1,"events":[{"x":1.0}]}"#,
            r#"{"v":1,"events":"no"}"#,
            r#"[1]"#,
            r#"7"#,
        ] {
            let t = format!(
                r#"{{"version":1,"archive_id":"x","events":{{"k":[{{"t":0.1}}]}},
                    "sources":[{{"persistent_id":"p","name":"k.wav","sample_rate":48000.0,"notes":[],"compare":{bad}}}]}}"#
            );
            let st = decode(t.as_bytes()).unwrap_or_else(|e| panic!("{bad}: {e}"));
            assert!(compare_copy_from(st.sources[0].compare.as_ref()).is_none(), "{bad}");
            assert_eq!(st.events.len(), 1, "{bad}: the hits stay");
        }
    }
}
