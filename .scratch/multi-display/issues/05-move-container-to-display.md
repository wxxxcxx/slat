# 05: 跨屏移动窗口落到目标屏当前 Space 并按目标屏钳位

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）

Requires: multi-display

**单屏可做的部分：** 目标 Space 解析、目标链插入位置、布局使用哪块屏的 `visibleFrame`、`size → position → size` 写序、各失败 outcome 与零副作用，全部可以用两份 fake 显示器 + 记录型 writer 确定性验证；浮窗拒绝路径单屏即可验。真机验收需要双屏。

**需要构建：** `spool display move <direction|display-id> [--follow]`（`ctrl+alt+shift+h/j/k/l`）把焦点平铺容器移到目标屏**当前可见的 Space**，插到该 Space 焦点之后，按目标屏尺寸钳位；失败时返回明确 outcome，不半迁移、不回滚。本票按 spec Q6/Q7 的推荐默认实现；答复改变默认时随之修订。

- [x] 目标是目标屏当前可见的 Space；不用 Slot 序号、不用 Space 编号偏移、不用同名 Space。→ `a_display_move_lands_in_the_target_display_current_space_not_a_slot_or_id_offset`
- [x] 目标 Space 的布局用目标屏的 `visibleFrame` 计算（记录型 writer 断言目标 frame 落在目标屏坐标内）。→ `a_display_move_lays_the_container_out_with_the_target_display_visible_frame`
- [x] 帧写入序列是 `size → position → size`，两次尺寸相同（记录型 writer 断言）。→ `spool-platform::system_window_writer::tests::the_frame_protocol_writes_size_position_size`（该协议由 `SystemWindowWriter::place` 与 `place_interactive_frame` 共用；本票未改动协议，断言复用既有测试）
- [x] 插入位置是目标 Space 焦点之后；目标无焦点时追加到链尾。→ 首次进入 `a_display_move_inserts_after_the_target_space_focus`、`a_display_move_appends_to_the_target_chain_tail_when_it_has_no_focus`；同一窗口重复进入同一 Space 时走 departure slot 恢复，见 `a_second_display_move_into_the_same_space_restores_the_departure_slot` 与 `## Answer` 第 3 条
- [x] 平台 dispatch 后 2 秒回读“在目标 Space 且不在源 Space”，回读成功才提交引擎；超时返回 `failed`。→ `an_unconfirmed_display_move_reports_failed_and_does_not_commit_the_engine`（非 test 构建的 `container_move_settle_timeout` 为 2s；该数值本身未被测试钉住，见 `## Answer` 未覆盖点）
- [x] 回读失败不尝试把窗口搬回源 Space；`--follow` 激活失败返回 `movedFollowFailed`，窗口留在目标 Space。→ `an_unconfirmed_display_move_reports_failed_and_does_not_commit_the_engine`（恰一次 dispatch）、`a_display_move_follow_failure_keeps_the_window_in_the_target_space`
- [x] 浮窗焦点返回 `requiresTilingContainer`，Space 归属、frame、Focus Owner、链与 follow 状态零变化。→ `floating_focus_rejects_display_move_without_side_effects`
- [x] 目标屏正在显示全屏 Space 时返回明确拒绝（与 07 共用 outcome 名称），不写入任何状态。→ `targetSpaceFullscreen`；`a_display_showing_a_fullscreen_space_refuses_the_move_without_side_effects`、`spool-domain::display::tests::a_display_showing_a_fullscreen_space_is_recognized`
- [ ] 真机 `RM-DISPLAY-003` 在双屏上 PASS：方向与精确 `DisplayID` 的 target/restore 都返回 `moved`，follow 后 AX focus、独占 membership 与 daemon `focusedWindowID` 一致。`待人工验收`
- [ ] 真机 `RM-DISPLAY-004` 在双屏上 PASS：两条选择器的浮窗拒绝都返回 `requiresTilingContainer` 且零副作用。`待人工验收`
- [ ] 双屏不可用时，以上两条保持未勾选，并在 `## Answer` 写明 `environment-blocked`。**本机双屏可用（`./scripts/feature-preflight --json` 报告 `display_count: 2`，`multi_display` 与 `display_move_targets` 均 `PASS`），所以这条不成立、保持未勾选；两条真机项未运行，保持未勾选标 `待人工验收`，未写 PASS。**

## Answer

**本票大部分命令已在前序工作落地，本票补齐缺的一块与全部确定性证据。**

已存在（复核确认，未改动其行为）：`RPCMethod::MoveContainerToDisplay` → `EngineHost::move_focused_container_to_display`；CLI `spool display move` 与 `ctrl+alt+shift+h/j/k/l` 热键；浮窗拒绝 `requiresTilingContainer`；目标 = 目标屏 `current_space`；`dispatch_space_move_and_readback` 的 2 秒回读（非 test 构建），读回不确认返回 `failed`、部分命中返回 `partial`；follow 激活失败返回 `movedFollowFailed`；`SystemWindowWriter` 的 `size → position → size` 帧协议。

**本票新增：**

1. **全屏目标拒绝。** `spool-domain::display::current_space_is_fullscreen(display)`：仅当某块屏**正在显示**的 Space 在其自身清单里被标为 `SpaceType::FullscreenApp` 时返回 true；清单不可读、当前 Space 不在清单里、或全屏 Space 只是被列出而未显示，都返回 false（"未知种类"与"已知全屏"是不同事实）。`move_focused_container_to_display` 在解析出目标屏后、解析移动容器与任何平台写入之前返回新 outcome `ContainerMoveOutcome::TargetSpaceFullscreen`（`"targetSpaceFullscreen"`），与 `failed` / `unsupported` 区分。这是 07 复用的 outcome 名称（spec Q11 名称待定，本票定名）。
2. **确定性测试**（`engine_host/tests.rs`）：目标 Space 是目标屏正在显示的那个（右屏条目录为 [#7,#8]、显示 #8，落到 #8）；布局用目标屏 `visibleFrame`（三窗目标链的写入 frame 落在右屏 visibleFrame 内；临时把布局改用源屏 visibleFrame 时该测试失败，probe frame x=624）；插到目标 Space 焦点之后（[3,4,5] 焦点 3 → [3,1,4,5]）；无焦点追加链尾（[3,4] → [3,4,1]）；回读未确认返回 `failed`、源树与引擎归属不变、无 Space 切换、恰一次 dispatch（不回搬）；follow 激活失败返回 `movedFollowFailed` 且窗口留在目标 Space 树内。
3. **二次进入的插入位置（复核发现，只加测试不改行为）。** 通用平铺插入路径 `insert_tiling_window_with_restore` 先查 `departure_slots`：窗口**再次**进入同一个 Known Space 时回到上次离开的槽位，这优先于"插到当前焦点之后"。这与浮窗回平铺的既有恢复规则是同一条，属 chain/restore 既定契约，不是本票引入。`a_second_display_move_into_the_same_space_restores_the_departure_slot` 钉住这个可观察行为（首次进入 [3,1,4,5]，退回左屏后再把目标焦点改成 5 再进入，仍是 [3,1,4,5] 而非 [3,4,5,1]），避免两条规则各自漂移。**票面"插入位置是目标 Space 焦点之后"按首次进入成立；同一窗口在同一 Space 的重复进入走 departure slot 恢复这条更具体的规则。**
4. **文档。** `docs/agents/command-flow.md` 的 Display move 段新增全屏拒绝行，并补一段说明落点、`visibleFrame`、插入位置与两种失败 outcome。

**偏离票面处：** 帧写序 `size → position → size` 的断言沿用 `spool-platform` 既有测试 `the_frame_protocol_writes_size_position_size`，没有新增"记录型 writer"测试。理由：spec 的测试表把这条断言的 seam 就放在 `system_window_writer` 测试，协议由 `run_frame_protocol` 单一实现、display move 与 Space move 共用，命令路径不自己写帧。本票未改动协议本身。

**未覆盖点（复核后订正）：**
- **真机项可运行但未运行。** 本机**不是单屏**：`./scripts/feature-preflight --json` 报告 `display_count: 2`，`multi_display` 与 `display_move_targets` 均 `PASS`，`blocked: []`。派工明确"不跑真机，不写 PASS"，所以 `RM-DISPLAY-003` / `RM-DISPLAY-004` 未执行、保持未勾选标 `待人工验收`；这里不再声称 `environment-blocked`。
- **2 秒预算未被确定性测试证实。** `container_move_settle_timeout()` 在 `#[cfg(test)]` 下是 `Duration::ZERO`，所以回读测试证明的是 `failed` 语义，不是 2 秒这个数值；把超时从 2s 改成 200ms 不会有测试变红。这是既有测试装配的限制，本票没有改动它。
- **全屏拒绝依赖可读的 Space 清单。** 清单不可读时 `current_space_is_fullscreen` 返回 `false`（ADR-0032 冲突已在函数文档写明：若因此拒绝，瞬时的清单读失败会拒掉所有普通移动）。这类不可读但确为全屏的目标屏仍可能收到移动，由下一趟对账收敛。

**非空泛性。** 移除全屏检查后 `a_display_showing_a_fullscreen_space_...` 由 `TargetSpaceFullscreen` 变成 `Moved` 而失败；把 `insert_after_focus` 的焦点参数临时改为 `None` 后 `a_display_move_inserts_after_the_target_space_focus` 由 `[3,1,4,5]` 变成 `[3,4,5,1]` 而失败；把布局趟的 `visible_frame` 临时换成源屏的使 visibleFrame 测试失败。三处探测均已还原。

**验证（rebase 到 main 之后）。** `cargo test -p spool-domain`（315）、`cargo test -p spool-daemon`（554），全绿；`cargo fmt --all` 已跑。按派工未跑 `./scripts/check` / `cargo test --workspace` / 真机。

