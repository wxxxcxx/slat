# The Bar is a floating centred panel over the menu bar

Status: accepted, 2026-10-16. Implements variant F of
[bar-placement-and-interaction-model-2026-10-10](../research/bar-placement-and-interaction-model-2026-10-10.md)
(the interaction prototype's `?variant=F`), superseding the menu-bar-band
takeover (variant T) and declining the reserved-lane variants R, B and P and
the cursor capsule C.

## Context

The Bar took over the menu-bar band: exactly as wide and as tall as the menu
bar on each display. Every use of the Apple menu, an application menu, or a
status item started with folding the Bar, and the fold control was a 64pt tab
hanging over the desktop (a collar around the camera housing on notched
displays). The v1 answer — a demand-shown HUD — kept the band as the surface
and only changed when the Bar appeared, so the location complaint survived any
amount of show/hide polish.

The research doc's v2 reframes the problem as the surface, not the schedule,
and proposes five placements. Four of them (R, B, P, C) rest on Spool reserving
its own lane via `Config::edge_padding()` and shrinking the tiled viewport
around it, waybar-style. F does not reserve anything: a content-sized pill,
menu-bar height, centred over the menu bar, with Dock-style autohide (collapse
leaves a 2pt sliver; hovering the sliver brings the pill back).

## Decision

**The Bar is variant F: a content-sized pill centred over the menu bar, with
autohide on by default.**

- The pill is the unsqueezed content plus 4pt of chrome a side, at the
  authoritative menu-bar height, flush with the screen top. On notched displays
  the lanes split around the notch exactly as before, and the pill sits where
  both lanes fit without squeezing.
- Collapsing slides the whole pill up out of the screen, leaving a 2pt sliver
  of the pill's full width. The invisible catch strip spans the display's full
  top edge at exactly sliver height: slamming anywhere along the top expands,
  while only the pill-width segment is ever drawn and everything outside it
  stays transparent to clicks.
- Touching the sliver expands immediately; leaving the pill collapses again,
  but only on the true hover edge and only with `bar.auto_hide = true`. The
  toggle (`spool.action.bar.toggle_collapse`, CLI `spool bar toggle-collapse`)
  works in both directions regardless. There is no shipped default chord: the
  key is still unassigned.
- The panel keeps the `Stationary` collection behaviour the band takeover
  needed — Mission Control / Exposé must not move or scale it — and the same
  fixed-window / sliding-chrome / blur-mask presentation, with the sliver in
  the handle's old slot. `Config::edge_padding()` is untouched: a panel that
  floats over the menu bar reserves no layout land.
- `bar.handle_height` / `bar.handle_radius` are retired compatibility fields:
  their values are ignored, but their presence is accepted alongside older
  configurations. `bar.auto_hide` (default true) and `bar.corner_radius`
  (default 9, the pill's bottom corners) are the geometry surface now.

## Why F, and why not the others

- R (right rail) and B (bottom strip) keep full-time Space information, but
  each taxes every display permanently — a width or a height off the tiled
  viewport on every screen — to solve what is mostly a menu-bar conflict. The
  information they preserve (all Spaces at a glance) is what the pill already
  shows, for the price of the menu bar's centre while expanded and 2pt while
  collapsed.
- P (hairline + hover drawer) is the cheapest resident, but its 12pt rail
  still owns a screen edge forever and its details still require a hover. F's
  sliver is cheaper (2pt, top edge, no layout lane) with the same hover-to-
  detail shape, and the pill shows the full content rather than a drawer copy.
- C (cursor capsule) has zero residence and therefore zero presence: no
  persistent affordance, and a modifier the user must already know about. It
  answers a different habit (keyboard-first) and can come back as a complement;
  it was declined as the Bar, not as an idea.
- The v1 HUD was declined earlier for keeping the band as the surface. F is
  the only variant whose expanded state does not own a whole band or edge:
  menus on both sides of the pill stay usable while it is up.

## Consequences

- The menu bar's centre belongs to the Bar while expanded and to its 10pt hit
  zone while collapsed. Clicks in the zone's lower 8pt expand the Bar instead
  of reaching the menu — the Dock-autohide trade, documented in `docs/BAR.md`.
- The top residual risk is the sliver's discoverability, especially on a light
  menu bar: 2pt of glass is easy to miss. If it proves unfindable, the way out
  is a reveal aid (a first-run pulse, a stronger edge), never a return to the
  full band.
- Open items, unchanged from the handoff: the real toggle chord, whether
  collapse-on-leave wants a delay (currently immediate, edge-triggered), and
  sliver visibility on light menus.

## Addendum 2026-10-16: reveal on focus change

`bar.reveal_on_focus_change` (default true, needs `auto_hide`) brings the pill
back on every Space switch and window-focus change and puts an idle pill away
after 3 seconds. Detection diffs the focused Space and window per display past
the first sighting, so native switches no Spool command saw still reveal; the
hold refreshes on each new change and any hover, press, or toggle takes over.
Declined: revealing on a fixed timer or on pointer proximity (noise), and one
shared reveal for all displays (a switch on one screen should not flap the
other's bar). The 3-second hold is a constant, not a key — only the behaviour
has a switch.
- Behavioural tests cover pill sizing and centring, sliver geometry and hit
  containment, hover-expand and edge-triggered leave-collapse, autohide on/off,
  and the lane balance around the notch. What still needs eyes on glass: the
  pill against Mission Control / Exposé layering (same flags as before, but the
  shape is new), and the sliver under light appearance.
