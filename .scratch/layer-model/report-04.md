# Ticket 04 report — maximized ring + border in the Underlay

Branch: `wxxxcxx/impl-layers-t04-ring` (base `681cf2e7`, local main)
Runtime commit: `6dca9d69` (`feat(maximize): leave a space_padding ring and draw the border in the Underlay`); this report and `evidence-04.json` are the evidence-only descendant.
Diff: `git diff --stat 681cf2e7..6dca9d69` → 13 files changed, 447 insertions(+), 58 deletions(-); with the evidence files, 14 files / 507 insertions.

## Tests (affected crates only, per dispatch)

- `cargo test -p spool-domain`: **305 passed** (base 301)
- `cargo test -p spool-platform`: lib **205 passed** (base 204), probe/bin **91 passed**
- `cargo test -p spool-daemon`: **533 passed** (base 532)
- `cargo fmt --all`: clean
- `./scripts/check`: **not run** (dispatch hard constraint). The pre-commit hook independently ran the workspace-boundary, migration-ledger, IPC-schema, doc-contract, real-machine-preflight and desktop-lock guards; all passed. Coordinator runs the full gate at merge.

## Acceptance (ticket 04)

- [x] `maximize_target_rect` table test: equal inset on four sides, primary/secondary/negative origin, narrow display, ring = 0, ring larger than the display.
- [x] Maximize target = `visible_frame` inset by the ring; parking, `frame_is_visible` and return-frame recording still use the un-inset bounds.
- [x] `maximized` routes to the Underlay (`BelowNormal(1)`); Overlay receives no maximized layer; no maximize means no maximized layer.
- [x] Border layer rect encloses the real window frame; deterministic tests assert the window cannot fully cover its layer.
- [x] Exit restores the original frame; proxy cover-first order unchanged (the existing proxy tests stay green).
- [x] Ring source recorded in `## Answer`: `space_padding`, one derivation point, no second constant.
- [x] domain / platform / daemon tests pass. `./scripts/check` deferred to the coordinator.
- [ ] 3 real-machine items remain 待人工验收 (ticket 07).

## Ring width decision

`config.space_padding.largest_inset()` — default 6pt, no new config key.

- `space_padding` is the existing `visibleFrame → Space inner area` inset; `container_padding` is the Container-Rect → window gap (ADR-0027), so folding the ring into it would create a second grid truth.
- `maximize_target_rect` insets equally on all four sides, but `LayoutPadding` is per-side. Taking the widest side keeps the maximized window out of every side's padding band; with the default it is exactly 6pt.

## Geometry examples

```text
visibleFrame 1920×1080 @ (0,0), ring 6
  window target (6, 6, 1908, 1068)
  border layer  (0, 0, 1920, 1080)   # window frame + ring
  ring width 6pt; the 1pt border sits on the layer's outer edge

visibleFrame (0,25,1000,750), ring 6
  window target (6, 31, 988, 738)
  border layer  (0, 25, 1000, 750)
```

`maximize_target_rect` clamps the inset per axis to half the dimension: a ring wider than the display yields a 0×0 rect centred on the visible frame (never negative), and a negative/NaN ring behaves like 0.

## What changed

| Item | Before | After |
| --- | --- | --- |
| `maximized.window_level` | `Floating` | `BelowNormal(1)` |
| `band_style(Maximized)` | `None` | `Some(border-only)` |
| `overlay_paint(Maximized)` | `Some` | `None` |
| Presenter | `OverlayWindow.decorations` | `UnderlayPlan` band layer |
| Layer rect | applied window frame | `visibleFrame` (window frame + ring) |
| Target frame | `visibleFrame` | `visibleFrame` inset by the ring |

`route_backdrop_surfaces` is the only routing point, so `OverlayWindow::present_decorations` stops receiving maximized without a special case. Comments in `overlay.rs`, `system_interaction.rs`, `level_dispatch.rs`, `underlay.rs`, `backdrop.rs` and `engine_host.rs` were updated so none still claims the Overlay owns the maximized border.

## Only real machine can prove

- the ring width looks acceptable and the 1pt border is clearly visible below the window;
- no double edge / width jump against the focus band or container padding;
- cover-first never shows the desktop when entering/leaving, including a proxy target;
- full-screen Space, auto-hidden menu bar and paused Stage Manager.

## Left

- Ticket 06 (idle invariants/diagnostics) and 07 (real-machine acceptance).
- `GLOSSARY.md` still describes `maximized` as drawn above the window; ADR-0038 already lists the terminology sync as a follow-up, and this ticket did not edit it.
- `./scripts/check` at merge, plus the desktop run for the three 待人工验收 items.

## w-implement steps used

1. Read the ticket, ADR-0038 §6, the model doc, `command-flow.md` and the ticket-03/05 Underlay code.
2. Sliced vertically: pure ring geometry → layout target → presentation level/routing → Underlay layer assertion → daemon end-to-end; each slice has its own deterministic test.
3. Ran only `spool-domain`, `spool-platform` and `spool-daemon` tests plus `cargo fmt --all`; did not touch the desktop or run the full gate.
4. Recorded the design answer, evidence JSON and this report; left real-machine items unchecked for ticket 07.
