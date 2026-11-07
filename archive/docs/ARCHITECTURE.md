# Spool Architecture

This document provides a high-level overview of Spool's architecture for contributors. Spool is a macOS window manager built using the **Bevy Game Engine** and its **Entity Component System (ECS)**.

## 1. High-Level Overview

### Long-term declarative architecture

[ADR 0006](adr/0006-declarative-state-driven-window-management.md) establishes
fully state-driven declarative window management as the direction for future
design, implementation, and review. Commands, configuration, and scripts express
state transitions; derived effects reconcile the latest intent with macOS
observations. State admission and immediate platform executability are separate:
a valid retained layout should ultimately be editable on an invisible Space,
with effects applied when native conditions permit, without implicit focus or
Space switching. Deferred realization retains current desired state rather than
replaying obsolete commands.

This is an architectural target with one part since implemented. The normal
frame-commit effect no longer requires its Space to be visible: it requires the
Space to be *owned* — its strip's display connected and uniquely listing that
Space — so a retained layout change on an unseen Space is realized on that
Space's windows without activating it or moving focus. Unknown (unreadable
inventory) and detached/ambiguous ownership still refuse. A targeted geometry
edit has since joined that ownership predicate too, so admission and the writer
no longer disagree about the same window; the visible-only gates that remain on
command admission (directional and display-edge moves, native operations) are a
temporary implementation limitation. Preserve current write
protections until the rest of state admission and effects are separated. macOS
still owns observed lifecycle, topology, membership, visibility, and physical
geometry; accepted intent is distinct from confirmed native completion.

[ADR 0007](adr/0007-explicit-intent-ownership-and-realization.md) and the
[declarative state map](wayfinding/declarative-state/map.md) define the migration.
The column-width slice now stores original intent independently and accepts
background-Space width edits. Other arrangement, focus, and membership migrations
remain separate stages. See the [implementation record](wayfinding/declarative-state/implementation.md).

### Independent Native Window Identity

[ADR 0013](adr/0013-space-handover-only-native-identity.md) makes Space handover
notifications the only evidence for continuity across different native surfaces.
`ecs/handover.rs` owns intake and validation and replaces only the control handle
on the continuing entity. It never inserts that entity into another LayoutStrip;
column/stack identity, width intent, declared Space and original padding remain
owned by their existing components.

The platform pairs opposite Space membership notifications for different IDs
within 50ms on the same Space. Space-change settling and same-polarity bursts
suppress pairing. The ECS transaction additionally checks the original bound
entity/incarnation, same application, successor inventory, live ownership and
current Space. Pending evidence expires after two seconds without renewal.
A 100ms intake grace holds new same-application candidates outside layout and
WindowSpawned publication while an event may arrive. It is an admission delay,
not continuity evidence; a candidate without a valid handover follows ordinary
admission afterward. AX/audit-confirmed destruction uses the same bounded
100ms grace before final disposal, because Finder teardown can precede the pair.
The retained disposal request binds entity and incarnation, does not renew on
retries, and cannot destroy a replacement target. An established pending edge
may hold disposal only until its own fixed deadline. Late or missing events
remain a real-environment risk. A complete AX omission plus an explicit
`kAXErrorInvalidUIElement` from the retained root also confirms teardown even
if WindowServer still caches its surface; transient AX failures do not. This
feeds disposal, never successor selection.

AX chrome is private to the platform's `is_presenting()` safety check. It may
refuse geometry writes or raises through a stale control target, but cannot
rebind identities. Anchor identity matching, geometry bootstrap, and poll-based
chrome-owner rebinding have been removed. Legacy tab layout operations remain
separate from native window discovery.

Spool manages macOS windows as a **sliding strip** (inspired by Niri and PaperWM). The core design philosophy is **Data-Driven/ECS**: instead of managing windows as complex objects with internal state, we represent the "World" as a collection of simple data components (Windows, Displays, Workspaces) that are processed by systems.

The primary problem Spool solves is providing a predictable, stable, and ergonomic tiling experience on macOS. By using Bevy's ECS, we gain:

- **Declarative Logic:** layout state is rendered into a desired window frame; effects and OS observations are separate projections.
- **Change-Driven Work:** Efficient change detection and budgeted event/discovery processing.
- **Modularity:** Functionality is divided into decoupled plugins and systems.

## 2. The Bevy Bridge

Bevy is typically used for games, so Spool implements a custom bridge to interact with the macOS Window Server.

### Event Ingestion (macOS -> ECS)

1. **Platform Layer:** `src/platform/` uses `objc2` and AppKit to interface with macOS. It runs a native event loop or hooks into OS notifications.
2. **Event Channel:** macOS events (mouse moves, window creations, space changes) are sent via a thread-safe `mpsc` channel.
3. **Pump System:** The `pump_events` system (in `src/ecs/systems.rs`) reads from this channel during the `PreUpdate` phase and writes Bevy `Message`s or triggers `Observer`s.
4. **Observers:** Bevy Observers (primarily in `src/ecs/triggers.rs`, with focused domain modules) react to these events to update the ECS World (e.g., spawning new `Window` entities or updating `FocusedMarker`).

### Declarative Frame Pipeline (ECS -> macOS -> ECS)

1. **Render:** `render::render_desktop_layout` derives a Space's target desktop layout from Layout State, the retained strip offset, the viewport, and a by-value snapshot of each member's geometry. It is pure — it reads no `World` — so a whole target layout can be asserted without Bevy.
2. **Diff:** `diff::diff_desktop_layout(current, target)` compares the layout the windows currently present with the target and reports each `FrameChange`: the entity, `from`, `to`, and whether it snaps. A swipe or a deep vertical parking move snaps; everything else animates.
3. **Present:** `present::present_window_frames` drives a per-window critically damped spring (`WindowSpring`) that carries `(position, velocity)`, so a target change only swaps the target and an interrupted animation continues at its current speed instead of restarting. Gestures and cross-Space jumps snap instead of entering the spring.
4. **Commit:** `systems::commit_window_frame` is the normal-operation geometry writer. It sends only the presented frame through the `Window` abstraction, using `write::write_window_frame`. Coordinated writes are admitted by positively known ownership of the owning Space — its strip's parent display connected and uniquely listing that Space — not by that Space being the visible one, so a hidden Space's retained layout is realized on its own windows without activating the Space or moving focus. Unknown, detached, or ambiguously owned Spaces are withheld. The same ownership predicate, not visibility, now admits a targeted geometry edit too, so admission and the writer no longer disagree about the same window: `Admission::window_space` (`src/commands/admission.rs`) resolves through `NativeTopology::observe_window_space` (`src/ecs/topology.rs`), which deliberately does not require the Space to be showing, and the `Admission::space_view` it feeds checks the owning display with `attached_display_for_space`; the targeted-edit path (`src/commands/targeted.rs`) uses that pair. Callers whose actual question is visibility keep asking it — the layer-focus target check, display-edge moves, display transfers, and the follow-completion paths.
   If macOS leaves a requested size constrained, Spool still places the window
   at the final desired origin before suspending that animation. The observed
   size remains authoritative, so the frame stays diagnosably unrealized.
5. **Observe:** synchronous AX readback and external notifications update `ObservedWindowFrame`. Public queries and hit testing use this confirmed projection.
6. **Reconcile:** `reconcile::reconcile_windows` periodically compares desired and observed frames, retries boundedly, and also repairs missed lifecycle notifications from complete AX and WindowServer inventories.

The flow is intentionally one-way. An ordinary macOS readback never mutates tiled Layout State. User- or application-driven geometry is first collected as a `Geometry Gesture`; only the settled final frame becomes a single Layout State action. A floating window is the exception in policy and in ownership: it has no tiling neighbours to disturb, a settled observation is adopted immediately, and Spool retains no frame for it at all (see below) — the platform owns where it ends up.

Column width commands and script operations share `LayoutStrip` intent edits.
`ColumnId` survives reordering; `WidthIntent` distinguishes inherited configuration,
absolute slot points, and viewport ratios. Commands resolve ordinals at admission,
without activating a Space. Geometry is derived only when the owning viewport and
trusted constraints permit it; native writes independently check current
eligibility — known, unique, display-attached ownership of the owning Space,
which a hidden Space satisfies.
`Balance` copies the reference column's original width variant. Maximize stores that
variant for restoration and validates any unstack before publishing changes.
`Equalize` edits those same retained stack heights: the stack-height slice moved it
to the state-edit path, so it is no longer a pending-height mechanism.
`Windows::target_frame` overlays pending requests on the desired projection and
rejects unrepresentable frames. Resize centering uses wide intermediate arithmetic;
viewport clamping preserves representable origins and positive-size endpoints.
Snap rejects an unrepresentable strip translation instead of wrapping it.

Stack toggles plan against a cloned strip and commit only a changed, representable
layout. An ineligible toggle leaves both the strip's change tick and maximize
restore state untouched. Lua unstack also validates its proposed strip before
replacement. `LayoutStrip::stack`/`unstack` distinguish a real change from a no-op.
Column offsets are checked for the entire strip before exposing the first
projected entry: overflow emits no partial prefix and does not discard layout
membership. This is an offset guard, not proof that all global-coordinate or
command geometry arithmetic has been audited.

Layout projection pairs eligible members with their representative sizes before
packing heights. Missing or invalid geometry is omitted from the projection, not
removed from `LayoutStrip`. A native tab item uses its first eligible member and
emits only eligible siblings; stored membership/order remains intact for recovery.
Column offsets and member frames use the same solved slot width. Member frames
provide eligibility and height, never authoritative column width.

Global frame projection keeps intermediate offsets in wide integers, applies
the existing padding/sliver rules, and narrows only a representable final frame.

A Space's **Strip Offset** is the only state its surface keeps. The strip is one
surface whose width is the sum of its columns' slot widths — padding included, so
there is no separate gap to account for — and it is wider than the display
whenever the columns do not fit. The offset is how far that surface is scrolled
inside the viewport, the active display's usable area. Rendering computes every
window's position from the offset, so `render = f(layout, offset)`, and the
**Position Mode** is not a render input: the mode states the scroll range and is
the `Position(mode)` argument of a reveal request, nothing else. The offset is its own component
(`StripOffset`) on the strip entity, separate from the strip's `Position`.
`Position` is the *presented* value: it animates toward the retained offset and
carries a running gesture's displacement as an overlay. Keeping the two apart lets
a layout change during a gesture reach the retained offset instead of being lost
to a value captured before it, and it leaves one door for every writer:
`set_strip_offset`, with `set_strip_offset_clamped` as the one place a target is
clamped into the mode's range.

Unlike `Position`, the retained offset is not animated, so the comparisons that
decide whether to write it see the value a rule actually decided rather than a
mid-animation frame.

The scroll **range** is derived from the position mode. With total column extent
`W`, viewport width `V`, last column extent `w_last` and first column extent
`w_first`, the core is `(V - W, 0)` when `W >= V` and `(0, V - W)` otherwise; the flush ends
are `flush_low = w_last - W` (last column's left edge at the viewport's left) and
`flush_high = V - w_first` (first column's right edge at the viewport's right);
and the range is `(min(core_low, flush_low), max(core_high, flush_high))`.
`packed` is the core only; `center` is each end moved halfway from its core end
toward its flush end; all other modes use the full range. The min/max keeps the
two ends from inverting — a single column wider than the viewport yields
`(V - w, 0)`. So the column extents cover the viewport at every offset in the
core, the flush ends place a single column's edge at the viewport edge, and
`packed` is the strictest mode, the others relaxing its guarantee by buying the allowance.

One state, one decision, one writer. `set_strip_offset` is the only function that
writes `StripOffset`, and `set_strip_offset_clamped` is the only place the scroll
range is applied to a target. Above them sits one reveal entry,
`apply_reveal(RevealRequest)`: the caller states **which** window, **why**
(`RevealReason`: a confirmed focus, a Space arrival, a structural change, a
cross-Space follow, the `reveal` command, or an `EnsureVisibleMarker`), and **how**
the resting place is chosen (`RevealMode`: `Position(mode)` for the configured
mode, including its minimum-shortfall `visible` form, or `Anchor { screen_x }` for
a command that named where the window content's left edge belongs). No trigger,
command or structural pass computes geometry, picks a viewport, or writes an
offset itself; the reason records intent and is never read back.

A **mouse scroll** is the one movement that is not a reveal: it is an edit, so it
adds its displacement and enters the same clamped write. `Snap` and `Center` are
two anchors of the one reveal entry, not two writers — they differ in the
`screen_x` they name, and both are clamped into the configured mode's range like
any other reveal. A position-mode reveal targets the focused column's complete
slot (`slot_left` plus `extent`), so a fitting Column Tabs column reveals its
content and bar together. A left-side bar's slot begins at the bar, not at the
content beneath it; a Stack column's slot is its content. When the slot is wider
than the viewport, the existing `visible` edge-flush rule picks a reachable edge;
normal scrolling may still carry the bar out of view.
See [ADR 0047](adr/0047-focus-reveal-targets-column-extent.md).

Four triggers. Any **observed focus change** — a click, a keyboard change, a
newly focused window, a macOS notification, or Spool's own restoration — asks for
a reveal in the configured position mode, so `center`, `left` and `right` place
the window at that anchor even when it is already fully visible, and `visible`
moves it only when it is not. A focus change only moves a strip when that strip
is the active display's active, visible Space, and only when the change is a
focus intent rather than a migration a Space switch caused; see
[ADR 0036](adr/0036-active-visible-space-gates-reveal.md). A **structural change**
(a column added, removed or resized) reveals the focused window; the old
offset is not preserved — there is no **continuity** compensation — and with
nothing focused it clamps the offset into the range and does nothing else. A
**mouse scroll** writes the offset directly and stays where the gesture left it;
only a structural change or a focus change overwrites it. A **display change**
treats only the strips whose viewport actually changed as structurally changed, so
strips on untouched displays do not move.

Every reveal reads **one** viewport: the usable area of the display that owns the
strip (`ChildOf`), resolved by `scroll::strip_viewport`. The active display's
viewport is the same value for the active strip and the wrong value for every
other one, and the native topology's attached display answers the same question
twice, so neither is a second source.

Every reveal target is derived from the **published** column projection, not from
the projection that merely bounds the strip. A column whose width intent does not
resolve is published by the render as no frame at all
(`relative_positions_with_observed`), and the columns after it are placed only by
an observed-width fallback that stands in for a width nobody has declared.
`LayoutStrip::published_column_positions` therefore stops at that first withheld
column, and a reveal that cannot find its focused column there writes nothing and
leaves the strip where it is. The scroll **range** may still read the wider
anchored projection: a bound is not a target, and the fallback width keeps an
out-of-range guard close to the truth. Each placement supplies both `slot_left`
and `extent`, the complete rectangle that reveal and scroll share; `content_left`
and `content_width` remain available only to consumers that need the window
content itself, such as the bar's own rectangle. Getting this wrong is visible as
one intent animating twice — the fallback position first, the published one once
the width lands.

A target is also **stable under re-derivation**: running the same request twice
must not move the strip. The anchor modes are absolute, so they are stable by
construction; `visible` reads the offset it replaces, so a column that cannot fit
the viewport has two valid answers (press its left edge or its right edge against
the viewport). A reveal keeps an offset that already presses one of the column's
edges there, which makes the second pass find the strip where the first put it.
Without that, two passes revealing the same column in one frame each wrote a
target — the second derived from the first's new offset.

The frame a Space becomes active is not a reveal frame. Its structural change is
the handover itself, and neither input a structural pass reads has settled: the
projected focus is still the Space that was left, and the returning columns may
not have their widths yet. `scroll_strip_after_layout_change` therefore stands
down on that frame, as `reshuffle_layout_strip` and `ensure_visible_in_strip` do,
so the arrival's one reveal is the one the confirmed focus drives in
`PostUpdate`. The three passes read one predicate rather than repeating the
`is_added()` test: `scroll::strip_activation` answers waiting, arrival frame, or
settled. See [ADR 0035](adr/0035-one-reveal-one-target.md) and
[ADR 0037](adr/0037-one-reveal-request-one-target-one-writer.md).

A reveal is a native effect, so the Space it may animate is the one the user can
see: the active display's active, visible strip. `autocenter_window_on_focus`
matches that strip **by entity** (`ActiveDisplay::active_strip_entity`, the strip
carrying `ActiveWorkspaceMarker`) and requires the confirmed focus to be a member
of it. A focus change on a hidden Space — or on a visible Space of a display the
menu bar is not on — still updates state: the coordinator confirms it,
`FocusedMarker` moves, the selection memory follows. It writes no `StripOffset`
and queues no `RepositionMarker`. The entity match is the point: searching every
strip for the one that contains the window answers "which Space holds this
window" and never "is that Space on screen", which is how a hidden Space used to
scroll itself before the visible Space's final focus scrolled it back — the
`-1087 -> 4 -> -1087` twitch.

The second filter is intent, and `FocusCoordinator` already records it: the
request it most recently admitted, with its target, its kind and its outcome
(`FocusSnapshot::request`). An `Automatic` request is a migration the layout
asked for — a Space restoring its remembered focus — so its confirmation changes
state and nothing else; so does a confirmation that only lights a window while
the request it belongs to is still awaited. Everything else reveals: an
`Explicit` request naming the confirmed window, and a confirmed focus change with
no request at all. No arrival state of its own is kept: a confirmation that
landed while its Space was hidden could not reveal then, so the frame the Space
becomes the active one reveals the focus it arrived with, when an explicit
request named it. A duplicate confirmation of the already-focused window is not a
focus change and re-derives nothing. See
[ADR 0036](adr/0036-active-visible-space-gates-reveal.md).

The third filter is the pointer. A focus change a hover produced reveals nothing:
the pointer is what moved and it is already on the window, so the strip stays where
the user left it instead of scrolling under the cursor. `mouse_follows_focus` asks
the same source for its own question — a hover must not warp the pointer onto the
window it already sits on — while a click, a command and a native confirmation
still reveal and still take the pointer with them. Both questions are named
predicates on `FocusRequestSource` (`allows_reveal`, `allows_pointer_warp`), so a
third consequence is a method rather than a third flag; see
[ADR 0039](adr/0039-one-focus-source.md).

A marked window that is *not* the focus is not exposed: a column outside the
viewport is drawn as a sliver at the edge, so it is never invisible, and moving
the strip to show it would carry the focused window off the position its mode
chose. Off-screen columns on one side share that position instead of fanning
out, so they form one stack: **Tiled Stacking Order** raises them
farthest-from-focus first, which leaves the nearest one on top — the window an
edge click or a directional focus resolves to.

**The click is the one exception** ([ADR 0034](adr/0034-click-intent-owns-reveal.md)).
A mouse-down that resolves to a tracked tiled window inserts `EnsureVisibleMarker`
for that column in the same input pass as its focus request, so the shortfall is
closed immediately instead of waiting for `FocusedMarker`. The request itself is
unchanged — one focus request, no second activation — and the shortfall rule
still bounds the movement: a fully visible column moves nothing, so the position
mode keeps its anchor. This matters because focus confirmation can fail for as
long as a **sheet** is open: macOS answers `AXFocusedWindow` with the sheet, whose
accessibility element carries no window number, so the explicit request for the
window underneath exhausts its readbacks (`outcome=exhausted`, `readbacks=3`) and
no `FocusedMarker` ever appears. A click on the sheet itself is reveal intent for
the window that owns the sheet; `src/ecs/mouse.rs` attributes it with the
platform's association list (`SLSCopyAssociatedWindows`) plus the surface's owning
process, and accepts the parent only when it is the same process, tiled,
available, in the active Space, and the only candidate. A sheet still creates no
entity and enters no strip; see [WINDOW_POLICY.md](WINDOW_POLICY.md) for the
admission rules, which did not change.

The offset is retained because it is written by a scroll and must survive the
gesture; it is not a value the layout can reproduce. This is a deliberate
exception to
[ADR 0006](adr/0006-declarative-state-driven-window-management.md), not a drift
from it: that ADR separates accepted state from realization and does not require
every displayed value to be derived. See
[ADR 0017](adr/0017-the-strip-is-a-scrollable-surface.md).

Ensure-visible processing skips a no-op or invalid request without starving later
markers. Viewport-origin changes validate both the current strip origin and its
pending target before rebasing either or advancing the saved viewport; rejected
rebases remain retryable. These guards do not replace native geometry readback.

**Note:** All AppKit/Accessibility calls must happen on the **Main Thread**.
Spool uses `NonSend` platform owners and single-threaded executors for startup
and frame schedules; platform initialization rejects a non-main caller.

### Native Discovery and Callback Lifetime

`src/manager/discovery.rs` owns a resumable `WindowDiscovery` queue on the main
thread. Applications take turns probing inactive-Space AX tokens. Identity and
attribute reads are separate steps, with a 256-step/2ms per-tick budget and an
active-work allowance per application that pays for `LAP_ATTEMPTS` (currently
two) full laps of the token range: one lap is `0x7fff` probes, ~0.37s of probing
at the ~12µs per element measured on this machine. The step bound is the
authoritative one; the wall-clock ceiling is 1.5s and only catches an AX server
slower than that. These time limits are soft: one synchronous native call may
overrun them. Waiting between ticks does not consume an application's
allowance. The process-wide AX timeout is initialized through
the system-wide accessibility object, and initialization fails if setting it
fails; setting only an application object's timeout does not cover its windows.

Discovery validates the application entity, PID, process serial number, and
liveness before publication. Exit cancels pending probes. Startup retains
`Initializing` until the queue and its last spawn batch settle, so initialization
starts afterwards; the event pump keeps its short timeout during this work.
Neither AX handles nor discovered windows enter a background task pool.

A lap that associates no window is what a cold AX server looks like, so a job
whose lap ends with ids still unassociated starts another lap instead of ending.
When the last lap ends the same way, or the allowance is spent first, the
unresolved ids are named in a warning and the job is dropped; those windows stay
undiscovered until the application is seen again, and application spawn is the
only enqueue point.

Deferred admission retains its discovered token for at most three metadata
attempts within the original application allowance; definitive rejection does
not retry. Resolved windows awaiting publication retain their native handles
across unknown liveness results for up to three checks, at most once per tick.
Publication and scanning share the tick budget, and exhaustion is explicit.

WindowServer and KVO callbacks use non-reused opaque tokens to acquire owned
context leases. Teardown retires the token before unregistering, making late
delivery inert even if native removal fails. KVO's synchronous initial callback
only requests reconciliation; it never mutates the process being registered.

### The Lua Worker (optional `lua` feature)

The embedded scripting runtime is the one deliberate exception to "everything interesting happens on the main thread". A handler is arbitrary user code of unbounded duration, and `pump_events` is itself main-thread-pinned, so running handlers inline meant a slow script stalled the frame clock. `src/lua/worker.rs` runs the interpreter on a dedicated thread instead:

- **Main → worker:** `dispatch_lua_events` and `command_lua_handler` send plain event data and keybind IDs over an unbounded channel. Neither ever blocks.
- **Worker → main:** `drain_lua_outbox` non-blockingly drains queued `Action`s and flash messages onto the command bus.
- **Main-thread queue budgets:** Each effect, world-read, or store-access batch
  freezes its initial pending count and handles at most 256 requests, with a
  soft 4ms budget checked before receiving the next request. One request may
  overrun the budget, and the first pending request always makes progress.
  Unprocessed requests remain FIFO for a later pass; no request is consumed
  merely to discover that the budget has expired. World-query batches are
  consumed lazily so extraction time counts toward this budget too.
- **The query round-trip:** `spool.query*` sends a reply channel and asynchronously awaits the answer; other handlers can run meanwhile. `serve_lua_queries` answers from `QueryStateParams` in `PreUpdate` (before the pump) and again in `PostUpdate`, sharing each extraction among that pass's waiters.
- **Snapshot ownership:** Each input message owns a `DispatchBatch`. Its handlers share reads, while later batches remain independent of suspended callbacks. `DispatchWorld` installs the batch only during each future poll, so reload top-level code cannot borrow an old callback's world access. Script state is separately cached by revision.
- **Reload ownership:** Retired runtimes may finish in-flight actions, but only the installed runtime publishes handler availability. Keybind callback IDs are process-unique, so an event queued before reload cannot invoke a replacement callback. A failed reload retains the working runtime and configuration.
- **Flash duration boundary:** Lua flash durations are validated before entering the outbox; worker messages and ECS timers carry `Duration`, never unvalidated floating-point seconds.
- **Layout replay ordering:** Each recorded layout operation runs as a cached
  ECS system and flushes its observers before the next operation, including
  across handler batches. A float or retile therefore settles its markers and
  strip placement before a following stack operation reads them. Script sink
  requests use the normal retile observer's native membership and capability
  checks. Geometry requests share endpoint validation with the frame pipeline;
  an invalid request cannot overwrite an earlier valid request's markers.

`src/lua/runtime.rs` reaches the world through `DispatchWorld` rather than ECS
borrows. Only plain data crosses the worker channels; Lua values and platform
objects stay on their owning threads.

## 3. Crate & Module Map

| Directory / Module | Responsibility Statement |
| :--- | :--- |
| `src/ecs/layout.rs` | Tiling algorithms, column management, and coordinate calculations. |
| `src/ecs/window_frame.rs` | Desired/presented frame projections and animation. |
| `src/ecs/window_geometry.rs` | Debounced adoption of externally initiated move/resize gestures. |
| `src/ecs/reconcile.rs` | Lifecycle audits and bounded desired/observed convergence. |
| `src/ecs/exit_restore.rs` | Session-local launch-frame restoration and on-screen placement of live tracked windows at exit. |
| `src/ecs/systems.rs` | Bevy systems for lifecycle management, event pumping, and state syncing. |
| `src/ecs/params.rs` | High-level Bevy `SystemParam` abstractions for querying the World. |
| `src/ecs/participation.rs` | The one read of what a tracked window is participating in: tiled, floating with its sticky reason, pending on native size evidence, or excluded (parked, not visible, native fullscreen, unavailable). A read-only projection: it neither decides nor writes. |
| `src/ecs/placement.rs` | The one landing of a layout decision and the one writer of the placement fact: `apply_layout_decision` reads `Tile` / `Float` / `Defer` once for both stages of an arrival ([ADR 0042](adr/0042-one-landing-for-a-layout-decision.md)), and `apply_placement` states `Floating`, drops the window out of every strip that still holds it, and writes the retile latch together with the placement ([ADR 0041](adr/0041-placement-is-one-fact-and-one-writer.md)). |
| `src/ecs/tiling_state.rs` | The sticky tiling policy record `Tiling` — one whole `TilingState` per demoted logical item, with the strip and item identity it was demoted from — and `write_decision`, the only writer of that record; its placement half goes through `placement::apply_placement`. |
| `src/ecs/triggers.rs` | Reactive event handlers (Observers) for OS and internal events. |
| `src/ecs/native_space.rs` | Native Space topology, visibility, capability-gated commands, and post-operation reconciliation. |
| `src/ecs/workspace.rs` | Native Space/display lifecycle event handling. |
| `src/ecs/scroll.rs` | Input handling for trackpad swipe gestures, inertia, and snapping. |
| `src/ecs/focus.rs` | Focus management logic, including focus-follows-mouse and mouse-follows-focus. |
| `src/ecs/state.rs` | Read models over retained state: the public query projection built from the live world. |
| `src/ecs/display_attribution.rs` | The one pure geometric rule attributing a window frame to a display: largest screen-area overlap, smallest id on a tie, plus the sliver predicate. |
| `src/manager/` | OS-agnostic traits (`WindowApi`, `ProcessApi`) and their macOS implementations (`WindowOS`). |
| `src/platform/` | Low-level macOS FFI, event loop integration, and workspace/input hooks. |
| `src/config/` | Configuration parsing, validation, and hot-reloading logic. |
| `src/commands.rs` | The thin ordered action reader (`dispatch_actions`) plus the command helpers shared with the executors. |
| `src/commands/admission.rs` | Command Admission: the single action reader, the shared target/layout recipes, and the typed rejection vocabulary. |
| `src/commands/` | Domain executors for targeted windows, display transfer, layout edits, and column widths. |
| `src/client.rs` | The CLI query, command, and subscription adapter over the typed IPC protocol. |
| `src/client_script.rs` | Isolated, on-demand Lua client execution; injects the socket-backed `spool` module without entering the daemon runtime. |
| `src/reader.rs` | The daemon adapter: turns authenticated local IPC requests into events. |
| `crates/local_ipc` | The deep IPC module: singleton lock, Unix socket lifecycle, peer authentication, bounded framing, deadlines, replies, and subscriptions. |
| `src/overlay.rs` | Native AppKit surfaces for transient on-screen Flash messages. |
| `src/bar/` | The native AppKit Bar: one content-sized pill per display floating over the menu bar, drawn on a menu-material blur backdrop. `runtime.rs` owns the pure Bar decisions (per-display interaction state and the update/animate/collapse coordination) behind the `BarSurface` port; `appkit.rs` is the production `AppKitSurface` adapter for panels, gestures and drawing; `layout.rs` owns the Space strip and its per-Space slots, and `placement.rs` the pill rect, the notch and the sliver's geometry. |
| `src/bar/preferences.rs` | Bar preferences parsed from `spool.setup{ bar = … }`; the band's height is resolved from the display's authoritative menu-bar band, never from configuration. |
| `src/column_tabs.rs` | Pure Column Tabs geometry: the mode boundary (`resolve_column_mode`, ADR 0044) and `place_tabs_bar(content, preferences, icon_count)` — the one function that turns a column's content rectangle and final icon band into a content-sized floating bar inside any of four sides, returning the content unchanged (ADR 0053). |
| `src/ecs/tabs_bar/` | The Column Tabs bar overlay. `mod.rs` owns the decisions (which columns get a bar, their icons and active item, the click identity, each bar's rectangle from the strip's own column placement plus the configured side, each bar's own icon scroll, and the appearance values a plan carries) behind the `TabsBarSurface` port; `layout.rs` owns the orientation-aware icon band (`BarStack`: one flow axis, centered fitting origin, cell size, spacing, clamped scroll, visible cells, flow-axis→index hit test, and the visible-cell check a pointer index is reconciled against); `interaction.rs` owns the pure hover/pressed state (`BarInteraction`: pressed > hovered > active precedence, press-then-release-on-the-same-cell click rule, reconcile against a new plan or scroll); `appkit.rs` is the non-activating `NSPanel` adapter that draws, tracks the pointer and hit-tests the plans it is given. |

### Column Tabs bar presentation

A Column Tabs bar floats **inside** column content without taking layout space
([ADR 0053](adr/0053-column-tabs-bar-is-content-sized-inside-column.md)). The
strip stores only the default column mode (`ColumnModeConfig`); it stores no bar
width and no bar side, and `LayoutStrip` has no `column_extent`: a column's extent
is its content width. Column positions, the strip's total width, its horizontal
scroll bounds and every focus reveal read that one rectangle. Window frames read
the same rectangle, so a bar can neither narrow nor shorten a window, and a bar
reload reprojects no column at all.

`place_tabs_bar(content, preferences, icon_count)` derives the bar from the
column's content rectangle, the final icon count, and the configuration:
`bar_position` picks the inside edge (and therefore the icon flow axis), each
icon's clickable cell is `icon_size + 2 * icon_padding`, `bar_padding` surrounds
the icon band, and `bar_alignment` plus `bar_inset` place the plate. Nothing is
removed from column layout; the plate may cover the column's own content but
cannot change its width, height, scroll range, or reveal target.

The bar's rectangle is the column's, never a window's: it comes from the same
column placement that positions the windows (content edge plus the whole viewport
height), so a window narrowed by a native maximum or shortened by one cannot pull the
bar into the middle of its column or shorten it. The frame Render published for the
window in front is readiness evidence only — a column with no published content has
no bar.

`BarStack` is orientation-aware: a `left`/`right` bar stacks square clickable
cells down y and a `top`/`bottom` bar stacks them across x, one
`icon_size + 2 * icon_padding` cell per item with `icon_spacing` between them.
Drawing, tooltip rectangles, the pointer hit test and the hover/pressed reconcile
all read it, and the click path resolves the pointer's y for a vertical bar and
its x for a horizontal one.

Appearance is part of the plan, not of layout: the planner reads
`icon_padding`, `bar_padding`, `corner_radius`, the four RGBA colours, and
`tooltip` once per frame, so a reload that changes only a colour or padding
repaints the bars without reprojecting a column. `BarInteraction` holds only the hovered and pressed item indexes; its cell
fill follows `pressed > hovered > active`, and a click exists only when the release
lands on the pressed cell. A plan replacement or a scroll checks both indexes
against `BarStack`'s visible cells and drops any index whose cell is no longer
drawn. The `NSPanel` stays non-activating and accepts the first mouse; one
`NSTrackingArea` with `MouseMoved`, `MouseEnteredAndExited`, and `ActiveAlways`
delivers movement, entry, and exit without Spool being the active application.
Its panel also enables AppKit tooltips while the application is inactive, because
the bar deliberately never activates Spool; tooltip rectangles are rebuilt from
the visible `BarStack` cells on every plan publication
([ADR 0050](adr/0050-column-tabs-bar-appearance-and-interaction.md)).

The global input tap classifies the hit surface before interpreting a pointer
event. `find_window_at_point` returns `HitSurface::SpoolChrome` for an
interactive Spool-owned window that AppKit would hand the press to, and
`HitSurface::ForeignWindow` for another application's window. `NoTarget` means
AppKit named no window that would receive the press. Only `ForeignWindow`
enters focus, reveal, resize, or column-scroll paths; chrome's own AppKit control
reports the subsequent action, and a vertical wheel over chrome cannot fall
through to horizontal strip scrolling. A click-through helper is not treated as
interactive merely because it is on Spool's WindowServer connection
([ADR 0052](adr/0052-pointer-hit-classifies-spool-chrome.md)).

### Bar presentation

Only the **selected** (active) Space presents. The Bar's window icons follow
that Space's live focus state — `FocusCoordinator::snapshot`, taking the
activation still in flight for the Space and otherwise the confirmed focus — so
a background Space shows no icon-selected state. No remembered per-Space
selection survives; the retained history feeds only Space-activation restore and
toggle-back history. See the
[Space focus presentation specification](wayfinding/declarative-state/issues/22-space-focus-presentation.md).

The Bar is not an `NSStatusItem`: macOS reserves no horizontal space for it, so
it takes the menu bar's own rect instead — full display width, the menu bar's
height, flush with the screen top, with no inset — and deliberately covers the
system menu bar while expanded. Its content is drawn on an
`NSVisualEffectView` using the menu material, so a `behindWindow` blur sits
behind the Spaces and icons exactly as it does behind the menu bar itself. One
small handle at the display's centre hangs below that band, so the panel window
is taller than the menu bar on every display by `placement::window_overhang` —
which is the handle at rest plus the room it grows into under the pointer.

Collapse is runtime-only presentation state. `Action::ToggleBarCollapse` raises a
one-shot `BarRequests` flag that the Bar's own schedule consumes on the next
frame; the whole Bar — band, content and its glass — then slides up out of the
screen through the display's top edge over the content's shared 240ms ease-out,
leaving the handle behind (`ChromeMotion`). It moves no window: the panel keeps
its rect for its whole life, and the blur is masked to the moving chrome rather
than faded. Because the panel is taller than the band, it is interactive only
where the pointer is on the Bar's own chrome, which hands both the menu bar
underneath and the strip beside the handle back to their owners without a second
window. Hover pulses are Core Animation layers, not frame loop work: a window
manager that wakes its whole ECS at refresh rate to animate a highlight spends
~45% of a core doing it. Nothing about collapse is persisted and every Bar starts
expanded, so the collapsed state can never be restored into a session that did
not ask for it.

That coordination lives behind a seam. `Bar` in `src/bar/runtime.rs` owns each
display's interaction state and the update/animate/collapse decisions, and
depends only on plain data — a `BarSnapshot`, the adapter's resolved screen
geometry and measured metrics, and `BarPreferences` — plus the `BarSurface`
port. It never queries the environment mid-decision, and icon images never cross
the seam: `present` resolves bundle identities inside the adapter and consumes
the pure `Presentation`. Effects leave through the port's idempotent methods
(ensure/remove panel, present, set interactivity, sync toolbar, set button
highlight, show/hide drag preview); pointer and `AppKit` interactions arrive as
plain `BarInput`, and actions leave as a returned `BarOutcome` rather than an
injected `EventSender`. `appkit.rs` provides the production `AppKitSurface`
adapter, and `RecordingSurface` in `runtime.rs`'s tests is the in-memory test
adapter for the same seam, so the coordination runs with no window server. The
port is main-thread-only and deliberately does not require `Send + Sync`,
matching the `NonSend` `BarManager` resource that holds `Bar` and
`Box<dyn BarSurface>`.

## 4. Key Data Entities

### Layout Snapshots

`WindowSet` keeps each column's canonical `StackItemSet` entries: an individual
window or an existing native tab group. A vertical stack can contain either,
without flattening native groups into unrelated entries. `ColumnSet::windows()`
is a flattened read view used by Lua `columns()` and the window-bar projection;
transforms use the structured entries for swap, stack, and unstack. The snapshot
remains immutable-by-transform and contains only `Send` data for the Lua worker.

Floating snapshot entries use a complete `NativeTopology` membership scan,
including inactive Spaces. The scan's ordered view removes repeated IDs and
excludes ambiguous memberships while preserving native list order. A partial
scan cannot establish ownership: those floating entries are temporarily omitted
from `WindowSet`, without retiring their ECS entities or changing frames. No
membership scan is needed when no available tracked windows are floating.
Snapshot visibility also requires a currently observed visible native Space;
intersecting a display rectangle alone is insufficient.

Public query records and WindowSet records share their floating membership,
Space visibility, and per-window projection. Their frame field reads only
Observed geometry; a missing readback is represented as an absent frame, not
as Presented or Desired geometry. Their output shapes differ (flat versus
structured), but those facts do not. Bar may retain a tracked identity for
restoration while AX operations are unavailable; it never invents an icon for
an unresolved native surface. Lifecycle reconciliation decides whether a
retained identity still occupies a tile and icon.

A window whose departure is unresolved is a single lifecycle decision, not one
per consumer. `reconcile::resolve_presentation_holds` reuses the native intake's
100 ms window (`handover::ADMISSION_GRACE`), measured once from the first
observed departure and never renewed, and publishes whether the identity still
occupies a projection slot. The Bar and the tiling projection read that decision
instead of classifying absence on their own. Only a paired Space handover —
bound to that window's own incarnation — extends the hold; a pending intake of a
successor's ID deliberately does not. Native operations stay prohibited for the
whole hold, and a confirmed close, an expiry or a fullscreen native Space still
removes the projection as before.

Presentation identity is deliberately separate from the native handle. The Bar
keys on the full tracked entity, so a handover that only replaces a native target
cannot read as a new window: the icon stays where it is and the carried native
metadata follows the current handle.

`WorkspaceSet.active` is per-display native visibility, not the global
`ActiveWorkspaceMarker`. `DisplaySet.active` identifies the globally active
display from the same topology epoch, not a retained `ActiveDisplayMarker`.
The ECS `ActiveDisplayMarker` is reconciled from that epoch by
`reconcile_native_spaces`: AppKit posts no notification when the menu bar
display changes, and a marker pinned to the launch display withdraws the active
Space from the display owning the key window and restores that Space's
remembered focus.
`WindowSet::current()` requires a unique active display and a unique
visible Space there; retained strips do not substitute for missing observations.
Focus/view/follow predictions update these two levels separately, preserve
other displays' visible Spaces, and keep the root and record focus flags aligned.
Explicit window focus also selects the existing column member without changing
native-tab order. Predicted Space changes can invalidate visibility but cannot
establish that a hidden/minimized/offscreen window has become visible.

`LayoutPlan` transports operations with an immutable `LayoutSnapshot`: a random
daemon-session UUID and the original available tracked windows' ECS entity bits
and native incarnations. `WindowSet` transformations preserve this provenance
separately from the predicted tree. `ops()` is only an inspection view; execution
uses `plan()`, including embedded callbacks, `spool.windows`, and socket clients.
`src/ecs/layout_snapshot.rs` owns capture and identity matching. Replay checks
every named endpoint and affected native tab/column member per operation, after
preceding observers have flushed. Unrelated stale windows do not reject a valid
operation, but an ID absent at capture cannot acquire a binding later.

Native Space and focus operations cross the deferred command handoff as
`LayoutSpaceRequested`, not an unbound numeric-ID action. The native command
system revalidates session and window identities, including associated windows,
before issuing an intent; the existing move transaction then owns its captured
entity/incarnation bindings. These are freshness checks, not client authentication
or a frozen world revision.

`commands::dispatch_actions` is a thin reader: it turns checked IPC requests into
admission receipts and forwards every bus action to `commands::admission`.
`admission::execute` (the checked path) and `admission::admit` (the
fire-and-forget path) are the single readers for runtime actions, including
directional window operations, named focus, Space commands, column reorder, and
effect-only actions. They share one ordered pipeline: the lifecycle gate, the
handover gate (the one state in which nothing but `quit`/`restart` is accepted,
because the desktop is being put back the way Spool found it), the effect-only
actions, default-target resolution, then the domain executor. The shared `Admission` recipes resolve target windows,
unique strips and displays, native membership, and layout writability in one
place, and the bounded typed `Rejection` maps to the existing snake-case IPC
codes. The reader runs after the event pump and before topology refresh. Each
command flushes its deferred changes and observers before the next command is
accepted.

The one decision that ends the session is `admission::aftermath`, a pure total
function over the action: `Stop` for `Quit`, `Restart` for `Restart`, `Nothing`
otherwise. The table marks the session `Stopping` for both, so every further
action is refused while the requester still waits; whoever owns the transport
performs the effect — `conclude_from_wire` after the receipt is written for a
checked request, `conclude_in_world` as soon as `admit` returns for a
fire-and-forget one. The reader and the command systems no longer re-derive
which actions end the session.

`Action::Layout(plan)` is the one deliberate second boundary:
`layout_ops::apply_layout_plan` replays the captured plan operation by operation,
and each operation still takes its own admission path, so native focus and
movement do not return to a separate message reader behind later actions.
Snapshot identity is checked again at the native command handoff.

Window mutations select the still-pending focus request before confirmed focus;
this does not optimistically change `FocusedMarker` or public focus state. An
unavailable or hidden pending target does not redirect the mutation to the old
window. Temporary AX withdrawal retains the request and cannot redirect edits
back to the old window. Once confirmed destruction invalidates the request, confirmed focus is again
eligible. Geometry and strip-relative commands also require the target's active
Space ownership: tiled membership comes from the strip, floating membership
from a successful native read. An accepted focus request on another display
does not authorize use of the source display's viewport. Repeated floating
movement and centering read pending geometry instead of stale observed frames.

Lua callback execution remains asynchronous; its result enters the action queue
when received. This ordering does not serialize independent state-query or
subscription readers with actions, or wait for their asynchronous effects.

The predicted tree does not make deferred operations synchronous. A Space move
or view does not guarantee that later layout operations wait for native
confirmation, and backend focus may reject a target on another display.

Local IPC uses protocol version 7. Dispatch actions carry their snake-case serde
names and payloads as a JSON string inside the postcard envelope, including
nested operations; enum declaration order no longer determines action meaning.
Renaming an action or payload field remains a wire contract change. Other
messages retain their postcard encoding. Versions 2–4 are rejected rather than
interpreted as current requests; daemon and CLI/Lua clients must be upgraded
together.
This is independent of the public query-document version.

### Cross-Display Command Admission

Display selection is a shared pure policy in `commands::display_navigation`.
Explicit `nextdisplay` cycles by native `(min.x, min.y, display_id)`, matching
the Bar's spatial ordering with an identity tie-break. Vertical fallback after
local navigation is exhausted uses the requested half-plane of display centers,
prefers horizontal overlap, then ranks edge gaps and center distance. It never
wraps when no screen exists in that direction. Selection does not depend on ECS
archetype/query order and uses widened arithmetic for coordinate differences.

Window transfer and directional focus start from the focused display. Explicit
mouse navigation starts from unique native cursor ownership, using half-open
screen rectangles so a shared edge has one owner. A gap or overlapping ownership
defers the command. Mouse/focus navigation refreshes topology and validates
source/target geometry, unique visible Spaces and target strip parentage before
warping. Focus candidates must be available, visible, uniquely belong to that
Space and have positive overlap with its usable viewport. Visible width, height
and window ID resolve selection deterministically; an empty eligible set lands
at the usable viewport center without a window-focus request. All landing
midpoints are overflow-safe. A selected destination that is not ready is not
replaced with an arbitrary peer.

`ToNextDisplay` remains a frame-based command that does not require experimental
Space control. Before changing either strip or publishing geometry and focus
effects, it checks fresh source membership, unique visible native ownership,
matching display geometry, the destination strip's parent display, and checked
usable viewports. Unknown reads, fullscreen/retiring destinations, unavailable
tab siblings, native moves already in flight, and an overflowing proposed strip
reject the request without partially removing the source layout. Pending
initialization geometry also blocks transfer admission.

The destination is the Space the target display is currently showing, and that is
deliberate rather than incidental: the command means "put this window where I can
see it on that display", so a display showing no single Space answers
`space_not_visible` — not now — instead of choosing a Space the user never picked,
and a window moved to a Space that display is not showing would leave the user's
view. Targeting a hidden Space on another display is the space-id move's job, and
that path is not gated this way.

The selected native tab group moves as one layout item. Tiled width ratios and
destination heights are planned in the command and enter the shared frame
pipeline together; there is no delayed callback carrying an old width ratio or
bare window entity. Floating windows keep their size. `Stay` restores an eligible
source tiled window when one exists. A successful local directional move ends
the action instead of also crossing a display boundary in the same invocation.

Admission captures an incarnation-bound `DisplayTransferFrame` for each member
and enters the native move transaction's ownership/geometry barrier. The source
layout remains intact. The shared committer gives each request one AX attempt,
revalidating source membership, target ownership, geometry, visibility and
floating classification at write time. This request is the only display-transfer
exception to the geometry barrier. No native Space-control command is submitted.

Physical readback is staged separately from source layout geometry. Only unique
target membership for every current, available member commits the tab group
and staged geometry. Rejection, constrained writes, incomplete observations and
partial tab arrivals cannot prematurely migrate the layout or claim focus.
Timeout/identity retirement releases transaction ownership without replaying the
AX request; the membership audit retains control of the geometry barrier.

Follow and Stay completion are identity-bound and canceled by later accepted
focus commands. Follow checks current target visibility and recomputes the
pointer destination from the current usable viewport; Stay checks the captured
source neighbour's current membership. Neither requires experimental Space
control. Associations beyond recorded native tabs, gesture-specific edge warp
selection, and live macOS acceptance remain separate review scope.

### Native Move Transactions

Move admission distinguishes native membership from ECS layout placement. A
complete membership read can avoid repeating an already completed native move,
but a retained source layout still enters the existing reconciliation path.
Only a matching layout can finish immediately without a geometry barrier;
same-Space requests then preserve column order and grouping. Confirmation also
retains an already-present target layout when admission could not prove a no-op.

Whole-column transactions capture the requested column and the existing layout
of additional tracked associated members, preserving source stacks and native
tab groups. Not-yet-placed members have individual fallback slots. Confirmation
filters this captured layout using current floating classification, never
retiling a window merely because it was tiled when the request was submitted.
Hidden and minimized members likewise stay outside live strips; confirmation
updates their `PreviousTiledStrip` destination and retains the captured insertion
index. A later show restores them through the ordinary retile path. A hidden
same-Space request is a no-op only when its remembered destination also matches.
Admission rejects tracked associated members that are temporarily AX-unavailable,
instead of silently excluding their identities from the move. AX withdrawal
after submission defers commitment; timeout still retains the geometry barrier
for the membership audit to resolve after recovery.
Existing entity/incarnation, availability, complete membership, and timeout
checks still gate commitment and release of the reassignment barrier.

Follow-focus requires current native visibility on a unique owning display,
not a retained `VisibleNativeSpaceMarker`. Disabling Space control cancels
uncompleted native Space-control follows, but not ordinary frame-based display
follows, without rolling back submitted native movement. Reenabling
does not revive those follows. A newer accepted native Space move without
following cancels older pending follows only for its affected windows, including an already
confirmed same-Space request. A new follow, accepted explicit window-focus
request, or successful explicit Space selection supersedes all older pending
follows. Submitted moves still reconcile and release their barriers normally.
Ordinary display moves schedule either follow or source-restoration focus and
supersede older pending focus completions when admitted.
Rejected Space-focus submissions and unresolved or stale window endpoints do
not cancel a valid pending follow. Already-issued platform focus events
cannot be recalled by this cancellation. An observed hide or minimize cancels
the affected member's unfinished follow, even during an AX or membership wait.
Showing the window again does not revive that follow. Moving an already hidden
window updates its membership and remembered route without implicitly showing
or focusing it.

`FocusRequestKind` separates explicit interaction from automatic focus restoration.
It is derived from the request's `FocusRequestSource` rather than stored beside it
([ADR 0039](adr/0039-one-focus-source.md)), so one admitted request cannot be both
an automatic restore and an explicit intent. Space restoration, native-tab
detection, keeping the previous focus for a `dont_focus` window, and native follow
completion use the automatic path. They
must not cancel the explicit follow they may be helping to complete. Ordinary
focus observations likewise do not act as a new command or advance cancellation.

### Where an arriving window lands

A window that enters a strip — first admission, un-float, restore from
minimized/hidden, return to the layout — opens a **new column directly after the
whole column that held focus immediately before it arrived**, and appends to the
last column when nothing anchors it (ADR 0033).

`layout::enter_layout(strip, entity, placement)` takes that decision as an
explicit `EntryPlacement`: `AfterColumn(anchor)` or `LastColumn`. The layout layer
never reads the focus coordinator, so placement stays a decision of the one caller
that knows what the focus was, and an anchor that no longer resolves degrades to
the last column instead of dropping the window. The anchor names a column, not a
slot inside one: a Stack or Native Tab member anchors every member of its column,
and the anchored column keeps its members, selection and weights.

`triggers::entry_placement` resolves that anchor at the moment of insertion, in
this order: the coordinator's confirmed focus, its pending focus request, then the
projected `FocusedMarker`. The arriving window is never its own anchor. macOS
usually focuses a window it just created before Spool sees its first frame, and a
tiled window enters the Space's focus history only once it holds a strip, so a
still-arriving window has no history entry: the newest record for the Space is the
window it displaced. A window that was already the focus before it re-entered the
strip is that newest record itself, so it displaced nothing and appends. The
anchor must also be a column of *this* strip, so a floating focus, another
Space's focus, a destroyed window, and any unavailable window all append.
`Initializing`/`InitialWindowMarker` appends, so startup keeps discovery order, and
later arrivals of one non-startup batch anchor on the arrival the batch already
placed so the batch keeps the order macOS created.

What does not change: the new column starts from the default width intent (a
native-fullscreen return still takes the absolute width of the restored frame),
the arrival is focused by the existing synthesised focus event, the existing strip
reveal scrolls it into view, and structure revision, column identity, `ColumnState`
and membership behave exactly as before. Native Space handover rebuilds an
arrangement during a handover and is not an arrival.

### Layout Mutation Admission

A retained source strip does not grant permission to modify an in-flight move.
`Windows::layout_is_writable` requires an available window without either
`NativeMoveOwner` or `WindowSpaceReassignmentPending`. Local geometry/structure
commands and named script mutations check this before changing layout or
publishing resize/reposition requests. Ordered admission applies that check and
the lifecycle gates for every action and every intake: a keybinding and a checked
control request are refused together, and `Center`, `Snap` and a script plan no
longer have their own route around them. Mission Control and initialization are
not refusals: an edit accepted there is realized when the desktop allows it, and
an unrealized one aligns its authored field to what the display shows
(ADR 0011). While the exit path is putting the windows back where Spool found
them, every action but `quit`/`restart` is refused.
Focus and floating classification retain their separate admission paths;
floating classification edits Layout State but not geometry, so a move's
ownership barrier does not refuse it.

Column-wide changes check every affected member, not just the named or focused
window. Stack/unstack and maximize include the original column; stacking also
checks the destination. Reordering/dragging columns checks every column shifted
between the two endpoints. Balance rejects atomically if any affected member
is protected. Unrelated columns remain writable, and a rejected script operation
does not discard independent operations later in the same plan.

Rejected mutations are not queued for later replay with stale source geometry.
Normal admission resumes only when both transaction ownership and the geometry
barrier have cleared. Timeout alone does not bypass an unresolved membership
barrier; native confirmation or the ordinary membership audit releases it.

### Retained Space membership; floating frames are not retained

`DeclaredSpace` is the Space a tracked window is declared to belong to. It must
name a Space that exists and is a user Space, or be unknown while no valid target
is known; it never holds a target that cannot be validated. An accepted membership
edit declares it — for every member the edit moves — and a fact that invalidates a
target which was valid repairs it: the Space was destroyed or merged away, it
became native fullscreen, the window ended up somewhere else, an attempt was not
confirmed in its two-second window, or a member's identity retired. Each repair is
recorded with its reason, and a repair changes state only. While an attempt is in
flight the attempt owns realization, so a lagging observation cannot pull a just
accepted declaration back. `SpaceMoveAttempt` records the last attempt and its
outcome for diagnosis only; no layout, effect, or admission decision reads it.

**Spool holds no frame for a floating window.** The platform owns where a
floating window ends up (ADR 0015). A floating window keeps the `Floating` marker,
so it stays focusable, operable, listed in the Bar, and subject to the window
rules that place it when it is admitted — but nothing retains, derives, repairs or
presents its frame. A command writes a frame once, and because a floating window
has no layout to derive a target from, the request *is* the target
(`apply_window_frame_requests` writes `DesiredWindowFrame` for a floating window
and only for one). An external move is adopted from the observation, which writes
the window's projections directly. Spool does not clamp a floating window back
into the viewport and does not relocate it when its display disappears: a
display change is the platform's to handle. A command still bounds its own
incremental step — that is the command's semantics, not an invariant — while a
one-shot authored frame is placed exactly as stated.

### Named Window Focus

Ordinary `Action::FocusWindow` requests do not implicitly select another native
Space. Admission samples current topology and visibility. If the retained layout
names a Space, native membership in that visible Space confirms the claim with
one read. A contradicted claim falls back to the complete unique-membership
scan; an unreadable claim is refused. This shortcut deliberately accepts a
window also listed in another Space (see the Bar latency research). Windows
without a retained claim, including floating windows, use the complete scan.
A visible fullscreen Space is eligible for focus even though it is not a valid
native-move destination.

The sampler runs inside the ordered command executor, so it can observe a Space
selection issued earlier in the same batch before ECS markers catch up. It does
not wait for an asynchronous native transition: unresolved visibility still
rejects the request. A visible secondary display does not need to be the active
display; an unrelated visibility failure is acceptable, but incomplete global
Space topology cannot establish a focus destination.

`FocusSpacePolicy` keeps this distinct from bound script `focus`, which retains
its existing permission to request native Space activation through window focus.
The script endpoint still requires its original session/entity/incarnation
binding. Neither path claims that the asynchronous OS focus request succeeded.
Rejected ordinary focus does not cancel an otherwise valid pending follow, and
the shared visible-Space predicate also gates follow completion.

### Components

- **`Window`:** A wrapper around a macOS window handle (AXUIElement).
- **`Display`:** Represents a physical monitor and its bounds.
- **`LayoutStrip`:** One per native Space; manages its ordered list of `Column`s. That deque is the strip's only structural collection: each column carries its own intent (`ColumnState`) and each item carries its own height state, so no second list has to be kept in step (ADR 0028). `insert_after(anchor, entity)` is its only insertion primitive: it opens a fresh column directly after the whole column holding `anchor`, and `append` remains the last-column case. The methods that add or remove a member (`append`, `insert_at`, `insert_after`, `remove`, `append_column`, `append_strip`, `append_tab_group`, `insert_tab_group_at`, `take_windows_preserving_layout`) are implementation primitives: production code states an `ecs::membership::MembershipEdit` or a named `ecs::membership::batch` command instead (ADR 0043).
- **`NativeSpace`:** Stable session ID, per-display ordinal, and user/fullscreen kind read from macOS.
- **`LayoutPosition`:** A window's logical slot inside its `LayoutStrip`.
- **`Position` / `Bounds`:** Compatibility inputs used by the existing strip math while the layout model is progressively deepened. They are not physical truth and do not directly drive macOS writes.
- **`DesiredWindowFrame`:** The final geometry rendered from Layout State.
- **`PresentedWindowFrame`:** The current animation/effect output and sole normal commit input.
- **`ObservedWindowFrame`:** The latest geometry successfully read back from macOS.
- **`ColumnState` / `WidthIntent`:** A column's whole persisted intent — stable identity, original width, height policy, scroll offset, width constraints — owned by that `Column` and read through `LayoutStrip::column_state`, with separate intent, structure, and height revisions.
- **`WindowItem`:** One logical window item, and the single owner of its membership (`StackItemId`, backing windows), authored height weight, height intent revision, and native height constraint. Structural edits move this value instead of re-associating a parallel record.
- **`IntentTicket`:** The named edit identity one frame write is bound to: the column, the strip's structure revision, the column's width and height revisions, the logical stack item and its own revision, and the slot each dimension resolves to. `LayoutStrip::intent_ticket` (and `projected_intent_ticket` when the caller needs the height slot) is its only producer, so two same-shaped revisions are never compared by position (ADR 0030).
- **`DeclaredSpace`:** The Space a tracked window is declared to belong to, the membership last observed (retained across a round whose read was unavailable, so the Bar does not flicker), and a bounded repair history.
- **`SpaceMoveAttempt`:** The last membership attempt and how it ended. Diagnostic only.
- **`FocusedMarker`:** Identifies the currently focused window.
- **`ActiveDisplayMarker`**: The display macOS puts the menu bar on — the one showing the active Space. It is a projection of the native topology observation, owned solely by the reconciliation pass, never of focus. At most one `Display` holds it; with a known epoch exactly one does, and when the active-display read is unavailable the last known holder is retained rather than guessed at or cleared.
- **`ActiveWorkspaceMarker`**: The single strip that is the active Space's projection: the Space the active display (the one carrying `ActiveDisplayMarker`) shows. It is a projection of the topology observation, never of focus — the focus path only requests a re-read. When the observation cannot establish the active display or its visible Space, the last known holder is retained.
- **`VisibleNativeSpaceMarker`**: Marks the native Space currently visible on each display.
- **`NativeFullscreen`**: A window-level fact: macOS has taken this window into a native fullscreen Space. It has left every `LayoutStrip`; the platform owns its Space and geometry. It is never inferred from a strip's shape.
- **`FullscreenReturn`:** Marks the one admission that is a native-fullscreen exit, whose column width comes from the frame macOS restored.
- **`Floating`:** Marks a tracked window that is outside the tiling layout but remains focusable and operable. It is the placement fact, and `placement::apply_placement` is the only production writer of it ([ADR 0041](adr/0041-placement-is-one-fact-and-one-writer.md)): the writer states the marker and the strip membership together, so a floating window is never a strip member. `Tiling` present always implies `Floating` present, because the sticky policy writer delegates its placement half to the same writer. The marker is not a mode: `WindowVisibility`, `ParkedTile`, `NativeFullscreen` and `WindowUnavailable` stay independent facts about the same window.
- **`Tiling`:** The sticky tiling policy record of one demoted logical item (ADR 0031). It holds the whole `TilingState` — `FloatingTooLarge(TooLargeAxis::Height)`, `FloatingConstraintConflict`, or `FloatingFitRecovered(reason)` — plus the strip that owned the item and its stable `StackItemId`; the reason, the height-only oversized axis and the diagnostic phase are read from that one state instead of from stored copies. `tiling_state::write_decision` is its only writer, so demotion, a recovered diagnosis, and an accepted retile cannot assemble it in two places. Horizontal width overflow is not a sticky state: the item stays tiled and the column's extent is carried by the strip's horizontal scroll (ADR 0046).
- **`WindowVisibility`:** Records why a tracked window is temporarily unavailable (`Minimized` or `Hidden`) without changing whether it is tiled or floating.
- **`Participation`:** Not a component: the read-only projection `Windows::participation(entity)` builds from the components above plus `ParkedTile`, `WindowUnavailable`, `RetilePending`, and `NativeWindowSizeRange`. It is the one answer to "what is this window participating in" — tiled, floating with its sticky reason and diagnostic phase, pending on unusable native size evidence, or excluded by parking/visibility/native fullscreen/unavailability. The components stay orthogonal and remain the state. The sticky reason and phase come from the single `Tiling` record. The placement fact now has one writer (`src/ecs/placement.rs`), which also leaves the strip, so the two halves of one decision cannot disagree ([ADR 0041](adr/0041-placement-is-one-fact-and-one-writer.md)), and every structural membership change now states a named edit in `src/ecs/membership.rs` ([ADR 0043](adr/0043-membership-has-one-command-surface.md), see [One command surface for structural membership](#one-command-surface-for-structural-membership)).
- **`RepositionMarker` / `ResizeMarker`**: Command requests. For windows they are consumed into layout state; for layout strips they continue to drive strip animation.
- **`WindowFrameMotion`**: Marks a presented frame that has not converged to its desired frame.

### Resources

- **`WindowManager`:** A wrapper for the global window management state and OS bridge.
- **`WindowDiscovery`:** A main-thread-only queue for incremental inactive-Space discovery.
- **`Config`:** The current user configuration.
- **`MissionControlActive`:** A flag indicating if macOS Mission Control is visible (disabling tiling).
- **`FocusFollowsMouse`:** Tracks which window should gain focus based on mouse position.

## 5. Architectural Invariants

- **Tiled stacking:** `ecs/focus/stacking.rs` derives far-to-near column order
  from confirmed focus and retained layout, filtering operational eligibility
  without selecting a different native tab. Explicit tiled-layer raises share
  the same plan. Unchanged plans do not repeat AX raises; Mission Control,
  native fullscreen, unknown visible Space, swiping, startup, and exit defer
  automatic ordering. Floating or untracked focus never raises the tiled tier.
  AX raises remain best-effort; cross-application edge hit testing requires
  native desktop acceptance, not only a mock request-order assertion.
- **Main Thread Only:** Any interaction with `objc2`, `AppKit`, or `Accessibility` APIs **must** occur on the main thread.
- **Split ownership:** ECS is the source of truth for tiling inside a Space. macOS is the source of truth for Space topology, visibility, and window membership; private operations must be reconciled from OS state before ECS converges.
- **Single-direction geometry:** Layout State writes Desired; animation writes Presented; the macOS bridge writes Observed. No projection writes backward into an earlier layer.
- **Single normal commit input:** Normal window geometry writes consume only `PresentedWindowFrame`. Fullscreen transitions, Space reassignment, and graceful exit explicitly suspend or supersede this writer.
- **Confirmed surfaces:** Hit-testing heuristics, tab detection, and public frame queries use observed geometry when it exists.
- **Gesture coalescing:** Intermediate external move/resize notifications update observation only. Tiled Layout State changes once after the gesture quiet period, so neighbouring windows reflow once.
- **Pure Layout:** Layout math (in `layout.rs`) should remain as pure as possible, operating on coordinates and ratios rather than directly calling OS APIs.
- **Reactive Power Saving:** Systems should use Bevy's reactive scheduling to avoid CPU usage when no windows are moving or events are occurring.

## 6. Intent persistence

`src/ecs/state.rs` owns the read models over retained state (the public query
projection), and nothing else: retained layout intent is rebuilt at startup and
never persisted (ADR 0010). A restart derives it from the configured window
rules, then from current native observations, then from defaults — a rule states
how an application's windows start, macOS says where a window already is, and
what neither covers falls back to the defaults. A width dragged at runtime, an
adjusted stack share, an exact floating position and per-Space focus memory are
therefore not preserved unless a rule expresses them. There is no state file, no
candidate document and no import seam.

An edit whose realization the display never reaches is reconciled rather than
kept forever: after the readback grace period the authored field takes the value
the window actually shows, under the evidence rules of ADR 0011.

## 7. Data Flow Diagram

```mermaid
graph TD
    A[macOS Window Server] -->|Native Event| B(src/platform Layer)
    B -->|mpsc Channel| C(pump_events System)
    C -->|Bevy Event| D(Observer / Trigger)
    D -->|Action / invalidation| E[Layout State]
    E -->|Render| F[DesiredWindowFrame]
    F -->|Animate or snap| G[PresentedWindowFrame]
    G -->|commit_window_frame| A
    A -->|AX readback| O[ObservedWindowFrame]
    O -->|Query / hit testing / drift comparison| Q[Consumers]
    O -. settled external geometry .-> E
    H[CommandReader] -->|Unix Socket| C
```

## 8. Testing Strategy

1. **Pure Unit Tests:** Located in `src/tests.rs` and alongside modules. These test layout math and configuration parsing without requiring a macOS environment.
2. **ECS Integration Tests:** Use Bevy's `App` or `World` to drive systems in isolation. macOS APIs are typically mocked via the `WindowApi` and `WindowManagerApi` traits.
4. **FFI Verification:** Manual or semi-automated tests on macOS to ensure the Accessibility API calls behave as expected with native windows.
5. **Agent Support:** The `AGENTS.md` file provides project-specific guidance for AI agents to ensure contributions follow these architectural patterns.

## Declarative focus activation

`FocusCoordinator` owns an activation version independent of observation resolution
generations, bound to a window ID, entity, incarnation and Space. Unknown evidence
retains pending intent. The main-thread activation coordinator reserves one attempt
before calling the platform; native failures are reported, and later eligibility or
notifications never replenish the attempt. Accepted commands are not confirmed focus.

After submission, dedicated readbacks run at 250ms, 1s and 5s, then stop. These are
engineering defaults, not proven macOS stability timings. Yield requires two matching
fresh application/window/incarnation samples at least 250ms apart, complete identity
inventory, visible native membership, and no known Space transaction or Mission
Control transition. Superseded unresolved attempts remain possible own effects and
cannot be used as external-yield evidence. This conservative exclusion can leave a
request unconfirmed; it does not infer human input. Normal observation may still
confirm the current target after the dedicated readback budget ends.

Session inspection exposes `focus.actual` and `focus.activation` (version, target,
source, attempted, submission failure, outcome and readback budget). Both are
Spool-source selections — the native source has no counterpart and refuses them
rather than answering an empty object. Native inspection remains independent and
reports native facts. `FocusedMarker` and confirmed history remain
observation-only.

### One read path for the focused window

Window, layout and presentation code asks `Windows::focused()`; it never queries
`FocusedMarker` directly. The one exception is the accessor's own definition in
`src/ecs/params.rs`. Focus-domain code — the projection in `src/ecs/focus.rs`,
reconcile, stacking, and the coordinator itself — reads the coordinator's
confirmed entity instead: that is the truth, and reading it is not a violation.
The `FocusedMarker` triggers (`Added`, `On<Add|Remove>`) and the code that writes
the marker stay: they are the change signal.

`Windows::focused()` carries `Without<WindowUnavailable>`, and that is the one
deliberate difference from the raw marker. `project_confirmed_focus` keeps the
marker on a window the coordinator still confirms through a transient AX
failure, while a focus *reader* must not treat a surface that is gone as the
current focus. Do not delete the filter to "match" the marker.

The marker is written in `PostUpdate` (`project_confirmed_focus`), after the
layout and presentation readers that run in `Update`. So within one frame every
ECS reader observes the same value — the confirmed focus as of the end of the
previous frame — and no reader sees a torn, newer, or differently-resolved
value; a focus change made during a frame lands for every reader on the next
frame. That one-frame lag is the accepted cost of reading a component written
later in the frame. `focused()` reads with `single()`, so at most one holder may
carry the marker: `project_confirmed_focus` writes it, and a per-frame
enforcement removes and logs a stray second holder rather than letting every
reader silently read "no focus".

**Command targets read the coordinator first.** The accessor answers the
*confirmed* focus; a command that acts on "the focused window" must not. It asks
the coordinator for the pending request first, and only then the confirmed
focus. `Admission::focused_target_in` is that read — requested-or-confirmed,
gated on the target being available and visible — and `command_entity`
is the one call site commands share. `resolve_default` (the implicit window of a
targeted operation), the implicit `Equalize` arm of `layout_edit::execute`, the
layer judgement, and `column_width::execute`'s implicit column for `Balance` all
resolve their target through it. Every command that names "the focused window"
therefore agrees on one window — or refuses together — while a focus switch is
in flight: an in-flight request owns the command, and an invalid target is
refused, never redirected back to the previously confirmed window.

Two reads stay deliberately outside that rule:

- **Confirmed-only (representative/selection).** A column's representative and a
  legacy tab group's selected member answer the confirmed focus, so an
  unconfirmed request cannot advance the selection. `Column::representative` is
  fed `Windows::focused()`, and `column_width`'s reveal still reads it for the
  same reason: the column is addressed by the command target, but the member
  revealed is the confirmed one.
- **Per-Space presentation (requested-or-confirmed *in the Space*).** The Bar's
  per-Space highlight resolves a Space's live focus as
  `requested_in_space(space) ∨ confirmed_entity()`. That is the Space's own
  presentation, scoped to that Space — not a command target, and not the global
  requested-first read.

The operations below read focus and must read the *confirmed* focus
(`Windows::focused()` or the coordinator's `confirmed_entity()`), because their
question is what macOS has confirmed, not what the user asked for:

| Operation | Read | Why confirmed |
| --- | --- | --- |
| Column representative / selected Tab | `Windows::focused()` | an unconfirmed request must not advance the selection |
| `reveal_focused_window` (scroll into view) | `Windows::focused()` | presentation follows what is on screen, not an in-flight request |
| Click reveal (`EnsureVisibleMarker` from a mouse-down) | the clicked entity, no focus read | the pointer named the target; a sheet can block confirmation indefinitely ([ADR 0034](adr/0034-click-intent-owns-reveal.md)) |
| Bar per-Space highlight | `requested_in_space ∨ confirmed` | the Space's live focus, scoped per Space |
| Stacking reorder gate | `requested_in_space`, then `Windows::focused()` | z-order is held while the Space has an awaited request; the raise follows confirmed focus |
| `transfer.rs` membership gate | `confirmed_entity()` | "is the focus inside the group being transferred?", not a representative read |
| `project_confirmed_focus` | coordinator confirmed | it writes the marker from the truth the coordinator holds |

`reconcile.rs`'s frontmost-focus audit also reads requested-first
(`requested_entity().or_else(confirmed_entity())`), but it is a reconciliation
heuristic over native state, not a command target, and it is unchanged.

### One read path for window participation

Every gate that asks "does this window currently participate in the tiling view?"
reads `Windows::participation(entity)`. The projection lives in
`src/ecs/participation.rs`; it classifies one fact set once and derives each
answer by name, so adding a dimension to the question is one edit, not three.
`Windows::get_tracked` and its `TrackedWindowState` accessors are definitions
over the same value, so no caller changes.

| Retired reader | Read it replaced | Now |
| --- | --- | --- |
| `layout.rs::render_snapshot` → `render.rs::item_is_eligible` | `!Has<TilingIneligibleFloat>` per member | `Participation::tiling_eligible()`, or the shared `participation::tiling_eligible_of` when only the sticky record is observable |
| `column_tabs_presentation.rs::item_is_tabs_participant` | `visibility.is_some() \|\| floating \|\| fullscreen \|\| parked \|\| ineligible` per member | `Participation::is_tabs_participant()`; the axis-fit half stays in the Tabs runtime |
| `column_tabs_presentation.rs::command_window_is_switchable` | the same five booleans | `Participation::is_tabs_participant()` |
| `params.rs::TrackedWindowState::is_tiled` | `!Floating` | `Participation::is_tiled()` |
| `params.rs::TrackedWindowState::is_visible` | `visibility.is_none() && !parked` | `Participation::is_visible()` |

`Participation::class()` reports the coarse answer for diagnostics: `Tiled`,
`Floating { reason, diagnostic }`, `Pending { retile }`, or `Excluded(..)`. It is
reported classification, not a gate — a minimized floating window is `Excluded`
while `is_floating()` stays true, because the dimensions are orthogonal and both
answers are needed.

The semantics this read must keep:

- `Floating` is the placement fact. The sticky `Tiling` record carries the reason
  (`TooLarge(TooLargeAxis::Height)` or `ConstraintConflict`) and its phase
  inside one `TilingState`, and `Tiling` present always comes with `Floating` present
  because one writer states both. `FitRecovered` keeps the window floating until
  an explicit retile (ADR 0024), so recovery alone never makes an item a
  participant again.
- `NativeWindowSizeRange::Unknown` — and a missing record — stay `Unknown` and
  `Unrecorded` evidence from the read; neither is ever read as unbounded
  (`KnownUnbounded` is `Unbounded`, ADR 0023). An unusable answer reports
  `Pending` and changes no gate.
- First structural entry is a separate gate from retained participation. A
  window outside every strip is admitted only after a stable
  `NativeWindowSizeRange` answer (`Known`, `KnownUnbounded`, or `Undeclared`);
  a first pending answer lands outside through the placement/retile latch.
  A confirmed member that later reads `Unknown` keeps its column. Navigation
  also removes a residual first-entry member without stable evidence, so an
  emptied column cannot become a directional target.
- Parked, minimized/hidden, native-fullscreen, and unavailable windows remain
  outside Tabs participation and outside the current tiling view, while a parked
  or minimized tiled window keeps its `LayoutStrip` membership.
- Ordinary stacks, one-window columns, and Column Tabs answer exactly as before:
  `src/tests/participation.rs` pins every retired expression against the
  projection on the tiled, floating, TooLarge, ConstraintConflict, FitRecovered,
  pending-unknown, parked, minimized, hidden, native-fullscreen, and native-tab
  group fixtures.

This was the read-only first slice of the C3 refactor
(`docs/reviews/architecture-refactor-review-2026-10-26.md`). The second slice,
C3-B, moved the sticky state itself into the single `Tiling` component
(`src/ecs/tiling_state.rs`) and replaced the bidirectional
`marker_for_state`/`state_for_marker` conversion with `Tiling::sticky` plus
derived `reason_of`/`too_large_axis_of`/`diagnostic_of` reads of that one
state (ADR 0031). The next slice gave the placement fact one writer: every entry — a
command, a rule, a capability refusal, spawn defaults, a retile deferral, the
sticky policy writer — states a `PlacementDecision` and `placement::apply_placement`
writes `Floating` and the strip departure together (ADR 0041). The slice after
that gave the decision one landing as well: `placement::apply_layout_decision`
reads `Tile` / `Float` / `Defer` once for both stages of an arrival, and
`LandingStage` says only which side effects that moment allows, so the defaults
latch is written there and nowhere else (ADR 0042). The slice after that gave
structural membership one command surface: adding a window to a strip or removing
it is a named `ecs::membership::MembershipEdit` with a reason, whole-layout moves
are named `ecs::membership::batch` commands, and no other production file writes a
strip's structure (ADR 0043). This is still not "C3 done": `Floating` is not a
derived query surface, and do not read the compatibility bit as if it were the
sticky policy.

### One command surface for structural membership

"Who changed this strip's structure?" has one answer: `src/ecs/membership.rs`.
Audit A14 counted nineteen production structural-write sites and a document that
claimed two owners; the count could not be checked. The count is now checkable,
because production code does not call a strip mutator at all.

A single-window change states one edit and applies it:

| `MembershipEdit` | Meaning | Example callers |
| --- | --- | --- |
| `Enter { entity, placement }` | the window joins as a fresh column at an explicit anchor (ADR 0033); an anchor that no longer resolves appends | the arriving-window path and the retile path, both through `layout::enter_layout` |
| `Restore { entity, index }` | the window re-joins at the column slot it left | Space reassignment restoring a window that stayed tiled |
| `Leave { entity, reason }` | the window stops being a member | placement, minimize/hide, native fullscreen, Space change, despawn, retile, a carried layout that excludes it |

`reason` is a `Departure` (`Placement`, `Hidden`, `Fullscreen`, `SpaceChange`,
`Retire`, `Retile`, `Handover`). It never changes what the edit does — `apply` is
idempotent for every variant — it names the decision that owns the change, so the
call site is the audit trail. A demotion states `Departure::Placement` because it
reaches the strip through the placement writer (ADR 0041, ADR 0031); its reason is
the `Tiling` record, not a second copy at the strip.

A whole-layout move is a named command, never a loop of single-window edits,
because it carries column identity, column order and item weights:

| `membership::batch` | Meaning |
| --- | --- |
| `handover(target, carried)` | a carried layout lands in the target; any member the target already held leaves first |
| `extract(source, selected)` | split a group out of a strip, keeping stacks, native tab groups and column identity on both sides |
| `rebuild(strip, present)` | reconcile the strip to the native window list for its Space, keeping the order of the windows that stay |
| `admit_group(strip, group)` | one logical item (one window, or one native tab group) lands as one column |
| `adopt_column(strip, column)` | one carried column joins a strip being built for a Space move |

The current writer set, and the two deliberate exceptions:

- **Placement and demotion:** `placement::apply_placement` drops members through
  `membership::leave_everywhere(.., Departure::Placement)`. This single site is
  what the audit counted as eleven separate writers before ADR 0041.
- **Entry:** `layout::enter_layout` is the one anchor decision and delegates the
  structural edit to `MembershipEdit::Enter`.
- **Triggers:** Space change, the floating observer, minimize/hide, retile, and
  despawn each state one `Leave` with their own reason.
- **Space bookkeeping:** `ecs/workspace.rs` states `Leave` (fullscreen,
  Space change, placement, hidden) and uses `batch::extract` + `batch::handover`
  for a destroyed or reassigned Space.
- **Native Space moves:** `ecs/native_space.rs` builds the carried projection with
  `batch::adopt_column` / `batch::extract` / `batch::handover` and lands it with
  `batch::handover` or `batch::admit_group`.
- **Startup projection:** `ecs/systems.rs` reconciles a strip to the native window
  list with `batch::rebuild`.
- **Exception — column and item ordering.** `move_column_relative`
  (`src/commands.rs`) and `swap_items` (`src/ecs/layout_ops.rs`,
  `src/commands/layout_edit.rs`) reorder members that are already in the strip.
  They add and remove nothing, so they are not membership edits and stay with the
  command that owns the order. A transactional command may also edit a *clone* of a
  strip (`layout_edit.rs`); the clone is committed only if the whole proposal is
  valid, which is a proposal boundary, not a membership writer.
- **Exception — the Bar.** It reads strips (`Query<&LayoutStrip>`) and previews
  drags in its own window-set model. It never writes a strip and never will.

Parking is not a membership edit at all: `ParkedTile` changes a tile's target and
keeps its column (ADR 0025). `WindowVisibility` and `NativeFullscreen` state the
platform's permission, and the strip departure that follows each of them is the
named `Leave` above.

`src/tests/membership.rs` pins this: every edit variant keeps member order, column
identity, item weights and the structure revision; enter, restore and leave are
idempotent; every `Departure` is constructed by production code; parking and the
participation projection write no membership; and a source scan fails if any
production file outside `layout.rs` and `membership.rs` calls a strip mutator.

### One comparison for a Tabs raise grant

A Column Tabs raise is authorized by one `TabsRaisePermit`, issued from one
queued `TabsFocusRequest`. Both name the same four facts — the ownership marker,
the native window incarnation, the remembered selection revision, and the
presentation generation — so both answer "is this grant still current?" through
one predicate, `TabsGrant::is_current(&TabsAuthFacts) -> Result<(), TabsStale>`
(`src/ecs/column_tabs_presentation.rs`, ADR 0038).

`TabsAuthFacts` is built by a constructor that reads the two counters from their
owners (`TabsSelectionState::revision`, `TabsPresentationState::generation`), so
no call site pairs them by hand, and its evidence is one of two named levels:

- `TabsAuthEvidence::Markers { owned, incarnation }` — the strict level, used by
  the admission, submission and post-confirmation decisions, which re-read the
  `TabsOwned` marker and the native window.
- `TabsAuthEvidence::Projection { owned }` — the level the ownership projection
  pass can observe, because it runs before this frame's markers and native reads
  are written.

`TabsOwned` carries the ownership identity (`TabsOwnership`: strip, column,
item) plus the presentation generation the projection held when the marker was
written. Its fields are private: the three questions are named methods —
`ownership()`, `presentation_generation()`, and `is_projection_of(ownership,
generation)`, which is the ownership projection's "nothing to write this frame"
answer.

A stale grant is a named reason, returned in a fixed order: `OwnershipReleased`,
`OwnershipMoved { granted, current }`, `OwnershipRewritten` (markers only),
`IncarnationChanged` (markers only), `PresentationAdvanced`,
`SelectionAdvanced`. The grant's own phase is asked by the same entry —
`TabsRaiseState::register` and `consume_for_submission` take the facts, run the
comparison, then advance `Issued → Registered → Submitted`, and report
`GrantReleased` or `GrantAdvanced` — so a caller cannot check the permit and
then forget to spend it. `can_submit` is retired.

Each decision point chooses only the consequence: a silent return at admission,
`tabs_raise.clear()` where a grant can no longer act, and
`focus.requested.block("tabs_raise_stale")` before the native submission. Two
conditions stay beside the predicate because they are not grant facts: the
session gate (`mode == Enabled`, and `effects_allowed` with Mission Control and
initialization) belongs to the Tabs command context (ADR 0029), and
`order_repair_attempted` is one bounded native repair of a grant that is
otherwise current. Do not add a third level of evidence or a second field
comparison: a new dimension is one `TabsStale` variant and one check inside
`is_current`, and `focus.rs` cannot read a grant's fields at all.

### One entry for height projection membership

Which members of a column reserve projected height decides `content_height`,
which decides `max_scroll`, which decides every vertical reveal target. One
entry answers it — `LayoutPlacement::height_eligible(entity)` in
`src/ecs/params.rs` — and one implementation stands behind it,
`LayoutPlacement::height_member(entity, HeightMembership)` (ADR 0040). The
`SystemParam` already pairs the two reads the answer needs (`Windows`, whose
`target_frame` is the geometry, with `LayoutParticipants`), so no marker,
resource, or extra parameter was added.

| Membership | Membership rule | Who asks |
| --- | --- | --- |
| `Published` (= `height_eligible`) | layout participant **and** a locatable target frame | every path that derives a vertical *target*: `reveal_focused_window`, `ensure_focused_column_visible`, `scroll_strip_after_layout_change`, `reshuffle_layout_strip`, `column_scrolling_timeout`, `scroll_column_under_cursor`, `focus_after_column_scroll` |
| `Retained` (= `height_member(.., Retained)`) | participant **or** a live window row, so only a confirmed ordered-out member is excluded | `clamp_column_scroll_offsets` only |

The two memberships encode opposite jobs: **a target may only be aimed at what
is projected now; a bound must not shrink because evidence is missing.**
`Published ⊆ Retained` always, so with every fact present the two are the same
set and all four paths agree exactly on `content_height` and `max_scroll`. With
a fact missing — a member pending native Space reassignment, or a participant
with no locatable frame — a reveal aims at the narrower set while the clamp is
allowed to keep an offset the published set would zero. That zero is not
recoverable: nothing re-derives a stored per-column offset, which is why the
clamp reads the wider membership and why the detach/reattach tests require it.

Availability alone (`Windows::get(entity).is_some()`) is not membership. It
answers "does Spool track a live window here", stays true for a frozen member,
and was the wider reading that made one column report two content heights. The
presence gate at the top of `ensure_focused_column_visible` keeps using it for
exactly that meaning.

Eligibility that answers a different question stays where it is and must not be
merged into this entry: gesture height adoption
(`window_geometry::height_adoption_blocked`, `adopt_external_height`, which ask
who may donate height), readback alignment (`reconcile.rs`), Column Tabs
selection (`column_tabs_presentation::item_is_tabs_participant`), and the inspection surface
(`inspection/spool.rs`). `src/tests/height_membership.rs` pins the rule, and its
source assertion fails if any file reintroduces the old expressions.
