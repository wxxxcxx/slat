# Command and interaction flow

Use this as a navigation index before changing keybindings, RPC commands, swap/move semantics, pointer interaction, or interactive layout.

## Keybinding and RPC command flow

```text
crates/spool-config/resources/default.lua
  -> crates/spool-config/src/parse.rs
  -> crates/spool-domain/src/keybinding.rs        # action validation + typed HotkeyCommand
  -> crates/spool-daemon/src/hotkey_router.rs     # HotkeyCommand -> RPCRequest
  -> crates/spool-daemon/src/lib.rs               # RPC params -> EngineCommand
  -> crates/spool-domain/src/engine.rs            # command semantics
  -> crates/spool-domain/src/tree.rs              # Container Tree mutation
  -> crates/spool-daemon/src/engine_host.rs       # apply layout / activate / raise
```

Important distinctions:

- `swap` swaps the focused Tiling Container subtree.
- `swapWindow` descends to the focused window leaf and swaps only two window slots.
- `spool swap ...` and RPC `swap` keep container semantics unless `scope=window` is present.
- `config show` prints the bundled default; `config effective` prints the active user configuration after parsing and defaulting.

Minimum verification for a new action or scope:

```shell
cargo test -p spool-config -p spool-domain -p spool-daemon
.build/product/spool config check
.build/product/spool config effective
```

Use the repository verification commands from `AGENTS.md` for the actual gate.

## Pointer and interactive geometry flow

```text
SystemPointerInput
  -> MainThreadInput::Pointer
  -> engine_host/interaction.rs
  -> SplitHandleDrag / DragGesture
     # Real drag: >8pt and same-source WindowMoved
     # Stand-in drag: >8pt, no WindowMoved requirement
  -> Window Interaction Rect -> fixed 320x200pt Swap Drop Zone
  -> ContainerTree ratio or leaf swap
  -> apply_interactive_layout
  -> LayoutMemory cached WindowLimits/live frame/effect
  -> place_interactive / park_interactive
  -> stand-in present/dismiss
```

Important invariants:

- Pointer events carry their event-time coordinate.
- Native mouse events remain owned by the application and macOS; Spool observes them without consuming, rewriting, or replaying them.
- Drag-to-swap eligibility does not depend on modifiers. A real-window candidate arms only after pointer movement exceeds `8pt` and the same managed source window reports `WindowMoved`; a stand-in arms from pointer distance alone.
- An armed candidate shows a non-occluding outline around the full destination Window Interaction Rect and its fixed `320x200pt` Drop Zone. The destination content outside the Drop Zone stays unobscured: do not place a full-window material or blur behind the outline. Only a release inside the Drop Zone swaps leaf-window slots; a real source released outside the Drop Zone is reconciled to its tiling slot.
- Content drag without a same-source window-move fact never arms, shows no Spool feedback, swaps nothing, and creates no drag dirty mark.
- Handle interaction never performs live AX reads, readback waits, or settled retries.
- Interactive layout still re-evaluates Normal / Centered / SnapshotProxy / IconOnly from cached constraints.
- AX geometry facts caused by the interactive writes are absorbed as Interactive Geometry Echo before they can arm a drag.
- A late same-source MouseMoved refreshes the target preview immediately from the gesture’s latest pointer event, never from a global pointer reread.
- Application termination and Space/display changes cancel active or pending pointer gestures, hide target feedback, restore the cursor, and release their drag gates.
- Unrelated geometry facts still schedule a settled reconcile.

Minimum verification for pointer changes:

```shell
cargo test -p spool-domain -p spool-daemon
./scripts/real-machine-regression run --case RM-INPUT-001 --json
```
