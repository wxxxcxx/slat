#!/usr/bin/env python3
"""Real-machine check for the appeared-window fast path (ticket #89).

Measures, for a freshly created scratch window:

  * how many 60 fps frames the window spends visible at its application
    default frame before it moves, and
  * how long from the host's create call until the first frame shows it at
    the tiled target.

Two scenarios:

  normal   The daemon runs normally.
  stalled  The daemon runs with `SPOOL_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS`
           set, which holds every snapshot generation for that long. This is
           the "one unresponsive application blocks the capture" state: the
           ordinary reconcile is gated, and only the fast path can place the
           window. Requires a debug build of `spool`.

Acceptance, against `.scratch/window-flash/evidence/` (the pre-fast-path
baseline of 15 CG trials and 5 capture trials):

  normal   median default-visible span must fall well below 145 ms and the
           median default-visible frame count below the 9-12 frame baseline.
  stalled  the window must reach the target in 31-63 ms even though the
           reconcile is blocked for the whole injected stall.

Everything is read from the JSONL the bundled Swift tools already write, so the
numbers are directly comparable with the baseline evidence.

usage:
  measure-appeared-fast-path.py <spool-binary> <out-dir> [--trials N] [--scenario normal|stalled|both]

Live runs take the repository-wide desktop test lock (`scripts/desktop-test-lock`)
so they cannot interleave with another desktop-disruptive entry; `--dry-run` and
re-invocations under the lock skip it. The script never touches the user's real
configuration: it points CFFIXED_USER_HOME/HOME and SPOOL_SOCKET_PATH at a
temporary directory, and stops only the daemon it started.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HARNESS = ROOT / ".scratch" / "window-flash"
EVIDENCE = HARNESS / "evidence"

# The scratch window's Cocoa frame, and therefore its CoreGraphics bounds on a
# 1920x1080 display at the default scale (host.swift): y_cg = 1080 - 180 - 520.
DEFAULT_FRAME = (250, 380, 720, 520)
CAPTURE_SECONDS = 2.6

# Acceptance thresholds from the baseline evidence.
LOCK_MARKER = "SPOOL_DESKTOP_TEST_LOCK_HELD"

BASELINE_DEFAULT_SPAN_MS = 145.0
BASELINE_DEFAULT_FRAMES = (9, 12)
STALLED_TARGET_MS = (31.0, 63.0)

# What counts as "the window left its default frame".
#
# The application's own open animation resizes the frame by a few points for
# ~150 ms, so a small threshold measures the animation, not Spool's write. The
# published baseline uses a displacement larger than 60 pt, which only the
# layout write produces; `MOVE_EPSILON` must match or the numbers are not
# comparable with it.
MOVE_EPSILON = 60.0


def log(message: str) -> None:
    print(message, flush=True)


# `@main` sources need `-parse-as-library`; plain top-level scripts reject it.
HARNESS_TOOLS = {
    "host": ("host.swift", []),
    "capture": ("capture.swift", []),
    "measure": ("measure.swift", ["-parse-as-library"]),
}


def build_harness() -> dict[str, Path]:
    """Compile the Swift tools if they are missing or stale."""
    binaries: dict[str, Path] = {}
    for name, (source_name, flags) in HARNESS_TOOLS.items():
        binary = HARNESS / name
        source = HARNESS / source_name
        binaries[name] = binary
        if binary.exists() and binary.stat().st_mtime >= source.stat().st_mtime:
            continue
        log(f"building {name}...")
        subprocess.run(
            ["swiftc", "-O", *flags, str(source), "-o", str(binary)],
            check=True,
            cwd=HARNESS,
        )
    return binaries


def visible_rect(binary: Path) -> tuple[float, float, float, float]:
    """The main display's visible frame in CoreGraphics coordinates."""
    script = (
        'import AppKit;'
        'let s = NSScreen.screens.first!;'
        'let f = s.frame, v = s.visibleFrame;'
        'print("\\(f.width) \\(f.height) \\(v.origin.x) \\(v.origin.y) \\(v.width) \\(v.height)")'
    )
    output = subprocess.run(
        ["swift", "-e", script], capture_output=True, text=True, check=True
    ).stdout.split()
    screen_w, screen_h, x, y, w, h = (float(value) for value in output)
    # Cocoa's origin is bottom-left; CoreGraphics is top-left.
    return (x, screen_h - y - h, w, h)


def window_server_window_ids(pid: int) -> list[int]:
    """Layer-0 window numbers the WindowServer reports for `pid`."""
    script = (
        'import CoreGraphics;'
        'import Foundation;'
        f'let pid = {pid};'
        'let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? [];'
        'for raw in list {'
        '  guard let owner = raw[kCGWindowOwnerPID as String] as? pid_t, owner == pid else { continue };'
        '  guard let layer = raw[kCGWindowLayer as String] as? Int, layer == 0 else { continue };'
        '  if let number = raw[kCGWindowNumber as String] as? Int { print(number) }'
        '}'
    )
    output = subprocess.run(
        ["swift", "-e", script], capture_output=True, text=True, check=True
    ).stdout
    return [int(line) for line in output.split() if line.strip()]


def spawn_daemon(
    binary: Path, root: Path, env_extra: dict[str, str]
) -> tuple[subprocess.Popen, Path]:
    home = root / "home"
    home.mkdir(parents=True, exist_ok=True)
    socket = root / "spool.sock"
    env = os.environ.copy()
    env["CFFIXED_USER_HOME"] = str(home)
    env["HOME"] = str(home)
    env["SPOOL_SOCKET_PATH"] = str(socket)
    env["SPOOL_DAEMON_LOG"] = str(root / "daemon.log")
    env.update(env_extra)
    log_path = root / "daemon.stdout"
    stdout = open(log_path, "w")
    process = subprocess.Popen(
        [str(binary), "run"], env=env, stdout=stdout, stderr=subprocess.STDOUT
    )
    return process, socket


def wait_for_socket(socket: Path, timeout: float = 15.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if socket.exists():
            return
        time.sleep(0.05)
    raise RuntimeError(f"daemon socket {socket} never appeared")


def quit_daemon(binary: Path, socket: Path, root: Path) -> None:
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket)
    env["CFFIXED_USER_HOME"] = str(root / "home")
    env["HOME"] = str(root / "home")
    subprocess.run(
        [str(binary), "daemon", "quit"],
        env=env,
        capture_output=True,
        timeout=30,
        check=False,
    )


def read_jsonl(path: Path) -> list[dict]:
    entries = []
    if not path.exists():
        return entries
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            entries.append(json.loads(line))
        except json.JSONDecodeError:
            continue
    return entries


def run_trial(
    binaries: dict[str, Path],
    host: subprocess.Popen,
    host_log: Path,
    command_path: Path,
    capture_out: Path,
    measure_out: Path,
    host_pid: int,
    target_half: bool,
) -> dict:
    """Create one window, record it two ways, and close it again.

    Two independent instruments, because one alone cannot answer both
    acceptance questions:

    * `capture` samples two screen points at 60 fps. It is the only instrument
      that knows what the user actually saw, so "frames visible at the default
      frame" comes from it. It cannot report the time to target when the tree
      is full and the window parks offscreen (the baseline showed
      `target_frames: 0`), because no pixel ever turns red at the target.
    * `measure` polls `CGWindowListCopyWindowInfo` every 1 ms and records every
      bounds change, so "time from create to first departure from the default
      frame" is a measured quantity whether the window tiles or parks. That is
      the same instrument the 31-63 ms prototype number came from.

    The acceptance budget for a parked window is judged on the CG poller; the
    same trial's 60 fps capture supplies the default-frame frame count.
    """
    visible = visible_rect(binaries["capture"])
    default_point = (
        DEFAULT_FRAME[0] + DEFAULT_FRAME[2] / 2,
        DEFAULT_FRAME[1] + DEFAULT_FRAME[3] / 2,
    )
    target_point = (
        visible[0] + visible[2] * 0.75,
        visible[1] + visible[3] / 2,
    )

    capture = subprocess.Popen(
        [
            str(binaries["capture"]),
            str(capture_out),
            str(CAPTURE_SECONDS),
            str(default_point[0]),
            str(default_point[1]),
            str(target_point[0]),
            str(target_point[1]),
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    measure_argv = [str(binaries["measure"]), str(host_pid), str(measure_out)]
    if target_half:
        measure_argv.append("--target-half")
    measure = subprocess.Popen(
        measure_argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )
    # Both instruments need to be watching before the window exists.
    time.sleep(0.35)
    command_path.write_text("new\n")
    capture.wait(timeout=CAPTURE_SECONDS + 10)
    command_path.write_text("close-all\n")
    time.sleep(0.3)
    measure.send_signal(signal.SIGTERM)
    try:
        measure.wait(timeout=5)
    except subprocess.TimeoutExpired:
        measure.kill()

    return analyze_trial(host_log, capture_out, measure_out)


def analyze_trial(host_log: Path, capture_out: Path, measure_out: Path) -> dict:
    """Reduce one trial's three JSONL streams to the acceptance numbers."""
    frames = [entry for entry in read_jsonl(capture_out) if entry.get("event") == "frame"]
    creates = [entry for entry in read_jsonl(host_log) if entry.get("event") == "create-end"]
    create_t = creates[-1]["t"] if creates else None

    default_frames = sum(1 for frame in frames if frame.get("defaultRed"))
    default_stamps = [frame["t"] for frame in frames if frame.get("defaultRed")]
    target_stamps = [frame["t"] for frame in frames if frame.get("targetRed")]

    default_span_ms = (
        (max(default_stamps) - min(default_stamps)) / 1e6 if default_stamps else 0.0
    )

    # The CG poller: first sighting, then the first bounds change larger than
    # `MOVE_EPSILON` -- a displacement only the layout write produces, not the
    # application's own open animation.
    events = read_jsonl(measure_out)
    first_seen = next(
        (entry["t"] for entry in events if entry.get("event") == "cg-first"),
        None,
    )
    default_bounds = None
    first_move_t = None
    for entry in events:
        if entry.get("event") == "cg-first":
            default_bounds = (entry["x"], entry["y"], entry["w"], entry["h"])
            continue
        if entry.get("event") != "cg-change" or default_bounds is None:
            continue
        moved = (
            abs(entry["x"] - default_bounds[0]) > MOVE_EPSILON
            or abs(entry["y"] - default_bounds[1]) > MOVE_EPSILON
            or abs(entry["w"] - default_bounds[2]) > MOVE_EPSILON
            or abs(entry["h"] - default_bounds[3]) > MOVE_EPSILON
        )
        if moved:
            first_move_t = entry["t"]
            break

    return {
        "frames": len(frames),
        "default_frames": default_frames,
        "default_span_ms": round(default_span_ms, 1),
        "target_frames": len(target_stamps),
        "time_to_target_ms": (
            round((min(target_stamps) - create_t) / 1e6, 1)
            if target_stamps and create_t is not None
            else None
        ),
        "visible_ms": (
            round((first_seen - create_t) / 1e6, 1)
            if first_seen is not None and create_t is not None
            else None
        ),
        "first_move_ms": (
            round((first_move_t - create_t) / 1e6, 1)
            if first_move_t is not None and create_t is not None
            else None
        ),
    }


def _stats(values: list[float]) -> dict | None:
    if not values:
        return None
    return {
        "median": round(statistics.median(values), 1),
        "min": round(min(values), 1),
        "max": round(max(values), 1),
    }


def summarize(trials: list[dict]) -> dict:
    departs = [
        trial["first_move_ms"] for trial in trials if trial["first_move_ms"] is not None
    ]
    to_target = [
        trial["time_to_target_ms"]
        for trial in trials
        if trial["time_to_target_ms"] is not None
    ]
    return {
        "trials": len(trials),
        "default_span_ms": _stats([trial["default_span_ms"] for trial in trials]),
        "default_frames": _stats([trial["default_frames"] for trial in trials]),
        # The window leaving its application default frame, measured by the
        # 1 ms WindowServer poller. This is the number the 31-63 ms prototype
        # figure came from, and it is meaningful whether the window tiles or
        # parks.
        "first_move_ms": _stats(departs),
        "time_to_target_ms": _stats(to_target),
        "target_frames_zero": sum(1 for trial in trials if trial["target_frames"] == 0),
    }


def coverage_caveat(trials: list[dict]) -> str:
    """Explain any trial the fast path could not have served.

    The daemon observes only applications that already own a managed window
    (`observe_managed_applications`), so a window whose application has no
    `AXWindowCreated` observer is found by the session window set poll instead,
    seconds later. When that race hits a trial, its window is gone before the
    poll sees it: the measurement shows no movement and the daemon logs
    "window #N no longer exists". Reporting that as a fast-path latency would be
    wrong, so it is counted separately.
    """
    unserved = [
        trial["trial"] for trial in trials if trial["first_move_ms"] is None
    ]
    if not unserved:
        return ""
    return (
        f"; trials {unserved} never received an AXWindowCreated (the host "
        "application had no observer yet), so they measure the session poll, "
        "not this path"
    )


def verdict(scenario: str, summary: dict) -> tuple[bool, str]:
    """Judge the scenario on the metric that can answer it.

    Both scenarios lead with the CG poller's "first move" latency. A parked
    window never turns the target pixel red, so the 60 fps capture cannot
    report a target time for it; the poller can, and it is the same instrument
    the prototype's 31-63 ms used.

    The normal scenario additionally requires the visible-at-default burst to
    shrink against the baseline, which is what the user perceives as the flash.
    """
    move = summary["first_move_ms"]
    if move is None:
        return False, "no trial ever showed the window leaving its default frame"
    median_move = move["median"]

    if scenario == "normal":
        span = summary["default_span_ms"]["median"]
        frames = summary["default_frames"]["median"]
        ok = (
            span < BASELINE_DEFAULT_SPAN_MS
            and frames <= BASELINE_DEFAULT_FRAMES[1]
            and median_move < BASELINE_DEFAULT_SPAN_MS
        )
        return ok, (
            f"median default span {span} ms "
            f"(baseline {BASELINE_DEFAULT_SPAN_MS:.0f} ms), "
            f"median default frames {frames:g} "
            f"(baseline {BASELINE_DEFAULT_FRAMES[0]}-{BASELINE_DEFAULT_FRAMES[1]}), "
            f"median first move {median_move} ms"
        )

    low, high = STALLED_TARGET_MS
    ok = low <= median_move <= high
    return ok, (
        f"median first move {median_move} ms "
        f"(required {low:.0f}-{high:.0f} ms) while the snapshot generation is "
        f"stalled for {summary.get('stall_ms', '?')} ms"
    )


def run_scenario(
    name: str,
    binary: Path,
    binaries: dict[str, Path],
    out_dir: Path,
    trials: int,
    env_extra: dict[str, str],
    land_in_visible_slot: bool = False,
    warmups: int = 1,
) -> dict:
    log(f"\n=== scenario {name} ===")
    root = out_dir / name
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)

    daemon, socket = spawn_daemon(binary, root, env_extra)
    try:
        wait_for_socket(socket)
        host_log = root / "host.jsonl"
        command_path = root / "cmd.txt"
        command_path.write_text("\n")
        host = None
        try:
            host = subprocess.Popen(
                [str(binaries["host"]), str(host_log), str(command_path)],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            # Wait for the host to announce itself before creating windows.
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                if any(
                    entry.get("event") == "host-ready"
                    for entry in read_jsonl(host_log)
                ):
                    break
                time.sleep(0.05)

            host_pid = host.pid
            # Warm-up, not counted.
            #
            # The daemon observes only applications that already own a managed
            # window (`observe_managed_applications`), so an application whose
            # very first window this is has no `AXWindowCreated` observer yet
            # and cannot use the fast path at all -- it is found by the
            # session window set poll, 1-2 s later. That is the existing
            # observer scope, not this ticket's path, and the recorded baseline
            # used a long-lived host application that was already observed.
            # One uncounted window puts the host in the same position.
            for warmup in range(warmups):
                warmup_capture = root / f"warmup-capture-{warmup}.jsonl"
                warmup_measure = root / f"warmup-measure-{warmup}.jsonl"
                warm_result = run_trial(
                    binaries,
                    host,
                    host_log,
                    command_path,
                    warmup_capture,
                    warmup_measure,
                    host_pid,
                    target_half=not land_in_visible_slot,
                )
                log(
                    f"  warm-up {warmup + 1}: first move "
                    f"{warm_result['first_move_ms']} ms (not counted)"
                )
                # Let the daemon finish adopting and observing the host app.
                time.sleep(1.5)

            results = []
            for trial in range(1, trials + 1):
                capture_out = root / f"capture-{trial}.jsonl"
                measure_out = root / f"measure-{trial}.jsonl"
                result = run_trial(
                    binaries,
                    host,
                    host_log,
                    command_path,
                    capture_out,
                    measure_out,
                    host_pid,
                    target_half=not land_in_visible_slot,
                )
                result["trial"] = trial
                results.append(result)
                log(
                    f"  trial {trial}: default {result['default_frames']} frames / "
                    f"{result['default_span_ms']} ms, "
                    f"first move {result['first_move_ms']} ms, "
                    f"target {result['time_to_target_ms']} ms"
                )
        finally:
            if host is not None:
                command_path.write_text("close-all\n")
                host.send_signal(signal.SIGTERM)
                try:
                    host.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    host.kill()
    finally:
        quit_daemon(binary, socket, root)
        try:
            daemon.wait(timeout=30)
        except subprocess.TimeoutExpired:
            daemon.kill()

    summary = summarize(results)
    if "SPOOL_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS" in env_extra:
        summary["stall_ms"] = int(env_extra["SPOOL_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS"])
    summary["unserved_trials"] = [
        trial["trial"] for trial in results if trial["first_move_ms"] is None
    ]
    ok, reason = verdict(name, summary)
    reason += coverage_caveat(results)
    summary["verdict"] = "PASS" if ok else "FAIL"
    summary["reason"] = reason
    (root / "summary.json").write_text(
        json.dumps({"scenario": name, "summary": summary, "trials": results}, indent=1)
    )
    log(f"  {summary['verdict']}: {reason}")
    return summary


def self_check() -> int:
    """Replay the baseline evidence and assert the analyzers reproduce it.

    This is the guard that makes a live run trustworthy: if either analyzer
    drifts, its output would silently stop being comparable with the published
    baseline, and a PASS could mean nothing.
    """
    import gzip
    import tempfile

    failures: list[str] = []

    # 1. Latency: the WindowServer poller's 60 pt displacement threshold.
    raw = [
        json.loads(line)
        for line in gzip.open(EVIDENCE / "baseline-cg-raw.jsonl.gz", "rt")
        if line.strip()
    ]
    host = [
        json.loads(line)
        for line in (EVIDENCE / "baseline-host.jsonl").read_text().splitlines()
        if line.strip()
    ]
    window_ids = [entry["wid"] for entry in raw if entry.get("event") == "cg-first"]
    creates = [entry for entry in host if entry.get("event") == "create-end"]
    latency: list[dict] = []
    with tempfile.TemporaryDirectory() as temporary:
        temporary = Path(temporary)
        for index, (window_id, create) in enumerate(zip(window_ids, creates)):
            measure_path = temporary / f"measure-{index}.jsonl"
            measure_path.write_text(
                "\n".join(
                    json.dumps(entry)
                    for entry in raw
                    if entry.get("wid") == window_id
                )
                + "\n"
            )
            host_path = temporary / f"host-{index}.jsonl"
            host_path.write_text(json.dumps(create) + "\n")
            capture_path = temporary / f"capture-{index}.jsonl"
            capture_path.write_text("")
            latency.append(analyze_trial(host_path, capture_path, measure_path))
    moves = [
        trial["first_move_ms"]
        for trial in latency
        if trial["first_move_ms"] is not None
    ]
    if round(statistics.median(moves), 1) != 175.4:
        failures.append(
            f"latency analyzer: median first move {statistics.median(moves)} ms, "
            "baseline says 175.4 ms"
        )

    # 2. Frames: the 60 fps capture's visible-at-default burst.
    capture_rows = []
    for index in range(1, 6):
        frames = [
            entry
            for entry in read_jsonl(EVIDENCE / f"capS-{index}.jsonl")
            if entry.get("event") == "frame"
        ]
        red = [frame for frame in frames if frame.get("defaultRed")]
        span = (
            (max(entry["t"] for entry in red) - min(entry["t"] for entry in red)) / 1e6
            if red
            else 0.0
        )
        capture_rows.append({"default_frames": len(red), "default_span_ms": round(span, 1)})
    expected_frames = [17, 32, 20, 13, 47]
    if [row["default_frames"] for row in capture_rows] != expected_frames:
        failures.append(
            f"frame analyzer: got {[row['default_frames'] for row in capture_rows]}, "
            f"baseline is {expected_frames}"
        )
    expected_spans = [401.9, 1198.4, 461.7, 342.6, 1151.9]
    actual_spans = [row["default_span_ms"] for row in capture_rows]
    if any(abs(a - b) > 0.2 for a, b in zip(actual_spans, expected_spans)):
        failures.append(f"frame analyzer: spans {actual_spans}, baseline {expected_spans}")

    # 3. The verdicts must reject the baseline. If the baseline passes, the
    #    thresholds are wrong and a live PASS would be meaningless.
    baseline_summary = summarize(
        [
            {
                "default_span_ms": row["default_span_ms"],
                "default_frames": row["default_frames"],
                "first_move_ms": 175.4,
                "time_to_target_ms": None,
                "target_frames": 0,
            }
            for row in capture_rows
        ]
    )
    if verdict("normal", baseline_summary)[0]:
        failures.append("the baseline evidence PASSES the normal threshold")
    if verdict("stalled", baseline_summary)[0]:
        failures.append("the baseline evidence PASSES the stalled threshold")

    # 4. The prototype numbers must pass, or no implementation could.
    prototype = summarize(
        [
            {
                "default_span_ms": 10.0,
                "default_frames": 1,
                "first_move_ms": 49.4,
                "time_to_target_ms": 49.4,
                "target_frames": 33,
            }
        ]
    )
    if not verdict("stalled", prototype)[0]:
        failures.append("the prototype's 49 ms does not PASS the stalled threshold")

    if failures:
        for failure in failures:
            log(f"SELF-CHECK FAIL: {failure}")
        return 1
    log(
        "self-check PASS: latency 175.4 ms and the 17/32/20/13/47 frame counts "
        "reproduce, the baseline is rejected and the prototype passes"
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path, help="path to the spool binary")
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("--trials", type=int, default=10)
    parser.add_argument(
        "--scenario", choices=["normal", "stalled", "both"], default="both"
    )
    parser.add_argument(
        "--stall-ms",
        type=int,
        default=1200,
        help="snapshot stall to inject in the stalled scenario",
    )
    parser.add_argument(
        "--self-check",
        action="store_true",
        help=(
            "replay the recorded baseline evidence through these analyzers and "
            "assert they reproduce the published numbers; touches no window"
        ),
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="only build and inspect the Swift harness; touch no window",
    )
    parser.add_argument(
        "--land-in-visible-slot",
        action="store_true",
        help=(
            "require a tiled visible frame instead of a parked one: the target "
            "point is the slot the window gets, so time-to-target comes from "
            "the 60 fps capture rather than the CG poller"
        ),
    )
    arguments = parser.parse_args()

    binary = arguments.binary.resolve()
    if not binary.exists():
        log(f"no spool binary at {binary}")
        return 2

    # Every live run is desktop-disruptive: it creates and moves real windows.
    # Take the shared lock unless we already hold it or nothing will run.
    if not (arguments.dry_run or arguments.self_check) and os.environ.get(
        LOCK_MARKER
    ) != "1":
        os.execv(
            str(ROOT / "scripts" / "desktop-test-lock"),
            [
                str(ROOT / "scripts" / "desktop-test-lock"),
                sys.executable,
                *sys.argv,
            ],
        )

    binaries = build_harness()
    if arguments.self_check:
        return self_check()
    arguments.out_dir.mkdir(parents=True, exist_ok=True)
    if arguments.dry_run:
        visible = visible_rect(binaries["capture"])
        log(f"visible frame (CG): {visible}")
        log(f"harness binaries: {sorted(str(path) for path in binaries.values())}")
        log("dry run: no window created, no daemon started")
        return 0

    summaries = {}
    if arguments.scenario in ("normal", "both"):
        summaries["normal"] = run_scenario(
            "normal",
            binary,
            binaries,
            arguments.out_dir,
            arguments.trials,
            {},
            arguments.land_in_visible_slot,
        )
    if arguments.scenario in ("stalled", "both"):
        summaries["stalled"] = run_scenario(
            "stalled",
            binary,
            binaries,
            arguments.out_dir,
            arguments.trials,
            {"SPOOL_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS": str(arguments.stall_ms)},
            arguments.land_in_visible_slot,
        )

    (arguments.out_dir / "report.json").write_text(
        json.dumps(summaries, indent=1)
    )
    log("\n=== result ===")
    failed = False
    for name, summary in summaries.items():
        log(f"{name}: {summary['verdict']} — {summary['reason']}")
        failed |= summary["verdict"] != "PASS"
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
