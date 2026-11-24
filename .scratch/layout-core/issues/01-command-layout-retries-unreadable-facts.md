# 01: 命令路径布局不得在窗口事实不可读时静默跳过并报成功

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 一条改变 Window Chain / Slot Profile 的命令（`insert`、`profileSet`、`swap`）在命令路径里立即执行一趟 settled layout。若某个窗口的 live facts 读不到，这一趟只把该窗口标成 `Skipped(WindowUnavailable)` 就返回，不写窗口、不排重试，而 RPC 仍然回答 `inserted` / `applied`。本票要让这一趟**如实记录被跳过的窗口**，并把 scheduler 标脏，让下一次 reconcile 在快照就绪后写入目标几何；同时让命令的 RPC 结果带一个明确的「布局已推迟」字段，而不是只报成功。

## 现象

真机 run `20261124T141355-56206`（RM-RECON-001，`.scratch/rm-verify-diagnosis-2026-11-24.md` 记录）：

- `reconcile-profile-set`（`layout` RPC）在 `1795500846.270029` 到达，`846.270702–846.270973` 连续三条 `window facts unreadable`（window `184934/184935/184936`），`846.280417` 回答 `success:true`。
- 紧接着 `reconcile-chain-insert` 同样出现三条 `window facts unreadable`，`846.288696` 回答 `success:true`。
- 从 `846.288696` 到 `852.337680`（quit）约 **6.05 秒内没有任何 `engine loop reconcile`**；目标 frame 从未写入，quit 时 `window did not come back on screen`（目标 `(385,245) 700x500`，实际 `(1469,924) 779x550`）。

用户可见后果：命令报告成功，窗口却停在与新布局无关的位置，直到下一次无关的脏事实出现才可能收敛。

## 根因

1. **命令路径直接跑 settled layout，不经过快照管线。**
   `crates/spool-daemon/src/engine_host.rs:2687-2692`（`apply_current_layout`）→ `:2755-2772`（`apply_layout_for`）→ `EngineState::apply_layout`。`apply_current_layout` 的调用点只有 `:503`（Swapped）、`:506`（Inserted Ok）、`:511`（SlotProfileEdited Applied）。
2. **不可读事实被静默跳过。**
   `crates/spool-domain/src/layout.rs:620-666`：`desktop.live_window` 返回 `Err`（或 `Ok(None)`）时，`report.window_results` 记 `Skipped(WindowUnavailable)`、`report.skipped += 1`、`continue`。没有区分「事实不可读（可重试）」与「窗口确实不在（等成员对账）」，也没有任何字段告诉调用方这次跳过了谁。
3. **命令路径不产生 Dirty Mark。**
   reconcile 只在 `on_tick` 从 `scheduler.take_for_tick()` 拿到标记时运行（`crates/spool-daemon/src/engine_host/reconcile.rs:113-140`）。命令路径本身不标记脏，被跳过的窗口又没有写入，因此不会有下一趟。这正是 6 秒无 reconcile 的原因。
4. **RPC 只看模型结果。**
   `crates/spool-daemon/src/lib.rs:866-877` 用 `EngineCommandResult` 生成 payload；这个结果只表达 Window Chain / Slot Profile 是否改变，不表达布局是否真的落地。

确定性复核（本票阶段 1 回路，见 `## Answer`）：`crates/spool-daemon/src/engine_host/tests.rs` 新增测试在 `fail_live_window_for = Some(WindowId(1))` 时执行 `SetSlotProfileRatio`，当前代码写入了可读窗口、跳过了窗口 1、RPC 结果为 `Applied`，且 `scheduler.take_for_tick()` 为 `None`——与真机签名一致。

## 期望行为

- settled layout 趟次显式记录「事实不可读」的窗口（`LayoutPassReport.unreadable_windows`），与「读到了但窗口不在」区分。
- 任何出现不可读窗口的 settled layout 都 `mark_dirty(DirtyReason::LayoutFactsUnreadable)`；下一趟 reconcile 照常经 `prepare → ensure_window_snapshot → apply → commit` 管线，快照可读后写入目标几何。
- 命令 RPC 在布局被推迟时，仍保留模型结果（`status: inserted/applied/swapped`），并额外给出 `layout: "deferred"`；没有窗口被跳过时不添加该字段。
- 不在命令路径同步等待 AX 快照（`ensure_window_snapshot` 在本机实测需约 0.82s，命令路径阻塞主线程违反 ADR-0014 的输入延迟取向）。

## 不做什么

- 不改 `spool-platform` 的窗口写入语义、`place`/`park` 行为或 collection behavior。
- 不为「事实不可读」另造定时器或后台线程；复用既有 Dirty Mark + reconcile。
- 不把 `Ok(None)`（窗口事实可读但窗口不在）当成可重试：它应由成员对账处理，重试没有意义。
- 不改交互路径（split handle / slot drag）：它只读缓存事实，不产生此跳过。
- 不在本票运行 `./scripts/test-system` 或 `real-machine-regression`；真机项由 owner 统一安排。

## 验收

- [x] `crates/spool-domain/src/layout.rs`：`Err` 事实进入 `unreadable_windows`；`Ok(None)` 不进入，仍为 `Skipped(WindowUnavailable)`。
- [x] `crates/spool-daemon/src/engine_host/tests.rs`：命令路径在 `fail_live_window_for` 时不写该窗口、标 `LayoutFactsUnreadable`、事实恢复后的下一次 tick 写入目标几何；绝不出现「静默跳过 + 报成功」。
- [x] RPC payload 在推迟时带 `layout: "deferred"`，正常路径不变（不破坏既有 `test-e2e` 的精确 payload 断言）。
- [x] `cargo test -p spool-domain -p spool-daemon` 通过。
- [x] GLOSSARY 补充「Unreadable Window Facts / Layout Facts Retry」术语。
- [ ] 待人工验收：重跑 `./scripts/real-machine-regression run --case RM-RECON-001 --json`，确认 `profileSet`/`insert` 之后目标 frame 在数秒内落地；本票不声称真机通过。

## Answer

**复核（w-diagnosing-bugs 阶段 1–2）。** 我在 `crates/spool-daemon/src/engine_host/tests.rs` 用既有 `fail_live_window_for` seam 建立了秒级回路：`host.start()` + `install_drag_tree` 后令 `WindowId(1)` 的事实不可读，再执行 `SetSlotProfileRatio{slot:0,ratio:0.4}`。修复前它红了两次——先证明窗口 2 被写、窗口 1 被跳过，再证明 `scheduler.take_for_tick()` 为 `None`（没有重试），而命令结果是 `SlotProfileEdited::Applied`。这与真机 run `20261124T141355-56206` 的签名一致：`reconcile-profile-set` / `reconcile-chain-insert` 各产生三条 `window facts unreadable`、RPC `success:true`，此后 6.05 秒没有任何 `engine loop reconcile`。假设排序中「命令路径绕过快照管线 + 不可读事实静默跳过 + 无 Dirty Mark」全部被这条回路证实。

**修法（语义诚实优先，未采用同步等待）。**

- `LayoutPassReport` 新增 `unreadable_windows: Vec<WindowId>`。只有 `live_window` 返回 `Err` 的窗口进入；`Ok(None)` 仍只是 `Skipped(WindowUnavailable)`，不重试。maximize 趟次的 `Err` 也记录，保持两类 settled pass 一致。
- `EngineHost::defer_layout_if_unreadable`：任何出现不可读窗口的 settled pass 都以新的 `DirtyReason::LayoutFactsUnreadable` 置脏；`on_tick` 的 `prepare_window_snapshot` 闸门限制重试频率，不会变成每帧全量对账。重试走既有 `ensure_window_snapshot → apply_layout → commit_window_snapshot` 管线，快照就绪后写入。
- `EngineHost::layout_deferred`：命令路径的推迟事实，按命令清零（`execute` 与 `execute_directional_hotkey` 都清零，后者覆盖 Floating/NoFocus 不经过 `execute` 的分支）。
- `lib.rs::note_layout_deferral`：Layout / Swap / Toggle / Maximize / ToggleFloating 的成功 payload 在推迟时附加 `layout: "deferred"`；模型结果保持原样，未推迟时不新增字段。
- 没有在命令路径调用 `ensure_window_snapshot`：本机实测冷快照约 0.82s，超过 750ms 有界等待，既不能保证当趟写入，又会阻塞 Engine Loop。

**测试。**

- `layout_report_separates_unreadable_facts_from_absent_windows`：`Err` 进入 `unreadable_windows` 且不写；既有 vanished 测试新增断言 `Ok(None)` 不进入。
- `command_layout_retries_when_window_facts_are_unreadable`：不可读时不写该窗口、`layout_deferred()` 为真、标 `LayoutFactsUnreadable`、事实恢复后的下一次 tick 精确写入目标 frame。
- `a_floating_directional_hotkey_does_not_inherit_a_previous_layout_deferral`：覆盖 `layout_deferred` 的串味路径（评审发现）。
- `layout_deferral_keeps_the_model_result_and_says_geometry_did_not_land`：payload 只在推迟时新增字段，失败响应不带字段。

**结果。** `cargo test -p spool-domain` 193 passed；`cargo test -p spool-daemon --lib` 276 passed；`cargo build -p spool-testkit -p spool-cli -p spool-ipc` 通过。未运行全量套件、护栏与真机 probe（按任务边界）。

**代价与残余。** 不可读窗口存在期间，每完成一代 AX 快照就可能多跑一趟 reconcile（本机约 1 秒一次），并多记一次 `layoutFactsUnreadable`；这是为了让被推迟的写入落地而接受的重复对账。`Ok(None)` 不重试，仍依赖成员对账把窗口移出树。真机行为未验证，见未勾选验收项。

## Comments

- 2026-11-24：由 `.scratch/rm-verify-diagnosis-2026-11-24.md` 的诊断落票；分支 `wxxxcxx/layout-skip-fix`。
- 2026-11-24：实现完成；w-code-review 规范轴/规格轴各发现的问题已处理（stale `layout_deferred`、更多 RPC handler 的推迟注解、GLOSSARY、目标 frame 断言）。真机项保持待人工验收。
- 2026-11-24：真机验证发现同类问题还在 Manual Reconcile 的成员读取入口；见 [02](02-manual-reconcile-retries-unreadable-membership.md)。本票的 settled layout 重试保持有效。

## Comments

- 2026-11-24：由 `.scratch/rm-verify-diagnosis-2026-11-24.md` 的诊断落票；分支 `wxxxcxx/layout-skip-fix`。
