#!/usr/bin/env python3
"""Bounded native edge coverage: tab detach, fullscreen exit, Mission Control.

Scope correction: native-tab DETACH means "Move Tab to New Window" (Ghostty's
Window-menu item), not `spool window move-to-space`. A tab is added first so
there is something to detach.

No-op guard: a scenario that produces no observable native change must be
INVALID, never PASS. Each scenario declares an expectation and the run aborts if
the expected native change never appears.

Usage: edges.py <scenario> <pid> <wid> <out-prefix> <label>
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
MENUITEM = str(TMP / "menuitem")

SCEN = sys.argv[1]
PID = int(sys.argv[2])
WID = int(sys.argv[3])
PREFIX = Path(sys.argv[4])
LABEL = sys.argv[5]


def run(args, timeout=30):
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
        return {"rc": r.returncode, "out": r.stdout, "err": r.stderr}
    except Exception as e:
        return {"rc": None, "out": "", "err": str(e)}


def hotkey(key):
    r = run(["orca", "computer", "hotkey", "--app", f"pid:{PID}", "--key", key,
             "--json", "--no-screenshot"])
    return '"ok": true' in r["out"], r["out"][:200]


def layouts():
    doc = json.loads(run([SPOOL, "space", "list", "--json"])["out"])
    out = {}
    for row in doc.get("data", []):
        sid = row.get("id")
        if sid is None:
            continue
        d = json.loads(run([SPOOL, "space", "layout", "inspect", "--space", str(sid), "--json"])["out"])
        out[str(sid)] = (d.get("data") or {}).get("columns") or []
    return out


def column_of(wid, lays=None):
    for sid, cols in (lays or layouts()).items():
        for c in cols:
            if any(w["id"] == wid for w in c.get("windows") or []):
                return [sid, c["id"]]
    return None


def real_surfaces():
    """Layer-0 positive-size CG surfaces FOR THIS PID: (id, onscreen) sorted."""
    r = run([CGPROBE, str(PID)])
    if r["rc"] != 0:
        return None
    try:
        rows = json.loads(r["out"])
    except Exception:
        return None
    return sorted((x["id"], bool(x.get("onscreen"))) for x in rows
                  if x.get("layer") == 0 and x.get("w", 0) > 0 and x.get("h", 0) > 0
                  and x.get("id", 0) > 1000)


def snapshot(tag):
    lays = layouts()
    r = run([SPOOL, "window", "list", "--pid", str(PID), "--json"])
    rows = None
    if r["rc"] == 0:
        try:
            rows = json.loads(r["out"]).get("data", [])
        except Exception:
            rows = None
    ax = run([AXPROBE, str(PID)])
    axok = ax["rc"] == 0 and "AX windows:" in ax["out"]
    surf = real_surfaces()
    return {
        "tag": tag, "t": time.time(),
        "spool_ok": rows is not None, "cg_ok": surf is not None, "ax_ok": axok,
        "rows": rows, "columns_total": sum(len(v) for v in lays.values()),
        "az": ax["out"][:2000], "surfaces": surf,
        "column": column_of(WID, lays),
    }


# ---- mandatory live baseline ----
base = snapshot("baseline")
print(f"BASELINE {LABEL}: spool_ok={base['spool_ok']} cg_ok={base['cg_ok']} "
      f"ax_ok={base['ax_ok']} column={base['column']} surfaces={base['surfaces']}", flush=True)
if not (base["spool_ok"] and base["cg_ok"] and base["ax_ok"]) or not base["column"]:
    print(f"INVALID {LABEL}: baseline not readable/owning a column", flush=True)
    sys.exit(2)

start_col = base["column"]
start_cols_total = base["columns_total"]
start_surfaces = base["surfaces"]
column_relocated = None
observations = [base]
steps = []
native_change = False


def observe(tag):
    global native_change
    o = snapshot(tag)
    observations.append(o)
    return o


if SCEN == "detach":
    # DETACH = "Move Tab to New Window". Add a tab first so there is a tab to
    # detach, then press the Window-menu item.
    ok, raw = hotkey("CmdOrCtrl+T")
    steps.append({"step": "add tab (Cmd+T)", "ok": ok, "raw": raw})
    if not ok:
        print(f"INVALID {LABEL}: could not add a tab to detach", flush=True)
        sys.exit(3)
    time.sleep(1.8)
    observe("after-add-tab")
    # The tab that is now selected is the successor surface in the same column.
    cur = None
    ids = []
    for sid, cols in layouts().items():
        for c in cols:
            if c["id"] == start_col[1]:
                ids = [w["id"] for w in c.get("windows") or []]
    if len(ids) == 1:
        cur = ids[0]
    if cur is None:
        print(f"INVALID {LABEL}: cannot resolve the selected tab surface", flush=True)
        sys.exit(3)
    print(f"detaching selected surface {cur} (column {start_col})", flush=True)
    m = run([MENUITEM, str(PID), "Move Tab to New Window"])
    steps.append({"step": "Move Tab to New Window", "rc": m["rc"], "raw": m["out"][:200]})
    if m["rc"] != 0:
        print(f"INVALID {LABEL}: menu press failed rc={m['rc']} {m['out'][:120]}", flush=True)
        sys.exit(3)
    time.sleep(3.0)
    after = observe("after-detach")
    # Expectation: the detached tab becomes a SECOND real onscreen surface.
    if after["surfaces"] and len(after["surfaces"]) > len(start_surfaces):
        native_change = True
    if after["columns_total"] <= start_cols_total:
        native_change = False

elif SCEN == "fullscreen-exit":
    ok, raw = hotkey("Control+CmdOrCtrl+F")
    steps.append({"step": "enter fullscreen", "ok": ok, "raw": raw})
    time.sleep(3.5)
    ent = observe("after-enter-fullscreen")
    # Expectation: the window's Space changes (leaves the user Space).
    if ent["column"] and ent["column"][0] != start_col[0]:
        native_change = True
    ok2, raw2 = hotkey("Control+CmdOrCtrl+F")
    steps.append({"step": "exit fullscreen", "ok": ok2, "raw": raw2})
    time.sleep(3.5)
    back = observe("after-exit-fullscreen")
    # The invariant that matters: after returning to the user Space the fixture
    # must own the SAME column identity it had at baseline.
    if back["column"] != start_col:
        column_relocated = (start_col, back["column"])
    else:
        column_relocated = None

elif SCEN == "mission-control":
    mc = run([SPOOL, "session", "mission-control", "--json"])
    steps.append({"step": "mission-control open", "rc": mc["rc"], "raw": mc["out"][:200]})
    time.sleep(2.5)
    mc_during = observe("during-mission-control")
    # Expectation: Mission Control actually engaged (Spool reports it, or the
    # fixture's presentation changes). Otherwise this is a no-op.
    if "mission" in mc["out"].lower() and mc["rc"] == 0:
        native_change = True
    mc2 = run([SPOOL, "session", "mission-control", "--json"])
    steps.append({"step": "mission-control close", "rc": mc2["rc"], "raw": mc2["out"][:200]})
    time.sleep(2.5)
    observe("after-mission-control")

else:
    print(f"unknown scenario {SCEN}", flush=True)
    sys.exit(1)

final = observations[-1]
unreadable = [o["tag"] for o in observations
              if not (o["spool_ok"] and o["cg_ok"] and o["ax_ok"])]

result = {
    "label": LABEL, "scenario": SCEN, "pid": PID, "wid": WID,
    "start_column": start_col, "start_surfaces": start_surfaces,
    "columns_total_start": start_cols_total,
    "steps": steps,
    "native_change_observed": native_change,
    "column_relocated": None if column_relocated is None else
                         {"from": column_relocated[0], "to": column_relocated[1]},
    "observations": [{"tag": o["tag"], "column": o["column"],
                      "columns_total": o["columns_total"],
                      "surfaces": o["surfaces"]} for o in observations],
    "unreadable_observations": unreadable,
    "final_column": final["column"],
}
Path(str(PREFIX) + ".edge.json").write_text(json.dumps(result, indent=2))
print(json.dumps(result, indent=2), flush=True)

fail = []
if unreadable:
    fail.append(f"unreadable observations: {unreadable}")
if not native_change:
    fail.append("NO-OP: no native change observed (scenario did not take effect)")
if SCEN == "fullscreen-exit" and column_relocated:
    fail.append(f"column relocated across fullscreen round-trip "
                f"{column_relocated[0]} -> {column_relocated[1]}")
if fail:
    print("INVALID/FAIL " + LABEL + ": " + "; ".join(fail), flush=True)
    sys.exit(4)
print("PASS " + LABEL, flush=True)
