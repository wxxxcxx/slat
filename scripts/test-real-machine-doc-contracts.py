#!/usr/bin/env python3
"""Unit tests for the real-machine runbook/runner contract."""
from __future__ import annotations

import runpy
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent
CHECK_DOC_CONTRACTS = ROOT / "scripts" / "check-doc-contracts"


def case(**overrides):
    values = {
        "case_id": "RM-SPACE-002",
        "title": "Two-window Container Space move and restore",
        "suite": "core",
        "execution_class": "desktop-disruptive",
        "profiles": ("macos-27", "accessibility", "multi-space", "skylight"),
        "granularity_rationale": None,
    }
    values.update(overrides)
    return SimpleNamespace(**values)


def validate(cases, document):
    module = runpy.run_path(str(CHECK_DOC_CONTRACTS))
    return module["validate_real_machine_runbook_contract"](cases, document)


def evidence_contract():
    return runpy.run_path(str(CHECK_DOC_CONTRACTS))


def test_suite_must_match_the_runbook_section():
    document = """## Core Cases

## Conditional Cases

### RM-SPACE-002 — Two-window Container Space move and restore

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Two-window Container Space move and restore
"""

    errors = validate([case()], document)

    assert any("suite core" in error and "conditional" in error for error in errors), errors


def test_case_class_profile_and_capability_must_match_runner():
    document = """## Core Cases

### RM-SPACE-002 — A different capability

- Class：agent-safe
- Profile：macos-27、multi-space、skylight
- Capability：A different capability
"""

    errors = validate([case()], document)

    assert any("agent-safe" in error and "desktop-disruptive" in error for error in errors), errors
    assert any("profile" in error and "accessibility" in error for error in errors), errors
    assert any("capability" in error and "Two-window" in error for error in errors), errors


def test_aggregated_capability_requires_matching_granularity_rationale():
    rationale = "Forward and restore share one fixture and one user-visible move capability."
    document = """## Core Cases

### RM-SPACE-002 — Two-window Container Space move and restore

- Class：desktop-disruptive
- Profile：macos-27、accessibility、multi-space、skylight
- Capability：Two-window Container Space move and restore
"""

    errors = validate([case(granularity_rationale=rationale)], document)

    assert any("granularity" in error and rationale in error for error in errors), errors


def test_evidence_descendant_may_only_change_evidence_documents():
    contract = evidence_contract()
    runtime = "a" * 40

    assert contract["validate_evidence_descendant"](
        runtime,
        runtime,
        [],
    ) == []

    errors = contract["validate_evidence_descendant"](
        runtime,
        "b" * 40,
        [
            "docs/agents/real-machine-regression.md",
            ".scratch/container-commands-hardening/issues/06-real-machine-evidence-contract.md",
            "crates/spool-platform/src/window_space_worker/supervisor.rs",
        ],
    )

    assert any("supervisor.rs" in error and "runtime code" in error for error in errors), errors


def test_current_evidence_recognizes_pending_and_runtime_metadata():
    contract = evidence_contract()
    pending = """## Current HEAD Evidence

- Status：`PENDING_FINAL_ORCHESTRATION_RUN_ID`。

## Evidence 与报告
"""
    complete = """## Current HEAD Evidence

- Runtime code commit：`aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa`，clean worktree。
- `RM-SPACE-002`：run `20261118T130312-90123`，PASS，duration `11.448s`，window IDs `147026,147027`。
- `RM-DISPLAY-003`：run `20261118T130336-90241`，PASS，duration `15.369s`，window IDs `147048`。
- Full core suite：run `20261118T130523-90660`，16/16 PASS。

## Evidence 与报告
"""

    assert contract["parse_current_evidence"](pending)["pending"] is True
    parsed = contract["parse_current_evidence"](complete)
    assert parsed["runtime_commit"] == "a" * 40, parsed
    assert parsed["cases"]["RM-SPACE-002"]["windows"] == ["147026", "147027"], parsed
    assert parsed["cases"]["RM-DISPLAY-003"]["duration_seconds"] == 15.369, parsed
    assert parsed["core_run_id"] == "20261118T130523-90660", parsed


def test_command_output_is_stripped_for_git_hashes():
    contract = evidence_contract()
    assert contract["command"]("printf", "abc123\n") == "abc123"


if __name__ == "__main__":
    test_suite_must_match_the_runbook_section()
    test_case_class_profile_and_capability_must_match_runner()
    test_aggregated_capability_requires_matching_granularity_rationale()
    test_evidence_descendant_may_only_change_evidence_documents()
    test_current_evidence_recognizes_pending_and_runtime_metadata()
    test_command_output_is_stripped_for_git_hashes()
    print("real-machine doc contract tests passed")
