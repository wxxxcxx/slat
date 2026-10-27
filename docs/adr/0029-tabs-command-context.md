# 0029. One owner for the Tabs command context and its actionability

- Status: Accepted
- Date: 2026-10-27
- Implements C4 of [the architecture refactor review](../reviews/architecture-refactor-review-2026-10-26.md)
  for the three Column Tabs commands; narrows the Column Tabs reading of
  [0026](0026-column-tabs-vs-native-tabs.md) without changing what Column Tabs
  means.

## Context

`TabsStep`, `TabsSelect`, `TabsScroll`, and the diagnostic pass all had to answer
the same question before doing anything: *which* Space, strip, and column is this
command about, and *may* it act right now? Each of the four answered it by
hand-assembling the same nine inputs and re-listing the same conditions:

- runtime mode (only `Enabled` acts),
- Mission Control (never acts),
- initializing (never acts),
- configuration (a missing `Config` means no viewport and no threshold),
- the single active display (`ActiveDisplayMarker`),
- the single active-workspace strip (`ActiveWorkspaceMarker`) and its parent,
- the strip's visibility (`VisibleNativeSpaceMarker`),
- the display viewport and the `TilingViewport` derived from it,
- the column, its participants, and (for a Bar click) the structure revision and
  the clicked item.

The condition lists were near-verbatim copies, so a new condition added to one
command silently produced drift: "step works, scroll does not". The four also
disagreed about *consequences* — silent return, `scroll.clear()`,
`scroll.clear_column()`, or a published diagnostic status — and those
disagreements were invisible because they were interleaved with the conditions
they belonged to.

## Decision

### 1. One resolver owns the context and its actionability

`TabsCommandContext` (a `SystemParam`) gathers the session inputs once into
`TabsCommandSnapshot`, and the snapshot answers the two questions in one place:

- `actionability()` — is a Tabs command allowed to act in this session at all
  (mode, Mission Control, initializing, configuration)?
- `observe(target)` / `observe_active_context()` — which Space and strip does this
  target name (display, strip, parent, visibility)?
- `ObservedTabsContext::viewport()` — the one viewport formula.

The three commands call `resolve_active` or `resolve_named_bar`, which compose
those answers into `ResolvedTabsContext { config, display, strip_entity, strip,
strip_offset, viewport, viewport_size, focused, column }`. Every failure is a
`TabsCommandBlocker`, so "may this command act?" has exactly one answer with one
name.

### 2. Target location is the only per-command difference

`TabsTargetLocation` names the two ways a command can find its context:

- `ActiveWindow(Focused | Pointer)` — the single visible active strip of the
  single active display, with the column taken from the confirmed focused window
  or from the pointer's column.
- `NamedBar(space_id)` — the strip whose own `Space` id the Bar named, and its
  display through that strip's parent. It never falls back to
  `ActiveDisplayMarker`, so a Bar drawn for another Space cannot act on whatever
  is active now.

`TabsSelect` keeps its fence (`structure_revision != generation`), and its column
lookup by id, inside the resolver: they are properties of *naming* a context, not of
performing the selection.

### 3. Consequences stay with the command that owns them

A command decides only what to do about a blocker:

| Command | Refusal consequence |
| --- | --- |
| `TabsStep` | silent; never owns scroll state |
| `TabsSelect` | silent; never owns scroll state |
| `TabsScroll` | admission-shaped blockers discard the whole accumulator; a context that never named a column leaves it alone |
| diagnostic pass | publishes the matching `TabsRuntimeStatus` and returns |

`TabsCommandBlocker::discards_scroll_accumulator` is the single written statement of
the scroll command's historical asymmetry, and the matrix test below pins it.

The diagnostic pass keeps its own read path: it gathers the same
`TabsCommandSnapshot` from its own (mutable) strip query, uses the same
`actionability()` answer for `effects_allowed`, and stays read-only — it does not
clear the accumulator, the remembered selection, or a pending raise.

### 4. What is deliberately *not* merged

Selection state, presentation generation, raise permits, and scroll accumulators
keep their own types and owners. The resolver returns evidence; it never writes
selection, presentation, raise, or scroll state, and it does not fold them into
one struct.

## Consequences

- A new precondition is added in `TabsCommandSnapshot`/`ObservedTabsContext` and every
  command inherits it; there is no second list to remember.
- The observable consequences of each refusal remain exactly as before, and the
  differences are now explicit instead of serialized as duplicate code.
- A command cannot accidentally act twice on one event: the resolver is invoked
  once per command run and builds one context from one snapshot. The pointer path
  reads the cursor exactly once (pinned by a mock with `times(1)`).
- `tabs_participants` now reports *why* a column is not a Tabs column
  (`NoItems`, `IneligibleItem`, `FitsAsStack`, `ProjectionUnavailable`), which is
  what lets the blocker be a single name instead of an `Option`.
- Cost: the resolver allocates two small `Vec`s per command run (displays and
  active strips) and keeps a `TabsCommandSnapshot` alive only for that run. Commands
  run per input event and the diagnostic pass already collected those lists.

## Naming

The word *site* was the original name for what a command acts on. It is retired:
the thing the resolver produces is the command's **context** — which Space, strip,
and column, plus whether acting there is allowed right now. The type names follow
it:

| Retired | Current |
| --- | --- |
| `TabsCommandSite` | `TabsCommandContext` |
| `ResolvedTabsSite` | `ResolvedTabsContext` |
| `ObservedTabsSite` | `ObservedTabsContext` |
| `TabsSiteSnapshot` | `TabsCommandSnapshot` |
| `TabsSiteBlocker` | `TabsCommandBlocker` |
| `TabsSiteTopologyBlocker` | `TabsTopologyBlocker` |
| `TabsSiteTarget` | `TabsTargetLocation` |
| `TabsSiteDisplays` | `TabsContextDisplays` |
| `TabsSiteStrips` | `TabsContextStrips` |

`TabsTargetLocation` is deliberately *not* called `TabsCommandTarget`: that name
already belongs to the confirmed window (or the pointer) a command follows, which
is a different answer.

## Verification

`src/ecs/tabs_runtime.rs` keeps the behaviour pins:

- `every_tabs_command_weighs_the_same_context_preconditions` — one matrix over ten
  preconditions (`Off`, `Diagnostic`, Mission Control, initializing, missing
  config, no active display, invisible Space, no active-workspace strip, ordinary
  Stack column, ineligible participant) × three commands, asserting selection,
  focus/raise, layout revision, and the scroll accumulator duty per cell.
- `each_tabs_target_locates_its_own_column` — focused, pointer, and Bar targets
  act on their own column; an expired generation changes nothing.
- `a_pointer_tabs_command_resolves_the_context_exactly_once` — the mock's
  `cursor_position().times(1)` fails if one command resolved the same context twice.
- `the_diagnostic_pass_shares_the_actionability_answer_without_cleanup` —
  `Diagnostic` and paused-`Enabled` runs publish a snapshot and touch neither the
  accumulator, the selection, nor a demotion.
