# Spool Documentation

Last reviewed: 2026-10-24.

This directory is the canonical entry point for Spool's documentation. Start
with the task you want to accomplish; use the archive indexes only when you need
historical evidence or design context.

## Start Here

| Goal | Document |
| --- | --- |
| Build, test, and iterate | [Development loop](DEVELOPMENT.md) |
| Plan and validate changes | [Engineering workflow](ENGINEERING_WORKFLOW.md) |
| Configure Spool | [Configuration](CONFIGURATION.md) |
| Write Lua bindings and handlers | [Lua scripting](SCRIPTING.md) |
| Understand window admission and layout rules | [Window policy](WINDOW_POLICY.md) |
| Understand the Bar | [Built-in Bar](BAR.md) |
| Install with Nix | [Nix installation](NIX.md) |
| Inspect Spool and native state | [Native inspection](NATIVE_INSPECTION.md) |
| Consume query/subscription data | [Query and subscribe format](QUERY_AND_SUBSCRIBE_FORMAT.md) |
| Diagnose a running instance | [Logs and diagnostics](LOGGING.md) |
| Verify or ship a release | [Release verification](RELEASING.md) |

## Architecture

- [Architecture guide](ARCHITECTURE.md) — current system structure and invariants.
- [Domain glossary](CONTEXT.md) — canonical Spool vocabulary.
- [Architecture decision records](adr/README.md) — normative decisions, including supersessions.
- [Wayfinding index](wayfinding/README.md) — migration maps, implementation plans, and issue trees.

The declarative-state model is the architectural direction for ongoing work:
[ADR 0006](adr/0006-declarative-state-driven-window-management.md),
[ADR 0007](adr/0007-explicit-intent-ownership-and-realization.md), and the
[declarative-state map](wayfinding/declarative-state/map.md).

## Interfaces and Operations

- [Resource CLI and native inspection contract](NATIVE_INSPECTION.md)
- [Resource CLI implementation plan](CLI_IMPLEMENTATION_PLAN.md)
- [Query and subscribe format](QUERY_AND_SUBSCRIBE_FORMAT.md)
- [Logs and diagnostics](LOGGING.md)
- [Window lifecycle probe](examples/window_lifecycle_probe.md)
- [Agent issue-tracker workflow](agents/issue-tracker.md)

## Archive

- [Research index](research/README.md) — evidence, measurements, and external comparisons.
- [Review archive](reviews/README.md) — code reviews, implementation records, and acceptance runs.

Research and review documents are historical snapshots. They preserve the
evidence and decisions of their date; current behavior is defined by the active
guides, ADRs, and code.

## Documentation Conventions

1. Active contracts live at the top level of `docs/`.
2. Normative decisions live in `docs/adr/`; use a new ADR rather than rewriting
   an accepted decision when its meaning changes.
3. Migration plans and issue trees live in `docs/wayfinding/`.
4. Research lives in `docs/research/`; new time-bound files use
   `topic-YYYY-MM-DD.md`.
5. Reviews and acceptance evidence live in `docs/reviews/` and
   `docs/reviews/evidence/` respectively.
6. Keep `docs/README.md` curated. Add new archive entries to the relevant
   sub-index rather than growing this page indefinitely.

See the [repository README](../README.md) for the product overview and
[agent instructions](../AGENTS.md) for contribution rules.
