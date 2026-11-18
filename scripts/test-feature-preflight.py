#!/usr/bin/env python3
"""Regression checks for feature-preflight system-probe wiring."""
from __future__ import annotations

import importlib.util
import os
import sys
from importlib.machinery import SourceFileLoader
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXPECTED_BUILD = ROOT / "scripts" / "build-system-probe"
EXPECTED_DAEMON = ROOT / "target" / "debug" / "spool"
EXPECTED_PROBE = ROOT / "target" / "debug" / "spool-system-probe"


class FakeResult:
    returncode = 0
    stderr = ""
    stdout = '{"event":"case_result","case":"RM-SPACE-002","status":"PASS"}\n'


def load_preflight():
    name = "spool_feature_preflight"
    loader = SourceFileLoader(name, str(ROOT / "scripts" / "feature-preflight"))
    spec = importlib.util.spec_from_loader(name, loader)
    assert spec is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    loader.exec_module(module)
    return module


def main() -> int:
    preflight = load_preflight()
    calls = []
    original_run = preflight.subprocess.run
    original_daemon_path = os.environ.get("SPOOL_RUST_DAEMON_PATH")
    preflight.subprocess.run = lambda command, **kwargs: (
        calls.append({"command": command, **kwargs}) or FakeResult()
    )
    os.environ["SPOOL_RUST_DAEMON_PATH"] = "/tmp/stale-feature-preflight-daemon"
    try:
        events = preflight.run_probe("RM-SPACE-002")
    finally:
        preflight.subprocess.run = original_run
        if original_daemon_path is None:
            os.environ.pop("SPOOL_RUST_DAEMON_PATH", None)
        else:
            os.environ["SPOOL_RUST_DAEMON_PATH"] = original_daemon_path

    assert events[0]["status"] == "PASS"
    assert len(calls) == 2, calls
    assert calls[0]["command"] == [str(EXPECTED_BUILD)], calls[0]
    assert calls[1]["command"] == [
        str(EXPECTED_PROBE),
        "--case",
        "RM-SPACE-002",
        "--json",
    ], calls[1]
    actual_daemon = calls[1]["env"].get("SPOOL_RUST_DAEMON_PATH")
    assert actual_daemon == str(EXPECTED_DAEMON), (
        "deep preflight must inject the real-machine daemon path; "
        f"expected {EXPECTED_DAEMON}, got {actual_daemon!r}"
    )
    print("feature-preflight deep probe environment passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
