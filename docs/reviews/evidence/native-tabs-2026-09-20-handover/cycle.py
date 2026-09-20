#!/usr/bin/env python3
"""Rapid 1->2->1 driver with dense sampling around each action.

Usage: cycle.py <pid> <cycles> <tag-prefix>
Waits 120ms after each sequential sample (not a 120ms sampling period) for a settle window after each action, plus
pre-action samples. Writes to steps.jsonl via the same observation schema.
"""
import json, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from observe import sample, append, TMP  # noqa: E402

PID = int(sys.argv[1])
CYCLES = int(sys.argv[2])
TAG = sys.argv[3]
OUT = TMP / "steps.jsonl"


def hotkey(key):
    subprocess.run(["orca", "computer", "hotkey", "--app", f"pid:{PID}",
                    "--key", key, "--json", "--no-screenshot"],
                   capture_output=True, text=True, timeout=30)


def burst(prefix, n=14, delay=0.12):
    for i in range(n):
        append(OUT, sample(f"{prefix}-{i:02d}", PID, []))
        time.sleep(delay)


def main():
    burst(f"{TAG}-pre", 4)
    for c in range(1, CYCLES + 1):
        hotkey("CmdOrCtrl+T")
        burst(f"{TAG}-c{c}-add", 16)
        hotkey("CmdOrCtrl+W")
        burst(f"{TAG}-c{c}-close", 16)
        time.sleep(0.6)


if __name__ == "__main__":
    main()
