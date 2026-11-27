# Ticket 06 report — idle invariants and diagnostics

Branch: `wxxxcxx/impl-layers-t06-invariants` (base `78a54b8f` local main)
Code commits: `960cc00f` (facts, checker, tests, probe, boundary guard) and `906661d4` (dead wording in engine_host comments); docs commits follow.
Diff vs base: `git diff --stat 78a54b8f..HEAD` → 15 files changed, 1304 insertions(+), 67 deletions(-)

No visual or interaction behaviour changed. Ticket 06 only turns the already-landed
layering into presenter facts, one pure rule checker, deterministic tests and probe
assertions.

## Tests
- `cargo test -p spool-platform`: lib **219 passed** (base 205; +7 layers, +3 underlay, +4 overlay), probe/bin **91 passed**, `standin_first_present_band` harness **PASS**
- `cargo test -p spool-daemon`: **534 passed** (base 533; +1 hidden-proxy test)
- `cargo test -p spool-domain`: **305 passed**, unchanged
- `cargo fmt --all -- --check`: clean; `cargo clippy -p spool-platform -p spool-daemon -p spool-domain --all-targets -- -D warnings`: clean
- `./scripts/check` was **not** run as a ticket gate (dispatch hard constraint: only the affected crates). The pre-commit hook ran the workspace boundary, ledger, IPC-schema, doc-contract, real-machine and hook suites and passed — after `scripts/check-workspace` was updated for the new public module.

## Acceptance (ticket 06)
- [x] **Idle Overlay: 0 visible layers, empty input shape.** `OverlayPanelFacts` (visible_layer_count / layers / input_shape_rects / ignores_mouse_events) + pure `overlay_decorations`. Tests: `overlay::no_surfaces_means_no_overlay_layers`, `overlay::resident_band_states_never_reach_the_overlay`, `overlay::drag_states_draw_an_outline_and_their_removal_leaves_none`, `overlay::the_overlay_never_installs_an_input_shape`, `layers::an_idle_space_breaks_no_rule`.
- [x] **Underlay layers = the Space's resident members; 0 layers with no members, window may stay resident.** `UnderlayPanelAttributes.layers` (key/state/rect/hidden/z) + `visible_layer_count`. Tests: `layers::the_underlay_band_set_must_match_the_engine_members`, `underlay::an_idle_space_draws_no_layer_and_installs_no_shape`, `underlay::the_band_layer_set_is_exactly_the_surface_set`.
- [x] **`maximized` border exists only in maximize mode.** `underlay::the_maximized_border_disappears_when_the_mode_ends` (same `replace` pass drops it; an empty pass leaves none).
- [x] **Hidden proxy nowhere in `presented_*` / `stand_in_at` / click routing / Space reconciliation; resident count separate.** `ProxyFacts` / `ProxyInventory` (`resident` vs `shown`, per-proxy state + window number) via `StandInPresenter::proxy_inventory` and `EngineStandIns::proxy_inventory`. Test: `standin_host::a_hidden_proxy_is_resident_but_present_nowhere_else`.
- [x] **Probe three-layer assertions run on a real machine; stale window-shape wording gone.** New `interaction::verify_idle_layer_contract` (production `SystemInteraction`, empty pass, one resident panel, zero visible layers, empty shape, mouse-transparent); idle Underlay assertion after cancellation; `assert_proxy_inventory` at production/dismissed/recreated. Old "Slot Drag Handle is an overlay layer", "overlay panel contract", "per-surface" wording rewritten to Underlay panel / Floating Overlay. Execution on a live desktop stays 待人工验收 under ticket 07.
- [ ] **Ledger synced; `./scripts/check` passes.** No test was deleted, merged or renamed, so `.scratch/rust-core-rewrite/test-ledger.toml` is unchanged by design; `./scripts/check` is left to the merge gate per dispatch.
- [x] **No new high-frequency logging; naming consistent with `desktop`/`engine`.** Only on-demand presenter facts read by the probe; no new runtime diagnostic events.

## Real-machine item
- [ ] 待人工验收：run the updated probe on a live desktop and confirm no residual visible layer at rest and no swallowed click. Deterministic tests cannot prove this.

## Three invariants from `model.md` — machine-assertable?
1. **"No gesture/animation ⇒ zero window above normal windows; Overlay board zero visible layers; a resident board must be visually and hit-testably equivalent to absent."**
   - Layers/shape/mouse flag: **yes, deterministic** (`OverlayPanelFacts` + `layer_violations`), and the overlay's creation flag is structurally guarded.
   - "Zero windows above normal" as a WindowServer fact: **real machine only** (`assert_no_probe_overlay`'s WindowsServer hit test is the live evidence).
2. **"Boards contain only CALayers, no child NSWindows."** Structurally enforced by code shape: `OverlayWindow`/`UnderlayPanel` own one `NSPanel` and a `CALayer` root; members are layers. There is a source guard for the geometry funnel, but **no positive test enumerating "this panel's subviews/sublayers are never windows"**. It is assertable via the layer tree on a real machine (or a main-thread AppKit test); noted as a gap, not closed here.
3. **"Underlay may be covered by normal and floating windows."** Deterministic tests prove the panel level is `BelowNormal(1)` and that the shape excludes bands; whether a covering window actually receives the click is **real machine only** (ticket 05's items).

## Key decisions
- One pure checker (`layers::layer_violations`) is the single statement of the invariants; deterministic tests feed synthetic facts and the probe feeds live ones, so the two cannot drift.
- Facts are read on demand (probe/presenter), not logged; nothing new runs on the engine loop.
- `ProxyInventory` lives on `StandInPresenter` with a defaulted empty value, so fakes and presenters without proxies need no change; `ManagedStandIns` forwards it.

## Left / follow-ups
- `./scripts/check` and the workspace-wide suite at merge.
- Ticket 07 real-machine acceptance (includes this ticket's live-probe item).
- Invariant 2's "no child NSWindow" has no positive deterministic assertion; a main-thread layer-tree test would be the next step if the owner wants it covered mechanically.
- `engine_host.rs` still said "resident overlay" for the handle board in two comments; corrected to the Underlay panel in `906661d4`.
- `GLOSSARY.md` still describes the old carriers (already recorded in ADR-0038 as a follow-up; not touched here).
