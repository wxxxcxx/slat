#!/usr/bin/env python3
"""Verify all desktop-disruptive entrypoints can share one serialization lock."""
from __future__ import annotations

import os
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCK = ROOT / "scripts" / "desktop-test-lock"


def locked(command: list[str], lock: Path) -> subprocess.Popen:
    env = os.environ.copy()
    env["SPOOL_DESKTOP_TEST_LOCK_PATH"] = str(lock)
    return subprocess.Popen(
        [str(LOCK), *command],
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )


def test_second_command_waits_for_first() -> None:
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        lock = root / "desktop.lock"
        output = root / "order.txt"
        first = locked(
            ["/bin/sh", "-c", f"echo first-start >> {output}; sleep 0.35; echo first-end >> {output}"],
            lock,
        )
        deadline = time.monotonic() + 3
        while not output.exists() or "first-start" not in output.read_text(encoding="utf-8"):
            if time.monotonic() >= deadline:
                raise AssertionError("first locked command did not start")
            time.sleep(0.01)
        second = locked(["/bin/sh", "-c", f"echo second >> {output}"], lock)
        first_stdout, first_stderr = first.communicate(timeout=5)
        second_stdout, second_stderr = second.communicate(timeout=5)
        assert first.returncode == 0, (first_stdout, first_stderr)
        assert second.returncode == 0, (second_stdout, second_stderr)
        assert output.read_text(encoding="utf-8").splitlines() == [
            "first-start",
            "first-end",
            "second",
        ]


def test_child_receives_lock_marker() -> None:
    with tempfile.TemporaryDirectory() as directory:
        lock = Path(directory) / "desktop.lock"
        result = locked(
            ["/bin/sh", "-c", 'test "$SPOOL_DESKTOP_TEST_LOCK_HELD" = 1'],
            lock,
        )
        stdout, stderr = result.communicate(timeout=5)
        assert result.returncode == 0, (stdout, stderr)


if __name__ == "__main__":
    test_second_command_waits_for_first()
    test_child_receives_lock_marker()
    print("desktop test lock passed")
