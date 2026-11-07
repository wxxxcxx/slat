#!/usr/bin/env python3
"""Offline close verdict: the single authority for pass/fail on a close run.

Corrected rules (per coordinator review):
  1. ORIGINAL OWNER COLUMN ID actually removed. The baseline owner column
     (space, column_id) must be ABSENT from the layout in post-action samples
     after the fixture row disappears. `fixture_column is None` is NOT sufficient:
     it only proves the fixture window is not in any column.
  2. CLOSE CONFIRMED by AX-empty AND CG-surface-gone, or by an authoritative
     daemon event. `onscreen=false` alone is insufficient, because a minimize or a
     Space change also clears it.
  3. SEVERAL sustained absent samples required (default >= 3 consecutive), so a
     single flicker is not disposal.
  4. Nonzero on empty input, missing file, or any unreadable sample: unknown is
     never a pass.

Verdicts: PASS 0 | FAIL 4 | UNKNOWN 2 (with FAULT-style hard failures also 4).
This same module is invoked by close_once.py, so a driver PASS is only emitted
when these companion checks pass.

Usage: close_verdict.py <run.jsonl> [--daemon-log PATH] [--wid N] [--min-sustained N]
"""
import gzip
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

MIN_SUSTAINED_DEFAULT = 3

AUTH_PATTERNS = [
    ("WindowClosed", r"WindowClosed window_id = %d\b"),
    ("audit_missing", r"inventories confirmed missing window window_id=%d\b"),
    ("invalid_root", r"invalid retained root confirmed window teardown window_id=%d\b"),
]


def load(p: Path):
    if str(p).endswith(".gz"):
        return [json.loads(l) for l in gzip.open(p, "rt").read().splitlines() if l.strip()]
    return [json.loads(l) for l in p.read_text().splitlines() if l.strip()]


def parse_ts(line):
    m = re.match(r"(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d+)Z", line)
    if not m:
        return None
    return datetime.strptime(m.group(1), "%Y-%m-%dT%H:%M:%S.%f").replace(
        tzinfo=timezone.utc).timestamp()


def authoritative_events(log: Path, wid: int):
    """Timestamps of authoritative teardown events for wid."""
    out = []
    if not log or not log.exists():
        return None
    patterns = [(name, re.compile(pat % wid)) for name, pat in AUTH_PATTERNS]
    for line in log.read_text(errors="replace").splitlines():
        if str(wid) not in line:
            continue
        for name, pat in patterns:
            if pat.search(line):
                out.append({"event": name, "t": parse_ts(line)})
                break
    return out


def column_present(lays, space, col):
    for sid, cols in (lays or {}).items():
        if sid != space:
            continue
        for c in cols:
            if c["id"] == col:
                return True
    return False


def verdict(run_path: Path, daemon_log=None, wid=None, min_sustained=MIN_SUSTAINED_DEFAULT):
    if not run_path.exists():
        return "UNKNOWN", "run file missing", {}
    try:
        rows = load(run_path)
    except Exception as e:
        return "UNKNOWN", f"unreadable input: {e}", {}
    if not rows:
        return "UNKNOWN", "empty input", {}

    wid = wid or next((r["cg"]["fixture"]["id"] for r in rows
                       if r.get("cg", {}).get("fixture")), None)

    # baseline owner column from pre-action readable samples
    base_col = None
    for r in rows:
        if r.get("fixture_column"):
            base_col = (r["fixture_column"]["space"], r["fixture_column"]["column"])
            break

    unreadable = sum(1 for r in rows
                     if not r.get("spool", {}).get("ok") or not r.get("cg", {}).get("ok")
                     or not r.get("ax", {}).get("ok"))

    # action interval: from the result file when present, else first->last
    rp = Path(str(run_path) + ".result.json")
    if rp.exists():
        res = json.loads(rp.read_text())
        action_t = res["action_interval"][0]
        action_end = res["action_interval"][1]
    else:
        action_t, action_end = rows[0]["t"], rows[-1]["t"]

    post = [r for r in rows if r["t"] >= action_t]
    obs_end = max((r["t_end"] for r in rows), default=action_end)

    absent = [r for r in post if r.get("fixture_in_spool") is False]
    # sustained: the longest consecutive run of absent samples
    longest = cur = 0
    for r in post:
        if r.get("fixture_in_spool") is False:
            cur += 1
            longest = max(longest, cur)
        elif r.get("fixture_in_spool") is True:
            cur = 0

    # rule 1: original owner column id actually removed after the row vanished
    orig_removed = False
    if base_col is not None:
        for r in post:
            if r.get("fixture_in_spool") is not False:
                continue
            lays = (r.get("spool") or {}).get("layouts")
            if not isinstance(lays, dict):
                continue
            if not column_present(lays, base_col[0], base_col[1]):
                orig_removed = True
                break

    # rule 2: close confirmation (AX empty AND CG surface gone), or authoritative event
    ax_cg_confirmed = any(r.get("ax_count") == 0 and r.get("fixture_in_cg") is False
                          for r in post)
    evs = authoritative_events(Path(daemon_log), wid) if daemon_log else None
    auth_in_window = [e for e in (evs or [])
                      if e["t"] is not None and action_t <= e["t"] <= obs_end]
    confirmed = ax_cg_confirmed or bool(auth_in_window)

    detail = {
        "wid": wid, "base_column": base_col,
        "unreadable_samples": unreadable,
        "absent_samples": len(absent),
        "longest_sustained_absence": longest,
        "min_sustained_required": min_sustained,
        "original_column_removed": orig_removed,
        "ax_empty_and_cg_gone": ax_cg_confirmed,
        "authoritative_events_in_window": [e["event"] for e in auth_in_window],
        "close_confirmed": confirmed,
    }

    if unreadable:
        return "UNKNOWN", f"{unreadable} unreadable sample(s); unknown is not pass", detail
    if not absent:
        return "FAIL", "fixture row never observed absent", detail
    if longest < min_sustained:
        return "FAIL", (f"sustained absence {longest} < required {min_sustained} "
                        "(single flicker is not disposal)"), detail
    if not orig_removed:
        return "FAIL", (f"original owner column {base_col} not observed removed "
                        "after the row disappeared"), detail
    if not confirmed:
        return "FAIL", ("close not confirmed: needs AX-empty AND CG-gone, or an "
                        "authoritative event (offscreen alone is insufficient)"), detail
    return "PASS", "row gone, original column removed, close confirmed", detail


def main(argv):
    if len(argv) < 2:
        print("UNKNOWN: no run file given (refusing a vacuous pass)")
        return 2
    run_path = Path(argv[1])
    daemon_log = wid = None
    min_sustained = MIN_SUSTAINED_DEFAULT
    i = 2
    while i < len(argv):
        if argv[i] == "--daemon-log" and i + 1 < len(argv):
            daemon_log = argv[i + 1]; i += 2
        elif argv[i] == "--wid" and i + 1 < len(argv):
            wid = int(argv[i + 1]); i += 2
        elif argv[i] == "--min-sustained" and i + 1 < len(argv):
            min_sustained = int(argv[i + 1]); i += 2
        else:
            i += 1

    v, why, detail = verdict(run_path, daemon_log, wid, min_sustained)
    print(f"{run_path.name}: {v} - {why}")
    print(json.dumps(detail, indent=2))
    return 0 if v == "PASS" else 4 if v == "FAIL" else 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
