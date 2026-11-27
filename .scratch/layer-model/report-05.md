# Ticket 05 report — handles + input in the Underlay

Branch: `wxxxcxx/impl-layers-t05-handles` (base `eddf253a`)
HEAD: `314377ab` (4 commits: 0f226a7f impl, 638ed6fe fail-closed ordering, 109ea592 probe, 314377ab evidence)
Diff: `git diff --stat eddf253a..HEAD` → 15 files changed, 1839 insertions(+), 1061 deletions(-)

## Tests (per the speed-up note: no ./scripts/check rerun after it)
- `cargo test -p spool-platform`: lib 204 passed; probe/bin 91 passed
- `cargo test -p spool-daemon`: 532 passed
- `cargo test -p spool-domain`: 301 passed
- direct downstream: `spool-cli` 57, `spool-testkit` 2, `cargo build --workspace` OK
- `cargo fmt --all` clean
- `./scripts/check` was already run before the speed-up note and exited 0; not rerun.

## Acceptance (ticket 05)
- [x] Handles are Underlay layers; Overlay has no handle layers.
- [x] Underlay input shape = handle rects only (window-local, top-left, points); bands/outlines/maximized never join; empty with no handles.
- [x] Empty shape = pass-through; drag freeze; mouse-up recompute — deterministic tests on the pure shape model.
- [x] No Floating assumption: panel is Borderless|Nonactivating NSPanel at presentation.focus.window_level (BelowNormal(1)); unavailable capability draws no handle, installs no shape, stays click-through, writes desktop diagnostics, no second presenter.
- [x] Fake presenter sees the same placement call sequence (SharedInteraction forwards the same port methods).
- [x] test-ledger `overlayplacementtests-1` records the two moved identities.
- [x] platform / daemon / domain tests pass.
- [ ] 4 real-machine items remain 待人工验收 (ticket 07).

## Handle × placement/input
| Handle | Before: drawn | Before: input | After: drawn | After: input | Real-machine only |
| --- | --- | --- | --- | --- | --- |
| Slot Drag Handle | OverlayWindow.slot_layer (Floating) | Overlay input shape | UnderlayPanel.slot_layer (BelowNormal(1)) | Underlay input shape = handle union | visible-pixel click starts drag; covered pixel falls to covering window |
| Split Handle ×N | OverlayWindow.splits | Overlay input shape | UnderlayPanel.split_layers | same Underlay shape | same + hover cursor does not stick |
| Drag outline / target highlight | Overlay decorations | none | unchanged (Overlay) | none | — |
| Backdrop band | Underlay layer | none | unchanged | none (never in shape) | — |
| maximized border | Overlay decoration | none | unchanged (ticket 04) | none | — |

## Key decisions
- Shape freeze is screen-space: mouse-down captures engine-space rects; a panel frame change only re-expresses them locally, so handles never slide with the panel.
- Panel stays `ignoresMouseEvents` until the matching shape is installed; shape failure calls `fail_handles` (clear handles, click-through, desktop Error, bands keep drawing).
- Covered-pixel response is enforced by the existing pointer model: Split Handle arming now requires `PointerOrigin::Local` (same rule Slot Drag already had), so a click delivered to a covering window (Global) starts no gesture.
- Overlay is now mouse-transparent (`ignoresMouseEvents(true)`) and carries only transient decorations; no private shape and no capability gate there.
- New module `interaction_input.rs` (ShapeState + content view); `input_shape::ShapeModel` is pure and tested.
- `real-machine-regression` path rule for `underlay.rs` now includes `input`.

## Only real machine can prove
- visible handle pixel starts Slot Drag / Split Handle and the drag can leave the handle;
- covered handle pixels do not respond, clicks land on the covering window;
- hover cursor correct/non-sticky; handle click does not steal keyboard focus;
- SLSSetWindowEventShape really applies on a BelowNormal(1) window (not only the Floating self-check window).

## Left
- Ticket 04 (maximized ring), 06 (idle diagnostics), 07 (real-machine acceptance).
- Glossary (`Interaction Overlay`, `Input Shape`, `Split Handle`, `Slot Drag Handle`, `Backdrop Surface`, `Resident Handle Window`) still describes the old carriers; ADR-0038 already records it as a follow-up and this ticket did not edit it.
