//! #816: the kick-out doubt rule in the session (`crates/app/src/kick_out.rs`): a planted tom copy on the outer kick mic
//! is marked, a soft real kick on both mics and a kick and a tom together are not, the switch off changes nothing.
mod common;

use common::*;
use drumspike_app::Service;
use drumspike_app::kick_out::run_after;
use drumspike_core::rules::{KickOutRule, RuleSet};
use serde_json::{Value, json};

const OUTER: &str = "Kick Out";
const INNER: &str = "Kick In";

fn hits(times: &[f64]) -> Value {
    Value::Array(times.iter().map(|&t| json!({"t": t, "v": 100})).collect())
}

fn events(svc: &Service, sid: &str, name: &str) -> Vec<Value> {
    svc.events_get(sid, name).unwrap()["events"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn doubtful(svc: &Service, sid: &str, name: &str) -> Vec<f64> {
    events(svc, sid, name)
        .iter()
        .filter(|e| e["kick_doubt"] == true)
        .map(|e| e["t"].as_f64().unwrap())
        .collect()
}

fn targets(names: &[&str]) -> Vec<(String, u32)> {
    names.iter().map(|n| ((*n).to_string(), 0)).collect()
}

/// The planted session: an inner and an outer kick mic and one tom close mic (`t1`), no audio analysis needed (the
/// rule reads hit times). Outer hits: 1.000 a tom copy (the tom has 1.000, the inner mic nothing), 2.001 a soft real
/// kick (both kick mics), 6.001 a kick and a tom together (both kick mics, the tom 6.004), 9.0 a lone outer hit.
fn session(name: &str, on: bool) -> (Service, String) {
    let root = tmp(name);
    let svc = Service::new(drumspike_app::ServiceConfig {
        rules: RuleSet {
            kick_out: if on { KickOutRule::Doubt } else { KickOutRule::Off },
            ..Default::default()
        },
        ..drumspike_app::ServiceConfig::default()
    });
    svc.set_home(root.join("home"));
    let dir = project(
        &root,
        "KickOut",
        &[
            kick_spec_dur(INNER, "kick", 36, 12.0),
            kick_spec_dur(OUTER, "kick", 36, 12.0),
            kick_spec_dur("t1", "tom", 47, 12.0),
        ],
    );
    let sid = svc.project_open(&dir.display().to_string()).unwrap()["sid"]
        .as_str()
        .unwrap()
        .to_string();
    svc.events_set(&sid, INNER, &hits(&[2.0, 4.0, 6.0, 8.0])).unwrap();
    svc.events_set(&sid, OUTER, &hits(&[1.0, 2.001, 4.001, 6.001, 8.001, 9.0]))
        .unwrap();
    svc.events_set(&sid, "t1", &hits(&[1.0, 6.004])).unwrap();
    (svc, sid)
}

#[test]
fn a_planted_tom_copy_on_the_outer_mic_gets_a_doubt_mark_and_stays_in_the_output() {
    let (svc, sid) = session("kick_out_on", true);
    let r = run_after(&svc, &sid, &targets(&[OUTER])).unwrap().unwrap();
    assert_eq!(r["tracks"][OUTER], 1, "{r}");
    assert_eq!(doubtful(&svc, &sid, OUTER), vec![1.0], "only the tom copy: {r}");
    assert!(doubtful(&svc, &sid, INNER).is_empty() && doubtful(&svc, &sid, "t1").is_empty());
    // not removed: same time, same velocity, no bleed mark, still in the export
    let ev = events(&svc, &sid, OUTER);
    let hit = ev.iter().find(|e| e["kick_doubt"] == true).unwrap();
    assert!(hit.get("bleed").is_none() && hit["v"] == 100, "{hit}");
    assert_eq!(svc.export_spikes(&sid, OUTER, None).unwrap()["n_events"], 6);
    // the review queue: the planted hit is doubtful for the kick-out reason
    let c = svc.track_confidence(&sid, OUTER, None, false).unwrap();
    let rows = c["confidence"].as_array().unwrap();
    let planted = ev.iter().position(|e| e["kick_doubt"] == true).unwrap();
    assert!(
        rows[planted]["why"].to_string().contains("not on the inner kick mic") && rows[planted]["doubt"] == true,
        "{c}"
    );
    // a run again keeps the mark; a hand edit takes the rule off the hit (an edited hit is never marked)
    run_after(&svc, &sid, &targets(&["t1"])).unwrap();
    assert_eq!(doubtful(&svc, &sid, OUTER), vec![1.0]);
    svc.events_edit(&sid, OUTER, &[json!({"op": "restore", "index": planted})])
        .unwrap();
    run_after(&svc, &sid, &targets(&[OUTER])).unwrap();
    assert!(doubtful(&svc, &sid, OUTER).is_empty(), "an edited hit is never marked");
}

#[test]
fn with_the_switch_off_the_planted_copy_is_not_marked_and_the_answer_has_no_new_key() {
    let (svc, sid) = session("kick_out_off", false);
    let before = events(&svc, &sid, OUTER);
    let r = run_after(&svc, &sid, &targets(&[OUTER, "t1"])).unwrap();
    assert!(r.is_none(), "the fault run: the planted test fails; no answer: {r:?}");
    assert!(doubtful(&svc, &sid, OUTER).is_empty());
    assert_eq!(events(&svc, &sid, OUTER), before, "every event is as before");
    assert!(events(&svc, &sid, OUTER).iter().all(|e| e.get("kick_doubt").is_none()));
}

#[test]
fn switching_the_rule_off_takes_the_doubt_marks_of_an_earlier_run_off() {
    let (on, sid_on) = session("kick_out_flip", true);
    run_after(&on, &sid_on, &targets(&[OUTER])).unwrap();
    assert_eq!(doubtful(&on, &sid_on, OUTER), vec![1.0]);
    let with_mark = events(&on, &sid_on, OUTER);
    let (off, sid_off) = session("kick_out_flip2", false);
    off.events_set(&sid_off, OUTER, &Value::Array(with_mark)).unwrap();
    assert_eq!(doubtful(&off, &sid_off, OUTER), vec![1.0], "the stored mark is there");
    run_after(&off, &sid_off, &targets(&[OUTER])).unwrap();
    assert!(doubtful(&off, &sid_off, OUTER).is_empty());
}

#[test]
fn a_run_for_a_track_that_is_no_kick_or_tom_mic_judges_nothing() {
    let (svc, sid) = session("kick_out_none", true);
    let none = run_after(&svc, &sid, &targets(&["no such track"])).unwrap();
    assert!(none.is_none());
    assert!(doubtful(&svc, &sid, OUTER).is_empty());
}
