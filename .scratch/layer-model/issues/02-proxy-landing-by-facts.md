# 02 — Proxy 结束状态由事实决定

Status: ready-for-human
Blocked by: 01 — 通用 Proxy 窗口骨架
Requires: none

Type: task

## 用户可见结果

一次替身呈现结束后，不再无条件撤下代理：如果目标位置**能**显示真实窗口，代理照旧消失；如果**不能**（目标 Space 不可见、frame 不在屏内、窗口最小化/隐藏、写入失败或读不到事实），代理继续占位，用户看到的是替身/占位而不是桌面空洞。行为差异只在「真实窗口无法显示」的分支上出现。

## 要做的

1. **领域判定**（`crates/spool-domain`）
   - 新增纯函数与结果枚举（建议 `StandInLanding { Hide, KeepShown }`）：输入为
     - `LiveWindow` 的 `frame` / `is_minimized` / `is_hidden`（`crates/spool-domain/src/window.rs:24-39`）；
     - `spaces_of_window` 的 live 读数（`crates/spool-domain/src/ports.rs:434`）与 Visible Space 集合；
     - owner display 的 `visible_frame`（`crates/spool-domain/src/display.rs:12-16`）；
     - 本次写入结果：`Written` / `Rejected` / `ApplicationClamped`（`crates/spool-domain/src/layout.rs:91-110` 的 `LayoutWindowReason` / `LayoutWindowStatus`）。
   - 复用 `frame_is_visible`（`crates/spool-domain/src/restore.rs:183-190`），不新写第二套屏内判据。
   - 规则按模型：全部事实说「能」才 `Hide`；任一说「不能」或任一读取返回 `Err`/`None` → `KeepShown`。读不到事实按「不能」处理，不静默当作成功。
2. **daemon 接缝**（`crates/spool-daemon`）
   - `ManagedStandIns`（`crates/spool-daemon/src/standin_host.rs:100-130`）注入 `WindowReading` 与 `DisplayAndSpaceReading`（组合根在 `crates/spool-daemon/src/lib.rs:228-240` 附近）；新增 `settle(window_id, write)`：判定 `Hide` → 现有隐藏路径；`KeepShown` → 保持 `Shown`，必要时用缓存内容更新 frame。
   - 把「呈现结束」的调用点改成 `settle`，把「对象消失/移动 Space/暂停」保留为 `dismiss`。至少审计并分类：
     - `dismiss_pending_maximize_standin`（`crates/spool-daemon/src/engine_host.rs:1215-1221`）；
     - container move 后的 `dismiss`（`engine_host.rs:2386`）；
     - Space 归属变化后的 `dismiss`（`engine_host.rs:3863`）；
     - layout/reconcile 中由布局报告产生的 stand-in 撤销。
   - 在 `## Answer` 里给出「调用点 → settle/dismiss → 理由」表，不能只改一半。
   - 写入结果从 `LayoutPassReport` 的窗口结果取；不要把「读不到」记成成功。
3. **平台**
   - `SystemStandInPresenter` 增加 `settle`/`keep_shown` 的可观察实现（复用 01 的 `ProxyWindow`），不新增窗口类型。
   - `Hidden` 与 `Shown` 的切换只改属性与 order 状态，不重建窗口（Space 错位例外见 01 与 ADR-0024）。

## 验收

- [ ] 纯函数表驱动测试覆盖四个事实维度：Space 不可见、frame 屏外、最小化、隐藏、写入拒绝、`ApplicationClamped`、live frame 与目标不符、读取失败；只有全「能」得到 `Hide`。
- [ ] 读取失败与 `None` 一律 `KeepShown`；有专门断言，防止「静默通过」。
- [ ] daemon 测试用 fake 端口断言：`KeepShown` 路径不调用 `presenter.dismiss`，`Hide` 路径调用；代理窗口不重建。
- [ ] 对象消失、Space 移动、暂停、shutdown 仍走 `dismiss`/`retire`，不因 `settle` 而留下永不消失的代理。
- [ ] 现有替身/布局/reconcile 测试通过；调用点分类表写入 `## Answer`。
- [ ] `./scripts/check` 通过。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-daemon
cargo test -p spool-platform
./scripts/check
```

## 真机项

- [ ] 待人工验收：目标窗口在另一 Space / 最小化 / 屏外时，结束呈现后代理仍占位；真实窗口恢复可显示后下一次呈现正常隐藏。（归入 07 执行，本票保持未勾选。）

## 执行说明

从干净 worktree 起步；只跑相关 crate。不要顺手改动画路线（#109）或画板层级。若发现某个 `dismiss` 调用点无法用现有事实判定，记录为 `KeepShown` 并在 Answer 说明，不要猜。

## Answer

实现结果：领域纯函数决定落点，daemon 在「呈现结束」处按事实 `settle`，平台把 `Hide` 实现成保留实例的 `orderOut`。

### 领域

`crates/spool-domain/src/standin.rs`：

- `StandInLanding { Hide, KeepShown }`
- `StandInWrite { Written, Rejected, ApplicationClamped }`，`StandInWrite::from_layout_status` 从 `LayoutWindowStatus` 映射（`Skipped(ApplicationClamped)` 单独成支，其余 Skip/Reject 一律 `Rejected`，因为「没有写入」不是「窗口已到位」）。
- `StandInLandingFacts { live, target, window_spaces, displays, write }`，每个读取都是 `Option`，`None` = 读不到。
- `stand_in_landing(&facts)`：写落地 → live 可读且未最小化/隐藏 → live frame 与 target 在容差内 → owner display 存在且 target 落在其 `visible_frame`（复用 `restore::frame_is_visible`）→ 目标 Space 在当前 Visible Space 集合中（复用 `display::visible_space_for_window`）。任一不成立（含读取失败）即 `KeepShown`。

### 调用点分类

| 调用点 | 走向 | 理由 |
| --- | --- | --- |
| `engine_host.rs` `settle_pending_maximize_standins`（原 `dismiss_pending_maximize_standin`） | **settle** | 真正的「一次呈现结束」：Maximize pass 写成功真实窗口后保留一帧的 cover。写入结果取自 `LayoutPassReport.window_results`；`KeepShown` 留在待办表、下一 tick 用最新写入结果重试。 |
| `engine_host.rs:2386` container move 后 | dismiss | Space 归属改变，代理必须在新 Space 重建（ADR-0024）。 |
| `engine_host.rs:3863` Space 归属变化 | dismiss | 窗口离开本 Space，原代理绑定失效。 |
| `engine_host.rs:4965` `commit_rule_move` | dismiss | 规则把窗口移到另一个 Space。 |
| `engine_host.rs:5554` 规则 undo | dismiss | 窗口移回，源 Space 代理过期。 |
| `engine_host.rs:6287` `forget_windows_from_other_spaces_and_dismiss` | dismiss | 同上，Space 归属变化。 |
| `reconcile.rs:259` appeared-window park 写入被拒 | dismiss | 停放写入失败：cover 没有有效目标，真实窗口仍停在打开位置，继续占位反而制造空洞。 |
| `reconcile.rs:647` / `engine_host.rs:930` `dismiss_all` | dismiss | 暂停 / Stage Manager 暂停，没有进行中的呈现。 |
| `standin_space.rs:388` `dismiss_misplaced_standin` | dismiss | Space/frame 错位，显式销毁后重建（ADR-0024）。 |
| `standin_space.rs:481` rebuild 前 | dismiss | 重建前退休旧实例。 |
| `standin_host.rs` `retain_presented` | dismiss | 对象不再受管 / 平铺关闭。 |
| shutdown `dismiss_all` + `retire_all` | dismiss / retire | 显式拆除。 |

### 平台

`SystemStandInPresenter::settle`：`Hide` → 关闭菜单、丢弃替身内容、`ProxyRegistry::hide`（`orderOut`，保留实例与窗口号）；`KeepShown` → `keep_shown`（不重建、不重新 order-in，避免 ADR-0024 的 Space 重绑）。`dismiss` 仍是 retire，Space 重建路径不受影响（票 01 的边界保留）。

### 与票面取舍

- `dismiss` 保持 retire（票 01 的 Answer 明确把「常驻化」留给后续 Space 重绑工作）；`settle` 的 `Hide` 是第一条走 `hide` 的生产路径，因此「替身结束」不再销毁窗口，而「对象消失 / Space 移动 / 暂停 / shutdown」仍销毁。
- `KeepShown` 不重放 `present`：cover 的 frame 与内容已由上一次 `present` 写好，重放只会多一次 `orderFrontRegardless`（且对非 `CanJoinAllSpaces` 代理有重绑风险）。「必要时更新 frame」在本次唯一的 settle 调用点不成立，故实现为空操作；若将来有调用点在结束前改过目标，应在那里显式 `present`。

### 验收

- [x] 纯函数表驱动覆盖：Space 不可见、frame 屏外、最小化、隐藏、写入拒绝、`ApplicationClamped`、live frame 与目标不符、读取失败；仅全「能」为 `Hide`（6 个测试）。
- [x] 读取失败与 `None` 一律 `KeepShown`，有专门断言（`unreadable_facts_are_never_read_as_success`、`a_space_no_display_lists_keeps_the_proxy_shown`）。
- [x] daemon fake 断言：`KeepShown` 不调用 `presenter.dismiss` 且不重新 present（窗口不重建），`Hide` 调用 `presenter.dismiss`（`settle_hides_...`、`settle_keeps_...` 表驱动 11 例）。
- [x] 对象消失、Space 移动、暂停、shutdown 仍走 `dismiss`/`retire`（上表，调用点未改）。
- [x] 现有替身/布局/reconcile 测试通过；调用点分类表见上。
- [x] `./scripts/check` 通过（`scripts/check-workspace` 的 domain façade 期望同步为多行 `pub use standin::{`）。
- [ ] 待人工验收：目标窗口在另一 Space / 最小化 / 屏外时，结束呈现后代理仍占位；真实窗口恢复可显示后下一次呈现正常隐藏。（归入 07，本票保持未勾选。）
