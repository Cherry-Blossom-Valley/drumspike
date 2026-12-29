//! P4-14 stage 2: the tom bleed rule CD in the analysis ([`drumspike_core::detect::tom_bleed`]).
//!
//! After the per-track analysis of a job (and after a stored re-pick), [`run_step`] runs the rule over the tom close
//! mics of the project: the tracks with role `tom` whose name is not a sample or trigger track
//! ([`crate::roles::is_sample_name`]: `t1 sampl`, `t samp`, `t trigger`), that follow no other track and have hits.
//! Two mics of one drum ([`crate::roles::drum_of`]: `t1 top` and `t1 bot`) never explain each other; when a name does
//! not tell the drum, the rule is off and says so. Only the
//! analysed tracks (the job's targets, the re-picked track) change; the other tom mics are sources as they are.
//!
//! A hit the rule marks keeps its place in the events with `"bleed": true` and leaves the output exactly as a hit of
//! the P4-3 loudness cut does ([`crate::export::is_cut`], [`crate::histogram::event_cut`]): MIDI, spikes, Export All,
//! the click, a follower, the tempo detection and Learn. The page shows it as it shows a cut hit (grey); how such hits
//! show in the end waits for the owner (checklist `tom-bleed-show`). An edited hit (added or moved) never carries the
//! mark, and the `restore` op of `events_edit` takes it off one hit.
//!
//! The rule's version goes into the track's `detector` record (`bleed_rule`, as `refine`) with the outcome (`bleed`:
//! `{on, reason, removed, played}`); the job answer carries the session's outcome (`bleed`). A project analysed before
//! P4-14 has no `bleed_rule` (version 0, no rule): its hits stay until Re-analyze, and a re-pick runs the version its
//! analysis recorded. The rule is off, and the analysis says why, when a tom mic is edited to digital silence or fewer
//! than two drums have a played tom mic.
//!
//! Version 2 (P4-17 stage 2) adds the session's kick and snare close mics as sources ([`source_kind`]: role `kick` or
//! `snare`, no sample or trigger name, no follower, with hits): a tom hit is also bleed when its snare excess is under
//! 9.2 dB or its kick excess under 4.0 dB ([`drumspike_core::detect::tom_bleed::tom_bleed_with`]). They are never
//! targets. The outcome names them (`sources`). A source that cannot be read or has another sample rate is left out.
//! Version 1 analyses keep their hits until Re-analyze; a re-pick runs the version its analysis recorded.
//!
//! Version 3 (P4-21) adds the tom pair rule ([`drumspike_core::detect::tom_bleed::tom_pairs`], winner takes all) after
//! version 2, on the hits still in the output: of two hits on tom close mics of different drums within 12 ms the one
//! 6 dB or more lower (against the median level of its mic's output hits) is marked `"bleed": true` like a rule CD hit.
//! It needs no bleed between the hits, so it runs when rule CD is off (tom tracks edited to digital silence); it is off
//! when rule CD is off for "fewer than two played" (kick and snare bleed on an unplayed tom mic could win there), and
//! when a drum cannot be told from a track name, or a mic cannot be read or has another rate. The outcome of the
//! pairs is `bleed.pairs` of the track's `detector` and of the job answer (`{on, reason, removed}`). Analyses with
//! version 2 keep their marks until Re-analyze; a re-pick runs the version its analysis recorded.
//!
//! Version 4 (#182) adds the pair rule's own-mic attack rise keep guard: a hit the pair rule would mark stays when
//! its own-mic attack rise (`drumspike_core::detect::tom_bleed::stroke_rise_db`, the P4-18 rise test) is 10 dB or
//! more. #177 measured 46 pair-rule merges on the toms of the 3 real sessions, 42 of them real strokes; the guard
//! keeps all 42 and unmarks no bleed merge. The guard applies to a mic from version 4: a recorded version 3 re-pick
//! next to a version 4 target runs the version 3 pair rule on its hits.

use drumspike_core::detect::tom_bleed::{Off, PairMic, RULE_VERSION, SourceKind, SourceMic, TomBleedParams, TomMic};
use drumspike_core::detect::tom_pair::{DoubtMic, pair_doubts};
use drumspike_core::rules::TomPairRule;
use serde_json::{Map, Value, json};

use crate::error::AppError;
use crate::media::mix_mode;
use crate::policy::{Mark, clear, is_marked, mark};
use crate::registry::{Shared, lock};
use crate::roles::{drum_of, is_sample_name};
use crate::{Service, ServiceConfig};

/// The version a new analysis runs (`detector.bleed_rule`).
pub const BLEED_RULE: u32 = RULE_VERSION;

/// `DRUMSPIKE_BLEED_RULE` as a version: `0` (no rule) up to [`BLEED_RULE`]; `None` for anything else.
#[must_use]
pub fn parse_bleed_rule(v: &str) -> Option<u32> {
    v.trim().parse::<u32>().ok().filter(|&n| n <= BLEED_RULE)
}

/// The version of a new analysis: the configuration's pin, else [`BLEED_RULE`].
#[must_use]
pub fn analysis_bleed_rule(cfg: &ServiceConfig) -> u32 {
    cfg.bleed_rule.unwrap_or(BLEED_RULE)
}

/// The version of a re-pick: the configuration's pin, else the one the track's `detector` record carries. No record
/// (an analysis from before P4-14) is version 0; a version this build does not know runs the current one.
#[must_use]
pub fn recorded_bleed_rule(cfg: &ServiceConfig, detector: Option<&Value>) -> u32 {
    if let Some(v) = cfg.bleed_rule {
        return v;
    }
    match detector.and_then(|d| d.get("bleed_rule")) {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v <= BLEED_RULE)
            .unwrap_or(BLEED_RULE),
    }
}

/// A tom close mic of the rule: role `tom` and no sample or trigger track.
#[must_use]
pub fn is_tom_close_mic(name: &str, role: Option<&str>) -> bool {
    role == Some("tom") && !is_sample_name(name)
}

/// Version 2: the kind of a source mic of the rule: role `kick` or `snare` and no sample or trigger track.
#[must_use]
pub fn source_kind(name: &str, role: Option<&str>) -> Option<SourceKind> {
    if is_sample_name(name) {
        return None;
    }
    match role {
        Some("snare") => Some(SourceKind::Snare),
        Some("kick") => Some(SourceKind::Kick),
        _ => None,
    }
}

/// The first rule version with the kick and snare sources.
const SOURCES_FROM: u32 = 2;

/// The start of the reason when rule CD is off because fewer than two tom close mics are played ([`off_reason`]).
const PLAYED_OFF: &str = "fewer than two played";

/// The first rule version with the tom pair rule.
const PAIRS_FROM: u32 = 3;

/// The first rule version with the pair rule's own-mic attack rise keep guard (#182).
const GUARD_FROM: u32 = 4;

/// `{on, reason, removed}` of the pair rule: `reason` names why it is off.
fn pair_record(pairs: &Pairs, removed: usize) -> Value {
    match pairs {
        Some(Err(r)) => json!({"on": false, "reason": r, "removed": 0}),
        _ => json!({"on": true, "reason": Value::Null, "removed": removed}),
    }
}

/// True for an event the rule marked (`"bleed": true`).
#[must_use]
pub fn is_bleed(e: &Value) -> bool {
    is_marked(e, Mark::Bleed)
}

/// An edited hit (added, moved from `orig`, or restored: `edited: true`, as [`crate::edit::is_kept`]) or one the
/// user keeps (#242): the rule never marks it.
pub(crate) fn edited(e: &drumspike_core::project::Event) -> bool {
    e.added == Some(true)
        || e.orig.is_some_and(|o| (o - e.t).abs() > 1e-9)
        || e.edited == Some(true)
        || crate::policy::event_user_kept(e)
}

/// The text of an off state, with the track names.
#[must_use]
pub fn off_reason(off: &Off, names: &[String]) -> String {
    let list = |v: &[usize]| {
        if v.is_empty() {
            "none".to_string()
        } else {
            v.iter().map(|&i| names[i].as_str()).collect::<Vec<_>>().join(", ")
        }
    };
    match off {
        Off::DigitalSilence { mics } => format!(
            "tom tracks edited to digital silence ({}): the rule needs the bleed between the hits",
            list(mics)
        ),
        Off::FewerThanTwoPlayed { played } => {
            format!("{PLAYED_OFF} tom close mics (played: {})", list(played))
        }
    }
}

struct Mic {
    name: String,
    /// `None` when the name does not tell the drum ([`drum_of`]): the rule is off.
    drum: Option<String>,
    /// Version 2: a kick or snare close mic (a source only); `None` for a tom close mic.
    kind: Option<SourceKind>,
    /// The track's audio: its source file, or the timeline of its segments (#508).
    audio: crate::media::TrackAudio,
    mix: String,
    times: Vec<f64>,
    /// Version 3: per hit, the loudness cut took it out of the output.
    cut: Vec<bool>,
    /// Version 3: per hit, an earlier run's `bleed` mark (it counts for a mic that is no target of this run).
    bled: Vec<bool>,
    /// Version 3: per hit, an edited hit (the pair rule never marks it).
    edited: Vec<bool>,
}

/// Run the rule after an analysis: `targets` are the analysed tracks with the version each gets (the job: the
/// analysis version; a re-pick: the recorded one). Marks the hits of the targets that are tom close mics, records the
/// version and the outcome in their `detector`, refreshes their followers. Returns the session's outcome `{rule, on,
/// reason, played, tracks: {name: removed}}`, or `None` when no target is a tom close mic.
pub(crate) fn run_step(svc: &Service, op: &Shared, targets: &[(String, u32)]) -> Option<Value> {
    let (mics, srcs, tgt) = gather(op, targets);
    if tgt.is_empty() {
        return None;
    }
    let (d, version, names) = decide(svc, &mics, &srcs, &tgt);
    let applied = apply(op, &mics, &tgt, &d);
    for name in &applied.changed {
        crate::follow::refresh_followers(svc, op, name);
    }
    Some(session_outcome(version, &names, &d, applied))
}

/// The rule's decision for the mics and targets of a run, the version of the run and the names of the mics (shared by
/// [`run_step`], which stores it, and [`plan_hits`], which stores nothing).
fn decide(svc: &Service, mics: &[Mic], srcs: &[Mic], tgt: &[(usize, u32)]) -> (Decision, u32, Vec<String>) {
    let version = tgt.iter().map(|&(_, v)| v).max().unwrap_or(0);
    let names: Vec<String> = mics.iter().map(|m| m.name.clone()).collect();
    // the rule's answer: per mic the marks, or the reason it is off
    // fix round 3: `shared` names the pairs of mics counted as one drum (a hot preamp on a mic that hears a drum)
    let srcs: &[Mic] = if version >= SOURCES_FROM { srcs } else { &[] };
    let (outcome, shared, used, merged): RuleRun = if version == 0 {
        (Err(OffRule::plain(String::new())), Vec::new(), Vec::new(), Vec::new())
    } else {
        rule(svc, mics, srcs, &names)
    };
    let pairs = pair_outcome(svc, mics, tgt, &outcome);
    let doubts = (svc.inner.config.rules.tom_pair == TomPairRule::Doubt && !merged.is_empty())
        .then(|| pair_doubt_rule(svc, mics, tgt, &merged, &outcome, &pairs))
        .flatten();
    (
        Decision {
            outcome,
            shared,
            used,
            pairs,
            doubts,
        },
        version,
        names,
    )
}

/// #607: the hits of the tom close mic `name` (rule version `v`) as [`run_step`] would leave them if its hits were `hits`
/// (the merged hits of a dry run of a Learn copy): the same rule on the same stored hits of the other mics, the same
/// marking ([`mark_hits`]), on a copy. Nothing is stored and no follower is refreshed. `None` when the hits do not
/// read as typed hits or `name` is not a target of the rule.
pub(crate) fn plan_hits(svc: &Service, op: &Shared, name: &str, v: u32, hits: &[Value]) -> Option<Vec<Value>> {
    let mut typed = serde_json::from_value::<Vec<drumspike_core::project::Event>>(Value::Array(hits.to_vec())).ok()?;
    let (mut mics, srcs, tgt) = gather(op, &repick_targets(svc, op, name, v));
    let i = mics.iter().position(|m| m.name == name)?;
    let m = &mut mics[i];
    m.times = typed.iter().map(|e| e.t).collect();
    m.cut = typed.iter().map(|e| is_marked(e, Mark::Cut)).collect();
    m.bled = typed.iter().map(|e| is_marked(e, Mark::Bleed)).collect();
    m.edited = typed.iter().map(edited).collect();
    let v = tgt.iter().find(|&&(t, _)| t == i)?.1;
    let (d, _, _) = decide(svc, &mics, &srcs, &tgt);
    let (marks, pair_marks) = marks_of(&d, i, v);
    mark_hits(typed.iter_mut(), marks, pair_marks, d.doubts.as_ref().map(|m| &m[i]));
    serde_json::to_value(&typed).ok()?.as_array().cloned()
}

/// The marks of mic `i` for a target of version `v`: rule CD's, and the pair rule's.
fn marks_of(d: &Decision, i: usize, v: u32) -> (Option<&Vec<Vec<&'static str>>>, Option<&Vec<bool>>) {
    let marks = match (&d.outcome, v) {
        (Ok((by, _)), 1..) => Some(&by[i]),
        // version 5: rule CD off for fewer than two played still applies the guarded shared kick marks
        (Err(off), 5..) => off.kick_by.as_ref().map(|m| &m[i]),
        _ => None,
    };
    let pair_marks = match (&d.pairs, v >= PAIRS_FROM) {
        (Some(Ok(pm)), true) => Some(&pm[i]),
        _ => None,
    };
    (marks, pair_marks)
}

/// Mark the hits of one mic: `Bleed` and `by` on a hit that a rule marks (an edited hit never), the marks of an earlier
/// run off the others. Answers the hits removed, those removed by the pair rule alone and (#777) those that got a
/// doubt mark. A hit that stays in the output gets [`Mark::PairDoubt`] when `doubts` says so (an edited hit never);
/// every other hit loses an old one, so a run with the switch off takes the marks of an earlier run off.
fn mark_hits<'a>(
    hits: impl Iterator<Item = &'a mut drumspike_core::project::Event>,
    marks: Option<&Vec<Vec<&'static str>>>,
    pair_marks: Option<&Vec<bool>>,
    doubts: Option<&Vec<bool>>,
) -> (usize, usize, usize) {
    let (mut removed, mut pair_removed, mut doubted) = (0, 0, 0);
    for (j, e) in hits.enumerate() {
        let by_pair = pair_marks.is_some_and(|m| m[j]);
        let mut by: Vec<&str> = marks.map_or_else(Vec::new, |m| m[j].clone());
        if by_pair {
            by.push("pair");
        }
        let on = !by.is_empty() && !edited(e);
        if on {
            mark(e, Mark::Bleed);
            e.extra.insert("by".into(), json!(by));
            removed += 1;
            pair_removed += usize::from(by_pair && marks.is_none_or(|m| m[j].is_empty()));
        } else {
            clear(e, Mark::Bleed);
            e.extra.shift_remove("by");
        }
        if !on && !edited(e) && doubts.is_some_and(|d| d[j]) {
            mark(e, Mark::PairDoubt);
            doubted += 1;
        } else {
            clear(e, Mark::PairDoubt);
        }
    }
    (removed, pair_removed, doubted)
}

/// The pair rule's answer per mic, or why it is off; `None` when no target runs version 3 or more.
type Pairs = Option<Result<Vec<Vec<bool>>, String>>;

/// The rule's answer for one run: rule CD's marks or why it is off, the shared pairs, the sources read and the pairs.
struct Decision {
    outcome: Marks,
    shared: Vec<String>,
    used: Vec<String>,
    pairs: Pairs,
    /// #777: per mic, per hit, the tom pair doubt marks; `None` when the switch is off, no shared pair exists or a
    /// signal cannot be read.
    doubts: Option<Vec<Vec<bool>>>,
}

/// What [`apply`] wrote: per target the removed hits (all, and by the pair rule alone), the doubt marks and the tracks
/// it changed.
struct Applied {
    tracks: Map<String, Value>,
    pair_tracks: Map<String, Value>,
    doubt_tracks: Map<String, Value>,
    changed: Vec<String>,
}

/// Under the project lock: the tom close mics and the kick and snare sources of the session with their hits, and the
/// targets as indexes into the tom close mics with their versions.
fn gather(op: &Shared, targets: &[(String, u32)]) -> (Vec<Mic>, Vec<Mic>, Vec<(usize, u32)>) {
    let g = lock(op);
    let mut mics = Vec::new();
    let mut srcs = Vec::new();
    for name in g.project.doc.track_order() {
        let Ok(tr) = g.track(&name) else { continue };
        let role = tr.role.as_deref();
        let kind = source_kind(&name, role);
        if !(is_tom_close_mic(&name, role) || kind.is_some()) || tr.follows.is_some() || tr.events.is_none() {
            continue;
        }
        if g.offline(&name) {
            continue;
        }
        let Ok(audio) = g.track_audio(&name) else { continue };
        let evs: Vec<&drumspike_core::project::Event> = tr.events().iter().collect();
        let m = Mic {
            drum: drum_of(&name),
            kind,
            times: evs.iter().map(|e| e.t).collect(),
            cut: evs.iter().map(|e| is_marked(*e, Mark::Cut)).collect(),
            bled: evs.iter().map(|e| is_marked(*e, Mark::Bleed)).collect(),
            edited: evs.iter().map(|e| edited(e)).collect(),
            mix: tr.mix_mode_or_default().to_string(),
            audio,
            name,
        };
        if kind.is_some() {
            srcs.push(m);
        } else {
            mics.push(m);
        }
    }
    let tgt: Vec<(usize, u32)> = targets
        .iter()
        .filter_map(|(n, v)| mics.iter().position(|m| &m.name == n).map(|i| (i, *v)))
        .collect();
    (mics, srcs, tgt)
}

/// Version 3: the pair rule on the hits version 2 left in. Each mic runs its target's version (0 for a mic that is no
/// target).
fn pair_outcome(svc: &Service, mics: &[Mic], tgt: &[(usize, u32)], outcome: &Marks) -> Pairs {
    let pair_versions: Vec<u32> = (0..mics.len())
        .map(|i| tgt.iter().find(|&&(t, _)| t == i).map_or(0, |&(_, v)| v))
        .collect();
    // the pair rule is off when rule CD is off for "fewer than two played": kick and snare bleed on an unplayed tom mic
    // could win there and mark a soft real hit; it stays on for tom tracks edited to digital silence
    let v2: Option<Vec<Vec<bool>>> = outcome
        .as_ref()
        .ok()
        .map(|(by, _)| by.iter().map(|m| m.iter().map(|h| !h.is_empty()).collect()).collect());
    (pair_versions.iter().any(|&v| v >= PAIRS_FROM)).then(|| match outcome {
        Err(r) if r.reason.starts_with(PLAYED_OFF) => Err(format!("the pair rule is off with rule CD: {}", r.reason)),
        _ => pair_rule(svc, mics, &pair_versions, v2.as_ref()),
    })
}

/// Under the project lock: the marks and the `detector` record on every target whose hits did not change while the
/// rule ran. The project is marked dirty.
fn apply(op: &Shared, mics: &[Mic], tgt: &[(usize, u32)], d: &Decision) -> Applied {
    let (outcome, shared, used, pairs) = (&d.outcome, &d.shared, &d.used, &d.pairs);
    let mut tracks = Map::new();
    let mut pair_tracks = Map::new();
    let mut doubt_tracks = Map::new();
    let mut changed = Vec::new();
    let mut g = lock(op);
    for &(i, v) in tgt {
        let Ok(tr) = g.track_mut(&mics[i].name) else { continue };
        let same =
            tr.events().len() == mics[i].times.len() && tr.events().iter().zip(&mics[i].times).all(|(e, &t)| e.t == t);
        if !same {
            continue; // the hits changed while the rule ran: they keep what they have
        }
        let (marks, pair_marks) = marks_of(d, i, v);
        let (removed, pair_removed, doubted) = mark_hits(
            tr.events.iter_mut().flatten(),
            marks,
            pair_marks,
            d.doubts.as_ref().map(|m| &m[i]),
        );
        if let Some(Value::Object(det)) = tr.extra.get_mut("detector") {
            if v == 0 {
                det.shift_remove("bleed_rule");
                det.shift_remove("bleed");
            } else {
                let (on, reason, played) = match outcome {
                    Ok((_, played)) => (true, Value::Null, played[i]),
                    Err(r) => (false, Value::from(r.reason.as_str()), false),
                };
                det.insert("bleed_rule".into(), json!(v));
                let mut rec = json!({"on": on, "reason": reason, "removed": removed, "played": played});
                if !shared.is_empty() {
                    rec["shared"] = json!(shared);
                }
                if v >= SOURCES_FROM && !used.is_empty() {
                    rec["sources"] = json!(used);
                }
                if v >= PAIRS_FROM {
                    rec["pairs"] = pair_record(pairs, pair_removed);
                }
                if d.doubts.is_some() {
                    rec["pair_doubt"] = json!({"marked": doubted});
                }
                det.insert("bleed".into(), rec);
            }
        }
        tracks.insert(mics[i].name.clone(), json!(removed));
        if v >= PAIRS_FROM {
            pair_tracks.insert(mics[i].name.clone(), json!(pair_removed));
        }
        if d.doubts.is_some() {
            doubt_tracks.insert(mics[i].name.clone(), json!(doubted));
        }
        changed.push(mics[i].name.clone());
    }
    g.mark_dirty();
    Applied {
        tracks,
        pair_tracks,
        doubt_tracks,
        changed,
    }
}

/// The session's outcome `{rule, on, reason, played, tracks}` with `shared`, `sources` and `pairs` when present.
fn session_outcome(version: u32, names: &[String], d: &Decision, applied: Applied) -> Value {
    let Applied {
        tracks,
        pair_tracks,
        doubt_tracks,
        ..
    } = applied;
    let (outcome, shared, used, pairs) = (&d.outcome, &d.shared, &d.used, &d.pairs);
    let (on, reason, played) = match outcome {
        Ok((_, played)) => (
            true,
            Value::Null,
            names
                .iter()
                .zip(played)
                .filter(|(_, p)| **p)
                .map(|(n, _)| Value::from(n.as_str()))
                .collect(),
        ),
        Err(r) if version > 0 => (false, Value::from(r.reason.as_str()), Vec::new()),
        Err(_) => (false, Value::Null, Vec::new()),
    };
    let mut out = json!({"rule": version, "on": on, "reason": reason, "played": played, "tracks": tracks});
    if !shared.is_empty() {
        out["shared"] = json!(shared);
    }
    if !used.is_empty() {
        out["sources"] = json!(used);
    }
    if pairs.is_some() {
        let mut rec = pair_record(
            pairs,
            pair_tracks.values().filter_map(Value::as_u64).sum::<u64>() as usize,
        );
        rec["tracks"] = Value::Object(pair_tracks);
        out["pairs"] = rec;
    }
    if d.doubts.is_some() {
        out["pair_doubt"] = json!({"tracks": doubt_tracks});
    }
    out
}

/// The targets of the rule after a stored re-pick of `name` (its recorded version `v`): that track and every other
/// tom close mic of the session with the version its own analysis recorded (none recorded: left out), so the pair rule
/// judges the toms together as the analysis job does (a re-picked tom can win or lose a pair on another tom).
pub(crate) fn repick_targets(svc: &Service, op: &Shared, name: &str, v: u32) -> Vec<(String, u32)> {
    let g = lock(op);
    let mut out = vec![(name.to_string(), v)];
    for n in g.project.doc.track_order() {
        if n == name {
            continue;
        }
        let Ok(tr) = g.track(&n) else { continue };
        if !is_tom_close_mic(&n, tr.role.as_deref()) || tr.follows.is_some() || tr.events.is_none() {
            continue;
        }
        let rv = recorded_bleed_rule(&svc.inner.config, tr.extra.get("detector"));
        if rv > 0 {
            out.push((n, rv));
        }
    }
    out
}

/// [`run_step`] for an open project `sid`: the step the job and the re-pick run after they store (the tests and a
/// tool that set the hits by hand call it).
///
/// # Errors
/// 404 when `sid` is not an open project; `run_step` itself reports nothing as an error.
pub fn run_after(svc: &Service, sid: &str, targets: &[(String, u32)]) -> Result<Option<Value>, AppError> {
    let op = svc.inner.registry.get(sid)?;
    Ok(run_step(svc, &op, targets))
}

/// Version 3: the pair rule over the tom close mics. The output hits are those out of the cut and out of version 2's marks
/// (`v2`: the marks of this run, `None` when rule CD is off); a mic that is no target of this run brings its earlier
/// `bleed` marks. Only a target with version 3 or more can be marked, and never an edited hit. `Err`: why it is off.
fn pair_rule(
    svc: &Service,
    mics: &[Mic],
    versions: &[u32],
    v2: Option<&Vec<Vec<bool>>>,
) -> Result<Vec<Vec<bool>>, String> {
    let unknown: Vec<&str> = mics
        .iter()
        .filter(|m| m.drum.is_none())
        .map(|m| m.name.as_str())
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "the drum of {} cannot be told from the track name",
            unknown.join(", ")
        ));
    }
    let mut decoded = Vec::with_capacity(mics.len());
    for m in mics {
        let d = m
            .audio
            .decode(&svc.inner.media, mix_mode(&m.mix))
            .map_err(|e| format!("{} cannot be read: {}", m.name, e.message))?;
        decoded.push(d);
    }
    let sr = decoded.first().map_or(0, |d| d.sr);
    if decoded.iter().any(|d| d.sr != sr) {
        return Err("the tom tracks have different sample rates".into());
    }
    let output: Vec<Vec<bool>> = mics
        .iter()
        .enumerate()
        .map(|(i, m)| {
            (0..m.times.len())
                .map(|j| {
                    let marked = match (versions[i], v2) {
                        (0, _) => m.bled[j],
                        (_, Some(b)) => b[i][j],
                        (_, None) => false,
                    };
                    // a hit rule CD would mark but that is edited (restored) is in the output
                    !m.cut[j] && !(marked && !m.edited[j])
                })
                .collect()
        })
        .collect();
    let target: Vec<Vec<bool>> = mics
        .iter()
        .enumerate()
        .map(|(i, m)| {
            (0..m.times.len())
                .map(|j| versions[i] >= PAIRS_FROM && !m.edited[j])
                .collect()
        })
        .collect();
    let input: Vec<_> = mics
        .iter()
        .zip(&decoded)
        .enumerate()
        .map(|(i, (m, d))| {
            let mic = PairMic {
                drum: m.drum.as_deref().expect("checked above"),
                signal: &d.samples,
                times: &m.times,
                output: &output[i],
                target: &target[i],
                guarded: versions[i] >= GUARD_FROM,
            };
            (mic, d)
        })
        .collect();
    Ok(svc.inner.step_memo.tom_pairs(&input, sr, &TomBleedParams::default()))
}

/// #777 part A: the tom pair doubt rule ([`drumspike_core::detect::tom_pair::pair_doubts`]) over the shared pairs
/// `merged` (mic indices). The output hits are those out of the cut, rule CD's marks and the pair rule's marks (as
/// [`pair_rule`] counts them); a target is a hit of a mic that runs version 1 or more and is not edited. `None` when a
/// signal cannot be read or the rates differ: the rule marks nothing then and the hits keep what they have.
fn pair_doubt_rule(
    svc: &Service,
    mics: &[Mic],
    tgt: &[(usize, u32)],
    merged: &[(usize, usize)],
    outcome: &Marks,
    pairs: &Pairs,
) -> Option<Vec<Vec<bool>>> {
    let versions: Vec<u32> = (0..mics.len())
        .map(|i| tgt.iter().find(|&&(t, _)| t == i).map_or(0, |&(_, v)| v))
        .collect();
    let decoded: Vec<_> = mics
        .iter()
        .map(|m| m.audio.decode(&svc.inner.media, mix_mode(&m.mix)).ok())
        .collect::<Option<_>>()?;
    let sr = decoded.first().map_or(0, |d| d.sr);
    if decoded.iter().any(|d| d.sr != sr) {
        return None;
    }
    let cd: Option<Vec<Vec<bool>>> = outcome
        .as_ref()
        .ok()
        .map(|(by, _)| by.iter().map(|m| m.iter().map(|h| !h.is_empty()).collect()).collect());
    let output: Vec<Vec<bool>> = mics
        .iter()
        .enumerate()
        .map(|(i, m)| {
            (0..m.times.len())
                .map(|j| {
                    let by_cd = match (versions[i], &cd) {
                        (0, _) => m.bled[j],
                        (_, Some(b)) => b[i][j],
                        (_, None) => false,
                    };
                    let by_pair = versions[i] >= PAIRS_FROM && matches!(pairs, Some(Ok(pm)) if pm[i][j]);
                    !m.cut[j] && !((by_cd || by_pair) && !m.edited[j])
                })
                .collect()
        })
        .collect();
    let target: Vec<Vec<bool>> = mics
        .iter()
        .enumerate()
        .map(|(i, m)| (0..m.times.len()).map(|j| versions[i] >= 1 && !m.edited[j]).collect())
        .collect();
    let input: Vec<DoubtMic> = mics
        .iter()
        .zip(&decoded)
        .enumerate()
        .map(|(i, (m, d))| DoubtMic {
            signal: &d.samples,
            times: &m.times,
            output: &output[i],
            target: &target[i],
        })
        .collect();
    Some(pair_doubts(&input, merged, sr, &TomBleedParams::default()))
}

/// Per mic, per hit: the core rules that mark the hit by name ([`drumspike_core::detect::tom_bleed::TomBleed::by`]).
type RuleBy = Vec<Vec<Vec<&'static str>>>;

/// Decode the mics and run the core rule: per mic the rules that mark each hit and whether it is played, or why it is
/// off. When rule CD is off for fewer than two played, version 5 still applies the guarded shared kick marks (#362):
/// the error carries them (`kick_by`, `None` for digital silence and for the other off states).
type Marks = Result<(RuleBy, Vec<bool>), OffRule>;

/// Why the rule is off, with the marks version 5 applies despite the off state.
struct OffRule {
    reason: String,
    kick_by: Option<RuleBy>,
}

impl OffRule {
    fn plain(reason: String) -> Self {
        OffRule { reason, kick_by: None }
    }
}

/// What [`rule`] answers: the marks, the notes of the shared pairs, the sources read and (#777) the shared pairs as mic
/// indices.
type RuleRun = (Marks, Vec<String>, Vec<String>, Vec<(usize, usize)>);

/// [`rule_marks`] with the notes of the shared pairs counted as one drum ("t3 and t4 hear one drum: counted as one")
/// and the names of the kick and snare sources the rule read (version 2).
fn rule(svc: &Service, mics: &[Mic], srcs: &[Mic], names: &[String]) -> RuleRun {
    let mut shared = Vec::new();
    let mut used = Vec::new();
    let mut merged = Vec::new();
    let marks = rule_marks(svc, mics, srcs, names, &mut shared, &mut used, &mut merged);
    (marks, shared, used, merged)
}

/// `merged` receives the shared pairs counted as one drum (mic indices), whether the rule is on or off.
fn rule_marks(
    svc: &Service,
    mics: &[Mic],
    srcs: &[Mic],
    names: &[String],
    shared: &mut Vec<String>,
    used: &mut Vec<String>,
    merged: &mut Vec<(usize, usize)>,
) -> Marks {
    let unknown: Vec<&str> = mics
        .iter()
        .filter(|m| m.drum.is_none())
        .map(|m| m.name.as_str())
        .collect();
    if !unknown.is_empty() {
        // two mics of one drum must never explain each other: without the drum the rule cannot tell them
        return Err(OffRule::plain(format!(
            "the drum of {} cannot be told from the track name",
            unknown.join(", ")
        )));
    }
    let mut decoded = Vec::with_capacity(mics.len());
    for m in mics {
        let d = m
            .audio
            .decode(&svc.inner.media, mix_mode(&m.mix))
            .map_err(|e| OffRule::plain(format!("{} cannot be read: {}", m.name, e.message)))?;
        decoded.push(d);
    }
    let sr = decoded.first().map_or(0, |d| d.sr);
    if decoded.iter().any(|d| d.sr != sr) {
        return Err(OffRule::plain("the tom tracks have different sample rates".into()));
    }
    let input: Vec<_> = mics
        .iter()
        .zip(&decoded)
        .map(|(m, d)| {
            let mic = TomMic {
                drum: m.drum.clone().expect("checked above"),
                signal: &d.samples,
                hits: m.times.iter().map(|t| (t * f64::from(sr)).round() as i64).collect(),
            };
            (mic, d)
        })
        .collect();
    // version 2: a source that cannot be read or has another rate is left out
    let mut src_dec = Vec::with_capacity(srcs.len());
    for m in srcs {
        if let Ok(d) = m.audio.decode(&svc.inner.media, mix_mode(&m.mix))
            && d.sr == sr
        {
            src_dec.push((m, d));
        }
    }
    let sources: Vec<_> = src_dec
        .iter()
        .map(|(m, d)| {
            let mic = SourceMic {
                kind: m.kind.expect("a source"),
                signal: &d.samples,
                hits: m.times.iter().map(|t| (t * f64::from(sr)).round() as i64).collect(),
            };
            (mic, d)
        })
        .collect();
    used.extend(src_dec.iter().map(|(m, _)| m.name.clone()));
    let r = svc
        .inner
        .step_memo
        .tom_bleed(&input, &sources, sr, &TomBleedParams::default())
        .map_err(|e| OffRule::plain(e.to_string()))?;
    merged.extend(r.merged.iter().copied());
    shared.extend(
        r.merged
            .iter()
            .map(|&(a, b)| format!("{} and {} hear one drum: counted as one", names[a], names[b])),
    );
    match &r.off {
        Some(off) => Err(OffRule {
            reason: off_reason(off, names),
            kick_by: matches!(off, Off::FewerThanTwoPlayed { .. }).then(|| r.by.clone()),
        }),
        None => Ok((r.by, r.mics.iter().map(|m| m.played).collect())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(pin: Option<u32>) -> ServiceConfig {
        ServiceConfig {
            bleed_rule: pin,
            ..ServiceConfig::default()
        }
    }

    #[test]
    fn versions_of_an_analysis_and_of_a_repick() {
        assert_eq!(parse_bleed_rule(" 1 "), Some(1));
        assert_eq!(parse_bleed_rule("0"), Some(0));
        assert_eq!(parse_bleed_rule("2"), Some(2));
        assert_eq!(parse_bleed_rule("3"), Some(3));
        assert_eq!(parse_bleed_rule("4"), Some(4));
        assert_eq!(parse_bleed_rule("5"), Some(5));
        assert_eq!(parse_bleed_rule("on"), None);
        assert_eq!(analysis_bleed_rule(&cfg(None)), BLEED_RULE);
        assert_eq!(analysis_bleed_rule(&cfg(Some(0))), 0);
        let det = json!({"detector": "rust-dsp", "refine": 3, "bleed_rule": 1});
        assert_eq!(recorded_bleed_rule(&cfg(None), Some(&det)), 1);
        assert_eq!(
            recorded_bleed_rule(&cfg(None), Some(&json!({"bleed_rule": 2}))),
            2,
            "version 2 stays 2"
        );
        assert_eq!(recorded_bleed_rule(&cfg(None), Some(&json!({"bleed_rule": 3}))), 3);
        assert_eq!(
            recorded_bleed_rule(&cfg(Some(2)), Some(&json!({"bleed_rule": 3}))),
            2,
            "the pin wins"
        );
        assert_eq!(BLEED_RULE, 5);
        assert_eq!(GUARD_FROM, 4, "the keep guard runs from version 4");
        assert_eq!(PAIRS_FROM, 3);
        assert_eq!(
            recorded_bleed_rule(&cfg(None), Some(&json!({"refine": 3}))),
            0,
            "before P4-14: no rule"
        );
        assert_eq!(recorded_bleed_rule(&cfg(None), None), 0);
        assert_eq!(
            recorded_bleed_rule(&cfg(None), Some(&json!({"bleed_rule": 9}))),
            BLEED_RULE
        );
        assert_eq!(recorded_bleed_rule(&cfg(Some(0)), Some(&det)), 0, "the pin wins");
    }

    #[test]
    fn the_pair_record_names_the_outcome() {
        assert_eq!(
            pair_record(&Some(Ok(vec![vec![false]])), 4),
            json!({"on": true, "reason": null, "removed": 4})
        );
        assert_eq!(
            pair_record(&Some(Err("why".into())), 4),
            json!({"on": false, "reason": "why", "removed": 0})
        );
        assert_eq!(PAIRS_FROM, 3);
    }

    #[test]
    fn close_mics_marks_and_reasons() {
        assert!(is_tom_close_mic("t1 hh_02", Some("tom")));
        assert!(
            !is_tom_close_mic("t1 sampl_01", Some("tom")),
            "a sample track is no close mic"
        );
        assert!(!is_tom_close_mic("t trigger", Some("tom")));
        assert!(!is_tom_close_mic("t2", Some("snare")));
        assert!(!is_tom_close_mic("t2", None));
        assert_eq!(source_kind("s top", Some("snare")), Some(SourceKind::Snare));
        assert_eq!(source_kind("Kick In 421", Some("kick")), Some(SourceKind::Kick));
        for (name, role) in [
            ("s sampl trig_01", "snare"),
            ("s trigger_03", "snare"),
            ("k samp 1_01", "kick"),
            ("k triggerr_03", "kick"),
            ("KickSmpl", "kick"),
            ("s top", "tom"),
            ("oh", "other"),
        ] {
            assert_eq!(source_kind(name, Some(role)), None, "{name} is no source");
        }
        assert!(is_bleed(&json!({"t": 1, "bleed": true})));
        assert!(!is_bleed(&json!({"t": 1, "bleed": false})) && !is_bleed(&json!({"t": 1})));
        let names = vec!["t1".to_string(), "t2".to_string()];
        assert_eq!(
            off_reason(&Off::FewerThanTwoPlayed { played: vec![1] }, &names),
            "fewer than two played tom close mics (played: t2)"
        );
        assert_eq!(
            off_reason(&Off::FewerThanTwoPlayed { played: vec![] }, &names),
            "fewer than two played tom close mics (played: none)"
        );
        assert!(off_reason(&Off::DigitalSilence { mics: vec![0, 1] }, &names).contains("digital silence (t1, t2)"));
        let mut e = drumspike_core::project::Event::new(1.0, 100);
        assert!(!edited(&e));
        e.orig = Some(0.9);
        assert!(edited(&e));
        e.orig = None;
        e.added = Some(true);
        assert!(edited(&e));
        e.added = None;
        e.edited = Some(true);
        assert!(edited(&e), "a restored hit");
    }
}
