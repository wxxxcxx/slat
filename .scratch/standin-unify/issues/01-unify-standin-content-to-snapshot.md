# 01: 替身内容统一为截图

**需要构建：** 装上任何被停放的窗口时，Spool 都只在场上立一个带截图的替身，不再出现「只有图标」的第二种替身。容器小到低于最小约束时也照样显示同比例缩放的截图并持续刷新；截图权限被拒或抓取失败时，替身停在毛玻璃底板加应用徽标上，并如实记一条诊断。

**阻塞于：** 无（可立即开始）

**Status:** ready-for-agent

**Requires:** none

**Type:** task

- [ ] `WindowTileState` 删掉 `IconOnlyProxy`，只剩 Normal、Centered、Snapshot Proxy 三态；装不下且低于最小约束时一律产出 Snapshot Proxy，仍带 `target_aspect_ratio` 与 `best_capture_size`。
- [ ] `LayoutEffect` 删掉 `IconProxy`，`prepare_effect` 的代理分支只剩「present 截图内容 + `register_snapshot`」与 `dismiss` 两类。
- [ ] `StandInContent` 删掉 `IconOnly` 取值，只保留 `Snapshot(Option<WindowScreenshot>)`；`ManagedStandIns` 中 `PermissionDenied` / `Unavailable` 并入无截图路径（留旧帧或仅徽标）并记诊断，不再 `present(IconOnly)`。
- [ ] 任意代理态都注册截图 target；小容器与其余代理态一样按 `snapshotRefreshIntervalMs` 节流，不额外降频。
- [ ] 删除 `LayoutConfig.iconOnlyThreshold`、配置解析里的对应字段、README 配置表示例与相关测试；既有 `config.lua` 残留该全局变量时静默忽略，整份配置不回退。
- [ ] 确定性测试：低于最小约束的小容器评估为 Snapshot Proxy（不再有 Icon-Only），并带 `target_aspect_ratio` 与 `best_capture_size`；任意代理态都注册截图 target；权限被拒后内容为无截图且记诊断；旧帧在新帧到达前保留。
- [ ] 确定性测试：配置里残留 `iconOnlyThreshold` 时其余字段照常生效、配置不回退到默认。
- [ ] 更新 `.scratch/rust-core-rewrite/test-ledger.toml`：把删除或改名的 icon-only 测试在同一次提交里登记，并写明可执行替代 evidence。
- [ ] 修订 `docs/agents/real-machine-regression.md` 中 `RM-CAPTURE-001` 对 Icon-Only 的断言，使其只断言三态模型与徽标可见性；System probe 对 Icon-Only 状态的断言改写进 ticket 02 的验收项（probe 是代码，不属于本轮文档）。
- [ ] 真机项：`RM-CAPTURE-001` 重新采集并通过（待人工验收，需 `screen-recording`、`skylight`、`accessibility` profile）。
- [ ] `cargo test -p spool-domain`、`cargo test -p spool-daemon`、`cargo test -p spool-platform` 与受影响下游通过；提交前在最终代码树运行一次 `./scripts/check`。

## Answer

（实现完成后填写：改动摘要、执行命令与结果、真机边界。）
