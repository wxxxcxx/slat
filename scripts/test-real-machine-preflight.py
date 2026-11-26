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
    name = "spool_real_machine_runner"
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
    rule = MODULE.match_path_rule("crates/spool-platform/src/window_snapshot.rs")
    assert rule is not None
    assert rule.prefix == "crates/spool-platform/src/window_snapshot.rs"
    # A sibling with a similar name must fall through to the directory rule,
    # never match the exact-file rule by substring.
    sibling = MODULE.match_path_rule(
        "crates/spool-platform/src/window_snapshot_extra.rs"
    )
    assert sibling is not None
    assert sibling.prefix == "crates/spool-platform/"
    # A path that merely contains the file name elsewhere is not a match.
    assert MODULE.match_path_rule(
        "vendor/crates/spool-platform/src/window_snapshot.rs"
    ) is None


def test_shared_window_snapshot_selects_every_consumer() -> None:
    ids = selected_ids(["crates/spool-platform/src/window_snapshot.rs"])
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
    ids = selected_ids(["crates/spool-platform/src/accessibility.rs"])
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


def test_space_decision_keeps_an_ordinary_user_space() -> None:
    decision = MODULE.decide_space_normalization(USER_STATE)
    assert decision["action"] == "none"
    assert decision["activeSpace"] == 3987
    assert decision["activeKind"] == "user"
    assert decision["target"] is None


def test_space_decision_switches_a_fullscreen_start() -> None:
    decision = MODULE.decide_space_normalization(FULLSCREEN_STATE)
    assert decision["action"] == "switch"
    assert decision["activeKind"] == "fullscreen"
    assert decision["target"] == {"display": "main", "space": 1}


def test_space_decision_blocks_when_no_user_space_is_reachable() -> None:
    state = {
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
    decision = MODULE.decide_space_normalization(state)
    assert decision["action"] == "blocked"
    assert "no ordinary user Space" in decision["reason"]


def test_space_decision_blocks_unreadable_start() -> None:
    for state in (
        {"active_space": None, "displays": []},
        {
            "active_space": 4242,
            "displays": [
                {
                    "id": "main",
                    "active": True,
                    "current_space": 4242,
                    "spaces": [{"id": 1, "kind": "user"}],
                }
            ],
        },
    ):
        decision = MODULE.decide_space_normalization(state)
        assert decision["action"] == "blocked", state


def test_space_readback_verification() -> None:
    after = {
        "active_space": 1,
        "displays": [
            {
                "id": "main",
                "active": True,
                "current_space": 1,
                "spaces": [{"id": 1, "kind": "user"}, {"id": 2, "kind": "fullscreen"}],
            }
        ],
    }
    assert MODULE.verify_space_normalization(after, 1) == (True, None)
    ok, reason = MODULE.verify_space_normalization(after, 2)
    assert not ok and "expected 2" in reason
    wrong_kind = {
        "active_space": 2,
        "displays": [
            {
                "id": "main",
                "active": True,
                "current_space": 2,
                "spaces": [{"id": 2, "kind": "fullscreen"}],
            }
        ],
    }
    ok, reason = MODULE.verify_space_normalization(wrong_kind, 2)
    assert not ok and "not a user Space" in reason


def test_daemon_conflict_message_names_pid_socket_and_command() -> None:
    message = MODULE.daemon_conflict_message(
        {"socket": "/tmp/spool.sock", "pid": 1234}
    )
    assert "pid 1234" in message
    assert "/tmp/spool.sock" in message
    assert "spool quit" in message
    unknown = MODULE.daemon_conflict_message(
        {"socket": "/tmp/spool.sock", "pid": None}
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
