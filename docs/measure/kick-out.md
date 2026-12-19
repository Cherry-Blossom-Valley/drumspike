# Kick-out doubt rule (#816)

Status: implemented, off by default (`DRUMSPIKE_KICK_OUT_RULE=1` turns it on). The real sessions on the other host
come before any default change.

## Cause

A tom stroke reaches the outer kick mic. A detector lists it there as a kick hit. The inner kick mic of the same
drum, which hears the beater, has no hit at that time.

## Rule

An outer kick hit gets the mark `kick_doubt` when both hold:

1. No inner kick mic of the same drum has a hit within 20 ms (`INNER_MATCH_MS`). A real kick stroke reaches both
   mics, soft or loud, so a soft real kick is not marked.
2. A tom hit in the output lies within 20 ms (`TOM_NEAR_MS`). A kick and a tom together have the kick hit on both
   mics: rule 1 fails, the hit is not marked.

- The outer mic is a kick mic whose name has the word `out` or `outside`. Its inner mics are the other kick mics with
  the same drum (`drum_of`: `Kick In` and `Kick Out` are one drum). Sample and trigger tracks and followers are
  not read. A session without an inner mic is not judged.
- The rule reads hit times only, no level. It marks; it removes nothing and changes no time or velocity. A hit
  enters the review queue (confidence cap 0.3). An edited hit is never marked.
- Switch: `DRUMSPIKE_KICK_OUT_RULE`, read once into `RuleSet::kick_out`. Unset or 0: no mark, no new key in any
  answer, and a run takes the marks of an earlier run off. The step runs after the tom bleed step in the analysis
  job and after a re-pick.

## Generated cases (`crates/core/src/detect/kick_out/tests.rs`)

| case | marked |
|---|---|
| a tom copy on the outer mic, the tom has the hit, the inner mic has none | yes |
| a real kick on both mics, the outer one 0 to 19 ms later | no |
| a kick and a tom together (kick on both mics, tom 0 to 8 ms away) | no |
| a lone outer hit, no tom near | no |
| the same cases at a window of 10, 20 and 30 ms: 8 tom copies marked, 9 kick-and-tom and 30 plain kicks not | same |
| an edited hit, a hit out of the output, a session without an inner mic | no |

App cases (`crates/app/tests/kick_out.rs`): the planted copy is marked, stays in the export and is doubtful in
`track_confidence`; with the switch off the same plant is not marked, no answer and every event as before; a run
with the switch off takes an earlier mark off.

## Error on both sides

- Misses: a tom copy that the inner mic also lists within 20 ms (a real kick at the same time) is not marked.
  That case is a kick and a tom together, kept unmarked on purpose.
- False doubts: a real kick that the inner mic missed, with a tom hit within 20 ms, is marked. The mark is a
  doubt only: the reviewer decides, the hit stays in the output.
- The windows are not tuned to named hits. The coordinator's check of one session found the same 8 outer-only
  hits at 10, 20 and 30 ms, so the match window is not a sharp limit.

## Real-session check (2026-12-19)

One internal session, 395 inner and 403 outer kick hits.

- Switch off: every event is as before. Switch on: every event is equal except for the mark.
- All 8 hits that only the outer mic has are marked; each falls on a tom hit.
- 0 of the 395 hits that both mics have are marked, also not the 9 that fall on a tom hit.
