#!/usr/bin/env python3
"""Unit tests for the real-machine runbook/runner contract."""
from __future__ import annotations

import re
import runpy
import tempfile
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


def test_missing_runtime_copy_is_allowed_only_for_new_tickets():
    contract = evidence_contract()

    assert (
        contract["validate_missing_runtime_copy"](
            Path(".scratch/known-spaces-deepening/issues/07-human-required-acceptance.md")
        )
        == []
    ), "a ticket created after the runtime commit has no frozen content to rewrite"

    rejected = contract["validate_missing_runtime_copy"](
        Path("docs/agents/real-machine-regression.md")
    )
    assert rejected, "a missing runbook copy must not be tolerated"

    assert contract["is_allowed_post_runtime_path"](
        Path(".scratch/evidence-contract-hardening/spec.md")
    ), "a spec created after the runtime commit must be allowed"

def test_cfg_test_regions_cover_block_and_inline_modules():
    contract = evidence_contract()
    lines = [
        "fn production() {}",
        "#[cfg(test)]",
        "mod tests {",
        "    fn helper() {}",
        "}",
        "fn more_production() {}",
        "#[cfg(test)] mod inline { fn probe() {} }",
    ]

    regions = contract["cfg_test_regions"](lines)

    assert regions == [(2, 5), (7, 7)], regions
    assert contract["ranges_inside"]([(3, 4)], regions)
    assert not contract["ranges_inside"]([(1, 1)], regions), "production line reported as test"
    assert not contract["ranges_inside"](
        [(4, 6)], regions
    ), "a change straddling the test module boundary must not be test-only"


def test_test_module_files_are_recognised_from_their_parent_declaration():
    contract = evidence_contract()

    assert contract["is_test_module_file"](
        Path("crates/spool-daemon/src/engine_host/tests.rs")
    ), "a module declared by #[cfg(test)] mod tests; is a test file"
    assert not contract["is_test_module_file"](
        Path("crates/spool-daemon/src/engine_host.rs")
    ), "the declaring parent also holds production code"
    assert not contract["is_test_module_file"](Path("crates/spool-domain/src/lib.rs"))


def test_post_runtime_allowed_changes_states_one_rule():
    contract = evidence_contract()

    ticket = contract["post_runtime_allowed_changes"](
        Path(".scratch/known-spaces-deepening/issues/08-resolve-known-spaces-tickets.md")
    )
    assert "Evidence" in ticket, ticket
    assert "Answer" in ticket, ticket

    runbook = contract["post_runtime_allowed_changes"](
        Path("docs/agents/real-machine-regression.md")
    )
    assert runbook == "## Current HEAD Evidence", runbook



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
    assert any("allowed: Status, Evidence, acceptance boxes, and ## Answer" in error for error in errors), errors
    errors = contract["validate_evidence_content"](path, before, changed_body)
    assert any("allowed: Status, Evidence, acceptance boxes, and ## Answer" in error for error in errors), errors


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
    del include_command, profile_line
    base = evidence_ticket_text("resolved", checked=True, requires=requires)
    return base.replace(
        "\nRequires:",
        "\nEvidence: .scratch/container-commands-hardening/evidence.json\nRequires:",
        1,
    )


def parsed_evidence():
    return {
        "runtime_commit": "cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29",
        "cases": {
            "RM-SPACE-002": {
                "run_id": "20261120T051532-2503",
                "duration_seconds": 11.587,
                "windows": ["169829", "169830"],
            },
            "RM-DISPLAY-003": {
                "run_id": "20261120T051551-2705",
                "duration_seconds": 14.826,
                "windows": ["169851"],
            },
        },
        "core_run_id": "20261120T050959-873",
        "core_cases": {
            "RM-SPACE-002": {
                "duration_seconds": 11.009,
                "windows": ["169767", "169768"],
            },
            "RM-DISPLAY-003": {
                "duration_seconds": 14.542,
                "windows": ["169806"],
            },
        },
    }


def test_ticket_quoting_the_answer_heading_in_prose_still_closes():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    prose = "The allowed fields are `## Answer`, `## Notes`, and `Status`.\n\n"
    text = evidence_ticket_with_evidence("resolved", checked=True).replace(
        "\n- [x] first acceptance", f"\n{prose}- [x] first acceptance", 1
    )

    assert contract["validate_evidence_ticket_text"](path, text, parsed_evidence()) == []


def test_evidence_contract_tickets_are_discovered_from_the_tracker_layout():
    contract = evidence_contract()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        declares = root / ".scratch/alpha/issues/01-declares-evidence.md"
        silent = root / ".scratch/beta/issues/02-without-evidence.md"
        for path, body in (
            (declares, "Status: claimed\n\nEvidence: .scratch/alpha/evidence.json\n"),
            (silent, "Status: claimed\n"),
        ):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body, encoding="utf-8")

        discovered = contract["evidence_contract_tickets"](root)

    assert discovered == [Path(".scratch/alpha/issues/01-declares-evidence.md")], discovered


def test_resolved_ticket_that_needs_a_profile_must_record_evidence():
    contract = evidence_contract()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        required = root / ".scratch/alpha/issues/01-resolved-needing-a-profile.md"
        optional = root / ".scratch/alpha/issues/02-resolved-without-profile.md"
        for path, body in (
            (required, "Status: resolved\n\nRequires: active_multi_space\n"),
            (optional, "Status: resolved\n\nRequires: none\n"),
        ):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body, encoding="utf-8")

        discovered = contract["evidence_contract_tickets"](root)

    assert discovered == [Path(".scratch/alpha/issues/01-resolved-needing-a-profile.md")], discovered


def test_evidence_ticket_status_may_be_claimed_or_resolved_with_complete_evidence():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")

    assert contract["validate_evidence_ticket_text"](
        path, evidence_ticket_with_evidence("claimed", checked=False), parsed_evidence()
    ) == []
    assert contract["validate_evidence_ticket_text"](
        path, resolved_evidence_ticket_text(), parsed_evidence()
    ) == []
    unresolved_errors = contract["validate_evidence_ticket_text"](
        path, evidence_ticket_with_evidence("resolved", checked=False), parsed_evidence()
    )
    assert any("unchecked acceptance" in error for error in unresolved_errors), unresolved_errors


def evidence_ticket_with_evidence(
    status="claimed",
    checked=False,
    feature="container-commands-hardening",
):
    return evidence_ticket_text(status, checked=checked).replace(
        "\nRequires:",
        f"\nEvidence: .scratch/{feature}/evidence.json\nRequires:",
        1,
    )


def test_evidence_ticket_may_carry_any_triage_label_claimed_or_resolved():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")

    for status in ("needs-triage", "needs-info", "ready-for-agent", "ready-for-human", "claimed"):
        errors = contract["validate_evidence_ticket_text"](
            path, evidence_ticket_with_evidence(status), parsed_evidence()
        )
        assert errors == [], (status, errors)

    assert contract["validate_evidence_ticket_text"](
        path, resolved_evidence_ticket_text(), parsed_evidence()
    ) == [], "resolved tickets stay valid"

    rejected = contract["validate_evidence_ticket_text"](
        path, evidence_ticket_with_evidence("blocked"), parsed_evidence()
    )
    assert any("Status" in error for error in rejected), rejected


def test_evidence_must_live_in_the_ticket_feature_directory():
    contract = evidence_contract()
    path = Path(".scratch/container-commands/issues/05-move-container-to-space.md")

    foreign = evidence_ticket_with_evidence("claimed", feature="container-commands-hardening")
    errors = contract["validate_evidence_ticket_text"](path, foreign, parsed_evidence())
    assert any("own feature directory" in error for error in errors), errors

    own = evidence_ticket_with_evidence("claimed", feature="container-commands")
    assert contract["validate_evidence_ticket_text"](path, own, parsed_evidence()) == []


def test_evidence_ticket_must_declare_exactly_one_evidence_path():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    doubled = evidence_ticket_text("claimed").replace(
        "\nRequires:",
        "\nEvidence: .scratch/container-commands-hardening/evidence.json"
        "\nEvidence: .scratch/container-commands-hardening/evidence.json\nRequires:",
        1,
    )

    errors = contract["validate_evidence_ticket_text"](path, doubled, parsed_evidence())
    assert len(errors) == 1, errors
    assert "exactly one Evidence" in errors[0], errors

    resolved = evidence_ticket_text("resolved", checked=True)
    errors = contract["validate_evidence_ticket_text"](path, resolved, parsed_evidence())
    assert len(errors) == 1, errors
    assert "exactly one Evidence" in errors[0], errors

    claimed = evidence_ticket_text("claimed", checked=False)
    assert contract["validate_evidence_ticket_text"](path, claimed, parsed_evidence()) == [], (
        "evidence is required once a ticket closes, not while it is open"
    )


def test_open_evidence_ticket_needs_no_answer_section():
    contract = evidence_contract()
    path = Path(".scratch/residual-runtime-risks/issues/01-confirmed-writes-only-seed-echo-suppression.md")
    text = """# 01: Worker

Status: ready-for-agent
Evidence: .scratch/residual-runtime-risks/evidence.json
Requires: none

- [ ] first acceptance

## Comments

- nobody yet
"""

    assert contract["validate_evidence_ticket_text"](path, text, parsed_evidence()) == []



def test_historical_evidence_is_valid_without_matching_the_current_run():
    contract = evidence_contract()
    ticket = Path(".scratch/engine-loop/issues/01-engine-loop-single-cycle-loop-hz.md")
    text = (ROOT / ticket).read_text(encoding="utf-8")

    errors = contract["validate_resolved_evidence_answer"](ticket, text, parsed_evidence())

    assert errors == [], errors


def test_evidence_commit_must_not_be_newer_than_the_recorded_runtime():
    contract = evidence_contract()
    ticket = Path(".scratch/engine-loop/issues/01-engine-loop-single-cycle-loop-hz.md")
    at_recorded = {"runtime_commit": "c" * 40}

    assert contract["validate_evidence_runtime_commit"](
        ticket, at_recorded, "c" * 40, lambda ancestor, descendant: False
    ) == [], "the recorded runtime commit itself is always acceptable"

    assert contract["validate_evidence_runtime_commit"](
        ticket, {"runtime_commit": "b" * 40}, "c" * 40, lambda ancestor, descendant: True
    ) == [], "an earlier commit stays valid"

    rejected = contract["validate_evidence_runtime_commit"](
        ticket, {"runtime_commit": "b" * 40}, "c" * 40, lambda ancestor, descendant: False
    )
    assert any("not at or before" in error for error in rejected), rejected

    unresolved = contract["validate_evidence_runtime_commit"](
        ticket, {"runtime_commit": "b" * 40}, "c" * 40, lambda ancestor, descendant: None
    )
    assert any("cannot be resolved" in error for error in unresolved), unresolved



def test_triage_label_document_lists_the_status_strings_the_guard_accepts():
    contract = evidence_contract()
    document = (ROOT / "docs/agents/triage-labels.md").read_text(encoding="utf-8")

    rows = re.findall(r"^\| `[a-z-]+` \| `([a-z-]+)` \|", document, re.MULTILINE)

    assert set(rows) == set(contract["TRIAGE_STATUSES"]), rows






def valid_structured_evidence():
    contract = evidence_contract()
    return contract["load_structured_evidence"](
        Path(".scratch/container-commands-hardening/evidence.json")
    )


def validate_structured(evidence, profiles=("macos-27", "accessibility", "active_multi_space", "window_space_write")):
    contract = evidence_contract()
    return contract["validate_structured_evidence"](
        Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md"),
        evidence,
        profiles,
        parsed_evidence(),
    )


def test_resolved_ticket_without_command_or_outcome_is_rejected():
    evidence = valid_structured_evidence()
    evidence["commands"] = []
    evidence["outcome"] = "FAIL"

    errors = validate_structured(evidence)

    assert any("commands" in error for error in errors), errors
    assert any("outcome" in error and "PASS" in error for error in errors), errors


def test_resolved_ticket_with_missing_required_profile_is_rejected():
    evidence = valid_structured_evidence()
    del evidence["profiles"]["accessibility"]

    errors = validate_structured(evidence)

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_resolved_ticket_with_wrong_profile_is_rejected():
    evidence = valid_structured_evidence()
    del evidence["profiles"]["accessibility"]
    evidence["profiles"]["screen_capture"] = "PASS"

    errors = validate_structured(evidence)

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_resolved_ticket_with_generic_profile_pass_is_rejected():
    evidence = valid_structured_evidence()
    evidence["profiles"] = {"PASS": "PASS"}

    errors = validate_structured(evidence)

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_existing_preflight_profile_list_format_is_accepted():
    assert validate_structured(valid_structured_evidence()) == []


def test_profile_fail_cannot_borrow_pass_from_later_entry():
    evidence = valid_structured_evidence()
    evidence["profiles"]["accessibility"] = "FAIL"

    errors = validate_structured(evidence)

    assert any("accessibility" in error and "PASS" in error for error in errors), errors


def test_duplicate_profile_fail_cannot_be_washed_by_later_pass():
    contract = evidence_contract()

    try:
        contract["parse_structured_evidence"](
            '{"profiles":{"accessibility":"FAIL","accessibility":"PASS"}}'
        )
    except ValueError as error:
        assert "duplicate evidence key" in str(error), error
    else:
        raise AssertionError("duplicate evidence key was accepted")


def test_profile_tokens_are_case_sensitive():
    evidence = valid_structured_evidence()
    evidence["profiles"]["Accessibility"] = evidence["profiles"].pop("accessibility")

    errors = validate_structured(evidence)

    assert any("`accessibility`" in error for error in errors), errors


def test_profile_pass_false_is_rejected():
    evidence = valid_structured_evidence()
    evidence["profiles"]["accessibility"] = "PASS=false"

    errors = validate_structured(evidence)

    assert any("`accessibility`" in error for error in errors), errors


def test_profile_entry_with_blocked_status_is_rejected():
    evidence = valid_structured_evidence()
    evidence["profiles"]["accessibility"] = "BLOCKED"

    errors = validate_structured(evidence)

    assert any("`accessibility`" in error for error in errors), errors


def test_requires_none_skips_profile_pass_requirements():
    assert validate_structured(valid_structured_evidence(), profiles=()) == []


def test_manual_evidence_can_replace_run_ids_for_non_container_tickets():
    contract = evidence_contract()
    evidence = valid_structured_evidence()
    evidence["runtime_commit"] = "b" * 40
    evidence["runs"] = []
    evidence["manual_observations"] = [
        {"check": "screen capture denied but geometry write passes", "status": "PASS"}
    ]

    assert contract["validate_structured_evidence"](
        Path(".scratch/split-handle-bounds/issues/07-handle-drag-tracks-pointer.md"),
        evidence,
        ("macos-27", "accessibility"),
        None,
    ) == []


def test_pending_global_evidence_allows_ticket_local_manifest_evidence():
    contract = evidence_contract()
    evidence = valid_structured_evidence()
    evidence["runtime_commit"] = "a" * 40
    evidence["runs"] = [
        {
            "run_id": "20261119T184708-72728",
            "case": "RM-PERF-003",
            "status": "PASS",
            "dirty": False,
        }
    ]

    errors = contract["validate_structured_evidence"](
        Path(".scratch/engine-loop/issues/01-engine-loop-single-cycle-loop-hz.md"),
        evidence,
        (),
        {"pending": True, "section": "PENDING_FINAL_ORCHESTRATION_RUN_ID"},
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
    test_missing_runtime_copy_is_allowed_only_for_new_tickets()
    test_cfg_test_regions_cover_block_and_inline_modules()
    test_test_module_files_are_recognised_from_their_parent_declaration()
    test_post_runtime_allowed_changes_states_one_rule()
    test_evidence_content_allows_only_ticket_evidence_fields()
    test_evidence_content_rejects_ticket_body_or_acceptance_text_changes()
    test_evidence_content_allows_adding_final_ticket_answer()
    test_evidence_content_allows_only_current_head_evidence_in_runbook()
    test_evidence_content_allows_only_spec_status_closeout()
    test_ticket_quoting_the_answer_heading_in_prose_still_closes()
    test_evidence_contract_tickets_are_discovered_from_the_tracker_layout()
    test_resolved_ticket_that_needs_a_profile_must_record_evidence()
    test_evidence_ticket_status_may_be_claimed_or_resolved_with_complete_evidence()
    test_evidence_ticket_may_carry_any_triage_label_claimed_or_resolved()
    test_evidence_must_live_in_the_ticket_feature_directory()
    test_evidence_ticket_must_declare_exactly_one_evidence_path()
    test_open_evidence_ticket_needs_no_answer_section()
    test_historical_evidence_is_valid_without_matching_the_current_run()
    test_evidence_commit_must_not_be_newer_than_the_recorded_runtime()
    test_triage_label_document_lists_the_status_strings_the_guard_accepts()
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
    test_manual_evidence_can_replace_run_ids_for_non_container_tickets()
    test_pending_global_evidence_allows_ticket_local_manifest_evidence()
    test_manifest_case_must_match_cases_jsonl_and_documented_case()
    test_single_case_manifest_and_jsonl_collections_must_match()
    test_current_evidence_recognizes_pending_and_runtime_metadata()
    test_manifest_retains_case_duration_for_core_contract_checks()
    test_command_output_is_stripped_for_git_hashes()
    print("real-machine doc contract tests passed")
