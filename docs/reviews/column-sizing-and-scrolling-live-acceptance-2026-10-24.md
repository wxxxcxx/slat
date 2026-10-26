# Column constraints and vertical scrolling live acceptance

> Historical note: screen-edge hotzones were removed by
> [ADR 0025](../../adr/0025-visible-sliver-parking.md). References below record
> the former behavior and evidence only; they are not current product behavior.

Date: 2026-10-24. Scope: exercise the current debug binary against the live
desktop for standard/nonstandard admission, native min/max constraints, Balanced
and Custom stack heights, vertical scrolling, focus inheritance, explicit reveal,
edge hotzones, hidden-Space edits, and native fullscreen recovery.

## Environment

- Spool `0.4.4 (LuaJIT)`, run id `3d43-1a16dfbbaf2-0`.
- One physical display, id 1, 1470 x 956 points, one user Space id 1 and one
  empty hidden user Space id 400.
- AX-backed live windows: Orca `27273`, Telegram `27467`, Chrome `27492`; all
  three reported `AXWindow` / `AXStandardWindow` [27].
- The daemon was restarted from the newly built `target/debug/spool` before this
  run. No daemon crash occurred during acceptance.

## Results

| Area | Result | Evidence |
| --- | --- | --- |
| Standard versus nonstandard admission | Pass. A temporary standard `NSWindow` entered the strip (`floating=false`, column 3). A temporary `NSPanel` reported `AXFloatingWindow`, remained tracked (`available=true`) but stayed floating with no strip column or Space attribution. | [32](evidence/column-sizing-and-scrolling-2026-10-24/32-nonstandard-live-window-list.json), [33](evidence/column-sizing-and-scrolling-2026-10-24/33-standard-live-native.json), [34](evidence/column-sizing-and-scrolling-2026-10-24/34-dialog-live-native.json), [35](evidence/column-sizing-and-scrolling-2026-10-24/35-standard-live-spool.json), [36](evidence/column-sizing-and-scrolling-2026-10-24/36-dialog-live-spool.json) |
| Native width floor | Pass. Telegram's authored width was 100pt, but the effective column and realized window width were 388pt; intent stayed absolute 100. | [14](evidence/column-sizing-and-scrolling-2026-10-24/14-width-floor-probe.json), [14 window](evidence/column-sizing-and-scrolling-2026-10-24/14-width-floor-probe-window.json) |
| Native max width and max height | Pass. A bounded probe declared a 300 x 300 minimum and 600 x 500 content maximum. A 900pt column request produced an effective 608pt outer slot and a 608pt realized frame; height stopped at the observed 540pt outer ceiling, leaving 374pt of viewport slack and `scroll_offset_y=0`. | [37](evidence/column-sizing-and-scrolling-2026-10-24/37-bounded-max-live-layout.json), [38](evidence/column-sizing-and-scrolling-2026-10-24/38-bounded-max-live-window.json) |
| Min heights exceeding equal share | Pass. Telegram/Chrome/Orca minimum outer heights measured 592/477/408pt. Balanced chose three 592pt rows, producing 1776pt content in a 914pt viewport. | [02](evidence/column-sizing-and-scrolling-2026-10-24/02-layout-stacked-balanced.json), [03](evidence/column-sizing-and-scrolling-2026-10-24/03-stacked-window-geometry.json) |
| Focused structural stack reveal | Defect found and fixed. An already-focused last item joined a stack but stayed below the viewport until another focus event. Structural reveal now scrolls the focused column; the live rerun landed at offset 862 and the focused Orca frame was y=360..952. | [04](evidence/column-sizing-and-scrolling-2026-10-24/04-layout-focused-stack-revealed.json), [05](evidence/column-sizing-and-scrolling-2026-10-24/05-focused-stack-geometry.json) |
| Balanced to Custom and back | Pass. Growing a stack item's height switched the column to `Custom`; equalize returned it to `Balanced` and restored equal 592pt rows. | [22](evidence/column-sizing-and-scrolling-2026-10-24/22-stack-custom-after-height-edit.json), [23](evidence/column-sizing-and-scrolling-2026-10-24/23-stack-balanced-after-equalize.json) |
| Modifier-wheel vertical scroll | Pass. Option-wheel moved the column offset 862 -> 129 without moving the horizontal strip. | [06](evidence/column-sizing-and-scrolling-2026-10-24/06-layout-after-wheel-up.json), [07](evidence/column-sizing-and-scrolling-2026-10-24/07-focus-after-wheel-up.json) |
| Focus inheritance | Pass in both relevant visibility cases. Scrolling up fully removed Orca, so focus moved to the next visible item Chrome. Scrolling down returned to offset 862 but Chrome remained partially visible, so focus correctly stayed on Chrome instead of jumping to Orca. | [07](evidence/column-sizing-and-scrolling-2026-10-24/07-focus-after-wheel-up.json), [08](evidence/column-sizing-and-scrolling-2026-10-24/08-layout-after-wheel-down.json), [09](evidence/column-sizing-and-scrolling-2026-10-24/09-focus-after-wheel-down.json) |
| Explicit reveal | Pass. `alt+r` moved the vertical offset 862 -> 592, exposing the focused partially-visible Chrome item fully under `Visible` mode. | [10](evidence/column-sizing-and-scrolling-2026-10-24/10-layout-after-explicit-reveal.json), [11](evidence/column-sizing-and-scrolling-2026-10-24/11-focus-after-explicit-reveal.json) |
| Right-edge hotzone | Pass. A real left click at x=1468 changed focus from Orca to the next column, Telegram, through the focused-column hotzone action. | [12](evidence/column-sizing-and-scrolling-2026-10-24/12-focus-after-right-hotzone.json) |
| Non-hotzone click pass-through | Pass. Clicking Telegram's visible body while Orca was focused changed native focus to Telegram; the app click was not swallowed by the edge adapter. | [13 settled](evidence/column-sizing-and-scrolling-2026-10-24/13b-focus-after-non-hotzone-app-click-settled.json) |
| Hidden-Space layout edit | Pass. Telegram was moved to hidden Space 400 with `--stay`; active Space remained 1. A background width edit changed intent to 500pt and the latest desired/observed frame to 500pt without activating Space 400. Telegram was then returned to Space 1 and width restored to 945pt. | [15](evidence/column-sizing-and-scrolling-2026-10-24/15-hidden-space-after-move.json), [17](evidence/column-sizing-and-scrolling-2026-10-24/17-hidden-space-layout.json), [18](evidence/column-sizing-and-scrolling-2026-10-24/18-hidden-space-after-layout-edit-active.json), [19](evidence/column-sizing-and-scrolling-2026-10-24/19-hidden-space-after-layout-edit-layout.json), [20](evidence/column-sizing-and-scrolling-2026-10-24/20-hidden-space-after-layout-edit-window.json), [21](evidence/column-sizing-and-scrolling-2026-10-24/21-telegram-restored.json) |
| WindowServer off-screen clamping | Observed. Before the structural-reveal fix, Windows requested y=947 while WindowServer reported y=920 and marked the write blocked; the retained relative layout still allowed a later scroll to expose the item. | [03](evidence/column-sizing-and-scrolling-2026-10-24/03-stacked-window-geometry.json) |
| Native fullscreen | Pass. Chrome entered native fullscreen Space 591 and, per ADR 0016, belonged to no strip while the fullscreen Space's own strip remained empty. Exiting removed Space 591 and restored Chrome to user Space 1 column 2 through ordinary admission with a confirmed frame. | [28b entered](evidence/column-sizing-and-scrolling-2026-10-24/28b-native-fullscreen-spaces-settled.json), [29b entered window](evidence/column-sizing-and-scrolling-2026-10-24/29b-native-fullscreen-window-settled.json), [30 exited](evidence/column-sizing-and-scrolling-2026-10-24/30-native-fullscreen-spaces-exited.json), [31 exited window](evidence/column-sizing-and-scrolling-2026-10-24/31-native-fullscreen-window-exited.json) |

The current run's warning log after the main interaction pass was empty
[24](evidence/column-sizing-and-scrolling-2026-10-24/24-live-warn-logs.txt).
The temporary probe applications were terminated after capture and no probe
windows remained in the subsequent window list.

## Remaining limits

- This machine exposed one physical Display. Per-display offset isolation,
  negative-origin adjacent displays, hotplug, and display resize were validated
  in the automated suite, not live. The automated tests use two differently sized
  displays and check vertical offsets before and after move, resize, detach, and
  reattach. A valid in-range offset survives detach/reattach; an invalid offset
  is clamped against the reattached viewport.
- Arbitrary user-declared clickable sliver/custom hotzones are not part of this
  acceptance slice. The four screen-edge hotzones and their standard focus routing
  are covered.
