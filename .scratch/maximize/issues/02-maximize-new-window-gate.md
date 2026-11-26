# 02: Maximize 期间新窗口 park 与 sheet 放行

**需要构建：** 在 Maximize 期间，新出现的普通标准窗口立即被移出可见区；sheet、dialog 与保存/password 面板放行并保持可见，不抢走被放大窗口的焦点。

**阻塞于：** 01: Managed Window 的 Alt+Enter Maximize toggle

Status: resolved

**Requires:** macos-27, accessibility

**Evidence:** .scratch/maximize/new-window-gate-evidence.json

- [x] Maximize 期间新出现的 standard window 进入 offscreen park，不替换当前被放大窗口。
- [x] Maximize 期间出现的 sheet/dialog/system dialog 与打开/保存面板保持原 frame 并可交互。
- [x] 新窗口出现在其他 Known Space 或非 Visible Space 时不错误 park 当前可见 Space 的窗口。
- [x] 新窗口 park 失败不等待、不回读；下一轮 dirty reconcile 幂等重试。
- [x] 退出 Maximize 后，仍存在的这类窗口按当前链/profile 重建或回到浮动布局，不保留 offscreen effect。
- [x] EngineHost scripted AX facts 与 domain 分类测试覆盖标准窗口、dialog、sheet 和保存面板边界；不把顶层 AX subrole 字符串重新硬编码在 daemon 中。
- [ ] 真机 sheet/dialog/保存面板视觉与输入行为：待人工验收。

## Answer

Maximize 期间的新窗口 gate 已实现，分类与决策单点留在 domain。`LiveWindow` 新增原始 `AXIdentifier` 字段，`spool-platform` 读取 `AXIdentifier` 并填充；`spool_domain::maximize_window_disposition` 只消费 `LiveWindow` 事实，返回 `Park` / `LeaveVisible`：可 layout 写入、顶层 subrole 精确等于标准窗口时 park；`open-panel` / `save-panel`（大小写不敏感）优先放行；dialog、sheet、system dialog、空/不可读 subrole、suffix 变体以及不可写窗口保持可见。daemon 不再硬编码顶层 AX subrole 字符串，`is_standard_window()` 同时被 `is_tiling_eligible()` 复用。

布局趟次把新出现的 standard window 投影为既有 offscreen park；sheet/dialog/panel 记录 `Skipped(MaximizeWindowPassedThrough)`，不写入、不读回，也不记录 return frame。首次 park 写入前把 live frame 幂等写入 `MaximizeState.parked_return_frames`，已有条目不覆盖；写入被拒时窗口保持可见，Layout Memory 不记录完成的 park，下一轮 dirty reconcile 从同一目标重试。其他 Known Space / 非 Visible Space 的新窗口按既有 Space 成员关系处理，不进入当前可见 Space 的 park。退出时按当前 Window Chain/profile 重建已停放窗口；从未停放过的 sheet/panel 保留原 frame，已经真正停放过的窗口即使 subrole 后来读成 dialog/sheet 也按 recorded effect 拉回，不遗留 offscreen effect。Maximize 期间插入非目标窗口不改 Focus Owner，系统焦点短暂落到 sheet/panel 时也保留放大目标为 Focus Owner。

确定性验证在 runtime commit `fa2218599eba5c4b7d3eed783b4ab78e2e9193d1` 上通过：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。新增 daemon 测试包括 `maximize_parks_a_new_standard_window_but_leaves_sheets_and_file_panels_visible`、`maximize_does_not_park_a_new_window_that_belongs_to_an_invisible_known_space`、`maximize_retries_a_refused_new_window_park_without_reading_back` 与 `maximize_exit_restores_a_parked_window_even_if_its_subrole_later_reads_as_a_dialog`；domain 覆盖 `floating::tests::maximize_parks_standard_windows_and_leaves_auxiliary_panels_visible` 与 `layout::tests::maximize_layout_leaves_a_dialog_and_open_panel_visible`。

真机 sheet/dialog/保存面板视觉与输入行为未执行：`accessibility` 为 BLOCKED，该验收框保持未勾选并标记 `待人工验收`；deterministic、scripted-desktop 与 E2E 结果不冒充真机 PASS。
