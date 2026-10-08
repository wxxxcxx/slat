# Menu-Bar Band AC-11 — real-machine reading (2026-10-08)

Closing precondition for ticket
[08 menubar-height single source](../../../wayfinding/read-path-consistency/issues/08-menubar-height-source.md),
decision D-1=(a). The ticket's code is implemented and review-passed; the ticket
stays `open` until this reading is recorded. This document is the record: run the
probe and the checks, fill the tables, then close 08 against them.

## What the mock suite already proves, and what it cannot

Already green in the mock suite (`cargo test -p spool`, 1460 pass / 0 fail):
the composition is one function (`src/manager/band.rs::menu_band_points`), the
Bar consumes the layout band through `BarDisplay.band`, the `[18,64]` clamp is
one draw point (`BarPreferences::for_menu_height`, `src/bar/preferences.rs:117`),
and the split warn is throttled per `(display_id, band, drawn)`
(`src/bar/runtime.rs:752`).

A mock screen has no SLS reading, no Notch, and no separate menu-bar owner, so it
cannot show:

- what `SLSGetDisplayMenubarHeight` returns on a display that does **not** own
  the menu bar (AC-11's explicit question);
- whether the composed band on a notched built-in and on an external display
  lands inside `[18,64]` together;
- whether the drawn Bar edge is seamless with a top-tiled window;
- whether toggling menu-bar auto-hide recovers the band after the hot reload.

## Setup required for a valid reading

- Built-in display **with a Notch**, plus **one external display**, extended
  (not mirrored). Split-screen layouts are excluded by AC-11.
- Know which display owns the menu bar: the probe prints it (`menu_bar_owner`).
- Read-only probe is safe anytime; the daemon-side reads assume a running Spool.

## Step 1 — read every band input (probe)

```sh
clang -fobjc-arc -O0 -Wall -framework AppKit -framework CoreGraphics \
  -o /tmp/probe-menubar-band scripts/probe-menubar-band.m
/tmp/probe-menubar-band
```

For each active display it prints `top_inset` (Cocoa `frame−visibleFrame`),
`safe_top` (Notch), `sls` (`SLSGetDisplayMenubarHeight`), the composed `band`
(max of the three, as `menu_band_points` composes with no override), the `drawn`
value (`[18,64]` envelope), and `split`. Paste it under **Raw probe output**.

`display_id` is the `CGDirectDisplayID`, the same id `spool display inspect`
reports.

## Step 2 — read the daemon side (foreground, debug)

Stop the installed service first (`spool service stop`), then run in the
foreground so stderr carries the debug lines:

```sh
RUST_LOG=spool::manager=debug,spool::ecs::display=debug,spool::bar=warn \
  cargo run -- service run
```

Watch for:

- `spool::manager` — `menubar height: <n>` once per active display per poll
  (`src/manager.rs:774`). This is the SLS reading the daemon sees.
- `spool::ecs::display` — `notch on display <id>: ...` (`src/ecs/display.rs:315`).
- `spool::bar::runtime` — `menu-bar band split: layout top vs drawn band`
  with `display_id`, `band`, `drawn` when `drawn != band`. Expected: **absent**
  on both displays (a `split` in Step 1 must match it).

Hold the run for ~10 s: a split warns **once per signature**, so the same line
must not repeat. A repeating line is an AC-11 failure.

## Step 3 — the AC-11 checks

Record each as pass/fail with the evidence next to it.

| # | Check | Criterion |
| - | ----- | --------- |
| 1 | Band composition | For every display, probe `band` equals the value the daemon composes; `drawn == band` (no split) for both |
| 2 | Visual seam (Notch) | Expanded Bar's bottom edge is flush with a top-tiled window's top edge — no gap, no overlap |
| 3 | Visual seam (external) | Same flushness on the external display |
| 4 | Auto-hide toggle | Toggle menu-bar auto-hide on, then off; the band recovers each time (Bar redraws flush, layout re-tiles) and the probe's `sls`/`top_inset` for the owner are re-recorded |
| 5 | Warn stability | No `menu-bar band split` warn on either display; and none repeats across ≥10 s |
| 6 | Inspect consistency | `spool display inspect <id> --json`: with Dock hidden and padding 0, `bounds.height − usable_frame.height` equals the probe `band` |
| 7 | SLS on non-owner (explicit) | The SLS value on the display with `menu_bar_owner=no` is recorded in the table below |

Checks 2–4 are operator judgements; the probe and the daemon log supply the
numbers, they do not decide the visual result.

## Record

### Raw probe output

```
(command output goes here)
```

### Per-display band table

| display_id | menu_bar_owner | sls | top_inset | safe_top | band | drawn | split |
| ---------- | -------------- | --- | --------- | -------- | ---- | ----- | ----- |
|            |                |     |           |          |      |       |       |
|            |                |     |           |          |      |       |       |

### Auto-hide readings (AC-11)

| menu-bar auto-hide | owner sls | owner top_inset | owner safe_top | band | drawn | split |
| ------------------ | --------- | --------------- | -------------- | ---- | ----- | ----- |
| before toggle      |           |                 |                |      |       |       |
| hidden             |           |                 |                |      |       |       |
| restored           |           |                 |                |      |       |       |

### Verdicts

- [ ] 1 band composition
- [ ] 2 Notch seam
- [ ] 3 external seam
- [ ] 4 auto-hide recovery
- [ ] 5 warn stability
- [ ] 6 inspect consistency
- [ ] 7 non-owner SLS recorded

## Verdict rule

AC-11 passes when checks 1–7 all pass. Any unexpected `split`, any seam gap or
overlap outside a split-screen layout, a warn that repeats every second, an
auto-hide state the band does not recover from, or a missing non-owner SLS
reading is a failure: keep 08 `open` and record the observation.

## Rollback (D-1=(a))

If (a) proves wrong on hardware, the top-inset-only change reverts alone by
removing the lines enumerated in ticket 08 §"分离提交" (the `top_inset_observation`
field, its `Display::new` init and `set_top_inset_observation`, the `top_inset:
Some(...)` arm in `menubar_height()`, the Cocoa read closure in
`src/ecs/display.rs`, the AC-12 test, and the two doc sentences). The
channel + single-clamp-point move (`4245b5c`) stays; the (a) fold-in
(`cf762ee`) is what comes out.

## Observed on this machine (2026-10-08) — INCOMPLETE, not a valid AC-11 reading

One display only (notched built-in), so the non-owner SLS question is unprobed:

```
active displays: 1

display_id=1  name=Built-in Retina Display  menu_bar_owner=yes
  cocoa frame        = {0.0, 0.0, 1470.0, 956.0}
  cocoa visibleFrame = {0.0, 0.0, 1470.0, 922.0}
  top_inset  (frame-visible)      = 34.0 pt
  safe_top   (safeAreaInsets.top) = 32.0 pt
  sls        (menubar height)     = 33 pt  (CGError=0)
  band       (menu_band_points)   = 34.0 pt
  drawn      ([18,64] envelope)   = 34.0 pt
  split                           = no
```

Note for the real run: on the owner, SLS (33) is **below** the Cocoa top inset
(34), so the composed band tracks the Cocoa inset, not SLS. This is exactly the
(a) fold-in's reason to exist; confirm the same ordering on the external display
and record the non-owner SLS value.
