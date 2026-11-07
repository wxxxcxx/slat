# Spool does not own a floating window's geometry

Status: accepted, 2026-10-04. This ADR deletes the retained floating-frame
layer. It supersedes the decision recorded in ticket
[02](../wayfinding/geometry-projection/issues/02-pending-geometry-base.md) that a
script's off-viewport floating frame is clamped back on screen, and closes ticket
[06](../wayfinding/geometry-projection/issues/06-floating-frames-join-one-target-layout.md)
without implementing it.

## Context

A tracked window is either tiled — a member of its Space's strip — or floating,
carrying the `Floating` marker. Policy (which windows float, and the rules that
place a new one) is not in question here; ownership of the frame is.

Spool owned the floating frame. `FloatingGeometry` held an *authored* frame per
window, `derive_floating_frames` projected it every frame against the display
that held it, and the projection repaired an intent no current display could
hold: a frame was clamped into the usable viewport (`clamped_to_viewport`), and a
frame whose display was gone moved onto the active display keeping its offset
(`display_gone`). Edit commands, the external-gesture observer, and the
reconciliation that adopts an observed frame each *stated the intent* rather than
writing a frame, and the projection was what wrote `Position`, `Bounds`,
`DesiredWindowFrame` and `PresentedWindowFrame` for those windows.

Two facts settled the question:

1. **Nothing outside the layer read it.** Across production code the retained
   frame and its repair history had exactly one reader: the `window inspect`
   diagnostic. The Bar's floating section and the focus paths read the `Floating`
   marker and native membership, not the geometry.
2. **The frame is per session, and the platform already owns the outcome.** The
   intent was never persisted (ADR 0010), so a restart lost it either way, and
   macOS remembers and restores window positions itself. A frame that Spool
   derives, clamps and relocates is a second opinion about something the window
   server is already authoritative for.

The alternative — keep the layer and merge its output into the tiled target
pipeline — was rejected on its own evidence. The tiled target table
(`DesktopLayout`) is built, consumed and dropped inside the per-workspace loop of
`position_layout_windows`: one table per strip, because a tiled frame depends on
that Space's columns, while a floating frame is global and does not vary by
Space. Merging therefore required knowing which Space a floating window belongs
to, and that is not ECS state — it is a native membership scan the layout
pipeline does not otherwise read.

## Decision

**The platform owns a floating window's frame. Spool holds no retained geometry
for it.**

- The `Floating` marker stays: Spool still knows the window, so it can focus it,
  list it in the Bar (including on inactive Spaces), apply its window rules at
  admission, and move it on request.
- No component retains its frame, and no system derives, repairs, or presents it.
- A command writes a frame once. Because a floating window has no layout to
  derive from, the request *is* the target: the marker adapter writes
  `DesiredWindowFrame` for a floating window, and only for a floating window.
- An external move is adopted from the observation, which already wrote the
  window's `Position`, `Bounds`, `DesiredWindowFrame` and `PresentedWindowFrame`
  for floating windows without consulting the layer.
- Whatever the platform does with the window afterwards — leaving it
  half-off-screen, relocating it when a display disappears — is the platform's
  business. Spool neither clamps it back nor relocates it.
- Commands that bound their own step still do so (`floating_resize_frame`, the
  move and snap clamps): bounding an incremental request is the command's
  semantics and needs no retained state. A one-shot authored frame is not
  bounded — a script's `SetFrame` places the window where it says.

## Consequences

**Removed.** `src/ecs/floating_geometry.rs` in full, including `FloatingGeometry`,
`FloatingRepair`, `FloatingMoveRefused` and `derive_floating_frames`; the
projection's slot in the `Update` chain; and the `floating` group in
`window inspect --source spool`.

**Behaviour that changes.**

- A floating window can be left mostly or entirely off-screen. It is not pulled
  back; a display change is what moves it, and that is macOS's.
- A script's `SetFrame` places a floating window exactly where it says, including
  off-screen. This reverses the clamp ticket 02 chose, which existed because the
  deleted layer clamped.
- A refused frame write is no longer recorded as a diagnostic, so `window
  inspect` no longer answers "why did it not move" for a floating window.

**Unchanged.** Window policy and admission, focus, the Bar's floating section,
`reveal`, and every move/snap/center/maximize/resize command.

**Not a loss.** The retained frame did not survive a daemon restart, so nothing
that used to persist stops persisting.

## Alternatives

- **Merge the projection into the tiled target pipeline** (ticket 06): rejected,
  see Context. The prize was a single write implementation, which does not
  require a single table.
- **Retain a per-Space membership record for floating windows, then merge**
  (ticket 06, cut C): rejected with the layer. It would have added retained state
  whose only purpose was to serve the merge, and it kept the frame ownership that
  this ADR removes.
- **Keep the layer but stop repairing**: rejected as the worst of both — the
  intent would still be a second source of truth for the frame without buying the
  clamp it existed for.
