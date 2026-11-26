# 状态一致性审计（只读）

> **Status:** `needs-info`（V11–V13 需 owner 裁决；V3 已裁决，并于同日复议修订为按期望 frame 比对，实现于 `e7cf2e43`；其余按票推进）
> **基准：** `wxxxcxx/state-ordering-audit`（main 的 worktree），审计起点 `e5d44d7f`。
> **原则：** [ADR-0032](../../docs/adr/0032-newer-facts-win-and-operations-are-not-rolled-back.md)。
> **规格：** [spec.md](./spec.md)。
> 本轮没有修改 `crates/`、`Sources/`、`Tests/`、`scripts/`。

## 结论

共记录 **13 条**候选点：

| 编号 | 结论 | 严重度 | 子系统 | 约束 | 票 |
| --- | --- | --- | --- | --- | --- |
| V1 | 违规 | 严重 | 最大化 / 生命周期退出 | 2 | 01 |
| V2 | 违规 | 高 | 焦点 / 成员对账 | 1 | 02 |
| V3 | 已裁决（复议后修订：按期望 frame 比对，已实现） | 中 | 布局写入 / 回声 | 1、3 | [ADR-0014 §4](../../docs/adr/0014-event-paths-must-not-observe-themselves-or-block-input.md) |
| V4 | 违规 | 中 | 焦点保留事实 | 1 | 03 |
| V5 | 违规 | 中 | 最大化 / 部分失败 | 3 | 01 |
| V6 | 违规 | 中低 | 替身截图 | 3 | 04 |
| V7 | 违规 | 低 | 替身重建 | 1 | 05 |
| V8 | 违规 | 低 | 对账计数 | 3（报告面） | 06 |
| V9 | 违规 | 低 | 多屏 current Space | 1（边界） | 07 |
| V10 | 违规 | 低 | backdrop 可见性 | 1（弱） | 随裁决 1（已知呈现延迟） |
| V11 | 争议 | 低 | Maximize 目标 | 3 | 裁决 2 |
| V12 | 争议 | 低 | Maximize 退出 | 1 | 裁决 3 |
| V13 | 争议 | 低 | 焦点 | 1 | 裁决 4 |

**违规 10 条**（V1–V10），其中 V3 已由 ADR-0014 §4「修订一」覆盖：回声吸收改为按期望 frame 比对，
实现于 `e7cf2e43`，不再需要单独修；
**争议 3 条**（V11–V13）不计入违规。另有 1 条灰区（`restore_follow_source`，见 spec 开放裁决 5）。

最严重的 5 条：

1. **V1**：一次显示器拓扑变化留下的生命周期退出意图可以存活到很久以后，把用户**之后**进入的
   Maximize 静默退出。
2. **V2**：成员变化的对账趟跳过焦点复查，于是"最后插入的窗口"这个派生判断压过了实时 AX 焦点。
3. **V3**：回声抑制曾把"应用没有照办写入"的唯一信号一并吸收，且不安排验证；ADR-0006 修订五/七
   假设的重试触发源因此不存在。owner 当日复议后推翻"维持现状"，改为按期望 frame 比对
   （`e7cf2e43`）：一致才吸收，不一致置脏并报 `Notice`，见 ADR-0014 §4「修订一」。
4. **V4**：两个 live 焦点 reader 无条件覆盖同一个保留槽位，较旧的读取可以后写——与 `637437f6`
   同一类，只是方向反过来。
5. **V5**：生命周期退出用 `|=` 聚合结果，一个 Space 成功就清掉重试意图，失败的那个 Space 被留下。

---

## V1（严重）迟到的生命周期退出取消用户后来进入的 Maximize

**场景。** 接/拔显示器、改分辨率、进出原生全屏触发 `DisplaysChanged`，而此刻没有任何 Space 在
Maximize。几分钟后用户对某个窗口按 Alt+Enter。下一次带 dirty mark 的 tick（Maximize 自己
`activate_window` 目标应用就会产生 `ApplicationActivated`，或任意无关窗口事实）会立刻退出它。

**现在的行为。**
- `on_system_event(DisplaysChanged)` 只置位（`crates/spool-daemon/src/engine_host/reconcile.rs:75`）。
- `finish_maximize_lifecycle_exits` 只有在 `exit_maximize_in_all_spaces()` 为 true 时才清位
  （`crates/spool-daemon/src/engine_host/reconcile.rs:326`）。
- `exit_maximize_in_all_spaces` 在 `maximizing_spaces()` 为空时返回 false
  （`crates/spool-daemon/src/engine_host.rs:979`），于是标志一直为 true。
- tick 里 `finish_maximize_lifecycle_exits` 在 `take_for_tick()` 之后无条件运行
  （`crates/spool-daemon/src/engine_host/reconcile.rs:158`）。

**违反。** 约束 2：后台 pass 用一条比用户操作**更旧**的意图撤销了用户操作结果。也隐含违反约束 1
（旧意图被当成仍然有效的计划）。

**建议修法。** 把意图限定到触发时刻：在 `DisplaysChanged` 时记录 `maximizing_spaces()` 的快照
（空集就直接视为已完成并清位）；退出只作用于该集合，并对每个 Space 记录成功/失败。失败的 Space
保留待办（见 V5）。不要用"当前是否有 Maximize"来决定是否重试。

**已有测试。** 只覆盖"变化时正在 Maximize"：`display_change_exits_maximize_before_rebuilding_the_current_chain`
（`crates/spool-daemon/src/engine_host/tests.rs:3104`）、
`display_change_ends_maximize_in_every_space_not_only_the_current_one`（`:3436`）、
`display_change_exit_retries_after_the_display_inventory_becomes_readable`（`:3482`）。
**没有**"变化时没有 Maximize，之后才进入"的用例。

---

## V2（高）成员变化时跳过焦点复查，派生焦点压过实时 AX 焦点

**场景。** 后台应用新开一个标准窗口（`Appeared`）、窗口关闭/最小化/恢复、窗口跨 Space 移动。
系统焦点仍在用户正在用的窗口上，新窗口并没有拿到焦点。

**现在的行为。**
- `reconcile_live_windows` 按发现顺序逐个插入，`insert_tiling_window_with_restore` 把每个新窗口
  设为 `FocusOwner::Tiling(window_id)`（`crates/spool-domain/src/known_spaces.rs:304-308`），
  最后一个新插入的窗口成为 Focus Owner。
- 该趟成员发生了变化，`SyncStep::steps(true)` 只返回 `[Layout]`
  （`crates/spool-domain/src/reconcile.rs:210`），因此 `check_and_update_focus` 不运行
  （`crates/spool-daemon/src/engine_host.rs:2577`）。
- 这一趟结束时没有新的 dirty mark（Appeared 已被本趟消费），Focus Owner 会一直停在新窗口上，
  直到下一次无关事件或用户动作。期间 backdrop、Maximize 目标、比例快捷键都指向用户没有聚焦的窗口。

**违反。** 约束 1：实时 AX 焦点（同一趟稍早读到的事实）被一条与焦点无关的派生判断覆盖。

**建议修法。** 成员变化不再跳过焦点复查；让 `check_and_update_focus` 在布局之后运行。实时焦点
可读时它以真实焦点为准（新窗口真的拿到系统焦点时该调用是 no-op）；不可读时保留当前 owner 与现有
有界重试，不会更差。

**已有测试。** 领域侧 `new_windows_insert_after_focus_and_batch_order_is_stable`
（`crates/spool-domain/src/known_spaces.rs:2174`）钉住插入顺序；引擎侧没有"成员变化后实时焦点仍
胜出"的用例。

---

## V3（中，已裁决并修订：按期望 frame 比对）几何回声抑制丢掉更新的真实事实，且不安排验证

**场景。** 应用把 Spool 的写入夹到别的 frame（最小尺寸、最大尺寸、比例锁定）；或用户在 Spool
写入后的 100ms 内自己挪了一下窗口。

**审计起点的行为（`e5d44d7f`，行号为当时值）。**
- 写入成功后 `arm_layout_echoes` 为窗口装一个 100ms 的抑制窗口
  （`crates/spool-daemon/src/engine_host.rs:3124`）。
- 期间同窗口、同类型的 `Moved`/`Resized` 事实被 `absorb` 直接吞掉，`on_window_fact` 在置脏前
  return（`crates/spool-daemon/src/engine_host/reconcile.rs:24`、`engine_host.rs:126`）。
- `absorb` 只看窗口与事实类型，**不看真实 frame**，而 `WindowFactChange` 本身不携带几何
  （`crates/spool-domain/src/observation.rs:7`）。
- 布局趟把这次写入记为已应用（`crates/spool-domain/src/layout.rs:870`），ADR-0006 修订五/七
  依赖"后续 settled pass 再读实时 frame"来发现夹取。
- 那个后续 pass 的触发源正是被吸收掉的事实。Session Window Set Observer 只比较
  `(窗口, is_on_screen)`（`crates/spool-daemon/src/engine_host.rs:3576`），不覆盖 move/resize。

**违反。** 约束 1：更新的真实 frame 被"我们期望的 frame"压过。约束 3 的一半：失败既没有诊断，
也没有被安排下一次处理。

**为什么需要裁决。** ADR-0014 §4 明确接受"最终一致性由无关事件 / Session Window Set Observer /
Manual Reconcile 保证"以换取输入延迟；ADR-0006 修订五/七则假设这些事实会继续产生 dirty fact。
两条 ADR 在这一点上互相矛盾。修复等于修订 ADR-0014 §4 的取舍，不能由 agent 自行决定。

**建议修法（供裁决）。** 在回声窗口结束后，对本次写入过的窗口做一次 WindowServer bounds 读回
（复用 `verify_maximize_exit_layout` 的现成模式，`crates/spool-daemon/src/engine_host.rs:920`），
不一致才置脏并报 error。这样不引入 AX 阻塞，也不改变"回声不立即触发 settled reconcile"的初衷。

**裁决（2026-11-25）：维持现状，不补延迟验证。** 记录位置：ADR-0014 §4「已裁决」。理由：应用
没照办时用户看得见窗口没动，可以再操作一次；下一次用户操作或后续对账会带来新事实并纠正，
属于 ADR-0032 第 3 条允许的"失败留给下一次用户或程序处理"。残余风险：写入被拒绝后，引擎内部
布局认知可能与真实 frame 不一致，直到下一次事实变化把它标脏；期间原先没有独立诊断指出这次
不一致，现已补上：被 `absorb` 的回声会留下 `Info` 诊断 `layout geometry echo absorbed`（字段为
窗口、事实类型与剩余抑制毫秒，每窗口每轮抑制至多一条），但该诊断不比较真实 frame，只证明事实
被吸收，因此仍不能把写入记录当作已落地。重新考虑的触发条件：出现"窗口停住不动但 Spool 认为
成功"的高频用户报告，或真机证据显示被夹取的 frame 长期无人纠正。

**复议与修订（2026-11-25，实现 `e7cf2e43`，真机证据随后记于 `02845e1f`）。** owner 读过
`.scratch/wm-research/window-management-comparison.md` §3.2 后推翻上面的裁决，采纳该研究的
建议 2：按证据吸收，而不是只按时间窗。上述「裁决」保留为历史记录，不再有效。现行行为：

- 每轮抑制记录窗口、`write_generation` 与期望 frame（settled 取该窗口本轮 `FrameTransition.to`，
  Floating Move 取请求写入的 frame）。
- 抑制窗内的 `Moved` / `Resized` 只有 WindowServer frame 与期望 frame 满足
  `rectangles_within_tolerance`（原点 1pt、尺寸 2pt；与 ADR-0006 修订一「是否已到位」共用同一
  判定）时才被吸收。
- 不一致 → 丢弃该轮、照常置脏，报 `Notice` `layout geometry echo did not match the write`
  （字段 `window` / `fact` / `write_generation` / `expected_frame` / `observed_frame`）；该轮
  后续的同批事实也按真实变化处理。
- 期望缺失或 `window_server_frame` 读不到 → 保守仍吸收，`Info` 行
  `layout geometry echo absorbed` 带 `write_generation` 与
  `evidence=matched | expectation-missing | unreadable`。
- 非几何事实、过期轮次、写入未预期的事实类型行为不变。

代价：只对"抑制窗内 + 同窗口 + 预期类型"的几何事实做一次非 AX 的 WindowServer frame 读，
不增加 AX 读、不等快照代次。V3 的"唯一信号被吞掉"因此不再成立；ADR-0006 修订五/七的后续
settled pass 重新有了触发源。仍会被吸收的只剩容差内偏差（夹取 ≤2pt）与用户恰好在窗内把窗口
挪到期望 frame 容差范围内这两种情形。

**已有测试。** `scripted_reconcile_writes_only_an_externally_displaced_window_and_absorbs_the_echo`
（`tests.rs:6037`）、`directional_hotkey_floating_move_absorbs_its_echo_but_an_unrelated_move_stays_dirty`
（`:8732`）、`floating_move_echo_suppression_stays_window_scoped_typed_and_time_bounded`
（`:9078`）钉住抑制的窗口/类型/时间边界（行号为审计起点值）。回声诊断由
`an_absorbed_layout_geometry_echo_leaves_one_info_diagnostic_per_round` 与
`facts_that_are_not_absorbed_leave_no_echo_diagnostic` 钉住（每窗口每轮一条、未被吸收与过期
不产生诊断）。期望 frame 比对的五条行为由 `an_echo_whose_window_server_frame_matches_the_write_is_absorbed`、
`an_echo_whose_window_server_frame_contradicts_the_write_is_a_real_change`、
`a_geometry_fact_outside_the_echo_round_is_untouched`、
`an_echo_without_a_recorded_expectation_is_absorbed_with_a_diagnostic` 与
`an_echo_with_an_unreadable_window_server_frame_is_absorbed_with_a_diagnostic` 钉住（`e7cf2e43`）。

---

## V4（中）保留的焦点事实缺少新鲜度排序

**场景。** `ApplicationActivated` 的即时读取与 `AXFocusedWindowChanged` 触发的 focused-only
刷新几乎同时发生。

**现在的行为。**
- `focused_window_now` 在读完后调用 `note_live_focused` 写回保留事实
  （`crates/spool-platform/src/system_desktop.rs:384`、`crates/spool-platform/src/window_snapshot.rs:356`）。
- AX 通知走 `refresh_focused_fact` → `refresh_focused`：先在锁外做 AX 读，再拿锁覆盖
  （`crates/spool-platform/src/window_snapshot.rs:454`，调用点
  `crates/spool-platform/src/system_observation.rs:190`）。
- 两处都无条件 `replace_recent_focused`（`:221`），没有代次、序列或时间戳。锁外先读的旧结果
  可以后写，覆盖较新的 live 答案。
- 快照发布路径有 `invalidation_epoch` 保护（`:243`），focused-only 路径没有等价的保护。

**违反。** 约束 1：同一事实的两个来源之间无法比较新旧；这正是 ADR-0032 "来源 + 取得时刻"要求
的最小反例。

**建议修法。** 在为 AX 读**之前**取一个单调序列号（或复用 invalidation epoch），写回时只接受
序列号不小于当前值的写入。`note_live_focused` 与 `refresh_focused` 走同一条写入路径。

**已有测试。** `a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending`
（`crates/spool-platform/src/window_snapshot.rs:719`）只覆盖串行情形，没有并发/旧读后写。

---

## V5（中）生命周期退出在部分失败时清掉重试意图

**场景。** 多显示器，`displays()` 在逐 Space 退出之间瞬时失败一次（锁屏、权限抖动）。

**现在的行为。** `exit_maximize_in_all_spaces` 用 `|=` 聚合
（`crates/spool-daemon/src/engine_host.rs:979`），任一 Space 成功即返回 true；
`finish_maximize_lifecycle_exits` 随即清掉 `displays_changed`
（`crates/spool-daemon/src/engine_host/reconcile.rs:332`）。失败的 Space 的 Maximize 与其 park
窗口不会再被这条路径重试——只有等下一次 `DisplaysChanged` 或用户操作。

**违反。** 约束 3：失败被成功掩盖，重试意图被丢弃。

**建议修法。** 与 V1 同一个机制：逐 Space 记录结果，只有全部处理完才清位；失败的 Space 保留待办并
报诊断。票 01 一并处理。

**已有测试。** `display_change_exit_retries_after_the_display_inventory_becomes_readable`
（`tests.rs:3482`）覆盖**全部**失败的重试，没有覆盖"部分成功、部分失败"。

---

## V6（中低）替身截图 resize 在控制宽限期被跳过却上报成功

**场景。** 用户在替身上按关闭/最小化，控制动作的宽限期（`control_grace_timeout`）还没结束，
同时截图 worker 因为目标比例变化发出 `ResizeRequest`。

**现在的行为。**
- `ManagedStandIns::drain_events` 在 `control_grace` 命中时对 `ResizeRequest` 直接返回
  `Ok(())`，不 park（`crates/spool-daemon/src/standin_host.rs:239`）。
- `finish_resize` 因此把 `resized_ratio` 记为已达成，不再请求 resize
  （`crates/spool-daemon/src/snapshot_worker.rs:146`）。
- 之后的抓取仍按旧比例，画面被拉伸到替身矩形；本次 generation 内没有再次 resize 的入口。

**违反。** 约束 3（跳过被上报为成功；失败没有诊断与后续入口），并产生错误的抓取证据。

**建议修法。** 给 `SnapshotRuntime::resize_completed` 增加一个"deferred / skipped"结果，或让
worker 在收到跳过时保留 `resize_requested`，等宽限期结束后由下一次 tick 重发；不要写
`resized_ratio`。

**已有测试。** `resize_requests_are_written_on_the_calling_engine_loop_thread`
（`crates/spool-daemon/src/standin_host.rs:537`）只测正常路径；宽限期测试
（`tests.rs:14864`、`:15076`）不涉及 `ResizeRequest`。

---

## V7（低）替身重建沿用旧的截图目标

**场景。** 显示器/分辨率变化后，替身的 Space 或矩形不匹配，触发销毁重建。

**现在的行为。** `rebuild_pending_standins` 用 `cached_rebuild_rect` 取**新**布局矩形，却注册
dismiss 时捕获的 `entry.snapshot_target`（`crates/spool-daemon/src/engine_host/standin_space.rs:456`；
capture 在 `:358`）。新矩形配旧 `target_aspect_ratio` / `best_capture_size`，worker 会把真实
窗口 resize 到旧尺寸，抓到的画面再被拉伸到新替身。下一次标准布局趟重算 target 后才修正。

**违反。** 约束 1（旧目标压过新布局事实），窗口期短，表现为画面比例错误。

**建议修法。** 注册前从 `LayoutMemory` 当前状态重算 `SnapshotTarget`（与 `prepare_effect` 同一
来源），而不是复用 dismiss 时的快照；或者重建时丢弃 target，等下一次布局趟注册。

**已有测试。** 无。

---

## V8（低）对账完成计数把失败趟算作完成

**场景。** Visible Space 的成员读取或显示器清单不可读。

**现在的行为。**
- `on_tick` 在 `prepare_window_snapshot()` 成功后立刻 `completed_reconciles += 1`，之后才
  `sync_windows()`（`crates/spool-daemon/src/engine_host/reconcile.rs:172`）；`sync_windows`
  失败只会置重试标记（`crates/spool-daemon/src/engine_host.rs:2458`）。
- 显示器清单不可读时 `VisibleSpaceSync { visible: None, complete: true }`
  （`crates/spool-daemon/src/engine_host.rs:2513`），Manual Reconcile 把它当完整趟并计数
  （`crates/spool-daemon/src/engine_host/reconcile.rs:321`），尽管它一个成员都没读到。
- `status.engineLoop.completedReconciles` 因此无法区分"收敛完成"和"一直重试"。

**违反。** 约束 3 的报告面：失败没有被如实记录，反而被计为成功。状态本身没有被回滚，所以严重度低。

**建议修法。** 只在 `VisibleSpaceSync::complete == true` 且 `visible.is_some()` 时计数；增加
`incompleteReconciles` / `lastReconcileOutcome` 字段，或在现有的
`dirty_reason_counts.reconcileFactsUnreadable` 上给出解释。

**已有测试。** 有完成计数存在性测试（`tests.rs:4894`、`:5810`、`:5896`），没有"失败趟不计数"的
用例。

---

## V9（低）多屏对账结束后 current Space 可能停在遍历残值

**场景。** 多显示器，活动显示器报告不出 `current_space`（SkyLight 半读失败），或恢复那一刻的
`displays()` 读失败。

**现在的行为。** 对账按 `BTreeMap` 顺序遍历 Visible Spaces
（`crates/spool-daemon/src/engine_host.rs:2544`），结束时用
`if let Ok(displays) = self.desktop.displays() && let Some(space) = …` 恢复活动 Space
（`:2566`）。条件不成立时 `engine.current_space()` 保持为**最后遍历到的** Space——一个没有事实
依据的派生值。随后 `present_backdrop`（`:3456`）与不切换 Space 的命令都把它当 current。

**违反。** 约束 1 的边界：不是"旧事实赢了"，而是后台 pass 留下了一个没有事实依据的派生状态。

**建议修法。** 遍历前记住进入时的 `current_space`，恢复失败时回到它；若它也不可见，用
`read_active_space()`（已有、带诊断）或干脆不改变。

**已有测试。** 无。

---

## V10（低）底板可见性判断使用只在快照发布时更新的保留事实

**场景。** 窗口进出原生全屏或改变尺寸，快照代尚未发布时调用 `present_backdrop`（焦点采纳、
`SpaceChanged`、指针移动都会直接调用）。

**现在的行为。** `visible_backdrop_surfaces` 用 `latest_window_fact` 判断窗口是否覆盖整屏
（`crates/spool-daemon/src/engine_host.rs:3568`），该事实只在 `publish` 时更新
（`crates/spool-platform/src/window_snapshot.rs:243`）。比它新的真实 frame / fullscreen 尚未
进入保留事实，于是底板可能该隐藏时显示、该显示时隐藏。

**违反。** 约束 1 的弱形式，纯呈现层，无持久后果，一次快照代内自愈。

**结论。** 裁决 1 已选择维持现状、不补延迟验证（ADR-0014 §4「已裁决」），因此这条按已知呈现延迟
记录，不单独拆票。

**已有测试。** 无。

---

## V11（争议）Maximize 目标在实时焦点读失败时回退到旧快照或引擎 owner

`system_focused_managed_window`（`crates/spool-daemon/src/engine_host.rs:1348`）在
`focused_window_now()` 失败时依次回退到 `focused_window()`（最近发布的 generation）与
`engine.focused_window_id()`。按约束 3 的字面，读失败应留给下一次用户动作；代码明确选择"宁可
作用在旧焦点上，也不要热键无反应"。裁决见 spec 开放裁决 2。

## V12（争议）Maximize 退出的三态判断使用保留约束

`maximize_exit_placements` 用 `LayoutMemory::known_limits` 决定窗口退出后是 Normal 还是
SnapshotProxy（`crates/spool-daemon/src/engine_host.rs:815`）。窗口在最大化期间改变最小尺寸时，
退出会按旧约束落写；`verify_maximize_exit_layout`（`:920`）会用 CG bounds 发现不符并置脏重试，
所以能自愈。争议点：这是"用保留事实换退出不阻塞"的有意取舍，还是应该先做一次 cheap bounds 读。
裁决见 spec 开放裁决 3。

## V13（争议）系统说"没有应用持有焦点"时保留旧 Focus Owner

`check_and_update_focus` 的 `Ok(None)` 分支只刷新 backdrop，保留旧 Focus Owner
（`crates/spool-daemon/src/engine_host.rs:3244`）。这是完整答案（不是读失败），但引擎继续把旧
窗口当焦点。是否要清成 `FocusOwner::None`、以及桌面焦点如何呈现，需要产品裁决。
见 spec 开放裁决 4。

---

## 正例（本次审计确认已经符合原则的实现）

1. **焦点写回。** `focused_window_now` 把实时读采纳后写回保留事实
   （`crates/spool-platform/src/system_desktop.rs:384`），且 port 契约把这条要求写进了文档
   （`crates/spool-domain/src/ports.rs:236`）。`637437f6` 的修复方式本身就是本 ADR 的范例。
2. **不可读 ≠ 不可见。** `space_is_visible` 在显示器清单不可读时返回 `None`
   （`crates/spool-daemon/src/engine_host.rs:2646`），所有调用点都不把 `None` 当成隐藏。
3. **焦点读失败的有界重试。** 保留旧 owner、每个 episode 只报一条诊断、最多 3 次重试，然后交给
   下一次系统事件（`crates/spool-daemon/src/engine_host.rs:3363`）。
4. **手势冻结 + 新事实作废。** Slot Drag 在 MouseDown 冻结树/比例/层序，`is_valid`
   （`crates/spool-domain/src/slot_drag.rs:177`）在 Space、树或 profile 变化时作废手势，而不是用
   冻结状态去覆盖新事实。
5. **Manual Reconcile 的 `Retrying`。** 成员不可读时返回 `retrying` 并置重试标记，不谎报 `ran`
   （`crates/spool-daemon/src/engine_host/reconcile.rs:318`）。
6. **写拒绝保留旧 park 效果。** `keeps_parked_proxy` 让被拒绝的可见写入不覆盖旧的停放记录，
   下一趟可以继续重试（`crates/spool-domain/src/layout.rs:870`）。
7. **来源优先级成文。** `filter_size` 规定 CG bounds 优先、AX frame 仅作缺失兜底
   （`crates/spool-domain/src/window.rs:379`），是 ADR-0032 要求的最小先例。
8. **SpaceAffinity 的"不可读不新建绑定"。** `None` 的可见性永远不会 order-in
   （`crates/spool-platform/src/overlay.rs:107`），避免用猜测创建新的 Space 绑定。

## 探针（只记录，不修）

以下属于测试设施，审计不判违规、不提修复：

- `SPOOL_SYSTEM_PROBE_WINDOW_IDS` 把对账的事实全集缩到探测窗口
  （`crates/spool-daemon/src/engine_host.rs:2395`、`:2727`）。开着它时真实窗口对引擎不存在，
  这是刻意的窗口集收窄，不是事实排序问题。
- `SPOOL_E2E_QUEUE_RECONCILE` 关闭 `Dragging` 闸门以测试 `queued`
  （`crates/spool-daemon/src/lib.rs:809`）。
- `SPOOL_DEBUG_POINTER` 与 probe 诊断（`probe pointer event`、`probe interactive layout`）只读，
  不改变状态。
- `SPOOL_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS` 注入 engine loop 延迟
  （`crates/spool-daemon/src/engine_loop.rs:161`），release 编译时不存在。

## 方法与边界

- 只读代码与既有测试；不运行全量测试、真机回归或护栏脚本。
- 每条结论都回到拥有该事实的代码行；"是否已有测试"以测试名 + 行号给出，未检查测试是否会在
  修复后必然失败（那是实现票的工作）。
- 未审计的相邻区域：`config` 加载与 profile 持久化（与运行时排序无关）、`hotkeys` 路由、
  rescue/restore 的几何策略（除 V12 引用的 `LayoutMemory` 输入外）、Swift App 侧。
