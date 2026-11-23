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
- [ ] 修订 `docs/agents/real-machine-regression.md` 中 `RM-CAPTURE-001` 对 Icon-Only 的**方法/Pass 文字**，改为三态模型（Normal / Centered / Snapshot Proxy）加徽标可见性的表述（本轮 docs 提交已改写 Pass 文案，实现提交后复核与代码一致）；人工视觉观察仍归 `standin-space/03`，本票不做人工签核。
- [ ] 改写 System probe 中对 `IconOnlyProxy` 状态的断言（probe 是代码）：匹配三态模型并保留徽标可见性断言。Probe 引用了本票删除的 `IconOnlyProxy`，01 落地后不改它 probe 将无法编译，因此这条归 01 所有。
- [ ] `scripts/real-machine-regression` 的 runner registry 里 `four-state` 字样属代码，与 probe 断言一起由票 01/02 的实现顺带改齐；`scripts/check` 的 runbook 逐字比对届时随之更新。本轮 docs 提交不动 runner registry，`RM-WRITE-001` 标题因此保持原文。
- [ ] 真机项（实现提交后执行）：按 `docs/agents/commit-workflow.md` 运行 `RM-CAPTURE-001`，并在 `## Answer` 记录 run ID 与结果；缺少 `screen-recording`、`skylight`、`accessibility` profile 时记 `BLOCKED` / `environment-blocked`，不得写成 PASS。
- [ ] `cargo test -p spool-domain`、`cargo test -p spool-daemon`、`cargo test -p spool-platform` 与受影响下游通过；提交前在最终代码树运行一次 `./scripts/check`。

## Answer

（实现完成后填写：改动摘要、执行命令与结果、真机边界。）
