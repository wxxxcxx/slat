# Logs and diagnostics

## Available now

```sh
spool service logs                  # All retained launchd output, then exit
spool service logs --tail 200        # Last 200 lines from each captured stream
spool service logs -f                # History, followed by new output
spool service logs -f --tail 0       # Only new output
spool service logs -f --tail 100     # Recent context, then follow
spool service logs > spool.log       # Export captured output
```

`spool service logs` is an alias. The interface follows Docker's history-then-follow
model; `--tail` defaults to `all`. This is a local file reader, not a Docker
logging driver or a new daemon IPC subscription.

The reader uses `StandardOutPath` and `StandardErrorPath` from the installed
LaunchAgent. Without an installed agent it uses the service builder's default
paths, allowing retained logs to be read after uninstall. Identical paths are
read only once. Historical stdout precedes historical stderr; the two files
cannot provide a strict merged chronological order. Output is copied unchanged
to stdout, without file headers. Reader errors go to stderr.

The command uses macOS `/usr/bin/tail`: `-f` selects its `-F` name-following
behavior, including reopening replaced files. Ctrl-C terminates only the reader.
It does not start, stop, reconnect to, or modify the daemon. Retained output can
be read after a crash or stop, and can contain multiple daemon runs. Follow stays
open after daemon exit so a later restart can be observed. Missing files are
reported by tail in follow mode; snapshot mode skips absent streams and fails
if no captured file exists. Permission errors remain errors.

Limitations:

- This version reads **launchd-captured service output**, not arbitrary process
  stdout. Foreground `spool service run` output is only in that terminal unless the
  caller redirects it. It cannot retroactively recover uncaptured output.
- An edited but not reloaded plist may differ from the running agent's capture
  paths. Reinstall/reload is an operator action, never performed by `log`.
- Existing service files have no application-owned retention or rotation limit.
  `--tail N` limits reading, not disk use. External copy/truncate rotation can
  lose bytes between polling observations; name-following is not a durable cursor.
- The reader cannot recover DEBUG/TRACE records that the daemon did not emit.
  `RUST_LOG=debug spool service logs` changes the reader environment, not the running
  daemon's filter. The service installer captures `RUST_LOG` in its plist;
  changing service verbosity currently requires an explicitly authorized reload.

## Diagnostic workflow

### Focus activation tracing

For a targeted capture, start the daemon with
`RUST_LOG=info,spool::focus_diagnostics=debug`. This must be applied to the
daemon process, not to `spool service logs`. The category records focus
generations, window/entity IDs, changed frame readbacks, and activation
outcomes. It does not include window titles or document contents. Per-frame
records can be verbose; enable this category only during diagnosis.

### Cross-display focus

When focus returns to the display the user just left, run the daemon with
`RUST_LOG=info,spool::focus_diagnostics=debug,spool::ecs::native_space=debug` and
collect `spool session watch --json --raw` alongside it; the `window_focused` and
`space_changed` rows carry the window IDs that the log refers to by entity.

A bounce reads as a confirmed `focus_observation` for the clicked window,
followed by `restoring the Space's previous focus` for an entity on the display
the user left. `display became active display_id=…` records the active-Space
projection that follows the change. No AppKit notification announces a menu bar
display change, so that projection is driven by Spool's own reading of the
active display; a marker that never moves leaves the projection pinned to one
display.

`restoring the Space's previous focus` (`restore_focus_on_space_activation`,
`src/ecs/workspace.rs`, target `spool::ecs::workspace`) announces the request,
never its realization: it is emitted before the restoration is admitted, so on
its own it is not evidence that focus moved. The record below on
`spool::focus_diagnostics` reports the one way that request is dropped, and its
presence after the announcement means focus did *not* move: a realized one shows
up instead as the confirmed `focus_observation` above.

`dropped an automatic focus restoration this instance already settled` is
emitted by `focus_window_trigger` (`src/ecs/focus.rs`): the restoration never
reached the native call, because this window and incarnation already hold a
non-`Confirmed` request for the same Space. It reports `entity`, `window_id`,
`incarnation`, `space_id`, `outcome`, and `source` — the request's
`FocusRequestSource` (`pointer_hover`, `pointer_click`, `command`,
`automatic_restore`, `native`).

A blocked request does **not** report its own end on this channel. A block — the
target is withdrawn, the Space is not the displayed one, the application left
tracking — is a wait, and it ends when the condition does, when the target's
identity is lost, or when a new explicit request replaces it. It is never
retired by a timer, so there is no "abandoned" record to look for.

Read the wait itself with `spool session inspect --show focus` (Spool source;
it is in the default selection too). A live wait shows `activation` present with
`blocker` set and `attempted: false`:

```json
{"focus":{"actual":{"kind":"tracked","window_id":86837},"activation":{
  "blocker":"window_withdrawn","attempted":false,"outcome":"blocked", ...}}}
```

`source` names who asked for that focus change (`pointer_hover`, `pointer_click`,
`command`, `automatic_restore`, `native`) and `intent` its classification
(`explicit`/`automatic`). They are two fields because they answer two questions: a
hover and a command are both `explicit` intent, and only the hover suppresses the
reveal and the pointer warp ([ADR 0039](adr/0039-one-focus-source.md)).

`blocked_since_ms` is a diagnosis stamp only — it is when the current wait
began, and nothing expires on it. `attempted` is the part worth checking: a wait
must not have spent the request's one attempt.

The `spool::focus_diagnostics` filter already in the command enables the record
above; the announcement itself is on `spool::ecs::workspace`, which that filter
line does not enable — add `spool::ecs::workspace=debug` to see the whole chain.

### Unreadable focus and clicked surfaces

Two record families answer "why did that click do nothing", which is the question
a save sheet leaves behind.

**An unreadable focused window.** `can not get current focus: …` is emitted by
`front_switched_trigger` (`src/ecs/triggers.rs`, target `spool::ecs::triggers`)
and now carries `pid` and `app`:

```
WARN spool::ecs::triggers can not get current focus: Invalid input:
  ax_window_id::{{closure}}: Unable to get window id from element 0x7569a09710.
  pid=52808 app="Google Chrome"
```

The level says which shape it is. `kAXErrorNoValue` — the application answering
that it has no focused window — is `DEBUG` (`focused window is not available
yet`). Everything else stays `WARN`, including `axis_window_id`'s `InvalidInput`,
because an element that carries no window number is exactly what an application
with an open sheet reports; it is evidence, not noise. Without the pid and the
application these lines cannot be attributed to anything, which is how ten of
them accumulated in one report and settled nothing.

The state-sync audit (`src/ecs/reconcile.rs`) treats the same three shapes —
`kAXErrorNoValue`, `InvalidWindow`, and that `InvalidInput` — as one fact,
"focused window unreadable", and emits `window-state audit found no focused
window` (`DEBUG`, field `pid`) followed by one `FocusRevalidationRequested`. A
different error keeps `window-state audit could not observe focus` with the
error attached, and no revalidation.

**A click on a surface Spool does not manage.** `src/ecs/mouse.rs` (target
`spool::ecs::mouse`) records the outcome once per clicked surface:

```
DEBUG spool::ecs::mouse click on an untracked surface reveals the tracked window that owns it
    surface=30755
DEBUG spool::ecs::mouse click on an untracked surface has no single tracked parent to reveal
    surface=30755 gap=OtherProcess
```

`gap` is the missing evidence, not a guess: `OwnerUnknown` (the `WindowServer`
inventory did not name an owning process), `NotAssociated` (no tracked window
lists the surface), `OtherProcess` (only another process's windows do),
`NotTiled` (the associated window is floating or unavailable), `OtherSpace` (the
associated window is not in the active Space), `Ambiguous` (more than one tracked
window claims it). Nothing is moved for any of them.

Both records are bounded: the "no single tracked parent" line appears at most
once per surface and for at most eight surfaces per session, so a long-running
session cannot turn a repeated click on one panel into a log stream. Enable them
with `spool::ecs::mouse=debug`; the `can not get current focus` WARN is emitted
at the default level.

### Native size evidence that never becomes usable

A window can stay out of the tiled layout because its `WindowServer` size
constraints are not an answer. The three causes are different and are reported
separately, on target `spool::ecs::layout`
([ADR 0032](adr/0032-unknown-and-undeclared-native-size-evidence.md)):

- `still no usable native size constraint` (`INFO`, field `kind`) — the reason a
  window has no answer: `Missing` (the query returned no record for it),
  `Unusable` (the record was present but malformed), or `QueryFailed` (the whole
  batched read failed, so no window was read). It repeats on a bounded ladder —
  2, 10, 60 and 600 refreshes, that is roughly 4s, 20s, 2min and 20min at the 2s
  refresh interval — and then stays silent for that streak. The first refresh of
  a streak is not logged: one miss is ordinary.
- `the window declares no native size constraints; the column keeps the window's
  own size` (`INFO`) — the `WindowServer` reports an all-zero record, which means
  the window declares no constraint package at all. This is an answer, it is not
  `Unknown`, and it is reported once per window per transition. The column pins
  its slot to the window's own size and repositions it there.
- `native size constraints recovered` / `the window now declares native size
  constraints` (`INFO`, field `answer`) — the stuck state ended, with the
  interval that ended it.
- `updated native window size range` (`DEBUG`, field `next`) — unchanged: every
  accepted change, however small.

`DEBUG` records for the admission read name the same causes once per new window:
`the native record declares no size constraints`, `the native size-constraint
record is malformed` and `the native size-constraint record is missing`.

Reading a stuck window does not require the logs. `space layout inspect --source
spool --show presentation` reports `native_range.kind` as `known`,
`known_unbounded`, `undeclared` or `unknown`, next to
`width_status.kind`, and `window inspect --show tabs` carries the same kind.
When a size policy rejects an item, `too_large_axis` is `"height"` (or null);
there is no horizontal TooLarge value, because width overflow is carried by the
column's real extent and the strip's horizontal scroll.

### Capture steps

For overlapping edge windows, the focus diagnostic category emits
`tiled_stacking_requested_bottom_to_top` with a Space ID and window IDs in
request order, only when a new order or explicit tiled-layer raise is requested.
`unable to raise window without focus` reports an AX failure and window ID.
Neither a successful AX return nor the request-order log proves WindowServer
z-order; verify left/right edge hits across applications on the desktop.

For stale Bar icons, enable `spool::bar=debug` on the daemon. The
`bar_window_identities` record lists `(display_id, space_id, window_id)` only
when that list changes. It includes read-only fallback icons but no titles.
Compare this presentation list with `query state`: unavailable tracked windows
can retain layout identity while no longer being actionable or shown in the Bar.

1. Save `spool service logs --tail 300` before restarting anything.
2. Run `spool service logs -f --tail 100`, reproduce once, and record the time and symptom.
3. Capture `spool session inspect --json` and, when relevant,
   `spool session watch --json --raw` in another terminal. These are state evidence,
   not a replacement for error logs.
4. Correlate module target, window ID, Space ID, display ID, and macOS error code
   where present. Redact application titles, paths and script output before sharing.

## Log information plan

Implemented so far — all of stage 1, and the first chain of stage 2.

**Stage 1.** A `run_id` per daemon run and five stable lifecycle records that
carry it: `spool.run.starting` (version, pid), `spool.run.ready` (startup_ms),
`spool.run.stopping` / `spool.run.stopped` (reason, uptime_ms) and
`spool.run.setup_failed`. The exit reason names what ended the run:
`interrupt`, `stop_requested`, `accessibility_denied`, `setup_failed`. The ready
record is the only one that describes the daemon as up, and no IPC
acknowledgement may borrow a lifecycle name. Configuration generations are
counted on the shared `Config` handle and recorded as `spool.config.loaded` /
`spool.config.reloaded` with the revision and its source. Every record the IPC
reader emits — ten of them, including the reply path completed off the listener
— carries the run, so a request that never reached its handler no longer reads
as a daemon that ignored it.

**Stage 2, chains 1 and 2 (topology, frame retries).** Both follow the same
shape: a failure announces its first of a streak and then rides a counter on
every tenth, so the case a reader most needs the log for is also the one that
does not flood it, and recovery clears the counter so a flapping failure
announces again instead of looking like a continuation.

- Topology: an unreadable display inventory, with `run_id`, `generation` and
  `failures`. `is_complete()` still refuses to call a failed read complete.
- Frame retries: a failed frame write, with `run_id`, `window_id` and `attempt`.
  The streak is per window and survives the suspension that stops the attempts,
  so a fail → recover → fail sequence reads as one window in trouble rather than
  unrelated one-offs; one window recovering does not clear another's streak.

**Stage 2, chains 3 and 4 (native moves, focus).** Both follow the same shape
as the first two: a transition that cannot be started and an activation that
cannot be submitted each announce their first of a streak and then every tenth,
so a user repeating a refused chord is the case that does not flood the log, and
a success clears the streak.

- Native moves: counted per (window, target Space) in `SpaceTransitionFailures`,
  because a refused transition is retried by the *next command*, so the streak
  spans requests rather than living inside one. It lives beside
  `NativeSpaceTransactions` rather than inside it: it is a logging device, and
  borrowing it must not contend with the transaction borrow the reconciliation
  loop holds.
- Focus: counted per window in `ActivationSubmissionFailures`, because an
  activation that fails to submit keeps its readback and retries within the
  request's own budget, so the streak spans requests.

**Stage 2 is complete.**

**Stage 3, part 1 (the sink itself).** The daemon now writes every record to a
private per-user sink alongside its console, so a foreground run and a launchd
run alike can be read from one place: `$XDG_STATE_HOME/spool/log` (default
`~/.local/state/spool/log`), directory `0700` and files `0600` because the lines
name processes and window ids. The cap is 10 MiB per file across five files, and
the total footprint is that by construction rather than by hope — a rotation
discards the oldest file.

The writer is a thread of its own reached through a bounded queue, and
`LineBuffer` commits a line when the formatter drops it, which is the only hook
for "this line is finished". A full queue counts and drops rather than blocking,
because the alternative is stalling the AppKit event loop that draws the Bar;
what it could not do is surfaced when the sink is dropped, on the console layer
that is independent of it, so a sink that failed still leaves a trace.

**Stage 3, part 2 (the reader).** `spool service logs` reads the sink first and
the launchd capture second, dropping a path both sources name, so a foreground
run and a launchd run are read from one place and a shared file is not printed
twice.

**Measured, not assumed.** The sink holds 669,257 bytes from foreground runs, and
the launchd capture files hold 0 bytes of daemon stderr and 396 bytes of CLI
`--help` output — because no daemon has run under launchd on this machine.
`service install` refuses to replace an existing registration
(`migration_required`), so the launchd path could not be exercised; that guard is
what stands between this measurement and the last open question.

**Stage 3, part 3 (one destination).** The console layer is written only when
stderr is a terminal, so a foreground run keeps its console — which is what
"retaining console output" asks for — while a launchd run, which has no terminal,
writes records to the sink alone instead of duplicating them into the capture
file. The startup record carries `console`, so which mode a run is in is
observable rather than inferred.

A sink that cannot be opened stops the daemon with a panic that names the path
and the system error, because a window manager that cannot write its log cannot
be diagnosed, and an undiagnosable window manager is worse than a stopped one.
launchd's `KeepAlive` restarts on a crash, so this is a loud retry rather than an
outage, and the trace lands in the capture file that the plan asks to keep.
This replaces the earlier fallback of logging console-only: that created a third
destination `spool service logs` did not read, so records silently diverged.

Not done: pointing `StandardErrorPath` at the sink was considered and rejected —
rotation renames the live file, so the capture fd would keep appending to a
rotated-away inode and lose exactly the crash output it exists to keep.

Stage 4 (structured retrieval) is below.

> The test suite is currently flaky in parallel: `cargo test -p spool`
> occasionally aborts with a SkyLight ObjC teardown race. See
> [flaky-parallel-suite-abort-2026-10-10](reviews/flaky-parallel-suite-abort-2026-10-10.md).
> Until it is fixed, judge test results by the serial run
> (`cargo test -p spool -- --test-threads=1`).

### Event contract

Keep `tracing` as the producer API. Introduce stable `event` names and structured
fields instead of requiring tools to parse prose. Each record should carry UTC
timestamp, level, target, `run_id`, PID, and a per-run sequence number. Use
`operation_id` for multi-step commands and moves. Include window ID **and
incarnation** when available; window IDs alone can be reused. Add display and
Space IDs only when known, never substitute the active display for an unknown one.

Failures should carry `operation`, `reason`, native `error_code`, `attempt`,
`retry_after_ms`, and `outcome` (rejected, deferred, failed, recovered). Distinguish
an accepted IPC request from a successfully observed macOS effect. Do not report
a desired frame as the actual window frame.

### Levels and priority instrumentation

| Area / implementation location | INFO | WARN / ERROR | DEBUG / TRACE |
| --- | --- | --- | --- |
| Startup / `main.rs` | run/version, ready, stop reason | permission unavailable, startup failure | enabled capability summary |
| Config / `config`, `lua/worker.rs` | config revision loaded/reloaded | validation failure with previous config retained; worker failure | handler duration, no script body |
| IPC / `reader.rs`, `commands.rs` | meaningful completed user operation | malformed request, rejection, response failure | operation ID and dispatch timing |
| Topology / `ecs/topology.rs`, `native_space.rs` | confirmed display/Space changes | incomplete observation transition, timeout | observation generation and deferred reason |
| Window lifecycle / `ecs/systems.rs`, `triggers.rs` | admission/removal with identity | observer registration or discovery failure | admission/exclusion reason |
| Frame / `ecs/window_frame.rs`, `reconcile.rs` | recovery summary | commit failure, retry budget exhausted | desired/presented/observed frames and error code |
| Native move / `ecs/native_space.rs` | transaction started/completed | partial membership, timeout, freeze retained | source/target and observed membership |
| Focus / `ecs/focus.rs` | significant recovery | denied focus, convergence timeout | requested/observed focus and owner |
| Bar / `bar` | user action outcome | canceled or failed drag/drop | input-to-command correlation, not every pointer move |

INFO must remain usable during ordinary operation. Log repeated transient failures
once on entry and once on recovery, with a suppression count. WARN means degraded
but recoverable; ERROR means a failed operation or unavailable subsystem. Expected
no-ops belong at DEBUG. Do not log per-frame animation, polling or mouse events at
INFO; reserve sampled detail for TRACE. Logging must not change retry budgets.

### Delivery stages and acceptance

1. **Lifecycle and identity:** add run IDs, stable event names, startup/ready/exit
   summaries, config revisions and failure context. Test field presence and that
   an IPC acknowledgment is not logged as completion.
2. **Failure chains:** instrument topology, native moves, frame retries and focus
   using operation/window identities. Test incomplete topology, ID reuse, partial
   moves and cooldown/recovery logs with the existing mock ECS harness. Verify
   bounded log volume during prolonged failure.
3. **Unified bounded storage:** use one private per-user sink for both launchd and
   foreground daemon launches, retaining console output without duplicate capture.
   Proposed budget: 10 MiB per file, five files total, directory mode 0700 and files
   0600. Use a bounded off-main-thread writer; surface dropped-record counts and
   disk errors without blocking the AppKit event loop. Preserve panic/crash stderr
   as a separate fallback; integrate reader discovery without masking old logs.
   Test rotation, disk-full, slow storage, shutdown flush, and reader backpressure.
4. **Structured retrieval:** done. The sink stores a versioned record format —
   `tracing`'s JSON with the `schema` version as a first-class field, written by
   `SchemaJson` rather than spliced onto the head of each line, because the
   formatter had no hook for a static field and a splice is a transformation the
   reader cannot see — and `spool service logs` takes
   `--since`, `--until`, `--level`, `--run` and `--json` against it.

   `--since`/`--until` accept RFC 3339 with an offset or a date for midnight UTC,
   because "what happened on Tuesday" is the common question and its answer
   should not require spelling a time out. `--level` keeps the severe end, which
   is `<=` and not the `>=` the name suggests: `tracing::Level` orders by
   verbosity, so ERROR sorts *below* INFO. Records are ordered by timestamp
   across the retained segments, and `--tail` bounds that merged stream rather
   than each file, so the last two records overall are the last two.

   A query reads the sink alone. The launchd capture holds what was never a
   record, and appending it made every bound a lie: `--tail 2` printed two
   records and then however many lines the capture happened to hold. The
   unfiltered path still shows both. Following, and a read that asks for nothing
   in particular, both stay with `/usr/bin/tail`, so the default output is
   unchanged by the query existing at all.

   Tested: UTC parsing including an offset that must convert rather than be
   ignored; merged order across segments; `--tail` bounding the merged stream;
   run selection across a restart; a truncated last line skipped rather than
   fatal; an unknown schema refused rather than guessed at; and the level
   filter's inverted ordering.

Never log access tokens, complete IPC payloads, Lua source, window titles, or
document URLs by default. DEBUG is not permission to expose credentials. Audit
existing `%error` and `?event` sites before claiming the logs are share-safe.

## Inactive-Space startup discovery

For an application whose Bar icon is missing, the read-only native probe
`examples/native_window_probe/main.m` compares its AX and WindowServer windows.
If `AXWindows` is empty but focused/main still names a window, verify the daemon's
publication collector directly without changing focus or restarting:

```sh
cargo run --example ax-window-inventory -- <pid> <expected-window-id>
```

This probe uses the production AX collector. It asserts that the expected
identity is published; it does not prove that a running daemon has been upgraded
or that the Bar has drawn the icon. Query the daemon after a separately authorized
restart for that final check.
