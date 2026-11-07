#!/usr/bin/env python3
"""Ordinary whole-window close with dense sampling; measures disposal delay.

REQUIRED baseline assertions (no weakening): before the close is sent, the
fixture window MUST appear in Spool's window list AND the app MUST have exactly
one AX window. If either fails, the run aborts non-zero and records nothing as a
result — an already-gone window cannot be an acceptance.

Usage: close_measure.py <pid> <wid> <out.jsonl>
"""
import importlib.util
import json
import subprocess
import sys
import time
from pathlib import Path

REPO = Path("/Users/W/.orca/workspaces/spool/cowfish/docs/reviews/evidence/native-tabs-2026-09-20-handover")
spec = importlib.util.spec_from_file_location("o", REPO / "observe.py")
o = importlib.util.module_from_spec(spec)
spec.loader.exec_module(o)

PID = int(sys.argv[1])
WID = int(sys.argv[2])
OUT = Path(sys.argv[3])
fh = open(OUT, "w")


def snap(tag):
    s = o.sample(tag, PID, [])
    s["kind"] = "sample"
    fh.write(json.dumps(s, ensure_ascii=False) + "\n")
    fh.flush()
    return s


def spool_present(s):
    return any(w["id"] == WID for w in s["windows"])


def ax_window_count():
    """Count AXWindow entries for the pid via the AX probe (native truth)."""
    r = subprocess.run(["/tmp/spool-native-tab-verify2/axprobe", str(PID)],
                       capture_output=True, text=True, timeout=20)
    return sum(1 for line in r.stdout.splitlines() if "role=AXWindow" in line)


# ---- required baseline: sample, then assert BOTH conditions ----
for i in range(4):
    snap(f"pre-{i}")
    time.sleep(0.15)
base = snap("baseline")
in_spool = spool_present(base)
axn = ax_window_count()
cols = [(sid, c["id"], c["ordinal"],
         c["width"].get("Absolute") if isinstance(c["width"], dict) else c["width"],
         [w["id"] for w in c["windows"]])
        for sid, cs in base["layouts"].items() for c in cs
        if any(w["id"] == WID for w in c["windows"])]
print(f"BASELINE spool_present={in_spool} ax_windows={axn} owner_column={cols}", flush=True)
if not in_spool or axn != 1:
    print(f"ABORT: baseline not live (spool_present={in_spool}, ax_windows={axn}); "
          "refusing to score a close for an already-gone window", flush=True)
    fh.close()
    sys.exit(2)

# ---- action: single ordinary whole-window close ----
t0 = time.time()
r = subprocess.run(["orca", "computer", "hotkey", "--app", f"pid:{PID}",
                    "--key", "CmdOrCtrl+Shift+W", "--json", "--no-screenshot"],
                   capture_output=True, text=True, timeout=30)
t1 = time.time()
ok = '"ok": true' in r.stdout
print(f"close ok={ok} sent {t0:.3f}..{t1:.3f} ({t1 - t0:.3f}s)", flush=True)
if not ok:
    print(f"ABORT: close not accepted: {r.stdout[:200]}", flush=True)
    fh.close()
    sys.exit(3)

# ---- dense sampling; measure when the row disappears ----
first_gone = None
ax_after = None
for i in range(70):
    s = snap(f"after-{i:02d}")
    now = time.time()
    if ax_after is None:
        ax_after = ax_window_count()
        print(f"  AX windows immediately after: {ax_after}", flush=True)
    if first_gone is None and not spool_present(s):
        first_gone = now
        cnow = [(sid, c["id"], c["ordinal"],
                 c["width"].get("Absolute") if isinstance(c["width"], dict) else c["width"],
                 [w["id"] for w in c["windows"]])
                for sid, cs in s["layouts"].items() for c in cs]
        print(f"ROW REMOVED at sample {i} delay={now - t0:.3f}s", flush=True)
        print(f"  columns then: {cnow}", flush=True)
    time.sleep(0.12)

if first_gone is None:
    print("ROW NEVER REMOVED within observation window", flush=True)
    fh.close()
    sys.exit(4)

print(f"PASS: row removed after {first_gone - t0:.3f}s; observed {time.time() - t0:.2f}s", flush=True)
fh.close()
