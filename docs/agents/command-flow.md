# Command and interaction flow

Use this as a navigation index before changing keybindings, RPC commands, swap/move semantics, pointer interaction, or interactive layout.

## Engine Loop input path

```text
SystemWindowObserver ─┐
SystemEventSources ───┤
SystemPointerInput ───┤
GlobalHotkeyManager ──┼─ async enqueue -> std::sync::mpsc::Sender<MainThreadInput>
RpcServer ────────────┤                         (facts/commands only; no engine mutation)
Snapshot worker ──────┤
Exit signals ─────────┘
                              │
                              ▼
crates/spool-daemon/src/engine_loop.rs
  scheduled on AppKit main thread at loopHz (default 60, range 1–120)
  -> drain the current input batch
  -> coalesce contiguous MouseMoved/MouseDragged to the last event-time point
  -> apply RPC/hotkey/window/system/pointer values in order
  -> append one LoopBoundary
                              │
                              ▼
crates/spool-daemon/src/engine_host.rs
  LoopBoundary:
    expire interaction state
    poll Session Window Set if due
    drain snapshot-worker value events
      ResizeRequest -> writer.place on this main thread -> ack worker
      Ready/PermissionDenied/Unavailable -> update stand-in content
    scheduler.take_for_tick() once if all Gates are open
      -> full reconcile in this same Loop
      -> presentation / interactive writes / diagnostics
  -> schedule next Loop from previous deadline + interval, without catch-up backlog
```

Important distinctions:

- Every asynchronous source only enqueues a value. AX callbacks, pointer callbacks, RPC server threads, and the snapshot worker do not mutate the Container Tree, write real windows, or run reconcile.
- The snapshot worker may read window facts and capture screenshots on its thread. A required resize is a `ResizeRequest` value processed at LoopBoundary; the real `WindowWriter::place` call and its acknowledgement happen on the Engine Loop/AppKit main thread.
- `loopHz` controls scheduling opportunities, not a guarantee that every Loop performs AX work. A full reconcile can overrun the target interval; the next Loop starts after the work completes and overdue deadlines are not replayed.
- `maxFrameMilliseconds` is a daemon-lifetime maximum. Scenario evidence must use before/after deltas and must not describe it as a per-scene maximum.

## Keybinding and RPC command flow

```text
crates/spool-config/resources/default.lua
  -> crates/spool-config/src/parse.rs
  -> crates/spool-domain/src/keybinding.rs        # action validation + typed HotkeyCommand
  -> crates/spool-daemon/src/hotkey_router.rs     # HotkeyCommand -> RPCRequest
  -> async MainThreadInput::Hotkey / MainThreadInput::Rpc
  -> Engine Loop drain
  -> crates/spool-daemon/src/lib.rs               # RPC params -> EngineCommand
  -> crates/spool-domain/src/engine.rs            # command semantics
  -> crates/spool-domain/src/tree.rs              # Container Tree mutation
  -> crates/spool-daemon/src/engine_host.rs       # apply layout / activate / raise
  -> LoopBoundary dirty check / later reconcile
```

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
  -> async MainThreadInput::Pointer(event-time point)
  -> Engine Loop drain
  -> contiguous motion coalesced before the interaction state machine
  -> engine_host/interaction.rs
  -> SplitHandleDrag / DragGesture
     # Real drag: >8pt and same-source WindowMoved
     # Stand-in drag: >8pt, no WindowMoved requirement
  -> Window Interaction Rect -> fixed 320x200pt Swap Drop Zone
  -> ContainerTree ratio or leaf swap
  -> apply_interactive_layout
  -> LayoutMemory cached WindowLimits/live frame/effect
  -> place_interactive / park_interactive on the Engine Loop/AppKit main thread
  -> stand-in present/dismiss
  -> LoopBoundary checks Dirty Mark once after the whole pointer batch
```

Important invariants:

- Pointer events carry their event-time coordinate; daemon code never rereads the current global pointer while draining a queued event.
- Pointer motion coalescing is contiguous only. `MouseDown` and `MouseUp` are control boundaries and are never merged or crossed by non-pointer inputs.
- Native mouse events remain owned by the application and macOS; Spool observes them without consuming, rewriting, or replaying them.
- Drag-to-swap eligibility does not depend on modifiers. A real-window candidate arms only after pointer movement exceeds `8pt` and the same managed source window reports `WindowMoved`; a stand-in arms from pointer distance alone.
- An armed candidate shows a non-occluding outline around the full destination Window Interaction Rect and its fixed `320x200pt` Drop Zone. The destination content outside the Drop Zone stays unobscured: do not place a full-window material or blur behind the outline. Only a release inside the Drop Zone swaps leaf-window slots; a real source released outside the Drop Zone is reconciled to its tiling slot.
- Content drag without a same-source window-move fact never arms, shows no Spool feedback, swaps nothing, and creates no drag dirty mark.
- Handle interaction never performs live AX reads, readback waits, or settled retries.
- Interactive layout still re-evaluates Normal / Centered / SnapshotProxy / IconOnly from cached constraints.
- AX geometry facts caused by Spool's settled or interactive layout writes are absorbed as Layout Geometry Echo before they can arm a drag or schedule another settled reconcile.
- A late same-source MouseMoved refreshes the target preview immediately from the gesture's latest pointer event, never from a global pointer reread.
- Application termination and Space/display changes cancel active or pending pointer gestures, hide target feedback, restore the cursor, and release their drag gates.
- If an interaction leaves an unrelated geometry fact dirty, the LoopBoundary after that pointer batch schedules the settled reconcile; sources never reconcile directly.

Minimum verification for pointer changes:

```shell
cargo test -p spool-domain -p spool-daemon
./scripts/real-machine-regression run --case RM-INPUT-001 --json
```
