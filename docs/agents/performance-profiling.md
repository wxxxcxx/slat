# Rust daemon performance profiling

## Tools

- `samply`：macOS 首选。无 root，可 attach PID，并生成可在浏览器查看的火焰图 profile。
- `cargo flamegraph`：生成 SVG；macOS 通常需要授予 `dtrace` 权限。
- `sample <pid> <seconds> <interval>`：系统自带，适合快速确认主线程阻塞栈。
- `xcrun xctrace`：需要同时检查 Rust、AppKit、ScreenCaptureKit、WindowServer 时使用。

## Baseline workflow

1. 确认当前 daemon PID。
2. 记录 15 秒 daemon 与 WindowServer CPU。
3. 用 `sample` 或 `samply` 记录空闲、连续拖动、中文输入三个场景。
4. 停止 Spool daemon，重复 WindowServer 基线。
5. 按相同输入重放，比较 profile、`status.engineLoop.dirtyReasonCounts` 与 `completedReconciles` 的 delta。
6. 对 `WindowAppeared` / `WindowVanished` 单独做重复循环检查；正常空闲、真实拖动与 IME 辅助窗阶段新增任一计数都应失败，不能从人类日志文案猜测是否发生了 reconcile。
6. 只有 Spool 的 profile/CPU 相对基线有可重复增量时，才把回归归因给 Spool。

```shell
pid=$(pgrep -n -f '/spool run$')
samply setup -y
samply record -p "$pid" -s -n -o .build/profiles/spool.json.gz
# Stop with Ctrl-C.
samply load .build/profiles/spool.json.gz
```

快速主线程采样：

```shell
sample "$pid" 2 1 -file /tmp/spool-sample.txt
rg 'spool_daemon::|spool_platform::|AXUI|ScreenCapture|mach_msg' /tmp/spool-sample.txt
```

SVG：

```shell
cargo install flamegraph --locked
cargo flamegraph --pid "$pid"
```

## Interpretation rules

- WindowServer 高 CPU 不等于 Spool 回归；必须有停止 daemon 的对照。
- `LoopBoundary → sync_windows → reconcile_membership → AXWindows` 长时间占主导，通常表示 Dirty Mark 被高频事件或自身 overlay 激化。
- `snapshot_worker → SystemCapture → ScreenCaptureKit` 占主导时，检查 proxy 数量、截图周期和 SCShareableContent 缓存。
- `apply_layout → AXUIElementSetAttributeValue / readback` 出现在 pointer down/drag 路径，是输入延迟回归。
- `dirtyReasonCounts` 中重复的 `windowAppeared` / `windowVanished` 必须检查 AX observer 是否观察了自身、输入法候选窗或辅助层窗口。RM-PERF-003 以结构化 status delta 判定，不匹配 daemon 的人类日志正文。
- `maxFrameMilliseconds`、`actualHz` 与 `completedReconciles` 都是 daemon 生命周期累计值。场景证据必须记录 before/after snapshot 和 delta；stall 场景可以验证 lifetime max 的增长，但不能把 lifetime max 当成该场景自己的最大值。

Profile 产物写入 `.build/profiles/`，不提交生成文件。

## Targeted real-machine case

Use `RM-PERF-002` for split-handle latency. It starts only the temporary daemon fixture needed for successive drags of the same handle, so it is faster than rerunning all of `RM-INPUT-001`. Slot Drag swap latency and native pass-through isolation remain part of `RM-INPUT-002`.

```shell
./scripts/real-machine-regression run --case RM-PERF-002 --json
```

The runner copies `daemon.log` and `daemon.out` into the run evidence and records their paths in the case result. Inspect those files before re-running a failed gesture.

Use `RM-PERF-003` for Engine Loop cadence. Its normal fixture deliberately omits `loopHz`; `targetHz=60` must therefore come through the bundled/default configuration path. The case records idle cadence without a Dirty Mark, a real titlebar drag, and an IME-shaped auxiliary-window lifecycle. It preserves `sample` profiles, daemon and WindowServer CPU, a stopped-daemon WindowServer baseline, a screenshot, daemon logs, raw `status.engineLoop` responses, DirtyReason count deltas, `completedReconciles` deltas, and the `WindowAppeared`/`WindowVanished` churn check.

The case also launches a second debug-only daemon with an explicit `loopHz=60` and `SPOOL_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS=40` to produce repeatable overruns. It verifies the injected last-frame cost and records daemon-lifetime `maxFrameMilliseconds` before/after. Growth can be zero when the startup high-watermark already exceeds the injected scene, so that maximum is never described as scene-local. Release-build behavior for the debug-only stall seam is `NOT OBSERVED`; this run does not claim release injection was tested or ignored.

```shell
./scripts/real-machine-regression run --case RM-PERF-003 --json
```

The mechanical evidence is `evidence/engine-loop-diagnostics.json`. A real third-party Chinese IME candidate remains outside automatic observation; the case only proves the nonstandard auxiliary-window filter path.


## Interaction latency budgets

For pointer and split-handle paths, assert a user-visible wall-clock budget. A ratio eventually changing is not enough: the first drag and an immediate second drag on the same handle both need an observed latency, and the failure should print that latency.

Current pointer/interaction contract:

- consecutive same-handle drag under the Engine Loop latency case: the second profile result must become observable within `500ms`;
- ordinary native titlebar/content drags under `RM-INPUT-001` remain application/macOS input: no Slot Drag target is created and Window Chain order does not change;
- Slot Drag is measured only from the Spool-owned focused-Slot handle; a valid drop must produce one interactive layout without a settled readback or reconcile;
- native window drags have no Slot Drag latency budget because Spool does not interpret them as swap/insert;
- the probe must wait for a real handle/tree fact, not a fixed sleep;
- before measuring, wait `750ms` and require three consecutive `status` RPCs within `75ms`; log `daemon_quiescent=pass` with the maximum RPC latency;
- the daemon must remain responsive during the interval;
- a profile or log showing a settled reconcile between gestures is a regression.
