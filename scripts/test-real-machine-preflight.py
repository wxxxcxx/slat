#!/usr/bin/env python3
"""Deterministic tests for the real-machine runner preflight and --changed.

These run without a desktop: they exercise the pure selection/decision logic
and the socket liveness probe against a temporary Unix socket.
"""
from __future__ import annotations

import importlib.util
import socket
import sys
import tempfile
from importlib.machinery import SourceFileLoader
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUNNER = ROOT / "scripts" / "real-machine-regression"

# The runner is loaded dynamically, so the module has no static
# `probe_space_event` attribute for a type checker. Name it once and go through
# getattr/setattr so the swap stays statically visible and lint-clean.
PROBE_SPACE_EVENT = "probe_space_event"

USER_STATE = {
    "active_space": 3987,
    "active_kind": "user",
    "displays": [
        {
            "id": "main",
            "active": True,
            "current_space": 3987,
            "spaces": [
                {"id": 1, "kind": "user"},
                {"id": 3987, "kind": "user"},
                {"id": 6162, "kind": "fullscreen"},
            ],
        }
    ],
}

FULLSCREEN_STATE = {
    "active_space": 6162,
    "active_kind": "fullscreen",
    "displays": [
        {
            "id": "main",
            "active": True,
            "current_space": 6162,
            "spaces": [
                {"id": 1, "kind": "user"},
                {"id": 3987, "kind": "user"},
                {"id": 6162, "kind": "fullscreen"},
            ],
        },
        {
            "id": "side",
            "active": False,
            "current_space": 7000,
            "spaces": [{"id": 7000, "kind": "user"}],
        },
    ],
}


def load_runner():
    name = "slat_real_machine_runner"
    sys.path.insert(0, str(ROOT / "scripts"))
    loader = SourceFileLoader(name, str(RUNNER))
    spec = importlib.util.spec_from_loader(name, loader)
    assert spec is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    loader.exec_module(module)
    return module


MODULE = load_runner()


def selected_ids(paths):
    _, selected, _ = MODULE.select_cases_for_paths(MODULE.CASES, paths)
    return {entry["case"] for entry in selected}


def test_every_case_declares_known_areas() -> None:
    known = set(MODULE.AREAS)
    for case in MODULE.CASES:
        assert case.areas, f"{case.case_id} declares no areas"
        assert set(case.areas) <= known, f"{case.case_id} has unknown areas"
        assert len(case.areas) == len(set(case.areas)), f"{case.case_id} repeats an area"


def test_path_table_uses_known_areas_and_real_prefixes() -> None:
    known = set(MODULE.AREAS)
    prefixes = [rule.prefix for rule in MODULE.PATH_AREA_RULES]
    assert len(prefixes) == len(set(prefixes)), "duplicate path rule prefix"
    for rule in MODULE.PATH_AREA_RULES:
        assert set(rule.areas) <= known, f"{rule.prefix} maps an unknown area"
        assert (ROOT / rule.prefix.rstrip("/")).exists(), (
            f"path rule {rule.prefix} does not exist"
        )


def test_longest_explicit_prefix_wins() -> None:
    rule = MODULE.match_path_rule("crates/slat-platform-macos/src/window_snapshot/mod.rs")
    assert rule is not None
    assert rule.prefix == "crates/slat-platform-macos/src/window_snapshot/"
    # A sibling with a similar name must fall through to the directory rule,
    # never match the exact-directory rule by substring.
    sibling = MODULE.match_path_rule(
        "crates/slat-platform-macos/src/window_snapshot_extra.rs"
    )
    assert sibling is not None
    assert sibling.prefix == "crates/slat-platform-macos/"
    # A path that merely contains the directory name elsewhere is not a match.
    assert MODULE.match_path_rule(
        "vendor/crates/slat-platform-macos/src/window_snapshot/mod.rs"
    ) is None


def test_shared_window_snapshot_selects_every_consumer() -> None:
    ids = selected_ids(["crates/slat-platform-macos/src/window_snapshot/mod.rs"])
    expected = {
        "RM-RESTORE-001",
        "RM-CAPTURE-001",
        "RM-SPACE-002",
        "RM-FOCUS-001",
        "RM-RECON-001",
        "RM-PERF-003",
        "RM-DESKTOP-001",
    }
    assert expected <= ids, sorted(expected - ids)
    assert len(ids) >= 20, "shared platform module should over-select, not under-select"


def test_accessibility_selects_its_consumers_but_not_ipc_only_rules() -> None:
    ids = selected_ids(["crates/slat-platform-macos/src/accessibility/mod.rs"])
    assert {"RM-FOCUS-001", "RM-RESTORE-001", "RM-CAPTURE-001"} <= ids
    # RM-RULES-003/006 are the config/IPC cases; AX alone does not cover them.
    assert "RM-RULES-003" not in ids


def test_docs_only_selects_nothing() -> None:
    details, selected, unmapped = MODULE.select_cases_for_paths(
        MODULE.CASES, ["docs/agents/real-machine-regression.md"]
    )
    assert selected == []
    assert unmapped == []
    assert details[0]["areas"] == []
    assert details[0]["prefix"] == "docs/"


def test_unknown_path_falls_back_to_every_case() -> None:
    details, selected, unmapped = MODULE.select_cases_for_paths(
        MODULE.CASES, ["brand-new/thing.rs"]
    )
    assert unmapped == ["brand-new/thing.rs"]
    assert details[0]["prefix"] is None
    assert set(details[0]["areas"]) == set(MODULE.AREAS)
    assert {entry["case"] for entry in selected} == {
        case.case_id for case in MODULE.CASES if case.areas
    }


def test_path_normalization() -> None:
    assert MODULE.normalize_repo_path("./crates/x.rs") == "crates/x.rs"
    assert MODULE.normalize_repo_path("/crates/x.rs") == "crates/x.rs"
    assert MODULE.normalize_repo_path("crates\\x.rs") == "crates/x.rs"


def test_start_space_is_recorded_verbatim() -> None:
    assert MODULE.start_space_for_state(USER_STATE) == {"id": 3987, "kind": "user"}
    assert MODULE.start_space_for_state(FULLSCREEN_STATE) == {
        "id": 6162,
        "kind": "fullscreen",
    }


def test_canonical_space_is_the_first_user_space() -> None:
    # A fullscreen start is prepared onto the first user Space by the probe.
    assert MODULE.canonical_user_space(FULLSCREEN_STATE) == {
        "display": "main",
        "space": 1,
    }
    # Even from another user Space the probe canonicalises fixture cases to
    # Space 1 and restores 3987 afterwards; the runner must not switch at all.
    assert MODULE.canonical_user_space(USER_STATE) == {"display": "main", "space": 1}


def test_canonical_space_is_none_when_unreachable() -> None:
    no_user = {
        "active_space": 9,
        "displays": [
            {
                "id": "main",
                "active": True,
                "current_space": 9,
                "spaces": [{"id": 9, "kind": "fullscreen"}],
            },
            {
                "id": "side",
                "active": False,
                "current_space": 5,
                "spaces": [{"id": 5, "kind": "user"}],
            },
        ],
    }
    assert MODULE.canonical_user_space(no_user) is None
    assert MODULE.canonical_user_space({"active_space": None, "displays": []}) is None


def test_run_space_preflight_records_but_never_switches() -> None:
    calls = []

    def fake_probe(arguments, event_name):
        calls.append(list(arguments))
        return {"event": event_name, "status": "PASS", "state": FULLSCREEN_STATE}

    original = getattr(MODULE, PROBE_SPACE_EVENT)
    setattr(MODULE, PROBE_SPACE_EVENT, fake_probe)
    try:
        record = MODULE.run_space_preflight()
    finally:
        setattr(MODULE, PROBE_SPACE_EVENT, original)
    assert calls == [["--space-state"]], calls
    assert record["status"] == "PASS"
    assert record["switched"] is False
    assert record["switchOwner"] == "probe"
    assert record["startSpace"] == {"id": 6162, "kind": "fullscreen"}
    assert record["canonicalSpace"] == {"display": "main", "space": 1}
    assert record["casePreparation"] == {
        "owner": "probe",
        "prepared": {"display": "main", "space": 1},
        "required": True,
        "restoresStartSpace": True,
    }


def test_run_space_preflight_blocks_an_unreadable_topology() -> None:
    def fake_probe(arguments, event_name):
        return {
            "event": event_name,
            "status": "BLOCKED",
            "reason": "display enumeration: unavailable",
        }

    original = getattr(MODULE, PROBE_SPACE_EVENT)
    setattr(MODULE, PROBE_SPACE_EVENT, fake_probe)
    try:
        record = MODULE.run_space_preflight()
    finally:
        setattr(MODULE, PROBE_SPACE_EVENT, original)
    assert record["status"] == "BLOCKED"
    assert "display enumeration" in record["reason"]
    assert record["startSpace"] is None


def test_daemon_conflict_message_names_pid_socket_and_command() -> None:
    message = MODULE.daemon_conflict_message(
        {"socket": "/tmp/slat.sock", "pid": 1234}
    )
    assert "pid 1234" in message
    assert "/tmp/slat.sock" in message
    assert "slat daemon quit" in message
    unknown = MODULE.daemon_conflict_message(
        {"socket": "/tmp/slat.sock", "pid": None}
    )
    assert "pid unknown" in unknown


def test_socket_liveness_uses_the_socket_not_the_file() -> None:
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "runner.sock"
        assert not MODULE.socket_is_live(path)
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            server.bind(str(path))
            server.listen(1)
            assert MODULE.socket_is_live(path)
        finally:
            server.close()
        # The file lingers after close; a refused connection is not a daemon.
        assert path.exists()
        assert not MODULE.socket_is_live(path)


def test_blocked_exit_code_and_no_case_exit_code() -> None:
    assert MODULE.exit_code_for("BLOCKED") == 3
    assert MODULE.EXIT_NO_CASES == 2


def main() -> int:
    tests = [
        value
        for name, value in sorted(globals().items())
        if name.startswith("test_") and callable(value)
    ]
    for test in tests:
        test()
    print(f"real-machine preflight tests passed ({len(tests)})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
