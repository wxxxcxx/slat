# 07a2b1a: 实现包宿主内控件状态、能力读取与显隐/命中

Status: resolved
Blocked by: 07a2a2 StandInHost 宿主实现迁入实现包
Requires: none

**需要构建：** 在 `slat-platform-macos` 的 `StandInHost` 内实现控件状态（spec、hovered/pressed、capability 缓存/stale、失败去重、accessibility_denied）、能力刷新（control_capabilities/control_state）、控件命中、z-order guard、space 规则与显隐/呈现派生；通过新增的 `StandInHostPort` 控件语义方法暴露给上层，宿主自测覆盖（从 daemon 迁入的控件状态/命中测试）。本票不改 daemon 生产调用路径。

- [x] 宿主内持有完整控件状态与能力/命中/z-order/显隐实现，不依赖 daemon `EngineHost`；配置开关可由宿主设置。
- [x] `StandInHostPort` 增加控件语义方法（含结果/需重排标记），`Box<T>` 与 `Rc<RefCell<T>>` 转发实现同步更新。
- [x] 宿主控件状态/命中/能力测试落实现包（daemon 旧控件测试随 07a2b1b 删除/精简）；全量测试与守卫通过；真机项登记待人工验收。


## Answer

- `slat-platform-macos/src/standin_host/controls.rs` 与 `controls_refresh.rs` 实现宿主内 `StandInControlsState`、能力读取/刷新、控件命中、z-order/space guard、显隐与控件呈现；`StandInHostPort` 增加控件语义方法并在 `Box`/`Rc<RefCell<T>>` 转发实现中同步。
- 统一 `StandInControlAction` 为 `slat-platform-api` 类型，domain 改为重导出，避免跨 crate 类型分裂；host 内新增 controls 单元测试覆盖配置开关、capability、命中与显隐状态。
- 验证：`cargo check --workspace --all-targets`、`cargo test --workspace` 全绿（`/tmp/ws-07a2b1a2.log`）、`check-file-policy`、`check-workspace` 通过；daemon 生产调用路径按票面范围未切换（留 07a2b1b）。
