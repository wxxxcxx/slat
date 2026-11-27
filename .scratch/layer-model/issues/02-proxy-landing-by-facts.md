# 02 — Proxy 结束状态由事实决定

Status: ready-for-agent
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
