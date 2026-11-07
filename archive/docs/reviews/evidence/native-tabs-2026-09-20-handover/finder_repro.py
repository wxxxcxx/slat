#!/usr/bin/env python3
"""Minimal Finder selected-close repro.

Sequence (each step waits for settle, sampler runs concurrently in its own process):
  1. baseline (1 tab)
  2. Cmd+T                    -> 2 tabs, selected = new
  3. Ctrl+Shift+Tab           -> select the ORIGINAL tab
  4. Ctrl+Tab                 -> select the NEW tab
  5. Cmd+W (close selected)   -> the failing step
  6. settle

Prints a compact per-transition trace from the collected samples, so the service
log can be aligned to the same instants.

Usage: finder_repro.py <finder-pid> <out-prefix>
"""
import json
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PID = int(sys.argv[1])
PREFIX = Path(sys.argv[2])

BUDGET = 40.0
sampler_out = PREFIX.with_suffix(".sampler.jsonl")
if sampler_out.exists():
    sampler_out.unlink()

steps = [
    ("add", "CmdOrCtrl+T"),
    ("switch_prev", "Control+Shift+Tab"),
    ("switch_next", "Control+Tab"),
    ("close_selected", "CmdOrCtrl+W"),
]

records = []
with open(sampler_out, "w") as sf:
    proc = subprocess.Popen([sys.executable, str(HERE / "sampler_proc.py"), str(PID), f"{BUDGET}"],
                            stdout=sf, stderr=subprocess.PIPE, text=True)
    time.sleep(1.5)
    try:
        for name, key in steps:
            started = time.time()
            r = subprocess.run(["orca", "computer", "hotkey", "--app", f"pid:{PID}",
                                "--key", key, "--json", "--no-screenshot"],
                               capture_output=True, text=True, timeout=30)
            returned = time.time()
            ok = '"ok": true' in r.stdout
            rec = {"name": name, "key": key, "ok": ok, "started_at": started,
                   "returned_at": returned, "elapsed": returned - started,
                   "raw": r.stdout[:300]}
            records.append(rec)
            print(f"  {name:16} {key:20} {'OK' if ok else 'FAIL'} ({rec['elapsed']:.3f}s) "
                  f"[t={started:.3f}..{returned:.3f}]", flush=True)
            time.sleep(1.6)
    finally:
        time.sleep(2.0)
        proc.terminate()
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()

with open(PREFIX.with_suffix(".actions.jsonl"), "w") as f:
    for r in records:
        f.write(json.dumps(r, ensure_ascii=False) + "\n")

# ---- compact trace: only samples where anything fixture-relevant changed ----
samples = []
for line in sampler_out.read_text().splitlines():
    if not line.strip():
        continue
    d = json.loads(line)
    if d.get("kind") == "sample":
        samples.append(d)


def state(s):
    cols = tuple(sorted(
        (sid, c["id"], c["ordinal"],
         c["width"].get("Absolute") if isinstance(c["width"], dict) else c["width"],
         tuple((w["id"], w["available"]) for w in c["windows"]))
        for sid, cs in s["layouts"].items() for c in cs if c["id"] >= 13))
    tr = tuple(sorted((w["id"], w["available"]) for w in s["windows"]))
    return cols, tr


def phase(t):
    for r in records:
        if t < r["started_at"]:
            return f"before {r['name']}"
        if t <= r["returned_at"]:
            return f"DURING {r['name']}"
    return "after"


print("\n=== trace (transitions only) ===")
prev = None
for s in samples:
    st = state(s)
    if st != prev:
        cols, tr = st
        print(f"s{s['n']:04d} t={s['t']:.3f} {phase(s['t'])}")
        print(f"      tracked={tr}")
        print(f"      cols>=13={cols}")
        prev = st
print(f"\nsamples={len(samples)}")
