# 07a2b1: 控件状态、命中与显隐迁入实现包

Status: ready-for-agent
Blocked by: 07a2a2 StandInHost 宿主实现迁入实现包
Requires: none

**需要构建：** 把 daemon `engine_host/standins` 中的控件状态（`StandInControlsState`：spec、hovered/pressed、capability 缓存与 stale、失败诊断去重、accessibility_denied）、`controls_press.rs` 命中/z-order guard、`controls_visibility.rs` 显隐派生、`controls_actions.rs` 能力读取与刷新迁入 `slat-platform-macos` 的 `StandInHost`；实现包通过自身 host 的 window/display reading 完成能力读取与 z-order guard，并按配置开关控制。控件动作命中后不直接写窗，而是由 `MacosPlatform::drain_input`/宿主向 daemon 产出 `InputEvent::ControlAction { window, action }`。

- [ ] 控件状态、能力缓存/刷新、命中、z-order guard、显隐全部在实现包宿主内；daemon 不再持有这些状态与读写路径。
- [ ] 控件动作经 `InputEvent::ControlAction` 回报 daemon；配置开关经 `Presentation::set_standin_controls_enabled` 传递；未接线前保持行为等价。
- [ ] 相关测试迁入实现包或精简删除；workspace 守卫/ledger 同步；全量测试通过；真机项登记待人工验收。
