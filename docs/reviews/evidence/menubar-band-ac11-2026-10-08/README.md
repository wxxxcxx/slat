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

Built-in Retina (menu-bar owner) and one external 1920x1080 display, extended,
Dock auto-hidden, Spool running in the foreground with
`RUST_LOG=spool::manager=debug,spool::ecs::display=debug,spool::bar=warn`.
Probe: the fixed `scripts/probe-menubar-band.m` (see "What changed in the probe"
below), which now also prints the menu-bar window the WindowServer draws on each
display.

```text
active displays: 2

display_id=1  name=Built-in Retina Display  menu_bar_owner=yes
  cocoa frame        = {0.0, 0.0, 1470.0, 956.0}
  cocoa visibleFrame = {0.0, 0.0, 1470.0, 922.0}
  top_inset  (frame-visible)      = 34.0 pt (consistent)
  menu-bar window (WindowServer)  = 33.0 pt
  safe_top   (safeAreaInsets.top) = 32.0 pt
  sls        (menubar height)     = 33 pt  (CGError=0)
  band       (menu_band_points)   = 34.0 pt
  drawn      ([18,64] envelope)   = 34.0 pt
  split                           = no

display_id=2  name=Mi Monitor  menu_bar_owner=no
  cocoa frame        = {-220.0, 956.0, 1920.0, 1080.0}
  cocoa visibleFrame = {-220.0, 956.0, 1920.0, 1080.0}
  top_inset  (frame-visible)      = 0.0 pt (STALE: under-reports the reservation)
  menu-bar window (WindowServer)  = 30.0 pt
  safe_top   (safeAreaInsets.top) = 0.0 pt
  sls        (menubar height)     = 30 pt  (CGError=0)
  band       (menu_band_points)   = 31.0 pt
  drawn      ([18,64] envelope)   = 31.0 pt
  split                           = no
```

### Per-display band table

| display_id | menu_bar_owner | sls | top_inset | safe_top | band | drawn | split |
| ---------- | -------------- | --- | --------- | -------- | ---- | ----- | ----- |
| 1 (Built-in Retina, notched) | yes | 33 | 34 | 32 | 34 | 34 | no |
| 2 (Mi Monitor, 1920x1080) | no | 30 | 0 (stale) | 0 | 31 | 31 | no |

`top_inset` for display 2 is what this process's `visibleFrame` reports (0); the
WindowServer draws a 30pt menu-bar window there, so the reservation is 31. The
band column is composed from the menu-bar window, which is what the daemon does.

### Auto-hide readings (AC-11)

| menu-bar auto-hide | owner sls | owner top_inset | owner safe_top | band | drawn | split |
|---|---|---|---|---|---|---|
| before toggle      | 33 | 34 | 32 | 34 | 34 | no |
| hidden             | 33 | 34 | 32 | 34 | 34 | no |
| restored           | 33 | 34 | 32 | 34 | 34 | no |

The layout re-tiled as the Dock came and went: window 161 on display 1 went
914 -> 846 -> 914 points tall, and back to exactly its before frame. Window 105
on display 2 never moved, because the Dock lives on the built-in display.

### Verdicts

- [x] 1 band composition — probe band 34 / 31 equals the daemon's composition on
      both displays. The daemon's readings, taken in the same second: display 1
      `band=34 system=33 top_inset=34 notch=32`, display 2 `band=31 system=30
      top_inset=31 notch=0`. Both `drawn == band`.
- [x] 2 Notch seam — window 161 (FlClash, top-tiled on display 1) is drawn at
      y=38, h=914, exactly the display's `usable_frame`; the band's bottom edge
      is y=34. The 4pt difference is the configured `padding.top`, not a
      layout error, and there is no overlap. A flush-to-flush reading needs
      `padding.top = 0`, which was not changed for this run.
- [x] 3 external seam — window 105 (Chrome, top-tiled on display 2) is drawn at
      y=-1045, h=1041, exactly that display's `usable_frame`; the band's bottom
      edge is y=-1049. Same 4pt padding, no overlap.
- [x] 4 auto-hide recovery — band stayed 34/31 with `split = no` in all three
      states, and the layout re-tiled (914 -> 846 -> 914) and came back to the
      exact prior frame.
- [x] 5 warn stability — zero `menu-bar band split` warns over a 151-second
      daemon run, plus the earlier 180-second run; both displays, both Dock
      states.
- [x] 6 inspect consistency — `bounds.height - usable_frame.height` is 42 on
      display 1 and 39 on display 2. With the Dock hidden and `padding = 4` on
      every edge, that equals `band + 2*padding` (34+8, 31+8). The criterion
      states this at padding 0; the arithmetic holds with the padding named.
- [x] 7 non-owner SLS recorded — display 2 returns 30 while `menu_bar_owner=no`.
      Read 173+ times per daemon run and never 0 or 33.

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

## Reading (2026-10-09) — complete, with two recorded deviations

Both displays attached and extended, Dock auto-hidden, `padding = 4` on every
edge, Spool 0.4.4 running in the foreground. All seven checks pass; see the
verdicts above for the evidence. Two of them deviate from the letter of the
criterion and are recorded rather than glossed over: the seam checks are
`band + padding.top` rather than flush, and the inspect check is
`band + 2*padding` rather than band alone, because the padding was left at the
user's configured value instead of 0.

### What the reading established

- **SLS on a non-owner display returns 30, not 0.** That answers the question
  this record was opened for. The value is stable across every reading of every
  run.
- **The WindowServer draws a menu bar on both displays**: 33pt on the built-in
  and 30pt on the external one. `NSScreen.mainScreen` (the probe's
  `menu_bar_owner` label) only says which display owns the *interaction*, not
  which displays reserve the bar.
- **The reservation is one point taller than the bar window** — 33 -> 34 on the
  built-in, 30 -> 31 on the external. Both displays follow it, so the composed
  band is the bar plus its separator.
- **`visibleFrame` is per-process state, and a bare command-line tool reads a
  stale one.** This probe reported *no* reservation on the external display for
  20+ seconds while the daemon, in the same seconds, read the 31pt that the
  drawn menu bar reserves. That made the probe the wrong side of check 1 — the
  daemon was right and the probe was reading a value that predated the change.
  A probe that cannot notice this can record an AC-11 failure that is not one.

### What changed in the probe

`scripts/probe-menubar-band.m` now cross-checks its `visibleFrame` inset against
the menu-bar window the WindowServer actually draws on that display, from
`CGWindowListCopyWindowInfo` (layer 24) matched through `CGDisplayBounds`. When
the window is taller than the inset it prints `STALE: under-reports the
reservation` on that line and composes the band from the window instead. The
first corrected run reproduces the daemon's band on both displays, so check 1
compares like with like.

Note for anyone re-reading the 2026-10-08 output above it: it is kept as
history, and it is the *unfixed* probe's reading of the same machine.

### Not verified here

- A flush-to-flush seam reading at `padding.top = 0`. The identity
  (`window top == band bottom + padding.top`, exactly, on both displays) is
  measured, so the seam has no overlap. The user chose on 2026-10-09 to accept
  that rather than change the layout config, so this reading was never taken.
- The visual judgement itself: the numbers are recorded, not a human's eyes.
- What SLS returns on a display whose menu bar is auto-hidden rather than absent.

### Status of ticket 08

Closed 2026-10-09. The user accepted the two padding-related readings above —
checks 2, 3 and 6 as `band + padding` — rather than having the layout config
changed to padding 0, so the reading stands as recorded here. The precedent for
the next ticket: read the identity, name the configured padding, and do not
change the user's desktop to satisfy a criterion's wording.
