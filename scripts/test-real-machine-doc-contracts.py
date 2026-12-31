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

    documented_only = document + f"- Granularity：{rationale}\n"
    errors = validate([case()], documented_only)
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
            "docs/agents/commit-workflow.md",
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
            "crates/slat-platform-macos/src/window_space_worker/supervisor.rs",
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
        Path("crates/slat-daemon/src/engine_host/tests.rs")
    ), "a module declared by #[cfg(test)] mod tests; is a test file"
    assert not contract["is_test_module_file"](
        Path("crates/slat-daemon/src/engine_host.rs")
    ), "the declaring parent also holds production code"
    assert not contract["is_test_module_file"](Path("crates/slat-platform-api/src/legacy/mod.rs"))


def test_post_runtime_allowed_changes_states_one_rule():
    contract = evidence_contract()

    ticket = contract["post_runtime_allowed_changes"](
        Path(".scratch/known-spaces-deepening/issues/08-resolve-known-spaces-tickets.md")
    )
    assert "Evidence" in ticket, ticket
    assert "Answer" in ticket, ticket
    assert "Comments" in ticket, ticket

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
    assert any("allowed: Status, Evidence, acceptance boxes, ## Answer, and ## Comments" in error for error in errors), errors
    errors = contract["validate_evidence_content"](path, before, changed_body)
    assert any("allowed: Status, Evidence, acceptance boxes, ## Answer, and ## Comments" in error for error in errors), errors


ALLOWED_TICKET_FIELDS = {
    "Status": "Status",
    "Evidence": "Evidence",
    "acceptance boxes": "验收框",
    "## Answer": "## Answer",
    "## Comments": "## Comments",
}
DOC_FIELD_NAMES = {
    "验收框": "acceptance boxes",
    "验收框状态": "acceptance boxes",
}


def doc_field_tokens(cell: str):
    tokens = set()
    for raw in re.split(r"[、与]", cell):
        token = raw.strip().strip("`").strip(":").strip()
        if token:
            tokens.add(DOC_FIELD_NAMES.get(token, token))
    return tokens


def test_ticket_permission_lists_come_from_one_fact():
    contract = evidence_contract()
    allowed = contract["post_runtime_allowed_changes"](FIXTURE_TICKET)
    tokens = [
        token.strip()
        for token in allowed.replace(" and ", ", ").split(",")
        if token.strip()
    ]

    assert set(tokens) == set(ALLOWED_TICKET_FIELDS), tokens

    tracker = (ROOT / "docs/agents/issue-tracker.md").read_text(encoding="utf-8")
    row = next(
        line
        for line in tracker.splitlines()
        if line.startswith("| `.scratch/<feature>/issues/*.md`")
    )
    runbook = (ROOT / "docs/agents/real-machine-regression.md").read_text(encoding="utf-8")
    permission_line = next(
        line for line in runbook.splitlines() if "post_runtime_allowed_changes()" in line
    )

    ticket_clause = permission_line.split("Ticket 只允许", 1)[1].split("；", 1)[0]

    tracker_cell = row.split("|")[2]
    assert doc_field_tokens(tracker_cell) == set(ALLOWED_TICKET_FIELDS), tracker_cell
    assert doc_field_tokens(ticket_clause) == set(ALLOWED_TICKET_FIELDS), ticket_clause

    for field, marker in ALLOWED_TICKET_FIELDS.items():
        assert marker in row, (field, row)
        assert marker in ticket_clause, (field, ticket_clause)


def test_evidence_content_rejects_a_requires_change():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    before = """# 01: Worker

Status: resolved

Requires: none

- [x] first acceptance

## Answer

answer

## Comments

- note
"""
    relaxed = before.replace("Requires: none", "Requires: macos-27")
    dropped = before.replace("Requires: none\n\n", "")

    assert contract["validate_evidence_content"](path, before, before) == []
    assert contract["validate_evidence_content"](path, before, relaxed), (
        "adding a profile requirement after the run must force a new runtime commit"
    )
    assert contract["validate_evidence_content"](path, before, dropped), (
        "dropping a profile requirement must not be an evidence-only edit"
    )


def test_evidence_content_allows_ticket_comments_only():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    before = """# 01: Worker

Status: resolved

- [x] first acceptance

## Answer

old answer

## Comments

- first note
"""
    comments_only = before.replace("- first note", "- first note\n- triage note added later")
    added_comments = before.replace(
        "## Comments\n\n- first note\n",
        "## Comments\n\n- first note\n\n- triage note added later\n",
    )
    changed_body = before.replace("first acceptance", "different acceptance")

    assert contract["validate_evidence_content"](path, before, comments_only) == []
    assert contract["validate_evidence_content"](path, before, added_comments) == []
    assert contract["validate_evidence_content"](path, before, changed_body), (
        "a body change next to the comments must still be rejected"
    )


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


FIXTURE_TICKET = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")


def recorded_evidence(ticket=FIXTURE_TICKET, root=ROOT):
    contract = evidence_contract()
    text = (root / ticket).read_text(encoding="utf-8")
    path = contract["evidence_reference"](text)
    if path is None:
        raise AssertionError(f"{ticket} declares no single Evidence path")
    try:
        return contract["load_evidence_document"](path, root)
    except ValueError as error:
        raise AssertionError(f"recorded evidence {path} is required: {error}") from error


def parsed_evidence(evidence=None):
    evidence = recorded_evidence() if evidence is None else evidence
    cases = {}
    core_cases = {}
    core_run_id = None
    core_passed = None
    core_total = None
    for run in evidence.get("runs", []):
        title = run.get("case")
        if title == "core":
            core_run_id = run.get("run_id")
            core_passed = run.get("passed")
            core_total = run.get("total")
            for entry in run.get("cases", []):
                core_cases[entry["case"]] = {
                    "duration_seconds": entry.get("duration_seconds"),
                    "windows": [str(value) for value in entry.get("window_ids", [])],
                }
            continue
        cases[title] = {
            "run_id": run.get("run_id"),
            "duration_seconds": run.get("duration_seconds"),
            "windows": [str(value) for value in run.get("window_ids", [])],
        }
    return {
        "pending": False,
        "runtime_commit": evidence.get("runtime_commit"),
        "cases": cases,
        "core_run_id": core_run_id,
        "core_passed": core_passed,
        "core_total": core_total,
        "core_cases": core_cases,
    }


def test_fixture_runbook_is_built_from_the_recorded_evidence():
    evidence = recorded_evidence()
    derived = parsed_evidence(evidence)

    for run in evidence["runs"]:
        if run["case"] == "core":
            assert derived["core_run_id"] == run["run_id"], derived
            continue
        documented = derived["cases"][run["case"]]
        assert documented["run_id"] == run["run_id"], documented
        assert documented["duration_seconds"] == run["duration_seconds"], documented
        assert documented["windows"] == run["window_ids"], documented

    tampered = recorded_evidence()
    tampered["runs"][0]["duration_seconds"] = 1.5
    tampered["runtime_commit"] = "d" * 40
    followed = parsed_evidence(tampered)

    assert followed["runtime_commit"] == "d" * 40, followed
    assert followed["cases"][tampered["runs"][0]["case"]]["duration_seconds"] == 1.5, followed


def test_missing_recorded_evidence_fails_loudly():
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        silent = root / ".scratch/alpha/issues/01-without-evidence.md"
        absent = root / ".scratch/beta/issues/02-missing-document.md"
        for path, body in (
            (silent, "Status: claimed\n\n- [ ] first acceptance\n"),
            (
                absent,
                "Status: claimed\n\nEvidence: .scratch/beta/evidence.json\n\n- [ ] first acceptance\n",
            ),
        ):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body, encoding="utf-8")

        for ticket, expected in (
            (Path(".scratch/alpha/issues/01-without-evidence.md"), "Evidence"),
            (Path(".scratch/beta/issues/02-missing-document.md"), ".scratch/beta/evidence.json"),
        ):
            try:
                recorded_evidence(ticket, root)
            except AssertionError as error:
                assert expected in str(error), (ticket, error)
            else:
                raise AssertionError(f"{ticket} produced a fixture without recorded evidence")


def test_evidence_documents_are_discovered_from_the_tickets_that_declare_them():
    contract = evidence_contract()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        ticket = root / ".scratch/alpha/issues/01-declares.md"
        ticket.parent.mkdir(parents=True)
        ticket.write_text(
            "Status: claimed\n\nEvidence: .scratch/alpha/runs.json\n\n- [ ] first acceptance\n",
            encoding="utf-8",
        )
        document = root / ".scratch/alpha/runs.json"
        document.write_text(
            '{"schema": "slat-feature-evidence-v1", "runtime_commit": "'
            + "a" * 40
            + '", "outcome": "PASS"}',
            encoding="utf-8",
        )

        documents = contract["recorded_evidence_documents"](root)

        assert list(documents) == [Path(".scratch/alpha/runs.json")], documents

        empty = root / "empty-tracker"
        (empty / ".scratch").mkdir(parents=True)
        try:
            contract["recorded_evidence_documents"](empty)
        except ValueError as error:
            assert "declare" in str(error), error
        else:
            raise AssertionError("an empty tracker must not pass the agreement check")


def test_window_id_json_types_are_not_a_conflict():
    contract = evidence_contract()
    documents = {
        Path(".scratch/alpha/evidence.json"): {
            "runs": [{"run_id": "20260101T000000-1", "window_ids": [1, 2]}]
        },
        Path(".scratch/beta/evidence.json"): {
            "runs": [{"run_id": "20260101T000000-1", "window_ids": ["1", "2"]}]
        },
    }

    assert contract["validate_recorded_evidence_agreement"](documents) == []


def test_claimed_run_facts_are_read_against_the_runbook():
    contract = evidence_contract()
    ticket = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    profiles = ("macos-27", "accessibility", "active_multi_space", "window_space_write")

    assert contract["validate_structured_evidence"](
        ticket, recorded_evidence(), profiles, parsed_evidence()
    ) == []

    tampered = recorded_evidence()
    tampered["runs"][0]["duration_seconds"] = 99.125
    duration_errors = contract["validate_structured_evidence"](
        ticket, tampered, profiles, parsed_evidence()
    )
    assert any("duration_seconds" in error for error in duration_errors), duration_errors

    tampered = recorded_evidence()
    tampered["runs"][1]["window_ids"] = ["1"]
    window_errors = contract["validate_structured_evidence"](
        ticket, tampered, profiles, parsed_evidence()
    )
    assert any("window_ids" in error for error in window_errors), window_errors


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


def test_resolved_ticket_may_defer_a_marked_real_machine_box():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    deferred = resolved_evidence_ticket_text().replace(
        "- [x] first acceptance",
        "- [ ] first acceptance（待人工验收：真实桌面交互未执行）",
        1,
    )

    assert contract["validate_evidence_ticket_text"](
        path, deferred, parsed_evidence()
    ) == [], "an unchecked box that says it is deferred to a human stays truthful"

    unmarked = resolved_evidence_ticket_text().replace(
        "- [x] first acceptance",
        "- [ ] first acceptance",
        1,
    )
    errors = contract["validate_evidence_ticket_text"](
        path, unmarked, parsed_evidence()
    )
    assert any("unchecked acceptance" in error for error in errors), errors


def test_deferred_marker_excuses_only_profiles_on_its_own_line():
    contract = evidence_contract()
    path = Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md")
    text = "- RM-INPUT-001 environment-blocked：accessibility 不可用。\n"
    assert contract["deferred_required_profiles"](
        text, ("macos-27", "accessibility")
    ) == frozenset({"accessibility"})
    assert contract["deferred_required_profiles"](text, ("macos-27",)) == frozenset()
    assert contract["deferred_profile_names"](
        "- 待人工验收：真实桌面交互未执行。\n"
    ) == frozenset()

    only_other = contract["deferred_profile_names"]("- 待人工验收：真实桌面交互未执行。\n")
    assert "accessibility" not in only_other, only_other

    profile = "accessibility"
    evidence = valid_structured_evidence()
    evidence["profiles"][profile] = "BLOCKED"
    assert contract["validate_structured_evidence"](
        path, evidence, (profile,), None
    ), "a BLOCKED profile is still rejected without an explicit deferral"
    assert contract["validate_structured_evidence"](
        path, evidence, (profile,), None, deferred_profiles=frozenset({profile})
    ) == [], "a deferred profile is excused only when named"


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



def test_tampered_shared_run_facts_are_rejected():
    contract = evidence_contract()
    documents = contract["recorded_evidence_documents"]()

    assert contract["validate_recorded_evidence_agreement"](documents) == [], (
        "documents that recorded the same run must already agree"
    )

    documents[Path(".scratch/container-commands/evidence.json")]["runs"][0]["duration_seconds"] = 99.125
    duration_errors = contract["validate_recorded_evidence_agreement"](documents)
    assert any("duration_seconds" in error for error in duration_errors), duration_errors

    documents = contract["recorded_evidence_documents"]()
    documents[Path(".scratch/container-commands/evidence.json")]["runs"][1]["window_ids"] = ["1"]
    window_errors = contract["validate_recorded_evidence_agreement"](documents)
    assert any("window_ids" in error for error in window_errors), window_errors

    nested = contract["recorded_evidence_documents"]()
    core = next(
        run
        for run in nested[Path(".scratch/container-commands-hardening/evidence.json")]["runs"]
        if run["case"] == "core"
    )
    core["cases"][0]["duration_seconds"] = 42.0
    nested_errors = contract["validate_recorded_evidence_agreement"](nested)
    assert any("duration_seconds" in error for error in nested_errors), nested_errors


def test_triage_label_document_lists_the_status_strings_the_guard_accepts():
    contract = evidence_contract()
    document = (ROOT / "docs/agents/triage-labels.md").read_text(encoding="utf-8")

    rows = re.findall(r"^\| `[a-z-]+` \| `([a-z-]+)` \|", document, re.MULTILINE)

    assert set(rows) == set(contract["TRIAGE_STATUSES"]), rows






def valid_structured_evidence():
    return recorded_evidence()


def validate_structured(evidence, profiles=("macos-27", "accessibility", "active_multi_space", "window_space_write")):
    contract = evidence_contract()
    return contract["validate_structured_evidence"](
        Path(".scratch/container-commands-hardening/issues/01-isolate-window-space-bridge.md"),
        evidence,
        profiles,
        parsed_evidence(),
    )


def test_recorded_run_must_declare_a_clean_worktree():
    evidence = valid_structured_evidence()
    evidence["runs"][0]["dirty"] = True

    dirty_errors = validate_structured(evidence)
    assert any("dirty" in error and "clean" in error for error in dirty_errors), dirty_errors

    del evidence["runs"][0]["dirty"]
    undeclared_errors = validate_structured(evidence)
    assert any("dirty" in error for error in undeclared_errors), undeclared_errors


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


def test_missing_runbook_run_names_the_command_that_produces_it():
    contract = evidence_contract()
    parsed = parsed_evidence()
    parsed["cases"]["RM-DISPLAY-004"] = {
        "run_id": "20261118T130349-90242",
        "duration_seconds": 1.0,
        "windows": [],
    }
    del parsed["cases"]["RM-DISPLAY-003"]

    errors = contract["validate_runbook_run_ids"](parsed)

    assert any("RM-DISPLAY-003" in error for error in errors), errors
    assert any(
        "./scripts/real-machine-regression run --case RM-DISPLAY-003 --json" in error
        for error in errors
    ), errors


def test_duplicate_runbook_run_ids_are_rejected_with_the_core_command():
    contract = evidence_contract()
    parsed = parsed_evidence()
    parsed["cases"]["RM-DISPLAY-004"] = {
        "run_id": "20261118T130349-90242",
        "duration_seconds": 1.0,
        "windows": [],
    }
    parsed["cases"]["RM-DISPLAY-003"]["run_id"] = parsed["core_run_id"]

    errors = contract["validate_runbook_run_ids"](parsed)

    assert any("exactly 4 distinct run IDs" in error for error in errors), errors
    assert any(
        "./scripts/real-machine-regression run --suite core --json" in error for error in errors
    ), errors


def test_core_run_record_must_be_a_full_pass():
    contract = evidence_contract()
    suite_cases = contract["core_suite_cases"]()
    parsed = parsed_evidence()
    parsed["core_total"] = len(suite_cases)
    parsed["core_passed"] = suite_cases.__len__()
    parsed["core_cases"]["RM-DISPLAY-004"] = {
        "duration_seconds": 1.0,
        "windows": [],
    }

    assert contract["validate_core_run_record"](parsed, suite_cases) == []

    parsed["core_passed"] -= 1
    errors = contract["validate_core_run_record"](parsed, suite_cases)
    expected = f"{len(suite_cases) - 1}/{len(suite_cases)}"
    assert any(expected in error for error in errors), errors
    assert any(
        "./scripts/real-machine-regression run --suite core --json" in error for error in errors
    ), errors

    incomplete = parsed_evidence()
    del incomplete["core_cases"]["RM-DISPLAY-003"]
    missing = contract["validate_core_run_record"](incomplete, suite_cases)
    assert any("core case RM-DISPLAY-003" in error for error in missing), missing


def test_core_run_record_must_match_the_runner_suite():
    contract = evidence_contract()
    suite_cases = contract["core_suite_cases"]()

    truncated = parsed_evidence()
    truncated["core_total"] = 3
    truncated["core_passed"] = 3
    errors = contract["validate_core_run_record"](truncated, suite_cases)
    assert any(f"defines {len(suite_cases)}" in error for error in errors), errors

    empty = parsed_evidence()
    empty["core_total"] = 0
    empty["core_passed"] = 0
    assert contract["validate_core_run_record"](empty, suite_cases), "0/0 must not pass"


def test_guard_reads_no_local_run_artifacts():
    source = CHECK_DOC_CONTRACTS.read_text(encoding="utf-8")

    assert ".build/real-machine-regression" not in source, (
        "a fresh checkout has no run artifacts, so the guard must not read them"
    )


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


def test_manifest_retains_case_duration_for_core_runs():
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
    test_ticket_permission_lists_come_from_one_fact()
    test_evidence_content_rejects_a_requires_change()
    test_evidence_content_allows_ticket_comments_only()
    test_evidence_content_allows_only_current_head_evidence_in_runbook()
    test_evidence_content_allows_only_spec_status_closeout()
    test_ticket_quoting_the_answer_heading_in_prose_still_closes()
    test_evidence_contract_tickets_are_discovered_from_the_tracker_layout()
    test_evidence_documents_are_discovered_from_the_tickets_that_declare_them()
    test_resolved_ticket_that_needs_a_profile_must_record_evidence()
    test_evidence_ticket_status_may_be_claimed_or_resolved_with_complete_evidence()
    test_resolved_ticket_may_defer_a_marked_real_machine_box()
    test_deferred_marker_excuses_only_profiles_on_its_own_line()
    test_evidence_ticket_may_carry_any_triage_label_claimed_or_resolved()
    test_evidence_must_live_in_the_ticket_feature_directory()
    test_evidence_ticket_must_declare_exactly_one_evidence_path()
    test_open_evidence_ticket_needs_no_answer_section()
    test_fixture_runbook_is_built_from_the_recorded_evidence()
    test_missing_recorded_evidence_fails_loudly()
    test_historical_evidence_is_valid_without_matching_the_current_run()
    test_evidence_commit_must_not_be_newer_than_the_recorded_runtime()
    test_tampered_shared_run_facts_are_rejected()
    test_window_id_json_types_are_not_a_conflict()
    test_claimed_run_facts_are_read_against_the_runbook()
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
    test_recorded_run_must_declare_a_clean_worktree()
    test_missing_runbook_run_names_the_command_that_produces_it()
    test_duplicate_runbook_run_ids_are_rejected_with_the_core_command()
    test_core_run_record_must_be_a_full_pass()
    test_core_run_record_must_match_the_runner_suite()
    test_guard_reads_no_local_run_artifacts()
    test_current_evidence_recognizes_pending_and_runtime_metadata()
    test_manifest_retains_case_duration_for_core_runs()
    test_command_output_is_stripped_for_git_hashes()
    print("real-machine doc contract tests passed")
