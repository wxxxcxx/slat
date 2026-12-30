# 07: 呈现吸收进实现包与真实逐帧插值切换

Status: ready-for-agent
Blocked by: 06 platform-api 拆分与实现包改名
Requires: none

**需要构建：** 把 domain 的 presentation/native_anim 呈现状态/standin/standin_controls/backdrop/overlay/layout_presentation/capture 与 daemon 的替身宿主、替身控件运行宿主移入 slat-platform-macos；实现 Presentation trait（每 tick 全量幂等状态同步，toast 边沿触发，stand-in controls 只给配置开关、动作经 InputEvent 回报）。Engine 收敛到只认 place(phase)/hide/show、observe_frames 实际可见帧与 drain_input，对代理、约束、居中完全无感。真实替身动画切到 Engine 逐帧插值，由实现包对自有替身窗口逐帧设置 frame，撤除 NSAnimationContext 与旧替身宿主路径；实现包精确执行 place(frame)、frame 小于真实 min 时以替身呈现、如实返回实际可见帧；可见帧契约（place 幂等、实现包自有过渡不报伪偏差、不可见为 None、句柄缺失只停确认、稳定偏差 Stable 且防 churn、Tiled 外部漂移拉回/Floating 接受外部移动、可见帧不得用于命中/焦点几何）全部落地测试。

- [ ] Engine 不再引用任何替身/三态/控件/视觉概念与旧呈现端口；实现包同时实现 Platform + Presentation。
- [ ] 每 tick 全量呈现状态同步幂等，toast 边沿触发；daemon 不留呈现缓存；stand-in controls 命中与动作在实现包内部。
- [ ] 真实替身动画走 Engine 逐帧插值 + 实现包 setFrame，无 NSAnimationContext/QuartzCore 自动补间；手感对比登记待人工验收。
- [ ] 可见帧契约全部有单测/集成测试；FrameSample 只有两字段。
- [ ] domain 呈现模块删除（含 `layout/containment.rs` / `WindowTileState` 三态判定，原 ticket 02 移交项）；core 不出现三态枚举/词汇；呈现相关测试迁入实现包并更新台账。
