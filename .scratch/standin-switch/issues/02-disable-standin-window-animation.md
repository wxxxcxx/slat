# 02: 关闭替身窗口的系统动画

**需要构建：** Spool 创建替身 NSWindow 时显式使用 `NSWindowAnimationBehavior::None`；真实窗口的 AX 写入继续使用既有 enhanced-UI 无动画协议。用户不会看到替身淡入或淡出。

Blocked by: 01（先显示真实窗口再撤销替身）

Requires: macos-27, accessibility, screen-recording

Status: ready-for-agent

Type: task

- [ ] `SystemStandInPresenter` 创建的每个替身窗口 animation behavior 为 None，重复 present 与 dismiss/recreate 后仍为 None。
- [ ] platform attributes 暴露可机械断言的 animation behavior；system probe 对生产替身窗口校验 None，而不是只校验一个独立 NSWindow。
- [ ] 真实窗口 frame 写入仍在 `AXEnhancedUserInterface` 作用域 guard 内完成；不引入 `NSAnimationContext` 控制外部应用。
- [ ] 切换前后 level、transient、managed、all-Spaces、圆角、遮罩、阴影规格不变。
- [ ] `RM-CAPTURE-001` 真机 PASS；`RM-VISUAL-002` 由 03 人工观察，未观察不得写成 PASS。
- [ ] `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-system`、`./scripts/build` 全绿。

## Comments

- 外部应用窗口没有可由 Spool 写入的 `NSWindow.animationBehavior`；依据 `docs/reference/window-move-without-animation.md`，采用既有 AX enhanced-UI 路径。
