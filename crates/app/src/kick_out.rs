//! The kick-out doubt step (#816): an outer kick hit that a tom explains gets the mark `kick_doubt`.
//!
//! Core rule: [`drumspike_core::detect::kick_out`]. This step gathers the session's kick mics (role `kick`, no sample
//! or trigger track, no follower) and tom close mics, pairs each outer kick mic ([`is_outer_mic`]) with the other kick
//! mics of its drum ([`drum_of`]), marks the hits and takes the mark off every other hit of an outer mic, so a run with
//! the switch off (`DRUMSPIKE_KICK_OUT_RULE`, [`RuleSet::kick_out`]) takes the marks of an earlier run off. Version 0
//! writes nothing when no mark exists and answers `None`: no new key in any answer.
//!
//! The rule marks; it removes nothing. An edited hit is never marked.

use drumspike_core::detect::kick_out::{OuterMic, kick_out_doubts};
use drumspike_core::rules::KickOutRule;
use serde_json::{Map, Value, json};

use crate::Service;
use crate::policy::{Mark, clear, is_marked, mark};
use crate::registry::{Shared, lock};
use crate::roles::{drum_of, is_outer_mic, is_sample_name};
use crate::tom_bleed::{edited, is_tom_close_mic, source_kind};
use drumspike_core::detect::tom_bleed::SourceKind;

/// The version of a new analysis: the configuration's pin (0 unless the switch is set).
#[must_use]
pub fn analysis_kick_out_rule(cfg: &crate::ServiceConfig) -> u32 {
    cfg.rules.kick_out.version()
}

/// One kick mic of the session.
struct KickMic {
    name: String,
    drum: Option<String>,
    outer: bool,
    times: Vec<f64>,
    output: Vec<bool>,
    target: Vec<bool>,
}

/// Under the project lock: the kick mics and the output hit times of the tom close mics.
fn gather(op: &Shared) -> (Vec<KickMic>, Vec<Vec<f64>>) {
    let g = lock(op);
    let (mut kicks, mut toms) = (Vec::new(), Vec::new());
    for name in g.project.doc.track_order() {
        let Ok(tr) = g.track(&name) else { continue };
        if tr.follows.is_some() || tr.events.is_none() || is_sample_name(&name) || g.offline(&name) {
            continue;
        }
        let role = tr.role.as_deref();
        let evs = tr.events();
        if is_tom_close_mic(&name, role) {
            let out: Vec<f64> = evs
                .iter()
                .filter(|e| !is_marked(*e, Mark::Cut) && !is_marked(*e, Mark::Bleed))
                .map(|e| e.t)
                .collect();
            toms.push(out);
        } else if source_kind(&name, role) == Some(SourceKind::Kick) {
            kicks.push(KickMic {
                drum: drum_of(&name),
                outer: is_outer_mic(&name),
                times: evs.iter().map(|e| e.t).collect(),
                output: evs
                    .iter()
                    .map(|e| !is_marked(e, Mark::Cut) && !is_marked(e, Mark::Bleed))
                    .collect(),
                target: evs.iter().map(|e| !edited(e)).collect(),
                name,
            });
        }
    }
    (kicks, toms)
}

/// The doubt marks per outer kick mic (by index into `kicks`); `None` for a mic that is no outer mic with an inner
/// partner.
fn decide(kicks: &[KickMic], toms: &[Vec<f64>], on: bool) -> Vec<Option<Vec<bool>>> {
    let tom_refs: Vec<&[f64]> = toms.iter().map(Vec::as_slice).collect();
    kicks
        .iter()
        .map(|k| {
            if !k.outer || k.drum.is_none() {
                return None;
            }
            let inner: Vec<&[f64]> = kicks
                .iter()
                .filter(|o| !o.outer && o.drum == k.drum)
                .map(|o| o.times.as_slice())
                .collect();
            if inner.is_empty() {
                return None;
            }
            let marks = if on {
                let outer = OuterMic {
                    times: &k.times,
                    output: &k.output,
                    target: &k.target,
                };
                kick_out_doubts(&outer, &inner, &tom_refs)
            } else {
                vec![false; k.times.len()]
            };
            Some(marks)
        })
        .collect()
}

/// Run the step after an analysis or a re-pick: `targets` are the tracks that changed. The step runs when one of them
/// is a kick mic or a tom close mic (the tom hits explain the kick hits). Answers `{rule, tracks: {outer mic: marked}}`,
/// or `None` when the switch is off, or no outer kick mic has an inner partner. With the switch off it takes the marks
/// of an earlier run off.
pub(crate) fn run_step(svc: &Service, op: &Shared, targets: &[(String, u32)]) -> Option<Value> {
    let relevant = {
        let g = lock(op);
        targets.iter().any(|(n, _)| {
            g.track(n).is_ok_and(|tr| {
                let role = tr.role.as_deref();
                is_tom_close_mic(n, role) || source_kind(n, role) == Some(SourceKind::Kick)
            })
        })
    };
    if !relevant {
        return None;
    }
    let on = svc.inner.config.rules.kick_out == KickOutRule::Doubt;
    let (kicks, toms) = gather(op);
    let answers = decide(&kicks, &toms, on);
    let mut tracks = Map::new();
    let mut changed = Vec::new();
    {
        let mut g = lock(op);
        for (k, marks) in kicks.iter().zip(&answers) {
            let Some(marks) = marks else { continue };
            let Ok(tr) = g.track_mut(&k.name) else { continue };
            let same = tr.events().len() == k.times.len() && tr.events().iter().zip(&k.times).all(|(e, &t)| e.t == t);
            if !same {
                continue; // the hits changed while the rule ran: they keep what they have
            }
            let (mut marked, mut flipped) = (0usize, false);
            for (e, &m) in tr.events.iter_mut().flatten().zip(marks) {
                let had = is_marked(e, Mark::KickDoubt);
                if m && !edited(e) {
                    mark(e, Mark::KickDoubt);
                    marked += 1;
                } else {
                    clear(e, Mark::KickDoubt);
                }
                flipped |= had != is_marked(e, Mark::KickDoubt);
            }
            tracks.insert(k.name.clone(), json!(marked));
            if flipped {
                changed.push(k.name.clone());
            }
        }
        if !changed.is_empty() {
            g.mark_dirty();
        }
    }
    for name in &changed {
        crate::follow::refresh_followers(svc, op, name);
    }
    (on && !tracks.is_empty()).then(|| json!({"rule": 1, "tracks": Value::Object(tracks)}))
}

/// [`run_step`] for an open project `sid` (the tests and a tool that set the hits by hand call it).
///
/// # Errors
/// 404 when `sid` is not an open project; the step itself reports nothing as an error.
pub fn run_after(svc: &Service, sid: &str, targets: &[(String, u32)]) -> Result<Option<Value>, crate::error::AppError> {
    let op = svc.inner.registry.get(sid)?;
    Ok(run_step(svc, &op, targets))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kick(name: &str, times: &[f64]) -> KickMic {
        KickMic {
            name: name.into(),
            drum: drum_of(name),
            outer: is_outer_mic(name),
            times: times.to_vec(),
            output: vec![true; times.len()],
            target: vec![true; times.len()],
        }
    }

    #[test]
    fn an_outer_mic_is_judged_against_the_inner_mic_of_its_own_drum_and_a_lone_kick_mic_is_not_judged() {
        let toms = vec![vec![1.0, 2.0]];
        let kicks = [kick("Kick In", &[2.0]), kick("Kick Out", &[1.001, 2.001])];
        let d = decide(&kicks, &toms, true);
        assert_eq!(d[0], None, "the inner mic is never judged");
        assert_eq!(d[1], Some(vec![true, false]));
        // switch off: the answer is all false (the step takes old marks off), same shape
        assert_eq!(decide(&kicks, &toms, false)[1], Some(vec![false, false]));
        // no inner mic: nothing to compare with
        assert_eq!(decide(&[kick("Kick Out", &[1.0])], &toms, true), vec![None]);
        // another drum's inner mic does not count
        let two = [kick("Kick 2 In", &[1.0]), kick("Kick 1 Out", &[1.0])];
        assert_eq!(decide(&two, &toms, true)[1], None);
    }
}
