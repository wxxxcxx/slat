# 16: 提供只读系统 status

**需要构建：** `spool status` 在 Rust 实现下继续显示 daemon 状态、权限、显示器/Space、可见窗口、尺寸约束和焦点事实，同时在 daemon 不在运行时保持现有本机读数行为。

Blocked by: 14

Status: ready-for-agent

- [ ] 实现能力型只读 ports，并保持 AX、CG、SkyLight 细节不泄漏给 CLI 或 domain。
- [ ] Accessibility 与 Screen Capture 权限状态、窗口列表、frame、min/max、app/title 和 daemon payload 的用户输出与 Swift 基线一致。
- [ ] daemon 不存在时仍能显示本机只读窗口事实；daemon 存在时合并 RPC status。
- [ ] 无窗口或权限不足时有可区分的输出，不把失败伪装成空列表。
- [ ] 真实系统 probe 覆盖窗口枚举、约束、显示器/Space 和权限读取。
- [ ] 相关 Swift read-only suites 进入账本终态，Rust port/CLI/E2E 测试通过。
