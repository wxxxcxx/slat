#!/usr/bin/env python3
"""Deterministic tests for the real-machine runner's check-path probe build.

The check command compares the probe's `--list` output with the runner's case
table. A stale `target/debug/spool-system-probe` must never be mistaken for a
code gap: check has to rebuild the probe before comparing. These tests stub the
binary and the command runner, so they need neither a desktop nor cargo.

Manual reproduction (no real-machine run needed), from the repo root:

    ./scripts/build-system-probe
    # /tmp/reproduce-96.py is a small deterministic script that injects a
    # synthetic case, stubs a stale --list answer, and calls command_check:
    python3 /tmp/reproduce-96.py

Before the fix it prints ``probe-backed case mismatch ... runner-only=['RM-APP-999']``
with ``rebuild_calls=[]``; after it, ``status=PASS`` with ``rebuild_calls=1``.
The executable test below covers the same path without any /tmp file.
"""
from __future__ import annotations

import argparse
import importlib.util
import io
import json
import sys
import tempfile
from contextlib import contextmanager, redirect_stderr, redirect_stdout
from importlib.machinery import SourceFileLoader
from pathlib import Path
from typing import List

ROOT = Path(__file__).resolve().parent.parent
RUNNER = ROOT / "scripts" / "real-machine-regression"
ARGS = argparse.Namespace(json=True)


def load_runner():
    name = "spool_real_machine_check_probe"
    sys.path.insert(0, str(ROOT / "scripts"))
    loader = SourceFileLoader(name, str(RUNNER))
    spec = importlib.util.spec_from_loader(name, loader)
    assert spec is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    loader.exec_module(module)
    return module


MODULE = load_runner()


@contextmanager
def stub_probe_paths(module, *, executable: bool = True, create_probe: bool = True):
    """Point the runner at temporary probe/daemon paths and restore them."""
    originals = (module.PROBE, module.DAEMON, module.command_result)
    with tempfile.TemporaryDirectory() as directory:
        probe = Path(directory) / "spool-system-probe"
        daemon = Path(directory) / "spool"
        if create_probe:
            probe.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            if executable:
                probe.chmod(0o755)
        daemon.write_text("", encoding="utf-8")
        module.PROBE, module.DAEMON = probe, daemon
        try:
            yield probe
        finally:
            module.PROBE, module.DAEMON, module.command_result = originals


def run_check(module) -> tuple[int, dict]:
    stdout, stderr = io.StringIO(), io.StringIO()
    with redirect_stdout(stdout), redirect_stderr(stderr):
        code = module.command_check(ARGS)
    return code, json.loads(stdout.getvalue())


def probe_list(ids: List[str]) -> str:
    return json.dumps(
        {
            "schema": "spool-real-machine-v1",
            "cases": [{"id": case_id, "backed": True} for case_id in ids],
        }
    )


@contextmanager
def extra_runner_case(module, case_id: str):
    """Add a fresh case, plus a matching runbook entry, then restore both."""
    case = module.RegressionCase(
        case_id,
        "Synthetic case to prove stale-probe detection",
        "core",
        "agent-safe",
        "probe",
        ("macos-27",),
        "purpose",
        ("step",),
        ("expected",),
        ("cleanup",),
        areas=("probe",),
    )
    original_cases, original_doc = module.CASES, module.DOC
    module.CASES = original_cases + (case,)
    with tempfile.TemporaryDirectory() as directory:
        patched = (ROOT / "docs" / "agents" / "real-machine-regression.md").read_text(
            encoding="utf-8"
        ).replace(
            "### RM-ENV-001 — System environment and permissions",
            f"### {case_id} — Synthetic case to prove stale-probe detection\n\n"
            "- Class：agent-safe\n- Profile：macos-27\n"
            "- Capability：Synthetic case to prove stale-probe detection\n\n"
            "- Method：none\n- Pass：none\n\n"
            "### RM-ENV-001 — System environment and permissions",
            1,
        )
        module.DOC = Path(directory) / "runbook.md"
        module.DOC.write_text(patched, encoding="utf-8")
        try:
            yield case
        finally:
            module.CASES, module.DOC = original_cases, original_doc


def test_check_rebuilds_stale_probe_before_listing_cases() -> None:
    with extra_runner_case(MODULE, "RM-APP-999") as case, stub_probe_paths(MODULE):
        calls = []
        built = []

        def fake_command_result(command, timeout=180):
            calls.append([str(part) for part in command])
            if command[0] == str(MODULE.BUILD_PROBE):
                built.append(True)
                return 0, "", ""
            assert command[1:] == ["--list"], command
            ids = [
                entry.case_id
                for entry in MODULE.CASES
                if entry.runner == "probe"
                and (built or entry.case_id != case.case_id)
            ]
            return 0, probe_list(ids), ""

        MODULE.command_result = fake_command_result
        code, payload = run_check(MODULE)

    assert code == 0, payload
    assert payload["status"] == "PASS", payload["errors"]
    assert not any("probe-backed case mismatch" in error for error in payload["errors"])
    assert calls and calls[0] == [str(MODULE.BUILD_PROBE)], calls
    assert [call[1:] for call in calls[1:]] == [["--list"]], calls


def test_check_reports_explicit_error_when_probe_build_fails() -> None:
    with stub_probe_paths(MODULE):
        calls = []

        def failing_command_result(command, timeout=180):
            calls.append([str(part) for part in command])
            assert command[0] == str(MODULE.BUILD_PROBE), command
            return 1, "", "cargo build failed: no space left on device"

        MODULE.command_result = failing_command_result
        code, payload = run_check(MODULE)

    assert code == 1
    assert payload["status"] == "FAIL"
    assert any("probe build failed" in error for error in payload["errors"]), payload
    assert not any("case mismatch" in error for error in payload["errors"]), payload
    assert calls == [[str(MODULE.BUILD_PROBE)]], calls


def test_check_builds_then_lists_the_probe_after_a_fresh_build() -> None:
    with stub_probe_paths(MODULE, create_probe=False) as probe:
        calls = []

        def fake_command_result(command, timeout=180):
            calls.append([str(part) for part in command])
            if command[0] == str(MODULE.BUILD_PROBE):
                # A real build produces the binary; check must then use it,
                # not a separate cargo-run invocation that could differ.
                probe.write_text("#!/bin/sh\n", encoding="utf-8")
                probe.chmod(0o755)
                return 0, "", ""
            assert command[0] == str(probe) and command[1:] == ["--list"], command
            return 0, probe_list([]), ""

        MODULE.command_result = fake_command_result
        run_check(MODULE)

    assert calls == [[str(MODULE.BUILD_PROBE)], [str(probe), "--list"]], calls


def test_check_reports_list_failure_instead_of_crashing_on_a_bad_probe() -> None:
    with stub_probe_paths(MODULE, executable=False):
        calls = []

        def fake_command_result(command, timeout=180):
            calls.append([str(part) for part in command])
            if command[0] == str(MODULE.BUILD_PROBE):
                return 0, "", ""
            raise PermissionError(13, "Permission denied", str(command[0]))

        MODULE.command_result = fake_command_result
        code, payload = run_check(MODULE)

    assert code == 1
    assert payload["status"] == "FAIL"
    assert any("spool-system-probe --list failed" in error for error in payload["errors"]), payload
    assert not any("case mismatch" in error for error in payload["errors"]), payload
    assert calls[0] == [str(MODULE.BUILD_PROBE)], calls


def main() -> int:
    tests = [
        value
        for name, value in sorted(globals().items())
        if name.startswith("test_") and callable(value)
    ]
    for test in tests:
        test()
    print(f"real-machine check probe tests passed ({len(tests)})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
