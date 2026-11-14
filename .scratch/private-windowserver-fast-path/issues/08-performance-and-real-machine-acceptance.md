# 08: 完成 A/B 性能与真机验收

**需要构建：** 维护者可以在同一构建中强制走公开路径或自动私有路径，用相同工作负载比较 AX 往返、readback 延迟、布局收敛、CPU 和 fallback；在目标 macOS 上验证功能正确、权限边界和无动画回归后再决定默认启用。

**阻塞于：** 02 - 增加批量 live-window 读取并迁移布局热路径；03 - 用 WindowServer frame 验证 place 写入；04 - 给窗口写入增加 AXEnhancedUserInterface 作用域保护；05 - 统一 Space/display 私有读取并固定点命中语义；07 - 接入私有写 dispatcher，只启用通过能力卡的候选

**状态：** ready-for-agent

- [ ] 提供内部 A/B 能力覆盖，可在不修改用户配置的前提下强制关闭私有路径。
- [ ] 记录每趟布局的 AX position/size 读取次数、WindowServer 快照次数、fast-path 命中率和 fallback 率。
- [ ] 记录 `place` readback 和整趟布局收敛的 p50/p95，并附 OS build、窗口数量、应用版本和工作负载。
- [ ] 验证私有路径相对强制公开路径至少在一个目标指标上有可重复改善，且正确性测试不变。
- [ ] 在最低支持 macOS 与当前 macOS 上执行 smoke test；无法覆盖的版本明确标记未验证。
- [ ] 覆盖普通窗口、Chromium/Electron、异步 resize、固定尺寸窗口、多显示器、非当前 Space、最小化和隐藏窗口。
- [ ] 不授予 Screen Recording 时，几何、写入和 readback 仍正常工作。
- [ ] 不要求关闭 SIP、SA、Dock 注入、root helper 或 arm64e payload。
- [ ] 没有任何新增可见动画、闪烁或状态分叉；若出现则视为回归。
- [ ] 现有测试套件全绿，且不删除测试来换取绿灯。
