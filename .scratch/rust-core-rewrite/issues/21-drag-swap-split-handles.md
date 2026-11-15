# 21: 迁移真实/替身拖动换位与分割把手

**需要构建：** 用户可以按住 `<cmd+alt>` 拖动真实或替身窗口，在松手时与光标下容器交换槽位；分割把手继续调整比例，拖动期间布局闸门与预览行为保持现有语义。

Blocked by: 19, 20

Status: ready-for-agent

- [ ] 真实窗口拖动使用当前层序阅读选择光标下树内窗口，忽略 Spool 自身和其他层。
- [ ] 修饰键只认按下时刻；中途按键不改变本次手势。
- [ ] 拖动期间 Gate 保持关闭且不额外置脏；成功换树后只请求一次对账，未命中不换树。
- [ ] 替身拖动与真实拖动共享 Gate，但不会错误提前结束另一方。
- [ ] 分割把手、拖拽 Overlay、焦点气泡和光标更新完成 parity。
- [ ] 真实 AppKit/WindowServer probe 与相关 Drag、ModifierDragSwap、SplitHandle suites 的终态替代通过。
