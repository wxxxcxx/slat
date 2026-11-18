# 04: Uncertain dispatch 安全提交门禁

**需要构建：** 私有 bridge 进入 uncertain 状态时，daemon 不会跳过 membership 对账，也不会在窗口仍属于源 Space 时提前提交 Engine。

Blocked by: none

Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: ready-for-agent

- [ ] worker 发出 `started` 后，非法 UTF-8、截断或 malformed 输出都分类为 `Indeterminate`；`started` 前的同类错误分类为 `Failed`。
- [ ] membership 完整迁移的判定同时要求每个窗口包含目标 Space 且不包含源 Space。
- [ ] commit 与 partial 检测共用同一 membership predicate，避免 RPC 返回后才补查源 Space。
- [ ] 增加 started 后非法字节、源/目标 transient membership 和完整迁移回归测试。
- [ ] 当前代码的 `RM-SPACE-002` 与完整 core suite 在修复后重新 PASS。
