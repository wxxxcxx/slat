#!/usr/bin/env python3
"""Regression checks for the cleanup diagnostic's environment redaction."""
from __future__ import annotations

import importlib.util
import sys
from importlib.machinery import SourceFileLoader
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def load_cleanup():
    name = "spool_cleanup_system_probes"
    loader = SourceFileLoader(name, str(ROOT / "scripts" / "cleanup-system-probes"))
    spec = importlib.util.spec_from_loader(name, loader)
    assert spec is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    loader.exec_module(module)
    return module


def main() -> int:
    cleanup = load_cleanup()
    command = (
        "/tmp/spool run "
        "HOME=/Users/w PATH=/usr/bin:/bin "
        "ANTHROPIC_AUTH_TOKEN=magpie "
        "CLAUDE_CODE_MESSAGING_TOKEN=ff5404078793cb63b1e16e1326d831fe "
        "ORCA_AGENT_SESSION_SPAWN_TOKEN=b4310f34-f844-481a-b465-464ad49b7712 "
        "ORCA_PAIRING_CODE=secret-pairing "
        "HTTPS_PROXY=http://user:password@127.0.0.1:7890 "
        "SPOOL_SOCKET_PATH=/tmp/probe.sock "
        "SPOOL_SYSTEM_PROBE_WINDOW_IDS=1,2,3"
    )
    redacted = cleanup.redacted_command(command)

    assert redacted.startswith("/tmp/spool run HOME=/Users/w PATH=/usr/bin:/bin "), redacted
    for secret in (
        "magpie",
        "ff5404078793cb63b1e16e1326d831fe",
        "b4310f34",
        "secret-pairing",
        "user:password",
    ):
        assert secret not in redacted, (secret, redacted)
    for key in (
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "ORCA_AGENT_SESSION_SPAWN_TOKEN",
        "ORCA_PAIRING_CODE",
        "HTTPS_PROXY",
    ):
        assert key not in redacted, (key, redacted)
    assert "SPOOL_SOCKET_PATH=<redacted>" in redacted, redacted
    assert "SPOOL_SYSTEM_PROBE_WINDOW_IDS=<redacted>" in redacted, redacted

    spaced = cleanup.redacted_command(
        "/tmp/spool run SECRET_TOKEN=prefix continued HOME=/Users/w"
    )
    assert "prefix" not in spaced, spaced
    assert "continued" not in spaced, spaced
    assert "SECRET_TOKEN" not in spaced, spaced
    assert "HOME=/Users/w" in spaced, spaced

    plain = "/tmp/spool run"
    assert cleanup.redacted_command(plain) == plain

    message = cleanup.daemon_leftover_message(
        4242,
        "/tmp/probe.sock",
        "/tmp/spool run ANTHROPIC_AUTH_TOKEN=magpie SPOOL_SOCKET_PATH=/tmp/probe.sock",
    )
    assert message.startswith(
        "orphaned probe daemon: 4242 socket=/tmp/probe.sock /tmp/spool run "
    ), message
    assert "magpie" not in message, message
    assert "SPOOL_SOCKET_PATH=<redacted>" in message, message
    print("cleanup-system-probes environment redaction passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
