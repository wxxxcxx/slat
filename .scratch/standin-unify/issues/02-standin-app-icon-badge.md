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
- [ ] 修订 System probe 对 Icon-Only 状态的断言：改为断言三态模型下的徽标可见性（probe 是代码，真机再验）。
- [ ] 真机项：`RM-CAPTURE-001` 中徽标可见与三态模型断言重新采集并通过（待人工验收，需 `screen-recording`、`skylight`、`accessibility` profile）。
- [ ] `cargo test -p spool-platform`、`cargo test -p spool-domain` 与受影响下游通过；提交前 `./scripts/check` 通过。

## Answer

（实现完成后填写：改动摘要、执行命令与结果、真机边界。）
