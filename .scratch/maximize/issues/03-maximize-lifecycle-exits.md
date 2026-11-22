# 03: Maximize 生命周期退出与恢复矩阵

**需要构建：** Maximize 只在再次 Alt+Enter、被放大窗口关闭、daemon 重启或显示器拓扑变化时结束；每次结束都让窗口回到当前可用布局，且不留下永久屏外窗口。

**阻塞于：** 01: Managed Window 的 Alt+Enter Maximize toggle; 02: Maximize 期间新窗口 park 与 sheet 放行

**状态:** ready-for-agent

**Requires:** macos-27, accessibility, multi-display

**Evidence:** .scratch/maximize/lifecycle-evidence.json

- [ ] 关闭被放大窗口自动结束 Maximize，其他窗口与 Focus Owner 按现有 chain removal 规则恢复。
- [ ] daemon 重启不保留 Maximize 状态；启动布局与 graceful restore 使被 park 的窗口回到可见可用区。
- [ ] 显示器拓扑变化结束 Maximize，并按新 `visibleFrame` 重建当前链；不尝试复用旧最大化 frame。
- [ ] Space 切换、Stage Manager pause、tiling off、应用隐藏/终止沿用既有生命周期路径，不新增第二套 Maximize-only 恢复逻辑。
- [ ] 退出恢复失败继续由 dirty reconcile 幂等重试；rescue 不把 Maximize 临时停车误判为孤儿窗口。
- [ ] 完整 deterministic suite（不含真机）通过；runtime commit 后运行所需真机 case，无法运行项如实标 `待人工验收`/`UNVERIFIED`。
- [ ] 真机 daemon 重启、display plug/unplug、窗口关闭与 Rescue/Restore 行为：待人工验收。
