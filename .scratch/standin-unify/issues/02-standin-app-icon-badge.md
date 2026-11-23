# 02: 替身应用图标徽标

**需要构建：** 场上的每一个替身都叠着它所属应用的小徽标——居中、按容器短边定比、最大 48pt——压在截图上。截图还没到时它就是毛玻璃底板加徽标；截图到了就叠在截图上。它标明的是「这是替身窗口」，而不表示「这个窗口没有截图」。

**阻塞于：** 01「替身内容统一为截图」

**Status:** ready-for-agent

**Requires:** none

**Type:** task

- [ ] 恢复 `8c93bba7` 的居中定比 `icon_frame`：边长 = `min(容器宽, 容器高) * icon_side_fraction`（默认 0.4），上限 `icon_max_side`（48pt），位于替身正中；不要用 `67864fc6` 之后铺满 bounds 的版本。
- [ ] `icon_view` 在所有替身上都可见，叠在截图之上；保留现有 subview 次序（snapshot 在下、icon 在上）。
- [ ] 截图已到达时徽标仍可见并叠于截图之上；无截图时是底板 + 徽标，二者都不出现全空白。
- [ ] 徽标材质、比例与上限沿用 `StandInPresentationSpec` 的既有产品视觉值；不改 collection behavior、不改层级。
- [ ] 确定性测试：320×180 容器上徽标为 48pt 居中（达到上限）；更小容器按 0.4 定比且仍居中；截图到达前后徽标都保持可见。
- [ ] 若需断言徽标位置，扩展 `StandInWindowAttributes` 暴露徽标 frame，并补对应的平台层单测。
- [ ] System probe 只补徽标相关断言（徽标在截图上仍可见、居中定比、不超过 48pt）；三态模型与 `IconOnlyProxy` 的断言改写归票 01，本票不再重复声明。
- [ ] 真机项（实现提交后执行）：按 `docs/agents/commit-workflow.md` 运行 `RM-CAPTURE-001`，在 `## Answer` 记录 run ID 与徽标相关的观察结果；缺少 `screen-recording`、`skylight`、`accessibility` profile 时记 `BLOCKED` / `environment-blocked`，不得写成 PASS。人工视觉观察归 `standin-space/03`。
- [ ] `cargo test -p spool-platform`、`cargo test -p spool-domain` 与受影响下游通过；提交前 `./scripts/check` 通过。

## Answer

（实现完成后填写：改动摘要、执行命令与结果、真机边界。）
