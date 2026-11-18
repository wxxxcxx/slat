# 01: 隔离 WindowServer bridge 并保留精确移动结果

**需要构建：** 私有窗口迁移调用在一次性 worker 中执行；worker 崩溃、超时、ABI 变化或协议损坏不会杀死 daemon，用户获得准确且可对账的移动结果。

Blocked by: none

Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: claimed

- [x] `Dispatched`、`Unsupported`、`Failed` 与 `Indeterminate` 的语义与不变量成立。
- [x] `Dispatched` 和 `Indeterminate` 都经过 membership 读回，只有全部窗口命中才提交 Engine。
- [x] worker signal、timeout、stdout 截断和 malformed protocol 有确定性进程级测试，daemon 保持存活。
- [x] bridge 已开始后不得自动 fallback；旧 SLS 只在调用前确认 bridged 能力不可用时使用。
- [x] 多窗口 ID 作为一个 Batch 原样传给 worker，不拆成逐窗口请求。
- [x] `RM-SPACE-002` 的当前代码单窗口真实移动与恢复 PASS，并记录 daemon 未崩溃。
- [x] ADR、spec 与测试结论同步更新，删除未实际覆盖的测试声明。

## Answer

TDD 按红→绿推进：先以 `Indeterminate` membership readback 测试建立红态，再逐切片加入进程级 spawn/preflight、signal、timeout、stdout truncation、malformed protocol 和完整 batch 测试。实现保留 `WindowSpaceMoving::move_windows_to_space(&[WindowId], SpaceId)`，将 Mach-O 解析与 ObjC/SLS dispatch 移入 same-executable hidden worker；父进程监督版本化一帧协议、硬超时、process-group kill/reap、stdout/stderr drain 与 64 KiB 输出上限。

验收命令与结果：

- `./scripts/feature-preflight --json` 与 `./scripts/feature-preflight --deep --json`：PASS；`window_space_write = PASS`。
- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`：PASS。
- `./scripts/test-fast`：PASS。
- `./scripts/test-contract`：PASS。
- `./scripts/test-e2e`：PASS。
- `./scripts/test-system`：PASS，`system_probe=passed`，cleanup 无残留。
- `./scripts/build`：PASS，产物位于 `.build/product/`。
- `./scripts/real-machine-regression run --case RM-SPACE-002 --json`：PASS，run ID `20261118T130312-90123`；日志记录 `window_space_move=passed window:144919 original:1 target:1397 restored:1`，supervising probe process 以 0 退出并完成 cleanup。

证据边界：signal/timeout/truncation/malformed 测试使用可注入的 scripted child 产生真实进程故障，不执行 private bridge 的真实副作用；这些测试证明 supervising process 在异常后继续存活。真实 ObjC/SLS 成功路径由 `RM-SPACE-002` 覆盖，但仅限单窗口 move/restore。多窗口 split 子树 batched 真机迁移和跨显示器 follow/AX 焦点仍是 Ticket 02/03 范围，本票未声称通过。
