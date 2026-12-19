"""#443: tools/placement_invariance.py measures the rule's invariance on generated strokes, no internal data.

The planted defect of the Gate: a placer that reads |x| from zero (no line subtraction) must fail
the DC-offset line. The delay line: a hit must move by exactly the delay; an analyzer that quantizes
positions shows as 1 off. A line with 0 hits fails the report."""
import json
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import placement_invariance as inv  # noqa: E402
from core_tools import PARITY, SERVICE_TOOL, require  # noqa: E402

SR = 48000


def slow_rise_hit(at=200):
    """A 0.2 s excerpt: a 0.004 line, then a slow rise (0.004 per sample) to the stroke peak 0.4
    after `at` - low enough that a +6 dB gain does not clip. A slow rise makes a 1 % DC offset
    move a zero-level crossing by a whole sample."""
    x = np.full(9600, 0.004, dtype=np.float32)
    x[at:at + 100] = np.float32(0.004) + np.linspace(0, 0.2, 100, dtype=np.float32)
    x[at + 100:at + 300] = np.linspace(0.204, 0.4, 200, dtype=np.float32)
    x[at + 300:] = np.linspace(0.4, 0.12, len(x) - at - 300, dtype=np.float32)
    return {"role": "kick", "x": x, "at": at, "sr": SR}


def hits(n=4):
    return [slow_rise_hit() for _ in range(n)]


def placer_from_offset(offset_of):
    """A fake placer: records are (x, sr, t0); the policy places from the audio alone and returns
    the refined position in buffer samples (like parity's t * sr)."""

    def place(records):
        return np.array([float(offset_of(rec[0], round(rec[2] * rec[1]))) for rec in records])

    return place


def raw_crossing(x, at=None):
    """The DEFECT: the first sample at half the peak's |x|, read from zero - the DC rides along."""
    del at
    pk = np.abs(x[96:]).max()
    return 96 + int(np.argmax(np.abs(x[96:]) >= 0.5 * pk))


def line_crossing(x, at=None):
    """The correct policy: the line (the median of the excerpt's head) is the zero of the signal."""
    del at
    line = np.median(x[:96])
    pk = np.abs((x - line)[96:]).max()
    return 96 + int(np.argmax(np.abs((x - line)[96:]) >= 0.5 * pk))


def test_a_placer_that_reads_from_zero_fails_the_dc_line():
    """The DC offset of 1 % of the peak moves the zero-level crossing by a sample; a line-subtracting
    placer does not move."""
    hs = hits()
    rng = np.random.default_rng(7)
    res = inv.measure_window_lines(hs, placer_from_offset(raw_crossing), rng)
    dc = res["lines"]["DC offset 1% of peak"]
    assert dc["kick"]["n"] == len(hs) and dc["kick"]["moved1"] == 100.0
    assert dc["kick"]["moved5"] == 0.0
    good = inv.measure_window_lines(hs, placer_from_offset(line_crossing), rng)
    assert good["lines"]["DC offset 1% of peak"]["kick"]["moved1"] == 0.0


def test_gain_and_polarity_leave_the_answer_alone():
    hs = hits()
    res = inv.measure_window_lines(hs, placer_from_offset(line_crossing), np.random.default_rng(7))
    for line in ("gain -12 dB", "gain +6 dB", "polarity flip"):
        assert res["lines"][line]["kick"]["moved1"] == 0.0, line


def test_the_coarse_time_line_moves_the_coarse_time_not_the_answer():
    """The coarse-time records keep the audio and shift t0; the deltas still come out per role."""
    hs = hits()
    res = inv.measure_window_lines(hs, placer_from_offset(line_crossing), np.random.default_rng(7))
    for ms in (-3, -1, 1, 3):
        m = res["lines"][f"coarse time {ms:+d} ms"]["kick"]
        assert m["n"] == len(hs) and m["moved1"] == 0.0


def test_shares_count_half_sample_up_and_the_delay_line_counts_exact_moves():
    d = np.array([0.4, 0.6, 1.6, 4.6])
    roles = np.array(["kick"] * 4)
    s = inv.shares(d, roles)
    assert (s["kick"]["moved1"], s["kick"]["moved2"], s["kick"]["moved5"]) == (75.0, 50.0, 25.0)
    # early and late apart (#785): the sign of the move decides the side
    s = inv.shares(np.array([-0.4, -1.6, 0.6, 4.6]), roles)
    assert (s["kick"]["early1"], s["kick"]["early2"], s["kick"]["early5"]) == (25.0, 25.0, 0.0)
    assert (s["kick"]["late1"], s["kick"]["late2"], s["kick"]["late5"]) == (50.0, 25.0, 25.0)

    # the delay line: a shift-invariant analyzer puts every hit exactly `delay` later
    def analyzer(records):
        return [np.flatnonzero(np.abs(x) > 0.5).astype(float) for x, _, _ in records]

    ex = [{"role": "kick", "x": np.concatenate([np.zeros(inv.HEAD_GUARD), _impulse_track()]),
           "sr": 1000, "len": 2000}]
    res = inv.measure_delay_line(ex, analyzer, [1, 7])
    assert res["delay 1 sample"]["kick"]["exact"] == 100.0
    assert res["delay 7 samples"]["kick"]["exact"] == 100.0

    # the planted defect: an analyzer that quantizes to even samples shows 1 off, never exact
    def quantizer(records):
        return [np.floor(np.flatnonzero(np.abs(x) > 0.5) / 2) * 2 for x, _, _ in records]

    res = inv.measure_delay_line(ex, quantizer, [1])
    assert res["delay 1 sample"]["kick"]["exact"] == 0.0 and res["delay 1 sample"]["kick"]["off1"] == 100.0


def _impulse_track():
    """2000 samples with stroke peaks every 100 samples; the ramps stay under the 0.5 gate."""
    x = np.zeros(2000, dtype=np.float32)
    for p in range(100, 2000, 100):
        x[p] = 1.0
        x[p + 1:p + 6] = np.linspace(0.4, 0.1, 5, dtype=np.float32)
    return x


def test_bounds_and_a_line_with_0_hits_fail(tmp_path, capsys):
    window = {"DC offset 1% of peak": {"kick": {"n": 5, "moved1": 100.0, "moved2": 0.0, "moved5": 0.0}}}
    bounds = {"window": {"DC offset 1% of peak": {"kick": {"moved1": 0.0}}}}
    assert inv.over_bounds(window, {}, bounds) == [("DC offset 1% of peak kick", "moved1", 100.0, 0.0)]
    assert inv.over_bounds(window, {}, {"window": {}}) == []
    # 'exact' is a floor: a run under it is over the bound, a run above it is fine
    delay = {"delay 1 sample": {"kick": {"n": 3, "exact": 90.0, "off1": 0.0, "off2": 0.0, "off5": 0.0, "lost": 0.0}}}
    assert inv.over_bounds(window, delay, {"delay": {"delay 1 sample": {"kick": {"exact": 98.0}}}}) == [("delay 1 sample kick", "exact", 90.0, 98.0)]
    assert inv.over_bounds(window, delay, {"delay": {"delay 1 sample": {"kick": {"exact": 90.0}}}}) == []
    assert inv.print_report({}, {}, out=sys.stderr) == 1
    assert inv.print_report(window, {"delay 1 sample": {"kick": {"n": 3, "exact": 100.0, "off1": 0.0,
                                                                 "off2": 0.0, "off5": 0.0, "lost": 0.0}}},
                            out=sys.stderr) == 0


def test_load_hits_reads_the_layout_from_the_arguments(tmp_path):
    """A tiny measure dir + samples root in the argument layout: one kick track, hits cut around t."""
    import soundfile as sf
    sr = 48000
    x = np.full(sr, 0.01, dtype=np.float32)
    x[sr // 2:sr // 2 + 100] = np.linspace(0.01, 1.0, 100, dtype=np.float32)
    folder = tmp_path / "Session A" / "Audio Files"
    folder.mkdir(parents=True)
    sf.write(folder / "01 Kick.wav", x, sr, subtype="FLOAT")
    before = tmp_path / "Session A_before.json"
    before.write_text(json.dumps({"01_Kick": {"role": "kick",
                                              "events": [{"t": 0.5 + i * 0.001} for i in range(6)]}}))
    hs, _ = inv.load_hits(tmp_path, tmp_path, per=40, seed=7)
    assert len(hs) == 6 and all(h["role"] == "kick" for h in hs)
    assert all(h["at"] == int(inv.PRE * SR) for h in hs)
    # a track of another role and short tracks are skipped loudly
    before.write_text(json.dumps({"01_Kick": {"role": "hat", "events": [{"t": 0.5}] * 6},
                                  "02_X": {"role": "kick", "events": [{"t": 0.5}] * 3}}))
    hs2, _ = inv.load_hits(tmp_path, tmp_path, per=40, seed=7)
    assert hs2 == []


def test_the_delay_line_names_the_rule_in_its_job(tmp_path):
    """#444: `service_tool core-analyze` runs rule version 1 when a job names no rule, so the delay
    line must name the rule it measures. A stand-in tool records the job it was given."""
    seen = tmp_path / "seen.json"
    tool = tmp_path / "service_tool"
    tool.write_text(
        "#!/bin/sh\n"
        f"cp \"$2\" '{seen}'\n"
        "echo '{\"events\": [{\"t\": 0.5}]}'\n"
    )
    tool.chmod(0o755)
    x = np.zeros(SR, dtype=np.float32)
    out = inv.analyze_with_service_tool([(x, SR, "kick")], tool, tmp_path, 10)
    assert [round(float(v)) for v in out[0]] == [SR // 2]
    job = json.loads(seen.read_text())
    assert job[0]["rule"] == 10 and job[0]["role"] == "kick", job
    inv.analyze_with_service_tool([(x, SR, "snare")], tool, tmp_path)
    assert json.loads(seen.read_text())[0]["rule"] == inv.RULE == 10


def test_the_detect_phase_switch_reaches_the_child_only_when_asked(tmp_path, monkeypatch):
    """#790: `--detect-phase` sets DRUMSPIKE_DETECT_PHASE_RULE=1 for the service_tool child; without it the variable
    is removed, even when the caller's environment holds it. A stand-in tool records its environment."""
    seen = tmp_path / "seen.txt"
    tool = tmp_path / "service_tool"
    tool.write_text(f"#!/bin/sh\necho \"[${{DRUMSPIKE_DETECT_PHASE_RULE:-unset}}]\" > '{seen}'\n"
                    "echo '{\"events\": []}'\n")
    tool.chmod(0o755)
    x = np.zeros(SR, dtype=np.float32)
    monkeypatch.setenv("DRUMSPIKE_DETECT_PHASE_RULE", "1")
    inv.analyze_with_service_tool([(x, SR, "tom")], tool, tmp_path)
    assert seen.read_text().strip() == "[unset]"
    monkeypatch.delenv("DRUMSPIKE_DETECT_PHASE_RULE")
    inv.analyze_with_service_tool([(x, SR, "tom")], tool, tmp_path, detect_phase=True)
    assert seen.read_text().strip() == "[1]"


# ---- #778: the baseline lines (synthetic corpus, bounds in the "synthetic" section)

BOUNDS = json.loads((Path(__file__).resolve().parent.parent / "tools" / "placement_invariance.bounds.json").read_text())
SYN = BOUNDS["synthetic"]


def delay_result(shifted_by, delays=(1, 37, 100, 173, 240, 331)):
    """The delay line on an impulse track with an analyzer that places every hit `shifted_by` too far."""
    ex = [{"role": "kick", "x": np.concatenate([np.zeros(inv.HEAD_GUARD), _impulse_track()]), "sr": 1000, "len": 2000}]
    calls = {"n": 0}  # the calls alternate: the base run, then the delayed run of each delay

    def shifting(records):
        calls["n"] += 1
        pos = [np.flatnonzero(np.abs(x) > 0.5).astype(float) for x, _, _ in records]
        return pos if calls["n"] % 2 == 1 else [p + shifted_by for p in pos]

    return inv.measure_delay_line(ex, shifting, list(delays))


def test_the_odd_and_long_delays_run_and_the_clean_analyzer_meets_the_baseline():
    res = delay_result(0)
    assert set(res) == {"delay 1 sample", "delay 37 samples", "delay 100 samples", "delay 173 samples",
                        "delay 240 samples", "delay 331 samples"}
    for line, by_role in res.items():
        assert by_role["kick"]["n"] > 0, line
        assert by_role["kick"]["exact"] == 100.0, line
    assert inv.over_bounds({}, res, SYN) == []


def test_a_planted_shift_of_3_samples_late_fails_the_delay_bounds_and_is_counted_late():
    res = delay_result(3)
    for line, by_role in res.items():
        m = by_role["kick"]
        assert m["exact"] == 0.0 and m["late1"] == 100.0 and m["late2"] == 100.0, line
        assert m["late5"] == 0.0 and m["early1"] == 0.0, line
    over = inv.over_bounds({}, res, SYN)
    keys = {(line, key) for line, key, _, _ in over}
    assert ("delay 37 samples kick", "exact") in keys and ("delay 331 samples kick", "late1") in keys


def test_a_planted_shift_of_5_samples_early_is_counted_early_and_by_5():
    res = delay_result(-5)
    m = res["delay 100 samples"]["kick"]
    assert m["early1"] == m["early2"] == m["early5"] == 100.0 and m["late1"] == 0.0
    assert ("delay 100 samples kick", "early5") in {(line, key) for line, key, _, _ in inv.over_bounds({}, res, SYN)}


def test_a_lost_hit_is_counted_lost_and_fails_the_bound():
    ex = [{"role": "kick", "x": np.concatenate([np.zeros(inv.HEAD_GUARD), _impulse_track()]), "sr": 1000, "len": 2000}]
    calls = {"n": 0}

    def lose(records):  # the base run finds the hits, the delayed run finds none
        calls["n"] += 1
        return [np.array([]) if calls["n"] % 2 == 0 else np.flatnonzero(np.abs(x) > 0.5).astype(float)
                for x, _, _ in records]
    res = inv.measure_delay_line(ex, lose, [173])
    assert res["delay 173 samples"]["kick"]["n"] > 0 and res["delay 173 samples"]["kick"]["lost"] == 100.0
    assert ("delay 173 samples kick", "lost") in {(line, key) for line, key, _, _ in inv.over_bounds({}, res, SYN)}


def test_the_window_baseline_has_a_bound_for_each_named_line_and_a_fault_exceeds_it():
    names = {"DC offset 1% of peak", "50 Hz hum 2% of peak", "white noise 50 dB under peak",
             "coarse time -3 ms", "coarse time +3 ms"}
    assert names <= set(SYN["window"])
    # the 3 samples planted: every hit placed 3 samples off in the changed copy
    base = np.zeros(10)
    got = inv.shares(base + 3.0, np.array(["kick"] * 10))
    window = {name: {"kick": got["kick"]} for name in names}
    over = {line for line, _, _, _ in inv.over_bounds(window, {}, SYN)}
    assert over == {f"{name} kick" for name in names}


def test_the_synthetic_corpus_gives_hits_on_every_line_and_a_line_with_0_hits_fails():
    hs, rng = inv.synthetic_hits(12, 7)
    assert len(hs) == 12 and all(h["role"] == "kick" for h in hs)
    base, lines = inv.window_records(hs, rng)
    assert len(base) == 12 and {"coarse time -3 ms", "coarse time +3 ms"} <= set(lines)
    ex = inv.synthetic_excerpts(5.0, 7)
    assert len(ex) == 3 and all(len(e["x"]) > 5 * inv.SR for e in ex)  # three tracks: the track lines need hits to count
    assert inv.print_report({"DC offset 1% of peak": {}}, {}, out=sys.stderr) == 1


# ---- #785: rule version 11 removes the local baseline; its bounds are its own section

SYN11 = BOUNDS["synthetic_rule11"]


def test_each_rule_has_its_own_bounds_section_and_the_tool_prints_the_rule():
    assert inv.synthetic_section(10) == "synthetic" and inv.synthetic_section(11) == "synthetic_rule11"
    # no line is allowed to be worse than under version 10, and the two named lines are lower
    for line, by_role in SYN["window"].items():
        if line in inv.BASELINE_LINES:  # a track property from rule 11 on: the track lines carry them
            assert line not in SYN11["window"]
            continue
        for role, b in by_role.items():
            for key, v in b.items():
                assert SYN11["window"][line][role][key] <= v, (line, key)
    for line in (inv.TRACK_DC, inv.TRACK_HUM):
        assert SYN11["track"][line]["kick"]["moved1"] < 5.0, line  # the target of #785
        assert SYN11["track"][line]["kick"]["moved1"] < SYN["track"][line]["kick"]["moved1"] / 10, line
    assert all(v == 0.0 for v in SYN11["track"][inv.SAME_AUDIO]["kick"].values())
    assert SYN11["delay"] == SYN["delay"]


def synthetic_window(rule, tool, tmp_path):
    hs, rng = inv.synthetic_hits(40, 7)
    skip = inv.BASELINE_LINES if rule == 11 else ()
    return inv.measure_window_lines(hs, lambda recs: inv.place_with_parity(recs, tool, tmp_path, rule), rng, skip)["lines"]


def synthetic_track(rule, tmp_path):
    """The track lines of the synthetic corpus: the full track analysis of `rule`, three 20 s kick tracks."""
    tool = require(SERVICE_TOOL)
    ex = inv.synthetic_excerpts(20.0, 7)
    analyze = lambda recs: inv.analyze_with_service_tool(recs, tool, tmp_path, rule)  # noqa: E731
    v10 = (lambda recs: inv.analyze_with_service_tool(recs, tool, tmp_path, inv.RULE)) if rule != inv.RULE else None
    return inv.measure_track_lines(ex, analyze, v10)


def test_rule_11_meets_the_baseline_bounds_and_the_removal_switched_off_exceeds_them(tmp_path):
    """The fault of #785: version 10 is the rule without the baseline removal; run against the version 11 bounds it
    exceeds the track offset and the track hum line, and only those."""
    tool = require(PARITY)
    track11 = synthetic_track(11, tmp_path)
    assert set(track11) == {inv.TRACK_DC, inv.TRACK_HUM, inv.SAME_AUDIO}
    assert inv.over_bounds(synthetic_window(11, tool, tmp_path), {}, SYN11, track11) == []
    over = inv.over_bounds(synthetic_window(10, tool, tmp_path), {}, SYN11, synthetic_track(10, tmp_path))
    assert {line for line, _, _, _ in over} == {f"{inv.TRACK_DC} kick", f"{inv.TRACK_HUM} kick"}


def test_the_track_lines_add_the_offset_and_the_hum_to_every_sample_of_the_stem():
    x = np.zeros(SR, dtype=np.float32)
    x[1000] = 0.5
    ch = inv.track_changes(x, SR)
    assert np.allclose(ch[inv.TRACK_DC][5000:5010], 0.005, atol=1e-7)
    hum = ch[inv.TRACK_HUM]
    assert abs(float(np.abs(hum[2000:]).max()) - 0.01) < 1e-4  # 2 % of the stem's peak 0.5, on every sample
    # a move is the nearest hit of the changed run minus the base hit, away from the stem's ends; a lost hit is no move
    assert inv.matched_deltas(np.array([30000.0, 40000.0, 50.0]), np.array([30002.0, 90000.0]), SR, 5 * SR) == [2.0]


def test_a_stroke_with_no_baseline_is_placed_the_same_by_versions_10_and_11(tmp_path):
    """The baseline of a line of zeros is 0: version 11 must not move a clean stroke by one sample."""
    tool = require(PARITY)
    hs, _ = inv.synthetic_hits(40, 7)
    recs = [(h["x"], SR, h["at"] / SR) for h in hs]
    assert (inv.place_with_parity(recs, tool, tmp_path, 10) == inv.place_with_parity(recs, tool, tmp_path, 11)).all()


# ---- #789: rule version 12, the answer does not depend on a late coarse time

SYN12 = BOUNDS["synthetic_rule12"]


def test_rule_12_has_its_own_section_and_no_line_is_worse_than_version_10():
    assert inv.synthetic_section(12) == "synthetic_rule12"
    assert {"coarse time +5 ms", "coarse time +10 ms"} <= set(inv.window_records(inv.synthetic_hits(5, 7)[0], np.random.default_rng(7))[1])
    for kind in ("window", "track", "delay"):
        for line, by_role in SYN[kind].items():
            for role, b in by_role.items():
                for key, v in b.items():
                    assert (SYN12[kind][line][role][key] >= v) if key == "exact" else (SYN12[kind][line][role][key] <= v), (line, key)
    # the new lines: a coarse time 5 and 10 ms after the placed time moves no generated hit
    for line in ("coarse time +5 ms", "coarse time +10 ms"):
        assert all(v == 0.0 for v in SYN12["window"][line]["kick"].values()), line
    assert all(v == 0.0 for v in SYN12["track"][inv.SAME_AUDIO]["kick"].values())


def test_rule_12_meets_its_bounds_and_version_10_exceeds_them_on_the_late_coarse_line_only(tmp_path):
    """The fault of #789: version 10 reaches back from the coarse time by a fixed distance; run against the version 12
    bounds it exceeds the coarse time +10 ms line, and only that line."""
    tool = require(PARITY)
    track12 = synthetic_track(12, tmp_path)
    assert inv.over_bounds(synthetic_window(12, tool, tmp_path), {}, SYN12, track12) == []
    over = inv.over_bounds(synthetic_window(10, tool, tmp_path), {}, SYN12, synthetic_track(10, tmp_path))
    assert {line for line, _, _, _ in over} == {"coarse time +10 ms kick"}


def test_a_clean_stroke_is_placed_the_same_by_versions_10_and_12_from_the_coarse_time_of_the_detector(tmp_path):
    """The detector's coarse time lies before the stroke: version 12 gives version 10's sample, bit for bit."""
    tool = require(PARITY)
    hs, _ = inv.synthetic_hits(40, 7)
    for ms in (-15, -10, -6, -3, 0):
        recs = [(h["x"], SR, (h["at"] + ms * SR / 1000) / SR) for h in hs]
        assert (inv.place_with_parity(recs, tool, tmp_path, 10) == inv.place_with_parity(recs, tool, tmp_path, 12)).all(), ms
