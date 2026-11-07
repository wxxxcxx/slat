# Architecture Decision Records

ADRs are normative for the decision they record. An accepted ADR is not edited
to mean something new; later work supersedes, narrows, or amends it through a
new ADR. Current implementation status may still be tracked in the linked
wayfinding map.

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-declarative-window-frame-pipeline.md) | Declarative window frame pipeline | Accepted |
| [0002](0002-window-admission-and-layout-policy.md) | Separate admission, capability, and preferences | Accepted |
| [0003](0003-bar-collapse-leaves-through-the-screen-edge.md) | Bar collapses through the screen edge behind a handle | Accepted |
| [0004](0004-independent-native-observation.md) | Native observation preserves source evidence | Accepted |
| [0005](0005-resource-oriented-cli.md) | Resource-oriented CLI with explicit read sources | Accepted |
| [0006](0006-declarative-state-driven-window-management.md) | Declarative, state-driven window management | Accepted direction |
| [0007](0007-explicit-intent-ownership-and-realization.md) | Explicit intent ownership and bounded realization | Accepted |
| [0008](0008-bar-surface-seam.md) | Bar decisions are separated from AppKit effects | Accepted |
| [0009](0009-command-admission.md) | One command admission boundary | Accepted |
| [0010](0010-runtime-state-rebuilt-from-rules.md) | Retained state is runtime-only; rules rebuild it | Accepted |
| [0011](0011-realization-outcomes-and-alignment.md) | Realization outcomes align to the display | Accepted |
| [0012](0012-identity-source-fallback-keeps-the-entity.md) | Identity source fallback keeps the entity | Superseded by 0013 |
| [0013](0013-space-handover-only-native-identity.md) | Space handover is the only continuity evidence | Accepted |
| [0014](0014-position-mode-and-strip-offset-state.md) | Position mode and strip offset are state | Superseded in part by 0017 |
| [0015](0015-floating-geometry-belongs-to-the-platform.md) | Spool does not own floating geometry | Accepted |
| [0016](0016-native-fullscreen-is-a-window-fact.md) | Native fullscreen is a window fact | Accepted |
| [0017](0017-the-strip-is-a-scrollable-surface.md) | The strip is a scrollable surface | Proposed |
| [0018](0018-floating-centered-bar-panel.md) | Bar is a floating centred panel | Accepted; Stationary call superseded by 0020 |
| [0019](0019-attention-transition-events.md) | Attention transitions are raw events | Accepted |
| [0020](0020-bar-hides-in-overviews-via-transient.md) | Bar hides in overviews via Transient | Accepted |
| [0021](0021-no-window-borders-or-inactive-dimming.md) | Window borders and inactive dimming are removed | Accepted |
| [0022](0022-columns-are-vertically-scrollable-content-surfaces.md) | Columns are vertically scrollable content surfaces | Accepted; steady-state overflow presentation narrowed by 0023; clickable edge input superseded by 0025 |
| [0023](0023-axis-fit-and-stack-deck-presentation.md) | Unified axis fit and Stack/Column Tabs presentation (then called Deck) | Accepted design; not implemented; partially narrowed/superseded by 0024; renamed by 0026 |
| [0024](0024-tiling-eligibility-floating-and-deck-commands.md) | Whole-viewport tiling eligibility, sticky floating, and command-driven Column Tabs (then called Deck) | Accepted design; not implemented; edge-input portions superseded by 0025; renamed by 0026 |
| [0025](0025-visible-sliver-parking.md) | Visible slivers are the only parking and edge-switching surface | Accepted |
| [0026](0026-column-tabs-vs-native-tabs.md) | Column Tabs are not Native Tabs, and the name Deck is retired | Accepted; identifier names superseded by 0027 |
| [0027](0027-logical-window-items.md) | Logical window items: Native Tabs are a backing detail, not a layout mode | Accepted |
| [0028](0028-fused-column-state.md) | One structural owner: the column holds its intent, the item holds its height state | Accepted |
| [0029](0029-tabs-command-context.md) | One owner for the Tabs command context and its actionability | Accepted |
| [0030](0030-intent-ticket.md) | One `IntentTicket` names the edit a frame write is bound to | Accepted |
| [0031](0031-tiling-is-the-sticky-policy-owner.md) | One `Tiling` record owns sticky tiling policy | Accepted |
| [0032](0032-unknown-and-undeclared-native-size-evidence.md) | A window that declares no size constraints is not unbounded | Accepted |
| [0033](0033-focused-column-insertion.md) | An arriving window opens a column behind the column that had focus | Accepted |
| [0034](0034-click-intent-owns-reveal.md) | A click owns reveal; a sheet is a reveal proxy for its window | Accepted |
| [0035](0035-one-reveal-one-target.md) | One visual animation, one final target | Accepted |
| [0036](0036-active-visible-space-gates-reveal.md) | A confirmed focus reveals in the Space you can see; a Space switch's own focus migration does not | Accepted |
| [0037](0037-one-reveal-request-one-target-one-writer.md) | One reveal request, one target, one clamped write | Accepted |
| [0038](0038-one-tabs-grant-comparison.md) | One comparison says whether a Tabs raise grant is still current | Accepted |
| [0039](0039-one-focus-source.md) | One focus source says why focus moved | Accepted |
| [0040](0040-height-projection-membership.md) | Height projection membership has one entry, and one named wider bound | Accepted |
| [0041](0041-placement-is-one-fact-and-one-writer.md) | Placement is one fact, and one writer states it | Accepted; the two-stage application narrowed by 0042 |
| [0042](0042-one-landing-for-a-layout-decision.md) | One landing applies a layout decision at both stages | Accepted |
| [0043](0043-membership-has-one-command-surface.md) | Structural membership has one command surface | Accepted |
| [0044](0044-column-mode-is-one-decision-with-one-override.md) | Column mode is one decision with one override, not a runtime mode | Accepted |
| [0045](0045-column-tabs-bar-is-additive-side-chrome.md) | The Column Tabs bar is additive side chrome | Superseded by 0049 (bar geometry); supersedes the bar geometry of 0026 |
| [0046](0046-horizontal-overflow-does-not-float.md) | Horizontal overflow does not float; the strip carries it | Accepted; amends the eligibility and width cap of 0024 |
| [0047](0047-focus-reveal-targets-column-extent.md) | Focus reveal targets the complete column extent | Superseded by 0049 (reveal geometry); narrows 0045's reveal geometry |
| [0048](0048-column-tabs-bar-defaults-and-icon-centering.md) | Column Tabs bars start on the left and center a fitting icon stack | Accepted; icon centering retained, bar geometry superseded by 0049 |
| [0049](0049-column-tabs-bar-floats-outside-column-layout.md) | The Column Tabs bar floats outside column layout | Accepted; supersedes the bar geometry of 0045, the reveal geometry of 0047, and the vertical-only bar of 0048 |
| [0050](0050-column-tabs-bar-appearance-and-interaction.md) | The Column Tabs bar has its own appearance and pointer interaction | Accepted; amends 0049's configuration surface, keeps its floating rule |
| [0051](0051-bar-appearance-and-interaction-options.md) | The top Bar's appearance and hover interaction are configuration | Accepted; narrows 0018's drawing constants and 0003's collapse geometry, keeps 0008's seam |
| [0052](0052-pointer-hit-classifies-spool-chrome.md) | Pointer hit-testing classifies Spool chrome before window identity | Accepted |
| [0053](0053-column-tabs-bar-is-content-sized-inside-column.md) | The Column Tabs bar is content-sized inside its column | Accepted; supersedes the outside placement and fixed dimensions of 0049 |
| [0054](0054-pending-size-does-not-create-a-column.md) | Pending native size evidence does not create a navigable column | Accepted; narrows the first-entry application of 0024 and 0032 |
| [0055](0055-a-pointer-press-is-not-answered-with-a-synthesized-click.md) | A pointer press is not answered with a synthesized click | Accepted; narrows the per-source consequences of 0039 |
| [0056](0056-an-arrivals-focus-is-a-request-not-an-observation.md) | An arriving window's focus is a request, not an observation | Accepted; adds a source to 0039, keeps 0033 and 0055 |
| [0057](0057-a-stated-column-width-outranks-a-pinned-placeholder.md) | A stated column width outranks a pinned placeholder | Accepted; amends 0032's pinning rule, keeps its evidence vocabulary |
| [0058](0058-scroll-chords-bind-like-keys.md) | A binding matches an input event | Accepted; replaces `swipe.scroll`, derives gesture interception from bindings |
