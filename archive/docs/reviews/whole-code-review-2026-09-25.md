# 整体代码审查 — 2026-09-25

## 范围与结论边界

- 审查快照：`46e84f3e6b6bdbec7097b24b6c54fa504199265b`，分支 `wxxxcxx/cowfish`；按用户要求审查当前整体，不以某个历史 diff 为范围。
- 开始时已有 22 个已跟踪文档修改，以及未跟踪的 `open-items-2026-09-24.md`。这些内容保留，本次仅新增报告及索引入口。
- 分别审查 Standards（工程边界和文档一致性）与 Spec（现行行为合同）。合同来自 AGENTS、ARCHITECTURE、CONTEXT 及 ADR 0006/0007/0010/0013；不是对未提供的产品需求做推测。
- 重点阅读：启动/退出、Lua worker、IPC、平台调用边界、焦点和层叠、handover/reconciliation；另抽查命令准入/跨显示器转移、布局编辑、Bar 拖拽身份绑定和 inspection supervisor。整体范围不意味着逐行穷尽所有源码，也不构成发布验收。
- 本次没有启动、部署或重启 daemon，没有真机操纵窗口。两个缺陷通过现有 mock ECS harness 的临时回归复现；临时源码修改均已撤回，完整用例保留在附录。

## Standards

### S1 · P2 · Lua 初始化等待不可取消，卡住的脚本阻断正常退出

**位置：** `src/lua/worker.rs:202`；调用方 `src/ecs.rs:919`；任意脚本执行 `src/lua/runtime.rs:165`；退出链 `src/main.rs:130–152`、`src/reader.rs:93–121`。

**触发与影响：** `init.lua` 顶层执行 `while true do end`，或调用长期不返回的 C 模块。worker 在 `lua.load(source).exec()` 中无法完成加载，主线程无限阻塞于 `ready.recv_blocking()`，`setup_bevy_app` 不返回，事件循环也未启动。IPC 可以收到退出请求并把生命周期置为 Stopping，但无法解除这个等待；Ctrl-C 处理器同样仅入队 Exit。因此用户修正脚本后也不能依赖正在运行的 reload 系统恢复，正常退出缺少响应路径。

**依据：** AGENTS §2 把脚本视为耗时无界的用户代码，要求 worker 隔离避免阻塞事件处理。当前隔离保护了运行期 handler，但启动阶段同步等待重新引入了无界阻塞。这是可恢复性缺口，不是断言所有正常脚本都有问题。

**建议：** 初始化握手应可取消，让退出信号在 setup 阶段也能被处理；可设置明确的加载诊断期限。维持“配置/keybind 准备好后再启动”的顺序，不必简单地把现有等待删掉。取消的旧 worker 不得随后发布 keybind/config。Lua hook 无法中止阻塞的 C 调用，不能把它当作完整解决方案。

**验证：** 完整控制流核对，未运行故意阻塞的真实 daemon。后续回归应在隔离子进程中使用不完成的加载器，验证 quit/Ctrl-C 有界退出，以及延迟完成的加载器不会重新发布旧配置。

### S2 · P3 · 架构指南仍把已退役的持久化模型描述为现行设计

**位置：** `docs/ARCHITECTURE.md:603–604,661–662,683,717–719`。

资源表列出 `SpoolState` 和 `StatePersistence`；浮动几何段落声称保存 candidate；invariant 和流程图仍描述启动 import、周期/退出保存。当前 `src/`、`crates/` 已无这两个资源，而同文件 §6（688–696）及 ADR 0010 明确声明布局状态不持久化、没有候选文档和 import seam。此矛盾会误导后续实现和 review，让贡献者依赖不存在的生命周期。

**建议：** 一次清理资源表、流程图、import invariant 及相关旧版描述；保留 script state 与 session-local launch snapshot 的真实职责，不把它们误删为布局持久化。属于文档修订，本报告仅记录，没有改写这些段落。

**验证：** 当前文档交叉核对与源码符号搜索。不是将历史研究或已标 superseded 的 ADR 当成现行缺陷。

## Spec

### F1 · P1 · 退出恢复把原生快照当作带 padding 的目标，导致窗口缩窄

**位置：** `src/ecs/exit_restore.rs:300–320`；捕获链 `src/ecs/triggers.rs:1638–1646`；后续施加 padding `src/ecs/triggers.rs:1893–1898`；原生换算 `src/manager/windows.rs:967,996`。

**触发：** 启动时已存在的平铺窗口，在捕获快照后应用非零 padding，随后优雅退出。显示器仍存在、快照身份有效、窗口非全屏即可进入这条路径。

**实际行为：** 快照捕获时 padding 为 NONE，因此保存的是原生矩形；退出却直接把它传给接收 padded 坐标的 `set_frame`。后端再做 `origin + padding` 与 `size - 2×padding`，原生窗口四边内缩。返回的 padded readback 可与目标完全相等，所以恢复成功日志并不能证明原生帧正确。

**合同：** `LaunchWindowSnapshot` 的声明是 “exact pre-Spool frame”；`manager/padding.rs` 明确区分 Native 与 Padded，并声明 WindowApi 使用 Padded。当前恢复调用跨越了这两种空间而没有转换。

**本次复现：** 非零水平/垂直 padding 均为 4，启动原生帧 `(120,90)-(620,490)`，退出实际为 `(124,94)-(616,486)`。宽高由 `500×400` 变成 `492×392`；附录 A 的首个 padding 断言通过，原生帧断言失败。现有默认退出用例未覆盖非零 padding。

**建议：** 将启动快照明确保留为 Native，在原生空间选择/约束恢复帧，再用退出时的实际 padding 转成 WindowApi 目标；或者提供明确的 native restoration 接口。不要对已是 Native 的快照再调用 `native_frame`，那会再缩一次。新窗口无快照的 current 分支也需明确坐标空间，避免与快照分支混用。小型 NativeFrame/PaddedFrame 类型是可考虑的防误用措施，不要求全面几何重构。

**已有记录：** 与 [runtime-state 05](../wayfinding/runtime-state/issues/05-exit-restore-padding-space.md) 同一缺陷，不重复建票。本次把“机制强指向”推进为当前代码 mock 可复现；旧票对本分支 mock 没有 padding 换算的描述已过时，当前 `src/tests/mocks.rs:207–224` 已区分两种空间。本次未复测真机多次重启或解释旧实验的偶发零漂移，也不据此关闭该票。

### F2 · P2 · 已完成的焦点请求永久阻断自动层叠修复

**位置：** `src/ecs/focus/stacking.rs:213–214`；请求终态 `src/ecs/focus.rs:350,410,451`；已有 pending 筛选 `src/ecs/focus.rs:156–160`。

**触发：** 明确聚焦请求完成后，再改变布局列顺序或发生原生焦点变化。

`reconcile_tiled_stacking` 将 `snapshot.requested.is_some()` 视为仍在等待聚焦。但 coordinator 会保留最后一次请求作诊断，确认只把 outcome 改成 Confirmed；Yielded/Invalidated 也不会清空 Option。自第一次请求被保留起，这个自动协调系统持续提前返回，直到 coordinator 重建。明确 RaiseWindow 路径仍可工作，因此问题容易被显式抬升掩盖。

**合同：** `docs/ARCHITECTURE.md:668–674` 要求从 confirmed focus 和 retained layout 推导层叠。已经终结的请求不是尚待确认的焦点，也不是这里应持续阻断的条件。

**本次复现：** 五窗口、聚焦窗口 2；先执行并断言 FocusWindow 的 outcome 为 confirmed，再交换第 0/4 列。既有层叠合同预期抬升 `[0,3,2]`，实际为 `[]`。附录 B 复现失败；已有 `layout_reordering_updates_stacking_without_a_focus_change` 不先发聚焦命令，因此仍能通过。

**建议：** 使用 `requested_entity().is_some()` 或封装的 pending 谓词，继续保留 resolving 闸门与终态诊断。回归应覆盖 Confirmed/Yielded/Invalidated 后恢复协调，以及 Accepted/Blocked/Unconfirmed 仍被正确阻断。本次没有修改实现，也没有宣称已完成原生 z-order 验收。

## 验证记录

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --check`（原始源码） | 通过 |
| `cargo test -p spool`（原始源码） | 1294 passed，0 failed，2 ignored；测试执行 13.46s |
| `cargo clippy`（默认 features） | 通过 |
| 临时回归 A | 如预期失败：原生窗口宽高各缩小 8 |
| 临时回归 B | 如预期失败：确认后的自动层叠请求为空 |
| 撤回临时测试后 `git diff -- src` | 空，无源码修改 |

这里的通过仅代表既有自动化检查；两个补充用例证明其覆盖不足。没有运行完整 workspace 测试、无 Lua feature 矩阵或真机验收。未把旧报告中未核实的手势、热插拔、native-tab 扩展矩阵直接升级为本次已证实缺陷。

## 后续工作边界

1. 将附录 A 纳入退出恢复修复，沿既有 05 号票推进，补多次启停真机验收。
2. 修正 F2 的 pending 判定并保留终态覆盖。
3. 对 S1 设计可取消的启动握手及隔离测试。
4. 清理 S2 的现行架构描述。

以上是建议，不代表已实施修复。没有将“模块较大”、无量化依据的性能猜测或所有可能的代码气味列成缺陷。

## 附录 A：退出恢复最小回归

临时追加到 `src/tests/exit_restore.rs`，执行 `cargo test -p spool review_exit_preserves_native_frame_with_nonzero_padding`。测试已撤回，以下代码用于后续修复复现。

```rust
#[test]
fn review_exit_preserves_native_frame_with_nonzero_padding() {
    let startup_frame = IRect::new(120, 90, 620, 490);
    let mut params = crate::config::WindowParams::new(".*", None);
    params.horizontal_padding = Some(4);
    params.vertical_padding = Some(4);
    let config: crate::config::Config = (crate::config::MainOptions::default(), vec![params]).into();
    let mut harness = TestHarness::new().with_config(config).with_window(0, |window| {
        window.frame = startup_frame;
    });
    harness.pump_frames(10);
    assert_eq!(harness.mock_state.applied_horizontal_padding(0), Some(4));
    exit_spool(&mut harness);
    assert_eq!(harness.mock_state.actual_window_frame(0), Some(startup_frame));
}
```

失败结果：

```text
left:  Some(IRect { min: IVec2(124, 94), max: IVec2(616, 486) })
right: Some(IRect { min: IVec2(120, 90), max: IVec2(620, 490) })
```

## 附录 B：终态焦点请求最小回归

临时追加到 `src/tests/stacking.rs`，执行 `cargo test -p spool review_completed_focus_must_not_disable_stacking`。测试已撤回。

```rust
#[test]
fn review_completed_focus_must_not_disable_stacking() {
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(2);
    harness.pump_frames(20);
    harness.world().write_message(Event::action_requested(crate::commands::Action::FocusWindow { window_id: 2 }));
    harness.pump_frames(20);
    assert_eq!(harness.world().resource::<crate::ecs::focus::FocusCoordinator>().activation_diagnostics()["activation"]["outcome"], "confirmed");
    harness.mock_state.take_raise_requests();
    let mut strips = harness.world().query::<&mut LayoutStrip>();
    strips.single_mut(harness.world()).unwrap().swap(0, 4);
    harness.pump_frames(20);
    assert_eq!(harness.mock_state.take_raise_requests(), vec![0, 3, 2]);
}
```

失败结果（前面的 confirmed 断言通过）：

```text
left:  []
right: [0, 3, 2]
```

Standards：2 项，最高 P2（启动 Lua 无法取消）；Spec：2 项，最高 P1（退出改变原生尺寸）。
