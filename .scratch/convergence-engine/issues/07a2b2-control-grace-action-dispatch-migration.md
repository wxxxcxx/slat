# 07a2b2: ControlGrace 与控件动作确认/回退链下游收口

Status: resolved
Blocked by: 07a2b1b daemon 控件调用切到宿主并产出 ControlAction
Requires: none

**需要构建：** 在 07a2b1 通过 `InputEvent::ControlAction` 回报动作后，收口 daemon 侧 `control_grace.rs`、`controls_dispatch.rs`、`controls_actions.rs` 的动作确认/回退链与布局写入抑制：把 grace 语义接到实现包宿主的 `StandInPresentationSuppression`，布局写入 grace 过滤与最小化/全屏/关闭 writer 调用保持等价；删除 daemon 侧 `engine_host/standins` 中旧的控件状态/动作残留，真实确认/回退由 tick 驱动并保留可见诊断。

- [x] ControlGrace 类型与确认/回退/超时状态上提到 slat-platform-api；同一共享 handle 绑定宿主 `StandInPresentationSuppression` 与 daemon 布局 writer，行为等价。
- [x] daemon 仅保留 `ControlGraceWriter`/动作确认回退/过期与 `controls_dispatch` writer 调用；控件状态/命中/显隐在宿主，动作经宿主队列与 `InputEvent::ControlAction` 语义设置。
- [x] 相关测试通过（daemon 960 + api 27 等）；全量 workspace 测试通过；真机项待人工验收。


## Answer

- `ControlGrace`/`PendingControlAction`/`ControlFallback` 移到 `slat-platform-api`（`control_grace.rs`），daemon 仅留重导出；宿主与 `ControlGraceWriter` 共享同一 `StandInPresentationSuppression` handle，pending/确认/回退/grace 过期仍由 daemon tick 驱动。
- daemon 控件状态/命中/z-order 已全部在宿主实现；`controls_*` 仅保留薄委托、确认/回退与 writer 动作；`ControlGraceWriter` 保留布局写入 grace 过滤；`controls_dispatch` 查宿主能力并调用 writer，动作经宿主队列与 InputEvent 语义通道。
- 文件拆分与 workspace 公开面/白名单/依赖守卫同步；`cargo test --workspace` 全绿（`/tmp/ws-07a2b2.log`），`check-workspace`、`check-file-policy`、fmt 通过；真机项未运行（待人工验收）。
