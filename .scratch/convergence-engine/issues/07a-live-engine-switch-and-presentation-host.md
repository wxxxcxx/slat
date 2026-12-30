# 07a: live daemon 切换到 Engine<MacosPlatform> 与 Presentation

Status: ready-for-agent
Blocked by: 06 platform-api 拆分与实现包改名
Requires: none

**需要构建：** 把 live daemon 的收敛与呈现路径从旧 `EngineHost`/`StandInHost`/`WindowWriting` 链切到 `slat-engine::Engine<MacosPlatform>` 与 `slat-platform-api::Presentation`：Engine 只认 `place(phase)/hide/show`、`observe_frames` 实际可见帧与 `drain_input`，对代理/约束/居中无感；daemon 不再持有呈现缓存与旧替身宿主；stand-in 宿主运行、控件命中与动作识别迁入 `slat-platform-macos`，动作经 `InputEvent` 回报；保留用户可见行为与既有测试身份。

- [ ] live daemon tick 走 `Engine<MacosPlatform>` 同帧 `observe → core → converge`，旧 `write_desired=false` 路径退出生产运行。
- [ ] `Presentation` 每 tick 全量幂等状态同步、toast 边沿触发；daemon 不留呈现缓存；stand-in controls 命中/动作在实现包内部，经 `InputEvent` 回报。
- [ ] daemon `standin_host` / `engine_host/standins` 运行宿主不再拥有替身生命周期；相关测试迁入实现包或 engine 并更新 ledger。
- [ ] 真实替身动画继续走 Engine 逐帧插值 + 实现包逐帧 setFrame；无 NSAnimationContext 飞行/淡入补间。
- [ ] 行为与改造前一致；相关测试与 workspace 守卫通过（未完成 domain 呈现模块删除归 07b）。
