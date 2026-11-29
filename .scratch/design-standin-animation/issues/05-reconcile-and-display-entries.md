# 05: reconcile 系入口并入统一层（手动 reconcile / 显示器变化重排）+ 抑制推广收尾

**需要构建：** 非命令触发的布局变化也平滑：手动 reconcile 对可见 Space 的 changed 窗口走 transition；显示器变化（DisplaysChanged）引起幸存显示器上的重排同样过渡（跨屏窗口不动画——替身绑 Space，无 frame 过渡对象）。事件驱动的 reconcile 高频路径必须有 effect-skip 与动画「无变化零成本」的双重防线，事件风暴不产生动画噪声。Q5（reconcile 是否动画）裁决后按裁决执行。

**阻塞于：** 02（机制贯通）、04（changed 集合规模形态验证过）；owner Q5 裁决。

Status: needs-info

Requires: none

- [ ] 手动 reconcile：可见 Space changed 窗口 transition；不可见 Space 零替身动作
- [ ] DisplaysChanged 重排：幸存显示器可见 Space 的 changed 窗口 transition；parked rescue、restore 保持 instant（入口矩阵「不动画」行）
- [ ] 事件风暴防线：无几何变化的 reconcile 零 present 调用（effect-skip + changed 集合为空的确定性测试）
- [ ] ADR-0040 拖拽期的 ResizeRequest 抑制代码路径与统一层的动画窗口抑制合并为一条（若 02 已实现推广，本票验证两者不双份记诊断）
- [ ] 真机项（display change 重排平滑）登记待人工验收（09 执行）
