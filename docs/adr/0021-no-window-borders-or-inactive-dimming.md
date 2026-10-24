# ADR 0021: Window borders and inactive dimming are removed

Status: accepted, 2026-10-24.

## Context

Spool carried two independent decoration paths: an AppKit overlay that drew a
focused-window border and an inactive-window dim cutout, and a private
WindowServer brightness call for ratio-based dimming. They duplicated focus
projection, geometry retention, configuration precedence, and native-space
surface management. The product no longer wants either decoration.

## Decision

**Spool does not draw window borders or dim inactive windows.**

- Remove the `decorations` configuration section and the legacy dim/border
  option fields, including per-window border radius.
- Remove decoration surfaces, focus-following animation, retained border
  frames, window corner-radius reads, and the native brightness call.
- Keep `src/overlay.rs` only for transient Flash messages. The Bar's own border
  and the Flash message's contrast stroke are separate UI details.
- Keep the bounded presentation hold for its remaining consumers: the layout
  slot and Bar icon. It no longer retains geometry for decoration.

## Consequences

- Existing configurations that still contain `decorations` or removed
  top-level border/dim fields fail validation rather than being silently
  reinterpreted. The last working configuration remains active on reload.
- Focus presentation is expressed only through layout state and the Bar's icon
  selection.
- The undocumented window-brightness and native-corner-radius reads are no
  longer part of Spool's platform surface.
