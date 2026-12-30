# 07a2: StandInHost/controls 迁入实现包与每 tick 全量状态派生

Status: ready-for-agent
Blocked by: 07a1 把 legacy desired/write 语义迁入 core/desired 并启用 write_desired
Requires: none

**需要构建：** 在 live 写入已由 Engine 驱动后，把 daemon `standin_host` / `engine_host/standins` 的替身运行宿主与控件命中/动作识别迁入 `slat-platform-macos`，控件动作经 `InputEvent::ControlAction` 回报；daemon 每 tick 全量派生 desired/presentation 状态（无呈现缓存、无事件驱动旁路）；补齐 ToastSpec 配置字段（shadow/stroke/position）从 domain/config 到实现包的语义传递；保留行为与测试身份。

- [ ] daemon 不再持有 StandInHost/stand-in 生命周期与控件命中/动作；动作经 InputEvent 回报。
- [ ] 每 tick 全量幂等派生 desired 与 presentation 状态；daemon 无呈现缓存。
- [ ] ToastSpec 完整配置语义传递到实现包（shadow/stroke/position 等）。
- [ ] 相关测试迁移并记 ledger；行为与全量测试通过。
