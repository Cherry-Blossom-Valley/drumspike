//! The session steps of the analysis job (R2, Branch by Abstraction): after every track of a job is stored,
//! [`ANALYSIS_STEPS`] run in a fixed order over the analysed tracks.
//!
//! The order is part of the rules: #281 A6, the cross-track bleed rule, runs first (it re-detects the tom targets; the
//! tom bleed rule judges the hits it leaves). #281 A1, the snare ghost-note gate's busy clearance, is next (it
//! re-detects the snare targets with the soft rescue denied to the busy candidates; the flam rule and the snare rescue
//! judge the hits it leaves). P4-14, the tom bleed rule, follows over the session's tom close mics, and P4-13 stage B,
//! the flam rule on the analysed snare close mics, comes last, after the bleed rules.
//!
//! This list is for the analysis job only. The re-pick (`histogram.rs`) runs its own explicit tom bleed and flam
//! calls with the recorded versions, and Reanalyze selection runs no session step.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use drumspike_core::detect::tom_bleed::SourceKind;
use drumspike_core::refine::RefineRule;
use drumspike_core::rules::KickOutRule;
use serde_json::{Value, json};

use crate::error::AppError;
use crate::flam::FlamTarget;
use crate::registry::{Shared, lock};
use crate::{Service, ServiceConfig};

/// The most tracks a session step works on at one time (#959): each one holds the resampled
/// signal and the features of its track next to the held decodes of the job, so the memory bounds
/// it (30 tracks of 5 minutes at 96 kHz: each more worker added about 0.3 GB to the peak).
const STEP_WORKERS: usize = 2;

/// `work(i)` for every `i` in `0..n` on up to [`STEP_WORKERS`] threads, the results in index
/// order. For work whose items share no state: a step then folds the results in the order of
/// its tracks, so the outcome does not depend on the threads.
pub(crate) fn in_order<R: Send>(n: usize, work: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..n.min(STEP_WORKERS))
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= n {
                            break done;
                        }
                        done.push((i, work(i)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    out.sort_by_key(|&(i, _)| i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// A step over track names (`run_step` of the cross-track bleed rule and the ghost gate).
type RunNames = fn(&Service, &Shared, &[String]) -> Option<Value>;

/// A step over track names with a version each (`run_step` of the tom bleed rule).
type RunVersioned = fn(&Service, &Shared, &[(String, u32)]) -> Option<Value>;

/// A step over track names with a version and a refine rule each (`run_step` of the flam rule,
/// #445: the second stroke follows the rule of the track's analysis).
type RunFlam = fn(&Service, &Shared, &[(String, FlamTarget)]) -> Option<Value>;

/// How a step takes the analysed tracks.
#[derive(Clone, Copy)]
enum Run {
    /// The track names; the job runs the step only when its analysis version is above 0.
    Names(RunNames),
    /// Each track name with the analysis version; the step runs for every version (version 0 clears its record).
    Versioned(RunVersioned),
    /// Each track name with the flam version and the refine rule of a new analysis.
    Flam(RunFlam, fn(&ServiceConfig) -> RefineRule),
}

/// One session step of the analysis job.
pub(crate) struct AnalysisStep {
    /// The key of the step's outcome in the job answer and in each track's entry of it.
    pub(crate) id: &'static str,
    /// The version a new analysis runs: the configuration's pin, else the step's current version.
    pub(crate) analysis_version: fn(&ServiceConfig) -> u32,
    run: Run,
    /// The entry of one track (`tracks.<name>.<id>`) from the session's outcome and the track's value in it.
    track_entry: fn(&Value, &Value) -> Value,
}

impl AnalysisStep {
    /// Run the step over the analysed tracks with the analysis version. `None`: the step did not run or had no target.
    pub(crate) fn run(&self, svc: &Service, op: &Shared, analysed: &[String]) -> Option<Value> {
        let v = (self.analysis_version)(&svc.inner.config);
        match self.run {
            Run::Names(run) => {
                if v > 0 {
                    run(svc, op, analysed)
                } else {
                    None
                }
            }
            Run::Versioned(run) => {
                let targets: Vec<(String, u32)> = analysed.iter().map(|n| (n.clone(), v)).collect();
                run(svc, op, &targets)
            }
            Run::Flam(run, rule_of) => {
                let rule = rule_of(&svc.inner.config);
                let targets: Vec<(String, FlamTarget)> = analysed
                    .iter()
                    .map(|n| (n.clone(), FlamTarget { flam: v, rule }))
                    .collect();
                run(svc, op, &targets)
            }
        }
    }

    /// Write the step's outcome `out` into the job answer `job`: per track of `out.tracks` the track's entry, then
    /// the session's outcome under [`AnalysisStep::id`].
    pub(crate) fn emit(&self, job: &mut Value, out: &Value) {
        if let Some(tracks) = out["tracks"].as_object() {
            for (name, value) in tracks {
                job["tracks"][name.as_str()][self.id] = (self.track_entry)(out, value);
            }
        }
        job[self.id] = out.clone();
    }
}

/// The track's value as it is (the cross-track bleed rule and the ghost gate).
fn as_is(_out: &Value, value: &Value) -> Value {
    value.clone()
}

/// The tom bleed rule: the session's `rule`, `on` and `reason` with the track's `removed` count.
fn bleed_entry(out: &Value, removed: &Value) -> Value {
    json!({"rule": out["rule"], "on": out["on"], "reason": out["reason"], "removed": removed})
}

/// The kick-out doubt rule: the session's `rule` with the track's `marked` count.
fn kick_out_entry(out: &Value, marked: &Value) -> Value {
    json!({"rule": out["rule"], "marked": marked})
}

/// The flam rule: the session's `rule` with the track's `added` count.
fn flam_entry(out: &Value, added: &Value) -> Value {
    json!({"rule": out["rule"], "added": added})
}

/// The session steps of the analysis job in their fixed order (see the module documentation).
pub(crate) const ANALYSIS_STEPS: [AnalysisStep; 5] = [
    AnalysisStep {
        id: "cross_bleed",
        analysis_version: crate::cross_bleed::analysis_cross_bleed,
        run: Run::Names(crate::cross_bleed::run_step),
        track_entry: as_is,
    },
    AnalysisStep {
        id: "ghost_gate",
        analysis_version: crate::ghost_gate::analysis_ghost_gate,
        run: Run::Names(crate::ghost_gate::run_step),
        track_entry: as_is,
    },
    AnalysisStep {
        id: "bleed",
        analysis_version: crate::tom_bleed::analysis_bleed_rule,
        run: Run::Versioned(crate::tom_bleed::run_step),
        track_entry: bleed_entry,
    },
    // #816: after the tom bleed rule, whose output hits explain the outer kick hits; only with the switch on
    AnalysisStep {
        id: "kick_out",
        analysis_version: crate::kick_out::analysis_kick_out_rule,
        run: Run::Versioned(crate::kick_out::run_step),
        track_entry: kick_out_entry,
    },
    AnalysisStep {
        id: "flam",
        analysis_version: crate::flam::analysis_flam_rule,
        run: Run::Flam(crate::flam::run_step, crate::jobs::analysis_rule),
        track_entry: flam_entry,
    },
];

/// Whether a session step of [`ANALYSIS_STEPS`] may change the hits of a track with this name and role. A new step
/// must name its targets here.
fn step_may_change(cfg: &ServiceConfig, name: &str, role: Option<&str>) -> bool {
    crate::tom_bleed::is_tom_close_mic(name, role)
        || crate::flam::is_snare_close_mic(name, role)
        || (cfg.rules.kick_out == KickOutRule::Doubt
            && crate::tom_bleed::source_kind(name, role) == Some(SourceKind::Kick))
}

impl Service {
    /// The tracks whose stored analysis a later job over other tracks of the project may keep, each with a key of its
    /// stored record. While the key and the source audio are the same, a job that analyses this track again gives the
    /// same hits: its detection reads its own audio and no session step changes it. A track that a step may change,
    /// that has no hits yet, or that carries data of the user (Learn, a placed or confirmed hit) is not in the map.
    /// With a follower in the project the map is empty.
    ///
    /// # Errors
    ///
    /// 404 when `sid` is not an open project.
    pub fn reusable_analysis(&self, sid: &str) -> Result<HashMap<String, String>, AppError> {
        let op = self.inner.registry.get(sid)?;
        let g = lock(&op);
        if g.project.doc.tracks().any(|(_, t)| t.follows.is_some()) {
            return Ok(HashMap::new());
        }
        Ok(g.project
            .doc
            .tracks()
            .filter(|(name, t)| {
                !g.offline(name)
                    && t.events.is_some()
                    && !t.extra.contains_key("learn")
                    && !t
                        .events()
                        .iter()
                        .any(|e| crate::tom_bleed::edited(e) || e.extra.get("reviewed") == Some(&Value::Bool(true)))
                    && !step_may_change(&self.inner.config, name, t.role.as_deref())
            })
            .filter_map(|(name, t)| Some((name.clone(), serde_json::to_string(&(name, t)).ok()?)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_on_threads_answers_in_index_order() {
        // later items finish first: the order of the answer is the index order anyway
        let out = in_order(9, |i| {
            std::thread::sleep(std::time::Duration::from_millis(9 - i as u64));
            i * 10
        });
        assert_eq!(out, (0..9).map(|i| i * 10).collect::<Vec<_>>());
        assert_eq!(in_order(0, |i| i), Vec::<usize>::new());
    }

    #[test]
    fn the_tracks_a_step_may_change_are_the_toms_and_the_snares() {
        let cfg = ServiceConfig::default();
        let may = |name, role| step_may_change(&cfg, name, Some(role));
        assert!(may("tom1", "tom") && may("snare top", "snare"));
        assert!(!may("kick in", "kick") && !may("hat", "hat") && !may("oh", "cymbal") && !may("room", "other"));
    }

    /// The job answer keeps its shape per step: the order of the steps and the keys of a track's entry.
    #[test]
    fn steps_keep_their_order_and_job_answer_shape() {
        let ids: Vec<&str> = ANALYSIS_STEPS.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["cross_bleed", "ghost_gate", "bleed", "kick_out", "flam"]);
        let outs = [
            json!({"rule": 8, "tracks": {"t1": {"removed": 2, "redetected": 1}}}),
            json!({"rule": 1, "tracks": {"s": {"cleared": 3}}}),
            json!({"rule": 5, "on": false, "reason": "r", "played": [], "tracks": {"t1": 4}}),
            json!({"rule": 1, "tracks": {"k out": 2}}),
            json!({"rule": 2, "tracks": {"s": 1}}),
        ];
        let mut job = json!({"tracks": {"t1": {"state": "done"}, "s": {"state": "done"}, "k out": {"state": "done"}}});
        for (step, out) in ANALYSIS_STEPS.iter().zip(&outs) {
            step.emit(&mut job, out);
        }
        assert_eq!(
            job,
            json!({
                "tracks": {
                    "t1": {"state": "done", "cross_bleed": {"removed": 2, "redetected": 1},
                           "bleed": {"rule": 5, "on": false, "reason": "r", "removed": 4}},
                    "s": {"state": "done", "ghost_gate": {"cleared": 3}, "flam": {"rule": 2, "added": 1}},
                    "k out": {"state": "done", "kick_out": {"rule": 1, "marked": 2}},
                },
                "cross_bleed": outs[0], "ghost_gate": outs[1], "bleed": outs[2], "kick_out": outs[3],
                "flam": outs[4],
            })
        );
        let t1: Vec<&String> = job["tracks"]["t1"].as_object().unwrap().keys().collect();
        assert_eq!(t1, ["state", "cross_bleed", "bleed"]);
        let bleed: Vec<&String> = job["tracks"]["t1"]["bleed"].as_object().unwrap().keys().collect();
        assert_eq!(bleed, ["rule", "on", "reason", "removed"]);
    }
}
