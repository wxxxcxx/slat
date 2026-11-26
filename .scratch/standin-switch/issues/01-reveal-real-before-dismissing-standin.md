# 01: 先显示真实窗口再撤销替身

**需要构建：** 当容器重新装得下真实窗口时，Spool 先成功发起真实窗口 frame 写入，再在同一布局趟次撤销替身；写入被拒绝时替身继续覆盖容器，不露桌面。过渡策略仍走既有 `TransitionPolicy`，当前为即时切换。

Blocked by: none

Requires: none

Status: resolved

Type: task

- [x] settled layout 从 Snapshot Proxy 或 Icon-Only Proxy 回到 Normal / Centered 时，recording writer 的 `place` 事件排在 recording stand-in presenter 的 `dismiss` 之前。
- [x] 同一路径仍先清理截图注册，且只撤销一次替身；后续相同布局 pass 不重复写窗口或撤销。
- [x] 真实窗口写入被拒绝时不撤销替身，`LayoutPassReport` 记录 rejected write；替身保持可覆盖状态。
- [x] pointer-interactive layout 使用相同 reveal-first 次序、失败保留语义与即时 transition kind。
- [x] 注入的 `TransitionPolicy` 在代理态到真实态的 frame 变化上被调用，结果仍为 `TransitionKind::Instant`；不新增第二套动画接口。
- [x] Focus Owner、Window Chain、Slot Profile 与 `StandInPresentationSpec` 无改动；不新增 activate/raise/make-key 调用。
- [x] 测试先红后绿；`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 全绿。
- [x] `./scripts/test-system` 已如实运行并在票内记录既有 hotkey pass-through probe failure；cleanup 无残留，不把该失败冒充通过。

## Comments

- 本票只交付切换次序与过渡策略接缝；Spool 自有替身 NSWindow 的 `NSWindowAnimationBehavior::None` 由 02 交付。
- 真实窗口写入是 task-oriented AX 请求；“成功”指请求被接受并返回，不新增读回等待。
- 2026-11-22：实现并使用 `61c6c9eb` clean runtime commit 完成相关真机探针。`test-system` 的 hotkey pass-through 失败已在本票如实记录；未修改无关 hotkey 产品路径来强行转绿。

## Answer

已实现 settled 与 pointer-interactive 两条路径的 reveal-first 次序：`PlaceRealWindow` 的 AX frame 请求成功返回后，才撤销替身并注销截图；请求被拒绝时替身保留，`LayoutPassReport` 记录 rejected write。既有 `TransitionPolicy` 仍是唯一过渡 seam，默认 `InstantTransition` 不变；本票没有修改 Focus Owner、Window Chain、Slot Profile 或 presentation spec。

### TDD

先加入 settled reveal-first 测试并得到预期红色：

```text
reveal-first ordering: ["read:frame:5300103", "read:limits:5300103", "standin:dismiss:5300103", "write:5300103"]
test result: FAILED. 0 passed; 1 failed
```

随后最小实现分成 cover/prepare 与 reveal/finish 两段；补充 settled 拒绝、interactive 次序、interactive 拒绝和 injected policy 测试，最终 `spool-domain` 183 tests PASS。

### Deterministic verification

| Command | Result |
| --- | --- |
| `cargo test --workspace` | PASS；沙箱内 lifecycle tests 报 `daemon never became live`，按失败簇在沙箱外重跑 3/3 PASS 后完整套件 PASS |
| `swift test --package-path .` | PASS，15 tests / 3 suites |
| `./scripts/check` | PASS，workspace/document contracts passed |
| `./scripts/test-fast` | PASS |
| `./scripts/test-contract` | PASS |
| `./scripts/test-e2e` | PASS，Rust-only lifecycle E2E checks passed |
| `./scripts/build` | PASS，staged Swift App + Rust daemon |
| `./scripts/test-system` | **FAIL**，见下方证据边界；cleanup PASS |

### Real-machine verification

Runtime commit：`61c6c9eb2d8a12f3d5136674b406ec27d189de7f`，`dirty=false`。

- `./scripts/feature-preflight --json`：macOS 27、arm64、Accessibility PASS、Screen Recording PASS、2 个普通 Space；单显示器导致 `multi_display` 与 `display_move_targets` BLOCKED。
- Core run `20261122T173928-44411`：suite FAIL；11 PASS、4 FAIL、4 BLOCKED。与本票相关的 `RM-WRITE-001` 6.199s PASS、`RM-CAPTURE-001` 6.398s PASS、`RM-RECON-001` 11.581s PASS、`RM-RESTORE-001` 80.416s PASS。
- 独立 `RM-CAPTURE-001` run `20261122T174541-47052`：PASS，6.313s，证据 `screencapturekit-window-176686.png`。
- Core 的 4 个 FAIL 均不是本票修改路径：`RM-PERF-002` second drag latency 539.059917ms；`RM-PERF-003` reconcile 未保持静默；`RM-INPUT-001` 与本票 `test-system` 相同的 hotkey pass-through 失败；`RM-FOCUS-001` float focus fallback 落到 Tiling。
- 4 个 BLOCKED 为 `RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-DISPLAY-004`，原因均为当前只有一块显示器。

### Evidence boundaries

`./scripts/test-system` 连续两次失败于既有 hotkey probe：

```text
system_probe=failed reason=extra modifier was not an exact-match miss: actions=[Reconcile] downstream=0
system probe cleanup: no orphaned daemons, helpers, or temporary bundles
```

把额外 modifier 从 Shift 换成 Command 仍得到同一失败，说明不是单一 Shift fixture；该实验已撤回，未混入本票实现。Domain exact-match 测试与 `test-system` 的其它阶段未指出本票代码问题，但在 probe 修复前不能声称 `test-system` 全绿。

本票只证明调用次序、拒绝保留和策略 seam；替身 NSWindow animation behavior 属 02，人眼无闪烁结论属 03，均未提前写成 PASS。
