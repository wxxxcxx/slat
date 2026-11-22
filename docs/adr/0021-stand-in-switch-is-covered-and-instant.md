# 替身切换采用先覆盖后撤离的即时次序

替身与真实窗口切换时，桌面不能被露出来：进入 Snapshot Proxy / Icon-Only Proxy 必须先呈现替身，再停放真实窗口；回到 Normal / Centered 必须先成功发起真实窗口 frame 写入，再撤销替身。写入被拒绝时保留替身。该次序由布局写入路径固定，不依赖视觉偶合。

当前过渡策略是 `InstantTransition`，不执行渐隐渐现。未来动画只能扩展 `TransitionPolicy` / `TransitionKind` 并复用同一覆盖/撤离次序，不能重新发明第二条切换路径。

AppKit 的 `NSWindowAnimationBehavior::None` 只作用于 Spool 自己创建的替身窗口。其他应用的窗口由跨进程 AX 写入控制，现有 `AXEnhancedUserInterface` 作用域 guard 是仓库确认的无动画路径；不能把 `NSAnimationContext` 或 `NSWindow` 属性误认为能控制外部窗口。

## 考虑过的方案

- **回真实窗口时先撤替身再写 frame**：否决。AX frame 写入可能被应用异步处理，替身先消失会直接露出桌面或窗口跳动的中间态。
- **写入拒绝也撤替身**：否决。真实窗口没有确认进入目标位置时，替身是唯一仍然覆盖该容器的可见表面。
- **先做渐隐渐现再修次序**：否决。动画会放大空白帧，且本轮只要求即时切换；先稳定次序与策略接缝。
