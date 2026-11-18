#!/usr/bin/env python3
"""Shared system-probe binary locations and environment for real-machine runners."""
from __future__ import annotations

import os
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
PROBE = REPO_ROOT / "target" / "debug" / "spool-system-probe"
DAEMON = REPO_ROOT / "target" / "debug" / "spool"
BUILD_PROBE = REPO_ROOT / "scripts" / "build-system-probe"


def probe_environment() -> dict[str, str]:
    environment = os.environ.copy()
    environment["SPOOL_RUST_DAEMON_PATH"] = str(DAEMON)
    return environment
