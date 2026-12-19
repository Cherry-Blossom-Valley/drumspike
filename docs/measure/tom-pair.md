# Tom pair doubt rule (#777 part A)

Status: implemented, off by default (`DRUMSPIKE_TOM_PAIR_RULE=1` turns it on). The real sessions on the other host
come before any default change.

## Cause

Two tom tracks that the bleed rule counts as one shared pair (`TomBleed::merged`, "hear one drum: counted as
one") never explain each other. The weaker copy of one stroke stays a normal hit on the second track.

## Rule

- The level of a hit on a mic is the peak of the mic in the 20 ms from the hit time (`LEVEL_WINDOW_MS`), minus
  the median of that peak over the strong hits of the same mic.
- The margin of a hit is its relative level minus the relative level of the partner mic at the same time.
- When the margin is `PAIR_DOMINANCE_DB` (10 dB) or more below zero, the hit gets a doubt mark (`pair_doubt`).
  It enters the review queue (confidence cap 0.3). It is not removed; its time and velocity do not change.
- Only a hit in the output and not edited by hand is marked. A mic with fewer than 5 strong hits has no median:
  it is not marked and not used as a partner.
- Switch: `DRUMSPIKE_TOM_PAIR_RULE`, read once into `RuleSet::tom_pair`. Unset or 0 is version 0: no mark, no new
  key in any answer, and a run takes the marks of an earlier run off. The bleed rule version (`RULE_VERSION`) does
  not change.
- Not part of this rule: kick-out.

## The limit and its error

`PAIR_DOMINANCE_DB` comes from generated cases only (test
`the_generated_cases_sweep_the_limit_and_show_its_error_on_both_sides` in
`crates/core/src/detect/tom_pair/tests.rs`), not from a real session. Cases: two mics with 12 loud strokes each,
base bleed 20 dB down; per case 0.7 s apart.

- bleed copy: a loud stroke on the first mic, its copy on the second mic g dB under the loud strokes of that mic
  (g = 6 to 30 dB, step 2: 13 cases);
- soft real stroke: a real stroke on the second mic s dB under its loud strokes, under a loud stroke on the first
  (s = 0 to 20 dB, step 2: 11 cases);
- double stroke: both mics loud, the second 0 to 3 ms after the first (4 cases);
- roll: 8 strokes alternating between the mics, 40 ms (0.5), 60 ms (0.3) and 90 ms (0.5) apart (24 hits).

Marked hits per limit (the table of the sweep):

| limit (dB) | bleed copies marked (of 13) | soft real strokes marked (of 11) | double strokes marked (of 4) | roll hits marked (of 24) |
|---|---|---|---|---|
| 4 | 13 | 8 | 0 | 0 |
| 6 | 12 | 7 | 0 | 0 |
| 8 | 11 | 5 | 0 | 0 |
| **10** | **10** | **4** | **0** | **0** |
| 12 | 9 | 3 | 0 | 0 |
| 14 | 8 | 1 | 0 | 0 |
| 16 | 7 | 0 | 0 | 0 |
| 20 | 5 | 0 | 0 | 0 |

At 10 dB, per case:

| case | marked |
|---|---|
| bleed copy 6, 8, 10 dB under | no (missed) |
| bleed copy 12 to 30 dB under | yes (10 of 10) |
| soft real stroke 0 to 12 dB under | no |
| soft real stroke 14 to 20 dB under | yes (false doubt) |
| double stroke 0 to 3 ms | no |
| roll hits | no |

Error on both sides, at 10 dB, for this generator:

- Misses: bleed copies up to about 10 dB under the strong strokes of their mic are not marked. The measured
  boundary lies about 1 dB above the limit. This is 3 of 13 copies of the 6 to 30 dB range.
- False doubts: a real stroke more than about 13 dB under the strong strokes of its mic, with a loud stroke on the
  partner, is marked. The measured boundary lies about 3 dB above the limit. A level difference cannot tell such a
  ghost stroke from a bleed copy. The mark is a doubt only: the reviewer decides, the hit stays in the output.
- No limit separates both sets fully; the sweep shows the exchange (a lower limit catches more copies and doubts
  more soft strokes). 10 dB keeps every stroke up to 12 dB under unmarked and every double stroke and roll hit
  unmarked.

## Tests

- core: a planted bleed copy is marked; a soft real stroke and a double stroke are not; an edited hit, a hit out
  of the output and a mic without a median are not marked; no pair, no mark; the sweep above.
- app (`crates/app/tests/tom_bleed.rs`): on a shared pair the planted copy gets `pair_doubt`, stays in the export
  and is doubtful in `track_confidence`; with the switch off the same planted test fails (no mark, no new key);
  a run with the switch off takes an earlier mark off.

## Real-session check (2026-12-19)

One internal session, 9 tracks, one shared tom pair; the session's own sample tracks tell the real strokes.

- Switch off: no new key in any answer. Switch on: every event is equal except for the mark.
- 15 hits get the mark, all on the shared pair: 11 of the 16 hits with no stroke on the drum, and 4 in the ring of an
  earlier stroke.
- 0 of the 31 confirmed strokes of the pair are marked.

The limit comes from generated cases only, so this is an independent check.

## Open

One session is not enough for a change of the default. The sessions on the other host decide it (#777). Kick-out bleed
has its own rule: `docs/measure/kick-out.md`.
