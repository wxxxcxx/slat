# 03: Maximize 生命周期退出与恢复矩阵

**需要构建：** Maximize 只在再次 Alt+Enter、被放大窗口关闭、daemon 重启或显示器拓扑变化时结束；每次结束都让窗口回到当前可用布局，且不留下永久屏外窗口。

**阻塞于：** 01: Managed Window 的 Alt+Enter Maximize toggle; 02: Maximize 期间新窗口 park 与 sheet 放行

**Status:** resolved

**Requires:** macos-27, accessibility, multi-display

**Evidence:** .scratch/maximize/lifecycle-evidence.json

## 依据与实现决策

- **退出投影。** `KnownSpaces` 继续是唯一持有瞬时 maximize 状态的地方。新增按 Space 的 `stop_maximize_in_space`、`maximizing_spaces` 与 `apply_layout_in_space`；生命周期事件可以直接结束已不可见的 Space，不需要先切换当前 Space，也不引入第二套恢复状态。
- **拓扑变化。** `DisplaysChanged` 只记录一次待处理意图；下一次 dirty reconcile 在 membership/layout 之前退出所有 `maximizing_spaces()`。每个 Space 用新 display inventory 中匹配它 (找不到则 active/first) 的 `visibleFrame` 重建链，再拉回该 Space 的临时停车窗口。不尝试复用旧最大化 frame。
- **关闭/隐藏目标。** 放大目标消失会按既有 chain removal/`forget_window` 规则清掉该 Space 的 maximize 状态；同一次 reconcile 的布局按当前链重建并拉回邻窗。隐藏或最小化目标与关闭一样走现有可见性/成员 reconcile，不新增仅 maximize 分支。
- **重启与 shutdown。** `EngineState::new` 从不恢复 maximize；启动布局与 `graceful_restore(managed, parked)` 使用现有 Layout Memory parked 投影，把 Maximize 临时停车的窗口拉回可见区。正常 shutdown 仍先 graceful restore 再 dismiss surfaces。
- **全局切换。** `tiling off` 在清空 Layout Memory 之前、Stage Manager pause 在既有清理之前，先经同一退出入口恢复所有 `maximizing_spaces()` 的目标与邻窗；应用隐藏/终止、Space 切换继续走既有生命周期路径。普通 Space 切换保留各 Space 的瞬时状态，返回该 Space 后仍可显式退出恢复。
- **拓扑读取失败。** display inventory 不可读时不清除 pending topology 意图，也不改写 Maximize 状态；下一轮 dirty reconcile 在读取成功后重试。
- **失败重试与 rescue。** 写入失败不等待、不回读，也不记录已应用 effect；退出后的真实 `ParkedRealWindow` 由下一轮 dirty reconcile 重试，`rescue` 继续通过 `parks_real_window` 跳过引擎自己 park 的窗口，不把它们当孤儿。

## Seam 与测试

- **domain seam：** `KnownSpaces`/`EngineState` 的 Space 级退出、全局 maximize Space 投影与指定 Space 布局；测试只观察 pass 报告、退出返回的 return frames，以及当前 Space 不被切换。
- **daemon seam：** `EngineHost` 的 `on_system_event` + `on_tick`、`execute`、`graceful_restore`、`rescue` 与重启后的 `start`；测试只观察屏内外 frame、Focus Owner、`parks_real_window`、交互/真实写入计数，不测私有字段。
- **不新增 fake 或第二个 host；不新增 CLI/RPC 命令。**

确定性覆盖包括：关闭/隐藏目标、daemon 重启、graceful restore、`visibleFrame` 重建、后台 Space、`tiling off`、Stage Manager pause、退出写入失败重试与 rescue 跳过自身 park；具体测试名见 `lifecycle-evidence.json`。

- [x] 关闭被放大窗口自动结束 Maximize，其他窗口与 Focus Owner 按现有 chain removal 规则恢复。
- [x] daemon 重启不保留 Maximize 状态；启动布局与 graceful restore 使被 park 的窗口回到可见可用区。
- [x] 显示器拓扑变化结束 Maximize，并按新 `visibleFrame` 重建当前链；不尝试复用旧最大化 frame。
- [x] Space 切换、Stage Manager pause、tiling off、应用隐藏/终止沿用既有生命周期路径，不新增第二套 Maximize-only 恢复逻辑。
- [x] 退出恢复失败继续由 dirty reconcile 幂等重试；rescue 不把 Maximize 临时停车误判为孤儿窗口。
- [x] 完整 deterministic suite（不含真机）通过。
- [ ] 真机 daemon 重启、display plug/unplug、窗口关闭与 Rescue/Restore 行为：待人工验收。

## Answer

已实现 Maximize 生命周期退出矩阵。`KnownSpaces` 新增按 Space 的 `stop_maximize_in_space`、`maximizing_spaces` 与 `apply_layout_in_space`，daemon 的 `exit_maximize_in_space` 用同一路径恢复目标与临时停车邻窗；`DisplaysChanged` 在下一次 dirty reconcile 的开头退出所有 Space 的 Maximize，并用新 `visibleFrame` 重建；显示器不可读时保留 pending 意图等下一轮重试。关闭/隐藏目标沿既有 chain removal；`tiling off` 与 Stage Manager pause 在既有清理之前退出所有 `maximizing_spaces()`；daemon restart 不保留状态，启动布局和 graceful restore 依据 Layout Memory parked 投影拉回窗口。退出写入失败不等待、不回读，仍由后续 dirty reconcile 幂等重试，rescue 继续跳过引擎自己的 park 记录。

确定性验证已在本轮 runtime 树上通过：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。新增 daemon 覆盖：`display_change_exits_maximize_before_rebuilding_the_current_chain`、`display_change_ends_maximize_in_every_space_not_only_the_current_one`、`display_change_exit_retries_after_the_display_inventory_becomes_readable`、`closing_the_maximized_target_restores_parked_neighbours_and_chain_focus`、`daemon_restart_does_not_reuse_maximize_state_and_startup_lays_out_all_windows`、`graceful_restore_moves_a_window_parked_by_maximize_back_on_screen`、`refused_maximize_exit_restore_is_retried_by_the_next_dirty_reconcile`、`toggling_tiling_off_restores_maximize_neighbours_before_dropping_layout_memory`、`toggling_tiling_off_exits_maximize_in_background_spaces_too`、`stage_manager_pause_after_maximize_restores_parked_neighbours_on_resume`、`stage_manager_pause_exits_maximize_in_background_spaces_too`、`returning_to_maximized_space_still_restores_its_layout_and_parked_windows`、`hiding_the_maximized_target_restores_parked_neighbours`；domain 覆盖 Space 级退出与 `maximizing_spaces()` 投影。

真机 daemon 重启、display plug/unplug、窗口关闭与 Rescue/Restore 行为未执行：`./scripts/feature-preflight --json` 报告 `accessibility` 与 `multi-display` 为 `BLOCKED`（字段名为 `multi_display`）。该验收框保持未勾选并标记 `待人工验收`；deterministic、scripted-desktop 与 E2E 结果不冒充真机 PASS。
