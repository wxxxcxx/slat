# Spool Window Management

Spool tracks ordinary macOS windows and arranges them within native Spaces while leaving macOS responsible for Space topology and membership.

## Language

**Tracked Window**:
An ordinary application window represented in Spool, regardless of whether it is tiled or floating.
_Avoid_: Managed window

**Ignored Window**:
A transient or system window that Spool deliberately does not track, such as a menu or system panel.
_Avoid_: Unmanaged window

**Unresolved Surface**:
A native WindowServer surface without an admitted AX window identity. It remains
a discovery candidate, not a Bar icon, floating window, or focus target. Discovery
must establish the identity before presentation and operations can include it.
A sheet or drawer can never become one: its role is structurally refused by
admission, and a click on it reveals its owning tracked window instead of
creating anything (see Sheet Reveal Proxy).

**Tiled Window**:
A tracked window that occupies a position in a Space's layout strip.
_Avoid_: Managed window

**Floating Window**:
A tracked window that belongs to a native Space but does not occupy a position in its layout strip. Spool retains no frame for it: the platform owns where it ends up, a command writes a frame once, and an external move is adopted from the observation (ADR 0015). The placement is one fact with one writer (`placement::apply_placement`), which also makes the window leave the strip, so a floating window is never also a strip member (ADR 0041).
_Avoid_: Unmanaged window

**Placement Fact**:
Whether a tracked window occupies a position in its Space's layout strip — the `Floating` component. One fact has one writer (`placement::apply_placement`), which states the marker and the strip membership together, so a floating window is never also a member. It is stated by a Layout Decision Landing, never by its callers. It is not a mode: the Tiling Record (why tabs policy keeps an item out), Window Visibility and parking stay independent facts about the same window. It is not Window Placement Intent, which is a desired Space association.
_Avoid_: window mode, layout state, placement intent

**Structural Membership Edit**:
The named change that adds one window to a Space's layout strip or removes it.
Production code states one `MembershipEdit` — `Enter` at an explicit anchor,
`Restore` at the slot the window left, or `Leave` with a `Departure` reason — and
`ecs::membership::apply` performs it, so no production file calls a strip mutator
directly (ADR 0043). It is idempotent: entering a member, restoring a member, or
leaving a non-member changes nothing. It is a structural edit, not a placement
decision: whether the window *should* be a member is the Placement Fact's question,
and the strip edit is how that answer — or a Space move, a minimize, a fullscreen
transition, a retile, or a despawn — becomes structure.
_Avoid_: membership write, strip edit, struct mutation

**Carried Layout**:
The columns and items a Space move, a Space destruction, or a transfer between
Spaces takes with it. It is a `LayoutStrip` value whose columns keep their identity
and whose items keep their authors weights and native tab membership, so landing it
is one `ecs::membership::batch` command (`handover`, `extract`) rather than a
sequence of single-window edits that would discard what the carry preserved
(ADR 0028, ADR 0043).
_Avoid_: moved strip, transplanted layout, batch mutation

**Layout Decision Landing**:
The one application of a Layout Decision. Both stages of one arrival — the defaults transaction that prepares the window's frame, and the final placement that enters it into a strip or leaves it outside — land `Tile`, `Float(reason)` and `Defer` through `placement::apply_layout_decision`, so the three decisions have one implementation (ADR 0042). Each stage names only what this moment allows: the defaults stage may not state a membership it cannot enter and keeps a rule float transactional, and the final stage states the placement and retires the defaults latch. The placement half is still the Placement Fact's one writer.
_Avoid_: decision handler, stage logic, apply decision

**Floating Reason**:
A sticky diagnosis explaining why a tracked item is floating: native minimum **height** greater than the whole Display viewport, contradictory native constraints, unknown constraints, or another existing non-tiling reason. A native minimum width greater than the viewport is not a floating reason: the item tiles with a wider column and the strip scrolls horizontally. A too-large or unknown item is not a tiling participant; it is not a column, Stack, Column Tabs, or synthetic frame. It is recorded inside the item's Tiling Record, not beside it.

**Tiling Record**:
The sticky tiling policy of one demoted logical item, held by the single `Tiling` component on every backing window of that item. It carries the whole tiling lifecycle state (`FloatingTooLarge(TooLargeAxis::Height)`, `FloatingConstraintConflict`, or `FloatingFitRecovered(reason)`), the Strip that owned the item, and the item's stable identity. The Floating Reason, the height-only oversized axis and the diagnostic phase are read from that state, so no second copy of any of them exists. One writer changes it, and it states the `Floating` placement through the placement writer, so a record never exists without the placement. It is not the placement fact and not a general window lifecycle.
_Avoid_: sticky marker, ineligible float, tiling flag

**Independent Window**:
An application-owned outer frame represented by one ordinary layout entity.
Native tab count, order, selection and internal layout belong to the application;
changing its native control target preserves the frame's layout identity and intent.

**Space Handover**:
A window's outgoing and incoming native surfaces identified by a paired leave/join
observation on one Native Space. It is Spool's only evidence for continuity across
surfaces; missing or contradictory evidence does not establish a shared identity.
_Avoid_: Tab group identity, geometric replacement

**Surface Generation**:
The `CFHash` of a window's Accessibility element, carried as `WindowIncarnation`.
It identifies the surface that element currently belongs to, not the window: an
application that publishes a different surface for the same window (a native tab
selection, a newly created tab) answers a different value, reproducibly for the
same surface. Use it to match an event that names an incarnation to the window
it concerns; never use it to decide whether two observations are the same window.
_Avoid_: window identity, window generation

**Presented Surface**:
Whether a tracked entity is currently shown through its own native surface
(`WindowApi::is_presenting`), so a geometry write or a raise reaches the window
it stands for. An application that presents one logical window through several
native surfaces moves which one is shown without the entity changing, so the
question is "is this surface mine", not "which surface is my identity".
`Ok(false)` is an ordinary state — a different surface is being shown — and
`Err` means the control target could not be established, which is not the same
answer.
_Avoid_: window id, surface generation

**Logical Window Item** (`WindowItem`):
One entry in a column's ordered item list, and the only item type layout, render,
focus, the bars, and scripts see ([ADR 0027](adr/0027-logical-window-items.md)).
It carries a stable identity (`StackItemId`), a private backing list of native
windows, and its own authored height state: the weight share, the height intent
revision, and the native height constraint observed for its representative
([ADR 0028](adr/0028-fused-column-state.md)). A single window backs one item; an
App-owned native tab group also backs one item. Membership and the current
representative are reads on this type, so upper layers cannot branch on "native
tabs": a native group is not a column mode, presentation mode, or third item
kind. Because membership and height intent are one record, an item's weight
travels with the item across stack, unstack, regroup, and split; nothing
re-derives it from member overlap.
_Avoid_: NativeTabs item, tab column, panel type, stack item state

**Window Visibility**:
Whether a tracked window is visible, minimized, or hidden. Visibility is independent of whether the window is tiled or floating.

**Stack Height Policy**:
A column-level policy for independent stack items. `Balanced` derives a common
height where native floor and ceiling constraints permit it; `Custom` preserves
authored height shares. A manual height edit selects `Custom`, and equalize
returns the column to `Balanced`.
_Avoid_: fixed height, equalized window

**Column Mode**:
Which of the two real presentations a column uses: `Stack` or `Tabs`. It is not a
property of the session. A column states its own mode with an optional override
(`Option<ColumnMode>`) set by `space layout column-mode`; without one it follows
`options.column_default_mode`, where `auto` derives the mode from the column's
content with the Column Content Height rule. A forced mode outranks both the
default and the content: a forced `Stack` column keeps scrolling instead of
becoming Column Tabs, and a forced `Tabs` column stays Column Tabs even when its
content would fit as Stack. The override travels with its column; a merged column
keeps the receiving column's override and a split starts the new column at the
default. `Auto` is never stored as a mode.
_Avoid_: auto mode, runtime mode, deck mode, tabs_runtime

**Column Content Height**:
The sum of the effective heights of a column's currently tiling-eligible stack
items. Under the `auto` Column Mode, `Stack` remains the presentation while
content height is at most the viewport, and legal content height strictly greater
than the viewport derives `Column Tabs`; a column pinned to `Stack` keeps
scrolling instead, and a column pinned to `Tabs` stays Column Tabs however small
its content is. Too-large items are floating and excluded before this
calculation.

**Column Scroll Offset**:
Per-column presentation state selecting the visible vertical part of a `Stack`'s
content. It is independent of the strip's one horizontal `StripOffset` and is not
used to select a Column Tabs item.

**Available Extent**:
The container allowance classified by one axis: for width, the column's padded
slot width including both horizontal window padding edges; for height, the
column or Column Tabs window-viewport height. It is not a window's inner or observed frame.

**Axis Fit**:
The per-axis classification of a requested size against the available extent and
a merged native interval: `Fill`, `Slack`, `Oversized`, or `Conflict`.
`Oversized` requires native minimum greater than available; native maximum less
than available is `Slack`, and native minimum greater than maximum is `Conflict`.
Axis projection uses checked `i64` arithmetic. A checked arithmetic or final
frame-conversion failure is `Unrepresentable` and blocks that presentation; it is
not `Unknown` and is never silently saturated.
_Avoid_: blocked, unsupported, oversized window

**Native Axis Evidence**:
The per-axis native answer `Unknown`, `KnownUnbounded`, `Undeclared`, or a known
`i64` `min/max` interval. `KnownUnbounded` is an explicit variant, never an
integer sentinel. `Undeclared` is the `WindowServer`'s all-zero record: the
window declares no constraint package, which is an answer and still no bound, so
the column may only keep the window's own size (ADR 0032). Only a missing,
malformed, or unusable observation may produce `Unknown`; arithmetic overflow is
`Unrepresentable`. Evidence is valid only for the native surface and incarnation
that produced it.
_Avoid_: treating `Undeclared` as `Unknown` (it is a stable answer) or as
`KnownUnbounded` (it states nothing).

**Oversized Axis**:
The one tiling-rejection axis, `Height`. Horizontal overflow is a legal column
extent carried by the strip's horizontal scroll, not an oversized tiling fact.
_Avoid_: oversized flag, horizontal TooLarge

**Column Presentation Mode**:
The derived `Stack` or `Column Tabs` arrangement of one column's
tiling-eligible stack items. It changes presentation, not stack membership or
layout intent. There is no Column-Tabs-Oversized mode: a too-large item floats
before column presentation.
_Avoid_: column kind, layout mode

**Column Presentation Summary**:
The column-level diagnostic facts about axis fit and active completeness,
computed independently of the current selection item. A tiling-ineligible item
is excluded from presentation when its minimum height cannot fit and is reported
through its floating reason; horizontal-width overflow stays in the column and
does not create an oversized Column Tabs mode.

**Column Selection**:
A column-local remembered stack item chosen by confirmed focus, Column Tabs
input, a Column Tabs bar click, or a first-eligible fallback. When a column first
presents as Tabs and has no valid remembered entry, the ownership reconciliation
commits the current confirmed focused item as the first authoritative selection
before publishing that frame's ownership and bar plan; an existing valid selection
is never overwritten by that initialization. A `TabsStep` that clamps at an edge
moves nothing and keeps the existing selection. It can be updated and settled
while the column has no global focus; it does not claim keyboard focus and does not
make another column wait.

**Active Presentation**:
The selected Column Tabs item for one column and whether that item's own
effective area
is complete or incomplete in the viewport. It is column-local presentation
state, not proof of global focus. Active completeness never describes an inactive
item and is not inferred from the column summary.
_Avoid_: active column size, focused window

**Focused Active**:
The derived correspondence between the one globally confirmed native focus and a
column's selected stack item. Only this projection may drive reveal/raise/follow.
If native focus is outside the strips, untracked, or unresolved, there is no
Focused Active while each column retains its own remembered selection.

**Presentation Pending**:
A column-local settlement fact for missing or unusable native evidence, a
settle-window wait, an in-flight frame/focus transaction, or an active overview.
`Pending` is not a blanket write gate: the current transaction phase still allows
its bounded write/readback/retry or focus-observation work. It never starts a new
target generation and never treats missing evidence as unbounded.

**Presentation Blocked**:
A hard column-local effect gate entered for conflicting evidence, unsupported or
unrepresentable projection, a definitive presentation refusal, or exhausted
bounded confirmation. It preserves the last stable native frames, freezes new
frame writes/raises/focus/retries, and waits for a valid evidence, capability,
surface, or user-triggered generation change. It never rewrites authored intent.

**Presentation Transaction Phase**:
The independent, generation-bound execution phase of one column presentation:
`Selecting`, `Applying`, `AwaitingFrame`, optional `AwaitingFocus`, then
`Settled` or `Failed`. It is separate from whether the column's last presentation
is Settled, Pending, or Blocked.

**Intent Authority**:
The provenance that decides whether a frame transaction may touch authored
layout intent. `Authored` carries the owning edit and its non-empty field-binding set;
`PresentationOnly` may write derived frames and presentation/focus effects but
may not call authored writers, external adoption, alignment, or weight
normalization. Target derivation, including AxisFit, does not change this
authority.

**Presentation Write**:
A derived frame, Column Tabs selection, raise, or focus effect that realizes
presentation
state. It carries `PresentationOnly` authority and may update native observations
and presentation transactions, but never an authored width, height policy,
weight, membership, or size intent.

**Column Tabs**:
A derived presentation for a column whose items each fit the viewport but whose
legal Stack content height is strictly greater than the viewport. Every item
requests the column's window-viewport height (capped by native max) and is
centered independently on each axis when smaller; one active item is raised and
the other items are presented but not frontmost. Column Tabs is not a native tab
group, a new stack item, or a replacement for authored `HeightPolicy`, weights,
membership, or stored `Balanced`/`Custom` policy. It was called `Deck` before
[ADR 0026](adr/0026-column-tabs-vs-native-tabs.md); the code prefix is `Tabs`.
_Also called_: Column Tabs column, Tabs column
_Avoid_: Deck (the retired name), Card

**Column Tabs Bar**:
The Spool-owned chrome beside a Column Tabs column's window content: one
non-activating panel per shown column, showing one application icon per logical
window item. The bar **floats**
([ADR 0049](adr/0049-column-tabs-bar-floats-outside-column-layout.md)): it is
derived from the column's content rectangle and contributes nothing back to the
layout, so it takes no width and no height from the window or the column and it may
cover another window, a padding band, a gap, or the screen edge. It sits on the
column's left by default, and `bar_position` also allows `right`, `top`, and
`bottom`. A `left`/`right` bar is `bar_thickness` wide with icons flowing down; a
`top`/`bottom` bar is `bar_thickness` tall with icons flowing across.
`bar_length_ratio`, `bar_alignment`, and `bar_offset` place it along that edge, and
a negative offset deliberately overlaps the content. A fitting icon group is
centered on the bar's flow axis; when the column holds more items than the bar can
show, the group starts at the bar's own start and the bar scrolls its icon band, and
a scroll there never selects another item. Appearance is configuration, not
layout ([ADR 0050](adr/0050-column-tabs-bar-appearance-and-interaction.md)):
`background_color` fills the plate, `active_color` the active item's cell,
`hover_color` the icon under the pointer, and `pressed_color` the pressed one;
`icon_padding` is the room kept on each side of an icon inside a cell of
`bar_thickness`, and `tooltip = false` removes the title tooltip without changing
the icons or the click path. Clicking an icon selects that item and focuses and
raises its representative window. Not to be confused with the Bar (the menu-bar
pill), which is a different overlay.
_Avoid_: tab strip, deck bar, sidebar (the bar is not layout)

**Column Tabs Bar Pointer State**:
The hovered and pressed icon indexes one bar holds between pointer events, owned by
the pure `BarInteraction` state machine and interpreted through that bar's
`BarStack`. A cell's fill follows one precedence: pressed, then hovered, then
active, then idle. A press followed by a release on the same cell is the only
click; releasing elsewhere, on blank bar, or after leaving the bar is not. A plan
replacement or a scroll checks both indexes against the newly visible cells and
drops any index whose cell is no longer drawn, so no highlight can name a cell the
bar does not show.
_Avoid_: selection (the pointer state selects nothing), focus

**Column Extent**:
The horizontal space one column occupies in its strip, which is exactly its
`content_width`. There is no bar-inclusive extent: a floating Column Tabs bar
contributes no width, so column positions, the strip's total width, its horizontal
scroll bounds, and every focus reveal measure the content rectangle alone
([ADR 0049](adr/0049-column-tabs-bar-floats-outside-column-layout.md)). A focus
reveal therefore shows the column's content, not a content-plus-bar pair, and the
bar beside it may then sit outside the viewport or over a neighbouring column.
_Avoid_: slot width, column extent (as a sum), bar-inclusive width

**Tabs Command Context**:
The one answer a Column Tabs command needs before it acts: which Space, strip, and
column the command is about, and whether it may act right now. Exactly one owner
(`TabsCommandContext`, resolving to `ResolvedTabsContext`) computes it for
`TabsStep`, `TabsSelect`, `TabsScroll`, and the diagnostic pass; a command chooses
only what to do with the answer (silent no-op, discard the scroll accumulator, or
publish a diagnostic status). The commands differ only in how they locate the
context: the focused window, the pointer, or the Space and column a Bar click named
([ADR 0029](adr/0029-tabs-command-context.md)).
_Avoid_: command gate, pre-check, tabs precondition list

**Tabs Raise Grant**:
The one authorization a Column Tabs selection has to focus and raise its
representative window: a queued `TabsFocusRequest`, or the `TabsRaisePermit`
issued from it, which names the ownership identity (`TabsOwnership`: strip,
column, item), the native window incarnation, the remembered selection revision,
and the presentation generation. Whether it is *still* current is one comparison,
`TabsGrant::is_current(&TabsAuthFacts)`, and its failure is one named reason
(`TabsStale`): ownership released or moved, the written ownership generation, the
incarnation, the presentation generation, or the selection revision — plus
`GrantReleased`/`GrantAdvanced` for the grant's own phase. Each decision point
chooses only the consequence of a stale answer; it does not re-list the facts
([ADR 0038](adr/0038-one-tabs-grant-comparison.md)).
_Avoid_: permit check, tabs staleness tuple, grant token fields

**Native Tabs**:
A macOS/App-owned tab group: several native windows the App itself presents as
tabs, of which the App shows its own selected member. This is a **backing detail**
of one logical window item, never a column kind, presentation mode, or third item
type ([ADR 0027](adr/0027-logical-window-items.md)). Switching the selected tab
only updates that item's current representative and its facts (icon, title,
native caps); item identity, item count and order, column width intent, and Column
Tabs selection do not change. Dormant tabs contribute no width/height constraint.
_Avoid_: tabs (unqualified), boat tabs, native tabs column

**Intent Ticket** (`IntentTicket`):
The named set of facts that says *which author edit* one frame write is bound to:
the column, the strip's structure revision, the column's width and height
revisions, the logical stack item and its own height revision, and the slot each
dimension resolves to. `LayoutStrip` is its only producer, so two same-shaped
revisions can never be transposed by position. It answers the alignment question
of [ADR 0011](adr/0011-realization-outcomes-and-alignment.md) through
`resolves_a_newer_width_than` (the resolved width slot) and
`edits_a_newer_item_height_than` (the item's own revision); a column height edit
moves the column's revision for every member and never counts as an item's own
edit ([ADR 0030](adr/0030-intent-ticket.md)).
_Avoid_: frame intent tuple, intent key

**Realization Failure**:
A native write/readback outcome that ended without confirmed realization under
the existing outcome rules, such as a refusal, non-submission, or a stable
mismatch after the grace period. It does not change an `Axis Fit` and never
proves an axis is `Oversized`.
_Avoid_: oversized, unsupported constraint

**Focus Follows Column Scroll**:
The rule that a manually scrolled column transfers focus to the nearest visible
stack item in the scroll direction once the focused item is completely outside
the viewport. Partial visibility keeps focus.

**Native Fullscreen**:
A window-level fact: macOS has taken the window into a fullscreen Space. The window has left every Layout Strip, and the platform owns its Space and geometry. Distinct from a Native Space whose kind is fullscreen: the fact names the window, never a strip's shape. Returning is one transition back through ordinary admission, and the column width it returns with is the width of the frame macOS restored.
_Avoid_: fullscreen strip, temporary Space, NativeFullscreenMarker

**Action Intake**:
The path by which a requested action reaches a running Spool instance: a checked control request that is owed a receipt, a fire-and-forget request, a keybinding, or a script. Intakes differ in acknowledgement, not in whether the action must be admitted.
_Avoid_: Action source, Entry point

**Action Admission**:
The decision that a requested action is accepted, refused, or ends the session, together with the order in which its effect is realized. It is one decision per request and does not depend on how the request reached Spool; the intake determines only whether the requester is owed a receipt. Action Admission includes the session-reach classification: whether an action needs a writable session or only a running one.
_Avoid_: Command validation, Window Admission

**Window Admission**:
The decision to track an independent application window, ignore a non-window or excluded surface, or defer while its identity evidence is incomplete. Fallback admission carries an initial floating preference, but does not determine layout capability or override explicit placement choices.

**Fallback Admission**:
Conservative admission of a nonstandard AX window using independent parent, valid geometry, visible normal/floating-layer surface, and close/minimize-button evidence. Its initial floating preference is generic, not a Quick Look or application-name rule; the evidence is not a liveness requirement for an already tracked identity.

**Command Admission**:
The decision to accept a runtime action and carry it out against current Spool and native state, or to refuse it with a reason. It concerns whether a command is acted on, not whether a window is tracked: Window Admission decides whether an independent application window enters Spool, while Command Admission decides whether an instruction about already-represented state may change or act on it now. Acceptance is not proof that a native effect has completed.

**Layout Capability**:
The operations the current backend can perform on a window, distinguished as supported, unsupported, or unknown. Capability does not describe the window's purpose.

**Attached Space Ownership**:
The positively known native location of a Space: exactly one connected display whose inventory lists it. Ownership is independent of visibility — a display owns a Space whether or not it is currently showing it — so an invisible Space that one connected display owns is still a valid target for native layout effects. An unreadable inventory leaves ownership unknown; detached or ambiguously located Spaces do not establish a unique connected owner.
_Avoid_: Visible Space, current Space, focused Space

**Layout Preference**:
A default or user-specified choice of tiled or floating behavior. Explicit choices override the fallback-admission default. A preference cannot create missing capabilities.

**Deferred Tile Request**:
A retained request to tile after temporary capability or native-state uncertainty clears, distinct from a completed choice to float.

**Layout State**:
The Spool-owned arrangement of tiled windows, including strip membership, column structure, ordering, and logical sizes.

**Strip Offset**:
How far a Space's strip is scrolled inside its viewport. The strip is one surface — wider than the display whenever its columns do not fit — and the offset is its only state: rendering computes every window's position from it, so the position mode is not a render input. It is retained because a mouse scroll writes it as real state that stays where the gesture left it; a structural change or a focus change may overwrite it. It is its own component (`StripOffset`) on the strip entity; the strip's `Position` is the presented value, which animates toward it and carries a running gesture's displacement as an overlay. One function writes it (`set_strip_offset`), one function clamps a target into the mode's range (`set_strip_offset_clamped`), and one function decides a reveal target (`apply_reveal`); see Reveal Request.
_Avoid_: strip position, offset (unqualified) — a column's own position is a `LayoutPosition`, a different thing

**Position Mode**:
The global preference for where the focused window sits on its display, applied on any observed focus change, and the source of the strip's scroll range. One of **Fixed** (a chosen screen side — center, left or right, placed at that anchor even when already visible), **Visible** (moved only when not fully on screen), or **Packed** (the core scroll range and nothing more: the content always covers the viewport, so at least one window stays on screen — the strictest mode, which the others relax by adding scroll allowance).
_Avoid_: auto_center (the boolean option this replaces), alignment (already means Realization Alignment), anchoring

**Reveal Request**:
The one description of a reveal: which window, why it is being revealed (`RevealReason` — confirmed focus, Space arrival, structural change, cross-Space follow, the `reveal` command, or an `EnsureVisibleMarker`), how its resting place is chosen (`RevealMode`), and the strip offset it replaces. It is a value, not state: nothing reads it back, and a reveal leaves no arrival state behind. Every caller states a request and no geometry — no trigger, command or structural pass picks a viewport or writes an offset itself — and `apply_reveal` derives the single target from the Published Column Projection and hands it to the one clamped write.
_Avoid_: scroll-into-view (the retired name of the one writer it replaced), reveal state, pending reveal

**Reveal Mode**:
How a reveal chooses the strip's resting x. `Position(mode)` uses the configured position mode over the column's complete extent, including its minimum-shortfall `visible` semantics, which leaves a fully visible column exactly where it is; `Anchor { screen_x }` is a command that named the screen x the window content's left edge should take, with the target computed from the published content-left placement and still clamped into the mode's range. The modes are different questions, not different writers: `Snap` and `Center` are two anchors, and neither may be rewritten into the shortfall form.
_Avoid_: position mode (that is the configured preference the `Position` variant carries), anchor mode (say anchored reveal)

**Reveal Target**:
The offset a reveal asks the strip to animate to, derived from one settled layout and one confirmed focus. Its rectangle is the focused column's complete extent (`slot_left` through `slot_left + extent`), not merely its window content. It is only ever written on the Reveal Space, through the one clamped write, and it is stable under re-derivation: asking the same request again produces the same offset, so a second pass cannot move the strip a second time. The frame a Space becomes active writes none, and the pass that runs after the focus is confirmed writes the final one, once. See [ADR 0035](adr/0035-one-reveal-one-target.md), [ADR 0036](adr/0036-active-visible-space-gates-reveal.md), [ADR 0037](adr/0037-one-reveal-request-one-target-one-writer.md) and [ADR 0047](adr/0047-focus-reveal-targets-column-extent.md).
_Avoid_: animation goal, provisional offset, scroll-into-view target

**Strip Activation**:
Which of three situations a strip is in for a reveal pass: waiting (it is not the active Space, so an intent that answers the user keeps its marker and a pass editing a hidden Space's retained layout still writes), arrival (the strip became active this tick, so no pass writes — its focus and widths are the handover's), or settled (the pass owns its target). It is one predicate (`scroll::strip_activation`) because the structural, reshuffle and ensure-visible passes must not disagree about the same frame.
_Avoid_: activation state, newly-active guard (the expression it replaced)

**Click Reveal**:
The reveal a mouse-down requests for the column it hit, recorded as `EnsureVisibleMarker` in the same input pass as the click's focus request. It does not wait for a confirmed focus and it is not a second focus request: the pointer named the target, which is why a sheet holding `AXfocusedWindow` cannot block it (ADR 0034). It is the `Position(visible)` reveal mode, so a fully visible column still moves nothing and the position mode keeps its anchor.
_Avoid_: auto reveal, click focus, reveal intent (too vague — say whether it is the click's or the command's)

**Sheet Reveal Proxy**:
The attribution of a click on a native surface that is not a tracked window — a save sheet, a drawer, an application's own panel — to the tracked window that owns it, so the click's reveal reaches that window. Accepted evidence is the platform's association list plus the surface's owning process: same process, tiled, available, in the active Space, and the only candidate. The surface stays an `Ignored Window`: no entity, no column, no focus confirmation. It is a reveal proxy only, not a parent/child window model.
_Avoid_: child window, sheet entity, focus proxy

**Unreadable Focus**:
The state in which the frontmost application cannot say which window it has focused. Three shapes carry it, and they are one fact: `kAXErrorNoValue` (no focused window), `InvalidWindow` (the window is gone), and `ax_window_id`'s `InvalidInput` (the element the application named carries no window number — the shape a sheet produces). None of them is evidence that focus moved elsewhere, so the state-sync audit asks for one revalidation instead of keeping a stale anchor.
_Avoid_: no focus (a sheet usually does have focus), focus lost

**Published Column Projection**:
The columns whose layout the render has actually published: every column up to the first one whose width intent does not resolve. A reveal target comes only from this projection, because past that point a column's x coordinate rests on an observed-width fallback standing in for a width nobody has declared, and the first ready width moves it. A reveal that cannot find its focused column there writes nothing and leaves the offset as it is; the change that publishes the width re-derives the one final target. The scroll range may still read the wider anchored projection, because a bound is not a target.
_Avoid_: observed projection (that is the bounded view, not the published one), fallback width (a withheld column's stand-in, which never decides a target)

**Reveal Target**:
The offset a reveal asks the strip to animate to. One settled layout and one confirmed focus produce one target: the frame a Space becomes active writes none, and the pass that runs after the focus is confirmed writes the final one, once. It is only ever written on the Reveal Space. See [ADR 0035](adr/0035-one-reveal-one-target.md) and [ADR 0036](adr/0036-active-visible-space-gates-reveal.md).
_Avoid_: animation goal, provisional offset

**Reveal Space**:
The one strip a reveal effect may animate: the active display's active, visible Space, matched by entity (`ActiveDisplay::active_strip_entity`) rather than by searching every strip for the one that holds the window. A confirmed focus gates *state* on any Space — the coordinator confirms it, `FocusedMarker` moves, the selection memory follows — and the Reveal Space gates the *reveal effect*: a focus change on a hidden Space, or on a visible Space of a display the menu bar is not on, writes no `StripOffset` and queues no `RepositionMarker`. The `contains(entity)` search is what let a hidden Space scroll itself first and the visible Space scroll back afterwards. See [ADR 0036](adr/0036-active-visible-space-gates-reveal.md).
_Avoid_: focus Space, current Space (say whether you mean the confirmed focus or the visible Space, since they are now different questions)

**Focus Intent**:
A focus change the user asked for, as opposed to the focus a Space switch moves on its own. `FocusCoordinator` records it: an `Explicit` request (a click, a keyboard change, a command, a Tabs raise) is intent, an `Automatic` request (a Space restoring its remembered focus) is a migration, and a still-awaited request that names another window explains the window the platform lit on its way to its target. A confirmed focus change with no request at all is intent too — macOS handing focus to a window of the Space the user is already in. Only intent reveals; a migration only updates state. See [ADR 0036](adr/0036-active-visible-space-gates-reveal.md).
_Avoid_: parked intent, settling state (the reveal keeps no arrival state of its own; the coordinator's request is the whole record)

**Focus Source**:
Who asked for a focus change, recorded once where the request is made and carried by the confirmation it produces. `FocusRequestSource` has five values — `PointerHover` (`focus_follows_mouse` moved focus onto the window under the cursor), `PointerClick` (a pointer button went down on it), `Command` (a keybinding's action, an IPC command, a script, a Tabs selection, a native Space command), `AutomaticRestore` (the layout restored focus itself), and `Native` (the platform moved focus with no Spool request naming it, e.g. Cmd-Tab). It is the only answer to "why did focus move here"; a consequence that only some sources want is a named predicate on it (`allows_reveal`, `allows_pointer_warp`), never a flag beside it. Only a hover suppresses both: the pointer is what moved and it is already on the window. See [ADR 0039](adr/0039-one-focus-source.md).
_Avoid_: mouse flag, hover flag (the source is a property of the focus change, not a mode of the input layer; `crate::events::FocusSource` is a different question — which evidence path reported an observation)

**Space Arrival**:
The moment a Space becomes the active one, holding the focus macOS confirmed for it. That focus is state, not a reveal request — the user chose the Space, not a window — so the arrival itself writes no offset. A confirmation that landed while the Space was still hidden could not reveal then, so the frame the Space becomes the active one reveals the focus it arrived with, once, and only when an explicit request named that window. The structural pass on that frame is 0035's, unchanged.
_Avoid_: Space transition (that is the native slide), activation frame (that is 0035's single frame), settling (there is nothing left to settle)

**Desktop Layout**:
One Space's target geometry as a value: a map from each tiled member to the rectangle it should have, tagged with a monotonic version and the snap policy that produced it. It is the currency between pipeline stages, not a module: Render returns it, Diff compares two of them.
_Avoid_: render frame (that is the Bar's), layout snapshot

**Frame Change**:
One window's move from the rectangle it currently presents to the one a Desktop Layout targets, plus whether it must land immediately (`snap`) instead of animating. A swipe or a deep vertical parking move snaps; everything else animates.
_Avoid_: delta, diff (unqualified)

**Window Spring**:
The per-window animation state: a position and a velocity driven toward the target by a critically damped spring. A target change swaps only the target, so an interrupted animation keeps its speed.
_Avoid_: transition (the first-order interpolation it replaces), tween

**Retained State**:
The desired arrangement, declared Spaces, focus memory and each Space's Strip Offset that Spool holds while the daemon runs. It exists only for that run: a restart rebuilds it from rules and current native observation, and no document of it is kept.
_Avoid_: saved state, persisted state, snapshot

**Declarative Window Management**:
Window management in which explicit desired state expresses intent and native observations establish what has actually been realized. A valid desired arrangement remains meaningful while its Space is invisible or its realization is temporarily blocked.

**Window Management Intent**:
The latest accepted choice of arrangement or target, distinct from the outcome currently permitted by native constraints. A constrained outcome does not itself replace that choice.

**Effective Layout Target**:
The layout outcome derived from the latest Window Management Intent under evidenced, currently applicable constraints. It is a derived target, not an independently authored choice or an observed fact.

**Constrained Realization**:
A layout outcome that meets its Effective Layout Target while an applicable constraint prevents full satisfaction of the original Window Management Intent.

**Realization Alignment**:
The authored-state correction that follows a realization Spool gives up on: retained intent is updated to the value the display actually shows, so state and display agree again. It applies only to a definitively refused realization (the platform answered that this request is invalid, or the target provably ceased to exist) or to one still unrealized after its grace period, and only while that failed round carries `IntentAuthority::Authored` for the edit that still owns the field. Passing through AxisFit or a display constraint does not remove that authority. It corrects an authored intent field, never a derived target, and the evidence for the displayed value is the same fresh, stable observation external adoption already requires. Column Tabs, constraint refresh, presentation-only writes, and their retries may not invoke it. Also called alignment; _avoid_ "rollback", which implies restoring the previous authored value.

**Realization Grace Period**:
The bounded time an accepted intent may remain unrealized before Spool treats it as unachieved and aligns state to the display. It begins when the realization is submitted and ends at the last readback checkpoint; an observation that is unreadable or still in motion does not end it, because unknown is not a shown value.

**Space Focus Preference**:
A Native Space's preferred focus target, covering tiled and floating windows. It is distinct from a request to activate that Space or window now.

**Logical Navigation Selection**:
The latest accepted navigation choice within a Native Space, which may precede native focus confirmation.

**Space Focus Indication**:
The visible indication of a Native Space's retained focus choice, independent of whether that Space is globally active. It does not assert that the selected window currently receives keyboard input.

**Confirmed Focus History**:
A Native Space's record of windows whose focus was confirmed by native observation. An accepted but unconfirmed navigation choice is not a confirmed visit.

**Activation Intent**:
The current request to activate a particular target in the Desktop Session. It is distinct from actual keyboard focus and from each Space's retained preference.

**Window Placement Intent**:
A tracked window's desired Native Space association, distinct from its observed native membership.

**External Adjustment**:
A stable external change accepted as a new Window Management Intent under the applicable domain policy. Acceptance does not establish whether a person or an application caused the change. A Tiled Window's pure move is not an External Adjustment: it authors no position intent and no size intent (see Transient Tiled Move). An external size change still is one, and stays subject to the width/height adoption gates.

**External Focus Yield**:
The termination of an activation request after fresh evidence establishes stable conflicting focus under the focus policy. It preserves the unfulfilled request's outcome without treating the other window as successful completion of that request.

**Column Identity**:
A column's identity within one Spool run, independent of its current ordinal or member order. A destroyed column's identity is not reused.

**Column State** (`ColumnState`):
The one record of a column's authored intent: its identity, width intent and
intent revision, height policy and height revision, scroll offset, and its
configuration and native width constraints. It is stored inside the `Column`
beside that column's items, so a structural edit cannot move one without the
other ([ADR 0028](adr/0028-fused-column-state.md)). It holds no item list.
_Avoid_: column metadata, parallel column states, column index state

**Column Width Intent**:
The original choice of a column's layout-slot width in logical points, as an absolute value, a proportion of its usable viewport, or an inherited configuration default. An ordinary new column without an explicit width rule adopts its admitted window's logical width once as an absolute value; later native observations and preset changes do not reseed it.

**Navigable Layout**:
A read-only projection of a Space's retained layout containing available, visible tiled identities, with stack and tab structure preserved. Directional, first/last/numeric, and next/previous tiled focus use this projection; retained unavailable identities are restoration data, not navigation targets. Projection never deletes or reorders the original layout.

**Column Ordinal**:
A column's one-based position within a Native Space's complete retained layout, including hidden or unavailable retained columns, at the time it is inspected or selected. It identifies a current position, not a persistent column identity, and filtering a view does not renumber it.

**Tiled Stacking Order**:
A derived bottom-to-top request order for the currently visible active Space.
Automatic repair only raises windows with overlapping observed rectangles on
that display, with the confirmed focus last when repair is needed. Disjoint
windows require no automatic AXRaise sweep; explicit layer raises still include
the whole eligible strip. Known pending geometry defers automatic repair.
Automatic repair also reads the presented `WindowServer` front-to-back order and
skips the sweep when it already matches the plan, because `AXRaise` is an
application action that also rewrites the target application's key and main
window. An unavailable or incomplete native order falls back to raising.
Eligible columns farther from confirmed tiled focus are raised first; ties use
layout order, and the focused window is raised last. Edge slivers participate.
Each native tab group contributes only its selected tab. Hidden, minimized,
unavailable, floating, fullscreen, and migrating windows do not participate.
Requests do not prove native z-order and never substitute for focus confirmation.

**Retained Presentation Slot**:
A temporarily inaccessible identity may keep its layout structure for recovery without occupying a tile or Bar icon. Lifecycle reconciliation excludes that presentation slot when a complete AX inventory omits the identity and its uniquely known, visible user Space no longer presents it. Unknown queries, inactive Spaces, and native transitions do not establish that absence. Bar and tiling consume the same exclusion state; renewed AX availability restores the original slot.

**Bounded Presentation Hold**:
The single lifecycle decision that a window whose departure is unresolved is still a presentation subject. It reuses the existing 100 ms native intake window (`handover::ADMISSION_GRACE`), measured once from the first observed departure and never renewed: a later observation that finally sees the surface gone ends the hold rather than extending it, and the only extension is a paired Space handover bound to that same window's incarnation. Layout and Bar consume this one decision instead of classifying absence separately; native operations stay prohibited for the whole hold. A confirmed absence, a genuine close, or a native Space that is itself fullscreen still removes the projection as before.
_Avoid_: pending window, grace period, debounce

**Desired Window Frame**:
The final window geometry implied by the current Layout State — or, for a floating window, by its retained geometry intent — replaced by an observation only when a policy adopts one. It is unaffected by animation progress or an unsuccessful macOS write. A command that queues geometry writes only its input state; the queued frame is not a Desired Window Frame until the derivation publishes it, so reading this value never returns a frame the window has merely been asked to move to.
_Avoid_: Layout frame, target position, pending frame

**Presented Window Frame**:
The window geometry Spool is currently asking macOS to display. It converges toward the Desired Window Frame and may be between two layouts.
_Avoid_: Current frame, actual frame

**Observed Window Frame**:
The latest window geometry successfully read back from macOS. It is the physical projection used by hit testing, queries, and drift detection.
_Avoid_: Cached frame, expected frame

**Window Frame Reconciliation**:
The bounded process that compares Desired and Observed Window Frames and retries when macOS has not converged, while preserving application size constraints and temporary failures.

**Geometry Gesture**:
A burst of externally initiated window move or resize observations treated as one state change after a quiet period.
_Avoid_: Resize event

**Transient Tiled Move**:
A Geometry Gesture that changed only a Tiled Window's origin. It is a temporary displacement, not authored position: the Desired Window Frame and `Position` keep the layout target the strip still owns, the drag becomes a Presented Window Frame so the return starts where the window was let go, and one reprojection request makes Render re-derive that unchanged target so the return animates instead of jumping. A move that also changes size is not transient: it is an External Adjustment through the existing width/height adoption. A Floating Window's move is authored geometry, not a transient displacement.
_Avoid_: Move adoption, position intent

**Launch Window Snapshot**:
The pre-Spool geometry and exact identity of a window already present when this Spool process starts. It is session-local and distinct from persisted layout state.
_Avoid_: Window state, restore state

**Exit-Restorable Window**:
A live, accessible tracked window confirmed windowed at graceful exit. An eligible launch snapshot supplies its preferred frame; otherwise its current frame is used.

**Exit Restoration**:
The graceful-exit restoration of eligible launch geometry, constrained to a currently available display. Windows without a launch snapshot also have their current geometry constrained. Oversized windows are resized to fit when the application permits; refused writes are logged and retried at most once to correct the origin. It does not alter Native Space membership, window visibility, focus, or z-order.
_Avoid_: Exit centering

**Bar**:
Spool's floating panel over a display's menu bar: a content-sized pill that
presents its Spaces, their windows, and the fixed overview controls. It covers
the menu bar's centre while expanded, so collapsing it is how the menu bar is
handed back.
_Avoid_: Status bar, toolbar, taskbar

**Menu-Bar Band**:
The reserved strip at a display's top that the system menu bar occupies,
measured as a scalar top inset in logical points. It is composed by one rule
from the system menubar height, the Cocoa `frame − visibleFrame` top inset, the
safe-area top (the Notch), and a configured override, and it has one
authoritative value per display. The layout uses that value exactly; the Bar
draws it within its own `[18, 64]` envelope, so a band outside the envelope is a
recorded split between the two representations, not two sources.
_Avoid_: menu bar height, usable top

**Bar Sliver**:
The pill's full width in 2pt of glass at the screen's top edge: the only part
of the Bar still on screen once the pill has slid away. Touching it brings the
pill straight back. Its hit zone is 10pt tall, reaching down into the menu bar.
_Avoid_: Handbar, grabber, chevron, pull tab

**Notch**:
The camera housing that interrupts the top edge of a built-in display. Spool
never draws on it: it is a hole in the display, and the Bar works around it. The
measured value is the gap between the display's two auxiliary top areas, which
is what `notch_gap` returns and what `BarSurface::notch` carries; a display
without one reports no gap at all.
_Avoid_: Camera cutout, notched display (the display has a notch; the notch is
not the display)

**Notch Lane**:
One of the two runs of Spaces either side of the Notch on a notched display.
Both lanes hug the Notch plus one horizontal padding a side, so the
leftover space falls at the display's outer ends, and nothing is ever split
across it.
_Avoid_: Notch spacer, cutout lane

**Native Space**:
A macOS-managed desktop or fullscreen Space. macOS owns its lifecycle, order, visibility, and window membership.
_Avoid_: Workspace, virtual workspace

**Active Display**:
The display macOS puts the menu bar on. It is the display whose visible Native
Space is the Active Space. It is a projection of the native topology observation,
owned solely by the reconciliation pass, never of focus; when the read is
unavailable the last known active display is retained rather than guessed at or
cleared.
_Avoid_: focused display, main display

**Active Space**:
The Native Space the active display — the display macOS puts the menu bar on —
is currently showing. It is the scope of the state document's `active` object:
`active.space_id` and `active.focused_*` describe this Space, so a window focused
on any other Space leaves `active.focused_*` null. Derived from the native
topology observation, never from focus.
_Avoid_: focused workspace

**State Snapshot**:
Spool's current externally readable projection of displays, Native Spaces, Tracked Windows, focus, visibility, and observed geometry. It is a point-in-time value, not an event history.
_Avoid_: Event state, Lua state

**Desktop Session**:
The current user's graphical desktop, encompassing applications, windows, displays, Native Spaces, and focus. Its lifetime and identity are independent of a particular Spool daemon run or saved layout.
_Avoid_: Daemon session, saved session

**State Change Notification**:
A public, possibly coalesced notification that part of the State Snapshot changed. Consumers use it as an invalidation signal and obtain a fresh State Snapshot whenever exact current state matters.
_Avoid_: Raw event, event log

**Native Observation**:
An on-demand, read-only collection of macOS window, display, Space, and focus evidence obtained independently of Spool's running daemon and tracked inventory. It records what the native sources could establish during collection, including uncertainty, rather than an atomic or infallible picture of the desktop.
_Avoid_: Real state, ground truth

**Native Evidence**:
A result attributed to a particular native source within a Native Observation, retaining its read outcome and any disagreement with other sources. Correlating evidence with a window does not replace the source results or discard evidence that cannot be correlated.

**Script State**:
A script-owned persistent key-value store. It remembers script choices across reloads and restarts but is not authoritative window or layout state.
_Avoid_: Window state, current state

**Configuration Script**:
The long-lived Lua program that declares Spool configuration and registers event handlers and keybindings.
_Avoid_: Client script

**Client Script**:
An on-demand Lua program that queries or controls a running Spool instance and ends when that invocation completes. It cannot register configuration handlers or keybindings.
_Avoid_: Configuration script

## Insertion Anchor

The window whose column a window that is entering a Space's strip sits directly behind. It is resolved at the moment of insertion from the focus Spool has already observed — confirmed focus, then a pending focus request, then the projected focus marker — never from a remembered column index, the column the window left, or the frame it occupies. The arriving window is never its own anchor: macOS usually focuses it before Spool places it, and because a tiled window enters the Space's focus history only once it holds a strip, the newest record is the window it displaced. A window that was already focused before it re-entered the strip is that newest record itself and therefore anchors nothing. An anchor that holds no column in this strip — floating, in another Space, destroyed, or unavailable — also anchors nothing, and the arrival appends to the last column.

_Avoid_: saved index, focused column number, insertion position

## Stack Height Intent

The positive relative share of vertical space desired by one stack item. A new item has share one. Shares belong to independent frame items, including a native tab group as one item's backing, and survive reordering or temporary absence. Equalizing gives each item the same share. Available space and layout limits determine effective heights without changing these original shares.

## Stack Item Identity

The continuing identity (`StackItemId`) of one `WindowItem` within a layout. Changing its position or selected native tab does not replace the item, because the identity lives on the item rather than in its backing membership. A genuine split creates independent identities; a confirmed destruction ends the corresponding identity.

## Stack Projection Participant

A stack item that currently contributes to layout projection because at least one of its members reserves projected height. Only participants reserve vertical space, receive or donate an external height edit, and count toward the stack minimum. A retained item that is not a participant keeps its identity and raw share for a later reappearance.

The question has one entry, `LayoutPlacement::height_eligible(entity)` (ADR 0040), and two named answers. A member is a **published** participant when it is a layout participant *and* has a locatable target frame; that is the set every vertical target may aim at. It is a **retained** bound when it is a layout participant *or* still has a live window row, which excludes only a confirmed ordered-out member; the clamp of a stored per-column offset reads that wider set, because an offset clamped to zero while native Space membership is frozen is never re-derived. Availability alone is neither answer: it says Spool tracks a live window, which stays true for a window whose membership or frame is momentarily unknown.

## Participation

The one read of what a tracked window is taking part in right now, from the
components that already state it: `Windows::participation(entity)`. It reports
one of four things — `Tiled`, `Floating` (with the recorded Floating Reason and
whether that diagnosis still blocks tiling or has recovered), `Pending` (the
native size answer is not usable yet, or a retile is waiting for one), or
`Excluded` (parked, minimized/hidden, native fullscreen, or unavailable). The
dimensions behind it stay independent: a window can be floating *and* minimized,
so the class reports the strongest obstruction while each named question —
tiled placement, visible, tiling-eligible, Tabs participant — keeps its own
answer.

Participation is a read projection, not a state. `Floating` is still the
placement fact, and the sticky diagnosis is the Tiling Record it reads, which one
writer owns. Every structural membership change now states a Structural Membership
Edit, so "who added or removed this member" has one answer per call site. The
Tiling single-source refactor is not finished: `Floating` is not a derived query
surface.

_Avoid_: participation state, tiling component

## Unresolved Member Slot

A retained member position within a stack item whose window identity could not be cached when intent was saved. It preserves the item's member count and order for a later validated binding; it is not an identity, and it never authorizes one.

_Avoid_: Anonymous window, missing window, placeholder identity

## Declared Space

The Space a tracked window's state says it belongs to. It must name a Space that exists and is a user Space, or be unknown while no valid target is known; it never holds a target that cannot be validated. An accepted membership edit declares it, and an external fact that invalidates a target which was valid repairs it.

_Avoid_: Target Space, desired Space, pending Space

## Space Repair

A recorded change of a Declared Space onto a target that is valid again, together with the fact that required it: the Space was destroyed or merged away, it became native fullscreen, the window was moved somewhere else, an attempt was not confirmed, or a member's identity retired. A repair changes state only; it performs no native write.

_Avoid_: Fallback, correction, fixup

## Membership Attempt

The most recent try at realizing a window's Declared Space, and how it ended: submitted and awaiting the membership audit, confirmed, timed out, retired with its member, or refused with the caller's reason. It is diagnostic only — no layout, effect, or admission decision reads it.

_Avoid_: Move request, pending move

## Screen Attribution

The display a window's frame is on by geometry: the display whose screen area
overlaps the observed frame by the largest positive area, with ties going to the
smallest display id. It is decided from the observed frame alone, so a
cross-display or off-screen window attributes independently of which layout
strip holds it.

_Avoid_: Membership display, layout display

## Membership Display

The display of the Space whose layout strip holds a window. It answers where the
window's position belongs, not where its frame currently is: a window dragged
onto another display keeps its membership display until its layout membership
changes.

_Avoid_: Screen attribution, geometric display

## Colour

A colour as four channels — red, green, blue and alpha — each normalized to
[0, 1]. `util::Color` is the shared representation for configured colours such
as the Bar's preferences, and `Color::parse_hex` parses the configuration hex
strings. The parse reports failure rather than guessing; each caller owns its
fallback.

_Avoid_: colour tuple, RGB triple, (f64, f64, f64)

## Bar Metrics

The per-display resolved drawing numbers the Bar's layout consumes: icon size,
icon and item gaps, vertical and horizontal padding, label width, the deck
exposure step, the toolbar width, the toolbar icon scale, and whether inactive
Spaces collapse. Resolved once per display update from `BarPreferences`, so no
drawing path reads configuration itself and a reload cannot half-apply.

_Avoid_: layout config, bar constants, BarPreferences (that is the input, not the
resolved numbers)

## Deck Exposure Step

The number of points each layer of a collapsed Space's icon deck is offset from
the one in front of it. `bar.collapsed_icon_step`, 5 by default; the deck's lane
is `(layers - 1) * step + icon_size` wide. It decides what a collapsed Space
draws and how wide its slot is, and it never moves a window.

_Avoid_: collapsed width, deck width, stack overlap

## Hover Wash

The translucent rounded fill the Bar draws behind the strip icon under the
pointer, from `bar.hover_color` at `bar.hover_corner_radius`. Hovering a Space
lane draws none, and it is not the toolbar button's breathing highlight, which
is a Core Animation layer of its own.

_Avoid_: hover highlight, hover selection

## Tooltip Hold

The time the pointer must rest on one strip item before its tooltip appears:
`bar.tooltip_delay_ms`, 300ms by default, and zero means the first frame the
pointer lands. The hold restarts on every target change, so passing over stays
silent. It is unrelated to the attention settle gate, which delays Space
switches rather than tooltips.

_Avoid_: tooltip delay, hover timeout
