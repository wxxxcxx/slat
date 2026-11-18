"""Serialize desktop-disruptive test entrypoints behind one process lock."""
from __future__ import annotations

import os
import sys
from pathlib import Path

MARKER = "SPOOL_DESKTOP_TEST_LOCK_HELD"


def exec_locked(script: str) -> None:
    if os.environ.get(MARKER) == "1":
        return
    root = Path(__file__).resolve().parent.parent
    lock_runner = root / "scripts" / "desktop-test-lock"
    env = os.environ.copy()
    env.pop(MARKER, None)
    os.execve(
        sys.executable,
        [
            sys.executable,
            str(lock_runner),
            sys.executable,
            str(Path(script).resolve()),
            *sys.argv[1:],
        ],
        env,
    )
