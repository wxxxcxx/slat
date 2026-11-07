#!/usr/bin/env python3
"""Analyse an hfsample series for focus continuity and motion attribution.

Read-only. Takes the JSONL the sampler produced plus the phase timestamps, and
reports what the native record actually shows — including what it does NOT show.

The three authorities are kept apart, because conflating them is how a live
check overclaims:
  * native CG geometry   = what macOS shows
  * AX focus (fixture)   = what the fixture app says it focused, bound to a
                           native CG window id via _AXUIElementGetWindow. This
                           ALONE IS NOT GLOBAL FOCUS: an inactive application
                           keeps reporting its own window.
  * AX focus (system)    = the systemwide focused application pid and that
                           application's focused window native CG id. This is
                           the only authority for who actually has focus.
  * Spool writes         = CG movement correlated with Spool's own trace

Key honesty rules encoded here:
  * a missing sample is reported missing, never "absent" and never "unchanged";
  * a single final frame proves nothing about the path taken to it;
  * motion is only attributed to Spool when the movement coincides with a
    frame_commit record; otherwise it is reported as unattributed.

Usage:
  analyse.py <samples.jsonl> [--entry T] [--exit T] [--owns-wid N]
             [--trace <daemon-slice.txt>]
"""
import argparse
import json
import re
import sys


def load(path):
    rows = []
    with open(path) as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except ValueError:
                # A truncated final line is a real collection fact, not noise.
                rows.append({"parse_error": line[:120]})
    return rows


def summarize_series(rows):
    good = [r for r in rows if "parse_error" not in r]
    bad = [r for r in rows if "parse_error" in r]
    if not good:
        return {"error": "no parseable samples"}
    span = good[-1]["t"] - good[0]["t"]
    gaps = sorted(
        (good[i + 1]["t"] - good[i]["t"]) for i in range(len(good) - 1)
    )
    present = [r for r in good if r.get("present")]
    absent = [r for r in good if "present" in r and not r.get("present")]
    focus_ok = [r for r in good if r.get("focus_ok")]
    focus_fail = [r for r in good if "focus_ok" in r and not r.get("focus_ok")]

    out = {
        "samples": len(good),
        "unparseable_lines": len(bad),
        "span_seconds": round(span, 3),
        "rate_hz_measured": round(len(good) / span, 1) if span > 0 else None,
        "rate_is_estimate_not_proof": True,
        "interval_ms": {
            "median": round(gaps[len(gaps) // 2] * 1000, 3) if gaps else None,
            "p95": round(gaps[int(len(gaps) * 0.95)] * 1000, 3) if gaps else None,
            "max": round(gaps[-1] * 1000, 3) if gaps else None,
        },
        "present_samples": len(present),
        "missing_samples": len(absent),
        "focus_read_ok": len(focus_ok),
        "focus_read_failed": len(focus_fail),
    }

    # Distinct native geometries in time order: the motion path as macOS saw it.
    if present:
        path = []
        for r in present:
            geom = (r["x"], r["y"], r["w"], r["h"])
            if not path or path[-1][1] != geom:
                path.append((round(r["t"] - present[0]["t"], 4), geom))
        out["distinct_geometries"] = len(path)
        out["first_geometry"] = path[0][1] if path else None
        out["last_geometry"] = path[-1][1] if path else None
        out["path"] = path[:40]

        # Did the surface ever move between distinct positions, or jump once?
        xs = {(r["x"], r["y"]) for r in present}
        sizes = {(r["w"], r["h"]) for r in present}
        out["distinct_origins"] = len(xs)
        out["distinct_sizes"] = len(sizes)
        out["intermediate_frames_observed"] = len(path) > 2

    # Systemwide focus: the real global authority. Reported separately from the
    # fixture-local view because the two disagree whenever the fixture is not
    # the active application.
    #
    # EVERY parsed row participates. A failed read is an UNKNOWN entry in the
    # chronological sequence, not an omission: mixed success/failure is exactly
    # the case where omitting gaps would make an unobserved interval look like
    # continuous focus. Counts and error codes are therefore accumulated
    # unconditionally, and a missing `sys_cg_ok` defaults to FALSE (unverified),
    # never to true.
    if good:
        seq = []
        app_fail = 0
        win_fail = 0
        cg_unbound = 0
        errs = set()
        for r in good:
            if "sys_app_err" in r:
                errs.add(r["sys_app_err"])
            if not r.get("sys_app_ok"):
                app_fail += 1
                key = ("unknown", "unknown")
            elif not r.get("sys_win_ok"):
                win_fail += 1
                key = (r.get("sys_app_pid"), "unknown")
            elif not r.get("sys_cg_ok", False):
                cg_unbound += 1
                key = (r.get("sys_app_pid"), "unknown")
            else:
                key = (r.get("sys_app_pid"), r.get("sys_cg"))
            if not seq or seq[-1][1] != key:
                seq.append((round(r["t"] - good[0]["t"], 4), key))
        out["system_focus_sequence"] = seq[:60]
        out["system_focus_sequence_entries"] = len(seq)
        known = {k for _, k in seq if k != ("unknown", "unknown")}
        out["system_focus_distinct_targets"] = len(known)
        out["system_focus_read_failures"] = app_fail
        out["system_focus_window_read_failures"] = win_fail
        out["system_focus_unbound_samples"] = cg_unbound
        out["system_focus_error_codes"] = sorted(errs)
        out["system_focus_unknown_samples"] = app_fail + win_fail + cg_unbound
        out["system_focus_any_success"] = app_fail < len(good)

    # Fixture-local focus, kept as extra (non-global) evidence. Rows whose
    # native id binding failed are reported as UNKNOWN rather than guessed.
    if focus_ok:
        seq = []
        unbound = 0
        for r in focus_ok:
            if r.get("focused_cg_ok", 1):
                key = (r.get("focused_ax"), r.get("focused_cg"))
            else:
                key = (r.get("focused_ax"), "unknown")
                unbound += 1
            if not seq or seq[-1][1] != key:
                seq.append((round(r["t"] - focus_ok[0]["t"], 4), key))
        out["focus_unbound_samples"] = unbound
        out["focus_sequence"] = seq[:40]
        out["focus_distinct_targets"] = len({k for _, k in seq})
    return out


def trace_frame_commits(path):
    """Extract Spool's own frame_commit records so motion can be attributed."""
    commits = []
    pat = re.compile(r"frame_commit")
    with open(path, errors="replace") as f:
        for line in f:
            if not pat.search(line):
                continue
            rec = {"raw": line.strip()[:400]}
            m = re.search(r"window_id=(\d+)", line)
            if m:
                rec["window_id"] = int(m.group(1))
            m = re.search(r"write_us=(\d+)", line)
            if m:
                rec["write_us"] = int(m.group(1))
            m = re.search(r"(\d{4}-\d\d-\d\dT[\d:.]+Z)", line)
            if m:
                rec["t"] = m.group(1)
            m = re.search(r"before=Some\(IRect \{ min: IVec2\((-?\d+), (-?\d+)\), max: IVec2\((-?\d+), (-?\d+)\) \}\)", line)
            if m:
                rec["before"] = tuple(int(g) for g in m.groups())
            m = re.search(r"readback=Ok\(IRect \{ min: IVec2\((-?\d+), (-?\d+)\), max: IVec2\((-?\d+), (-?\d+)\) \}\)", line)
            if m:
                rec["readback"] = tuple(int(g) for g in m.groups())
            commits.append(rec)
    return commits


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("samples")
    ap.add_argument("--entry", type=float, default=None)
    ap.add_argument("--exit", type=float, default=None)
    ap.add_argument("--owns-wid", type=int, default=None)
    ap.add_argument("--trace", default=None)
    args = ap.parse_args()

    rows = load(args.samples)
    result = {"file": args.samples, "series": summarize_series(rows)}

    if args.trace:
        commits = trace_frame_commits(args.trace)
        result["spool_frame_commits"] = {
            "count": len(commits),
            "window_ids": sorted({c["window_id"] for c in commits if "window_id" in c}),
            "writes_us": [c.get("write_us") for c in commits if "write_us" in c][:40],
            "records": commits[:20],
        }
        result["attribution"] = (
            "motion is attributed to Spool only where a frame_commit coincides "
            "with observed CG movement"
        )

    if args.entry is not None and args.exit is not None:
        result["phases"] = {
            "entry_t": args.entry,
            "exit_t": args.exit,
            "duration": round(args.exit - args.entry, 3),
        }

    # State plainly what this run cannot conclude.
    s = result["series"]
    limits = []
    if s.get("missing_samples"):
        limits.append(
            f"{s['missing_samples']} sample(s) had no tracked surface; those "
            "intervals are UNOBSERVED, not evidence of no movement"
        )
    if not s.get("system_focus_any_success"):
        limits.append(
            f"systemwide focus was never readable ({s.get('system_focus_read_failures')} "
            f"sample(s), AX errors {s.get('system_focus_error_codes')}); GLOBAL focus "
            "continuity CANNOT be established from this run"
        )
    if s.get("system_focus_unknown_samples") and s.get("system_focus_any_success"):
        limits.append(
            f"{s['system_focus_unknown_samples']} sample(s) have UNKNOWN global focus "
            f"(app-read failures {s.get('system_focus_read_failures')}, window-read "
            f"failures {s.get('system_focus_window_read_failures')}, unbound ids "
            f"{s.get('system_focus_unbound_samples')}); those intervals are NOT evidence "
            "of continuous focus and are shown as 'unknown' in the sequence"
        )
    if s.get("system_focus_unbound_samples"):
        limits.append(
            f"{s['system_focus_unbound_samples']} systemwide sample(s) had no native "
            "CG id binding; the global focused window is UNKNOWN there"
        )
    if s.get("focus_unbound_samples"):
        limits.append(
            f"{s['focus_unbound_samples']} focus sample(s) had no native CG id "
            "binding; the focused target is UNKNOWN there and is NOT inferred "
            "from geometry"
        )
    if s.get("focus_read_failed"):
        limits.append(
            f"{s['focus_read_failed']} focus read(s) failed; AX focus is UNKNOWN "
            "there, not evidence of unchanged focus"
        )
    if s.get("distinct_geometries") is None:
        limits.append("no present samples: motion path cannot be evaluated")
    elif s.get("distinct_geometries", 0) <= 2:
        limits.append(
            "at most two distinct geometries: intermediate motion was NOT "
            "observed, so animation continuity cannot be claimed from this run"
        )
    if not args.trace:
        limits.append(
            "no daemon trace supplied: Spool write attribution unavailable, so "
            "movement cannot be attributed to Spool vs another actor"
        )
    result["limits"] = limits

    print(json.dumps(result, indent=1, default=str))
    return 0


if __name__ == "__main__":
    sys.exit(main())
