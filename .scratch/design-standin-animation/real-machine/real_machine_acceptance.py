#!/usr/bin/env python3
"""Ticket 09 real-machine acceptance driver: unified stand-in animation layer.

Every verdict is computed from a 60Hz CGWindowList stream (`sampler.swift`),
never from a human reading one field or one screenshot. The driver:

  1. prepares a canonical user Space (the probe utility, one switch),
  2. launches the probe's AppKit helper fixture (three tiled windows),
  3. starts a temporary production daemon on the current checkout
     (`SPOOL_SYSTEM_PROBE_WINDOW_IDS`, temp socket/config/log/HOME),
  4. runs one scenario (swap, retarget, profile switch, instant fallback,
     reconcile) while `sampler` records both the helper windows and every
     daemon-owned window,
  5. reduces the stream to the ticket's acceptance facts: monotonic approach,
     no >1-tick plateau, real window parked at a constant off-screen anchor,
     one-step landing (origin 1pt / size 2pt), retarget without a full retreat.

Usage:
  real_machine_acceptance.py --dry-run          # tools, lock, Space state only
  real_machine_acceptance.py --scenario all     # every scenario + summary
  real_machine_acceptance.py --scenario swap_once
  real_machine_acceptance.py --list

The script is desktop-disruptive: it re-execs itself under
`scripts/desktop-test-lock` unless the lock marker is already set. It never
touches the user's config: HOME/CFFIXED_USER_HOME, SPOOL_SOCKET_PATH,
SPOOL_CONFIG_PATH and the daemon log all live in a temp directory. It stops
only the daemon and helper it started, kills the helper by pid, and restores
the Space it switched away from.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BUILD = ROOT / ".build" / "rm-t09"
SPOOL = ROOT / ".build" / "system-probes" / "spool"
PROBE = ROOT / ".build" / "system-probes" / "spool-system-probe"
SAMPLER_SRC = Path(__file__).resolve().parent / "sampler.swift"
SAMPLER = BUILD / "sampler"
EVIDENCE = ROOT / ".scratch" / "design-standin-animation" / "real-machine" / "evidence"
LOCK_MARKER = "SPOOL_DESKTOP_TEST_LOCK_HELD"
DISPLAY_ID = "37D8832A-2D66-02CA-B9F7-8F30A301B230"
ORIGIN_TOL = 1.0
SIZE_TOL = 2.0
# A plateau is a run of identical stand-in bounds. At a 60Hz loop one frame is
# ~16.7ms; with sampling and WindowServer jitter two identical samples are
# normal. Longer than 50ms means the stand-in missed a tick — unless the run
# sits inside the easing tail: the timeline's last steps are integer-quantized,
# so the final visible step can dwell a few points short of the target while
# the real window performs the authoritative landing (two-phase semantics).
PLATEAU_TOL_MS = 50.0
TAIL_TOL = 8.0
REVERSAL_TOL = 1.0


def now_ms() -> int:
    return int(time.monotonic() * 1000)


def log(message: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {message}", flush=True)


# --------------------------------------------------------------------------
# small tools
# --------------------------------------------------------------------------


def ensure_tools() -> None:
    BUILD.mkdir(parents=True, exist_ok=True)
    if not SAMPLER.exists() or SAMPLER.stat().st_mtime < SAMPLER_SRC.stat().st_mtime:
        log("compiling sampler")
        subprocess.run(["swiftc", "-O", str(SAMPLER_SRC), "-o", str(SAMPLER)], check=True)
    axmove_src = Path(__file__).resolve().parent / "axmove.swift"
    axmove_bin = BUILD / "axmove"
    if not axmove_bin.exists() or axmove_bin.stat().st_mtime < axmove_src.stat().st_mtime:
        log("compiling axmove")
        subprocess.run(["swiftc", "-O", str(axmove_src), "-o", str(axmove_bin)], check=True)
    drag_src = Path(__file__).resolve().parent / "drag.swift"
    drag_bin = BUILD / "drag"
    if not drag_bin.exists() or drag_bin.stat().st_mtime < drag_src.stat().st_mtime:
        log("compiling drag")
        subprocess.run(["swiftc", "-O", str(drag_src), "-o", str(drag_bin)], check=True)
    session_src = BUILD / "session.swift"
    session_src.write_text(
        """import CoreGraphics
import Foundation
var out: [String: Any] = [:]
if let d = CGSessionCopyCurrentDictionary() as? [String: Any] {
  out["screenLocked"] = (d["CGSSessionScreenIsLocked"] as? Int ?? 0) != 0
  out["onConsole"] = (d["kCGSSessionOnConsoleKey"] as? Int ?? 0) != 0
  out["user"] = d["kCGSSessionUserNameKey"] as? String ?? ""
} else { out["screenLocked"] = true }
if let data = try? JSONSerialization.data(withJSONObject: out, options: [.sortedKeys]) {
  print(String(data: data, encoding: .utf8)!)
}
"""
    )
    session_bin = BUILD / "sessioncheck"
    if not session_bin.exists() or session_bin.stat().st_mtime < session_src.stat().st_mtime:
        subprocess.run(["swiftc", "-O", str(session_src), "-o", str(session_bin)], check=True)


def session_state() -> dict:
    result = subprocess.run([str(BUILD / "sessioncheck")], capture_output=True, text=True, timeout=20)
    try:
        return json.loads(result.stdout.strip().splitlines()[-1])
    except Exception:
        return {"screenLocked": True, "raw": result.stdout + result.stderr}


def probe_json(*args: str) -> dict:
    result = subprocess.run([str(PROBE), *args, "--json"], capture_output=True, text=True, timeout=30)
    for line in reversed(result.stdout.strip().splitlines()):
        try:
            return json.loads(line)
        except json.JSONDecodeError:
            continue
    return {"status": "FAILED", "stderr": result.stderr, "stdout": result.stdout}


def space_state() -> dict:
    return probe_json("--space-state").get("state") or {}


def canonical_user_space(state: dict) -> dict | None:
    for display in state.get("displays", []):
        if not display.get("active"):
            continue
        for space in display.get("spaces", []):
            if space.get("kind") == "user":
                return {"display": display["id"], "space": space["id"]}
    return None


def prepare_space() -> dict:
    """Switch to the canonical user Space; return the original Space to restore."""
    state = space_state()
    if not state.get("displays"):
        return {"ok": False, "reason": "Space topology is unreadable"}
    active = state.get("active_space")
    active_kind = state.get("active_kind")
    if active_kind == "user":
        return {"ok": True, "switched": False, "original": {"id": active, "kind": active_kind}}
    canonical = canonical_user_space(state)
    if canonical is None:
        return {"ok": False, "reason": "no user Space on the active display", "state": state}
    switch = probe_json(
        "--manual-switch-space",
        str(canonical["space"]),
        "--manual-space-display",
        canonical["display"],
    )
    after = space_state()
    if after.get("active_space") != canonical["space"]:
        return {
            "ok": False,
            "reason": f"Space switch to {canonical['space']} failed",
            "switch": switch,
            "after": after,
            "original": {"id": active, "kind": active_kind},
        }
    return {"ok": True, "switched": True, "original": {"id": active, "kind": active_kind}, "prepared": canonical}


def restore_space(original: dict | None) -> dict:
    if not original or original.get("id") is None:
        return {"restored": False, "reason": "no original Space"}
    state = space_state()
    if state.get("active_space") == original["id"]:
        return {"restored": True, "already": True}
    result = probe_json("--manual-switch-space", str(original["id"]), "--manual-space-display", DISPLAY_ID)
    after = space_state()
    return {
        "restored": after.get("active_space") == original["id"],
        "result": result.get("status"),
        "after": after.get("active_space"),
    }


# --------------------------------------------------------------------------
# IPC
# --------------------------------------------------------------------------


class Rpc:
    def __init__(self, path: Path):
        self.path = path

    def call(self, method: str, params: dict | None = None, timeout: float = 5.0) -> dict:
        request = {"id": f"rm-t09-{uuid.uuid4().hex[:8]}", "method": method}
        if params:
            request["params"] = params
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
            client.settimeout(timeout)
            client.connect(str(self.path))
            client.sendall(json.dumps(request).encode())
            data = b""
            while True:
                chunk = client.recv(65536)
                if not chunk:
                    break
                data += chunk
                try:
                    return json.loads(data)
                except json.JSONDecodeError:
                    continue
        return json.loads(data or b"{}")

    def wait_live(self, timeout: float = 8.0) -> None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.path.exists():
                try:
                    self.call("status", timeout=1.0)
                    return
                except OSError:
                    pass
            time.sleep(0.05)
        raise RuntimeError(f"daemon socket never became live: {self.path}")


def query_windows(
    pids: list[int], seconds: float = 0.12
) -> tuple[dict[int, tuple[float, float, float, float]], list[dict]]:
    """One short synchronous CGWindow sample; last frame per window + displays."""
    out = BUILD / "runs" / f"query-{os.getpid()}-{int(time.time() * 1000)}.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [str(SAMPLER), str(out), f"{seconds:.3f}", "10", ",".join(str(pid) for pid in pids)],
        capture_output=True,
        timeout=10,
    )
    frames: dict[int, tuple[float, float, float, float]] = {}
    displays: list[dict] = []
    for line in out.read_text().splitlines():
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            continue
        if entry.get("event") == "window":
            frames[entry["wid"]] = (entry["x"], entry["y"], entry["w"], entry["h"])
        elif entry.get("event") == "display":
            displays.append(entry)
    out.unlink(missing_ok=True)
    return frames, displays


def find_split_handle(
    daemon_pid: int,
    helper_pid: int,
    focused_wid: int,
    direction: int = 1,
) -> tuple[float, float] | None:
    """Center of the split-handle thumb touching the focused window's edge.

    Handles are 8pt-wide daemon overlay windows (`handle_thumb_thickness`), so
    the one on the focused window's leading/trailing edge is identified by its
    shape and by vertical overlap with the focused window.
    """
    frames, _ = query_windows([helper_pid], 0.14)
    focused = frames.get(focused_wid)
    if focused is None:
        return None
    fx, fy, fw, fh = focused
    candidates = []
    for wid, (x, y, w, h) in frames.items():
        if wid == focused_wid or w < 100:
            continue
        overlap_top = max(fy, y)
        overlap_bottom = min(fy + fh, y + h)
        if overlap_bottom - overlap_top < 20:
            continue
        if direction > 0:
            gap = x - (fx + fw)
            center_x = (fx + fw + x) / 2.0
        else:
            gap = fx - (x + w)
            center_x = (fx + x + w) / 2.0
        if abs(gap) > 60:
            continue
        center_y = (overlap_top + overlap_bottom) / 2.0
        candidates.append((abs(gap), (center_x, center_y)))
    return min(candidates)[1] if candidates else None


def standin_facts_from_log(path: Path) -> tuple[dict[int, int], set[int]]:
    """Stand-in mapping facts from the daemon's own diagnostics.

    Two generations of diagnostics:

    - The pre-#120 rect-rewrite diagnostic named both ids (`standinWindow` +
      `window`), giving a direct stand-in -> real-window map whenever a
      wrong-rect rewrite left evidence. #120 removed the rewrite, so this map
      is usually empty today.
    - The #120 exemption diagnostic (`stand-in rect convergence exempted
      during a layout transition`) names only the real window (`windows`): the
      timeline semantics — which real windows had their cover's rect owned by
      the transition timeline. It carries no stand-in window id, so per-cover
      ownership still needs a direction-consistent path fit; the exemption set
      only narrows the candidate owners.

    Returns (standin_map, exempted_real_windows).
    """
    mapping: dict[int, int] = {}
    exempted: set[int] = set()
    try:
        lines = path.read_text().splitlines()
    except OSError:
        return mapping, exempted
    for line in lines:
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            continue
        fields = entry.get("fields") or {}
        standin = fields.get("standinWindow")
        window = fields.get("window")
        if standin is not None and window is not None:
            try:
                mapping[int(standin)] = int(window)
            except (TypeError, ValueError):
                pass
            continue
        if entry.get("message") == "stand-in rect convergence exempted during a layout transition":
            raw = fields.get("windows")
            try:
                exempted.add(int(raw))
            except (TypeError, ValueError):
                pass
    return mapping, exempted


def _path_fit(
    frames: list[tuple[float, float, float, float]],
    pre: tuple[float, float, float, float],
    final: tuple[float, float, float, float],
) -> tuple[float, float]:
    """(avg max-axis distance to the pre->final segment, motion alignment).

    The alignment term disambiguates a swap: one cover travels pre_A->final_A,
    its twin pre_B->final_B, and both segments cross; a cover whose observed
    motion runs against the candidate segment (negative alignment) cannot be
    that segment's owner.
    """
    dx = [final[i] - pre[i] for i in range(4)]
    denom = sum(value * value for value in dx)
    if denom < 1e-6:
        return 1e9, 0.0
    dists = []
    for bounds in frames:
        t = sum((bounds[i] - pre[i]) * dx[i] for i in range(4)) / denom
        t = max(0.0, min(1.0, t))
        predicted = [pre[i] + t * dx[i] for i in range(4)]
        dists.append(max(abs(bounds[i] - predicted[i]) for i in range(4)))
    motion = [frames[-1][i] - frames[0][i] for i in range(4)]
    align = sum(motion[i] * dx[i] for i in range(4))
    return sum(dists) / len(dists), align


def window_ids_from_tree(tree: dict) -> list[int]:
    found: list[int] = []

    def visit(value):
        if isinstance(value, dict):
            wid = value.get("windowId")
            if isinstance(wid, str) and wid.isdigit():
                found.append(int(wid))
            for child in value.values():
                visit(child)
        elif isinstance(value, list):
            for child in value:
                visit(child)

    visit(tree.get("data") or {})
    return found


# --------------------------------------------------------------------------
# fixture
# --------------------------------------------------------------------------


@dataclass
class Fixture:
    label: str
    config: str
    root: Path = field(init=False)
    helper: subprocess.Popen | None = None
    helper_pid: int = 0
    daemon: subprocess.Popen | None = None
    socket: Path = field(init=False)
    window_ids: list[int] = field(default_factory=list)
    rpc: Rpc = field(init=False)

    def __post_init__(self) -> None:
        stamp = f"{int(time.time() * 1000)}-{uuid.uuid4().hex[:6]}"
        self.root = BUILD / "runs" / f"{self.label}-{stamp}"
        self.root.mkdir(parents=True)
        self.socket = Path(f"/tmp/spool-t09-{self.label}-{os.getpid()}-{stamp}.sock")
        self.rpc = Rpc(self.socket)

    # ---- helper ---------------------------------------------------------
    def start_helper(self) -> None:
        bundle = BUILD / "SpoolHelper.app"
        macos = bundle / "Contents" / "MacOS"
        if not (macos / "SpoolHelper").exists():
            macos.mkdir(parents=True)
            shutil.copy2(PROBE, macos / "SpoolHelper")
            (bundle / "Contents" / "Info.plist").write_text(
                """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>SpoolHelper</string>
<key>CFBundleIdentifier</key><string>com.example.spool.t09.helper</string>
<key>CFBundleName</key><string>SpoolHelper</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
"""
            )
        id_path = self.root / "window-id"
        ready_path = self.root / "ready"
        pid_path = self.root / "helper-pid"
        gate_path = self.root / "observation-gate"  # never created: windows stay where the daemon puts them
        result = subprocess.run(
            [
                "/usr/bin/open",
                "-n",
                str(bundle),
                "--args",
                "--window-helper",
                str(id_path),
                str(ready_path),
                str(pid_path),
                str(gate_path),
                "--slot-drag-fixture",
                "--split-fixture",
            ],
            capture_output=True,
            text=True,
            timeout=20,
        )
        if result.returncode != 0:
            raise RuntimeError(f"helper launch failed: {result.stderr}")
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if ready_path.exists() and id_path.exists() and pid_path.exists():
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("helper never wrote its window ids")
        self.window_ids = [int(line) for line in id_path.read_text().split() if line.strip().isdigit()]
        self.helper_pid = int(pid_path.read_text().strip())
        if len(self.window_ids) < 3:
            raise RuntimeError(f"helper created {len(self.window_ids)} windows, need 3")
        # Let the helper run its real window-fact sequence (move/resize/minimize/
        # hide/restore over ~3.1s) before the daemon starts, exactly like the
        # probe does after it opens the observation gate. Without this the
        # daemon's first capture can hold windows whose AX facts are not yet
        # established and fail them closed into Snapshot Proxies.
        gate_path.write_text("open\n")
        time.sleep(3.8)

    def kill_helper(self) -> None:
        try:
            os.kill(self.helper_pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        except AttributeError:
            pass
        # The AppKit helper is a copy of the probe; a SIGTERM leaves no daemon
        # but may leave the process in termination. Sweep the bundle path too.
        subprocess.run(
            ["pkill", "-f", "SpoolHelper.app/Contents/MacOS/SpoolHelper"],
            capture_output=True,
            text=True,
        )

    # ---- daemon ---------------------------------------------------------
    def start_daemon(self) -> None:
        home = self.root / "home"
        home.mkdir()
        (self.root / "config.toml").write_text(self.config)
        env = os.environ.copy()
        env.update(
            {
                "SPOOL_SOCKET_PATH": str(self.socket),
                "SPOOL_DAEMON_LOG": str(self.root / "daemon.log"),
                "SPOOL_CONFIG_PATH": str(self.root / "config.toml"),
                "SPOOL_SYSTEM_PROBE_WINDOW_IDS": ",".join(str(wid) for wid in self.window_ids),
                "HOME": str(home),
                "CFFIXED_USER_HOME": str(home),
            }
        )
        out = (self.root / "daemon.out").open("wb")
        self.daemon = subprocess.Popen(
            [str(SPOOL), "run"],
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        self.rpc.wait_live()
        log(f"daemon pid {self.daemon.pid} live on {self.socket}")

    def wait_settled(self, expect: int, timeout: float = 12.0) -> dict:
        deadline = time.monotonic() + timeout
        previous = None
        last = {}
        while time.monotonic() < deadline:
            tree = self.rpc.call("tree")
            ids = window_ids_from_tree(tree)
            snapshot = (tuple(ids), json.dumps(tree.get("data"), sort_keys=True))
            if len(ids) == expect and snapshot == previous:
                last = tree
                break
            previous = snapshot
            last = tree
            time.sleep(0.2)
        else:
            raise RuntimeError(f"chain never settled to {expect} windows: {json.dumps(last)[:600]}")
        status = self.rpc.call("status")
        focused = (status.get("data") or {}).get("focusedWindowID")
        # Responsiveness contract: three status RPCs under 75ms before measuring.
        latencies = []
        for _ in range(3):
            start = time.monotonic()
            self.rpc.call("status", timeout=2)
            latencies.append((time.monotonic() - start) * 1000)
        if max(latencies) > 75:
            raise RuntimeError(f"daemon not quiescent: status latencies {latencies}")
        return {"tree": last, "focused": focused, "statusLatencies": latencies}

    def wait_tiled_frames(self, timeout: float = 20.0) -> dict:
        """Wait until every helper window has its own stable tiled CG frame.

        `wait_settled` proves the daemon's tree converged; the real geometry
        writes land a beat later. A parked Snapshot Proxy also has a distinct
        CG frame, so a tiled frame must additionally sit mostly inside a
        display. Measuring before that would read the helper's application
        default or a park anchor as the transition start.
        """
        deadline = time.monotonic() + timeout
        previous = None
        last: dict[int, tuple[float, float, float, float]] = {}
        while time.monotonic() < deadline:
            last, displays = query_windows([self.daemon.pid, self.helper_pid], 0.16)
            rects = [tuple(round(value) for value in last[wid]) for wid in self.window_ids if wid in last]
            distinct = len(set(rects)) == len(self.window_ids) and all(
                width > 100 and height > 100 for _, _, width, height in rects
            )
            mostly_inside = bool(displays) and all(
                _visible_fraction((x, y, width, height), displays) > 0.9 for x, y, width, height in rects
            )
            if distinct and mostly_inside and previous == rects:
                time.sleep(0.25)
                return last
            previous = rects
            time.sleep(0.15)
        raise RuntimeError(f"helper windows never reached distinct tiled frames: {last}")

    def stop(self) -> None:
        if self.daemon and self.daemon.poll() is None:
            try:
                self.rpc.call("quit", timeout=3)
            except OSError:
                pass
            try:
                self.daemon.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.daemon.terminate()
                try:
                    self.daemon.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.daemon.kill()
        try:
            self.socket.unlink()
        except FileNotFoundError:
            pass
        self.kill_helper()


# --------------------------------------------------------------------------
# scenarios
# --------------------------------------------------------------------------


DEFAULT_CONFIG = "keys = []\n"
INSTANT_CONFIG = "keys = []\nlayoutTransitionAnimation = false\n"
WFA_OFF_CONFIG = "keys = []\nwindowFrameAnimation = false\n"


@dataclass
class Action:
    delay_ms: int
    method: str
    params: dict | None = None
    note: str = ""
    drag_dx: int = 0
    drag_hold_ms: int = 160
    # Dispatched from a thread at its delay from loop start instead of
    # blocking the sequential loop — used to land a layout command while a
    # blocking drag action owns the pointer.
    concurrent: bool = False


@dataclass
class Scenario:
    name: str
    config: str
    actions: list[Action]
    duration_ms: int = 1300
    expect_animated: bool = True
    expect_retarget: bool = False
    drift: bool = False
    space_interrupt: bool = False
    description: str = ""


def swap(direction: str) -> tuple[str, dict]:
    return ("layout", {"operation": "swap", "direction": direction})


def profile_set(slot: int, ratio: str) -> tuple[str, dict]:
    return ("layout", {"operation": "profileSet", "slot": str(slot), "ratio": ratio})


SCENARIOS: dict[str, Scenario] = {
    "swap_once": Scenario(
        "swap_once",
        DEFAULT_CONFIG,
        [Action(0, *swap("$swapDirection"), "keyboard-swap equivalent: layout swap $swapDirection")],
        description="focused window swaps with its right neighbour under default config",
    ),
    "swap_retarget": Scenario(
        "swap_retarget",
        DEFAULT_CONFIG,
        [
            Action(0, *swap("$swapDirection"), "first swap"),
            Action(80, *swap("$swapDirection"), "second swap retargets the running timeline"),
        ],
        duration_ms=1500,
        expect_retarget=True,
        description="two rapid swaps: no complete retreat to the first target",
    ),
    "profile_set": Scenario(
        "profile_set",
        DEFAULT_CONFIG,
        [Action(0, *profile_set(0, "0.42"), "Slot Profile ratio change")],
        duration_ms=1500,
        description="every changed window animates to the new profile",
    ),
    "insert": Scenario(
        "insert",
        DEFAULT_CONFIG,
        [Action(0, "layout", {"operation": "insert", "windowId": "$focused", "slot": "1"}, "insert entry")],
        duration_ms=1500,
        description="layout insert moves through the same transition layer",
    ),
    "ratio_grow": Scenario(
        "ratio_grow",
        DEFAULT_CONFIG,
        [Action(0, "layout", {"operation": "ratioGrow"}, "ratio shortcut equivalent")],
        duration_ms=1500,
        description="ratio shortcut grows the focused slot with a transition",
    ),
    "swap_window_frame_animation_off": Scenario(
        "swap_window_frame_animation_off",
        WFA_OFF_CONFIG,
        [Action(0, *swap("$swapDirection"), "windowFrameAnimation=false must not change tiled behavior")],
        description="the app-side animation switch does not alter tiled transitions",
    ),
    "instant_swap": Scenario(
        "instant_swap",
        INSTANT_CONFIG,
        [Action(0, *swap("$swapDirection"), "layoutTransitionAnimation=false")],
        duration_ms=900,
        expect_animated=False,
        description="animation off: the real window moves in one instant write",
    ),
    "instant_profile": Scenario(
        "instant_profile",
        INSTANT_CONFIG,
        [Action(0, *profile_set(0, "0.42"), "layoutTransitionAnimation=false")],
        duration_ms=900,
        expect_animated=False,
        description="animation off: profile switch is an instant write",
    ),
    "instant_insert": Scenario(
        "instant_insert",
        INSTANT_CONFIG,
        [Action(0, "layout", {"operation": "insert", "windowId": "$focused", "slot": "1"}, "insert with animation off")],
        duration_ms=900,
        expect_animated=False,
        description="animation off: insert is an instant write",
    ),
    "reconcile": Scenario(
        "reconcile",
        DEFAULT_CONFIG,
        [Action(0, "reconcile", None, "manual reconcile after external drift")],
        duration_ms=1500,
        drift=True,
        description="manual reconcile animates the corrected window back",
    ),
    "drag_takeover": Scenario(
        "drag_takeover",
        DEFAULT_CONFIG,
        [
            # The swap dispatches concurrently: the sequential loop would block
            # on its RPC until ~114ms, past the timeline's start (~50ms). The
            # drag then grabs the handle 60ms later — inside the 161ms
            # timeline, with the engine's tree already swapped over.
            Action(0, *swap("$swapDirection"), "transition starts", concurrent=True),
            Action(
                60,
                "drag",
                None,
                "grab the target-layout handle mid-transition",
                drag_dx=70,
            ),
        ],
        duration_ms=2200,
        description="a mid-transition handle drag takes over the running timeline 1:1 and lands once",
    ),
    "space_interrupt": Scenario(
        "space_interrupt",
        DEFAULT_CONFIG,
        [
            Action(0, *swap("$swapDirection"), "transition starts"),
            Action(60, "switchSpace", {"spaceId": "$otherSpace"}, "leave the Space mid-transition"),
            Action(750, "switchSpace", {"spaceId": "$currentSpace"}, "return to the managed Space"),
        ],
        duration_ms=2800,
        space_interrupt=True,
        description="a Space switch interrupts the transition; no residue and a correct landing remain",
    ),
}


# --------------------------------------------------------------------------
# run one scenario
# --------------------------------------------------------------------------


def run_scenario(scenario: Scenario, spaces: dict | None = None) -> dict:
    fixture = Fixture(scenario.name, scenario.config)
    result: dict = {"scenario": scenario.name, "description": scenario.description, "status": "FAILED"}
    try:
        log(f"[{scenario.name}] starting helper + daemon")
        fixture.start_helper()
        log(f"[{scenario.name}] helper windows {fixture.window_ids} pid {fixture.helper_pid}")
        fixture.start_daemon()
        settled = fixture.wait_settled(len(fixture.window_ids))
        result["focusedWindowId"] = settled["focused"]
        result["statusLatenciesMs"] = settled["statusLatencies"]
        result["chain"] = window_ids_from_tree(settled["tree"])
        result["daemonPid"] = fixture.daemon.pid
        result["helperPid"] = fixture.helper_pid
        # The built-in default Slot Profile gives slot 0 ~62% of the width; on
        # this display slots 1-2 would be narrower than the helper's 320pt
        # minimum, so the daemon would host them as Snapshot Proxies and the
        # fixture would never exercise three real tiled windows. Seed an
        # even-ish profile first (the same thing RM-INPUT-002 does).
        fixture.rpc.call("layout", {"operation": "profileSet", "slot": "0", "ratio": "0.34"})
        time.sleep(0.5)
        fixture.wait_tiled_frames()
        # Put the layout Focus Owner on the first chain slot so every scenario
        # has a deterministic directional neighbour. AX focus (status
        # focusedWindowID) and the layout Focus Owner can differ; layout
        # commands read the latter.
        focus_response = fixture.rpc.call("focus", {"direction": "first"})
        focused_value = (focus_response.get("data") or {}).get("focusedWindow")
        chain = result["chain"]
        focused = int(focused_value) if focused_value and str(focused_value).isdigit() else (chain[0] if chain else fixture.window_ids[0])
        time.sleep(0.2)
        fixture.wait_tiled_frames()
        focused_index = chain.index(focused) if focused in chain else 0
        swap_direction = "right" if focused_index < len(chain) - 1 else "left"
        result["layoutFocusedWindowId"] = focused
        result["swapDirection"] = swap_direction
        result["focusedIndex"] = focused_index
        drag_handle = None
        drag_action_index = next((index for index, action in enumerate(scenario.actions) if action.drag_dx), None)
        if drag_action_index is not None:
            drag_handle = find_split_handle(
                fixture.daemon.pid,
                fixture.helper_pid,
                focused,
                1 if swap_direction == "right" else -1,
            )
            result["dragHandlePlanned"] = list(drag_handle) if drag_handle else None
            # When a layout command precedes the drag, the transition relocates
            # the focused slot and the engine's mid-transition handle placement
            # reads the TARGET tree (begin_slot_drag_at uses
            # current_space_view), so the handle sits on the post-command
            # boundary for the whole timeline. Aim the drag there — the
            # neighbour's trailing edge — instead of the pre-command position,
            # which the boundary sweeps away from under a fixed click.
            if any(
                not action.drag_dx and not action.concurrent
                for action in scenario.actions[:drag_action_index]
            ) or any(action.concurrent for action in scenario.actions[:drag_action_index]):
                neighbour_index = focused_index + (1 if swap_direction == "right" else -1)
                if 0 <= neighbour_index < len(chain):
                    target_handle = find_split_handle(
                        fixture.daemon.pid,
                        fixture.helper_pid,
                        chain[neighbour_index],
                        1 if swap_direction == "right" else -1,
                    )
                    if target_handle is None:
                        # No window on the trailing side (the neighbour's slot
                        # ends at the display edge, e.g. stacked columns): the
                        # handle sits on the trailing-edge pixels at the
                        # display's edge (#123), vertically centered on the
                        # focused window's post-swap rect.
                        frames, displays = query_windows([fixture.helper_pid], 0.14)
                        neighbour_rect = frames.get(chain[neighbour_index])
                        display_right = max(
                            (display["x"] + display["w"] for display in displays), default=None
                        )
                        if neighbour_rect and display_right:
                            target_handle = (
                                display_right - 12.0,
                                neighbour_rect[1] + neighbour_rect[3] / 2.0,
                            )
                    if target_handle is not None:
                        drag_handle = target_handle
                        result["dragHandleTargetLayout"] = True

        if scenario.drift:
            drifted = focused
            drift = subprocess.run(
                [str(BUILD / "axmove"), str(drifted), "--offset", "-120", "0"],
                capture_output=True,
                text=True,
                timeout=15,
            )
            result["drift"] = {"window": drifted, "output": drift.stdout.strip()}
            if not drift.stdout.strip().startswith('{"ok":true'):
                raise RuntimeError(f"external drift write failed: {drift.stdout.strip()} {drift.stderr.strip()}")
            time.sleep(0.2)

        markers = [fixture.root / f"marker-{index}.cmd" for index in range(len(scenario.actions))]
        raw_path = fixture.root / "cg.jsonl"
        # Pre-launch the drag tool gated on a file when the scenario drags —
        # BEFORE the sampler, because the tool's startup (launch + dyld +
        # CoreGraphics + event-source init) takes ~800ms and must be finished
        # before the gate opens. The gate is written at the scheduled drag
        # moment; between gate and mouseDown only the 20ms settle remains.
        # Launching after the trigger pushed mouseDown ~830ms past it, after
        # the ~160ms transition had ended, so "drag during the animation" was
        # never constructed.
        drag_proc = None
        drag_log = fixture.root / "drag.jsonl"
        drag_gate = fixture.root / "drag-go.cmd"
        drag_action = next((action for action in scenario.actions if action.drag_dx), None)
        if drag_action is not None:
            if drag_handle is None:
                raise RuntimeError(
                    f"no split boundary was observable on the focused window's {swap_direction} edge"
                )
            drag_direction = 1 if swap_direction == "right" else -1
            drag_proc = subprocess.Popen(
                [
                    str(BUILD / "drag"),
                    f"{drag_handle[0]:.1f}",
                    f"{drag_handle[1]:.1f}",
                    f"{drag_handle[0] + drag_action.drag_dx * drag_direction:.1f}",
                    f"{drag_handle[1]:.1f}",
                    "6",
                    str(drag_action.drag_hold_ms),
                    str(drag_log),
                    "--wait-for",
                    str(drag_gate),
                ],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
        pids = ",".join(str(pid) for pid in [fixture.daemon.pid, fixture.helper_pid])
        sampler = subprocess.Popen(
            [
                str(SAMPLER),
                str(raw_path),
                f"{scenario.duration_ms / 1000.0 + 0.8:.3f}",
                "8",
                pids,
                ",".join(str(marker) for marker in markers),
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        time.sleep(0.35)
        rpc_log = []
        screenshots = []
        # Concurrent actions dispatch at their delay from loop start so a
        # layout command can land while a blocking drag action owns the
        # pointer; the sequential loop cannot express that ordering.
        concurrent_errors: list[str] = []
        threads = []

        def dispatch_concurrent(action: Action, marker: Path, index: int) -> None:
            try:
                if action.delay_ms:
                    time.sleep(action.delay_ms / 1000.0)
                marker.write_text("go\n")
                start = time.monotonic()
                params = action.params
                if params:
                    resolved = {}
                    for key, value in params.items():
                        if value == "$focused":
                            resolved[key] = str(focused)
                        elif value == "$swapDirection":
                            resolved[key] = swap_direction
                        elif value in ("$otherSpace", "$currentSpace") and spaces:
                            resolved[key] = str(spaces[value[1:-5]])
                        else:
                            resolved[key] = value
                    params = resolved
                response = fixture.rpc.call(action.method, params, timeout=5)
                latency_ms = (time.monotonic() - start) * 1000
                rpc_log.append(
                    {
                        "action": index,
                        "note": action.note,
                        "method": action.method,
                        "params": params,
                        "response": response.get("data") or response.get("error"),
                        "latencyMs": round(latency_ms, 1),
                    }
                )
            except Exception as error:  # noqa: BLE001 - failures must be visible
                concurrent_errors.append(f"action {index}: {type(error).__name__}: {error}")

        for index, (action, marker) in enumerate(zip(scenario.actions, markers)):
            if not action.concurrent:
                continue
            thread = threading.Thread(target=dispatch_concurrent, args=(action, marker, index))
            thread.start()
            threads.append(thread)
        for index, (action, marker) in enumerate(zip(scenario.actions, markers)):
            if action.concurrent:
                continue
            if action.delay_ms:
                time.sleep(action.delay_ms / 1000.0)
            marker.write_text("go\n")
            if action.drag_dx:
                if drag_proc is None:
                    raise RuntimeError("drag action but the drag tool was not pre-launched")
                start = time.monotonic()
                drag_gate.write_text("go\n")
                _, drag_stderr = drag_proc.communicate(timeout=15)
                latency_ms = (time.monotonic() - start) * 1000
                if drag_proc.returncode != 0:
                    raise RuntimeError(
                        f"drag tool failed rc={drag_proc.returncode}: {(drag_stderr or '').strip()}"
                    )
                result["dragLog"] = str(drag_log)
                result["dragHandle"] = list(drag_handle)
                rpc_log.append(
                    {
                        "action": index,
                        "note": action.note,
                        "method": "drag",
                        "handle": list(drag_handle),
                        "deltaX": action.drag_dx,
                        "latencyMs": round(latency_ms, 1),
                    }
                )
                continue
            start = time.monotonic()
            params = action.params
            if params:
                resolved = {}
                for key, value in params.items():
                    if value == "$focused":
                        resolved[key] = str(focused)
                    elif value == "$swapDirection":
                        resolved[key] = swap_direction
                    elif value in ("$otherSpace", "$currentSpace") and spaces:
                        resolved[key] = str(spaces[value[1:-5]])
                    else:
                        resolved[key] = value
                params = resolved
            response = fixture.rpc.call(action.method, params, timeout=5)
            latency_ms = (time.monotonic() - start) * 1000
            rpc_log.append(
                {
                    "action": index,
                    "note": action.note,
                    "method": action.method,
                    "params": params,
                    "response": response.get("data") or response.get("error"),
                    "latencyMs": round(latency_ms, 1),
                }
            )
            if index == 0 and not scenario.expect_retarget and drag_proc is None:
                # No mid-animation screenshot when a drag action is pending:
                # screencapture blocks for hundreds of ms and would push the
                # gated drag past the end of the transition.
                time.sleep(0.09)
                shot = fixture.root / "mid-animation.png"
                subprocess.run(["screencapture", "-x", str(shot)], capture_output=True, timeout=10)
                screenshots.append(str(shot))
        sampler.wait(timeout=scenario.duration_ms / 1000.0 + 10)
        for thread in threads:
            thread.join(timeout=10)
        if concurrent_errors:
            raise RuntimeError(f"concurrent action(s) failed: {concurrent_errors}")
        final_shot = fixture.root / "after-landing.png"
        subprocess.run(["screencapture", "-x", str(final_shot)], capture_output=True, timeout=10)
        screenshots.append(str(final_shot))
        result["screenshots"] = screenshots
        result["commands"] = rpc_log
        result["rawCg"] = str(raw_path)
        result["daemonLog"] = str(fixture.root / "daemon.log")

        log(f"[{scenario.name}] analysing")
        standin_map, exempted_windows = standin_facts_from_log(fixture.root / "daemon.log")
        analysis = analyze(
            raw_path,
            fixture.window_ids,
            fixture.daemon.pid,
            fixture.helper_pid,
            markers,
            expect_animated=scenario.expect_animated,
            expect_retarget=scenario.expect_retarget,
            focused_wid=result.get("layoutFocusedWindowId"),
            chain=result["chain"],
            drag_log=Path(result["dragLog"]) if result.get("dragLog") else None,
            space_interrupt=scenario.space_interrupt,
            standin_map=standin_map,
            exempted_windows=exempted_windows,
        )
        result["analysis"] = analysis
        result["status"] = "PASS" if analysis["verdict"] else "FAILED"
        result["violations"] = analysis["violations"]
    except Exception as error:  # noqa: BLE001 - every failure must be visible
        result["error"] = f"{type(error).__name__}: {error}"
        log(f"[{scenario.name}] ERROR {result['error']}")
    finally:
        fixture.stop()
        result["fixtureRoot"] = str(fixture.root)
    return result


# --------------------------------------------------------------------------
# analysis
# --------------------------------------------------------------------------


def _load(path: Path) -> tuple[list[dict], list[dict], dict[int, float]]:
    displays, windows, markers = [], [], {}
    for line in path.read_text().splitlines():
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            continue
        if entry.get("event") == "display":
            displays.append(entry)
        elif entry.get("event") == "window":
            windows.append(entry)
        elif entry.get("event") == "marker":
            markers[entry["index"]] = entry["t"]
    return displays, windows, markers


def _bounds(entry: dict) -> tuple[float, float, float, float]:
    return (entry["x"], entry["y"], entry["w"], entry["h"])


def _close(a: tuple[float, ...], b: tuple[float, ...], origin: float, size: float) -> bool:
    return (
        abs(a[0] - b[0]) <= origin
        and abs(a[1] - b[1]) <= origin
        and abs(a[2] - b[2]) <= size
        and abs(a[3] - b[3]) <= size
    )


def _visible_fraction(bounds: tuple[float, float, float, float], displays: list[dict]) -> float:
    x, y, width, height = bounds
    area = max(width * height, 1e-9)
    best = 0.0
    for display in displays:
        left = max(x, display["x"])
        top = max(y, display["y"])
        right = min(x + width, display["x"] + display["w"])
        bottom = min(y + height, display["y"] + display["h"])
        if right > left and bottom > top:
            best = max(best, (right - left) * (bottom - top) / area)
    return best


def _offscreen(bounds: tuple[float, float, float, float], displays: list[dict]) -> bool:
    # Spool parks a window just past the display's right edge (observed as
    # x = display_right - 1) and macOS clamps the off-screen y, leaving at most
    # a 1pt column visible. "Parked" therefore means either effectively
    # invisible by area (<1%) or anchored on the display's right edge.
    if _visible_fraction(bounds, displays) < 0.01:
        return True
    return any(bounds[0] >= display["x"] + display["w"] - 2.0 for display in displays)


def _frames(entries: list[dict]) -> list[tuple[int, tuple[float, float, float, float]]]:
    return sorted((entry["t"], _bounds(entry)) for entry in entries)


def _plateau_entry(
    start_t: int,
    end_t: int,
    bounds: tuple[float, float, float, float],
    target: tuple[float, float, float, float],
) -> dict:
    dist = max(abs(bounds[axis] - target[axis]) for axis in range(4))
    return {
        "startMs": start_t,
        "durationMs": (end_t - start_t) / 1e6,
        "rect": list(bounds),
        "distToTarget": round(dist, 1),
        "atTail": dist <= TAIL_TOL,
    }


def _trajectory_metrics(
    frames: list[tuple[int, tuple[float, float, float, float]]],
    target: tuple[float, float, float, float],
) -> dict:
    """Monotonic approach, plateau and step facts for one stand-in window."""
    if len(frames) < 2:
        return {"frames": len(frames), "monotonic": False, "reason": "fewer than two frames"}
    bounds_list = [bounds for _, bounds in frames]
    first_change = next(
        (index for index, bounds in enumerate(bounds_list) if bounds != bounds_list[0]), None
    )
    last_change = next(
        (
            index
            for index in range(len(bounds_list) - 1, -1, -1)
            if bounds_list[index] != bounds_list[-1]
        ),
        None,
    )
    if first_change is None or last_change is None:
        # Never-changed bounds: reached only for a matched one-step cover whose
        # visible rect is constant. Vacuously monotonic; the end facts decide.
        end = bounds_list[0]
        return {
            "frames": len(frames),
            "start": list(end),
            "end": list(end),
            "target": list(target),
            "startMs": frames[0][0],
            "endMs": frames[-1][0],
            "distinctRects": 1,
            "trajectory": "one-step",
            "axes": [],
            "reversalCount": 0,
            "regressionSteps": [],
            "maxRegression": 0.0,
            "plateaus": [],
            "maxPlateauMs": 0.0,
            "maxStallMs": 0.0,
            "maxStep": 0.0,
            "maxStepFraction": 0.0,
            "medianIntervalMs": None,
            "monotonic": True,
            "endsAtTarget": _close(end, target, ORIGIN_TOL, SIZE_TOL),
            "endWithinTail": max(abs(end[axis] - target[axis]) for axis in range(4)) <= TAIL_TOL,
            "endDelta": round(max(abs(end[axis] - target[axis]) for axis in range(4)), 1),
        }
    active = frames[first_change : last_change + 2]
    start_t, start = active[0]
    end_t, end = active[-1]
    axes = []
    for axis, name in enumerate(("x", "y", "w", "h")):
        total = target[axis] - start[axis]
        if abs(total) < 2.0:
            continue
        sign = 1 if total > 0 else -1
        reversals = []
        previous = start[axis]
        for stamp, bounds in active[1:]:
            delta = bounds[axis] - previous
            if delta * sign < -REVERSAL_TOL:
                reversals.append({"t": stamp, "from": previous, "to": bounds[axis]})
            previous = bounds[axis]
        axes.append({"axis": name, "start": start[axis], "target": target[axis], "reversals": reversals})

    # Plateau: identical bounds for longer than one tick (plus jitter), inside
    # the moving interval only. The dwell before the first change and after the
    # last change is not a stall. A run inside the easing tail (within
    # TAIL_TOL of the target) is the integer-quantized last step, not a stall.
    plateau_runs = []
    run_start, run_end, run_bounds = active[0][0], active[0][0], active[0][1]
    for stamp, bounds in active[1:]:
        if bounds == run_bounds:
            run_end = stamp
            continue
        if run_end - run_start > PLATEAU_TOL_MS * 1_000_000:
            plateau_runs.append(_plateau_entry(run_start, run_end, run_bounds, target))
        run_start, run_end, run_bounds = stamp, stamp, bounds
    if run_end - run_start > PLATEAU_TOL_MS * 1_000_000:
        plateau_runs.append(_plateau_entry(run_start, run_end, run_bounds, target))

    steps = [
        max(abs(bounds[axis] - previous[axis]) for axis in range(4))
        for (_, previous), (_, bounds) in zip(active, active[1:])
    ]
    intervals = [(b[0] - a[0]) / 1e6 for a, b in zip(active, active[1:]) if b[0] > a[0]]
    total_move = max(max(abs(end[i] - start[i]) for i in range(4)), 1e-9)

    def distance(bounds):
        return max(abs(bounds[axis] - target[axis]) for axis in range(4))

    regressions = [
        {
            "t": stamp,
            "from": list(previous),
            "to": list(bounds),
            "increasedBy": round(distance(bounds) - distance(previous), 1),
        }
        for (_, previous), (stamp, bounds) in zip(active, active[1:])
        if distance(bounds) - distance(previous) > REVERSAL_TOL
    ]
    return {
        "frames": len(frames),
        "start": list(start),
        "end": list(end),
        "target": list(target),
        "distinctRects": len({bounds for bounds in bounds_list}),
        "trajectory": "animated" if len({bounds for bounds in bounds_list}) >= 3 else "settling",
        "startMs": start_t,
        "endMs": end_t,
        "durationMs": round((end_t - start_t) / 1e6, 1),
        "axes": axes,
        "reversalCount": sum(len(axis["reversals"]) for axis in axes),
        "regressionSteps": regressions,
        "maxRegression": round(max((step["increasedBy"] for step in regressions), default=0.0), 1),
        "plateaus": plateau_runs,
        "maxPlateauMs": round(max((run["durationMs"] for run in plateau_runs), default=0.0), 1),
        "maxStallMs": round(
            max((run["durationMs"] for run in plateau_runs if not run["atTail"]), default=0.0), 1
        ),
        "maxStep": round(max(steps, default=0.0), 1),
        "maxStepFraction": round(max(steps, default=0.0) / total_move, 3),
        "medianIntervalMs": round(sorted(intervals)[len(intervals) // 2], 2) if intervals else None,
        "monotonic": all(not axis["reversals"] for axis in axes),
        "endsAtTarget": _close(end, target, ORIGIN_TOL, SIZE_TOL),
        "endWithinTail": max(abs(end[axis] - target[axis]) for axis in range(4)) <= TAIL_TOL,
        "endDelta": round(max(abs(end[axis] - target[axis]) for axis in range(4)), 1),
    }


def _analyze_space_interrupt(
    display_entries: list[dict],
    by_wid: dict[int, list[dict]],
    helper_wids: list[int],
    daemon_pid: int,
    marker_times: dict[int, int],
) -> dict:
    violations: list[str] = []
    trigger = marker_times.get(0)
    if trigger is None:
        return {"verdict": False, "violations": ["trigger marker never observed"], "mode": "space-interrupt"}

    helpers = {}
    last_stamp = max(
        (entry["t"] for entries in by_wid.values() for entry in entries), default=0
    )
    for wid in helper_wids:
        entries = sorted(by_wid.get(wid, []), key=lambda entry: entry["t"])
        if not entries:
            violations.append(f"helper {wid} never appeared in CGWindowList")
            continue
        before = [entry for entry in entries if entry["t"] <= trigger]
        pre = _bounds(before[-1]) if before else None
        final = _bounds(entries[-1])
        helpers[wid] = {
            "pre": list(pre) if pre else None,
            "final": list(final),
            "onscreenAtEnd": bool(entries[-1].get("onscreen")),
            "moved": pre is not None and not _close(pre, final, ORIGIN_TOL, SIZE_TOL),
        }
        if pre is not None and helpers[wid]["moved"]:
            if _offscreen(final, display_entries):
                violations.append(f"helper {wid} was left off-screen after the interrupted transition")
            if not entries[-1].get("onscreen"):
                violations.append(f"helper {wid} was not on screen after the interrupted transition")

    if not any(report["moved"] for report in helpers.values()):
        violations.append("no helper window moved; the Space switch scenario triggered nothing")

    residue = []
    helper_rects = []
    for report in helpers.values():
        for key in ("pre", "final"):
            if report.get(key):
                helper_rects.append(tuple(report[key]))
    for wid, entries in by_wid.items():
        if not entries or entries[0]["pid"] != daemon_pid:
            continue
        recent = [entry for entry in entries if entry["t"] >= last_stamp - 200_000_000]
        if not recent:
            continue
        bounds = _bounds(recent[-1])
        # A leftover transition stand-in sits on a helper's pre or final rect.
        # The underlay panel and backdrop are permanent, differently shaped
        # surfaces and are not residue.
        if not any(_close(bounds, rect, 10.0, 12.0) for rect in helper_rects):
            continue
        if bounds[2] > 100.0 and bounds[3] > 100.0 and recent[-1].get("onscreen"):
            residue.append({"wid": wid, "bounds": list(bounds)})
    if residue:
        violations.append(f"{len(residue)} stand-in-sized daemon window(s) remained after the interrupted transition")

    return {
        "verdict": not violations,
        "violations": violations,
        "mode": "space-interrupt",
        "helpers": helpers,
        "standinResidue": residue,
        "markers": marker_times,
        "trigger": trigger,
    }


def analyze(
    raw_path: Path,
    helper_wids: list[int],
    daemon_pid: int,
    helper_pid: int,
    markers: list[Path],
    *,
    expect_animated: bool = True,
    expect_retarget: bool = False,
    focused_wid: int | None = None,
    chain: list[int] | None = None,
    drag_log: Path | None = None,
    space_interrupt: bool = False,
    standin_map: dict[int, int] | None = None,
    exempted_windows: set[int] | None = None,
) -> dict:
    display_entries, windows, marker_times = _load(raw_path)
    violations: list[str] = []
    if 0 not in marker_times:
        return {"verdict": False, "violations": ["trigger marker never observed by the sampler"]}
    trigger = marker_times[0]

    by_wid: dict[int, list[dict]] = {}
    for entry in windows:
        by_wid.setdefault(entry["wid"], []).append(entry)

    if space_interrupt:
        return _analyze_space_interrupt(display_entries, by_wid, helper_wids, daemon_pid, marker_times)

    helper_report: dict[int, dict] = {}
    for wid in helper_wids:
        entries = by_wid.get(wid)
        if not entries:
            violations.append(f"helper window {wid} never appeared in CGWindowList")
            continue
        frames = _frames(entries)
        before = [frame for frame in frames if frame[0] <= trigger]
        after = [frame for frame in frames if frame[0] > trigger]
        if not before:
            violations.append(f"helper window {wid} had no pre-trigger frame")
            continue
        pre = before[-1][1]
        final = frames[-1][1]
        if _close(pre, final, ORIGIN_TOL, SIZE_TOL):
            helper_report[wid] = {"moved": False, "pre": list(pre)}
            continue
        # First frame after the trigger that differs from the pre-trigger rect
        # is the park (or the instant write). Everything until the landing must
        # be one constant off-screen anchor.
        anchor = None
        landing_index = None
        changes = []
        previous = pre
        for index, (stamp, bounds) in enumerate(after):
            if bounds != previous:
                changes.append({"t": stamp, "from": list(previous), "to": list(bounds)})
                previous = bounds
            if anchor is None and bounds != pre:
                anchor = bounds
            if anchor is not None and _close(bounds, final, ORIGIN_TOL, SIZE_TOL):
                landing_index = index
                break
        if anchor is None:
            violations.append(f"helper window {wid} never left its pre-trigger rect")
            continue
        parked_frames = [
            bounds for stamp, bounds in after[: landing_index if landing_index is not None else len(after)]
        ]
        parked_constant = all(bounds == parked_frames[0] for bounds in parked_frames)
        visible_intermediate = [
            list(bounds)
            for bounds in parked_frames
            if not _close(bounds, final, ORIGIN_TOL, SIZE_TOL)
            and not _close(bounds, pre, ORIGIN_TOL, SIZE_TOL)
            and not _offscreen(bounds, display_entries)
        ]
        landing_t = after[landing_index][0] if landing_index is not None else None
        helper_report[wid] = {
            "moved": True,
            "pre": list(pre),
            "final": list(final),
            "anchor": list(anchor),
            "anchorOffscreen": _offscreen(anchor, display_entries),
            "anchorConstant": parked_constant,
            "visibleIntermediateFrames": visible_intermediate,
            "changeCount": len(changes),
            "changes": changes,
            "landingMs": round((landing_t - trigger) / 1e6, 1) if landing_t else None,
            "landingReached": landing_t is not None,
        }
        if expect_animated:
            if anchor is None or any(
                not _offscreen(bounds, display_entries)
                and not _close(bounds, pre, ORIGIN_TOL, SIZE_TOL)
                for bounds in parked_frames
            ):
                violations.append(
                    f"helper {wid}: real window was visible outside its landing frame during the animation"
                )
            if visible_intermediate:
                violations.append(
                    f"helper {wid}: real window had {len(visible_intermediate)} visible intermediate frame(s) before landing"
                )
            if landing_t is None:
                violations.append(f"helper {wid}: real window never landed on the target rect")

    # Stand-in windows are daemon-owned windows that animate a helper's
    # pre->final path right after the trigger. Owner attribution, newest first:
    #   1. the daemon log's standinWindow map (pre-#120 rewrite diagnostics),
    #   2. direction-consistent path fit against each moved helper's pre->final
    #      segment, restricted to the transition window. The #120 exemption log
    #      names the animating real windows (`windows`), so when it is present
    #      the candidate owners narrow to that set — it carries no stand-in id,
    #      so the fit still does the assignment. Plain nearest-pre-rect geometry
    #      is NOT used: in a swap the two covers are ambiguous (one window's
    #      12% equals its twin's 88%) and the owners come out exchanged.
    daemon_wids = {entry["wid"] for entry in windows if entry["pid"] == daemon_pid}
    standin_report = []
    matched_targets: set[int] = set()
    fit_candidates = {
        wid: report for wid, report in helper_report.items() if report.get("moved")
    }
    if exempted_windows:
        preferred = {wid: fit_candidates[wid] for wid in exempted_windows if wid in fit_candidates}
        if preferred:
            fit_candidates = preferred
    for wid in sorted(daemon_wids):
        all_frames = _frames(by_wid.get(wid, []))
        frames = [
            (stamp, bounds)
            for stamp, bounds in all_frames
            if stamp >= trigger - 20_000_000 and bounds[2] > 2 and bounds[3] > 2
        ]
        if not frames:
            continue
        owner = None
        if standin_map and wid in standin_map and standin_map[wid] in helper_report:
            owner = standin_map[wid]
        if owner is None:
            window_frames = [
                bounds
                for stamp, bounds in frames
                if stamp <= trigger + 600_000_000
            ]
            distinct = set(window_frames)
            if len(distinct) >= 2:
                best_fit = None
                for helper_wid, report in fit_candidates.items():
                    avg, align = _path_fit(window_frames, tuple(report["pre"]), tuple(report["final"]))
                    if align <= 0:
                        continue
                    if best_fit is None or avg < best_fit[0]:
                        best_fit = (avg, helper_wid)
                if best_fit is not None and best_fit[0] <= 25.0:
                    owner = best_fit[1]
            if owner is None and len(distinct) == 1:
                # Degenerate one-step trajectory: the cover never glided and
                # wrote its rect once. It owns the transition only if that rect
                # sits on exactly one candidate's target (easing-tail
                # tolerance) — a cover stuck on its pre rect matches nothing
                # here and fails through matched_targets below.
                rect = next(iter(distinct))
                hits = [
                    helper_wid
                    for helper_wid, report in fit_candidates.items()
                    if max(abs(rect[axis] - report["final"][axis]) for axis in range(4)) <= TAIL_TOL
                ]
                if len(hits) == 1:
                    owner = hits[0]
        if owner is None:
            standin_report.append(
                {
                    "wid": wid,
                    "kind": "daemon-window-unmatched",
                    "frames": len(frames),
                    "firstInWindow": list(frames[0][1]),
                }
            )
            continue
        matched_targets.add(owner)
        target = tuple(helper_report[owner]["final"])
        metrics = _trajectory_metrics(frames, target)
        metrics.update({"wid": wid, "ownerHelper": owner})
        standin_report.append(metrics)
        if not expect_animated:
            violations.append(
                f"daemon stand-in {wid} appeared although layoutTransitionAnimation=false"
            )
            continue
        if not metrics.get("monotonic", False):
            violations.append(f"stand-in {wid} (helper {owner}) reversed direction during the transition")
        if metrics.get("maxStallMs", 0) > PLATEAU_TOL_MS:
            violations.append(
                f"stand-in {wid} (helper {owner}) stalled {metrics['maxStallMs']}ms away from the target (> {PLATEAU_TOL_MS}ms plateau)"
            )
        # Two-phase landing: the cover must end exactly on the target, or stop
        # inside its integer-quantized easing tail while the real window
        # performs the authoritative landing on the target rect.
        landing_done = bool(helper_report[owner].get("landingReached"))
        if not (metrics.get("endsAtTarget", False) or (metrics.get("endWithinTail", False) and landing_done)):
            violations.append(
                f"stand-in {wid} (helper {owner}) did not end on or within {TAIL_TOL}pt of the target rect "
                f"(endDelta {metrics.get('endDelta')}, real window landed={landing_done})"
            )

    moved = [wid for wid, report in helper_report.items() if report.get("moved")]
    if not moved:
        return {
            "verdict": False,
            "violations": violations + ["no helper window changed geometry; the scenario triggered nothing"],
            "helpers": helper_report,
            "standins": standin_report,
            "trigger": trigger,
        }

    if not expect_animated:
        # Animation off: each changed real window must move in exactly one
        # instant write, stay visible (no off-screen park), and no daemon
        # stand-in may appear around the trigger at all.
        for wid in moved:
            report = helper_report[wid]
            changes = report.get("changes") or []
            instant_shape = len(changes) == 1 or (
                len(changes) == 2
                and (changes[1]["t"] - changes[0]["t"]) / 1e6 <= 50.0
            )
            if not instant_shape:
                violations.append(
                    f"helper {wid}: animation off but the real window changed {report.get('changeCount')} times"
                )
            if report.get("anchorOffscreen"):
                violations.append(f"helper {wid}: animation off but the real window was parked off-screen")
            if report.get("landingMs") is None:
                violations.append(f"helper {wid}: animation off but the real window never reached the target")
        for wid in sorted({entry["wid"] for entry in windows if entry["pid"] == daemon_pid}):
            frames = _frames(by_wid.get(wid, []))
            if frames and frames[0][0] >= trigger - 100_000_000:
                violations.append(
                    f"daemon window {wid} appeared at the trigger although animation is off"
                )
                continue
            after = [(stamp, bounds) for stamp, bounds in frames if stamp >= trigger]
            pre_rects = [tuple(helper_report[wid]["pre"]) for wid in moved if helper_report[wid].get("pre")]
            if any(
                _close(bounds, pre_rect, 4.0, 6.0) for _, bounds in after for pre_rect in pre_rects
            ):
                violations.append(
                    f"daemon window {wid} moved onto a changed window's pre-trigger rect although animation is off"
                )
        return {
            "verdict": not violations,
            "violations": violations,
            "trigger": trigger,
            "helpers": helper_report,
            "standins": standin_report,
            "mode": "instant",
        }

    if standin_report:
        for wid in moved:
            if wid not in matched_targets:
                violations.append(f"helper {wid} moved but no daemon stand-in was observed starting at its rect")

    # Coverage: between the trigger and the landing, the moving window must
    # always be represented by its stand-in (or the real window already at the
    # target), so no frame has neither. Presence is enforced tick-by-tick only
    # while a cover is still moving toward its end rect — a cover parked there
    # cannot bare the slot, and the 60Hz stream shows sampler dropouts up to
    # ~55ms (every window, backdrop included, skips the same ticks). A cover
    # whose sightings end well before the real window lands is flagged: the
    # slot then visibly holds neither cover nor real window.
    coverage = []
    for wid in moved:
        owner_items = {item["wid"]: item for item in standin_report if item.get("ownerHelper") == wid}
        report = helper_report[wid]
        landing_ms = report.get("landingMs")
        if landing_ms is None or not owner_items:
            continue
        stamps = set()
        for standin_wid in owner_items:
            for entry in by_wid.get(standin_wid, []):
                stamps.add(entry["t"])
        relevant = [
            stamp
            for stamp in sorted(stamps)
            if trigger < stamp < trigger + landing_ms * 1e6
        ]
        motion_end_t = None
        for item in owner_items.values():
            if item.get("trajectory") == "one-step":
                end = item.get("startMs")
            else:
                end = item.get("endMs")
            if end and (motion_end_t is None or end > motion_end_t):
                motion_end_t = end
        observed = relevant if motion_end_t is None else [
            stamp for stamp in relevant if stamp <= motion_end_t
        ]
        gaps = []
        previous = None
        for stamp in observed:
            if previous is not None and (stamp - previous) / 1e6 > PLATEAU_TOL_MS:
                gaps.append(round((stamp - previous) / 1e6, 1))
            previous = stamp
        last_seen_ms = (max(stamps) - trigger) / 1e6 if stamps else 0.0
        vanished_early = last_seen_ms < landing_ms - 150.0
        coverage.append(
            {
                "helper": wid,
                "standinFrames": len(relevant),
                "gapsMs": gaps,
                "lastSeenMs": round(last_seen_ms, 1),
                "vanishedEarly": vanished_early,
            }
        )
        if gaps:
            violations.append(f"helper {wid}: stand-in presence gap(s) {gaps}ms during the transition")
        if vanished_early:
            violations.append(
                f"helper {wid}: stand-in was last seen {last_seen_ms:.1f}ms after the trigger "
                f"but the real window landed at {landing_ms:.1f}ms"
            )

    retarget = None
    if expect_retarget:
        retarget = {"checked": False}
        if 1 not in marker_times:
            violations.append("retarget: the second trigger marker was never observed")
        focused = focused_wid if focused_wid in helper_report else (chain[0] if chain else None)
        report = helper_report.get(focused or -1, {})
        if not report.get("moved"):
            violations.append("retarget: the focused window did not move, so no retarget could be observed")
        else:
            pre = tuple(report["pre"])
            final = tuple(report["final"])
            direction = 1 if final[0] >= pre[0] else -1
            candidates = []
            for other, other_report in helper_report.items():
                if other == focused or not other_report.get("pre"):
                    continue
                other_pre = tuple(other_report["pre"])
                if (
                    (other_pre[0] - pre[0]) * direction > 1
                    and abs(other_pre[1] - pre[1]) <= 10
                    and abs(other_pre[3] - pre[3]) <= 10
                ):
                    candidates.append((abs(other_pre[0] - pre[0]), other, other_pre))
            if not candidates:
                retarget = {"checked": False, "note": "no adjacent slot rect to use as the first target"}
            else:
                first_target = min(candidates)[2]
                standin_frames = []
                for item in standin_report:
                    if item.get("ownerHelper") == focused:
                        standin_frames.extend(_frames(by_wid.get(item["wid"], [])))
                after_retarget = [
                    (stamp, bounds)
                    for stamp, bounds in sorted(standin_frames)
                    if stamp >= marker_times.get(1, trigger)
                ]
                # A complete retreat would park the stand-in on the first
                # target (a >1-tick dwell) or move it back toward that target
                # after the retarget. Passing through the first target on the
                # way to the newest one is not a retreat.
                dwell_ms = 0.0
                run_start = None
                previous_stamp = None
                for stamp, bounds in after_retarget:
                    if _close(bounds, first_target, ORIGIN_TOL + 1.0, SIZE_TOL):
                        run_start = run_start if run_start is not None else stamp
                        previous_stamp = stamp
                        dwell_ms = max(dwell_ms, (stamp - run_start) / 1e6)
                    else:
                        run_start = None
                retreat_steps = []
                previous = None
                for stamp, bounds in after_retarget:
                    if previous is not None:
                        away = (bounds[0] - previous[0]) * direction
                        if away < -REVERSAL_TOL:
                            retreat_steps.append({"t": stamp, "from": previous[0], "to": bounds[0]})
                    previous = bounds
                retarget = {
                    "checked": True,
                    "focused": focused,
                    "firstTarget": list(first_target),
                    "finalTarget": list(final),
                    "dwellAtFirstTargetMs": round(dwell_ms, 1),
                    "retreatSteps": retreat_steps,
                }
                if dwell_ms > PLATEAU_TOL_MS:
                    violations.append(
                        f"retarget: the stand-in dwelled {dwell_ms:.1f}ms on the first target after the second command"
                    )
                if retreat_steps:
                    violations.append(
                        f"retarget: the stand-in retreated toward the first target after the second command ({len(retreat_steps)} step(s))"
                    )

    takeover = None
    if drag_log is not None and drag_log.exists():
        takeover = {"checked": True}
        points = []
        for line in drag_log.read_text().splitlines():
            try:
                points.append(json.loads(line))
            except json.JSONDecodeError:
                continue
        down = next((point for point in points if point.get("event") == "down"), None)
        up = next((point for point in points if point.get("event") == "up"), None)
        moved = [wid for wid, report in helper_report.items() if report.get("moved")]
        standin_items = [item for item in standin_report if item.get("ownerHelper") in moved]
        if down and up and moved and standin_items:
            pointer_delta = up["x"] - down["x"]

            def tracked_edge(bounds):
                return bounds[0] + bounds[2] if pointer_delta >= 0 else bounds[0]

            drag_frames = []
            deltas = []
            for item in standin_items:
                frames = sorted(_frames(by_wid.get(item["wid"], [])))
                during = [
                    frame for frame in frames if down["t"] <= frame[0] <= up["t"] + 20_000_000
                ]
                if not during:
                    continue
                drag_frames.extend(during)
                deltas.append(
                    {
                        "standin": item["wid"],
                        "ownerHelper": item.get("ownerHelper"),
                        "deltaX": round(tracked_edge(during[-1][1]) - tracked_edge(during[0][1]), 1),
                    }
                )
            stamps = sorted({frame[0] for frame in drag_frames})
            gaps = [
                round((later - earlier) / 1e6, 1)
                for earlier, later in zip(stamps, stamps[1:])
                if (later - earlier) / 1e6 > PLATEAU_TOL_MS
            ]
            best_delta = min(
                (abs(delta["deltaX"] - pointer_delta) for delta in deltas), default=None
            )
            all_landed = all(helper_report[wid].get("landingReached") for wid in moved)
            takeover.update(
                {
                    "pointerDeltaX": round(pointer_delta, 1),
                    "standinDeltas": deltas,
                    "followGapsMs": gaps,
                    "dragFrames": len(stamps),
                    "landedAfterDrag": all_landed,
                }
            )
            if gaps:
                violations.append(f"takeover: stand-in did not follow the pointer every tick (gaps {gaps}ms)")
            if best_delta is None or best_delta > max(8.0, 0.25 * abs(pointer_delta)):
                violations.append(
                    f"takeover: no cascade stand-in followed the pointer 1:1 (pointer {pointer_delta:.1f}pt, deltas {deltas})"
                )
            if not all_landed:
                violations.append("takeover: a taken-over window never landed after the drag")
        else:
            takeover["checked"] = False
            takeover["note"] = "drag log, moved windows or stand-in frames were missing"

    return {
        "verdict": not violations,
        "violations": violations,
        "trigger": trigger,
        "helpers": helper_report,
        "standins": standin_report,
        "coverage": coverage,
        "retarget": retarget,
        "takeover": takeover,
        "markers": marker_times,
    }


# --------------------------------------------------------------------------
# main
# --------------------------------------------------------------------------


def under_lock(argv: list[str]) -> int:
    if os.environ.get(LOCK_MARKER) == "1":
        return main_locked(argv)
    command = [str(ROOT / "scripts" / "desktop-test-lock"), sys.executable, __file__, *argv]
    os.execv(command[0], command)
    return 1


def main_locked(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--scenario", default="")
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)

    if args.list:
        print(json.dumps({name: scenario.description for name, scenario in SCENARIOS.items()}, indent=2))
        return 0

    ensure_tools()
    report: dict = {
        "schema": "spool-standin-animation-acceptance-v1",
        "commit": subprocess.run(
            ["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True
        ).stdout.strip(),
        "dirty": bool(
            subprocess.run(
                ["git", "-C", str(ROOT), "status", "--porcelain"], capture_output=True, text=True
            ).stdout.strip()
        ),
        "startedAt": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "session": session_state(),
        "environment": probe_json("--space-state"),
    }
    if report["session"].get("screenLocked"):
        report["status"] = "environment-blocked"
        report["reason"] = "the GUI session is locked (CGSSessionScreenIsLocked=1); desktop-disruptive acceptance cannot run"
        print(json.dumps(report, indent=2))
        return 3

    space = prepare_space()
    report["space"] = space
    if not space.get("ok"):
        report["status"] = "environment-blocked"
        report["reason"] = space.get("reason")
        print(json.dumps(report, indent=2))
        return 3
    if args.dry_run:
        report["status"] = "DRY-RUN"
        print(json.dumps(report, indent=2))
        if space.get("switched"):
            report["spaceRestore"] = restore_space(space.get("original"))
            print(json.dumps(report["spaceRestore"], indent=2))
        return 0

    names = list(SCENARIOS) if args.scenario in ("", "all") else [args.scenario]
    unknown = [name for name in names if name not in SCENARIOS]
    if unknown:
        print(f"unknown scenario(s): {unknown}", file=sys.stderr)
        return 2
    state = space_state()
    user_spaces = [
        space["id"]
        for display in state.get("displays", [])
        if display.get("active")
        for space in display.get("spaces", [])
        if space.get("kind") == "user"
    ]
    current_space = space.get("prepared", {}).get("space") or state.get("active_space")
    other_spaces = [space_id for space_id in user_spaces if space_id != current_space]
    spaces = {
        "current": current_space,
        "other": other_spaces[0] if other_spaces else None,
    }
    report["spaces"] = spaces
    if "space_interrupt" in names and spaces["other"] is None:
        results = [
            {
                "scenario": "space_interrupt",
                "status": "environment-blocked",
                "error": "the active display has no second user Space",
            }
        ]
        EVIDENCE.mkdir(parents=True, exist_ok=True)
        (EVIDENCE / "space_interrupt.json").write_text(json.dumps(results[0], indent=2) + "\n")
        report["results"] = results
        report["status"] = "environment-blocked"
        report["spaceRestore"] = restore_space(space.get("original"))
        (EVIDENCE / "run-summary.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps({"space_interrupt": "environment-blocked"}, indent=2))
        return 3
    results = []
    try:
        for name in names:
            log(f"=== {name} ===")
            result = run_scenario(SCENARIOS[name], spaces)
            results.append(result)
            if SCENARIOS[name].space_interrupt:
                active = space_state().get("active_space")
                if active != spaces["current"] and spaces["current"] is not None:
                    log(f"space_interrupt left Space {active}; returning to {spaces['current']}")
                    probe_json(
                        "--manual-switch-space",
                        str(spaces["current"]),
                        "--manual-space-display",
                        DISPLAY_ID,
                    )
            EVIDENCE.mkdir(parents=True, exist_ok=True)
            (EVIDENCE / f"{name}.json").write_text(json.dumps(result, indent=2) + "\n")
            log(f"=== {name}: {result['status']} ===")
    finally:
        report["spaceRestore"] = restore_space(space.get("original"))
        report["results"] = results
        report["status"] = "PASS" if results and all(item["status"] == "PASS" for item in results) else "FAILED"
        EVIDENCE.mkdir(parents=True, exist_ok=True)
        (EVIDENCE / "run-summary.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps({name: item["status"] for name, item in zip(names, results)}, indent=2))
    return 0 if report["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(under_lock(sys.argv[1:]))
