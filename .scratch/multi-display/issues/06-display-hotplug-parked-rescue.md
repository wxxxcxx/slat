# 06: 显示器拔插后，Spool 停在屏外的窗口必须回到可见屏内

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）

Requires: multi-display

**单屏可做的部分：** 拔插前后的显示器集合可以完全用 fake 构造：给“拔掉前”的清单里有一块副屏、一个停放窗口停在副屏外侧，再给“拔掉后”只剩主屏的清单，断言停放帧被重锚到主屏外侧且 Space 归属不变；也给“窗口仍落在某块屏内”的反例，断言不写。真机拔插需要双屏。

**需要构建：** `DisplaysChanged` 之后，Spool 不迁移用户的 Space 归属，但必须把自己停在**已消失屏外**的停放窗口重锚到一块仍在的屏外；用户窗口与重接显示器不做自动恢复。本票按 spec Q9/Q10 的推荐默认实现；答复改变默认时随之修订。

- [x] 拔插后按当前显示器集合重新判断每个停放窗口是否在所有屏之外。
      `EngineHost::finish_parked_rescue`（`engine_host/reconcile.rs`）在 dirty tick 里读当前显示器清单，对 `EngineState::parked_frames()` 的每一项调用纯函数 `spool_domain::reanchored_park_frame`。距离判定复用既有的 `is_offscreen`（右/下/左各 5pt 容差）。测试：`a_parked_window_still_outside_a_current_display_is_not_rewritten`。
- [x] 落在所有屏之外的停放窗口，按归属屏（仍在的）否则活动屏重写停放帧；只写 Spool 自己停放的窗口。
      归属屏由 ADR-0035 的 `owner_display_for_any` 决定，该屏不在当前清单时回退活动屏；目标帧由 `calculate_offscreen_rect` 以**原停放尺寸**写到该屏的 `offscreen_corner` 边缘。候选集合只来自 `LayoutMemory` 的停放投影，用户窗口不在其中。测试：`unplugging_the_display_that_holds_a_parked_window_reanchors_it_to_a_remaining_edge`、`the_owner_display_anchors_the_rescue_when_it_still_lists_the_space`（domain）、`the_parked_rescue_leaves_a_user_window_on_the_vanished_display_where_macos_put_it`。
- [x] 重锚不改窗口的 Space 归属，不写在场窗口的 frame。
      写入只经 `LayoutMemory::reanchor_parked_window`（改 `offscreen_rect`，保留 effect 变体与 Snapshot Proxy 的 target）与一次 frame 写；`PlaceRealWindow` 的窗口直接返回 `false`，所以在场窗口不会经这条 seam 被改写。测试：同上的拔插测试断言 `window_space` 与 `spaces_of_window` 不变。
- [x] 不把消失屏上的用户窗口搬到主屏当前 Space；Space 归属完全交给 macOS。
      `finish_parked_rescue` 遍历的是 `parked_frames()`，不是全部窗口；用户窗口的 frame 与 Space 都不写。测试：`the_parked_rescue_leaves_a_user_window_on_the_vanished_display_where_macos_put_it`（帧与 live Space 逐项不变）。
- [x] 重新接上显示器只重读事实，不做 Space 切换、焦点恢复或窗口重排。
      这条路径只有 `mark_dirty(DisplaysChanged)` 与常规对账；没有 display→Space 或 focus 记忆可恢复。测试：`replugging_a_display_only_rereads_facts_and_restores_nothing` 断言零 `switch_space`、零 activation、零 frame 写、零 Space 迁移。
- [x] 已消失 Space 的 Known Space 状态在同一会话内保留，`alt+N` 按 live 列表解析并在越界时只诊断该屏。
      本次改动没有删除任何 Known Space；`space_at_index` 仍按显示器 live 清单解析，越界走既有的 `report_space_index_out_of_range`。测试：`a_vanished_space_keeps_its_known_state_and_index_switches_diagnose_the_focus_display`（Space 9 的树逐项不变；`Index(4)` 失败并指名 `main` 屏、`availableSpaces = 2`、零切换）。
- [x] 停放帧重锚有确定性测试：拔插前停在副屏外 → 拔插后落在主屏外且不在任何屏内；仍在屏内的窗口零写入。
      `unplugging_the_display_that_holds_a_parked_window_reanchors_it_to_a_remaining_edge`（`is_offscreen(after, &[main])`、尺寸不变、新旧帧不同）与 `a_parked_window_still_outside_a_current_display_is_not_rewritten`（零写入）。另加 `a_parked_rescue_that_cannot_read_the_display_inventory_retries_and_reports_once`（读失败不是“没有变化”：保持 pending、诊断一次、可读后仍完成救援）与 `a_refused_parked_rescue_leaves_a_failure_diagnostic_and_keeps_the_old_frame`（写被拒必须可见）。
- [ ] 真机 `RM-DISPLAY-002` 在双屏上 PASS：无窗口滞留屏外，副屏窗口不被错误吸到主屏。**该 case 现有的 Pass 文本还要求“replug 后 Space 与焦点可恢复”，与 spec Q10 的推荐默认（不自动恢复）冲突；Q10 答复后必须同步修订 case 契约，在修订前本票不得声称 PASS。** `待人工验收`
- [x] 双屏不可用时，上一条保持未勾选，并在 `## Answer` 写明 `environment-blocked`。

## Answer

**实现方式。** 三层，尽量压在既有 seam 上：

1. **纯决策**（`spool-domain/src/restore.rs`）：`reanchored_park_frame(parked, displays, spaces, corner) -> Option<Rect>`。先 `is_offscreen` 判“是否落在所有屏之外”，否则 `None`；归属屏取 `owner_display_for_any`，不在当前清单时回退活动屏，再回退清单首块；目标帧用 `calculate_offscreen_rect` 以**原停放尺寸**写到该屏的屏外角。尺寸不重算：停放帧从不可见，保留尺寸才能让 rescue/restore 的目标尺寸不被破坏。
2. **派生投影与写入记忆**（`spool-domain/src/layout.rs`、`known_spaces.rs`、`engine.rs`）：`LayoutMemory::parked_frames()`（窗口 → 停放帧，按 WindowId 排序）、`LayoutMemory::reanchor_parked_window()`（只改 `offscreen_rect`，`PlaceRealWindow` 返回 `false`），`KnownSpaces` 同形包装（跨 Space 去重、返回哪个 Known Space 拥有该停放记录），`EngineState::parked_frames()` / `reanchor_parked_window()` / `offscreen_corner()`。没有新增第二份停放状态：投影仍来自 `LayoutMemory` 的 `last_applied`。
3. **触发与执行**（`spool-daemon/src/engine_host`）：`DisplaysChanged` 只把 `ParkedRescue { pending: true }` 置上；真正的写发生在下一次 dirty tick，且在 `finish_maximize_lifecycle_exits()` **之后**——Maximize 的生命周期退出会把被它停放的邻居按链帧放回来，所以要在退出之后才判断“还剩谁停着”。执行时读一次当前显示器清单，逐窗口做一次 instant 写（`place_instant`，`WindowNotFound` 时回退 `place_off_space_instant`，与 restore 的定位器选择一致），成功后改记忆帧。读不到显示器清单：保持 pending、诊断一次（`parked rescue deferred`），下一个 dirty tick 重试；写被拒：`parked window rescue refused`（Error，含 window/space/target），记忆帧不动，下一次拓扑变化再判。

**偏离。** 三处，都是为了让行为与既有约束一致：

- **不是每 tick 扫一遍，而是事件驱动的 intent。** 票面说“`DisplaysChanged` 之后重新判断”，实现是置 intent、下一趟对账判断。原因：同一事件触发的 Maximize 退出会先改写停放状态；若在事件点取窗口快照，会把退出已经放回屏内的窗口再按旧帧写出去（ADR-0032 约束 2，后台 pass 不得回退用户/命令结果）。
- **Space 归属读不到时不跳过。** `spaces_of_window` 失败或返回 `None` 时回退到该窗口停放记录所在的 Known Space（它至少能给出一个候选归属），再落到活动屏。理由：spec §5.2 step 2 只要求“归属屏仍在则用之，否则活动屏”，读不到归属不该让窗口留在所有屏外。
- **归属屏判定不看“它是否还显示该 Space”。** 直接用 `owner_display_for_any`（含 `ListedOnly` 档）。若该屏仍在清单里（即使它当前显示的是别的 Space），窗口就重锚到它的边缘——这正是“这个 Space 还属于那块屏”的语义（ADR-0035）。

**未覆盖点。**

- 真机 `RM-DISPLAY-002` 未运行，`environment-blocked`：本机只有一块屏，`multi-display` profile 不可用。票面第 8 项保持未勾选并标 `待人工验收`。
- 写入失败后只诊断、不重试（等下一次 `DisplaysChanged`）。若显示器拓扑长期不变而写入持续被拒，窗口会一直停在屏外，直到用户 `spool reconcile` / 重启或再次拔插。选择不重试的理由是避免 dirty tick 上反复写同一个被拒目标；如 owner 要求更强的自愈，可把 intent 保持 pending 并在有界次数后放弃。
- §5.5 的睡眠/唤醒路径没有独立验证：它按同一 `DisplaysChanged` 事件进入本路径，但没有真机证据。
- 重锚后的帧不会触发 `LayoutMemory` 的 mismatch 报告；它只更新记忆，不参与 clamp 判据（停放帧从不读取回显）。

**RM-DISPLAY-002 契约冲突的处理建议（不改 case，等 owner 答复）。**

- 冲突点：runner（`scripts/real-machine-regression` 的 `RM-DISPLAY-002`）与 runbook（`docs/agents/real-machine-regression.md` §RM-DISPLAY-002）的 Pass 第 3 条是 “Focus and active Space recover after replug” / “replug 后 Space 与焦点可恢复”，而 spec §5.3 / Q10 ➡️A 明确**不**自动恢复，只重读事实。本票按 Q10 默认实现，所以在 case 契约未修订前，即使真机行为完全正确，第 3 条也永远不会 PASS。
- 建议（不自行执行，属 owner 决定）：把第 3 条改成可观察的“**不恢复**”判据，例如 “replug 后 Spool 不切换任何 Space、不改变焦点、不重排窗口；被重锚的停放窗口保持落点、没有窗口滞留在屏外”。这与 §5.3 一致，且仍可被真实拔插证伪。
- 影响面：改这一条要同时改 `scripts/real-machine-regression` 的 `RegressionCase` `pass` 条目与 runbook 的同名小节（`./scripts/real-machine-regression check` 会比对 capability/profile/pass 文本），并按 `docs/agents/issue-tracker.md` 的 POST_RUNTIME 契约走新的 runtime code commit。在 Q10 有明确答复前，票面第 8 项保持未勾选是正确的状态。

**一句话结论。** `DisplaysChanged` 现在会在 Maximize 生命周期退出之后，把只属于 Spool 自己的、落在已消失屏外的停放窗口按归属屏/活动屏重锚到屏外边缘；用户窗口、Space 归属与重接显示器都不动。

**改动的 crate：** `spool-domain`（`restore.rs` 纯决策 + 测试、`layout.rs` 停放投影与重锚、`known_spaces.rs`、`engine.rs`、`lib.rs` 导出）、`spool-daemon`（`engine_host.rs` 的 `ParkedRescue` 状态、`engine_host/reconcile.rs` 的触发与执行、`engine_host/tests.rs` 七个新测试）。未跑 `./scripts/check`、`cargo test --workspace`、真机与 WIP 外提交，按派工要求留待收尾提交。

**Status 说明。** 票据保持 `ready-for-human` 而不是 `resolved`：`Requires: multi-display` 的票据在 `resolved` 时必须声明一份真机 `Evidence:` JSON，而本机只有一块屏（`environment-blocked`），本轮没有真机证据可引用。确定性部分已全部交付；等双屏真机跑通 `RM-DISPLAY-002`（且 case 契约按上节建议修订后）再收尾为 `resolved` 并补 `Evidence:`。
