#!/usr/bin/env python3
"""Autonomous per-sample native + Spool observation (own process, own timer).

Why autonomous: a tag-driven sampler cannot cover the action, because the parent
blocks inside the hotkey call and sends no tags meanwhile. This process samples
on its own interval from the moment it starts until its duration elapses, so the
action interval is covered by construction.

Strict semantics (coordinator findings):
  - whole-desktop CG: every layer-0 surface with positive width AND height; no
    width threshold; raw rows kept.
  - every sub-query reports ok/error; a failed read never becomes absence — the
    derived fixture fields stay null.
  - AX parsing preserves rc/raw/stderr and reports exact WID only when the probe
    actually supplies window numbers.
  - each sub-query records its interval so timing is an upper bound.

Usage: probe.py <pid> <wid> <out.jsonl> <duration_s> [interval_s]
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

AXPROBE = "/tmp/spool-native-tab-verify2/axprobe"
CGPROBE = "/tmp/spool-native-tab-verify2/cgprobe"

PID = int(sys.argv[1])
WID = int(sys.argv[2])
OUT = Path(sys.argv[3])
DURATION = float(sys.argv[4])
INTERVAL = float(sys.argv[5]) if len(sys.argv) > 5 else 0.05


def run(args, timeout=25):
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
        return {"rc": r.returncode, "out": r.stdout, "err": r.stderr}
    except Exception as e:
        return {"rc": None, "out": "", "err": str(e)}


def ax_inventory():
    r = run([AXPROBE, str(PID)])
    res = {"rc": r["rc"], "raw": r["out"][:4000], "stderr": r["err"][:400]}
    if r["rc"] != 0 or "AX windows:" not in r["out"]:
        res.update(ok=False, error="probe failed or unparseable", count=None, has_wid=None)
        return res
    count = int(next(l for l in r["out"].splitlines()
                     if l.startswith("AX windows:")).split(":")[1])
    nums = [int(l.split("=", 1)[1].strip()) for l in r["out"].splitlines()
            if "AXWindowNumber=" in l]
    res.update(ok=True, error=None, count=count, window_numbers=nums,
               has_wid=(WID in nums) if nums else None)
    return res


def cg_surfaces():
    r = run([CGPROBE])
    if r["rc"] != 0:
        return {"ok": False, "error": f"cgprobe rc={r['rc']} {r['err'][:200]}",
                "rows": None, "fixture": None}
    try:
        rows = json.loads(r["out"])
    except Exception as e:
        return {"ok": False, "error": f"cg parse: {e}", "rows": None, "fixture": None}
    kept = [x for x in rows
            if x.get("layer") == 0 and x.get("w", 0) > 0 and x.get("h", 0) > 0]
    fixture = next((x for x in kept if x.get("id") == WID), None)
    return {"ok": True, "error": None, "rows": kept, "fixture": fixture}


def spool_state():
    try:
        rows = o.spool_windows(PID)
        lays = o.layouts()
    except Exception as e:
        return {"ok": False, "error": str(e), "rows": None, "layouts": None}
    return {"ok": True, "error": None, "rows": rows, "layouts": lays}


def fixture_column(lays, wid):
    for sid, cols in (lays or {}).items():
        for c in cols:
            if any(w["id"] == wid for w in c.get("windows") or []):
                return {"space": sid, "column": c["id"], "ordinal": c.get("ordinal")}
    return None


fh = open(OUT, "w")
deadline = time.time() + DURATION
n = 0
while time.time() < deadline:
    rec = {"round": n, "t": time.time()}
    a0 = time.time(); rec["ax"] = ax_inventory(); a1 = time.time()
    rec["ax_interval"] = [a0, a1]
    c0 = time.time(); rec["cg"] = cg_surfaces(); c1 = time.time()
    rec["cg_interval"] = [c0, c1]
    s0 = time.time(); rec["spool"] = spool_state(); s1 = time.time()
    rec["spool_interval"] = [s0, s1]

    if rec["spool"]["ok"]:
        rec["fixture_in_spool"] = any(w["id"] == WID for w in rec["spool"]["rows"])
        rec["fixture_column"] = fixture_column(rec["spool"]["layouts"], WID)
    else:
        rec["fixture_in_spool"] = None
        rec["fixture_column"] = None
    if rec["cg"]["ok"]:
        fx = rec["cg"]["fixture"]
        rec["fixture_in_cg"] = fx is not None
        rec["fixture_onscreen"] = None if fx is None else fx.get("onscreen")
    else:
        rec["fixture_in_cg"] = None
        rec["fixture_onscreen"] = None
    rec["ax_count"] = rec["ax"].get("count")
    rec["t_end"] = time.time()

    fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
    fh.flush()
    n += 1
    time.sleep(INTERVAL)

fh.close()
