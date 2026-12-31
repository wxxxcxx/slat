# 07a2b: Stand-in 控件命中与动作迁入实现包

Status: ready-for-agent
Blocked by: 07a2a StandInHost 接缝与宿主迁入实现包
Requires: none

**需要构建：** 把 daemon `engine_host/standins/controls*.rs` 的控件命中、能力读取、z-order guard 与动作分发迁入 `slat-platform-macos`，复用实现包拥有的替身宿主；控件动作经 `InputEvent::ControlAction` 在 `drain_input` 回报 daemon；`ControlGrace` 与布局写入协作保持等价；保留行为与测试身份。

- [ ] 控件命中/动作识别/能力读取全部在实现包内部；daemon 只收 InputEvent::ControlAction 并保持配置开关下发。
- [ ] ControlGrace 与布局写入协作等价；不再依赖旧 WindowWriting 控件分发。
- [ ] 相关测试迁移并记 ledger；行为与全量测试通过；真机项登记待人工验收。
