# Command and interaction flow

Use this as a navigation index before changing keybindings, RPC commands, swap/move semantics, pointer interaction, or interactive layout.

## CLI layers and exit codes

`slat-cli` parses every invocation with one clap v4 derive tree in `crates/slat-cli/src/cli.rs`; `pub fn run(args: &[String]) -> i32` is still the only public facade (`crates/slat/src/main.rs` truncates the code with `as u8`). The tree has three layers:

- native commands work without a daemon by default: `run`, `status [--windows] [--json]`, `rescue [--standalone]`, `config <path|check|effective|reset|show>`, `rules list`, `help`/`--help`/`-h`, `version`/`--version`/`-v`;
- `slat action <command>` is every daemon interaction: `focus`, `swap`, `tree`, `space`, `display`, `floating`, `move`, `resize`, `layout`, `reconcile`, `toggleFloating`, `fullscreen enter|exit|toggle`, `close-window`, `quit-app`, `rules explain|undo`, `rpc`;
- `slat daemon <quit|toggle>` is daemon lifecycle and control.

Old top-level spellings (`slat focus`, `slat quit`, `slat rpc`, ...) are unknown commands and exit `1`; there are no aliases.

| outcome | exit code |
| --- | --- |
| help or version at any depth (`slat action space move next --follow --help`) | `0` |
| successful command | `0` |
| usage error: missing argument, extra argument, invalid value, unknown or old-style command | `1` |
| `action`/`daemon` command with no daemon listening | `1` |

clap would exit `2` on a usage error. `run()` maps `ErrorKind::DisplayHelp` and `ErrorKind::DisplayVersion` to stdout + `0`, and every other clap error to stderr + `1`, so the process never exits `2`.

Every `action` and `daemon` command goes through the one shell `rpc_helpers::call_daemon`. On a transport failure it prints exactly one diagnostic on stderr and returns `1`:

```text
❌ Could not reach the Slat daemon at <socket>. Start it with `slat run`.
```

Help and version never open the socket:

```text
slat --help | -h | help
  -> clap DisplayHelp: the top-level help on stdout, exit 0
slat action space move next --follow --help
  -> the deepest parsed layer prints its own help on stdout, exit 0
slat --version | -v | version
  -> the single version line on stdout, exit 0
```

The socket is `SLAT_SOCKET_PATH` when set and `/tmp/slat.sock` otherwise. `rescue` is the one dual-mode exception: it treats only an unreachable daemon as a reason to fall back to a local standalone rescue (see [Rescue command](#rescue-command)); `Timeout`, `Protocol` and `PermissionDenied` still exit `1` without falling back.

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
crates/slat-daemon/src/engine_loop.rs
  scheduled on AppKit main thread at loopHz (default 60, range 1–120)
  -> drain the current input batch
  -> coalesce contiguous MouseMoved/MouseDragged to the last event-time point
  -> apply RPC/hotkey/window/system/pointer values in order
  -> append one LoopBoundary
                              │
                              ▼
crates/slat-daemon/src/engine_host.rs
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

- Every asynchronous source only enqueues a value. AX callbacks, pointer callbacks, RPC server threads, and the snapshot worker do not mutate Window Chain/Slot Profile, write real windows, or run reconcile.
- The snapshot worker may read window facts and capture screenshots on its thread. A required resize is a `ResizeRequest` value processed at LoopBoundary; the real `WindowWriter::place` call and its acknowledgement happen on the Engine Loop/AppKit main thread.
- A `ResizeRequest` for a window a Split Handle drag follows is deferred (answered `Deferred`, no real-window write) from the press until the release or cancel, including while the pointer holds still. The drag's suppression is a separate owner from the layout-transition set, so a loop boundary that clears the transition set does not lift it; a `Ready` landing during the pause re-presents the cover at the dragged frame, never at its pre-drag rect (`.scratch/split-handle-polish/spec.md` §2.3).
- The same holds for the window a Slot Drag lifts: its `ResizeRequest` is deferred and every layout pass is deferred from the MouseDown that parks it until the release or cancel lands it, so nothing writes the parked real window or pulls the lifted cover off the followed frame (`.scratch/window-drag-redesign/spec.md` §2.2).
- `loopHz` controls scheduling opportunities, not a guarantee that every Loop performs AX work. A full reconcile can overrun the target interval; the next Loop starts after the work completes and overdue deadlines are not replayed.
- `maxFrameMilliseconds` is a daemon-lifetime maximum. Scenario evidence must use before/after deltas and must not describe it as a per-scene maximum.

## Keybinding and RPC command flow

```text
crates/slat-config/resources/default.toml
  -> crates/slat-config/src/parse.rs
  -> crates/slat-platform-api/src/legacy/keybinding.rs        # action validation + typed HotkeyCommand
  -> crates/slat-daemon/src/hotkey_router/       # HotkeyCommand -> internal RPCRequest
  -> async MainThreadInput::Hotkey / MainThreadInput::Rpc
  -> Engine Loop drain
  -> crates/slat-daemon/src/lib.rs               # internal directionalHotkey request
  -> crates/slat-platform-api/src/legacy/engine.rs            # command semantics
  -> crates/slat-platform-api/src/legacy/chain.rs             # Window Chain / Slot Profile mutation
  -> crates/slat-platform-api/src/legacy/tree.rs              # temporary Spine Tree projection
  -> crates/slat-daemon/src/engine_host.rs       # Focus Domain dispatch / apply layout / activate / raise
  -> LoopBoundary dirty check / later reconcile
```

- Focus Owner stores a tiled `WindowID`; the current slot's one-window leaf is the concrete tiling container until chain item container extensions exist.
- Directional focus walks only the current Window Chain. A Floating Layer focus makes directional and prev/next focus a no-op; `first`/`last` explicitly enter the chain's endpoints.
- `alt+g` toggles focus between the tiling and floating layers, while `alt+f` toggles the focused window's layer membership.
- The default `alt+shift+h/j/k/l` bindings still use the `swap` action. Their internal `layout` request uses `operation=directionalHotkey`; daemon parsing classifies it, then `EngineHost` dispatch reads the current Focus Owner to swap tiling content or submit one configured-step Floating Move. Each repeated `KeyDown` is an independent command with no acceleration or accumulated step.
- `alt+f` updates Focus Owner as part of the layer toggle, so the next directional chord immediately dispatches in the destination domain.
- `alt+0` / `alt+equal` / `alt+minus` are `layoutRatioCycle` / `layoutRatioGrow` / `layoutRatioShrink`. They resolve the focused tiled window's innermost Split (`min(chain_index, len - 2)`), treat the configured values as the focused window's own share, invert them for a second-child (last) focus, and write through `EngineCommand::AdjustLayoutRatio` → the same Slot Profile apply/persist path as `layout profile set`. Floating focus, no focus, and a one-window chain are diagnosed no-ops. The `Layout` RPC operations are `ratioCycle`, `ratioGrow`, and `ratioShrink`.
- `slat action layout insert <window-id> <slot>` and `alt+shift+Home/End` move an existing chain entry via the same `EngineCommand::Insert` path; unknown windows and out-of-range slots are rejected before mutation.
- Legacy `slat action swap ...` and RPC `swap` retain explicit ContainerID compatibility. `slat action layout swap` and `operation=swap` remain the explicit Window Chain command and do not inherit hotkey Focus Domain dispatch; a floating focus therefore keeps the existing swap no-op.
- `slat config show` prints the bundled default; `slat config effective` prints the active user configuration after parsing and defaulting.
- Space lifecycle actions route through the same hotkey and RPC path: `ctrl+alt+n` / `createSpace`, `ctrl+alt+backspace` / `destroySpace` (default current desktop Space), `ctrl+alt+[` / `ctrl+alt+]` / `moveSpace` (`direction=prev|next`), matching CLI `slat action space create`, `destroy [current|space-id|index:<n>]`, and `reorder <prev|next|index>`. These RPCs use the 30s main-thread timeout and are rejected while Stage Manager pauses the engine, the same admission policy as `switchSpace` / `moveContainerToSpace`. Lifecycle outcomes are `created|destroyed|moved|noChange|refused|notFound|outOfRange|unsupported|failed`; see `.scratch/space-lifecycle/spec.md` §4.

### Floating Move command path

```text
alt+shift+h/j/k/l while Focus Owner is floating
  -> hotkey_router operation=directionalHotkey
  -> EngineHost::execute_directional_hotkey
  -> configured floatingMoveStep -> signed dx/dy

slat action floating move --dx N --dy M
  -> RPCMethod::FloatingMove with params { dx, dy }
  -> EngineHost::move_floating_by
  -> current Floating Focus + live frame + owning display visibleFrame
  -> FloatingGeometry::clamped_move_target
  -> WindowWriter::place once (origin-only)
  -> bounded geometry settle readback for the actual applied/clamped/refused outcome
  -> Write Settlement Confirmer -> Desired State Ledger for the target window
```

Both numeric parameters are required and must be finite; `0/0` is a no-op. Invalid parameters are rejected before any window read or write. No floating focus returns `noFloatingFocus`; an immovable window or rejected write returns `refused`; unreadable display/frame facts or an unowned frame return `failed`. A frame that fits stays wholly inside the owning display's `visibleFrame`; an oversized frame keeps at least a 40pt titlebar region visible. The command never mutates Window Chain, Slot Profile, Focus Owner, Floating Layer order, or MRU order.

`Floating Move` is an explicit one-shot geometry command, not an interactive pointer frame. It retains the existing bounded settle readback so the returned geometry outcome reflects what the platform actually applied; the ordering and pointer-latency rules above still forbid readback inside pointer-interactive paths.

### Display move command path

```text
ctrl+alt+shift+h/j/k/l
  -> hotkey_router operation=moveContainerToDisplay
  -> EngineHost::move_focused_container_to_display

slat action display move <direction|display-id> [--follow]
  -> RPCMethod::MoveContainerToDisplay
  -> EngineHost reads the current Focus Domain before any target or frame facts
  -> Tiling: resolve adjacent/current target display Space and move the focused tiled container
  -> Fullscreen target Space: return targetSpaceFullscreen before any write
  -> Floating: return requiresTilingContainer with no window, Space, or follow writes
```

`moveContainerToDisplay` is tiling-only for both directional and exact-DisplayID selectors. A Floating Focus returns `requiresTilingContainer`; it must not reuse `unsupported`, `noFocusedContainer`, or a silent no-op, and must leave Space membership, frame, Focus Owner, Window Chain, Slot Profile, Floating Layer, and follow state unchanged. Tiling display moves retain membership readback, follow, activation, and restore behavior. Floating cross-Space moves through `alt+shift+[` / `alt+shift+]` remain a separate `moveContainerToSpace` path.

The destination is the target display's *currently shown* Space (§4.1), and that Space's layout uses the target display's `visibleFrame` (§4.3). A display showing a native fullscreen Space (`SpaceType::FullscreenApp`) refuses the move with `targetSpaceFullscreen` and writes nothing (§6.3, Q11); ticket 07 reuses that outcome name for the fullscreen-and-multi-display case. A tiled container lands immediately after the target Space's Current Focused Container, or at the chain tail when that Space has no focus (§4.2). An unconfirmed membership readback returns `failed` with the engine tree unchanged; a confirmed move whose `--follow` activation fails returns `movedFollowFailed` and leaves the window in the target Space (§4.4, Q7).

### Maximize command path

```text
alt+enter (default maximize binding)
  -> EngineCommand::Maximize
  -> live focused standard window (tiled or floating; a stand-in target is
     revealed first, and a size-limited target is centered in the padded
     single-window target area)
  -> park every other managed tiled/floating window of the Space offscreen
     without stand-ins; sheets, dialogs, and open/save panels stay visible
  -> maximized target matches the single-window tiling rect exactly:
     visibleFrame inset by space_padding per side, then container_padding
  -> Underlay maximized band hugs that target in the padding ring and draws the
     prominent border and soft glow (tokens in slat-platform-api::legacy::presentation)

press again / target closes or hides / another managed window is activated
  -> exit Maximize and restore the target plus parked windows in their original
     window_chain order
```

Maximize is a per-window transient mode, not a Space-level Monocle command. While it is
active, tiled navigation, swap, insert, and ratio edits are no-ops. The maximized Underlay
band is click-through and enters/exits with the mode; its border and glow tokens come from
`BackdropPresentationSpec::maximized`.

### Native fullscreen command path

```text
alt+shift+enter (default toggleFullscreen binding)
  -> hotkey_router request_for_binding -> RPCMethod::ToggleFullscreen

slat action fullscreen enter|exit|toggle
  -> RPCMethod::EnterFullscreen | ExitFullscreen | ToggleFullscreen
  -> rpc_admission: MAIN_THREAD_RPC_TIMEOUT (3s), admitted while Stage Manager
     pauses tiling and while floating geometry settles
  -> EngineHost::execute(EngineCommand::EnterFullscreen | ExitFullscreen | ToggleFullscreen)
  -> live focused window (any window, not just the tiling tree)
  -> EngineCommandResult::Fullscreen { outcome }
  -> {"outcome": "entered" | "exited" | "alreadyFullscreen" |
      "notFullscreen" | "noFocusedWindow" | "unsupported"}
```

Native fullscreen is a system window action, not a layout command: the three RPC methods are intentionally absent from `rpc_blocked_while_paused`, and `hotkey_should_consume` keeps the fullscreen chords whenever `live_focused_window_id()` returns a live window, including a fullscreen Space, floating or unmanaged window, tiling off, and Stage Manager pause. A missing live focus returns `noFocusedWindow` and lets the chord pass through.

### Close window and quit application command paths

```text
alt+w (default closeWindow binding)          alt+q (default quitApp binding)
  -> RPCMethod::CloseWindow                    -> RPCMethod::QuitApp

slat action close-window                    slat action quit-app
  -> RPCMethod::CloseWindow                    -> RPCMethod::QuitApp
  -> rpc_admission: 3s timeout, admitted while Stage Manager pauses tiling
     and while floating geometry settles; absent from rpc_blocked_while_paused
  -> EngineHost::execute(CloseWindow)          -> EngineHost::execute(QuitApp)
  -> live focused window, no managed check     -> NSWorkspace frontmost application
  -> parked/stand-in target revealed first     -> Finder / daemon pid / bundle id containing slat -> protected
  -> writer.close (AXCloseButton)              -> NSRunningApplication.terminate()
  -> {"outcome": "closed" |                    -> {"outcome": "terminated" | "noFrontmostApp" |
      "noFocusedWindow" | "unsupported"}           "protected" | "unsupported"}
```

Both are system actions, not layout commands: they run with tiling off, Stage Manager paused, and floating geometry settling. `hotkey_should_consume` keeps `CloseWindow` whenever `live_focused_window_id()` names a window and `QuitApp` whenever `frontmost_application()` names an application (including a menu-bar-only app with no window); a missing focus/app returns `noFocusedWindow`/`noFrontmostApp` and lets the chord pass through. `closeWindow` never synthesizes `Cmd+W` and `quitApp` never synthesizes `Cmd+Q`; `quitApp` is isolated from `slat daemon quit`, `RPCMethod::Quit`, and `HotkeyAction::Quit`.

### Native fullscreen Space

A display showing a native fullscreen Space is Visible but not **Owned**: Slat does not take that Space over (multi-display spec §6.1–§6.2, Q8). The distinction is `slat_platform_api::legacy::display::owned_current_space` / `current_space_is_fullscreen`, and every display-level action honours it per display rather than pausing the engine:

- reconcile still visits the fullscreen Space so a window entering or leaving full screen is unbound and rebound, but never adopts, lays out, or publishes split handles for it;
- a sibling display keeps adopting, laying out, and presenting handles exactly as before;
- `focusDisplay <fullscreen-display>` moves only the pointer to that display's visible-frame centre (`focused`, §3.4/§6.4); it activates nothing, switches no Space, and leaves the engine's current Space alone;
- `moveContainerToDisplay <fullscreen-display>` returns `targetSpaceFullscreen` (§6.3);
- the engine's current Space is never restored onto a fullscreen Space, and a gesture on it is cancelled rather than carried into the Space the user is not looking at.

Minimum verification for a new action or scope:

```shell
cargo test -p slat-config -p slat-platform-api -p slat-daemon
.build/product/slat config check
.build/product/slat config effective
```

Use the repository verification commands from `AGENTS.md` for the actual gate.

## Read-only status and layout inspection

There is one CLI entry for both the status summary and the layout view:

```text
slat status
  -> local reads (permissions, display/Space inventory, visible windows)
  -> RPCMethod::Status
  -> text summary

slat status --windows
  -> RPCMethod::Dump
  -> dump::render_dump (display -> Space -> window, ownership fields included)

slat status --json
  -> RPCMethod::Status payload keys unchanged at the top level
  -> with --windows: the same DumpSnapshot under the "windows" key
```

`RPCMethod::Dump` is retained even though the CLI has no `dump` subcommand. System probes and the real-machine regression harness send the `dump` RPC directly over Local IPC, and that path must stay a read-only projection of the daemon's cached facts: it must not perform a live AX read or trigger a reconcile. Merging the CLI spelling into `status --windows` removes the second text entry without changing the RPC contract or the rendered layout.

## Window rules commands

```text
slat rules list
  -> slat-config discover + load_startup_document (no daemon)
  -> canonical match/action order and windowRules.enabled

slat action rules explain <window-id>
  -> RPCMethod::RulesExplain { windowId }
  -> EngineHost::explain_rule_window: current RuleFacts + session Decision
  -> read-only; the daemon never records a first-window observation here

slat action rules undo <window-id>
  -> RPCMethod::RulesUndo { windowId }
  -> EngineHost::undo_rule_window
     -> visible Space of the window's Owner Display
     -> WindowSpaceMoving::move_windows_to_space
     -> live Space membership readback (ADR-0013)
     -> commit_confirmed_container_move (engine membership)
     -> replace the Decision with terminal `undone`, clear the class override
```

`slat action rules undo` is the recovery path for a window a rule moved to another Space.
`slat rescue [--standalone]` recalls off-screen standard windows back to their
display without changing Space membership: when the daemon is running (including
while paused) it asks the daemon so Slat-parked windows stay skipped; when no
daemon is listening (or with `--standalone`) it runs a local standalone rescue
across all Spaces. Undo depends on live
window/Space facts, not on the session Decision ledger, so it still works after
a daemon restart. The terminal `undone` Decision keeps a still-matching rule
from moving the window straight back for the rest of the session (ADR-0032:
the user's action wins). `status --windows` and `rules explain` read that same
Decision, so baseline (`notAdopted`) and undone windows are not misreported as
an evaluated `noMatch`.

`rules list` is the only offline part of this group. `slat action rules explain` and `slat action rules undo` both go through `call_daemon`, so a missing daemon exits `1` with the shared diagnostic.

## Rescue command

```text
slat rescue [--standalone]
  -> slat-cli/src/commands/rescue.rs::execute_rescue
  -> default: RPCMethod::Rescue
     -> EngineHost rescue: visible Space of each standard window's Owner Display,
        Slat-parked windows skipped
  -> Err(is_daemon_unreachable) or --standalone: local standalone rescue
     -> cross every Space, never changes Space membership, output prefixed [standalone]
  -> any other error (Timeout / Protocol / PermissionDenied): exit 1, no fallback
```

`--standalone` skips the daemon probe entirely. The daemon-backed branch is the default path, not a fallback: `rescue` asks the running daemon first, including while tiling is paused. The command is the orphan-recall path for off-screen windows and must not be described as returning a window a rule moved to another Space.

## Config commands

```text
slat config path        -> slat-config discovery: selected file + format (no daemon)
slat config check       -> parse + validate; prints `ok`, or the file:line:col diagnostic (no daemon)
slat config effective   -> parse + default; prints the resolved keybindings and windowRules summary (no daemon)
slat config reset       -> back up the current file, then write the bundled default (no daemon)
slat config show [--format json|toml|yaml]
                         -> render the bundled default (no daemon)
```

None of these open the socket, so they stay available while the daemon is down. `config check` and `config effective` never write a file; only `config reset` does, and it backs the original up first. Missing or unknown subcommands are clap usage errors: stderr + exit `1`.

## Daemon control commands

```text
slat daemon quit
  -> RPCMethod::Quit (30 s timeout)
  -> daemon restore-before-exit: parked windows are moved back, then the socket is removed
  -> stdout `✅ Slat daemon terminated.` and exit 0
  -> an incomplete restore prints the unrestored count and exits 1

slat daemon toggle
  -> RPCMethod::Toggle (3 s timeout)
  -> user tiling on/off: `✅ Tiling state toggled: Enabled|Paused`
```

`toggle` only flips the user switch. Stage Manager keeps its own pause reason and is reported separately by `status`, so toggling never clears a system pause.

## Custom RPC escape hatch

```text
slat action rpc <method> [key:value ...]
  -> pairs are split on the first `:` and sent as the RPC params map
  -> one RPCRequest on the local socket, response envelope printed as JSON
  -> an unreachable daemon exits 1 with the shared diagnostic
  -> a refused call (success: false) still prints the envelope and exits 0; read `success` in the JSON
```

This is the documented escape hatch for a method that has no typed CLI command yet. It uses the same `call_daemon` shell, so its unreachable-daemon behaviour and diagnostic match every other `action` command.

## Pointer interaction flow

```text
SystemPointerInput
  -> async MainThreadInput::Pointer(event-time point)
  -> Engine Loop drain
  -> contiguous motion coalesced before the interaction state machine
  -> engine_host/interaction.rs
     SplitHandleDrag
       -> Slot Profile ratio
       -> apply_interactive_layout
     SlotDragState + interaction/lift.rs
       -> frozen current-Space Slot/Window interaction rects
       -> MouseDown: cover + park source; drag tick: follow cover
       -> valid MouseUp: swap_windows + apply_interactive_layout
       -> release/cancel: land real window + fly cover home
  -> LayoutMemory cached WindowLimits/live frame/effect
  -> place_interactive / park_interactive on the Engine Loop/AppKit main thread
  -> LoopBoundary checks Dirty Mark once after the whole pointer batch
```

Important invariants:

- Pointer events carry their event-time coordinate; daemon code never rereads the current global pointer while draining a queued event.
- Pointer motion coalescing is contiguous only. `MouseDown` and `MouseUp` are control boundaries and are never merged or crossed by non-pointer inputs.
- Native mouse events remain owned by the application and macOS; Slat observes them without consuming, rewriting, or replaying them.
- Slot Drag begins only from a local MouseDown on a Slat-owned Slot Drag Handle. The handle follows the pointer: the Slot under the pointer (not the focused one) owns the handle, so a press on a non-focused window's bar arms that window and leaves Focus Owner where it was (ADR-0043 §2/§5, ticket 142). MouseDown freezes the source WindowID/Slot, current Known Space, Slot Profile, Window Chain, candidate Slot/Window interaction rects, and the front-to-back on-screen window rects that can occlude them; motion resolves only those frozen targets with event-time coordinates.
- MouseDown lifts the source window: it is covered by a Transition stand-in at 95% of its Slot and `alpha = 0.92`, its real window is parked once, and each drag tick writes only the cover's frame. Every layout pass defers while the lift is live.
- A valid MouseUp swaps exactly the source and target Window Chain contents, leaves Focus Owner on the source WindowID, and performs one interactive layout against cached facts with the lifted source written through; the cover then flies from where the pointer let go to its landing Slot. A MouseUp on no target, a cancel, and the existing Space/display/Stage Manager interruption paths swap nothing and enqueue no drag Dirty Mark; they write the parked real window back to its own Slot and fly the cover home.
- Ordinary window drags and content drags remain native application/macOS input. They must not begin Slot Drag, arm swap/insert, show Drop Zone or Slot backdrop surfaces, alter Window Chain order, or create a drag Dirty Mark. Slat never starts an `NSDraggingSession`, consumes, rewrites, or replays native mouse events, or rewrites event coordinates from a live global pointer read.
- Slot Drag presents one `dragSource` backdrop surface on the source Slot (a pale rounded empty-slot placeholder) and a `dragTargetActive` surface for the hovered target (a soft dark veil, a 2pt accent hairline and a centred `⇄` swap capsule). An unhovered valid target's `dragTarget` state paints nothing. The surfaces are mouse-ignoring, drawn by the Floating Overlay above real windows, and derived from `slat-platform-api::legacy::presentation`; crossing a target never turns the target window into a stand-in, and the surfaces do not activate or raise either window.
- Native drags never arm, commit, or cancel Slot Drag. A titlebar, content, or text drag that starts outside the Slot Drag Handle and crosses another Slot produces no Slot Drag state, no backdrop surface, no Split Handle gesture, no interactive layout, and no drag Dirty Mark.
- Source/candidate disappearance, candidate-slot appearance, Space or display changes, Stage Manager transitions, application hide/termination, and daemon shutdown cancel Slot Drag before the frozen snapshot can commit. Cancellation swaps nothing, lands any lifted source by writing its parked real window back to its own Slot, clears every drag backdrop surface, restores the cursor, and reopens the layout gate.
- Split Handle interaction never performs live AX reads, readback waits, or settled retries.
- Interactive layout still re-evaluates Normal / Centered / SnapshotProxy from cached constraints.
- Slat no longer subscribes to `AXWindowMoved` / `AXWindowResized`; Slat's settled, interactive and floating writes are submitted to the Write Settlement Confirmer and recorded in the Desired State Ledger only after WindowServer confirms they came to rest. A 200 ms liveness poll plus adaptive wakeups (mouse-up, focus/activation, Space change, command execution) compare managed windows' WindowServer `cg_bounds` against the ledger (origin 1pt, size 2pt); tiled or parked drift marks `WindowMoved` dirty, a floating window's external move updates its ledger entry without a tiling pullback, pending or animating windows are skipped, and `Unstable` windows resume after two identical polls.
- Application termination and Space/display changes cancel a pending split-handle gesture, restore the cursor, and release the drag gate.
- If an interaction leaves an unrelated geometry fact dirty, the LoopBoundary after that pointer batch schedules the settled reconcile; sources never reconcile directly.

Minimum verification for pointer changes:

```shell
cargo test -p slat-platform-api -p slat-daemon
./scripts/real-machine-regression run --case RM-INPUT-001 --json
./scripts/real-machine-regression run --case RM-INPUT-002 --json
```
