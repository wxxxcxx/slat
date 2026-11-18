# 03: 跨显示器移动的真实 follow 与测试分类

**需要构建：** `moveContainerToDisplay` 的方向和精确 DisplayID 路径都真实工作；`follow` 由实际系统焦点证明，测试分类在文档与 runner 中保持一致。

Blocked by: 01 — 隔离 WindowServer bridge 并保留精确移动结果

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: macos-27, accessibility, multi_display, active_multi_space, window_space_write, display_move_targets

Status: resolved

- [x] 方向目标根据实际显示器矩形解析，不假定副屏位于右侧。
- [x] `RM-DISPLAY-003` 同时覆盖方向与精确 DisplayID 的目标、follow 和恢复路径。
- [x] follow 后真实 AX focused window、目标 Space membership 与 daemon `focusedWindowID` 一致。
- [x] Floating Container、相对 geometry 和源 Space 恢复继续成立。
- [x] runbook 与 runner registry 对 `RM-DISPLAY-003` 的 execution class 一致。
- [x] Ticket 06 的 Answer 记录当前 run ID、自动验证范围与任何剩余人工边界。

## Answer

TDD 按红→绿推进了三个切片：

- 先为 system-probe 增加“源显示器在目标下方、目标在右侧时分别解析 Up/Right，并解析各自反向方向”的行为测试；红态为 `display_move_directions` 不存在，随后用 `spool_domain::adjacent_display` 对四个方向逐一解析并返回目标/恢复方向。
- 再为文档契约增加 `RM-DISPLAY-003` 分类检查；红态发现 runbook 仍把自动 core probe 放在 Human-required 章节，绿态将 case 移入 Core Cases，并在 runner/document 中统一为 `desktop-disruptive` + `accessibility` profile。
- 早期真机 run 曾发现位置恰差 1pt 被 `FloatingGeometry::rects_equal` 判为不等；Ticket 06 复核确认这是 probe 的 Accessibility 取整证据，不应改变全局 domain 语义。该全局 `<=` 修改已撤回，`FloatingGeometry` 恢复严格 `< GEOMETRY_EPSILON`，1pt 容忍只存在于 system-probe 的显式等待 helper 及单测中。

实现结果：

- `RM-DISPLAY-003` 从实时显示器矩形解析方向和反向恢复方向，不再硬编码 right/left，也不再假设副屏位于右侧。
- probe 先完成方向目标、follow、方向恢复，再用精确目标 `DisplayID` 和精确源 `DisplayID` 重复目标/follow/恢复。
- 每次 follow 都轮询真实 `SystemDesktop::focused_window()`、`spaces_of_window()` 与 daemon `status.focusedWindowID`，三者必须同时指向 helper 和期望 Space；不再以 daemon status 单独证明 follow。
- 每次目标 follow 后解析 `tree` payload，要求期望 Space 的 `floating` 数组包含且聚焦 `f:<windowId>`，并确认该窗口不在 tiling tree。
- 每次 move/restore 都从该次命令前的实时 frame 计算相对 geometry，避免前一次 AX 取整污染下一次 expected；方向单次往返还要求回到 original frame 的 1pt 契约内，exact 路径按即时 reverse translation 验证 relative geometry，cleanup 最终恢复 original frame 与源 Space。
- runner 的 RM-DISPLAY-003 profiles 增加 `accessibility`；runbook 明确其为自动 `desktop-disruptive`，并写明不覆盖物理热插拔、人眼可见性或真实硬件输入。

已执行的验证：

- `cargo test -p spool-domain`：PASS；Ticket 06 后包含 domain 严格 1pt 边界测试。
- `cargo test -p spool-platform --bin spool-system-probe`：PASS；Ticket 06 后包含 probe-local Accessibility 1pt 容差测试。
- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`、`./scripts/test-fast`：PASS。

真机验收：`./scripts/real-machine-regression run --case RM-DISPLAY-003 --json` 在 run `20261118T151154-55192` 为 PASS，duration `15.312s`，窗口 ID 为 `150340`。当前双显示器实际方向为 `down/up`，方向和 exact DisplayID 两条路径的 target/follow/restore 都完成了真实 AX focus、Space membership 与 daemon focus 三方一致检查；目标 Space 保持 Floating Container，相对 geometry 通过，cleanup 无残留。

证据边界：`RM-DISPLAY-003` 是自动 desktop-disruptive probe，不证明物理热插拔、Mission Control 中人眼可见性或真实硬件输入；这些仍不属于本 case。

Ticket 06 correction：上述 1pt 差异推动 probe-local 取整容忍与 flow 去重。最终集成分支重新运行 `RM-DISPLAY-003` 为 PASS，run `20261118T151154-55192`；完整 core suite run `20261118T151323-55528` 为 16/16 PASS，core 内 `RM-DISPLAY-003` 窗口 ID `150638`、duration `15.158s`。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`macos-27` PASS；`accessibility` PASS；`multi_display` PASS；`active_multi_space` PASS；`window_space_write` PASS；`display_move_targets` PASS。
