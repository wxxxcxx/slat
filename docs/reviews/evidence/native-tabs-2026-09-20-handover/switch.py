#!/usr/bin/env python3
"""Tab-switch and selected-tab-close sequence with dense sampling.

Sequence:
  1. add tab            (Cmd+T)                -> 2 tabs, selected = new
  2. switch to tab 1    (Cmd+1)                -> selected = original
  3. switch to tab 2    (Cmd+2)                -> selected = new
  4. close selected     (Cmd+W)                -> back to 1 tab (original)
  5. add tab again      (Cmd+T)                -> 2 tabs
  6. close selected     (Cmd+W)                -> 1 tab
Records every ~120 ms.
"""
import subprocess, sys, time
sys.path.insert(0, "/tmp/spool-native-tab-verify2")
from observe import sample, append, TMP  # noqa: E402

PID = int(sys.argv[1])
TAG = sys.argv[2]
OUT = TMP / "steps.jsonl"


def hotkey(key):
    r = subprocess.run(["orca", "computer", "hotkey", "--app", f"pid:{PID}",
                        "--key", key, "--json", "--no-screenshot"],
                       capture_output=True, text=True, timeout=30)
    if '"ok": true' not in r.stdout and '"ok":true' not in r.stdout:
        print(f"  !! hotkey {key} -> {r.stdout[:200]}", flush=True)


def burst(prefix, n=12, delay=0.12):
    for i in range(n):
        append(OUT, sample(f"{prefix}-{i:02d}", PID, []))
        time.sleep(delay)


def main():
    burst(f"{TAG}-pre", 3)
    for name, key in [("add", "CmdOrCtrl+T"),
                      ("goto1", "CmdOrCtrl+1"),
                      ("goto2", "CmdOrCtrl+2"),
                      ("closeselected", "CmdOrCtrl+W"),
                      ("add2", "CmdOrCtrl+T"),
                      ("closeselected2", "CmdOrCtrl+W")]:
        print(f"  action {name}: {key}", flush=True)
        hotkey(key)
        burst(f"{TAG}-{name}", 14)
        time.sleep(0.5)


if __name__ == "__main__":
    main()
