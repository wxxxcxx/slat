# Stand-In Switch 规格

> **Status:** `ready-for-agent`

> 决策来源：ADR-0021「替身切换采用先覆盖后撤离的即时次序」、ADR-0014「事件路径不得观察自身或阻塞输入」、ADR-0011「引擎拥有 presentation」。实现前置事实见 `docs/reference/window-move-without-animation.md`。

## 问题陈述

窗口在真实显示与替身显示之间切换时，用户会看到桌面、窗口跳动或系统淡入淡出。恢复方向上，当前布局路径先撤销替身，再发出真实窗口的 AX frame 写入；应用处理 AX 写入不一定同步，于是替身消失与真实窗口到达之间可能出现空帧。进入替身方向已经有“先覆盖、后停放”的调用次序，但替身窗口仍使用 AppKit 默认窗口动画。

用户需要的是不可见切换：替身与真实窗口在同一布局趟次内完成交接，中间不露桌面；焦点继续按既有语义落定；圆角、遮罩与阴影保持现有呈现规格。

## 解决方案

- 保留进入代理态时的 **cover-first**：先呈现替身，再停放真实窗口。
- 将离开代理态改为 **reveal-first**：先成功发起真实窗口 frame 写入，再撤销替身。
- 真实窗口写入被拒绝时保留替身，不把失败伪装成已完成切换。
- 复用现有 `TransitionPolicy` 作为过渡策略接缝；默认 `InstantTransition` 只产生 `TransitionKind::Instant`，本轮不增加渐隐渐现。
- Spool 自有替身窗口显式设置 `NSWindowAnimationBehavior::None`。外部应用窗口继续走既有 `AXEnhancedUserInterface` 作用域写入协议；平台不声称能直接改写外部应用的 `NSWindow.animationBehavior`。
- Focus Owner、Window Chain、Slot Profile、Floating Layer、替身材质、圆角、遮罩与阴影规格均不因切换次序改变。

## 用户故事

1. 作为 Spool 用户，我希望容器从装不下窗口变为装得下窗口时，真实窗口先覆盖原容器，再让替身消失，以便切换时看不到桌面。
2. 作为 Spool 用户，我希望容器从装得下窗口变为装不下窗口时，替身先覆盖原容器，再让真实窗口离屏，以便看不到真实窗口横穿屏幕。
3. 作为 Spool 用户，我希望切换过程没有系统淡入淡出，以便布局变化立即落定。
4. 作为 Spool 用户，我希望应用拒绝真实窗口写入时仍看到替身，而不是看到空容器。
5. 作为 Spool 用户，我希望替身切换不抢焦点，以便焦点继续按既有平铺/浮动语义落在原窗口或当前有效焦点上。
6. 作为 Spool 用户，我希望替身在即时切换后仍保持原有圆角、遮罩与阴影，以便视觉规格不会因为关闭动画而退化。
7. 作为 Spool 维护者，我希望切换路径通过显式过渡策略表达即时或未来动画，以便新增动画时不必重写覆盖与撤离次序。
8. 作为 Spool 维护者，我希望确定性测试直接观察 presenter 与 writer 的调用次序，而不是依赖截图猜测中间帧。
9. 作为 Spool 维护者，我希望系统探针能读出生产替身窗口的 animation behavior，以便 AppKit 配置不再只靠代码审阅。
10. 作为 Spool 用户，我希望 settled reconcile 与 pointer-interactive layout 使用同一切换语义，以便边界状态不会因入口不同而闪烁。

## 实现决策

- `TransitionPolicy` 是唯一过渡策略 seam；当前默认实现为 `InstantTransition`。不新增第二套动画策略接口。
- 布局写入路径对“进入代理态”和“离开代理态”明确排序。离开代理态只有在 `place` 返回成功后调用 `dismiss`；失败结果照常进入 `LayoutPassReport`。
- `StandInPresenter` 继续只暴露呈现、撤销与截图注册，不向 domain 泄漏 AppKit 类型。
- `SystemStandInPresenter` 在创建替身 NSWindow 时设置 `NSWindowAnimationBehavior::None`，并在测试/系统探针可观察的 attributes 中暴露该事实。
- 外部真实窗口继续通过 `WindowWriting` 的 AX 路径写入；`AXEnhancedUserInterface` guard 保持在每次完整 frame 协议外，避免把外部窗口误描述为 Spool 可配置的 NSWindow。
- 切换不调用 `activate`、`raise`、`makeKey` 或任何焦点写入。既有 Focus Domain dispatch 在布局之外保持不变。
- `StandInPresentationSpec` 不新增动画字段；视觉值仍只在 `spool-domain::presentation` 定义。

### Grill 记录

- **实现风险：外部窗口动画无法通过 `NSWindow.animationBehavior` 控制。** 依据仓库的无动画研究文档，采用 AX enhanced-UI 路径；`NSWindowAnimationBehavior::None` 明确施加于 Spool 自有替身。
- **实现风险：写入方向是异步 AX 请求。** 最小惊讶决策是把“成功发起写入”定义为交接点，并在同一 layout pass 内立刻撤销替身；不增加读回等待，避免违反事件路径不得阻塞输入的既有约束。
- **实现风险：写入失败时若撤替身会暴露桌面。** 决策是保留替身，报告 rejected write，等待后续 reconcile 重试。
- **实现风险：已有 `TransitionPolicy` 是否足够。** 决策是复用；现有 `InstantTransition` 已覆盖本轮“默认 None”，未来可在同一 seam 加入新 kind。
- **实现风险：焦点与视觉可能被一并改动。** 决策是切换路径不调用焦点动作，不修改 `StandInPresentationSpec`；相应验收项只做反证。

## 测试决策

- 最高优先级的既有 seam 是 domain layout pass：用 recording `StandInPresenter` 与 recording `WindowWriting` 断言 presenter/writer 事件次序、拒绝语义和 transition kind。
- pointer-interactive layout 使用同一 layout pass seam，测试点击拖拽期间发生代理边界时的次序与当前策略。
- 平台 seam 是 `SystemStandInPresenter::window_attributes` 与 system probe：验证生产替身 NSWindow 的 animation behavior 为 None，而不是只测一个独立 NSWindow。
- 真机视觉结论仍属于 `RM-VISUAL-002` human-required；自动测试只能证明调用次序、属性与无阻塞协议，不能冒充人眼对像素的 PASS。

## 不在范围内

- 渐隐、淡入淡出、交叉淡化或任何时长动画。
- 修改 Focus Owner、键盘焦点、应用激活或 AXRaise 语义。
- 修改替身材质、圆角、遮罩、阴影、层级或 collection behavior。
- 为非 Spool 应用提供 `NSWindow` 级动画配置。
- 引入特权 helper、SIP-off、私有 SLS transform 或新的 AX 读回等待。
- 修改 Window Chain、Slot Profile 或布局几何算法。

## 补充说明

- “同一帧”在实现上定义为同一个 Engine Loop 的同一个 layout pass 内完成次序调用；外部应用何时提交 AX 写入仍由应用决定，不新增同步等待。
- “关闭动画”的可见承诺分两层：Spool 自有 NSWindow 使用 `NSWindowAnimationBehavior::None`；外部窗口使用仓库已验证的 AX enhanced-UI 无动画写入路径。两层都必须如实记录，不能互相冒充。
