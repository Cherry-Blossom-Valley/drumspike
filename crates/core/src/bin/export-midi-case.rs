//! `export-midi-case`: write the MIDI file of one export case for `tools/check_midi_timing.py`
//! (ticket #434). The check exercises the real Rust export; it shells out to this binary so the
//! Python never re-implements the file format. Not product code.
//!
//! Usage: `export-midi-case <job.json>` with
//! `{"kind": "single"|"multi", "events": [{"t", "v"}...], "note": int, "ppq": int,
//!   "map": <TempoMap JSON or null for the default map>, "legacy_tempo": float,
//!   "rate": int (the source rate for the #441 sample anchor, default 48000),
//!   "markers": [{"t", "note"}...] (multi only), "tracks": [{"name", "note", "rate"?, "events"}] (multi only),
//!   "path": "..."}`
//! and it writes the file at `path`. A `single` job prints one JSON line first (#776):
//! `{"worst_error_samples", "worst_error_samples_file"}`, the two bounds the export states.

use drumspike_core::midi::{
    MidiEvent, MidiMarker, MidiTrack, export_midi_map, export_multi_midi, worst_error_samples, worst_error_samples_file,
};
use drumspike_core::tempo::TempoMap;
use std::io::Read;
use std::path::Path;

fn events(v: &serde_json::Value) -> Vec<MidiEvent> {
    v.as_array()
        .expect("events is a list")
        .iter()
        .map(|e| MidiEvent {
            t: e["t"].as_f64().expect("t"),
            v: e.get("v").and_then(serde_json::Value::as_i64).unwrap_or(100),
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: export-midi-case <job.json>");
        std::process::exit(2);
    }
    let mut s = String::new();
    std::fs::File::open(&args[0])
        .and_then(|mut f| f.read_to_string(&mut s))
        .expect("read the job");
    let job: serde_json::Value = serde_json::from_str(&s).expect("parse the job");
    let note = job["note"].as_i64().expect("note");
    let ppq = job["ppq"].as_u64().expect("ppq") as u16;
    let legacy_tempo = job["legacy_tempo"].as_f64().expect("legacy_tempo");
    let map = match &job["map"] {
        serde_json::Value::Null => TempoMap::default(),
        v => TempoMap::from_json(v).expect("map"),
    };
    let path = Path::new(job["path"].as_str().expect("path"));
    let rate = job
        .get("rate")
        .and_then(serde_json::Value::as_u64)
        .map_or(48_000, |r| r as u32);
    let r = if job["kind"] == "multi" {
        let tracks: Vec<MidiTrack> = job["tracks"]
            .as_array()
            .expect("tracks")
            .iter()
            .map(|t| MidiTrack {
                name: t["name"].as_str().expect("name"),
                note: t["note"].as_i64().expect("note"),
                rate: t
                    .get("rate")
                    .and_then(serde_json::Value::as_u64)
                    .map_or(rate, |r| r as u32),
                events: Box::leak(events(&t["events"]).into_boxed_slice()),
            })
            .collect();
        let markers: Vec<MidiMarker> = job
            .get("markers")
            .and_then(|m| m.as_array())
            .map(|ms| {
                ms.iter()
                    .map(|m| MidiMarker {
                        t: m["t"].as_f64().expect("t"),
                        note: m.get("note").and_then(|n| n.as_str()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        export_multi_midi(&tracks, &markers, path, ppq, &map, legacy_tempo)
    } else {
        let ev = events(&job["events"]);
        // #776: the two stated bounds of this export, for the checker to hold against the file
        let stated = worst_error_samples(&ev, ppq, &map, legacy_tempo, rate)
            .and_then(|a| worst_error_samples_file(&ev, ppq, &map, legacy_tempo, rate).map(|b| (a, b)));
        if let Ok((a, b)) = stated {
            println!(
                "{}",
                serde_json::json!({"worst_error_samples": a, "worst_error_samples_file": b})
            );
        }
        export_midi_map(&ev, note, path, ppq, &map, legacy_tempo, rate)
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
