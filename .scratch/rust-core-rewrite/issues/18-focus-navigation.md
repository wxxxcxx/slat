# 18: 迁移方向焦点与焦点视觉

**需要构建：** Rust daemon 支持现有全部方向焦点命令，焦点结果由 i3 风格树遍历决定，并通过真实窗口 raise/activate 与焦点气泡呈现。

Blocked by: 17

Status: ready-for-agent

- [ ] `focus left/right/up/down/parent/child/next/prev` 与 floating/tiling 切换完成 parity。
- [ ] 方向选择只沿树和 focus stack 计算，不读取窗口几何。
- [ ] `off/on/force/workspace` 回环策略保持现有行为。
- [ ] 真实窗口 activate/raise 与焦点气泡位置、层级、显示/隐藏行为完成 parity。
- [ ] 窗口消失、树为空和焦点 owner 切换时行为一致，无悬空焦点。
- [ ] 相关 Focus、ContainerTree focus、ContainerUnder、FocusBackdrop Swift suites 有终态替代。
