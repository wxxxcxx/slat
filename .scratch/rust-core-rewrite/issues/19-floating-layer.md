# 19: 迁移浮动层与浮动命令

**需要构建：** 浮动窗口继续位于容器树之外；用户可以切换焦点层、移动/缩放浮动窗口，并在树与浮动层之间切换焦点窗口。

Blocked by: 18

Status: ready-for-agent

- [ ] 实现浮动分类、栈序、MRU 序和单一 FocusOwner，不把浮动节点塞进 Container Tree。
- [ ] `focus floating`、`focus tiling`、`move`、`resize`、`toggleFloating` 的 RPC、CLI 输出和退出码完成 parity。
- [ ] 浮动窗口被拒绝写入时返回 accepted + outcome，不误报传输失败。
- [ ] 浮动层 Z 序、焦点回退和树/浮层互转保持现有行为。
- [ ] 相关 Floating、WindowClassifier、FloatingGeometry 与指令 wiring suites 有终态替代，真实窗口写入 probe 通过。
