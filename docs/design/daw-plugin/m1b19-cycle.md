# M1b19: the loop (cycle) of the DAW in the page (#817)

The last open transport point of the role-model audit. Melodyne links its transport with the DAW. The page now shows the loop range
of the DAW, and one item sets that loop to the selection of the page.

## Show

- The CLAP transport of a process call carries `CLAP_TRANSPORT_IS_LOOP_ACTIVE` and the range in beats and in seconds, each with its own
  flag. The VST3 wrapper gives beats only: the seconds stay 0. So the plugin takes the seconds when the host gave a non-empty range
  in seconds, else the beats.
- The audio thread only stores four more atomics in the sequence-locked slot of `transport.rs` (no allocation, no lock, no log).
  `transport::read` gives them back as `Looping`.
- `cycle::range_of` converts to song seconds. Beats go through the tempo map of the ARA musical context
  (`cycle::seconds_of_quarter`, the same map as `plugin_host_tempo`). No loop flag, an empty range, a range that ends before song 0,
  or beats with no tempo map (also a varying process-call tempo): no range, so no band.
- The long poll of the transport (`poll_transport`) adds a message `{cycle: {active, t0, t1}}` when the range differs from the one
  sent last. The shell script hands it to `DSHostSel.cycleEvent` (static/hostsel.js).
- The page draws a band of 5 px at the foot of the ruler, in amber (the DAW selection band is teal). It has no text; the tooltip is
  "Loop range of the DAW". It shows what the host reports, never what the page asked for.

## Set

- Page menu, Transport: "Loop Selection in DAW". It takes the range selection of the page, else the window of the Audition of the
  selected hit (30 ms before to 250 ms after), converts it to song time (`HT.songRange`, `HT.songTime`) and calls
  `B.hostTransport.setCycle(t0, t1)`.
- The shell command `plugin_host_cycle` runs `cycle::plan` (the range must be finite, below 24 h, at least 1 ms long), then the same
  queue and the same main-thread rule as locate (`playback.rs`): `requestSetCycleRange(start, duration)`, then
  `requestEnableCycle(true)`.
- The two slots are offered only when the interface struct of the host is long enough and the functions are not null
  (`playback::probe`). Without them the answer is one line that names the host: "<host> does not offer a loop range to plugins".
- The standalone page has no item, no band and no call: everything is behind `hostMode()`.

## Check

Stage `editor-cycle` (and `editor-cycle-fault`): the test host loops song 8 s to 14 s over its tempo change (beats only);
the band must lie there, in the ruler, with no text; the page selects a range and runs the item; the host record must hold the exact
start and duration, then the switch, on the main thread; the host grid moves the loop, and the band must show the grid range, not the
asked one. Scenarios `off`, `nocycle` and `notempo` check no band, the refusal line and no band. Faults (`DS_ARA_CYCLE_FAULT`):
`flat-tempo`, `inexact`, `ignore-active`, `no-size-check`, and `DS_ARA_PLAYBACK_FAULT=skip`.

## Origin of the beats

The loop beats of a DAW count from the DAW's own origin, not from song 0. The ARA tempo entries give the quarter position at song 0
(`tempo_ara::Converted::q0`); `cycle::range_of` subtracts it. Stage scenario `offset`, fault `no-offset`.

## Open points

- A look in real DAWs: LUNA first, with a tempo change and a loop.
