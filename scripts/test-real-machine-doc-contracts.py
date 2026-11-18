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

    contract_tooling_errors = contract["validate_evidence_descendant"](
        runtime,
        "b" * 40,
        [
            "scripts/check-doc-contracts",
            "scripts/test-real-machine-doc-contracts.py",
        ],
    )
    assert contract_tooling_errors == [], contract_tooling_errors

    errors = contract["validate_evidence_descendant"](
        runtime,
        "b" * 40,
        [
            "docs/agents/real-machine-regression.md",
            ".scratch/container-commands-hardening/issues/06-real-machine-evidence-contract.md",
            ".scratch/container-commands-hardening/spec.md",
            "crates/spool-platform/src/window_space_worker/supervisor.rs",
            "scripts/test-e2e",
        ],
    )

    assert not any("spec.md" in error for error in errors), errors
    assert any("supervisor.rs" in error and "runtime code" in error for error in errors), errors
    assert any("scripts/test-e2e" in error and "runtime code" in error for error in errors), errors


def test_evidence_content_allows_only_ticket_evidence_fields():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    before = """# 01: Worker

Status: claimed

- [ ] first acceptance
- [x] second acceptance

## Answer

old answer

## Notes

unchanged body
"""
    after = """# 01: Worker

Status: resolved

- [x] first acceptance
- [x] second acceptance

## Answer

new answer with evidence

## Notes

unchanged body
"""

    assert contract["validate_evidence_content"](path, before, after) == []


def test_evidence_content_allows_adding_final_ticket_answer():
    contract = evidence_contract()
    path = Path(".scratch/container-commands/issues/07-container-commands-acceptance.md")
    before = """# 07: Acceptance

Status: claimed

- [ ] first acceptance

## Notes

unchanged body
"""
    after = """# 07: Acceptance

Status: claimed

- [x] first acceptance

## Notes

unchanged body

## Answer

final answer
"""

    assert contract["validate_evidence_content"](path, before, after) == []


def test_evidence_content_rejects_ticket_body_or_acceptance_text_changes():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    before = """# 01: Worker

Status: claimed

- [ ] first acceptance

## Answer

old answer

## Notes

unchanged body
"""
    changed_acceptance = before.replace("first acceptance", "different acceptance")
    changed_body = before.replace("unchanged body", "changed body")

    errors = contract["validate_evidence_content"](path, before, changed_acceptance)
    assert any("outside Status, acceptance boxes, or Answer" in error for error in errors), errors
    errors = contract["validate_evidence_content"](path, before, changed_body)
    assert any("outside Status, acceptance boxes, or Answer" in error for error in errors), errors


def test_evidence_content_allows_only_current_head_evidence_in_runbook():
    contract = evidence_contract()
    path = Path("docs/agents/real-machine-regression.md")
    before = """# Runbook

Stable instructions.

## Current HEAD Evidence

- old evidence

## Evidence 与报告

Stable reporting rules.
"""
    after = """# Runbook

Stable instructions.

## Current HEAD Evidence

- current evidence

## Evidence 与报告

Stable reporting rules.
"""
    changed_instructions = after.replace("Stable instructions.", "Changed instructions.")

    assert contract["validate_evidence_content"](path, before, after) == []
    errors = contract["validate_evidence_content"](path, before, changed_instructions)
    assert any("outside Current HEAD Evidence" in error for error in errors), errors


def test_evidence_content_allows_only_spec_status_closeout():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/spec.md")
    before = """# Spec

> **Status:** ready-for-agent
> **Source:** stable

Stable body.
"""
    after = before.replace("ready-for-agent", "resolved")
    changed_body = after.replace("Stable body.", "Changed body.")

    assert contract["validate_evidence_content"](path, before, after) == []
    errors = contract["validate_evidence_content"](path, before, changed_body)
    assert any("outside Status" in error for error in errors), errors


def evidence_ticket_text(
    status="claimed",
    checked=True,
    requires="macos-27, accessibility, active_multi_space, window_space_write",
):
    marker = "x" if checked else " "
    return f"""# 01: Worker

Status: {status}
Requires: {requires}

- [{marker}] first acceptance
- [x] second acceptance

## Answer

Runtime code commit `aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa`.
RM-SPACE-002 `20261118T130312-90123` duration `11.448s` windows `147026,147027`.
RM-DISPLAY-003 `20261118T130336-90241` duration `15.369s` windows `147048`.
core `20261118T130523-90660` RM-SPACE-002 duration `11.145s` windows `148131,148132`;
RM-DISPLAY-003 duration `14.656s` windows `148170`.
"""


def resolved_evidence_ticket_text(
    include_command=True,
    profile_line=None,
    requires="macos-27, accessibility, active_multi_space, window_space_write",
):
    extra = []
    if include_command:
        extra.append("- `./scripts/test-fast`：PASS。")
    if profile_line is None:
        profile_line = (
            "- Profile：`macos-27` PASS；`accessibility` PASS；"
            "`active_multi_space` PASS；`window_space_write` PASS。"
        )
    if profile_line:
        extra.append(profile_line)
    base = evidence_ticket_text("resolved", checked=True, requires=requires).rstrip()
    return base + "\n" + "\n".join(extra) + "\n"


def parsed_evidence():
    return {
        "runtime_commit": "a" * 40,
        "cases": {
            "RM-SPACE-002": {
                "run_id": "20261118T130312-90123",
                "duration_seconds": 11.448,
                "windows": ["147026", "147027"],
            },
            "RM-DISPLAY-003": {
                "run_id": "20261118T130336-90241",
                "duration_seconds": 15.369,
                "windows": ["147048"],
            },
        },
        "core_run_id": "20261118T130523-90660",
        "core_cases": {
            "RM-SPACE-002": {
                "duration_seconds": 11.145,
                "windows": ["148131", "148132"],
            },
            "RM-DISPLAY-003": {
                "duration_seconds": 14.656,
                "windows": ["148170"],
            },
        },
    }


def test_evidence_ticket_status_may_be_claimed_or_resolved_with_complete_evidence():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")

    assert contract["validate_evidence_ticket_text"](
        path, evidence_ticket_text("claimed", checked=False), parsed_evidence()
    ) == []
    assert contract["validate_evidence_ticket_text"](
        path, resolved_evidence_ticket_text(), parsed_evidence()
    ) == []
    unresolved_errors = contract["validate_evidence_ticket_text"](
        path, evidence_ticket_text("resolved", checked=False), parsed_evidence()
    )
    assert any("unchecked acceptance" in error for error in unresolved_errors), unresolved_errors


def test_ticket_07_may_remain_ready_for_agent_until_blockers_resolve():
    contract = evidence_contract()
    path = Path(".scratch/container-commands/issues/07-container-commands-acceptance.md")

    errors = contract["validate_evidence_ticket_text"](
        path, evidence_ticket_text("ready-for-agent", checked=False), parsed_evidence()
    )

    assert errors == [], errors


def test_resolved_ticket_without_command_or_outcome_is_rejected():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")

    errors = contract["validate_evidence_ticket_text"](
        path, evidence_ticket_text("resolved", checked=True), parsed_evidence()
    )

    assert any("executable command" in error for error in errors), errors
    assert any("outcome" in error and "PASS" in error for error in errors), errors


def test_resolved_ticket_with_missing_required_profile_is_rejected():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`active_multi_space` PASS；"
        "`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_resolved_ticket_with_wrong_profile_is_rejected():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`screen_capture` PASS；"
        "`active_multi_space` PASS；`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_resolved_ticket_with_generic_profile_pass_is_rejected():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line="- Profile：PASS。"),
        parsed_evidence(),
    )

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_existing_preflight_profile_list_format_is_accepted():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- 真机 profile：`./scripts/feature-preflight --deep --json` PASS，`blocked = []`；"
        "`macos-27`、`accessibility`、`active_multi_space`、`window_space_write` 全部 PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert errors == [], errors


def test_profile_fail_cannot_borrow_pass_from_later_entry():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`accessibility` FAIL；"
        "`active_multi_space` PASS；`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_duplicate_profile_fail_cannot_be_washed_by_later_pass():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`accessibility` FAIL；`accessibility` PASS；"
        "`active_multi_space` PASS；`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("`accessibility`" in error for error in errors), errors


def test_profile_tokens_are_case_sensitive():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`Accessibility` PASS；"
        "`active_multi_space` PASS；`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("`accessibility`" in error for error in errors), errors


def test_profile_pass_false_is_rejected():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`accessibility` PASS=false；"
        "`active_multi_space` PASS；`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("`accessibility`" in error for error in errors), errors


def test_profile_entry_with_blocked_status_is_rejected():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profile_line = (
        "- Profile：`macos-27` PASS；`accessibility` PASS but blocked；"
        "`active_multi_space` PASS；`window_space_write` PASS。"
    )

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line=profile_line),
        parsed_evidence(),
    )

    assert any("`accessibility`" in error for error in errors), errors


def test_requires_none_skips_profile_pass_requirements():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")

    errors = contract["validate_evidence_ticket_text"](
        path,
        resolved_evidence_ticket_text(profile_line="", requires="none"),
        parsed_evidence(),
    )

    assert errors == [], errors


def test_manifest_case_must_match_cases_jsonl_and_documented_case():
    contract = evidence_contract()
    evidence = {"status": "PASS", "duration_seconds": 11.448}
    record = {"case": "RM-SPACE-002", "status": "PASS", "duration_seconds": 11.448}
    manifest_record = {
        "case": "RM-SPACE-002",
        "status": "FAIL",
        "duration_seconds": 10.0,
    }

    errors = contract["validate_manifest_case_consistency"](
        "RM-SPACE-002", evidence, manifest_record, record
    )

    assert any("manifest status" in error and "cases.jsonl" in error for error in errors), errors
    assert any("manifest duration" in error and "cases.jsonl" in error for error in errors), errors


def test_single_case_manifest_and_jsonl_collections_must_match():
    contract = evidence_contract()
    manifest = {
        "cases": [
            {"case": "RM-SPACE-002"},
            {"case": "RM-DISPLAY-003"},
        ]
    }
    records = [
        {"case": "RM-SPACE-002"},
        {"case": "RM-SPACE-002"},
    ]

    errors = contract["validate_single_case_collection"](
        "RM-SPACE-002", manifest, records
    )

    assert any("manifest" in error and "exactly one" in error for error in errors), errors
    assert any("cases.jsonl" in error and "exactly one" in error for error in errors), errors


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
- Core `RM-SPACE-002`：duration `11.145s`，window IDs `148131,148132`。
- Core `RM-DISPLAY-003`：duration `14.656s`，window IDs `148170`。

## Evidence 与报告
"""

    assert contract["parse_current_evidence"](pending)["pending"] is True
    parsed = contract["parse_current_evidence"](complete)
    assert parsed["runtime_commit"] == "a" * 40, parsed
    assert parsed["cases"]["RM-SPACE-002"]["windows"] == ["147026", "147027"], parsed
    assert parsed["cases"]["RM-DISPLAY-003"]["duration_seconds"] == 15.369, parsed
    assert parsed["core_run_id"] == "20261118T130523-90660", parsed
    assert parsed["core_cases"]["RM-SPACE-002"]["windows"] == ["148131", "148132"], parsed
    assert parsed["core_cases"]["RM-DISPLAY-003"]["duration_seconds"] == 14.656, parsed


def test_manifest_retains_case_duration_for_core_contract_checks():
    runner = runpy.run_path(str(ROOT / "scripts" / "real-machine-regression"))
    manifest = {"cases": [{"case": "RM-SPACE-002", "status": "PENDING"}]}
    record = {
        "case": "RM-SPACE-002",
        "status": "PASS",
        "reason": None,
        "duration_seconds": 11.145,
    }

    runner["update_manifest_case"](manifest, record)

    assert manifest["cases"][0]["duration_seconds"] == 11.145, manifest


def test_command_output_is_stripped_for_git_hashes():
    contract = evidence_contract()
    assert contract["command"]("printf", "abc123\n") == "abc123"


if __name__ == "__main__":
    test_suite_must_match_the_runbook_section()
    test_case_class_profile_and_capability_must_match_runner()
    test_aggregated_capability_requires_matching_granularity_rationale()
    test_evidence_descendant_may_only_change_evidence_documents()
    test_evidence_content_allows_only_ticket_evidence_fields()
    test_evidence_content_rejects_ticket_body_or_acceptance_text_changes()
    test_evidence_content_allows_adding_final_ticket_answer()
    test_evidence_content_allows_only_current_head_evidence_in_runbook()
    test_evidence_ticket_status_may_be_claimed_or_resolved_with_complete_evidence()
    test_ticket_07_may_remain_ready_for_agent_until_blockers_resolve()
    test_resolved_ticket_without_command_or_outcome_is_rejected()
    test_resolved_ticket_with_missing_required_profile_is_rejected()
    test_resolved_ticket_with_wrong_profile_is_rejected()
    test_resolved_ticket_with_generic_profile_pass_is_rejected()
    test_existing_preflight_profile_list_format_is_accepted()
    test_profile_fail_cannot_borrow_pass_from_later_entry()
    test_duplicate_profile_fail_cannot_be_washed_by_later_pass()
    test_profile_tokens_are_case_sensitive()
    test_profile_pass_false_is_rejected()
    test_profile_entry_with_blocked_status_is_rejected()
    test_requires_none_skips_profile_pass_requirements()
    test_manifest_case_must_match_cases_jsonl_and_documented_case()
    test_single_case_manifest_and_jsonl_collections_must_match()
    test_current_evidence_recognizes_pending_and_runtime_metadata()
    test_manifest_retains_case_duration_for_core_contract_checks()
    test_command_output_is_stripped_for_git_hashes()
    print("real-machine doc contract tests passed")
