# 07a2b1a: 实现包宿主内控件状态、能力读取与显隐/命中

Status: ready-for-agent
Blocked by: 07a2a2 StandInHost 宿主实现迁入实现包
Requires: none

**需要构建：** 在 `slat-platform-macos` 的 `StandInHost` 内实现控件状态（spec、hovered/pressed、capability 缓存/stale、失败去重、accessibility_denied）、能力刷新（control_capabilities/control_state）、控件命中、z-order guard、space 规则与显隐/呈现派生；通过新增的 `StandInHostPort` 控件语义方法暴露给上层，宿主自测覆盖（从 daemon 迁入的控件状态/命中测试）。本票不改 daemon 生产调用路径。

- [ ] 宿主内持有完整控件状态与能力/命中/z-order/显隐实现，不依赖 daemon `EngineHost`；配置开关可由宿主设置。
- [ ] `StandInHostPort` 增加控件语义方法（含结果/需重排标记），`Box<T>` 与 `Rc<RefCell<T>>` 转发实现同步更新。
- [ ] 迁入/精简控件状态与命中测试到实现包；全量测试与守卫通过；真机项登记待人工验收。
