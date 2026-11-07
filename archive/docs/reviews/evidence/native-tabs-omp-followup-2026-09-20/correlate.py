#!/usr/bin/env python3
"""Correlate a close run with authoritative daemon events.

Native evidence timestamps come ONLY from daemon log events. AX-inventory
omission alone is NOT sufficient destruction evidence in the current policy, so
the sampler's observed absence is reported as a bound, never as evidence.

Timing semantics (corrected):
  - the "reaction" bound uses the fixture's spool sub-query END (the earliest
    instant the absence was actually known), not the sample START
  - a definitive event must be >= the action time AND inside the observation
    window; events merely near the action (a0-30) are reported but not counted
  - a run with no definitive event, or a missing result file, exits 2
    INCOMPLETE — never 0

Authoritative events:
  WindowClosed (notify.rs)                        -> WindowServer close, definitive
  SpaceWindowDestroyed (notify.rs)                -> also fires on leaving a space;
                                                     supporting, not definitive alone
  "AX and WindowServer inventories confirmed missing window" -> definitive
  "complete AX inventory and invalid retained root confirmed window teardown"
                                                  -> definitive
  "rebound native target from Space handover"     -> a handover, NOT disposal
  "handover source is not tracked"                -> refusal

Usage: correlate.py <daemon.log> <wid> [<run.jsonl> ...]
Exit: 0 every run had definitive evidence; 2 unknown/incomplete; 1 log unreadable
"""
import gzip
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

if len(sys.argv) < 4:
    # Need a log, a wid and at least one run; refusing a vacuous pass.
    print("UNKNOWN: usage: correlate.py <daemon.log> <wid> <run.jsonl> [more runs]")
    sys.exit(2)

LOG = Path(sys.argv[1])
WID = int(sys.argv[2])
RUNS = [Path(p) for p in sys.argv[3:]]

PATTERNS = [
    ("windowclosed", re.compile(r"WindowClosed window_id = %d\b" % WID), True),
    ("space_destroyed", re.compile(r"SpaceWindowDestroyed space = \d+, window_id = %d\b" % WID), False),
    ("audit_missing", re.compile(r"inventories confirmed missing window window_id=%d\b" % WID), True),
    ("invalid_root", re.compile(r"invalid retained root confirmed window teardown window_id=%d\b" % WID), True),
    ("rebound", re.compile(r"rebound native target from Space handover .* target=%d\b" % WID), False),
    ("refused", re.compile(r"handover source is not tracked.*left=%d\b" % WID), False),
]


def load_run(run):
    """Read a run's raw samples, transparently handling .gz archives."""
    if str(run).endswith(".gz"):
        return [json.loads(l) for l in gzip.open(run, "rt").read().splitlines() if l.strip()]
    return [json.loads(l) for l in Path(run).read_text().splitlines() if l.strip()]


def parse_ts(line):
    m = re.match(r"(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d+)Z", line)
    if not m:
        return None
    return datetime.strptime(m.group(1), "%Y-%m-%dT%H:%M:%S.%f").replace(
        tzinfo=timezone.utc).timestamp()


if not LOG.exists():
    print(f"INCOMPLETE: log {LOG} not readable", file=sys.stderr)
    sys.exit(1)

events = []
for line in LOG.read_text(errors="replace").splitlines():
    for name, pat, definitive in PATTERNS:
        if pat.search(line):
            events.append({"event": name, "definitive": definitive,
                           "t": parse_ts(line), "line": line.strip()[:300]})
            break

print(f"=== daemon events for wid={WID}: {len(events)} ===")
for e in events:
    print(f"  {'DEFINITIVE' if e['definitive'] else 'supporting'} {e['event']} @ {e['t']}")

incomplete = False
for run in RUNS:
    rp = Path(str(run) + ".result.json")
    if not rp.exists() and str(run).endswith(".gz"):
        rp = Path(str(run)[:-3] + ".result.json")
    if not rp.exists():
        print(f"{run.name}: INCOMPLETE - missing {rp.name}")
        incomplete = True
        continue
    res = json.loads(rp.read_text())
    a0, a1 = res["action_interval"]
    obs_end = res.get("observation_end_s")
    if obs_end is None:
        # derive from the raw samples when the result file predates the field
        rows = load_run(run)
        obs_end = max(r["t_end"] for r in rows) if rows else a1

    inside = [e for e in events if e["t"] and a0 <= e["t"] <= obs_end]
    defi = [e for e in inside if e["definitive"]]
    near = [e for e in events if e["t"] and not (a0 <= e["t"] <= obs_end)]

    # reaction bound from the SPOOL SUB-QUERY END (when absence was known)
    absent_end = None
    rows = load_run(run)
    for r in rows:
        if r["t"] >= a0 and r.get("fixture_in_spool") is False:
            absent_end = r["spool_interval"][1]
            break

    out = {
        "run": run.name,
        "action_interval": [a0, a1],
        "observation_end_s": obs_end,
        "definitive_events": [{"event": e["event"], "t": e["t"]} for e in defi],
        "supporting_events": [{"event": e["event"], "t": e["t"]} for e in inside if not e["definitive"]],
        "events_outside_observation": [{"event": e["event"], "t": e["t"]} for e in near],
        "first_definitive_after_action_s": None,
        "spool_reaction_bound_s": None,
    }
    if defi:
        first = min(e["t"] for e in defi)
        out["first_definitive_after_action_s"] = first - a0
        if absent_end is not None:
            out["spool_reaction_bound_s"] = absent_end - first
    Path(str(run) + ".correlation.json").write_text(json.dumps(out, indent=2))
    print(json.dumps(out, indent=2))
    if not defi:
        incomplete = True

sys.exit(2 if incomplete else 0)
