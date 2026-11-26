# 01: 保留跨 Space 替身生命周期、上一帧即时显示与无回读收敛

**需要构建：** Space 切换时不销毁、不 dismiss 替身窗口，按 Space 归属由系统隐藏/显示；切回原 Space 时立即显示上一帧，后台截图返回后就地替换；仅在真实窗口消失、被还原（含切到 Floating / 跨 Space 移出）或平铺关闭时 dismiss；写入后不做回读，收敛交给 dirty 触发的 reconcile 重复幂等写入。

Blocked by: none

Requires: none

Status: resolved

Type: task

- [x] `SystemStandInPresenter` 替身窗口保持 `Transient | IgnoresCycle`、非 `CanJoinAllSpaces` 的单 Space 归属，Space 切换时不销毁、不 dismiss 替身窗口，由系统随所属 Space 隐藏/显示。
- [x] `EngineHost::reconcile_membership` 对非当前 Space 使用 `LiveWindow::is_layout_writable_ignoring_on_screen`，不因非活动 Space 窗口 `is_on_screen == false` 而移除树成员或误触发 `dismiss`。
- [x] `ManagedStandIns::set_visible_windows` 在离开 Space 时暂停后台抓图 worker 注册并屏蔽不可见期间的事件呈现（保留替身与上一帧截图）；切回 Space 时原替身立即显示上一帧，同时以新 generation 恢复后台抓图并在 `Ready` 返回后就地替换。
- [x] `dismiss` / `dismiss_all` 仅在真实窗口消失（关闭/最小化/隐藏/全屏/跨 Space 移走）、被还原（`PlaceRealWindow` 或切到 Floating）或平铺关闭（`Toggle` off / Stage Manager 暂停 / shutdown）时调用；`retain_managed_standins` 只保留平铺窗口集合，切到 Floating 与关闭平铺时先发出真实窗口恢复写入再撤销替身。
- [x] 删除 `snapshot_worker::finish_resize` 的 500ms `live_window` 轮询回读；交互布局恢复写入被拒绝时不提前覆写 `LayoutMemory`，收敛由 dirty 触发的 reconcile 重复幂等写入完成。
- [x] 全量确定性验证（`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`）全部通过。

## Comments

- 依据 `AGENTS.md` 与 `docs/agents/real-machine-regression.md`，真机测试不在本次提交前自动运行；真实桌面观察项已登记到 [02 — 真机观察跨 Space 替身隐藏/显示与上一帧恢复](02-observe-standin-space-lifecycle.md)（`ready-for-human`，`待人工验收`）。

## Answer

已完成跨 Space 替身生命周期与无回读幂等收敛实现：

### 核心改动

1. **Space 切换不销毁、不 dismiss 替身窗口（按 Space 归属系统隐藏/显示）**
   - [window.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-domain/src/window.rs)：新增 `LiveWindow::is_layout_writable_ignoring_on_screen`，并与 `is_layout_writable` 共享正常层/未最小化/未全屏/未隐藏谓词。
   - [engine_host.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-daemon/src/engine_host.rs)：`reconcile_membership` 对非当前 Space 改用 `is_layout_writable_ignoring_on_screen`，避免真实 macOS 上非活动 Space 窗口 `is_on_screen == false` 触发误移除和误 `dismiss`；`sync_visible_spaces`、`switch_space_target`、`focus_display_target` 均同步更新可见替身窗口集合。
   - [system_standin.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-platform/src/system_standin.rs)：通过单元测试 `standin_collection_behavior_binds_to_single_space_without_all_spaces` 固定 `Transient | IgnoresCycle` 与 `!CanJoinAllSpaces` 的单 Space 归属。

2. **切回来用上一帧立即显示，后台截图回来再替换**
   - [standin_host.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-daemon/src/standin_host.rs)：`ManagedStandIns` 维护 `visible_windows`、`active_worker_targets` 与 `last_screenshots`。离开 Space 时 `set_visible_windows` 仅注销后台抓图 worker 并递增 generation（拦截不可见期间的延迟事件与 `orderFrontRegardless`），不销毁、不 `dismiss` 替身窗口；切回 Space 时保留的替身窗口直接由系统显示上一帧（`StandInContent::Snapshot(None)` 在已呈现窗口上不重新解码并保持 `snapshot_view` 内容），同时以新 generation 重新注册后台 worker，新截图返回后在 `drain_events` 中就地替换。

3. **`dismiss` 仅限真实窗口消失 / 被还原 / 平铺关闭**
   - [known_spaces.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-domain/src/known_spaces.rs)、[engine.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-domain/src/engine.rs)：新增 `tiling_window_ids` projection。
   - [engine_host.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-daemon/src/engine_host.rs)：`retain_managed_standins` 仅保留 `tiling_window_ids()`；跨 Space 移出（`move_focused_container_to_resolved_space`、`forget_windows_from_other_spaces_and_dismiss`、`moves`）时销毁旧 Space 替身；`ToggleFloating` 切到 Floating 与 `Toggle` 关闭平铺时，先向已停放真实窗口发出恢复写入再 `dismiss` / `dismiss_all`。

4. **不做回读，收敛交给 dirty 触发的 reconcile 重复幂等写入**
   - [snapshot_worker.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-daemon/src/snapshot_worker.rs)：移除 `finish_resize` 内 500ms `sleep(10ms)` + `live_window` 回读轮询。
   - [layout.rs](file:///Users/W/Workspace/Personal/spool/crates/spool-domain/src/layout.rs)：`LayoutPass::apply` 在恢复写入被拒时保持 parked 状态不被覆写；`apply_interactive_layout_with_policy` 仅在写入成功时记录 `LayoutMemory`，失败留待下一帧或 dirty reconcile 幂等重发。

### 确定性验证（均于最终代码状态执行并通过）

- `cargo test --workspace`：PASS（23 个 `test result: ok.`，含 `spool-domain` 187 passed、`spool-daemon` 186 passed、`spool-platform` 42 passed + `spool-system-probe` 15 passed；日志 `/tmp/spool-cargo.log`）
- `swift test --package-path .`：PASS（15 tests / 3 suites；日志 `/tmp/spool-swift.log`）
- `./scripts/check`：PASS（fmt、clippy `-D warnings`、workspace checks、IPC schema、doc contracts、real-machine doc contracts、desktop test lock、feature preflight、14 hook tests 全通过；日志 `/tmp/spool-check.log`）
- `./scripts/test-fast`：PASS（日志 `/tmp/spool-test-fast.log`）
- `./scripts/test-contract`：PASS（Rust + Swift IPC contract checks；日志 `/tmp/spool-test-contract.log`）
- `./scripts/test-e2e`：PASS（22 项 Rust-only 与 staged `SpoolApp` E2E 检查；日志 `/tmp/spool-test-e2e.log`）
- `./scripts/build`：PASS（staged `.build/product/`；日志 `/tmp/spool-build.log`）

### 真机验收

- `待人工验收`（未在本次自动运行，见 [02 — 真机观察跨 Space 替身隐藏/显示与上一帧恢复](02-observe-standin-space-lifecycle.md)）。
