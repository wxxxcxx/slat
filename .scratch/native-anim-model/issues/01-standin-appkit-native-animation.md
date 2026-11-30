# 01: AppKit 原生替身动画 + park 编排路径（tracer bullet）

**需要构建：** 用户触发让位类布局变更（键盘交换 alt+shift+h/j/k/l 是 tracer 场景）时：替身瞬时盖上、真实窗口瞬时 park（ADR-0021 进入次序不变），替身用 AppKit 原生动画（`NSAnimationContext`/`animator()`，`setFrame:display:animate:YES` 兜底）从原 frame 飞向目标容器并**飞行途中同步缩放**到目标尺寸（一次动画插值 origin+size），到达后真实窗口两段式落位（屏外改尺寸 → 单次 instant place）写回目标 frame，先写后撤。整条 cover → flight → land 链路端到端贯通，全程零 spool 自绘帧。动画中同窗口再收到变更：先显式取消（`removeAllAnimations`）再朝最新目标重起动画（spike retarget 语义，ADR-0032）。时长 = `layoutTransitionDurationMs`（同键新义）；`layoutTransitionAnimation = false` 时本路径回 instant 写。

**阻塞于：** 无（可立即开始）。

**Status:** ready-for-agent

**Requires:** none

- [ ] domain/daemon 接缝：`LayoutPresentation` 保留策略契约，`TimelineAnim` 实现被 AppKit 原生实现替换；旧 timeline 路径在本票内对交换入口保持可用（扩张期并存，票 04 收缩删除）
- [ ] 替身 AppKit 动画原语：present 后一次动画调用飞向目标 rect（origin+size 同步插值）；在飞 retarget = `removeAllAnimations` 后重起，无回退帧、无叠加动画；确定性测试断言「取消后提交终帧」次序
- [ ] 完成回调 → 落地请求登记：不新增线程/定时器/run-loop source（ADR-0014）；引擎 loop 边界串行排放落位，各窗口 echo 抑制窗互不叠写（ADR-0044 §3 编排队列）
- [ ] 端点替换：替身到达（尺寸已吻合）后两段式落位、先写后撤；落位被拒 → 替身保留于目标 rect + 既有 write-refused 诊断，reconcile 收敛后撤离（票 04 语义，design-standin-animation）
- [ ] park 编排路径的 `ResizeRequest` 抑制与替身 rect 收敛豁免沿用，适用条件从「timeline 推进中」改为「AppKit 动画在飞」，抑制记诊断
- [ ] 交换入口改道：`apply_settled_preview_with_transitions` 对让位窗口走本路径；`TransitionScheduler`/`TransitionTimeline` 对交换入口不再被消费
- [ ] 真机验收（键盘交换：替身飞行平滑、同步缩放、端点无跳变、无裸露）登记为待人工验收（真机项在 05 统一执行）
