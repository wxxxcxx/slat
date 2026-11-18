# 01: 隔离 WindowServer bridge 并保留精确移动结果

**需要构建：** 私有窗口迁移调用在一次性 worker 中执行；worker 崩溃、超时、ABI 变化或协议损坏不会杀死 daemon，用户获得准确且可对账的移动结果。

Blocked by: none

Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: ready-for-agent

- [ ] `Dispatched`、`Unsupported`、`Failed` 与 `Indeterminate` 的语义与不变量成立。
- [ ] `Dispatched` 和 `Indeterminate` 都经过 membership 读回，只有全部窗口命中才提交 Engine。
- [ ] worker signal、timeout、stdout 截断和 malformed protocol 有确定性进程级测试，daemon 保持存活。
- [ ] bridge 已开始后不得自动 fallback；旧 SLS 只在调用前确认 bridged 能力不可用时使用。
- [ ] 多窗口 ID 作为一个 Batch 原样传给 worker，不拆成逐窗口请求。
- [ ] `RM-SPACE-002` 的当前代码单窗口真实移动与恢复 PASS，并记录 daemon 未崩溃。
- [ ] ADR、spec 与测试结论同步更新，删除未实际覆盖的测试声明。
