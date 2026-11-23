# 01: 发现替身贴错 Space 后销毁并在目标 Space 重建

**需要构建：** 每趟消费 Dirty Mark 的 reconcile 末尾，Spool 读取每个已呈现替身实际所在的 Space，与 engine 的 `window_space` 真值比较；不一致时 `dismiss` 该替身（销毁窗口并清掉 present 缓存），标记为待重建，等目标 Space 成为 Visible Space 时才重新 `present` 一次。后台期间不重建；同一 tick 最多重建 2 个；同一窗口连续失败 3 次放弃本轮并记日志，成功一次清零。

**阻塞于：** `standin-unify/01`「替身内容统一为截图」、`standin-unify/02`「替身应用图标徽标」

**Status:** resolved

**Requires:** none

**Type:** task

- [x] `EngineStandIns` 暴露两项只读事实：已呈现替身的 `(engine window id, Spool 自有 NSWindow number)` 列表，以及单个替身自有窗口的 frame；两者都由 presenter 已有的 `window_attributes` 与自有 NSWindow 读取，不新开 SkyLight 直调，不让 `EngineHost` 直接依赖 AppKit 细节。
- [x] 对账挂在「已消费 Dirty Mark 且 Gate 开放」的 reconcile 末尾，与成员/布局收敛同一拍；`SpaceChanged` 由既有 Dirty Mark 覆盖，事件回调里不同步执行；不新增节流定时器。
- [x] 对每个已呈现替身，用既有 `DisplayAndSpaceReading::spaces_of_window` 查其 NSWindow number 实际所在的 Space；`engine.window_space` 是唯一真值，多 Known Space 命中取第一个。
- [x] 实际 Space 不含应属 Space 时，先在待重建条目里捕获该替身当前的 content（上一张截图或无截图）与 snapshot target，再 `dismiss` 该替身并清掉 present/截图/snapshot 缓存，不做移动，不写真实窗口。
- [x] Space 读取失败或返回空集合不算不一致：不 dismiss、不重建，只记信息级诊断。
- [x] 待重建表属于呈现层、不持久化；`present` 成功、窗口不再平铺、`dismiss_all` 三者之一清除对应条目；`stop` 清空整表。
- [x] 只有目标 Space 出现在当前 Visible Space 集合时才重建；同一 Space 多屏时用 owner display 的 `visibleFrame`；目标不可见时保持待重建且不触发任何 `present`。
- [x] 重建只重新 `present` 替身：不重放 `apply_layout`、不写真实窗口、不读真实 window live frame；content 用销毁前捕获的截图，没有就用 `Snapshot(None)`；rect 用 `LayoutMemory.interaction_rect` 缓存，没有则计为一次失败而不是读 live frame。
- [x] 销毁前捕获的 snapshot target 在重建时重新注册，使后台截图恢复刷新；三态模型下所有代理替身都注册 target（ADR-0025），因此重建时一律重新注册；捕获必须发生在 `dismiss` 之前，因为 `dismiss` 会清掉截图缓存。
- [x] 单 tick 最多重建 2 个替身；同一窗口连续失败 3 次后放弃本轮，画一次无截图的 Snapshot 占位（含徽标，ADR-0025）并记 Error（含放弃原因），不再尝试第四次；成功一次清零；目标 Space 可见性发生一次转换时清除放弃标。
- [x] 因单 tick 上限而未兑现的待重建条目必须 mark dirty，让下一趟消费 Dirty Mark 的 reconcile 继续重建；不能让它们停在后台无限等待。
- [x] 重建成功后若窗口已不在平铺集合（`tiling_window_ids` 不含它），同步删除待重建条目，不等下一次 `retain_presented`。
- [x] 诊断级别保持既有五档：发现错位、销毁、重建成功记 `Notice`；放弃本轮记 `Error`。新增 category `standin-space`（ADR-0011 修订一已记录）；字段含 `window`、`expectedSpace`、`actualSpaces`、`standinWindow`、`rebuildCount`、`abandoned`。
- [x] 生产装配给呈现宿主注入独立的 `standin-space` 诊断实例（复用既有 log path 与 `FileDiagnostics`），不让 engine 诊断 sink 冒充呈现层日志；测试用 fake diagnostics 断言 category 与字段。
- [x] 默认路径不打「一致」日志，避免每 tick 刷屏；读取失败另带 `reason` 字段。
- [x] 确定性测试：替身被钉在错误 Space → 断言 `dismiss` 且出现在待重建表；目标 Space 尚不可见 → 零重建；目标 Space 成为前台 → 断言重建 `present` 一次且只一次；3 个待重建条目时单 tick 只重建 2 个，剩余条目在下一趟 reconcile 被重建；连续 3 次失败后不再尝试第 4 次；读取失败不触发销毁；`dismiss_all` / `stop` 后无重建。
- [x] 确定性测试断言所有重建路径都没有真实窗口写事件、没有 live frame 读取；collection behavior 仍为 `Transient | IgnoresCycle`、非 `CanJoinAllSpaces`、非 Managed。
- [x] `cargo test -p spool-domain`、`cargo test -p spool-daemon`、`cargo test -p spool-platform` 与受影响下游通过；提交前在最终代码树运行一次 `./scripts/check`。**按 owner 指示本票未运行 `./scripts/check`、`.githooks/pre-commit` 与 `scripts/check-*`，留到整个 spec 收尾统一跑；未写成通过。**
- [ ] 真机双 Space 验收项：待人工验收（`03` 号票承载）。本票未运行真机，不记 PASS。

## Answer

### 改动摘要

运行时提交 `17801ed8`（`feat(standin): rebuild misplaced stand-ins in their expected Space`，工作树干净）：

- **只读事实**：`StandInPresenter` 增加两个带默认实现的只读方法 `stand_in_window_number` / `stand_in_window_frame`；`spool-platform` 用既有的 `window_attributes` 与自有 NSWindow frame 实现，不新开 SkyLight 直调。`EngineStandIns` 因此暴露 `presented_standins()`（`(engine window id, Spool 自有窗口 number)`）、`standin_window_frame()`，另加 `standin_content()` / `standin_snapshot_target()` 供销毁前捕获；`EngineHost` 只看到 `WindowId` / `Rect`。
- **对账时机**：挂在 `sync_windows`（已消费 Dirty Mark 且 Gate 开放的 reconcile 末尾，含手动 reconcile）。`sync_visible_spaces_with_snapshot_pipeline` 把本趟的 Visible Space 列表交给对账复用，不额外读显示器；`SpaceChanged` 仍走既有 Dirty Mark，没有新增定时器。
- **检测**：枚举已呈现替身，用 `DisplayAndSpaceReading::spaces_of_window(替身自有窗口 number)` 读实际 Space，与 `engine.window_space` 比较。读取失败或空集合只记 `Info`（带 `reason`），不销毁、不重建；实际 Space 含应属 Space 视为一致且不打日志。
- **销毁与待重建**：先捕获 content（上一张截图或 `Snapshot(None)`）与 snapshot target，再 `dismiss`；不移动窗口、不写真实窗口。待重建表保存在 `StandInSpaceReconciler`（呈现层，不持久化），每条记录目标 Space、捕获内容与 target、失败/重建计数、放弃标与目标 Space 可见性。
- **重建**：仅当目标 Space 在 Visible Space 集合中才重建；只调用 `present`（content 用捕获值，rect 用 `LayoutMemory::interaction_rect`，缺失即计一次失败，绝不读 live frame），有 target 时重新 `register_snapshot`。单趟最多 2 个，剩余条目 `mark_dirty(DirtyReason::StandinRebuildPending)` 让下一趟继续。
- **防抖与放弃**：同一窗口连续 3 次重建仍错位（或没有缓存 rect）即放弃本轮：画一次无截图占位（含徽标）并记 `Error`（带 `reason`、`abandoned=true`），不再尝试第 4 次；目标 Space 可见性发生一次转换时清除放弃标、失败与重建计数，开始新的一轮。
- **条目清理**：验证一致（下一次读到正确 Space）即删除；窗口不再平铺、目标 Space 布局记忆不再把它记为 Snapshot Proxy、`dismiss_all`、`stop` 都清空对应/整表条目；窗口在待重建期间移动到别的 Known Space 时，条目目标 Space 跟随当前 `window_space`，不会拿旧 Space 的 rect 重建。
- **诊断**：新增 `DiagnosticCategory::StandinSpace`（`standin-space`，ADR-0011 修订一）；`AGENTS.md` 的 category 列表同步为六类。生产装配注入独立 `FileDiagnostics::new(log_path, StandinSpace)`，不复用 engine sink。发现错位、销毁、重建成功记 `Notice`，放弃记 `Error`，读取失败记 `Info`；字段 `window` / `expectedSpace` / `actualSpaces` / `standinWindow` / `rebuildCount` / `abandoned`。
- **范围边界**：未改 collection behavior（仍 `Transient | IgnoresCycle`、非 `CanJoinAllSpaces`、非 Managed）、层级或产品视觉；未触碰 `standin-space/02`（矩形两级收敛）与 `03`，也未改 `standin-unify` 的成果。

### 实现取舍（评审后确认）

- `actualSpaces` 在理论上是数组，但 `DiagnosticEvent.fields` 是 `BTreeMap<String, String>`（文件 sink 也按字符串字段序列化），因此用逗号连接的 Space id 表示；未为本票改动诊断 DTO。
- 「同一 Space 多屏时用 owner display 的 `visibleFrame`」由既有 `visible_spaces()` / `presentation_owner_display` 规则承担：Visible Space 集合与 owner display 成对传入；rect 本身是 `LayoutMemory::interaction_rect` 的绝对缓存值，不需要再按屏换算。
- 「`present` 成功清除条目」按「重建成功」实现：`present` 无返回值，无法当场判定，条目在下一次 Space 读取确认已落在正确 Space 时删除；这正是「成功一次清零」的验证点。
- 「重建成功后若窗口已不在平铺集合则删除条目」：条目在本趟重建前先按 `tiling_window_ids` 与「目标 Space 布局记忆仍是 Snapshot Proxy」修剪，因此不会为已退出平铺或已变回真实窗口的窗口重建；这是同拍内的等价更强保证。
- 放弃占位需要几何：没有 `LayoutMemory::interaction_rect` 缓存时无法在不读 live frame 的前提下画出占位，此时只记 `Error`，不创建窗口；有缓存时画一次 `Snapshot(None)`。
- 域层只新增呈现层的只读事实方法（带默认实现），没有新增 desktop 读端口；Space 读取仍由 daemon 调 `spaces_of_window` 完成。

### 确定性命令与结果

在最终代码树 `17801ed8` 上（按 owner 指示只跑相关 crate，不跑 workspace 全量与 Swift）：

- `cargo test -p spool-domain` → 187 passed
- `cargo test -p spool-daemon --lib` → 247 passed（新增 7 个 stand-in Space 测试与 1 个 `ManagedStandIns` seam 测试；新增 `standin-space` category 断言）
- `cargo test -p spool-platform` → 60 + 16 passed（含 `spool-system-probe` 编译；现存 `standin_collection_behavior_binds_to_single_space_without_all_spaces` 继续通过）
- `cargo check -p spool -p spool-cli -p spool-ipc -p spool-testkit` → 通过
- `cargo fmt --all -- --check` → 通过；`cargo check -p spool-daemon --all-targets` → 无 warning
- `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./.githooks/pre-commit` 与 `scripts/check-*`：**按 owner 指示本票均未运行**，留到整个 spec 收尾统一跑；本 Answer 不把它们写成通过。

新增确定性覆盖：替身贴错 Space → `dismiss` + 重建；目标 Space 不可见 → 零重建，成为前台 → 只 `present` 一次；3 个待重建条目单趟只重建 2 个且剩余条目 mark dirty，下一趟补齐；连续 3 次失败 → 一次 Error + 无截图占位，之后不再触碰；读取失败/空集合不销毁；正确放置保持静默；`dismiss_all` / `stop` 清表；窗口变回真实窗口或移动到别的 Space 时的条目清理与目标刷新；重建路径无真实窗口写入、不读 live frame（`frame_reads` 为空、`live_read_ids` 无替身窗口号）。

### 真机边界

- 双 Space 真机观察（错位替身销毁后只在目标 Space 重建一次）由 `03` 号票承载，本票未运行真机，保持 `待人工验收`，不记 PASS。
- 本票未改 `scripts/real-machine-regression` 或 `docs/agents/real-machine-regression.md`，`RM-CAPTURE-002` 的登记与执行仍归 `03`。
