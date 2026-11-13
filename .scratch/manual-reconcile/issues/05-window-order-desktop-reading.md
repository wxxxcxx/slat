# 05: 窗口层序进入 Desktop Reading

**需要构建：** 真实窗口拖动只通过 `Desktop Reading` 获取光标下的窗口层序，并选择最靠前、属于当前 `Container Tree` 的窗口。Spool 覆盖层、替身、浮动窗口和无关窗口不会导致选错对象，测试可由 `FakeDesktop` 预设层序而不启动真实 WindowServer。

**阻塞于：** 01 — 锁定 daemon 的 AppKit 事件入口先决条件

**状态：** ready-for-agent

- [ ] `Desktop Reading` 提供只读能力：给定引擎坐标中的点，返回该点下窗口 ID 的从前到后顺序。
- [ ] 生产读数由系统能力层实现，WindowServer 层序读取不会出现在协调器或引擎的其他位置；协调器不得直接调用 `CGWindowListCopyWindowInfo`。
- [ ] 协调器按返回顺序选择第一个属于当前 `Container Tree` 的窗口；Spool 自身覆盖层、替身、浮动窗口和其他非树窗口由成员筛选自然排除。
- [ ] `FakeDesktop` 可以预设窗口层序，测试不依赖真实 WindowServer。
- [ ] `kCGWindowBounds` 到 `Rect` 的转换只有一份实现，现有窗口枚举与新的层序读取共用它。
- [ ] 测试覆盖最上层为非树窗口而第二层为树内窗口、Spool 自身层序项、多个树内窗口及无关窗口，并证明最终选择正确。
- [ ] 真机在目标窗口上方放置一个覆盖窗口，按住 `cmd+alt` 按下时仍选择层序较下但属于当前树的窗口。
- [ ] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。
