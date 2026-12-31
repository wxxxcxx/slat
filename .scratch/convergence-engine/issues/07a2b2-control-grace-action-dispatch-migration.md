# 07a2b2: ControlGrace 与控件动作确认/回退链下游收口

Status: ready-for-agent
Blocked by: 07a2b1b daemon 控件调用切到宿主并产出 ControlAction
Requires: none

**需要构建：** 在 07a2b1 通过 `InputEvent::ControlAction` 回报动作后，收口 daemon 侧 `control_grace.rs`、`controls_dispatch.rs`、`controls_actions.rs` 的动作确认/回退链与布局写入抑制：把 grace 语义接到实现包宿主的 `StandInPresentationSuppression`，布局写入 grace 过滤与最小化/全屏/关闭 writer 调用保持等价；删除 daemon 侧 `engine_host/standins` 中旧的控件状态/动作残留，真实确认/回退由 tick 驱动并保留可见诊断。

- [ ] ControlGrace 由宿主共享 handle 与 daemon 布局 writer 使用同一事实；控件动作确认/回退/超时等价，无旧控件状态残留。
- [ ] daemon 只处理 InputEvent::ControlAction 后的确认/回退与布局 grace；实现包不再依赖 daemon 控件模块。
- [ ] 测试迁移/精简并记 ledger；全量测试通过；真机项登记待人工验收。
