# 17: 打通普通窗口的容器树与平铺写入

**需要构建：** Rust daemon 能为当前 Space 的普通窗口建立 Container Tree、计算并应用布局；用户可以启用/暂停平铺并翻转容器方向，且容器比例不因窗口尺寸限制而扭曲。

Blocked by: 15, 16

Status: ready-for-agent

- [ ] 实现容器树、窗口模型、布局计算和 WindowWriting port；AppKit/AX 类型只存在于 platform adapter。
- [ ] 普通窗口按当前活跃顺序建树，比例、gap、padding、方向翻转和多层 split 符合现有语义。
- [ ] Normal 与 Centered 两种状态可以通过真实窗口写入验证；窗口尺寸限制不修改容器几何。
- [ ] `toggle` 与 `layout horizontal|vertical` 的 RPC、CLI 输出、错误和退出码完成 parity。
- [ ] 布局写入失败产生诊断，不静默吞错。
- [ ] 相关 Tree、Layout、Toggle、LayoutCommand Swift suites 有终态替代，Rust domain/port/E2E 证据通过。
