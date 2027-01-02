"""Correlate numeric QPC trace points with diagnostic VT observations."""
import argparse
import ctypes
import json
from pathlib import Path


def nonempty_revisions(events, start, end):
    """Separate intermediate edits from the preceding Ctrl+A / Backspace.

    A clear can finish just after the next probe sent text. The send event
    carries its length, whereas the confirmation carries the precise clock.
    Missing witnesses are unknown. Never classify them as single edits.
    """
    lengths = {}
    for e in events:
        if e.get("event") != "direct_confirmed_query_send":
            continue
        rev = e["revision"]
        count = e.get("count")
        if type(count) is not int or count < 0 or lengths.get(rev, count) != count:
            count = None
        lengths[rev] = count
    confirmed = {e["revision"] for e in events if e.get("event") == "editor_confirmed"
                 and start <= e["qpc"] <= end}
    if not confirmed or any(lengths.get(r) is None for r in confirmed):
        return None
    return sum(lengths[r] > 0 for r in confirmed)


def menu_write(points, start, end, frequency):
    # The next edit (usually navigation setup) can already be painted within
    # 1 ms of observing this menu. Only the final revision confirmed before
    # arrival can explain this input. Do not fall back to a previous edit.
    confirmed = max((e for e in points if e["event"] == "editor_confirmed"
                     and start <= e["qpc"] <= end), key=lambda e: e["qpc"], default=None)
    if confirmed is None:
        return None
    revision = confirmed["revision"]
    # A loading row and the subsequent candidates share a revision. Select
    # the refresh before applying the write tolerance. If its write is late
    # or missing, the earlier loading row cannot stand in for this menu.
    refreshes = [e for e in points if e["revision"] == revision and e["event"] == "editor_refresh_enter"]
    entered = max((e for e in refreshes if confirmed["qpc"] <= e["qpc"] <= end),
                  key=lambda e: e["qpc"], default=None)
    if refreshes and entered is None:
        return None
    # WriteConsole may return just after its output reaches the VT observer.
    # Older traces without refresh points have only the write clock.
    return max((e for e in points if e["event"] == "editor_menu_written"
                and e["revision"] == revision
                and (entered is None or e["frame_id"] == entered["frame_id"])
                and (entered or confirmed)["qpc"] <= e["qpc"] <= end + frequency // 1000),
               key=lambda e: e["qpc"], default=None)


def preceding_clear(events, revision, confirmed):
    """Recognize a completed empty query immediately before a nonempty one.

    A clear has no frame ID. Both menu and edit responses have one. A
    missing write alone cannot prove the previous refresh was a clear.
    """
    if revision < 1:
        return False
    prior = revision - 1
    lengths = {prior: [], revision: []}
    clocks = {}
    for event in events:
        rev = event.get("revision")
        kind = event.get("event")
        if rev in lengths and kind == "direct_confirmed_query_send":
            size = event.get("count")
            if type(size) is not int:
                return False
            lengths[rev].append(size)
        if rev != prior:
            continue
        if kind in ("direct_frame_ready", "editor_menu_written", "editor_edit_applied"):
            return False
        if kind in ("editor_confirmed", "editor_frame_received", "editor_refresh_enter"):
            if (kind in clocks or event.get("frame_id", -1) is not None
                    or type(event.get("qpc")) is not int):
                return False
            clocks[kind] = event["qpc"]
    return (lengths[prior] == [0] and len(lengths[revision]) == 1 and lengths[revision][0] > 0
            and len(clocks) == 3
            and clocks["editor_confirmed"] <= clocks["editor_frame_received"]
            <= clocks["editor_refresh_enter"] < confirmed)


def first_candidate_spans(points, paint, start, first, end, frequency, events):
    """Split only a first candidate unambiguously on the completed frame.

    The VT reader can see a row before WriteConsole returns. Do not use
    that return as an earlier boundary or apply the write tolerance twice.
    """
    if type(first) is not int or not start <= first <= end:
        return None
    rev, frame = paint["revision"], paint["frame_id"]
    if type(rev) is not int or type(frame) is not int:
        return None
    ticks = {"input": start, "first_candidate_arrival": first}
    for name in ("editor_confirmed", "direct_frame_ready", "editor_frame_received",
                 "editor_refresh_enter", "editor_menu_written"):
        matches = [p["qpc"] for p in points if p["event"] == name and p["revision"] == rev
                   and p["frame_id"] == (None if name == "editor_confirmed" else frame)]
        if len(matches) != 1 or type(matches[0]) is not int:
            return None
        ticks[name] = matches[0]
    # A second refresh in this revision or an earlier paint from another
    # edit could already contain the candidate. Keep only the two raw
    # arrival clocks in ambiguous cases.
    for p in points:
        if not start <= p["qpc"] <= end:
            continue
        if p["event"] == "editor_confirmed" and p["revision"] != rev and p["qpc"] >= ticks["editor_confirmed"]:
            return None
        # The next input can arrive while the empty line is being cleared.
        # Include the delay in the original input interval. Only a witnessed
        # clear can be ruled out as a competing candidate frame.
        if (p["event"] == "editor_refresh_enter" and p["revision"] == rev - 1
                and p["frame_id"] is None and preceding_clear(events, rev, ticks["editor_confirmed"])):
            continue
        if p["event"] in ("editor_refresh_enter", "editor_menu_written") and (
                p["revision"], p["frame_id"]) != (rev, frame):
            return None
    if ticks["editor_menu_written"] < ticks["editor_refresh_enter"]:
        return None
    path = ("input", "editor_confirmed", "direct_frame_ready", "editor_frame_received",
            "editor_refresh_enter", "first_candidate_arrival")
    pairs = list(zip(path, path[1:]))
    if any(ticks[a] > ticks[b] for a, b in pairs):
        return None
    return {a + "__" + b: (ticks[b] - ticks[a]) * 1000 / frequency for a, b in pairs}


def dispatch_spans(stages, frequency):
    """Optional detail for the existing confirmation-to-frame interval."""
    path = ("editor_confirmed", "direct_layout_start", "direct_layout_end",
            "direct_query_dispatch", "direct_frame_ready")
    if any(key not in stages for key in path):
        return None
    pairs = list(zip(path, path[1:]))
    if any(stages[a] > stages[b] for a, b in pairs):
        return None
    return {a + "__" + b: (stages[b] - stages[a]) * 1000 / frequency for a, b in pairs}


def delivery_spans(points, revision, frame, frequency):
    """Split a correlated first candidate's confirmation-to-receipt interval."""
    request = ("editor_confirmed", "direct_layout_start", "direct_layout_end", "direct_query_dispatch")
    response = ("direct_frame_ready", "direct_frame_sent", "editor_frame_received")
    ticks = {}
    for point in points:
        if point["revision"] != revision:
            continue
        name = point["event"]
        if name not in request and name not in response:
            continue
        if point["frame_id"] != (frame if name in response else None):
            continue
        if name in ticks or type(point["qpc"]) is not int:
            return None
        ticks[name] = point["qpc"]
    if len(ticks) != len(request) + len(response):
        return None
    detail = dispatch_spans(ticks, frequency)
    ready, sent, received = (ticks[name] for name in response)
    if detail is None or ready > min(sent, received):
        return None
    # The writer samples after returning from write_json. A concurrent reader
    # may already have decoded the frame. Keep that signed difference.
    detail["direct_frame_ready__direct_frame_sent"] = (sent - ready) * 1000 / frequency
    detail["direct_frame_sent__editor_frame_received"] = (received - sent) * 1000 / frequency
    return detail


def reader_spans(points, revision, start, sent, first, frequency):
    # Never reuse clocks from a previous keystroke or a previous revision.
    # Input writes and the console reader can overlap, so the gap is signed.
    stamps = []
    for stage in ("editor_first_decoded", "editor_read_drained"):
        ticks = [e["qpc"] for e in points if e.get("event") == stage
                 and e.get("revision") == revision and e.get("frame_id") is None]
        if len(ticks) != 1 or type(ticks[0]) is not int:
            return {}
        stamps.append(ticks[0])
    decoded, drained = stamps
    if not start <= decoded <= drained <= first:
        return {}
    return {
        "input_sent__editor_first_decoded": (decoded - sent) * 1000 / frequency,
        "editor_first_decoded__editor_read_drained": (drained - decoded) * 1000 / frequency,
        "editor_read_drained__editor_group_first_key": (first - drained) * 1000 / frequency,
    }


def confirmation_spans(points, revision, start, sent, frequency):
    """Split input to confirmation for the batch that produced the candidate.

    The writer can finish after decoding starts. The remaining clocks
    belong to one editor revision and must be ordered and unique.
    """
    if type(sent) is not int or sent < start:
        return None
    path = ("editor_first_decoded", "editor_read_drained", "editor_group_first_key",
            "editor_key_received", "editor_native_dispatch", "editor_native_complete", "editor_confirmed")
    stamps = {}
    for point in points:
        stage = point.get("event")
        if stage not in path or point.get("revision") != revision:
            continue
        tick = point.get("qpc")
        if (stage in stamps or point.get("frame_id") is not None
                or type(point["revision"]) is not int or type(tick) is not int):
            return None
        stamps[stage] = tick
    if len(stamps) != len(path):
        return None
    ticks = [start, *(stamps[key] for key in path)]
    if any(a > b for a, b in zip(ticks, ticks[1:])):
        return None
    names = ("input", "input_sent", *path)
    ticks.insert(1, sent)
    return {f"{key}__{names[i + 1]}": (ticks[i + 1] - ticks[i]) * 1000 / frequency
            for i, key in enumerate(names[:-1])}


def gen0_counts(events):
    """Same-process snapshots at dispatch. A change does not time a pause."""
    counts = {}
    for event in events:
        if event.get("event") != "editor_gen0_collections":
            continue
        revision, count = event.get("revision"), event.get("count")
        if type(revision) is not int or revision < 0:
            continue
        # Ambiguous revisions cannot be attributed to a menu.
        if revision in counts or type(count) is not int or not 0 <= count <= 2**31 - 1:
            counts[revision] = None
        else:
            counts[revision] = count
    return counts


def navigation_spans(events, sample, frequency):
    """Only attribute a move to the unique frame following its setup query."""
    ticks = sample.get("navigation_qpc")
    if not isinstance(ticks, dict) or type(frequency) is not int or frequency <= 0:
        return None
    complete = sample.get("menu_arrival_qpc")
    setup, start, sent, end = (ticks.get(k) for k in ("setup_arrival", "input", "sent", "arrival"))
    if (not all(type(t) is int for t in (complete, setup, start, sent, end))
            or not 0 < complete < setup <= start <= end or sent < start):
        return None

    # Backspace replaces the single candidate with a multi-row menu. The
    # arrow then advances one revision without starting another query.
    points = [e for e in events if type(e.get("qpc")) is int and "revision" in e and "event" in e]
    prior = menu_write(points, complete, setup, frequency)
    if (prior is None or type(prior.get("revision")) is not int
            or type(prior.get("frame_id")) is not int):
        return None
    # Do not mistake the initial single-row menu or an incomplete query for
    # setup. Require one send through the host for this specific menu.
    setup_rev = prior["revision"]
    setup_frame = prior["frame_id"]
    if setup_rev < 0 or setup_frame < 0:
        return None
    setup_clock = {}
    for kind in ("editor_confirmed", "direct_frame_ready", "editor_frame_received",
                 "editor_refresh_enter", "editor_menu_written"):
        records = [e for e in events if e.get("event") == kind and e.get("revision") == setup_rev
                   and e.get("frame_id") == (None if kind == "editor_confirmed" else setup_frame)]
        if len(records) != 1 or type(records[0].get("qpc")) is not int:
            return None
        setup_clock[kind] = records[0]["qpc"]
    setup_enter = setup_clock["editor_refresh_enter"]
    if not (complete < setup_clock["editor_confirmed"] <= setup_clock["direct_frame_ready"]
            <= setup_clock["editor_frame_received"] <= setup_enter <= setup
            and setup_enter <= prior["qpc"] <= setup + frequency // 1000):
        return None
    rev = setup_rev + 1
    frame = {}
    for event in events:
        kind = event.get("event")
        if event.get("revision") != rev:
            # A late write for the setup may overlap the arrow. A different
            # refresh in the arrow window could already have changed focus.
            if (kind in ("editor_confirmed", "editor_refresh_enter") and type(event.get("qpc")) is int
                    and start <= event["qpc"] <= end):
                return None
            continue
        if kind in ("editor_confirmed", "direct_frame_ready", "direct_stale_navigation", "editor_edit_applied"):
            return None
        if kind not in ("editor_frame_received", "editor_refresh_enter", "editor_menu_written"):
            continue
        if (kind in frame or type(event.get("frame_id")) is not int or type(event.get("qpc")) is not int
                or type(event.get("revision")) is not int):
            return None
        frame[kind] = event
    if len(frame) != 3 or len({p["frame_id"] for p in frame.values()}) != 1:
        return None
    if frame["editor_menu_written"]["frame_id"] <= setup_frame:
        return None
    received = frame["editor_frame_received"]["qpc"]
    refresh = frame["editor_refresh_enter"]["qpc"]
    written = frame["editor_menu_written"]["qpc"]
    if not (start <= received <= refresh <= end and prior["qpc"] <= refresh
            and refresh <= written <= end + frequency // 1000):
        return None

    # The reader runs concurrently with both writes. Preserve signed gaps.
    return {
        "input__editor_frame_received": (received - start) * 1000 / frequency,
        "editor_frame_received__editor_refresh_enter": (refresh - received) * 1000 / frequency,
        "editor_refresh_enter__arrival": (end - refresh) * 1000 / frequency,
        "input__sent": (sent - start) * 1000 / frequency,
        "sent__editor_frame_received": (received - sent) * 1000 / frequency,
        "editor_menu_written__arrival": (end - written) * 1000 / frequency,
    }


def trace_samples(scenario, cache, label, session_data):
    """Match each pair of setup probes to the hot observations from the same process."""
    group = scenario[cache]
    hot = group["observations"]
    if session_data is None:
        for index, sample in enumerate(hot):
            yield index // 10, index, sample
        return

    name = scenario["name"]
    if name not in ("root", "git", "cargo", "js", "path", "fuzzy"):
        raise ValueError("Unknown probe scenario")
    initial = group["first_query"]["samples"]
    offsets = range(0, len(hot), 10)
    if not hot or len(initial) != len(offsets):
        raise ValueError("Initial query count does not match the number of sessions")
    for session, offset in enumerate(offsets):
        path = session_data / name / f"pair-{session}" / f"observations-{label}-{session}.jsonl"
        records = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        batch = hot[offset:offset + 10]
        if ([item["sample"] for item in records] != list(range(-2, len(batch)))
                or not all(item["complete"] is True for item in records)):
            raise ValueError("Missing, incomplete or reordered session probes")
        samples = [item["observation"] for item in records]
        if (samples[2:] != batch or samples[0]["complete_candidate_menu"] != initial[session]):
            raise ValueError("Session observations do not match the report")
        end = 0
        for sample in samples:
            start, arrival = sample["input_qpc"], sample["menu_arrival_qpc"]
            if type(start) is not int or type(arrival) is not int or not end < start <= arrival:
                raise ValueError("Invalid or overlapping session clocks")
            end = arrival
        for index in (-2, -1):
            yield session, index, samples[index + 2]


def analyze(report, traces, frequency, *, session_data=None):
    rows = []
    last_path = None
    for scenario in report["scenarios"]:
        for cache, label in [("cache_miss", "miss"), ("cache_hit", "hit")]:
            for session, index, sample in trace_samples(scenario, cache, label, session_data):
                trace = traces / f"{scenario['name']}-{label}-{session}.jsonl"
                if trace != last_path:
                    events = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines()]
                    collections = gen0_counts(events)
                    last_path = trace
                points = [e for e in events if "qpc" in e]
                start, end = sample["input_qpc"], sample["menu_arrival_qpc"]
                row = {"scenario": scenario["name"], "cache": label, "sample": index, **sample}
                if session_data is not None:
                    row.update(session=session, phase="initial" if index == -2 else "control")
                row["nonempty_revisions"] = nonempty_revisions(events, start, end)
                paint = menu_write(points, start, end, frequency)
                if paint is not None:
                    rev, frame = paint["revision"], paint["frame_id"]
                    stages = {e["event"]: e["qpc"] for e in points
                              if e["revision"] == rev and e["frame_id"] in (None, frame)}
                    stages.update(input=start, vt_arrival=end)
                    names = ["input", "editor_confirmed", "direct_frame_ready", "editor_frame_received",
                             "editor_refresh_enter", "editor_menu_written", "vt_arrival"]
                    row.update(revision=rev, frame_id=frame, qpc=stages)
                    current = collections.get(rev)
                    if current is not None:
                        row["gen0_collections"] = current
                        previous = collections.get(rev - 1)
                        if previous is not None and previous <= current:
                            row["gen0_since_previous_revision"] = current - previous
                    candidate = first_candidate_spans(
                        points, paint, start, sample.get("first_candidate_arrival_qpc"), end, frequency, events)
                    if candidate is not None:
                        row["first_candidate_spans_ms"] = candidate
                        delivery = delivery_spans(points, rev, frame, frequency)
                        if delivery is not None:
                            row["delivery_spans_ms"] = delivery
                        confirmation = confirmation_spans(
                            points, rev, start, sample.get("input_sent_qpc"), frequency)
                        if confirmation is not None:
                            row["confirmation_spans_ms"] = confirmation
                    detail = dispatch_spans(stages, frequency)
                    if detail is not None:
                        row["dispatch_spans_ms"] = detail
                    row["spans_ms"] = {a + "__" + b: (stages[b] - stages[a]) * 1000 / frequency
                                       for a, b in zip(names, names[1:]) if a in stages and b in stages}
                    native = ["input", "editor_key_received", "editor_native_dispatch",
                              "editor_native_complete", "editor_confirmed"]
                    row["native_spans_ms"] = {a + "__" + b: (stages[b] - stages[a]) * 1000 / frequency
                                              for a, b in zip(native, native[1:]) if a in stages and b in stages}
                    sent = sample.get("input_sent_qpc")
                    if sent is not None and sent >= start:
                        spans = row["native_spans_ms"]
                        spans["input__input_sent"] = (sent - start) * 1000 / frequency
                        if "editor_key_received" in stages:
                            # Concurrent writer and editor. Keep the signed gap.
                            spans["input_sent__editor_key_received"] = (
                                stages["editor_key_received"] - sent) * 1000 / frequency
                            # A revision can batch many keys. Only split the
                            # matching revision, and only within this input.
                            first = stages.get("editor_group_first_key")
                            last = stages["editor_key_received"]
                            if first is not None and start <= first <= last:
                                spans["input_sent__editor_group_first_key"] = (first - sent) * 1000 / frequency
                                spans["editor_group_first_key__editor_key_received"] = (
                                    last - first) * 1000 / frequency
                                spans.update(reader_spans(points, rev, start, sent, first, frequency))
                else:
                    row["correlation_error"] = "No matching confirmed menu write in observation window"
                if "navigation_qpc" in sample:
                    navigation = navigation_spans(events, sample, frequency)
                    if navigation is not None:
                        row["navigation_spans_ms"] = navigation
                rows.append(row)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("traces", type=Path)
    parser.add_argument("--session-data", type=Path,
                        help="Retained beta-probe data directory for separate initial and control timings")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    report = json.loads(args.report.read_text(encoding="utf-8"))
    frequency = ctypes.c_longlong()
    if not ctypes.windll.kernel32.QueryPerformanceFrequency(ctypes.byref(frequency)):
        raise RuntimeError("QPC frequency unavailable")
    rows = analyze(report, args.traces, frequency.value)
    result = {"diagnostic_only": True, "qpc_frequency": frequency.value, "samples": rows}
    if args.session_data is not None:
        result["session_probes"] = analyze(report, args.traces, frequency.value, session_data=args.session_data)
    args.output.write_text(json.dumps(result, indent=2), encoding="utf-8")
    for row in rows:
        latency = row["dynamic_complete_menu"] or row["first_candidate_menu"]
        if latency > 20:
            print(row["scenario"], row["cache"], row["sample"], round(latency, 3),
                  {k: round(v, 3) for k, v in row.get("spans_ms", {}).items()})


if __name__ == "__main__":
    main()
