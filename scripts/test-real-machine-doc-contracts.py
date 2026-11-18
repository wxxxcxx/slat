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


if __name__ == "__main__":
    test_suite_must_match_the_runbook_section()
    test_case_class_profile_and_capability_must_match_runner()
    test_aggregated_capability_requires_matching_granularity_rationale()
    print("real-machine doc contract tests passed")
