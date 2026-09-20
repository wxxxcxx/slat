#!/usr/bin/env python3
"""Standalone continuous sampler process.

Runs in its own OS process so nothing (GIL, action subprocesses) can starve it.
Writes one JSON record per line to stdout; the driver redirects it to a file.

Usage: sampler_proc.py <pid> <duration-seconds>
"""
import importlib.util
import json
import subprocess
import sys
import time
from pathlib import Path

REPO = Path("/Users/W/.orca/workspaces/spool/cowfish/docs/reviews/evidence/native-tabs-2026-09-20-handover")

spec = importlib.util.spec_from_file_location("repo_observe", REPO / "observe.py")
repo_observe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(repo_observe)

PID = int(sys.argv[1])
DURATION = float(sys.argv[2])
deadline = time.time() + DURATION

n = 0
prev_t = None
while time.time() < deadline:
    try:
        step = repo_observe.sample(f"s{n:04d}", PID, [])
    except Exception as e:
        print(json.dumps({"kind": "sample_error", "n": n, "error": str(e),
                          "t": time.time()}), flush=True)
        time.sleep(0.05)
        continue
    t = step["t"]
    step["kind"] = "sample"
    step["n"] = n
    print(json.dumps(step, ensure_ascii=False), flush=True)
    if prev_t is not None:
        print(json.dumps({"kind": "gap", "seconds": t - prev_t,
                          "prev_t": prev_t, "t": t}), flush=True)
    prev_t = t
    n += 1
