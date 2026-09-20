#!/usr/bin/env python3
"""Concurrent driver: separate-process sampler + action timeline.

The sampler runs as its own OS process (sampler_proc.py), so its cadence cannot
be starved by the action thread's subprocesses. The driver records the exact
action timeline, then merges timeline and samples so every sample is attributed
to before/during/after the action it falls inside.

Output JSONL records:
  {"kind":"action", index, name, key, ok, started_at, returned_at, elapsed, raw}
  {"kind":"sample", n, t, sample_finished_at, cg_scope, cg, ax, layouts,
   windows, tracked, action_index, phase}
  {"kind":"gap", seconds, prev_t, t, phase, action_index}

Usage: conc2.py <pid> <out.jsonl> <ghostty|finder> [hold-seconds]
"""
import json
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent

PID = int(sys.argv[1])
OUT = Path(sys.argv[2])
PLAN = sys.argv[3]
HOLD = float(sys.argv[4]) if len(sys.argv) > 4 else 0.9

PLANS = {
    "ghostty": [
        ("CmdOrCtrl+T", "add"),
        ("CmdOrCtrl+1", "goto1"),
        ("CmdOrCtrl+2", "goto2"),
        ("CmdOrCtrl+W", "close_selected"),
        ("CmdOrCtrl+T", "add2"),
        ("CmdOrCtrl+2", "goto2b"),
        ("CmdOrCtrl+W", "close_selected2"),
        ("CmdOrCtrl+T", "cycle_add1"),
        ("CmdOrCtrl+W", "cycle_close1"),
        ("CmdOrCtrl+T", "cycle_add2"),
        ("CmdOrCtrl+W", "cycle_close2"),
        ("CmdOrCtrl+T", "cycle_add3"),
        ("CmdOrCtrl+W", "cycle_close3"),
    ],
    "finder": [
        ("CmdOrCtrl+T", "add"),
        ("Control+Tab", "switch_next"),
        ("Control+Shift+Tab", "switch_prev"),
        ("CmdOrCtrl+T", "add2"),
        ("Control+Tab", "switch_next2"),
        ("CmdOrCtrl+W", "close_selected"),
        ("Control+Tab", "switch_next3"),
        ("CmdOrCtrl+W", "close_selected2"),
    ],
}

plan = PLANS[PLAN]

actions = []
action_log = OUT.with_suffix(".actions.jsonl")
if action_log.exists():
    action_log.unlink()

# worst case: 1s baseline + actions*(elapsed+hold) + 1s tail; be generous.
budget = 6 + len(plan) * (1.5 + HOLD)
sampler_out = OUT.with_suffix(".sampler.jsonl")
if sampler_out.exists():
    sampler_out.unlink()

print(f"starting sampler process for {budget:.0f}s", flush=True)
with open(sampler_out, "w") as sf:
    proc = subprocess.Popen([sys.executable, str(HERE / "sampler_proc.py"), str(PID), f"{budget}"],
                            stdout=sf, stderr=subprocess.PIPE, text=True)

    time.sleep(1.2)  # pre-action baseline cadence
    try:
        for key, name in plan:
            rec = {"index": len(actions), "name": name, "key": key,
                   "started_at": time.time()}
            actions.append(rec)
            r = subprocess.run(["orca", "computer", "hotkey", "--app", f"pid:{PID}",
                                "--key", key, "--json", "--no-screenshot"],
                               capture_output=True, text=True, timeout=30)
            rec["returned_at"] = time.time()
            rec["elapsed"] = rec["returned_at"] - rec["started_at"]
            rec["ok"] = '"ok": true' in r.stdout
            rec["raw"] = r.stdout[:300]
            with open(action_log, "a") as f:
                f.write(json.dumps({"kind": "action", **rec}, ensure_ascii=False) + "\n")
            print(f"  action[{rec['index']}] {name:18} {key:22} "
                  f"{'OK' if rec['ok'] else 'FAIL'} ({rec['elapsed']:.3f}s)", flush=True)
            time.sleep(HOLD)
    finally:
        time.sleep(1.5)
        proc.terminate()
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()
        err = proc.stderr.read()
        if err.strip():
            print("sampler stderr:", err[:500], flush=True)

# ---- merge: attribute each sample to the action it falls inside ----
samples, gaps = [], []
for line in sampler_out.read_text().splitlines():
    if not line.strip():
        continue
    r = json.loads(line)
    (gaps if r["kind"] == "gap" else samples).append(r)


def phase_of(t):
    """before / during / after the most recent action at time t."""
    for rec in actions:
        if t < rec["started_at"]:
            return rec["index"], "before"
        if t <= rec["returned_at"]:
            return rec["index"], "during"
    if actions:
        return actions[-1]["index"], "after"
    return -1, "before"


with open(OUT, "w") as f:
    for s in samples:
        idx, ph = phase_of(s["t"])
        s["action_index"], s["phase"] = idx, ph
        f.write(json.dumps(s, ensure_ascii=False) + "\n")
    for g in gaps:
        idx, ph = phase_of(g["t"])
        g["action_index"], g["phase"] = idx, ph
        f.write(json.dumps(g, ensure_ascii=False) + "\n")

print(f"samples {len(samples)}, gaps {len(gaps)}, actions {len(actions)}", flush=True)
