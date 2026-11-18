# 03: 跨显示器移动的真实 follow 与测试分类

**需要构建：** `moveContainerToDisplay` 的方向和精确 DisplayID 路径都真实工作；`follow` 由实际系统焦点证明，测试分类在文档与 runner 中保持一致。

Blocked by: 01 — 隔离 WindowServer bridge 并保留精确移动结果

Requires: macos-27, accessibility, multi_display, active_multi_space, window_space_write, display_move_targets

Status: claimed

- [x] 方向目标根据实际显示器矩形解析，不假定副屏位于右侧。
- [x] `RM-DISPLAY-003` 同时覆盖方向与精确 DisplayID 的目标、follow 和恢复路径。
- [x] follow 后真实 AX focused window、目标 Space membership 与 daemon `focusedWindowID` 一致。
- [x] Floating Container、相对 geometry 和源 Space 恢复继续成立。
- [x] runbook 与 runner registry 对 `RM-DISPLAY-003` 的 execution class 一致。
- [x] Ticket 06 的 Answer 记录当前 run ID、自动验证范围与任何剩余人工边界。

## Answer

TDD 按红→绿推进了两个切片：

- 先为 system-probe 增加“源显示器在目标下方、目标在右侧时分别解析 Up/Right，并解析各自反向方向”的行为测试；红态为 `display_move_directions` 不存在，随后用 `spool_domain::adjacent_display` 对四个方向逐一解析并返回目标/恢复方向。
- 再为文档契约增加 `RM-DISPLAY-003` 分类检查；红态发现 runbook 仍把自动 core probe 放在 Human-required 章节，绿态将 case 移入 Core Cases，并在 runner/document 中统一为 `desktop-disruptive` + `accessibility` profile。

实现结果：

- `RM-DISPLAY-003` 从实时显示器矩形解析方向和反向恢复方向，不再硬编码 right/left，也不再假设副屏位于右侧。
- probe 先完成方向目标、follow、方向恢复，再用精确目标 `DisplayID` 和精确源 `DisplayID` 重复目标/follow/恢复。
- 每次 follow 都轮询真实 `SystemDesktop::focused_window()`、`spaces_of_window()` 与 daemon `status.focusedWindowID`，三者必须同时指向 helper 和期望 Space；不再以 daemon status 单独证明 follow。
- 每次目标 follow 后解析 `tree` payload，要求期望 Space 的 `floating` 数组包含且聚焦 `f:<windowId>`，并确认该窗口不在 tiling tree。
- 每次跨屏往返都读回 Floating Container 的相对 frame；方向与 exact-ID 路径均恢复原始 geometry 和源 Space。cleanup 仍以源 Space membership 与原 frame 为兜底。
- runner 的 RM-DISPLAY-003 profiles 增加 `accessibility`；runbook 明确其为自动 `desktop-disruptive`，并写明不覆盖物理热插拔、人眼可见性或真实硬件输入。

已执行的验证：

- `cargo test -p spool-platform --bin spool-system-probe`：PASS，4 tests。
- `cargo test -p spool-daemon moving_a_floating_container_across_displays_preserves_relative_position`：PASS。
- `./scripts/check-doc-contracts`、`./scripts/real-machine-regression check`：PASS；后者仅校验 runner metadata，不是真机 run。
- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`：PASS。

待串行真机验收：按任务编排要求，本分支未运行 `./scripts/test-system` 或 `./scripts/real-machine-regression run --case RM-DISPLAY-003 --json`，避免与 Ticket 02 并行争用桌面。RM-DISPLAY-003 的 run ID 为 **pending orchestration**；`test-system` 与真机 case 都未声称 PASS。
