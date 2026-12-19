//! #796: tom tracks with a drum number in the name get different default MIDI notes. A stored note
//! is never recomputed: only a new track takes the default.

mod common;

use common::*;
use drumspike_app::export::ExportOpts;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn notes_of(svc: &drumspike_app::Service, sid: &str, names: &[&str]) -> Vec<i64> {
    let tr = svc.tracks_get(sid).unwrap()["tracks"].clone();
    names.iter().map(|n| tr[*n]["note"].as_i64().unwrap()).collect()
}

#[test]
fn a_project_file_with_four_tom_tracks_on_note_48_opens_with_note_48_on_all_four() {
    let root = tmp("tom_stored");
    let specs: Vec<_> = ["t1", "t2", "t3", "t4"]
        .iter()
        .map(|n| kick_spec(n, "tom", 48))
        .collect();
    let dir = project(&root, "Toms", &specs);
    let svc = service_dsp();
    let sid = svc.project_open(dir.to_str().unwrap()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(notes_of(&svc, &sid, &["t1", "t2", "t3", "t4"]), [48, 48, 48, 48]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn new_tracks_named_t1_to_t4_get_four_notes_and_the_combined_midi_export_has_four_different_notes() {
    use midly::{MidiMessage, Smf, TrackEventKind};
    let root = tmp("tom_new");
    let svc = service_dsp();
    svc.set_home(root.join("home"));
    svc.set_projects_dir(root.join("projects"));
    let r = svc.project_new(Some("Song"), None, None).unwrap();
    let sid = r["sid"].as_str().unwrap().to_string();
    let files: Vec<String> = ["t1", "t2", "t3", "t4"]
        .iter()
        .map(|n| {
            let p = root.join(format!("daw/{n}.wav"));
            write_wav(&p, 48_000, &kick_signal(&[0.25, 0.75], 1.5, 48_000));
            p.display().to_string()
        })
        .collect();
    let none = [Value::Null, Value::Null, Value::Null, Value::Null];
    svc.tracks_add(&sid, &files, None, &none, &none, false, None).unwrap();
    assert_eq!(notes_of(&svc, &sid, &["t1", "t2", "t3", "t4"]), [48, 47, 45, 43]);

    for n in ["t1", "t2", "t3", "t4"] {
        svc.events_set(&sid, n, &json!([{"t": 0.25, "v": 90}, {"t": 0.75, "v": 80}]))
            .unwrap();
    }
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    let o = ExportOpts::from_args(&json!({"dest": out.to_str().unwrap(), "midi_mode": "single"})).unwrap();
    let r = svc.export_all_opts(&sid, &o, None).unwrap();
    assert!(r["errors"].as_array().unwrap().is_empty(), "{r}");
    let mid = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "mid"))
        .expect("the combined MIDI file");
    let bytes = std::fs::read(&mid).unwrap();
    let smf = Smf::parse(&bytes).unwrap();
    let mut keys = BTreeSet::new();
    let mut count = 0;
    for track in &smf.tracks {
        for e in track {
            if let TrackEventKind::Midi {
                message: MidiMessage::NoteOn { key, vel },
                ..
            } = e.kind
                && vel.as_int() > 0
            {
                keys.insert(key.as_int());
                count += 1;
            }
        }
    }
    assert_eq!(count, 8, "two hits on each of four tracks");
    assert_eq!(keys, BTreeSet::from([43, 45, 47, 48]));
    std::fs::remove_dir_all(&root).unwrap();
}

/// What happens today and stays: a role change keeps the stored note and only OFFERS the default of
/// the new role (`suggest_note`) when the track played on the default of the old role; a rename does
/// not touch the note; the offer for tom follows the number in the track name.
#[test]
fn a_hand_set_note_stays_on_a_role_change_and_the_offer_follows_the_name() {
    let root = tmp("tom_offer");
    let svc = service_dsp();
    let dir = project(
        &root,
        "Offer",
        &[kick_spec("t3", "other", 36), kick_spec("t4", "other", 60)],
    );
    let sid = svc.project_open(dir.to_str().unwrap()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    // on the default of the old role: the new default is offered, by the number of the name
    let r = svc.track_set_role(&sid, "t3", "tom", None, None, None, None).unwrap();
    assert_eq!(r["note"], json!(36), "the stored note stays");
    assert_eq!(r["suggest_note"], json!(45));
    // a hand-set note: no offer, the note stays
    let r = svc.track_set_role(&sid, "t4", "tom", None, None, None, None).unwrap();
    assert_eq!(r["note"], json!(60));
    assert_eq!(r["suggest_note"], json!(null));
    // a rename does not change the note
    svc.track_rename(&sid, "t3", "t1").unwrap();
    assert_eq!(notes_of(&svc, &sid, &["t1"]), [36]);
    std::fs::remove_dir_all(&root).unwrap();
}
