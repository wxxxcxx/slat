# 01: Quit 还原不得静默跳过(票 #118)

**需要构建:** quit 还原的陈旧代竞态与三个 restore_window 跳过分支不再静默——plan() 候选判定以 WindowServer CG 帧为准(快照 `cg_bounds` 仅兜底),leave-alone / immovable / unreadable 三个跳过分支改为 Error 诊断 + 计入 unrestored,quit 输出可见。owner 状态一致性原则:失败必须可见,不能报干净退出(ADR-0032:被跳过的写入不是成功)。

背景诊断:`diagnosis.md`(RM-RESTORE-001 根因与判据);实现提交 `28f32f5f`,基准 main `60e02862`。

Blocked by: none

Evidence: .scratch/restore-silent-skip/evidence.json
Requires: macos-27,accessibility,skylight

Status: ready-for-human

- [x] plan() 候选判定以 `window_server_frame` 为准,快照 `cg_bounds` 仅在适配器读不到 CG 帧时兜底——`a_stale_snapshot_cg_frame_does_not_hide_an_offscreen_window_from_the_plan`。
- [x] 三个 restore_window 跳过分支全部改为 Error 级 `report_window_failure` + 计入 unrestored,且不写窗口——`a_window_the_application_keeps_out_of_the_way_is_counted_not_skipped`、`a_window_the_application_refuses_to_move_is_counted_not_skipped`、`a_candidate_no_live_read_can_describe_is_counted_not_skipped`。
- [x] quit 输出 schema 形状未变;可见性经由既有 `unrestored` 计数与 Error 诊断达成(engine_host 两个既有测试的期望按票面语义反转:leave-alone 由「计 0 不诊断」改为「计 N + 逐条 Error 诊断」,不写/保帧断言不变)。
- [x] 探针 `spool_system_probe/restore.rs` 期望与 domain 计数语义一致:minimized/hidden 边界 `unrestored` 0→1,`left_alone`→`left_alone_counted`(该字符串无 runner 解析方,已核对 scripts/)。
- [ ] RM-RESTORE-001 真机验收(quit/signal restore 与还原边界):**待人工验收**——probe 期望已随计数语义更新,真机未运行(真机测试仅在用户显式要求时执行,`desktop-disruptive` case 走测试锁串行)。

## Answer

实现按 w-implement → w-tdd 四个红→绿切片推进,全部为确定性测试(fake knobs: minimized / immovable / unreadable):

1. **陈旧代竞态**:共享快照可能回答自 park 写入之前的代次,`cg_bounds` 仍显示在屏帧,屏外窗被挡在候选之外、quit 报干净退出。候选判定改为 `window_server_frame(id).or(cg_bounds)`——与落地判据同源的 generation-free CG 事实。
2. **leave-alone 分支**(minimized/full screen/hidden):候选停在原地即是未还原,`report_window_failure`(Error,带 window/reason/title)+ `return true`;`leave_alone_reason` 给出具体态。parked + AX 描述成 minimized 的不诚实场景由此可见。
3. **immovable 分支**:`is_worth_restoring` 的 `has_accessibility_facts` 门保证只有携带 AX 事实且明说不可移动的窗口进入,跳过被诊断并计数。
4. **unreadable 分支**(非 parked、无任何 live read 可描述):事实缺失不是「没有要还原的」,同 ADR-0032「读取失败是事实缺失」。

确定性验证(在 runtime commit 代码上,`dirty: false`):`cargo test -p spool-domain` 348 passed、`cargo test -p spool-platform` 324 passed、`cargo test -p spool-daemon` 599 passed、`./scripts/check` PASS。评审(w-code-review 双轴)结论:契约反转有据、既有测试核心守卫(不写窗口)未弱化、probe 与 domain 一致;受影响真机 case 仅 RM-RESTORE-001。
