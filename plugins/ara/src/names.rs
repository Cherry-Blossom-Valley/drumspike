//! The display names of the tracks (M1b10, #558).
//!
//! The identity of a track (the key of its hits, its file names, the ARA archive) is the track name
//! the service gave it, made from the name of the audio source. A DAW may give the audio source a
//! machine name (LUNA: 32 hex characters), so the page shows another name: the name that the user
//! sees in the DAW. The display name is a label. It is never a key.
//!
//! The rule, in this order, for the first playback region of a track (the lowest start in song
//! time; the region that the host made first wins a tie):
//!
//! 1. the name of the region sequence (the DAW track) of that region,
//! 2. the name of that playback region,
//! 3. the name of the audio source: the track name as it was before this change.
//!
//! A track without a playback region has the third.
//!
//! #772: a DAW may name its tracks in a generic way (LUNA: two imported files "Kick In" and "Snare Top" lie on tracks
//! that LUNA calls "Drums"). When the name of the DAW track gives no role (`guess_role`, the one table of the app) and
//! the names of the playback regions (the clips) of the track all give one role, the display name is the name of the
//! first clip, and the name of the DAW track is the tooltip (`clip_daw_names`). Clips that disagree change nothing. Two tracks that get the same display name show
//! a difference: the later one (by the creation order of the sources) gets a number, `Kick (2)`.
//! The function has no host or ARA type in it, so a unit test can reach every case.

use std::collections::HashMap;

/// The longest display name in characters (the page shows it in one line).
const MAX_CHARS: usize = 120;

/// One playback region of a track as the rule needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionView {
    /// Where the region starts in song time (seconds).
    pub start_play: f64,
    /// The creation order of the region (a tie in `start_play` goes to the lower one).
    pub id: u64,
    /// The name of the region sequence of the region, when it has one and the host gave it a name.
    pub sequence_name: Option<String>,
    /// The name of the playback region.
    pub region_name: Option<String>,
    /// The `orderIndex` of the region sequence (the DAW track order).
    pub sequence_order: Option<i32>,
}

/// One track: its identity, the creation order of its source and its regions.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackView {
    /// The track name (the key; never changed here).
    pub track: String,
    /// The creation index of the source of the track.
    pub seq: usize,
    pub regions: Vec<RegionView>,
}

/// The switch of the check: the fault runs break one part of the rule each. A delivery build
/// reads none (see `crate::test_switch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fault {
    /// The host names are ignored: every track keeps its own name.
    pub ignore: bool,
    /// The name of the region wins over the name of the region sequence.
    pub region_first: bool,
    /// Two tracks with one name stay with one name.
    pub no_number: bool,
    /// #772: the clip names are never used (the way before).
    pub no_clip: bool,
    /// #772: a clip name that gives a role wins also over a DAW track name that gives one.
    pub clip_over_track: bool,
    /// #772: the first clip that gives a role decides, also when other clips give another role.
    pub clip_any: bool,
    /// #795: the order of the DAW tracks is not given to the page (the page keeps the order of the document).
    pub no_order: bool,
}

impl Fault {
    #[must_use]
    pub fn read() -> Fault {
        match crate::test_switch("DS_ARA_NAMES_FAULT").as_deref() {
            Ok("ignore") => Fault {
                ignore: true,
                ..Fault::default()
            },
            Ok("region-first") => Fault {
                region_first: true,
                ..Fault::default()
            },
            Ok("no-number") => Fault {
                no_number: true,
                ..Fault::default()
            },
            Ok("no-clip") => Fault {
                no_clip: true,
                ..Fault::default()
            },
            Ok("clip-over-track") => Fault {
                clip_over_track: true,
                ..Fault::default()
            },
            Ok("clip-any") => Fault {
                clip_any: true,
                ..Fault::default()
            },
            Ok("no-order") => Fault {
                no_order: true,
                ..Fault::default()
            },
            _ => Fault::default(),
        }
    }
}

/// A host name made safe for a label: control characters leave, white space is trimmed and cut to
/// [`MAX_CHARS`]. An empty result is no name.
fn clean(name: &str) -> Option<String> {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    let kept = kept.trim();
    if kept.is_empty() {
        return None;
    }
    Some(kept.chars().take(MAX_CHARS).collect())
}

/// The label of a region for the role guess: the name of its region sequence, else its own name,
/// each cleaned (the rule of the module text, items 1 and 2).
#[must_use]
pub fn pick_label(sequence_name: Option<&str>, region_name: Option<&str>) -> Option<String> {
    sequence_name.and_then(clean).or_else(|| region_name.and_then(clean))
}

/// #772: the name of the clip that tells the role of a track whose DAW track name tells none. `sequence_name` is the name of the DAW
/// track, `clips` the names of the playback regions of the track in song order (`None`: a clip with no name). The answer is the first
/// clip name (cleaned) when
///
/// - the DAW track name gives no role (`guess_role`, the table of the app, no list of generic names) and is no room, bus or mix name,
/// - and every clip has a name that gives a role, and all these roles are one.
///
/// A track with no clip, a clip with no name or a name with no role, or two roles, gives `None`: the track keeps its DAW name.
#[must_use]
pub fn clip_name(sequence_name: Option<&str>, clips: &[Option<&str>], fault: Fault) -> Option<String> {
    use drumspike_app::roles::{guess_role, is_excluded_name};
    if fault.no_clip {
        return None;
    }
    let seq = sequence_name.and_then(clean);
    if let Some(q) = seq.as_deref() {
        // the DAW track name decides when it gives a role; a room, bus or mix name says "no close mic" and is not overruled
        if !fault.clip_over_track && (guess_role(q).is_some() || is_excluded_name(q)) {
            return None;
        }
    }
    let mut role: Option<&'static str> = None;
    let mut pick: Option<String> = None;
    for c in clips {
        let name = c.and_then(clean);
        let r = name.as_deref().and_then(guess_role);
        let (Some(name), Some(r)) = (name, r) else {
            if fault.clip_any {
                continue;
            }
            return None;
        };
        match role {
            None => {
                role = Some(r);
                pick = Some(name);
            }
            Some(old) if old != r && !fault.clip_any => return None,
            _ => {}
        }
    }
    pick
}

/// The first region of a track by song position (a tie goes to the region made first).
fn first_region(t: &TrackView) -> Option<&RegionView> {
    t.regions
        .iter()
        .min_by(|a, b| a.start_play.total_cmp(&b.start_play).then(a.id.cmp(&b.id)))
}

/// The clip name of a track (#772): see [`clip_name`]; the DAW track is the one of the first region.
fn track_clip_name(t: &TrackView, fault: Fault) -> Option<String> {
    let first = first_region(t)?;
    let mut regions: Vec<&RegionView> = t.regions.iter().collect();
    regions.sort_by(|a, b| a.start_play.total_cmp(&b.start_play).then(a.id.cmp(&b.id)));
    let names: Vec<Option<&str>> = regions.iter().map(|r| r.region_name.as_deref()).collect();
    // only a track that has a DAW track name is renamed: a name that came from the clip already is the clip name
    first.sequence_name.as_deref().and_then(clean)?;
    clip_name(first.sequence_name.as_deref(), &names, fault)
}

/// The display name of one track before the numbers: the rule of the module text. The second item is the name of the DAW track when
/// the display name is a clip name (#772).
fn raw_name(t: &TrackView, fault: Fault) -> (String, Option<String>) {
    if fault.ignore {
        return (t.track.clone(), None);
    }
    let Some(r) = first_region(t) else {
        return (t.track.clone(), None);
    };
    let seq = r.sequence_name.as_deref().and_then(clean);
    if let Some(clip) = track_clip_name(t, fault) {
        return (clip, seq);
    }
    let region = r.region_name.as_deref().and_then(clean);
    let pick = if fault.region_first {
        region.or(seq)
    } else {
        seq.or(region)
    };
    (pick.unwrap_or_else(|| t.track.clone()), None)
}

/// #772: the tracks whose display name is a clip name, with the name of their DAW track (the page shows it as the tooltip and marks the
/// role hint "from the clip name"). A track keeps its name when the clips tell nothing.
#[must_use]
pub fn clip_daw_names(tracks: &[TrackView], fault: Fault) -> HashMap<String, String> {
    tracks
        .iter()
        .filter_map(|t| raw_name(t, fault).1.map(|daw| (t.track.clone(), daw)))
        .collect()
}

/// The display name of every track, by track name. Equal names (compared without case) get a
/// number in the order of the DAW tracks (the `orderIndex` of the region sequence of the first
/// region, then the creation index of the source): the first keeps its name, the next ones are
/// `name (2)`, `name (3)`. A numbered name that another track already shows is skipped. The order
/// does not depend on the order in which the host made its objects.
#[must_use]
pub fn display_names(tracks: &[TrackView], fault: Fault) -> HashMap<String, String> {
    let mut order: Vec<&TrackView> = tracks.iter().collect();
    order.sort_by_key(|t| {
        (
            first_region(t).and_then(|r| r.sequence_order).unwrap_or(i32::MAX),
            t.seq,
        )
    });
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out: HashMap<String, String> = HashMap::new();
    for t in order {
        let base = raw_name(t, fault).0;
        let mut shown = base.clone();
        if !fault.no_number {
            let mut n = 2;
            while taken.contains(&shown.to_lowercase()) {
                shown = format!("{base} ({n})");
                n += 1;
            }
        }
        taken.insert(shown.to_lowercase());
        out.insert(t.track.clone(), shown);
    }
    out
}

/// #795: the place of the DAW track of every track, by track name: the `orderIndex` of the region sequence of the first region. A track
/// whose host gave no order (no region, no sequence, a struct too short, `i32::MAX`) is not in the map.
#[must_use]
pub fn daw_order(tracks: &[TrackView], fault: Fault) -> HashMap<String, i32> {
    if fault.no_order {
        return HashMap::new();
    }
    tracks
        .iter()
        .filter_map(|t| {
            let o = first_region(t)?.sequence_order.filter(|o| *o != i32::MAX)?;
            Some((t.track.clone(), o))
        })
        .collect()
}

/// #795: the track names in the order of the DAW tracks. The sort is stable: two sources on one DAW track, and every track the host gave
/// no order, keep their places among themselves (a track with no order goes after the ones with one). An empty map changes nothing.
pub fn sort_by_daw_order(names: &mut [String], order: &HashMap<String, i32>) {
    if order.is_empty() {
        return;
    }
    names.sort_by_key(|n| order.get(n).copied().unwrap_or(i32::MAX));
}

/// #795: whether the tracks that are in both lists changed their order (a track that is new or gone is no move: its own reload tells the page).
#[must_use]
pub fn order_moved(old: &[String], new: &[String]) -> bool {
    let a: Vec<&String> = old.iter().filter(|n| new.contains(n)).collect();
    let b: Vec<&String> = new.iter().filter(|n| old.contains(n)).collect();
    a != b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(start: f64, id: u64, seq: Option<&str>, name: Option<&str>) -> RegionView {
        RegionView {
            start_play: start,
            id,
            sequence_name: seq.map(str::to_string),
            region_name: name.map(str::to_string),
            sequence_order: None,
        }
    }

    fn track_of(name: &str, seq: usize, regions: Vec<RegionView>) -> TrackView {
        TrackView {
            track: name.into(),
            seq,
            regions,
        }
    }

    #[test]
    fn the_region_sequence_name_wins_then_the_region_name_then_the_source() {
        let t = [
            track_of("aa11", 0, vec![region(0.0, 1, Some("Kick In"), Some("take 3"))]),
            track_of("bb22", 1, vec![region(0.0, 2, None, Some("Snare take"))]),
            track_of("cc33", 2, vec![region(0.0, 3, Some("  "), None)]),
            track_of("dd44", 3, vec![]),
        ];
        let n = display_names(&t, Fault::default());
        assert_eq!(n["aa11"], "Kick In");
        assert_eq!(n["bb22"], "Snare take");
        assert_eq!(
            n["cc33"], "cc33",
            "an empty name is no name: the name of the source stays"
        );
        assert_eq!(
            n["dd44"], "dd44",
            "a source with no region shows the name of the source"
        );
    }

    #[test]
    fn the_first_region_by_song_position_decides() {
        let t = [track_of(
            "aa11",
            0,
            vec![region(9.0, 1, Some("Late"), None), region(2.0, 5, Some("Early"), None)],
        )];
        assert_eq!(display_names(&t, Fault::default())["aa11"], "Early");
        let tie = [track_of(
            "aa11",
            0,
            vec![
                region(1.0, 7, Some("Second"), None),
                region(1.0, 4, Some("First"), None),
            ],
        )];
        assert_eq!(display_names(&tie, Fault::default())["aa11"], "First");
    }

    #[test]
    fn two_tracks_with_one_name_get_a_number_and_keep_their_keys() {
        let t = [
            track_of("aa11", 1, vec![region(0.0, 2, Some("Toms"), None)]),
            track_of("bb22", 0, vec![region(0.0, 1, Some("toms"), None)]),
            track_of("cc33", 2, vec![region(0.0, 3, Some("Toms"), None)]),
        ];
        let n = display_names(&t, Fault::default());
        assert_eq!(n["bb22"], "toms", "the first source keeps the name");
        assert_eq!(n["aa11"], "Toms (2)");
        assert_eq!(n["cc33"], "Toms (3)");
        assert_eq!(n.len(), 3, "three tracks stay three tracks");
    }

    #[test]
    fn the_number_follows_the_order_of_the_daw_tracks_not_the_order_of_creation() {
        let with_order = |track: &str, seq: usize, order: i32| {
            let mut r = region(0.0, seq as u64 + 1, Some("Overheads"), None);
            r.sequence_order = Some(order);
            track_of(track, seq, vec![r])
        };
        // the host made the lower DAW track second, then in the other order: the same names
        let a = [with_order("aa11", 0, 5), with_order("bb22", 1, 2)];
        let b = [with_order("aa11", 1, 5), with_order("bb22", 0, 2)];
        for t in [&a, &b] {
            let n = display_names(t, Fault::default());
            assert_eq!(
                n["bb22"], "Overheads",
                "the DAW track with the lower order keeps the name"
            );
            assert_eq!(n["aa11"], "Overheads (2)");
        }
    }

    #[test]
    fn two_sources_on_one_daw_track_stay_two_tracks_with_a_number() {
        let t = [
            track_of("aa11", 0, vec![region(0.0, 1, Some("Toms"), None)]),
            track_of("bb22", 1, vec![region(0.0, 2, Some("Toms"), None)]),
        ];
        let n = display_names(&t, Fault::default());
        assert_eq!((n["aa11"].as_str(), n["bb22"].as_str()), ("Toms", "Toms (2)"));
    }

    #[test]
    fn a_numbered_name_never_lands_on_a_name_that_is_taken() {
        let t = [
            track_of("aa11", 0, vec![region(0.0, 1, Some("Kick"), None)]),
            track_of("bb22", 1, vec![region(0.0, 2, Some("Kick (2)"), None)]),
            track_of("cc33", 2, vec![region(0.0, 3, Some("Kick"), None)]),
        ];
        let n = display_names(&t, Fault::default());
        assert_eq!(n["aa11"], "Kick");
        assert_eq!(n["bb22"], "Kick (2)");
        assert_eq!(n["cc33"], "Kick (3)");
    }

    #[test]
    fn a_host_name_is_cleaned_and_cut() {
        let t = [track_of(
            "aa11",
            0,
            vec![region(0.0, 1, Some("  Ki\tck\u{7} In  "), None)],
        )];
        assert_eq!(display_names(&t, Fault::default())["aa11"], "Kick In");
        let long = "x".repeat(500);
        let t = [track_of("aa11", 0, vec![region(0.0, 1, Some(&long), None)])];
        assert_eq!(display_names(&t, Fault::default())["aa11"].chars().count(), MAX_CHARS);
    }

    #[test]
    fn the_faults_break_one_part_each() {
        let t = [
            track_of("aa11", 0, vec![region(0.0, 1, Some("Kick"), Some("take"))]),
            track_of("bb22", 1, vec![region(0.0, 2, Some("Kick"), None)]),
        ];
        let ign = display_names(
            &t,
            Fault {
                ignore: true,
                ..Fault::default()
            },
        );
        assert_eq!(ign["aa11"], "aa11");
        let rf = display_names(
            &t,
            Fault {
                region_first: true,
                ..Fault::default()
            },
        );
        assert_eq!(rf["aa11"], "take");
        let nn = display_names(
            &t,
            Fault {
                no_number: true,
                ..Fault::default()
            },
        );
        assert_eq!(nn["bb22"], "Kick");
    }
    // ---- #772: the name of a clip tells the role when the name of the DAW track tells none

    fn clip(name: &str) -> Option<&str> {
        Some(name)
    }

    #[test]
    fn a_daw_track_name_with_no_role_yields_to_the_clip_names_that_agree() {
        let f = Fault::default();
        // LUNA: two imported files on tracks that the DAW calls "Drums"
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Kick In")], f).as_deref(),
            Some("Kick In")
        );
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Snare Top")], f).as_deref(),
            Some("Snare Top")
        );
        // several clips, one role: the first by song position
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Kick Out"), clip("Kick In")], f).as_deref(),
            Some("Kick Out")
        );
        // the name of the DAW track is cleaned as every host name is
        assert_eq!(
            clip_name(Some("Drums"), &[clip("  Kick\u{7} In ")], f).as_deref(),
            Some("Kick In")
        );
        // one rule, no list of generic names: any name that gives no role yields
        assert_eq!(
            clip_name(Some("Track 7"), &[clip("Floor Tom")], f).as_deref(),
            Some("Floor Tom")
        );
    }

    #[test]
    fn the_clip_names_change_nothing_when_they_disagree_or_say_nothing_or_the_daw_name_gives_a_role() {
        let f = Fault::default();
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Kick In"), clip("Snare Top")], f),
            None,
            "two roles"
        );
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Kick In"), None], f),
            None,
            "a clip with no name"
        );
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Kick In"), clip("take 3")], f),
            None,
            "a clip with no role"
        );
        assert_eq!(clip_name(Some("Drums"), &[], f), None, "no clip");
        assert_eq!(
            clip_name(Some("Drums"), &[clip("Mystery")], f),
            None,
            "no role in the clip name"
        );
        assert_eq!(
            clip_name(Some("Snare"), &[clip("Kick In")], f),
            None,
            "the DAW track name gives a role"
        );
        assert_eq!(
            clip_name(Some("Drum Bus"), &[clip("Kick In")], f),
            None,
            "a bus name says no close mic"
        );
    }

    #[test]
    fn a_track_shows_its_clip_name_and_the_daw_track_name_is_kept_for_the_tooltip() {
        let t = [
            track_of("aa11", 0, vec![region(0.0, 1, Some("Drums"), Some("Kick In"))]),
            track_of("bb22", 1, vec![region(0.0, 2, Some("Drums"), Some("Snare Top"))]),
            track_of("cc33", 2, vec![region(0.0, 3, Some("Drums"), Some("take 4"))]),
            track_of("dd44", 3, vec![region(0.0, 4, Some("Snare"), Some("Kick In"))]),
            track_of(
                "ee55",
                4,
                vec![
                    region(0.0, 5, Some("Drums"), Some("Kick In")),
                    region(2.0, 6, Some("Drums"), Some("Snare Top")),
                ],
            ),
        ];
        let n = display_names(&t, Fault::default());
        assert_eq!(n["aa11"], "Kick In");
        assert_eq!(n["bb22"], "Snare Top");
        assert_eq!(n["cc33"], "Drums", "no role in the clip name: the DAW name");
        assert_eq!(n["dd44"], "Snare", "the DAW name gives a role and wins");
        assert_eq!(
            n["ee55"], "Drums (2)",
            "two roles on the clips: the DAW name, numbered as before"
        );
        let daw = clip_daw_names(&t, Fault::default());
        assert_eq!(daw.get("aa11").map(String::as_str), Some("Drums"));
        assert_eq!(daw.get("bb22").map(String::as_str), Some("Drums"));
        assert_eq!(
            daw.len(),
            2,
            "only the tracks that show a clip name have the DAW name as tooltip"
        );
    }

    #[test]
    fn each_clip_fault_breaks_one_part_of_the_clip_rule() {
        let one = [track_of(
            "aa11",
            0,
            vec![region(0.0, 1, Some("Drums"), Some("Kick In"))],
        )];
        let no = display_names(
            &one,
            Fault {
                no_clip: true,
                ..Fault::default()
            },
        );
        assert_eq!(no["aa11"], "Drums");
        let over = [track_of(
            "aa11",
            0,
            vec![region(0.0, 1, Some("Snare"), Some("Kick In"))],
        )];
        let o = display_names(
            &over,
            Fault {
                clip_over_track: true,
                ..Fault::default()
            },
        );
        assert_eq!(o["aa11"], "Kick In");
        let mixed = [track_of(
            "aa11",
            0,
            vec![
                region(0.0, 1, Some("Drums"), Some("Kick In")),
                region(2.0, 2, Some("Drums"), Some("Snare Top")),
            ],
        )];
        let any = display_names(
            &mixed,
            Fault {
                clip_any: true,
                ..Fault::default()
            },
        );
        assert_eq!(any["aa11"], "Kick In");
    }
    // ---- #795: the page lists the tracks in the order of the DAW tracks

    fn on_daw_track(track: &str, seq: usize, order: Option<i32>) -> TrackView {
        let mut r = region(0.0, seq as u64 + 1, None, None);
        r.sequence_order = order;
        track_of(track, seq, vec![r])
    }

    fn names_of(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn the_page_order_is_the_order_of_the_daw_tracks_whatever_order_the_tracks_were_made_in() {
        // rule 1: the host gave orderIndex 2, 0, 1 to the sources made first, second and third
        let t = [
            on_daw_track("aa", 0, Some(2)),
            on_daw_track("bb", 1, Some(0)),
            on_daw_track("cc", 2, Some(1)),
        ];
        let map = daw_order(&t, Fault::default());
        let mut order = names_of(&["aa", "bb", "cc"]);
        sort_by_daw_order(&mut order, &map);
        assert_eq!(order, names_of(&["bb", "cc", "aa"]));
        // a restore puts the tracks in yet another order: the DAW order wins
        let mut restored = names_of(&["cc", "aa", "bb"]);
        sort_by_daw_order(&mut restored, &map);
        assert_eq!(restored, names_of(&["bb", "cc", "aa"]));
    }

    #[test]
    fn two_sources_on_one_daw_track_keep_their_order_among_themselves() {
        // rule 2
        let t = [
            on_daw_track("aa", 0, Some(3)),
            on_daw_track("bb", 1, Some(1)),
            on_daw_track("cc", 2, Some(1)),
        ];
        let map = daw_order(&t, Fault::default());
        let mut order = names_of(&["cc", "aa", "bb"]);
        sort_by_daw_order(&mut order, &map);
        assert_eq!(order, names_of(&["cc", "bb", "aa"]), "cc stays before bb as it was");
    }

    #[test]
    fn a_host_that_gives_no_order_leaves_the_order_as_it_is() {
        // rule 3: no orderIndex (a struct too short, None) and i32::MAX (the host gave none) change nothing
        let t = [
            on_daw_track("aa", 0, None),
            on_daw_track("bb", 1, Some(i32::MAX)),
            track_of("cc", 2, vec![]),
        ];
        let map = daw_order(&t, Fault::default());
        assert!(map.is_empty(), "{map:?}");
        let mut order = names_of(&["cc", "aa", "bb"]);
        sort_by_daw_order(&mut order, &map);
        assert_eq!(order, names_of(&["cc", "aa", "bb"]));
    }

    #[test]
    fn a_track_with_an_order_goes_before_a_track_without_one() {
        let t = [on_daw_track("aa", 0, Some(5)), on_daw_track("bb", 1, None)];
        let map = daw_order(&t, Fault::default());
        let mut order = names_of(&["bb", "aa"]);
        sort_by_daw_order(&mut order, &map);
        assert_eq!(order, names_of(&["aa", "bb"]));
    }

    #[test]
    fn the_fault_run_gives_no_order() {
        let t = [on_daw_track("aa", 0, Some(2)), on_daw_track("bb", 1, Some(0))];
        let f = Fault {
            no_order: true,
            ..Fault::default()
        };
        assert!(daw_order(&t, f).is_empty());
    }

    #[test]
    fn a_new_or_a_gone_track_is_no_move_but_a_changed_place_is() {
        // the page needs a reload for a move; a track that comes or goes brings its own reload
        let old = names_of(&["a", "b", "c"]);
        assert!(!order_moved(&old, &names_of(&["a", "b", "c"])));
        assert!(!order_moved(&[], &old), "the first list is no move");
        assert!(!order_moved(&old, &names_of(&["a", "x", "b", "c"])), "a new track");
        assert!(!order_moved(&old, &names_of(&["a", "c"])), "a track that left");
        assert!(order_moved(&old, &names_of(&["b", "c", "a"])));
        assert!(
            order_moved(&old, &names_of(&["c", "x", "a", "b"])),
            "a move and a new track"
        );
    }
}
