# 02: 直写路径接入 + 对账豁免

**需要构建：** 用户关闭/最小化/隐藏一个窗口（#131，`PassOrigin::WindowGone`，入口判定层不动）时，幸存邻居窗口不再 park + 替身飞行：真实窗口一步直写目标 frame（size→pos→size 协议、动画意图、不进 enhanced-UI 抑制 scope），系统 enhanced UI 自己补间（四 App 实测 0.1–0.27s）。spool 对账在 tween 在飞期间豁免中间帧：动画意图写入的窗口 echo 抑制窗延长为有界豁免窗（≥ 实测 270ms + 余量，固定常量不配置），Fix A 的 compositor 交叉核对（`layout.rs` 已写窗口的 WindowServer frame 核对）对豁免窗内窗口延迟，豁免到期恢复核对、仍未 settle 走既有有界 mismatch 重试。Chrome/Ghostty 类组合写位置残差靠到期核对 + 有界重试收敛，豁免有限、失败可见。

**阻塞于：** 01（直写路径与 park 编排共用策略点与豁免调度骨架；无 01 的 AppKit 动画实现时，两路径在扩张期对同一窗口并存会互相覆盖豁免状态）。

**Status:** ready-for-agent

**Requires:** none

- [ ] 直写路径判据：目标 frame 与仍在场窗口当前 frame 相交 → park 编排；不相交（幸存者补位）→ 直写；判据落确定性测试（ADR-0044 §1 几何表述）
- [ ] `PassOrigin::WindowGone` 幸存窗口改道直写：一次写入、零替身参与、零 park；离场窗口自身收敛路径不变（替身消失/unbind 照旧）
- [ ] echo 抑制窗延长：`LayoutGeometryEcho` 对动画意图写入使用有界豁免窗（固定常量，值与理由随票记录）；非动画写入的 100ms burst 不变
- [ ] Fix A 共存：豁免窗内窗口的 compositor 交叉核对延迟；到期后核对恢复，mismatch 进入既有有界重试；确定性测试断言「tween 中间帧不被判 mismatch」与「豁免到期必核对」
- [ ] 组合写残差：直写保持 size→pos→size 协议（永不去序）；位置被选择性忽略的应用（Chrome/Ghostty）在豁免到期后有界重试收敛；`UNVERIFIED` 不得静默通过（工程规则 5）
- [ ] `layoutTransitionAnimation = false` 时直写路径 instant（无豁免窗）；真机验收（关闭单窗邻居平滑滑入、Chrome/Ghostty 位置残差收敛）登记为待人工验收（真机项在 05 统一执行）
