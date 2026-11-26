# 06: Stage Manager 开启时全局暂停并在关闭后恢复

Status: resolved

Blocked by: 05 - 对账改为幂等 diff 并降级 Manual Reconcile

Requires: macos-27, accessibility, screen-recording, stage_manager, system-settings

Evidence: .scratch/chain-layout/evidence-06.json

**需要构建：** Stage Manager 开启时，Spool 进入全局暂停，停止窗口写入、reconcile 落地和布局命令，取消活动手势并隐藏替身、Split Handle 与焦点气泡，但保留 Window Chain、Slot Profile、焦点和 Dirty Mark；关闭 Stage Manager 后，如果用户自己的 tiling 开关仍开启，Spool 自动恢复并触发一次 reconcile。菜单栏和 status 明确显示「暂停（Stage Manager）」。

- [x] 平台 adapter 读取 `com.apple.WindowManager` 的 `GloballyEnabled`，并通过 NSWorkspace 变化通知把布尔事实推给 daemon；domain 不直接读取 defaults 或 AppKit 类型。
- [x] Stage Manager 开启后，所有窗口写入、布局类命令、Manual Reconcile 落地和交互提交停止；被拒绝的命令返回明确暂停结果而不是假成功。
- [x] 暂停时取消活动或待处理的 pointer gesture，隐藏替身、Split Handle、拖拽反馈与焦点气泡。
- [x] 暂停期间保留每个 Known Space 的 Window Chain、Slot Profile、Focus、Floating Layer 和 Dirty Mark，不把系统舞台变化误当成关闭/重开发窗口。
- [x] 重复的相同 Stage Manager 通知幂等；检测读取失败记录诊断并保持上一稳定状态，不把失败当成开启，也不永久锁死 daemon。
- [x] status 同时暴露用户 `tilingEnabled`、`effectiveTilingEnabled` 与 `pauseReason`；Stage Manager 暂停时 `pauseReason = stageManager`。
- [x] Swift App 经 Local IPC 读取暂停事实后，菜单栏状态项与菜单面板显示「暂停（Stage Manager）」，布局菜单项禁用，不新增 App 侧引擎或 fallback。
- [x] Stage Manager 关闭后，若用户 tiling 意图仍开启则执行一次恢复 reconcile；若用户已关闭 tiling 则保持关闭，不得自动替用户打开。
- [x] deterministic EngineHost/fake observer、CLI contract 与 staged App E2E 覆盖开/关、幂等通知、暂停命令拒绝、UI 隐藏、状态展示与恢复。
- [x] 真实机器新增 `RM-STAGE-001` human-required case，使用 `stage_manager` 与 `system-settings` profile 实际切换 Stage Manager，验证菜单状态、无窗口写入、恢复以及链/profile 保留；profile 不可用时保持 `BLOCKED`，不得写成 PASS。

## Answer

已实现 Stage Manager 全局暂停：`spool-platform` 读取 `com.apple.WindowManager/GloballyEnabled` 并在 NSWorkspace 通知后推送纯布尔事实，daemon main loop 将其收敛为用户 tiling 意图之外的 `pauseReason=stageManager`。暂停时布局 RPC、Manual Reconcile、pointer 交互与 settled/interactive 写入被拒绝或排空，替身、Split Handle、拖拽反馈和焦点气泡全部隐藏；Window Chain、Slot Profile、Focus、Floating Layer 与 Dirty Mark 保留。重复通知幂等，读取失败只记录诊断并保留上一稳定状态。

status 现在同时输出 `tilingEnabled`、`effectiveTilingEnabled` 与 `pauseReason`。Swift App 只经 Local IPC 读取这些字段：暂停时菜单栏和菜单面板显示「暂停（Stage Manager）」，Reconcile、Window Chain、Rescue 等布局项禁用，并以后台 status 轮询避免阻塞 MainActor。Stage Manager 关闭且用户 tiling 仍开启时只触发一次恢复 reconcile；用户已关闭 tiling 时保持关闭。

`RM-STAGE-001` 已登记为 human-required case，带 `stage_manager` 与 `system-settings` profile、prepare/verify 指令和真实切换步骤。**本轮该 case 保持 BLOCKED，不是 PASS**：按用户要求没有运行 `test-system` / real-machine regression，没有切换 Stage Manager，也没有移动桌面窗口；菜单状态、无窗口写入、恢复与链/profile 保留仍待真机人工验收。

验收命令均通过：

```shell
./scripts/feature-preflight --json
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
```

Runtime commit: `204aceee065f71ee1f207b68de083deeba56e205`.

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴完成两轮评审；修复暂停期 graceful restore、周期状态轮询阻塞与菜单 autoenable 等问题后，最终均为 High 0 / Medium 0。
- 2026-11-22: `RM-STAGE-001` 待真机人工执行；当前状态为 `BLOCKED`，本票未把它或 deterministic tests 写成真机 PASS。
