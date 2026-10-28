# Engineering Workflow

This is the default workflow for planning, implementing, reviewing, and
validating changes in Spool. It is deliberately tool-neutral: it applies whether
one person works alone, several people collaborate, or an agent/orchestration
system coordinates the work. The goal is to spend time on the part of the problem
that can actually be wrong, not to impose a fixed ritual on every change.

The workflow is subordinate to correctness and to the repository's domain
contracts. A short path may skip **ceremony**, never a required safety boundary.

## 1. Start with risk, not task size

Classify the change before deciding how much process it needs.

| Risk | Typical change | Default path |
| --- | --- | --- |
| Low | Wording, comments, a local option, a pure helper with direct tests | Implement, run focused tests, self-check |
| Medium | Ordinary ECS, layout, command, config, or test changes with bounded ownership | Implement, focused tests, one independent review when ownership or failure modes are not obvious |
| High | AppKit, CoreGraphics, WindowServer, native identity, Space transitions, focus/reveal, pointer capture, multi-display, service lifecycle | Implement, deterministic tests, one independent review, then user-driven real-machine verification |

Size is not risk. A one-line native-identity change is high risk; a large
mechanical rename can be low risk. When uncertain, classify upward once, then
avoid re-litigating the classification mid-task.

### Changes that require an ADR or contract update

Update an ADR, glossary, or active contract only when the change alters one of
these:

- ownership of state or native effects;
- the meaning of an existing command, configuration key, or wire format;
- a layout/reveal/focus invariant;
- a fallback, identity, or safety rule;
- a public compatibility promise.

A bug fix that restores an existing contract does not need a new ADR. Record the
root cause in the code, tests, and commit message instead. Do not turn every
small fix into a design document.

## 2. Use the smallest useful team

The default for one bounded change is:

1. **one implementer** who owns the change through tests and integration; and
2. **one independent reviewer** only when the risk table calls for one.

A reviewer answers: is this correct, is there a simpler root-cause fix, and what
would break? A reviewer is not a second implementer and does not need to repeat
the implementer's whole investigation.

Do not create a review chain by default. If the first review finds a blocking
defect, one follow-up repair and one final check are enough. Do not spawn a new
agent for each round merely because the previous agent finished. Reuse a proven
agent/terminal when the system supports it and the next task follows immediately.

Parallel work is useful only when write scopes and decisions are genuinely
independent. Parallel agents are not a speedup when they duplicate reading,
tests, or authority.

## 3. Work in a short loop

### Plan

- State the observable problem and the expected behavior in one or two sentences.
- Identify the ownership boundary and the smallest file set that can own the fix.
- Read the nearest implementation and tests before searching broadly.
- Define the focused test or diagnostic that would fail before the fix.

Do not start by producing a full work breakdown for a problem whose root cause is
still unknown. Locate first, then plan the edit.

### Act

- Prefer the root-cause fix over a suppression rule.
- Keep unrelated cleanup out of the change.
- Add the deterministic regression test with the fix when the behavior is
  testable without the real desktop.
- Keep an explicit distinction between accepted state and native completion where
  that distinction already exists.

### Validate

Pick the cheapest check that can fail for the reason under test:

1. type/borrow check while editing;
2. focused module tests while iterating;
3. one full project test run before declaring the work item complete;
4. workspace tests once before handoff or release when the change crosses crate
   boundaries.

Formatting is cheap and should run whenever relevant. Do not run the full suite
after every edit. Do not have every participant repeat every gate merely to prove
they participated.

Use [DEVELOPMENT.md](DEVELOPMENT.md) for current measured costs and exact
commands.

## 4. Stop at the right point

A work item is done when all of these are true:

- the reported problem is resolved by a root-cause change;
- the new behavior has a focused regression test, or the reason it cannot be
  deterministic is documented;
- the required validation for its risk class passed;
- the working tree contains only intended changes;
- required native/user verification has either passed or been handed to the user
  with concrete steps.

Do not keep searching for unrelated improvements after the acceptance condition
is met. Broader cleanup belongs in a separate task with its own goal.

## 5. Real-machine verification belongs to the user by default

Do not operate the user's real windows, applications, mouse, keyboard, Spaces, or
display arrangement unless the user explicitly asks for that verification to be
performed.

For visual or native behavior, provide a short verification recipe:

1. prerequisites and any temporary configuration;
2. the exact action to perform;
3. expected observations, including what must **not** happen;
4. how to restore configuration and layout;
5. what evidence or symptom to report on failure.

An automated real-machine run still requires explicit user permission for that
task. Unit and integration tests remain the default form of agent validation.

## 6. Verification layers

| Layer | Purpose | Default owner |
| --- | --- | --- |
| Focused test | Prove the changed rule or regression | Implementer |
| Full project tests | Catch interactions inside this binary | Implementer, once before completion |
| Workspace tests | Cross-crate/build integration | Once at handoff or release |
| Native/visual check | Prove AppKit/WindowServer/user-visible behavior | User unless explicitly delegated |
| Review | Challenge correctness, ownership, and root cause | Independent reviewer at the risk level above |

A higher layer does not replace a missing focused test. A focused test does not
prove a real-machine visual outcome.

## 7. Waiting and coordination

- Prefer explicit completion/blocking events over fixed sleeps.
- If a fixed wait is unavoidable, wait for a named condition with a bounded
  deadline; do not keep polling indefinitely.
- A timeout is a checkpoint, not proof of failure. Inspect state before retrying.
- Do not duplicate work while an owner is active.
- Do not broaden a worker's permissions or scope to keep it busy.
- Record reusable context in the task itself so the next participant does not
  have to rediscover the same facts.

## 8. Review protocol

A useful review is bounded by the change and its known risks. It should report:

- findings ordered by severity;
- concrete file/line evidence;
- confirmed defects separated from questions;
- the checks actually run;
- a clear merge/no-merge recommendation.

A review should focus on the root cause and invariants, not on restating the
implementation. Unless the reviewer is the independent verification gate, it
should not rerun every project-wide check.

## 9. Documentation and commits

- Update active documentation when behavior or configuration changes.
- Keep historical reviews/research immutable; add a new dated record when new
  evidence is needed.
- A commit should explain the root cause and the user-visible result, not merely
  list files.
- Do not require an archived acceptance report for a low-risk change.
- Do not archive personal configuration or unrelated desktop data.

## 10. Time discipline

These are planning budgets, not hard deadlines and not quality targets:

| Change class | Typical end-to-end target |
| --- | --- |
| Documentation or local textual/config fix | 5–15 minutes |
| Ordinary bug with a focused regression test | 15–30 minutes |
| High-risk native behavior with review and user verification steps | 30–60 minutes |
| Architectural or cross-cutting migration | Hours; split into explicit milestones |

If a small change exceeds its budget, identify the reason explicitly: unknown
root cause, scope expansion, failed validation, unavailable evidence, or waiting
on another owner. Do not normalize long review chains, repeated full test runs,
or speculative exploration as part of routine work.

## 11. Escalate instead of looping

Escalate to the user or a broader design decision when:

- the required behavior conflicts with an accepted ADR;
- correct behavior cannot be established from available evidence;
- the fix requires a new ownership model or public compatibility break;
- two valid implementations imply different user-visible semantics;
- real-machine behavior is the only remaining unknown.

When escalating, present the alternatives, the tradeoff, and a recommendation.
Do not hide uncertainty behind more implementation or more review.

## 12. Applicability to any tool or framework

Use the same workflow with any editor, agent, review service, or orchestration
framework:

- map “implementer” and “reviewer” to whatever roles the tool provides;
- map “focused test” and “full validation” to the repository commands;
- keep ownership and acceptance criteria explicit in the task;
- use the tool's event/wait mechanism instead of inventing polling loops;
- retain the same safety boundaries regardless of which model or framework runs
  the work.

The workflow is defined by decision rights, evidence, and stopping conditions—not
by a particular product's task, agent, or message API.
