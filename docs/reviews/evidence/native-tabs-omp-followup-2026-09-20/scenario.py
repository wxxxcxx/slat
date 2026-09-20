#!/usr/bin/env python3
"""Scenario runner: tab pre-actions, then ONE measured whole-window close.

Fixture identification across tab handovers
-------------------------------------------
A native tab switch replaces the selected WindowServer surface, so the id that
was live at the start is no longer Spool's tracked row for the same entity. This
runner therefore tracks the fixture by its **owning column**: it records the
column that holds the fixture before the pre-actions, and after them resolves the
native id now sitting in that same column. That is the continuing entity's
current surface. Liveness is then asserted on *that* id, so the mandatory
baseline check keeps its strength (row present + real CG surface + AX inventory
non-empty) instead of being relaxed.

Usage: scenario.py <pid> <start-wid> <plan> <out-prefix> <label>
"""
import json
import subprocess
import sys
import time
from pathlib import Path

TMP = Path("/tmp/spool-omp-followup")
SPOOL = "/Users/W/.orca/workspaces/spool/cowfish/target/debug/spool"
CGPROBE = "/tmp/spool-native-tab-verify2/cgprobe"
AXPROBE = "/tmp/spool-native-tab-verify2/axprobe"

PID = int(sys.argv[1])
START_WID = int(sys.argv[2])
PLAN = sys.argv[3]
PREFIX = Path(sys.argv[4])
LABEL = sys.argv[5]

PLANS = {
    "none": [],
    "tab-close": [("CmdOrCtrl+T", 1.2), ("CmdOrCtrl+W", 1.2)],
    "tab-switch": [("CmdOrCtrl+T", 1.2), ("CmdOrCtrl+1", 1.0), ("CmdOrCtrl+2", 1.0)],
    "tab-switch-close": [("CmdOrCtrl+T", 1.2), ("CmdOrCtrl+1", 1.0),
                         ("CmdOrCtrl+2", 1.0), ("CmdOrCtrl+W", 1.2)],
    "tabs3-collapse": [("CmdOrCtrl+T", 1.1), ("CmdOrCtrl+T", 1.1),
                       ("CmdOrCtrl+2", 1.0), ("CmdOrCtrl+W", 1.2)],
}


def sh(args, timeout=25):
    return subprocess.run(args, capture_output=True, text=True, timeout=timeout).stdout


def layouts():
    doc = json.loads(sh([SPOOL, "space", "list", "--json"]))
    out = {}
    for row in doc.get("data", []):
        sid = row.get("id")
        if sid is None:
            continue
        d = json.loads(sh([SPOOL, "space", "layout", "inspect", "--space", str(sid), "--json"]))
        out[str(sid)] = (d.get("data") or {}).get("columns") or []
    return out


def column_of(wid):
    """Return (space, column_id) owning wid, else None."""
    for sid, cols in layouts().items():
        for c in cols:
            if any(w["id"] == wid for w in c.get("windows") or []):
                return sid, c["id"]
    return None


def windows_in_column(space, col):
    for sid, cols in layouts().items():
        if sid != space:
            continue
        for c in cols:
            if c["id"] == col:
                return [w["id"] for w in c.get("windows") or []]
    return []


def spool_rows(wid):
    doc = json.loads(sh([SPOOL, "window", "list", "--pid", str(PID), "--json"]))
    return [w for w in doc.get("data", []) if w.get("id") == wid]


def cg_has(wid):
    try:
        rows = json.loads(sh([CGPROBE]))
    except Exception:
        return None
    for r in rows:
        if r.get("id") == wid and r.get("layer") == 0 and r.get("w", 0) > 400:
            return r
    return None


def ax_count():
    return sum(1 for l in sh([AXPROBE, str(PID)]).splitlines() if "role=AXWindow" in l)


# Focus the fixture (not a handover; it does not create identity).
sh([SPOOL, "window", "focus", str(START_WID), "--json"])
time.sleep(1.5)

owner = column_of(START_WID)
print(f"fixture owner column before pre-actions: {owner}", flush=True)

for key, pause in PLANS[PLAN]:
    r = sh(["orca", "computer", "hotkey", "--app", f"pid:{PID}", "--key", key,
            "--json", "--no-screenshot"])
    ok = '"ok": true' in r
    print(f"  pre {key}: {'OK' if ok else 'FAIL'}", flush=True)
    if not ok:
        print("INVALID: pre-action hotkey refused", flush=True)
        sys.exit(5)
    time.sleep(pause)

# Resolve the fixture's CURRENT native surface via its preserved column.
cur = None
if owner:
    ids = windows_in_column(owner[0], owner[1])
    if ids:
        cur = ids[0]
if cur is None:
    # Fall back to the pid's only remaining tracked row, but say so.
    doc = json.loads(sh([SPOOL, "window", "list", "--pid", str(PID), "--json"]))
    cands = [w["id"] for w in doc.get("data", [])]
    print(f"NOTE: owner column empty; pid rows={cands}", flush=True)
    if len(cands) == 1:
        cur = cands[0]
if cur is None:
    print("INVALID: cannot resolve fixture surface after pre-actions", flush=True)
    sys.exit(5)

print(f"fixture current surface after pre-actions: {cur} "
      f"(started {START_WID}, owner={owner})", flush=True)
# Record the resolution so the report can show id continuity.
Path(str(PREFIX) + ".identity.json").write_text(json.dumps(
    {"pid": PID, "start_wid": START_WID, "current_wid": cur,
     "owner_column": owner, "plan": PLAN}))

sh([SPOOL, "window", "focus", str(cur), "--json"])
time.sleep(1.5)

rc = subprocess.call([sys.executable, str(TMP / "close_once.py"),
                      str(PID), str(cur), str(Path(f"{PREFIX}.jsonl")), LABEL])
sys.exit(rc)
