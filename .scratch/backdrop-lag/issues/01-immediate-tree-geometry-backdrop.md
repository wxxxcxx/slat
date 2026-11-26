# 01: 焦点切换立即按树几何摆放 backdrop

**需要构建：** Spool 焦点命令或系统焦点变化后，同一个 tick 内就按当前 Spine Tree 的 Focus Owner 几何发布 backdrop；即使窗口快照处于 invalidated / pending、或 live-window 覆盖事实不可读，气泡也不等待、不隐藏。

Status: resolved

**Blocked by:** none

**Requires:** none

- [x] 焦点命令后，fake backdrop 的最后一帧是获胜窗口的树几何，而不是旧 Focus Owner。
- [x] 快照 pending 时，焦点命令仍立即发布树几何，不依赖 `prepare/commit` 完成。
- [x] `live_window` 读取失败时，焦点命令仍发布树几何，不把“未知覆盖”当成隐藏。
- [x] deterministic 单测通过。
- [ ] 真机焦点切换视觉观感：待人工验收。

## Answer

`present_focus_backdrop_impl` 不再在主循环同步读取 live window：删除了 `read_live_window` 参数及其双路径，焦点发布只依赖当前 Spine Tree 的 Focus Owner 几何。焦点命令即使在窗口快照 pending、live 读取失败或覆盖事实仍未知时也会先发布树几何，覆盖判断不再挡在展示之前。

新增 daemon 测试 `focus_command_presents_tree_geometry_before_known_full_screen_coverage`、`focus_command_presents_tree_geometry_while_snapshot_is_pending_and_live_read_fails` 与 `focus_command_keeps_tree_geometry_when_coverage_fact_is_unknown` 锁定该行为。真机焦点切换视觉观感未执行，保持 `待人工验收`。
