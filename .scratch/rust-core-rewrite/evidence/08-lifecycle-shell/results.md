# Rust daemon lifecycle shell prototype

> PROTOTYPE ONLY. This crate is a one-off primary source and must not be promoted into a production target unchanged.

## Question

Can a Rust process provide the minimum first-cut daemon shell: AppKit `.accessory` main loop, independent Unix-domain-socket listener, compatible `status`/`quit`, single-instance protection, observable lifecycle/diagnostics, and integration with the real Swift `SpoolAppCore` menu client — without any window-management side effect?

## Verdict

**Yes.** The lifecycle shell is a viable first migration slice on the current host.

The prototype uses `objc2`/`objc2-app-kit`, `serde`/`serde_json`, a Rust Unix socket listener, `flock`, and typeshare 1.13.4. It has no Accessibility calls, no window enumeration/writes, no container tree, and no overlays.

## Evidence

### Standalone lifecycle

- `cargo check` and `cargo build` pass.
- `status` returns the compatible payload fields: `daemon`, `version`, `tilingEnabled`, `managedWindows`, `tiledWindows`, `floatingWindows`, `focusedWindowID`.
- A second `spool run` is rejected by the instance lock with exit code 1.
- `quit` returns `{status: "shutting_down", unrestored: 0}`, then removes the socket and exits 0.
- `SIGKILL` leaves a stale socket; the next daemon removes it and recovers.
- The socket is created with mode `0600`.

Logs:

- `logs/standalone-structured.log`
- `logs/standalone-run.out`
- `logs/standalone-second-instance.out`
- `logs/crash-and-recovery.log`

### Swift App integration

The Swift side is a copy of the current `SpoolIPC`, `SpoolAppCore`, and `SpoolApp` sources. The only source delta is `defaultSpoolSocketPath = /tmp/spool-lifecycle-prototype.sock`, so the test does not touch an unrelated live `/tmp/spool.sock` process.

Observed through the real AppKit menu and accessibility automation:

- Launching `SpoolApp` finds sibling `spool`, starts `spool run`, detects the socket, sends `status`, and shows `Daemon: running`.
- External `spool status` succeeds.
- Menu `Stop Daemon` sends `quit`; daemon exits and the socket disappears.
- Menu `Start Daemon` starts a second daemon; it again sends `status`.
- A second `Stop Daemon` exits it cleanly.
- Menu `Quit Spool` terminates the App.

Logs:

- `logs/swift-app-integration.log`
- `logs/swift-app.out`

### Timeout

A slow server accepts the connection but delays its response for 6 seconds. The App sends a real `status` request, times out with the existing 3-second client limit, and changes the menu from running to `Daemon: not running`.

Logs:

- `logs/timeout-slow-server.log`
- `logs/timeout-app.out`

### Schema generation

`rust/src/protocol.rs` is the DTO source. Running fixed `typeshare 1.13.4` produces `rust/generated/SpoolProtocol.generated.swift`.

- Generated Swift `RpcRequest`, `RpcResponse`, and `RpcMethod` are `Codable` and `Sendable`.
- The generated file type-checks with the current `RPCValue` Swift implementation.
- Regenerating to a temporary file and comparing with `cmp` passes the drift check.
- First cut does not add a protocol-version field to the wire envelope; schema identity is visible in diagnostics and the daemon `version` field.

Logs/tooling:

- `logs/tooling.log`
- `rust/typeshare.toml`
- `rust/generated/SpoolProtocol.generated.swift`

## Important findings

1. In this headless accessory shell, calling only `NSApplication.stop()` did not reliably return the AppKit loop. The reliable graceful path was: write the `quit` response first, remove the socket, log `stopped`, then `exit(0)` from the listener process. This matches the current Swift daemon's final `exit(0)` strategy.
2. `IPCClient.isDaemonRunning()` opens a probe connection and closes it. Test doubles must accept multiple sequential connections; a one-shot slow server produces a false timeout.
3. The App correctly recovers its UI state to `Daemon: not running` after the 3-second `status` timeout.
4. The App can restart the Rust daemon from the menu after Stop without restarting the App.

## Reusable production shape

- Keep AppKit lifecycle on the main thread.
- Keep the socket listener off the main thread.
- Keep request DTOs as explicit Rust `serde` types in a dedicated protocol module.
- Retain single-instance lock plus stale-socket validation.
- Log structured lifecycle stages (`start`, `appkit_ready`, `ipc_ready`, `rpc_received`, `rpc_answered`, `stopped`).
- Preserve `exit(0)` after the response and cleanup; do not assume `NSApplication.stop()` is sufficient.

## Evidence boundary

- The prototype did not implement container tree, AX, SkyLight, Screen Capture, overlays, or config.
- Swift App integration used a copied App boundary with only the socket path changed to avoid an unrelated live socket.
- No automated unit tests were added because this is a deliberately disposable prototype.
- macOS 14 runtime was later removed from scope; the supported minimum is macOS 27.
