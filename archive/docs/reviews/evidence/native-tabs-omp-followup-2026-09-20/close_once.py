#!/usr/bin/env python3
"""One whole-window close, observed by an autonomous sampler across the action.

Acceptance gate (all must hold; any failure is a nonzero exit, never PASS):
  1. baseline: Spool lists EXACT WID, a real layer-0 positive-size surface
     exists for EXACT WID, and the AX inventory parsed non-empty. Any unreadable
     read => exit 2 INVALID.
  2. sampler started before the action and ran across it; if it died, INVALID.
  3. every sample must have all three sub-queries ok. Any unreadable sample =>
     FAIL (unknown is never treated as absence and never scored as pass).
  4. the fixture row must be observed absent at least once after the action AND
     remain absent in every later sample (sustained disposal).
  5. the fixture's owning column must be observed removed (independently
     required, not conditional on 4).
  6. a native close effect must be observed (surface gone or offscreen).

Timing is reported as an observation upper bound from recorded sub-query
intervals; authoritative native evidence timestamps come from correlate.py,
which reads the daemon log only.

Usage: close_once.py <pid> <wid> <out.jsonl> <label> [duration_s]
"""
import json
import subprocess
import sys
import time
from pathlib import Path

TMP = Path("/tmp/spool-omp-followup")
SPOOL = "/Users/W/.orca/workspaces/spool/cowfish/target/debug/spool"
AXPROBE = "/tmp/spool-native-tab-verify2/axprobe"
CGPROBE = "/tmp/spool-native-tab-verify2/cgprobe"

PID = int(sys.argv[1])
WID = int(sys.argv[2])
OUT = Path(sys.argv[3])
LABEL = sys.argv[4] if len(sys.argv) > 4 else "close"
DURATION = float(sys.argv[5]) if len(sys.argv) > 5 else 8.0


def run(args, timeout=25):
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
        return {"rc": r.returncode, "out": r.stdout, "err": r.stderr}
    except Exception as e:
        return {"rc": None, "out": "", "err": str(e)}


def live_baseline():
    det = {}
    r = run([SPOOL, "window", "list", "--pid", str(PID), "--json"])
    if r["rc"] != 0:
        return False, {"spool": f"rc={r['rc']}"}
    try:
        doc = json.loads(r["out"])
    except Exception as e:
        return False, {"spool": f"parse:{e}"}
    det["spool_has_wid"] = any(w.get("id") == WID for w in doc.get("data", []))

    r = run([CGPROBE])
    if r["rc"] != 0:
        return False, {"cg": f"rc={r['rc']}"}
    try:
        rows = json.loads(r["out"])
    except Exception as e:
        return False, {"cg": f"parse:{e}"}
    surf = [x for x in rows if x.get("id") == WID and x.get("layer") == 0
            and x.get("w", 0) > 0 and x.get("h", 0) > 0]
    det["cg_surface"] = bool(surf)

    r = run([AXPROBE, str(PID)])
    if r["rc"] != 0 or "AX windows:" not in r["out"]:
        return False, {"ax": f"rc={r['rc']} unparseable"}
    det["ax_count"] = int(next(l for l in r["out"].splitlines()
                              if l.startswith("AX windows:")).split(":")[1])
    return True, det


ok, det = live_baseline()
print(f"BASELINE {LABEL}: wid={WID} {det}", flush=True)
if not ok or not det.get("spool_has_wid") or not det.get("cg_surface") or det.get("ax_count", 0) < 1:
    print(f"INVALID {LABEL}: fixture not demonstrably live for exact wid={WID}", flush=True)
    sys.exit(2)

if OUT.exists():
    OUT.unlink()
probe = subprocess.Popen([sys.executable, str(TMP / "probe.py"), str(PID), str(WID),
                          str(OUT), str(DURATION), "0.05"])

# Let the sampler establish pre-action coverage, then act.
time.sleep(1.0)
action_t = time.time()
r = run(["orca", "computer", "hotkey", "--app", f"pid:{PID}", "--key",
         "CmdOrCtrl+Shift+W", "--json", "--no-screenshot"], timeout=30)
action_ret = time.time()
dispatch_ok = '"ok": true' in r["out"]
print(f"ACTION {LABEL}: dispatch_ok={dispatch_ok} "
      f"interval=[{action_t:.3f},{action_ret:.3f}] ({action_ret - action_t:.3f}s)", flush=True)

try:
    probe.wait(timeout=DURATION + 20)
except subprocess.TimeoutExpired:
    probe.kill()
    print(f"INVALID {LABEL}: sampler did not finish", flush=True)
    sys.exit(6)
if probe.returncode != 0:
    print(f"INVALID {LABEL}: sampler exited rc={probe.returncode}", flush=True)
    sys.exit(6)

rows = [json.loads(l) for l in OUT.read_text().splitlines() if l.strip()]
errors = [r for r in rows
          if not r["spool"]["ok"] or not r["cg"]["ok"] or not r["ax"].get("ok")]
post = [r for r in rows if r["t"] >= action_t]
pre = [r for r in rows if r["t"] < action_t]

first_absent = next((r for r in post if r["fixture_in_spool"] is False), None)
sustained = False
if first_absent is not None:
    rest = post[post.index(first_absent):]
    sustained = all(r["fixture_in_spool"] is False for r in rest)
col_removed = any(r["fixture_column"] is None and r["fixture_in_spool"] is False
                  for r in post)
native_effect = any(r["fixture_in_cg"] is False or r["fixture_onscreen"] is False
                    for r in post)

result = {
    "label": LABEL, "pid": PID, "wid": WID,
    "action_interval": [action_t, action_ret], "dispatch_ok": dispatch_ok,
    "samples": len(rows), "pre_action_samples": len(pre),
    "post_action_samples": len(post),
    "unreadable_samples": len(errors),
    "first_absent_t": None if first_absent is None else first_absent["t"],
    "observed_absence_upper_bound_s": None if first_absent is None
                                      else first_absent["t_end"] - action_t,
    "sustained_row_absence": sustained,
    "column_removal_observed": col_removed,
    "native_effect_seen": native_effect,
}
Path(str(OUT) + ".result.json").write_text(json.dumps(result, indent=2))
print(json.dumps(result, indent=2), flush=True)

fail = []
if not dispatch_ok:
    fail.append("hotkey not accepted")
if not pre:
    fail.append("no pre-action samples")
if not post:
    fail.append("no post-action samples")
if errors:
    fail.append(f"{len(errors)} unreadable samples (unknown is not pass)")
if first_absent is None:
    fail.append("row never observed absent")
elif not sustained:
    fail.append("row absence not sustained")
if not col_removed:
    fail.append("owner column removal not observed")
if not native_effect:
    fail.append("no native close effect observed")

if fail:
    print("FAIL " + LABEL + ": " + "; ".join(fail), flush=True)
    sys.exit(4)
print("PASS " + LABEL, flush=True)
sys.exit(0)
