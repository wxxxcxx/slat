# 07: 替身呈现时隐藏原窗口——拖拽期离屏停放

**需要构建：** 拖动 Split Handle 期间，级联集合中被替身替换的**新建覆盖**窗口的真实窗口必须隐藏（不只是被覆盖）：MouseDown 先呈现替身、再按 ADR-0021 的进入次序把真实窗口离屏停放（复用既有 `park` 写原语与 `calculate_offscreen_rect` 锚点）；替身一离开原 rect 原窗口不再露出。落地成功路径不变（先写真实 frame——写本身把窗口从屏外带回目标 rect——成功后撤离替身）；落地 skipped-at-target 的窗口由本票补一次恢复写（写回拖拽前 rect）再撤替身；取消路径对每个被本手势停放的真实窗口写回拖拽前 rect 后撤替身（此前票 02 的「取消零写入」按 owner 新指令修订）。复用既有替身（拖拽前已是 proxy）的窗口不动：其真实窗口本就处于既有停放语义。停放/恢复写失败必须可见（诊断 + 覆盖保留，工程规则 5），由后续 reconcile 收敛。

Blocked by: none（票 01/02/03/06 已在 main）

Requires: none（本票验收只含确定性测试；真机验收见 05）

Status: resolved（2026-11-28 实现轮完成；真机项见 05）

Type: task

## Answer

### 必答问题

1. **ADR-0021「先覆盖后撤离」的取舍理由**：进入替身态必须先呈现替身再停放真实窗口、回到真实态必须先成功发起 frame 写再撤替身——写入被拒时替身是唯一仍覆盖容器的可见表面（撤了就露桌面）；AX frame 写是异步的，替身先撤会出现中间态（ADR-0021「考虑过的方案」两条否决记录的都是这个）。**隐藏原语选型**（证据见 ADR-0040 增补节）：
   - **orderOut / AXHidden 否决**：`LiveWindow::is_layout_writable_ignoring_on_screen`（`crates/spool-domain/src/window.rs:68-73`）把 `is_hidden` 记为不可布局写，成员对账（engine_host `reconcile_membership` 对 current Space 非 writable 窗口的移除）会在 gate 重开后把隐藏窗口剥出树；平台只有 App 级 `set_application_hidden`（`crates/spool-platform/src/accessibility.rs:289`），窗口级 AXHidden 写不存在且各应用支持不一致；隐藏 key window 转移焦点；崩溃残留无 rescue 路径（rescue 只认 parked frames，`LayoutMemory::parked_frames`）。
   - **alpha 0 否决**：外部窗口无 AX alpha 属性，只能私有 CGS 写，违反 AX 写基线契约（`.scratch/private-windowserver-fast-path`）。
   - **离屏停放采纳**：`WindowWriting::park` + `calculate_offscreen_rect`（`crates/spool-domain/src/layout.rs:266`）是既有原语，`is_on_screen` 保持 true（成员对账存活）、key/focus 不变、屏外腿自带 enhanced-UI 抑制、恢复就是一次普通 place 写。ADR-0021 的进入次序（先覆盖后停放）原样适用，无需新次序语义。
2. **恢复路径**：落地 `Written` 窗口的 place 写本身把屏外窗口带回新 frame（可见性由写恢复），先写后撤不变；`Skipped(AlreadyAtTarget)` 窗口由撤离路径补一次 `place_interactive` 写回拖拽前 rect 再撤替身（`restore_parked_window`）；取消对每个手势停放的窗口写回拖拽前 rect 后撤替身；恢复被拒 → 覆盖保留 + `Error` 诊断（与 domain `report_error` 同形：window/reason 字段），由后续 reconcile 收敛（票 04 范围的行为不冲突：拒写时替身仍是唯一覆盖）。

### 实现

- `crates/spool-daemon/src/engine_host.rs`：`SplitHandleDragCover { pre_standin_rect, parked_from }` 替代 `BTreeMap<WindowId, Option<Rect>>`；`split_handle_drag_standins` 字段类型更新。
- `crates/spool-daemon/src/engine_host/interaction.rs`：
  - `cover_split_handle_drag_windows`：每个新建覆盖窗口在 present + register_snapshot 之后一次 `park` 写（`calculate_offscreen_rect(rect.size, display.visible_frame, engine.offscreen_corner())`）；被拒记 `split handle drag park write refused`（Error），覆盖保留。
  - `restore_parked_window`：一次 `place_interactive` 写回 `parked_from`（覆盖仍在时写，ADR-0021 恢复次序）；被拒记 `split handle drag restore write refused`（Error）并返回失败，调用方保留覆盖。
  - `withdraw_split_handle_drag_standins_after_landing`：skipped-at-target 且非 proxy 落地的窗口先恢复后 `dismiss`；`withdraw_split_handle_drag_standins_after_cancel`：先恢复后撤（复用替身恢复拖拽前 rect 语义不变）。
- `crates/spool-domain/src/lib.rs`：re-export `calculate_offscreen_rect`（零逻辑改动）。
- ADR-0040 增补节记录选型与被否方案；票 02「取消零写入」验收按 owner 指令修订（见其 Comments）。

### 测试（daemon 580 → 582，+2 新增、1 改名，其余为断言更新；无删除）

- 新增 `a_landing_that_skips_the_writes_restores_the_parked_windows_before_dismissing_the_covers`（同点 MouseDown/MouseUp 的 skip 落地：恰 2 次恢复写、rect == 拖拽前 frame、覆盖后撤）。
- 新增 `a_refused_park_or_restore_write_keeps_the_cover_and_is_diagnosed`（park/restore 被拒：两条 Error 诊断带 window 字段，拒窗覆盖保留、同胞正常恢复）。
- 改名 `a_canceled_split_handle_drag_withdraws_its_covers_without_writing` → `a_canceled_split_handle_drag_restores_the_parked_windows_and_withdraws_the_covers`（断言改为：MouseDown 恰 2 次 Park、取消恰 2 次恢复写且 rect == 拖拽前 frame、覆盖后撤、比例不回滚）；test-ledger.toml suite（stand-in drag 行）已同步改名注记。
- 更新票 02/03 既有测试的写计数基线（MouseDown 停放写计入基线；tick 零写、落地计数、预览 rect == 落地 rect 等断言全部保留）：`split_handle_drag_follows_through_standins_without_writing_until_the_landing`（新增屏外锚点断言）、`a_split_handle_drag_reuses_a_preexisting_cover_and_restores_it_on_cancel`（手势只停放自建覆盖窗口）、`a_preexisting_proxy_standin_follows_the_drag_out_and_lands_back_as_a_real_window`、`a_drag_tick_crossing_into_a_proxy_previews_the_proxy_the_landing_parks`、`a_clamped_drag_previews_the_rect_the_landing_writes`、`split_handle_drag_changes_only_the_adjacent_ratio_and_keeps_the_gate_until_mouse_up`。

### 交付

- 提交：见票外交付汇报（pre-commit 全套护栏通过，未用 `--no-verify`）。
- 测试计数：domain 324 / daemon 582 / platform 233 / testkit 91，全绿；`cargo fmt --all` 干净。
- 工具与降级：w-implement 技能的 playbook 文件在本 worktree 不可达（SKILL.md 路径不存在，全盘检索无果），实现按仓库票务流程自审完成，已在交付汇报说明；ast-grep 用于函数/字段定位，纯文本检索（grep）仅用于测试名、ledger 字符串与文档定位；serena 本轮未启用（ast-grep 命中全部语义需求，无 rename_symbol 场景）。

## 验收标准（写死）

- [x] MouseDown 对每个新建覆盖窗口：先呈现替身、后一次 `Park` 写把真实窗口送到屏外锚点 rect（`calculate_offscreen_rect`，配置 corner），原窗口隐藏而不只是被覆盖。
- [x] 拖拽 tick 期间零真实窗口写入（延续票 02 契约，tick 序列不新增任何 writer 调用）。
- [x] 落地成功：真实窗口被写入新 frame（写本身恢复可见），rect 与替身终值一致（票 02 断言不回归）；covers 在写成功后撤离（ADR-0021 次序）。
- [x] 落地 skipped-at-target 的窗口：写回拖拽前 rect（恢复可见）后才撤替身。
- [x] 取消拖拽：每个被本手势停放的窗口写回拖拽前 rect，替身撤离；复用替身恢复拖拽前 rect（票 03 语义不回归）；比例预览不回滚（ADR-0022）。
- [x] 停放 / 恢复写被拒：覆盖保留、诊断可见（Error 级、window/reason 字段），不静默、不报成成功。
- [ ] 真机项（登记 `待人工验收`，不在本票执行）：拖拽全程原窗口不可见、落地/取消无跳动无闪烁、停放的窗口不影响截图替身内容兜底（毛玻璃 + 徽标，ADR-0025）——见 05。

## Comments

- 2026-11-28 owner 直接反馈的行为修正创建：替身出现时原窗口必须隐藏。ADR-0040 增补记录原语选型（orderOut/alpha/移出屏幕 的取舍与证据）。
- 已知影响面（不阻塞，交由 05 验证）：票 05 的「真实窗口拖拽期零几何变化」探针判据与本票冲突（MouseDown 停放即改变 CGWindow frame），需在 05 执行前按本票修订判据；停放后真实窗口离屏，截图刷新循环能否继续截到真实内容未定，兜底为 ADR-0025 毛玻璃 + 徽标（永不空白）。
- 2026-11-28 实现轮解决。w-implement 技能 playbook 不可达（见 Answer 交付节），按仓库票务流程实现并自审；ADR-0040 增补 + 票 02 Comments 记录验收修订。
