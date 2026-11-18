# 05: Worker 协议边界与 fallback 证据

**需要构建：** 私有 WindowServer worker 的进程故障隔离保持有效，同时其协议、Mach-O 解析和 backend 选择遵守仓库架构边界，并用可执行测试证明 legacy fallback 只在 dispatch 前使用。

Blocked by: 04 — Uncertain dispatch 安全提交门禁

Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: ready-for-agent

- [ ] 进程协议不再违反 `spool-platform` 不含 IPC 协议的成文边界，或通过明确 ADR 与 GLOSSARY 修订正式记录并验证该例外。
- [ ] 进程监督、backend dispatch 与 Mach-O symbol resolution 按变化原因拆分 module，协议事件使用 typed state machine。
- [ ] bridged capability 明确不可用时才选择 legacy；ABI mismatch、dispatch 前失败与 `started` 后的 uncertain 路径不得回退。
- [ ] fallback 选择有直接测试覆盖，legacy test ledger evidence 不再指向无关 batch/unsupported 测试。
- [ ] `PreparedDispatch::dispatch` 等名称准确表达 linger/lifecycle 行为。
- [ ] 相关 deterministic、system 与 RM-SPACE-002 证据在最终代码上 PASS。
