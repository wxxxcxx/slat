# 01: 隔离 WindowServer bridge 并保留精确移动结果

**需要构建：** 私有窗口迁移调用在一次性 worker 中执行；worker 崩溃、超时、ABI 变化或协议损坏不会杀死 daemon，用户获得准确且可对账的移动结果。

Blocked by: none

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: resolved

- [x] `Dispatched`、`Unsupported`、`Failed` 与 `Indeterminate` 的语义与不变量成立。
- [x] `Dispatched` 和 `Indeterminate` 都经过 membership 读回，只有全部窗口命中才提交 Engine。
- [x] worker signal、timeout、stdout 截断和 malformed protocol 有确定性进程级测试，daemon 保持存活。
- [x] bridge 已开始后不得自动 fallback；旧 SLS 只在调用前确认 bridged 能力不可用时使用。
- [x] 多窗口 ID 作为一个 Batch 原样传给 worker，不拆成逐窗口请求。
- [x] `RM-SPACE-002` 的当前代码真实 Container 移动与恢复 PASS，并记录 daemon 未崩溃。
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
- `./scripts/real-machine-regression run --case RM-SPACE-002 --json`：PASS，run ID `20261118T151141-55126`，duration `11.667s`；日志记录 `split_container_space_move=passed windows:150318,150319 anchor:150320 source:1 target:1397`，supervising probe process 以 0 退出并完成 cleanup。

证据边界：signal/timeout/truncation/malformed 测试使用可注入的 scripted child 产生真实进程故障，不执行 private bridge 的真实副作用；这些测试证明 supervising process 在异常后继续存活。真实 ObjC/SLS 成功路径、多窗口 batched split 与跨显示器 follow 分别由 `RM-SPACE-002`、`RM-DISPLAY-003` 和完整 core suite 覆盖；本票本身只主张 worker 故障隔离与四态结果。

Closeout 修复：supervisor 在 kill/reap 后对 stdout/stderr 两个 reader 的 `Finished` 事件做有界最终等待，并用真实调度窗口回归证明迟到的 `started` 不会被降级为 `Failed`；测试不 join 线程，等待有固定上限。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`macos-27` PASS；`accessibility` PASS；`active_multi_space` PASS；`window_space_write` PASS。
