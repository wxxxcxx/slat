# 优雅退出把每个平铺窗口缩窄 2×水平 padding

Id: 05
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [运行期状态与实现对账](../map.md)
Blocked by: none

## Question

实测发现：每次**优雅退出/重启**，每个平铺窗口都被缩窄恰好 `2 × horizontal_padding`（本机 8px），单调、无下界、空闲不漂。本票追这条写入的来源、判定它是否属于既有政策，并给出修复与"在旧代码上失败"的证据。

完整实测记录（环境、步骤、原始数字）见 [窗口管理实测](../../../reviews/window-management-live-test-2026-09-19.md) 的 Defect 2。

## 证据（2026-09-19）

**退出路径本身就在缩窗口**，与启动重建无关。守护进程停止后、没有任何 spool 进程时测量原生宽度：

| window | 守护进程运行时 | 优雅停止后 |
| --- | --- | --- |
| 70657 | 1382 | 1374 |
| 65453 | 832 | 824 |
| 143 | 534 | 526 |

同一实验在 `main`（`8557b66`）上复现：1374→1366、824→816、526→518。**不是本分支特有**。

连续重启逐次下移同样的 8px：

```
730,1414,864,566,1318,1086
730,1406,856,558,1310,1078
730,1398,848,550,1302,1070
```

空闲 30s（t+0/5/15/30 四次读数）值不变 —— 不是持续漂移，只在退出时发生。

保留槽宽与窗口真实原生宽度始终相差恰好 `2 × padding`（槽 566 / 原生 558），这是 [24 号票](../../declarative-state/issues/24-floating-windows.md) 已定的逻辑↔原生换算，**本身不是缺陷**。

系列中有一次重启漂移为 0，所以**不是完全确定性**；区分"竞态"还是"恒定"需要重复计数，列在待办。

## 机制（强指向，未端到端证实）

窗口后端里两个坐标空间并存：

- `Window::frame()` / `update_frame()` 回答**已 padding** 空间（原生矩形四边外扩 `WindowPadding`）；
- `set_frame(target)` 收**已 padding** 空间，写原生时取 `origin + padding`、`size - 2 × padding`（`set_ax_position` / `set_ax_size`）。

启动快照在 spawn 时捕获，**早于** `apply_window_defaults` 施加 padding，所以 `LaunchWindowSnapshot.frame` 是**原生**矩形。退出时 `restore_launch_windows` 把它喂回 `set_frame`，后者按已 padding 解释 —— 于是原点外扩 padding、尺寸内缩 `2 × padding`。

为什么既有守卫看不见：读回也在已 padding 空间，写入在那里看起来是完美 no-op（原点位移与尺寸收缩正好抵消），`restore_frame` 的 `target == current` 比较成立，而 OS 矩形已经变窄。

这也解释了为什么只有启动期窗口漂移：运行期窗口没有快照，走 `current` 分支。

**未证实的两点**：

1. 为什么**保留的列宽意图**也每次掉 8、而不是退出写入后存活 —— 需要把新进程里 `refresh_column_width_defaults` 与 `apply_window_defaults` 的次序追一遍；
2. 那一次零漂移是不是竞态，竞的是什么。

## 为什么没有测试拦住

`cowfish` 的 mock 把帧存在**单一空间**里、padding 恒为 0（`src/tests/mocks.rs` 的 `mock_window` 直接 `window.frame = frame`，无 `padded_frame` 换算），所以这类"两个空间不一致"在 mock 上不可见。

`main` 的 `ddd6d3` 已经引入 `manager::padding`（`padded_frame` / `native_frame` / `native_origin` / `native_size`）并让 mock 存原生帧、经换算回答 padded view，注释明写 *"a mock holding `IRect` cannot reproduce this class of bug"*。**方向正确但没覆盖退出路径**：`main` 实测仍然漂移，说明 `restore_launch_windows` 的快照/写入空间仍未对齐。

## 待办

1. 确认机制：在启动捕获点与退出写回点各记录一次 frame 的空间归属，证明是"原生当 padded 用"。
2. 决定修法。倾向：让快照与 `set_frame` 同空间 —— 要么捕获时就存 padded（`padded_frame(native, padding)`），要么退出时先 `native_frame(...)` 再写。取哪个取决于"快照语义是启动帧还是可写目标"，需按 [ADR 0010](../../../adr/0010-runtime-state-rebuilt-from-rules.md) 的意图/观测边界定。
3. 解释保留列宽为何同步下移，判断是否与本条同源。
4. 重复计数，判定零漂移那次是否竞态。
5. 补一条会在旧代码上失败的测试。`main` 的 padding 感知 mock 是合适基座；若本分支要测，需要先把它移植过来（或等价地在 mock 的 `set_frame`/`update_frame` 边界做换算）。

## 边界

- 不改 [24 号票](../../declarative-state/issues/24-floating-windows.md) 已定的逻辑↔原生换算语义；本条只修"快照与写入空间不一致"。
- 不动准入闸门、不引入新落盘。
- 退出时"不写执行进度"的既有政策（[ADR 0010](../../../adr/0010-runtime-state-rebuilt-from-rules.md)）不变。

## 验证契约

`cargo fmt --all --check`；`cargo clippy -p spool --all-targets`（默认与 `--no-default-features --locked -- -D warnings`）；`cargo test -p spool`；切片边界跑 `cargo test --workspace --locked`。修复处附"在旧代码上失败"的证据：至少一条断言"退出+重启后原生宽度不变"。

## Resolution

已由提交 `f466e9a`「Decide exit restore in the native coordinate space」修复（2026-09-27），验收记录见 [refactor-acceptance-2026-09-25](../../../reviews/refactor-acceptance-2026-09-25.md) 的 F1。

修法与票中待办第 2 条的第二种选择一致：整个恢复决策在**原生空间**进行，只在 `WindowApi` 边界做一次换算（写入 `padded_frame(target, padding)`，读回 `native_frame(frame, padding)`），因此 `target == current` 的比较也在同一空间成立，票中描述的"两个空间不一致导致守卫看不见"不再存在。

回归测试：`exit_preserves_native_frame_with_nonzero_padding`、`exit_reports_the_native_startup_frame_in_the_padded_space`（去掉修复即失败，宽度差恰好 2×padding）。`exit_restore::` 共 22 条全过。

票中待办 1、3、4 未再单独追查：机制已按提交信息确认，保留列宽的同步下移随同一修复消失，零漂移那次未复现。
