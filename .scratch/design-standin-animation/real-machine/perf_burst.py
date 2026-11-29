#!/usr/bin/env python3
"""Ticket 09 animation-specific performance artifact.

Runs the temporary production daemon under a repeated keyboard-swap workload
and records, per docs/agents/performance-profiling.md:

  * a samply profile of the Spool daemon (`.build/profiles/spool-t09.json.gz`),
  * daemon CPU during the burst,
  * WindowServer CPU during the burst and after the daemon is stopped
    (the required control baseline).

Engine-loop cadence, DirtyReason deltas and the full stopped-daemon baseline
screenshot stay with RM-PERF-003; this script adds the unified layer's own
transition workload profile. It re-execs under the shared desktop test lock.

Usage: perf_burst.py [--swaps 20] [--interval-ms 250]
"""

from __future__ import annotations

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import real_machine_acceptance as R  # noqa: E402

PROFILE = R.ROOT / ".build" / "profiles" / "spool-t09.json.gz"


def ps_cpu(pid: int) -> float | None:
    result = subprocess.run(["ps", "-p", str(pid), "-o", "%cpu="], capture_output=True, text=True)
    try:
        return float(result.stdout.strip())
    except ValueError:
        return None


def window_server_pid() -> int | None:
    result = subprocess.run(["ps", "-A", "-o", "pid=,comm="], capture_output=True, text=True)
    for line in result.stdout.splitlines():
        if "WindowServer" in line:
            return int(line.split()[0])
    return None


def main_locked(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--swaps", type=int, default=20)
    parser.add_argument("--interval-ms", type=int, default=250)
    args = parser.parse_args(argv)

    R.ensure_tools()
    session = R.session_state()
    if session.get("screenLocked"):
        print(json.dumps({"status": "environment-blocked", "reason": "screen locked", "session": session}, indent=2))
        return 3
    space = R.prepare_space()
    if not space.get("ok"):
        print(json.dumps({"status": "environment-blocked", "reason": space.get("reason")}, indent=2))
        return 3

    fixture = R.Fixture("perf-burst", R.DEFAULT_CONFIG)
    report: dict = {"schema": "spool-t09-perf-v1", "space": space, "swaps": args.swaps}
    try:
        fixture.start_helper()
        fixture.start_daemon()
        R.log(f"daemon pid {fixture.daemon.pid}")
        settled = fixture.wait_settled(len(fixture.window_ids))
        report["focusedWindowId"] = settled["focused"]
        # Warm up one transition so the profile is steady-state.
        fixture.rpc.call("layout", {"operation": "swap", "direction": "right"})
        time.sleep(0.8)

        ws_pid = window_server_pid()
        report["ids"] = {"daemon": fixture.daemon.pid, "windowServer": ws_pid}
        report["before"] = {"daemonCpu": ps_cpu(fixture.daemon.pid), "windowServerCpu": ps_cpu(ws_pid) if ws_pid else None}
        PROFILE.parent.mkdir(parents=True, exist_ok=True)
        sampler = subprocess.Popen(
            ["samply", "record", "-p", str(fixture.daemon.pid), "-s", "-n", "-o", str(PROFILE)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        time.sleep(2.0)
        cpu_samples = []
        failures = 0
        for _ in range(args.swaps):
            response = fixture.rpc.call("layout", {"operation": "swap", "direction": "right"}, timeout=5)
            if not (response.get("data") or {}).get("status"):
                failures += 1
            cpu_samples.append(ps_cpu(fixture.daemon.pid))
            time.sleep(args.interval_ms / 1000.0)
        report["during"] = {
            "daemonCpuSamples": cpu_samples,
            "daemonCpuMax": max((value for value in cpu_samples if value is not None), default=None),
            "windowServerCpu": ps_cpu(ws_pid) if ws_pid else None,
            "swapCommandFailures": failures,
        }
        sampler.send_signal(signal.SIGINT)
        try:
            _, stderr = sampler.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            sampler.kill()
            _, stderr = sampler.communicate()
        report["samply"] = {"exit": sampler.returncode, "profile": str(PROFILE), "size": PROFILE.stat().st_size if PROFILE.exists() else 0}
        if stderr.strip():
            report["samply"]["stderrTail"] = stderr.strip().splitlines()[-3:]
    finally:
        fixture.stop()
        time.sleep(1.0)
        ws_pid = window_server_pid()
        report["afterDaemonStopped"] = {"windowServerCpu": ps_cpu(ws_pid) if ws_pid else None}
        report["spaceRestore"] = R.restore_space(space.get("original"))
        R.EVIDENCE.mkdir(parents=True, exist_ok=True)
        (R.EVIDENCE / "perf.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    argv = sys.argv[1:]
    if os.environ.get(R.LOCK_MARKER) == "1":
        raise SystemExit(main_locked(argv))
    raise SystemExit(
        subprocess.run(
            [str(R.ROOT / "scripts" / "desktop-test-lock"), sys.executable, __file__, *argv]
        ).returncode
    )
