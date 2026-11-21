# 06: Stage Manager 开启时全局暂停并在关闭后恢复

Status: ready-for-agent

Blocked by: 05 - 对账改为幂等 diff 并降级 Manual Reconcile

Requires: macos-27, accessibility, screen-recording, stage_manager, system-settings

**需要构建：** Stage Manager 开启时，Spool 进入全局暂停，停止窗口写入、reconcile 落地和布局命令，取消活动手势并隐藏替身、Split Handle 与焦点气泡，但保留 Window Chain、Slot Profile、焦点和 Dirty Mark；关闭 Stage Manager 后，如果用户自己的 tiling 开关仍开启，Spool 自动恢复并触发一次 reconcile。菜单栏和 status 明确显示「暂停（Stage Manager）」。

- [ ] 平台 adapter 读取 `com.apple.WindowManager` 的 `GloballyEnabled`，并通过 NSWorkspace 变化通知把布尔事实推给 daemon；domain 不直接读取 defaults 或 AppKit 类型。
- [ ] Stage Manager 开启后，所有窗口写入、布局类命令、Manual Reconcile 落地和交互提交停止；被拒绝的命令返回明确暂停结果而不是假成功。
- [ ] 暂停时取消活动或待处理的 pointer gesture，隐藏替身、Split Handle、拖拽反馈与焦点气泡。
- [ ] 暂停期间保留每个 Known Space 的 Window Chain、Slot Profile、Focus、Floating Layer 和 Dirty Mark，不把系统舞台变化误当成关闭/重开发窗口。
- [ ] 重复的相同 Stage Manager 通知幂等；检测读取失败记录诊断并保持上一稳定状态，不把失败当成开启，也不永久锁死 daemon。
- [ ] status 同时暴露用户 `tilingEnabled`、`effectiveTilingEnabled` 与 `pauseReason`；Stage Manager 暂停时 `pauseReason = stageManager`。
- [ ] Swift App 经 Local IPC 读取暂停事实后，菜单栏状态项与菜单面板显示「暂停（Stage Manager）」，布局菜单项禁用，不新增 App 侧引擎或 fallback。
- [ ] Stage Manager 关闭后，若用户 tiling 意图仍开启则执行一次恢复 reconcile；若用户已关闭 tiling 则保持关闭，不得自动替用户打开。
- [ ] deterministic EngineHost/fake observer、CLI contract 与 staged App E2E 覆盖开/关、幂等通知、暂停命令拒绝、UI 隐藏、状态展示与恢复。
- [ ] 真实机器新增 `RM-STAGE-001` human-required case，使用 `stage_manager` 与 `system-settings` profile 实际切换 Stage Manager，验证菜单状态、无窗口写入、恢复以及链/profile 保留；profile 不可用时保持 `BLOCKED`，不得写成 PASS。
