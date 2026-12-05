# 03 — `spool-daemon`：hover 串联、遮挡后的光标与显形、drag 高亮

Status: ready-for-agent
Blocked by: 01, 02
Requires: none

Type: task

## 目标

把 Ticket 01 的状态机真正接进 daemon 的指针处理路径：

- 指针在**未被遮挡**的热区像素内 → 分割线 Hover 并显示方向对应的 resize 光标。
- 指针移出 → 120ms 后回 Idle，光标恢复箭头。
- 按下并拖动 → Dragging 高亮；松开 → 按 hover 与否回 Hover / Idle。
- 热区被完全遮挡 → 不显形、不变光标、点击穿透给上方窗口。

## 背景

Ticket 01 提供了纯状态机（`SplitDividerHover`、`SplitDividerState`）与几何
（`split_handle_placements`、`SplitHandlePlacement::visible_rects` / `reveals_at`），
Ticket 02 提供了三态绘制。daemon 侧现在还只有拖动路径：
`crates/spool-daemon` 处理 `PointerEvent` 时用 `split_handle_at` 判定命中并驱动
`SplitHandleDrag`，但没有「hover 显形」与「遮挡后不显形」的裁决，也没有把
`SplitDividerState` 传给平台。

现有的可直接复用件：`crates/spool-domain/src/slot_drag/occlusion.rs` 的遮挡差集，
以及 Slot Drag Handle 的 `Slot Handle Presenter` 那套「读不到指针就 fail-closed」的做法。

## 修复

- daemon 持有 `SplitDividerHover`，在每次指针移动事件上：
  1. 用 `split_handle_at` 找命中的 placement；
  2. 判断 `reveals_at(point, occluders)`——遮挡列表按 WindowServer hit-test 顺序填入
     （浮窗与普通窗口都算遮挡）；
  3. 把 verdict 喂给 `pointer_moved(inside, now)`，并对所有非命中分割线喂 `false`。
- 每趟 Engine Loop 用 `advance(now)` 推进退出计时；`now` 取自事件时间，不在消费事件时
  再读一次系统时钟（ADR-0014）。
- 鼠标按下时 `set_dragging(true)`，松开时 `set_dragging(false)`；Space 切换、暂停、
  tiling off、placement 消失时 `reset()`。
- 光标：`PointerCursor::for_handle` 的结果只在 `reveals_at` 为真时安装；否则保持箭头。
- 把 `SplitDividerState` 传给平台侧三类状态绘制入口（Ticket 02 的 API）。
- 读不到指针或窗口顺序时 fail-closed：不显形、不装光标、不吞点击，发一条
  `com.spool` / `desktop` category 的诊断。

## 测试范围

```shell
cargo test -p spool-daemon
cargo test -p spool-domain
cargo check --workspace
```

覆盖：

- 指针进入未被遮挡的热区 → 立即 Hover（同一事件）。
- 指针离开 → 119ms 仍 Hover、120ms 回 Idle。
- 指针在热区但被浮窗完全遮住 → 保持 Idle，且不下发光标。
- 热区被遮一半 → 未遮的一半仍能 Hover 与拖动。
- 拖动期间上升沿一次 → Dragging 保持到松开；松开后回到 Idle。
- Space 切换 → `reset`，不把上一 Space 的 hover 状态带到新 Space。
- 读不到指针 → fail-closed 并记一条 `desktop` 诊断（用 spi/testkit fake 驱动）。

## 真机验收

1. 鼠标划过接缝，分割线立刻出现、离开后约 120ms 消失，光标在热区内是左右/上下缩放形。 `待人工验收`
2. 浮窗压住整条接缝时，划过接缝不出现线条、光标不变化、点击落在浮窗上。 `待人工验收`
3. 浮窗压住半条接缝时，未遮的一半仍能显形、能拖；拖动时线条高亮。 `待人工验收`
4. 按住拖动穿越 Space 切换（Cmd+Tab 或切 Space），手势中止且不把状态带到新 Space。 `待人工验收`
