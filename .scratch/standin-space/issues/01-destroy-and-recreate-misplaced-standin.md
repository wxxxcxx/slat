# 01: 发现替身贴错 Space 后销毁并在目标 Space 重建

**需要构建：** 每趟消费 Dirty Mark 的 reconcile 末尾，Spool 读取每个已呈现替身实际所在的 Space，与 engine 的 `window_space` 真值比较；不一致时 `dismiss` 该替身（销毁窗口并清掉 present 缓存），标记为待重建，等目标 Space 成为 Visible Space 时才重新 `present` 一次。后台期间不重建；同一 tick 最多重建 2 个；同一窗口连续失败 3 次放弃本轮并记日志，成功一次清零。

**阻塞于：** `standin-unify/01`「替身内容统一为截图」、`standin-unify/02`「替身应用图标徽标」

**Status:** ready-for-agent

**Requires:** none

**Type:** task

- [ ] `EngineStandIns` 暴露两项只读事实：已呈现替身的 `(engine window id, Spool 自有 NSWindow number)` 列表，以及单个替身自有窗口的 frame；两者都由 presenter 已有的 `window_attributes` 与自有 NSWindow 读取，不新开 SkyLight 直调，不让 `EngineHost` 直接依赖 AppKit 细节。
- [ ] 对账挂在「已消费 Dirty Mark 且 Gate 开放」的 reconcile 末尾，与成员/布局收敛同一拍；`SpaceChanged` 由既有 Dirty Mark 覆盖，事件回调里不同步执行；不新增节流定时器。
- [ ] 对每个已呈现替身，用既有 `DisplayAndSpaceReading::spaces_of_window` 查其 NSWindow number 实际所在的 Space；`engine.window_space` 是唯一真值，多 Known Space 命中取第一个。
- [ ] 实际 Space 不含应属 Space 时，先在待重建条目里捕获该替身当前的 content（上一张截图或无截图）与 snapshot target，再 `dismiss` 该替身并清掉 present/截图/snapshot 缓存，不做移动，不写真实窗口。
- [ ] Space 读取失败或返回空集合不算不一致：不 dismiss、不重建，只记信息级诊断。
- [ ] 待重建表属于呈现层、不持久化；`present` 成功、窗口不再平铺、`dismiss_all` 三者之一清除对应条目；`stop` 清空整表。
- [ ] 只有目标 Space 出现在当前 Visible Space 集合时才重建；同一 Space 多屏时用 owner display 的 `visibleFrame`；目标不可见时保持待重建且不触发任何 `present`。
- [ ] 重建只重新 `present` 替身：不重放 `apply_layout`、不写真实窗口、不读真实 window live frame；content 用销毁前捕获的截图，没有就用 `Snapshot(None)`；rect 用 `LayoutMemory.interaction_rect` 缓存，没有则计为一次失败而不是读 live frame。
- [ ] 销毁前捕获的 snapshot target 在重建时重新注册，使后台截图恢复刷新；三态模型下所有代理替身都注册 target（ADR-0025），因此重建时一律重新注册；捕获必须发生在 `dismiss` 之前，因为 `dismiss` 会清掉截图缓存。
- [ ] 单 tick 最多重建 2 个替身；同一窗口连续失败 3 次后放弃本轮，画一次无截图的 Snapshot 占位（含徽标，ADR-0025）并记 Error（含放弃原因），不再尝试第四次；成功一次清零；目标 Space 可见性发生一次转换时清除放弃标。
- [ ] 因单 tick 上限而未兑现的待重建条目必须 mark dirty，让下一趟消费 Dirty Mark 的 reconcile 继续重建；不能让它们停在后台无限等待。
- [ ] 重建成功后若窗口已不在平铺集合（`tiling_window_ids` 不含它），同步删除待重建条目，不等下一次 `retain_presented`。
- [ ] 诊断级别保持既有五档：发现错位、销毁、重建成功记 `Notice`；放弃本轮记 `Error`。新增 category `standin-space`（ADR-0011 修订一已记录）；字段含 `window`、`expectedSpace`、`actualSpaces`、`standinWindow`、`rebuildCount`、`abandoned`。
- [ ] 生产装配给呈现宿主注入独立的 `standin-space` 诊断实例（复用既有 log path 与 `FileDiagnostics`），不让 engine 诊断 sink 冒充呈现层日志；测试用 fake diagnostics 断言 category 与字段。
- [ ] 默认路径不打「一致」日志，避免每 tick 刷屏；读取失败另带 `reason` 字段。
- [ ] 确定性测试：替身被钉在错误 Space → 断言 `dismiss` 且出现在待重建表；目标 Space 尚不可见 → 零重建；目标 Space 成为前台 → 断言重建 `present` 一次且只一次；3 个待重建条目时单 tick 只重建 2 个，剩余条目在下一趟 reconcile 被重建；连续 3 次失败后不再尝试第 4 次；读取失败不触发销毁；`dismiss_all` / `stop` 后无重建。
- [ ] 确定性测试断言所有重建路径都没有真实窗口写事件、没有 live frame 读取；collection behavior 仍为 `Transient | IgnoresCycle`、非 `CanJoinAllSpaces`、非 Managed。
- [ ] `cargo test -p spool-domain`、`cargo test -p spool-daemon`、`cargo test -p spool-platform` 与受影响下游通过；提交前在最终代码树运行一次 `./scripts/check`。
- [ ] 真机双 Space 验收项：待人工验收（`03` 号票承载）。

## Answer

（实现完成后填写：改动摘要、执行命令与结果、真机边界。）
