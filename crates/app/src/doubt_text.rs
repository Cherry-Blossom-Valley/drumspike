//! #821: the words of the info line. One table holds every reason that `track_confidence` can give for a hit, in two
//! texts: the plain one, which says what the engineer hears or sees (the page and the plugin show it), and the technical
//! one, which names the detector rule (agents and Training Mode read it, in `why_technical`).
//!
//! The plain text rules: at most [`PLAIN_MAX_CHARS`] characters, no detector term, no ticket number, no version name
//! (the test `every_plain_text_is_short_and_free_of_detector_terms` goes through every mark, every gate and every
//! other reason). Two reasons with the same plain text show once; at most [`PLAIN_MAX_REASONS`] show, the strongest
//! first. The strength of a reason is the factor it gives to `c` (a lower factor is stronger); it only orders the
//! text, it never changes `c` or `doubt`.

use drumspike_core::detect::onset::Gate;
use serde_json::{Value, json};

use crate::policy::Mark;

/// A plain text is at most this many characters.
pub const PLAIN_MAX_CHARS: usize = 40;
/// The info line shows at most this many reasons.
pub const PLAIN_MAX_REASONS: usize = 2;

/// One reason of a rating.
#[derive(Clone, Debug, PartialEq)]
pub struct Reason {
    /// What the engineer hears or sees.
    pub plain: String,
    /// The detector rule behind it, for agents and Training Mode.
    pub technical: String,
    /// The factor this reason gives to `c` times 100 (lower = stronger); orders the plain texts.
    pub rank: u32,
}

impl Reason {
    fn new(plain: impl Into<String>, technical: impl Into<String>, factor: f64) -> Self {
        Reason {
            plain: plain.into(),
            technical: technical.into(),
            rank: (factor * 100.0).round() as u32,
        }
    }
}

/// The marks that cap a hit's confidence: (mark, plain, technical). The caps are in `confidence::tag_cap`.
pub const MARK_TEXTS: [(Mark, &str, &str); 7] = [
    (
        Mark::Rescue,
        "quiet kick, found in a second look",
        "kick rescue (no model hit)",
    ),
    (
        Mark::Learned,
        "added from your Learn examples",
        "Learn Add (under the Sensitivity)",
    ),
    (Mark::Roll, "part of a fast roll", "roll fill"),
    (Mark::Flam, "very close second stroke (flam)", "flam second stroke"),
    (
        Mark::Stage8,
        "tom stroke to check by ear",
        "stage 8: real tom stroke the reference lacks",
    ),
    (
        Mark::PairDoubt,
        "much louder on the other tom mic",
        "much louder on the other tom mic",
    ),
    (
        Mark::KickDoubt,
        "tom hit, not on the inner kick mic",
        "tom hit, not on the inner kick mic",
    ),
];

/// The candidate gates that name themselves: (gate, plain, technical).
pub const GATE_TEXTS: [(Gate, &str, &str); 3] = [
    (
        Gate::Soft,
        "very soft hit, a ghost note",
        "soft gate: ghost note below the level gate",
    ),
    (
        Gate::Shape,
        "quiet hit that sounds like a louder one",
        "shape rescue below the level gate",
    ),
    (
        Gate::WeakAttack,
        "soft attack",
        "weak flux, kept by the time-domain attack",
    ),
];

/// The reason of a tag, with its cap as the factor.
#[must_use]
pub fn mark(m: Mark, cap: f64) -> Option<Reason> {
    MARK_TEXTS
        .iter()
        .find(|(k, _, _)| *k == m)
        .map(|&(_, plain, tech)| Reason::new(plain, tech, cap))
}

/// The reason of a gate verdict that kept a hit through a rescue, `None` for a gate with no text.
#[must_use]
pub fn gate(g: Gate) -> Option<Reason> {
    GATE_TEXTS
        .iter()
        .find(|(k, _, _)| *k == g)
        .map(|&(_, plain, tech)| Reason::new(plain, tech, 0.35))
}

/// A weak model peak: `factor` is the margin factor.
#[must_use]
pub fn margin(strength: f64, threshold: f64, factor: f64) -> Reason {
    Reason::new(
        "the app is unsure this is a hit",
        format!("weak model peak: {strength:.2} for a threshold of {threshold:.2}"),
        factor,
    )
}

/// A hit under the track median by `db` dB: `factor` is the level factor.
#[must_use]
pub fn level(db: f64, factor: f64) -> Reason {
    Reason::new(
        format!("{db:.0} dB softer than usual"),
        format!("{db:.0} dB under the track median"),
        factor,
    )
}

/// A doubtful hit with no other reason.
#[must_use]
pub fn unsure() -> Reason {
    Reason::new("not sure about this hit", "low confidence", 0.5)
}

/// A hit the user added or moved.
#[must_use]
pub fn by_hand() -> Reason {
    Reason::new("you edited this hit", "edited by hand", 1.0)
}

/// A hit that is not in the output.
#[must_use]
pub fn out_of_output() -> Reason {
    Reason::new("not in the output", "not in the output", 1.0)
}

/// A hit of a track that follows another track.
#[must_use]
pub fn follows() -> Reason {
    Reason::new("copied from another track", "follows another track", 1.0)
}

/// Training Mode: no counting edge at the stored position.
#[must_use]
pub fn no_edge(factor: f64) -> Reason {
    Reason::new(
        "start of the hit is hard to place",
        "no steep edge, foot fallback",
        factor,
    )
}

/// Training Mode: a noisy line before the hit, `share` of the peak.
#[must_use]
pub fn noisy_line(share: f64, factor: f64) -> Reason {
    Reason::new(
        "noisy before the hit",
        format!("line noise {:.1} % of the peak", share * 100.0),
        factor,
    )
}

/// Training Mode: a sloping line before the hit, `slope` per ms (signed).
#[must_use]
pub fn sloping_line(slope: f64, factor: f64) -> Reason {
    Reason::new(
        "unsteady level before the hit",
        format!(
            "line {} {:.1} % per ms",
            if slope.is_sign_negative() { "falls" } else { "rises" },
            slope.abs() * 100.0
        ),
        factor,
    )
}

/// Training Mode: onset estimates `samples` apart.
#[must_use]
pub fn onset_spread(samples: f64, factor: f64) -> Reason {
    let n = if samples.fract() == 0.0 {
        (samples as i64).to_string()
    } else {
        samples.to_string()
    };
    Reason::new(
        "start of the hit is hard to place",
        format!("onset estimates {n} samples apart"),
        factor,
    )
}

/// The plain texts of `reasons` for the info line: the strongest first (a stable sort: the order of the list
/// breaks a tie), a text that repeats once, at most [`PLAIN_MAX_REASONS`].
#[must_use]
pub fn plain(reasons: &[Reason]) -> Vec<String> {
    let mut sorted: Vec<&Reason> = reasons.iter().collect();
    sorted.sort_by_key(|r| r.rank);
    let mut out: Vec<String> = Vec::new();
    for r in sorted {
        if out.len() == PLAIN_MAX_REASONS {
            break;
        }
        if !out.contains(&r.plain) {
            out.push(r.plain.clone());
        }
    }
    out
}

/// The technical texts of `reasons`, all of them, in the order they were found.
#[must_use]
pub fn technical(reasons: &[Reason]) -> Vec<String> {
    reasons.iter().map(|r| r.technical.clone()).collect()
}

/// The `why` of an answer entry, and `why_technical` next to it when `with_technical` is set (Training Mode).
pub fn write_why(entry: &mut Value, reasons: &[Reason], with_technical: bool) {
    entry["why"] = json!(plain(reasons));
    if with_technical {
        entry["why_technical"] = json!(technical(reasons));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of the detector that an engineer cannot act on.
    const DETECTOR_TERMS: [&str; 18] = [
        "gate",
        "flux",
        "model",
        "rescue",
        "threshold",
        "activation",
        "median",
        "foot",
        "edge",
        "onset",
        "sensitivity",
        "stage",
        "detector",
        "candidate",
        "version",
        "rule",
        "line noise",
        "samples apart",
    ];

    fn check_plain(text: &str) {
        assert!(!text.is_empty(), "empty text");
        assert!(text.chars().count() <= PLAIN_MAX_CHARS, "too long: {text}");
        let digit_hash = text
            .char_indices()
            .any(|(i, c)| c == '#' && text[i + 1..].starts_with(|d: char| d.is_ascii_digit()));
        assert!(!digit_hash && !text.contains('#'), "ticket number: {text}");
        let low = text.to_lowercase();
        for term in DETECTOR_TERMS {
            assert!(!low.contains(term), "detector term `{term}` in: {text}");
        }
    }

    #[test]
    fn every_plain_text_is_short_and_free_of_detector_terms() {
        // every mark that caps a hit has a text, and every text of the table is for such a mark
        for m in Mark::ALL {
            let capped = crate::confidence::tag_cap(&json!({"t": 1.0, m.key(): true}));
            let text = MARK_TEXTS.iter().find(|(k, _, _)| *k == m);
            assert_eq!(capped.is_some(), text.is_some(), "{m:?}");
        }
        for (_, plain, _) in MARK_TEXTS {
            check_plain(plain);
        }
        // every gate: a text for the three that name themselves, none for the others
        for g in [
            Gate::Level,
            Gate::WeakFlux,
            Gate::WeakAttack,
            Gate::Shape,
            Gate::Gap,
            Gate::CrossBleed,
            Gate::Soft,
        ] {
            let named = matches!(g, Gate::Soft | Gate::Shape | Gate::WeakAttack);
            assert_eq!(gate(g).is_some(), named, "{g:?}");
        }
        for (_, plain, _) in GATE_TEXTS {
            check_plain(plain);
        }
        // the other reasons, with their widest numbers
        for r in [
            margin(0.36, 0.3, 0.2),
            level(100.0, 0.0),
            unsure(),
            by_hand(),
            out_of_output(),
            follows(),
            no_edge(0.4),
            noisy_line(0.018, 0.45),
            sloping_line(-0.009, 0.45),
            onset_spread(6.5, 0.4),
        ] {
            check_plain(&r.plain);
        }
    }

    #[test]
    fn the_technical_texts_are_the_old_ones() {
        assert_eq!(level(18.0, 0.25).technical, "18 dB under the track median");
        assert_eq!(level(18.0, 0.25).plain, "18 dB softer than usual");
        assert_eq!(
            margin(0.36, 0.3, 0.2).technical,
            "weak model peak: 0.36 for a threshold of 0.30"
        );
        assert_eq!(onset_spread(6.0, 0.4).technical, "onset estimates 6 samples apart");
        assert_eq!(sloping_line(0.009, 0.45).technical, "line rises 0.9 % per ms");
        assert_eq!(sloping_line(-0.009, 0.45).technical, "line falls 0.9 % per ms");
        assert_eq!(noisy_line(0.018, 0.45).technical, "line noise 1.8 % of the peak");
    }

    #[test]
    fn plain_shows_the_strongest_two_once_each() {
        let rs = vec![
            level(18.0, 0.25),              // rank 25
            mark(Mark::Flam, 0.5).unwrap(), // rank 50
            no_edge(0.4),                   // rank 40
            onset_spread(6.0, 0.4),         // same plain text as no_edge
            mark(Mark::Roll, 0.4).unwrap(), // rank 40
        ];
        assert_eq!(
            plain(&rs),
            vec![
                "18 dB softer than usual".to_string(),
                "start of the hit is hard to place".to_string()
            ]
        );
        // the technical list keeps all, in the order found
        assert_eq!(technical(&rs).len(), 5);
        assert!(plain(&[]).is_empty());
    }

    #[test]
    fn write_why_adds_the_technical_key_only_on_request() {
        let rs = vec![unsure()];
        let mut a = json!({"c": 0.1, "doubt": true});
        write_why(&mut a, &rs, false);
        assert_eq!(a, json!({"c": 0.1, "doubt": true, "why": ["not sure about this hit"]}));
        write_why(&mut a, &rs, true);
        assert_eq!(a["why_technical"], json!(["low confidence"]));
    }
}
