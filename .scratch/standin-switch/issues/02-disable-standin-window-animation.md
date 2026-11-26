# 02: 关闭替身窗口的系统动画

**需要构建：** Spool 创建替身 NSWindow 时显式使用 `NSWindowAnimationBehavior::None`；真实窗口的 AX 写入继续使用既有 enhanced-UI 无动画协议。用户不会看到替身淡入或淡出。

Blocked by: 01（先显示真实窗口再撤销替身）

Requires: macos-27, accessibility, screen-recording

Status: resolved

Evidence: .scratch/standin-switch/evidence.json

Type: task

- [x] `SystemStandInPresenter` 创建的每个替身窗口 animation behavior 为 None，重复 present 与 dismiss/recreate 后仍为 None。
- [x] platform attributes 暴露可机械断言的 animation behavior；system probe 对生产替身窗口校验 None，而不是只校验一个独立 NSWindow。
- [x] 真实窗口 frame 写入仍在 `AXEnhancedUserInterface` 作用域 guard 内完成；不引入 `NSAnimationContext` 控制外部应用。
- [x] 切换前后 level、transient、managed、all-Spaces、圆角、遮罩、阴影规格不变。
- [ ] `RM-CAPTURE-001` 真机 PASS；`RM-VISUAL-002` 由 03 人工观察，未观察不得写成 PASS。（`environment-blocked / 待人工验收`：本轮按要求未运行 `./scripts/test-system` 或任何 RM-* 真机测试；`macos-27` / `accessibility` / `screen-recording` 均保持 BLOCKED，不写成 PASS。）
- [x] `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 全绿；`./scripts/test-system` 与 RM-* 真机项按要求未执行，登记为 `environment-blocked`，不冒充 PASS。

## Answer

已实现。`SystemStandInPresenter` 在创建每个替身 `NSWindow` 时显式调用 `setAnimationBehavior(NSWindowAnimationBehavior::None)`；该常量是模块内唯一来源，创建后不会因为重复 `present` 或 `dismiss` 后重新创建而改变。`window_attributes` 现在暴露 `animation_behavior` 与 `has_shadow`，让确定性测试和系统 probe 都能机械读取生产替身窗口的事实。

`spool-system-probe` 的 `RM-CAPTURE-001` 路径不再只检查 level/transient/managed/all-Spaces，还要求生产替身窗口的 `animation_behavior` 等于 `None` 且有阴影；随后 dismiss 两次、重新呈现同一个替身，再逐项比较 level、transient、managed、all-Spaces、圆角、遮罩、截图拉伸/填充与阴影，确保重建后的窗口没有回退到 AppKit 默认动画。本轮按要求没有运行该 probe。

真实窗口路径：`SystemWindowWriter::place` 与交互路径 `place_interactive` 都在 `with_enhanced_ui_disabled` 作用域内完成完整的 position/size/position AX 写入；没有引入 `NSAnimationContext`，也没有声称可以改写外部应用的 `NSWindow.animationBehavior`。ADR-0021 的 `InstantTransition` 仍是唯一过渡策略接缝，本票未新增第二套动画接口。

### Verification

- `cargo test --workspace`：PASS；全部 workspace suites 通过（lifecycle 三例在沙箱内报 `daemon never became live`，按既有失败簇在沙箱外重跑 3/3 PASS 后完整套件 PASS）。
- `swift test --package-path .`：PASS，15 tests / 3 suites。
- `./scripts/check`：PASS，workspace checks 与 document contracts 通过。
- `./scripts/test-fast`：PASS。
- `./scripts/test-contract`：PASS。
- `./scripts/test-e2e`：PASS，Rust-only lifecycle E2E checks passed。
- `./scripts/build`：PASS，staged `.build/product/`。

### Real-machine boundary

- `RM-CAPTURE-001`：`environment-blocked / 待人工验收`。按用户要求未运行 `./scripts/test-system` 或任何 RM-* 真机测试；系统 probe 已加入生产替身 animation-behavior 与 recreate 后属性一致性断言，但本轮没有执行。
- `RM-VISUAL-002`：`待人工验收`，由 03 号票的人类观察承担；未观察，不写成 PASS。

### Evidence

- 结构化证据：`.scratch/standin-switch/evidence.json`；`outcome: PASS` 仅覆盖确定性/契约范围，`environment_blocked` 单独记录未执行的真机入口。
- 运行时提交：`77590f86`；本 closeout 提交只更新 Ticket、spec Status 与 Evidence，不修改产品代码。

## Comments

- 外部应用窗口没有可由 Spool 写入的 `NSWindow.animationBehavior`；依据 `docs/reference/window-move-without-animation.md`，采用既有 AX enhanced-UI 路径。
