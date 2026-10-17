# ADR 0020: Bar hides in overviews via Transient, not Stationary

- Status: accepted (2026-10-17)
- Supersedes: ADR 0018's `Stationary` call (only that bullet; the rest stands)

## Context

The F pill kept `Stationary` from the band-takeover era so Mission Control /
Exposé could not move or scale it. With the floating pill that choice reads as
a bug: the Bar stays pinned over the menu-bar band while Mission Control owns
it. Hiding it through event detection was considered, but the Dock AX
notification chain (`AXExposeShow*`) has never been observed firing in the log,
so detection is a dependency we cannot verify.

## Decision

Swap `Stationary` for `Transient` in `bar_collection_behavior`
(`src/bar/appkit.rs`). Apple's collection-behavior guide defines them as
mutually exclusive: `Transient` floats in Spaces and hides in Exposé, and it is
the default for any window above `NSNormalWindowLevel` — the panel sits two
levels above the main menu, so this follows the level default instead of
overriding it. `CanJoinAllSpaces`, `FullScreenAuxiliary` and `IgnoresCycle`
are unchanged. The per-frame `set_overview_hidden` path stays as a redundant,
agreeing fallback. Findings: `docs/research/bar-transient-vs-stationary-2026-10-17.md`.

## Consequences

- Mission Control, App Exposé and Show Desktop take the Bar away and bring it
  back on exit, with no code running. The Bar cannot be clicked while an
  overview is up — that is the intent, stated plainly.
- Normal operation is untouched: level, clicks, non-activating focus, Space
  membership and fullscreen behavior are all orthogonal to the Exposé group.
- The Dock AX overview-detection chain is no longer load-bearing for the Bar;
  its other consumers (layout/focus/reconcile) are a separate issue.
