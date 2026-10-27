# 0044. Column mode is one decision with one override, not a runtime mode

- Status: Accepted
- Date: 2026-10-30
- Related: [0026](0026-column-tabs-vs-native-tabs.md) (Column Tabs are not Native
  Tabs), [0027](0027-logical-window-items.md) (a column's items are its stack),
  [0028](0028-fused-column-state.md) (the column owns its intent),
  [0029](0029-tabs-command-context.md) (one Tabs command context),
  [0031](0031-tiling-is-the-sticky-policy-owner.md) (tiling eligibility is the
  sticky policy owner), [0038](0038-one-tabs-grant-comparison.md) (one Tabs grant
  comparison), [0040](0040-height-projection-membership.md) (one height
  projection membership). It changes no render geometry, bar side, focus,
  selection, floating, membership, or height-intent rule.

## Context

Column Tabs arrived behind a global runtime switch. `options.tabs_runtime`
(and its deprecated spelling `options.deck_runtime`) selected one of three
runtime modes — `off`, `diagnostic`, `enabled` — and the ECS resource
`TabsRuntimeMode` decided, per frame, whether the whole Column Tabs feature ran:
whether narrow items were centered, whether a column was planned as Tabs, whether
the bar was published, whether Tabs commands were admitted, and whether the
diagnostic pass applied its demotions.

The switch answered a question the product no longer asks. There are not three
Column Tabs behaviours; there are two ways a column can present, and which one a
column uses is a property of *that column*, not of the process:

* **Stack** lays the column's items out vertically at their authored heights and
  scrolls the column when the content is taller than the viewport.
* **Tabs** gives every item the visible viewport and remembers which is in front.

The switch also made one question unanswerable. "Is this column a Tabs column?"
had two owners: the content rule (`stack_content_height <= viewport` → Stack,
strict overflow → Tabs) and the global switch. A user who wanted a specific
column to stay Stack in the presence of overflowing content had no way to say so,
because the only control was process-wide and could only turn the whole feature
off.

## Decision

There are exactly two real column modes, `ColumnMode::Stack` and
`ColumnMode::Tabs`. `Auto` is not a mode: it is the configuration value
`column_default_mode = "auto"` telling a column to derive its mode from its own
content, and it never reaches the geometry layer.

`ColumnState` carries `mode_override: Option<ColumnMode>`:

* `None` means the column follows `options.column_default_mode`. Under `"auto"`
  that default derives the mode from the column's content with the one existing
  boundary rule: content that is at most the viewport height stays Stack, and only
  strict overflow selects Tabs. Under `"stack"` or `"tabs"` it is that mode.
* `Some(mode)` means the column is pinned to that mode. The pin wins over the
  default and over the content, so a pinned Stack column keeps Stack however tall
  its content is, and a pinned Tabs column keeps Tabs however small its content is.

The override is column state, so it travels with its column: a reorder inside a
strip, a move, and a Space handover all move the whole column and therefore its
pin. Merging a window into a column keeps the receiving column's pin, and a column
created by a split starts again at the default, exactly like a newly created
column.

`resolve_column_mode(mode_override, default, stack_content_height, viewport_height)`
in `src/column_tabs.rs` is the single owner of the decision. Its one production
entry point is `LayoutStrip::resolved_mode(index, viewport_height)`, which reads
the strip's own override, configured default, and retained stack content height.
Every consumer — Render's column planning, the column-extent rule that reserves a
column's bar width, the Tabs permit that decides whether a Tabs command may act on
a column, and the bar planner — asks `LayoutStrip::resolved_mode`, so none of them
can disagree about which columns are Tabs columns.

The command surface is one operation, `spool space layout column-mode
stack|tabs|clear|cycle`, which addresses the focused column of the active Space:
`stack` and `tabs` pin, `clear` removes the pin, and `cycle` pins the opposite of
the mode the column presents in right now.

### The removed options

`options.tabs_runtime` and `options.deck_runtime` are removed, not aliased. Both
are rejected by name at load time with an error that names
`column_default_mode`, because a silently ignored key would leave an operator
believing a removed mode still applies. There is no `off` and no `diagnostic`
spelling: Column Tabs is the product path, and the diagnostic surface always runs.

## Consequences

* Column Tabs has no global on/off state, so every path that read
  `TabsRuntimeMode` either became unconditional (centering, bar planning, the
  diagnostic pass, Tabs command admission) or was deleted with the mode it gated.
  The demotions the diagnostic pass applies are part of the product path; a
  fixture that needs to observe without applying them uses an invisible Space,
  which is already diagnosed and never acted on.
* Stack and Tabs geometry, the bar's side and height, focus, selection, floating,
  membership, and height intent are unchanged. Only the *source* of the mode
  decision changed, plus the new per-column pin.
* The bar planner, the Tabs permit, and Render now share one resolver, so a
  pinned Stack column refuses Tabs steps even when it overflows, and a pinned Tabs
  column permits them even when its content fits.
* No mode epoch and no new transaction state were introduced: the override is
  ordinary column state, and a mode change is published by the existing
  one-shot reprojection request rather than by a new change-detection resource.
