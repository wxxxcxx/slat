# 05: Worker 协议边界与 fallback 证据

**需要构建：** 私有 WindowServer worker 的进程故障隔离保持有效，同时其协议、Mach-O 解析和 backend 选择遵守仓库架构边界，并用可执行测试证明 legacy fallback 只在 dispatch 前使用。

Blocked by: 04 — Uncertain dispatch 安全提交门禁

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: resolved

- [x] 进程协议不再违反 `spool-platform` 不含 IPC 协议的成文边界，或通过明确 ADR 与 GLOSSARY 修订正式记录并验证该例外。
- [x] 进程监督、backend dispatch 与 Mach-O symbol resolution 按变化原因拆分 module，协议事件使用 typed state machine。
- [x] bridged capability 明确不可用时才选择 legacy；ABI mismatch、dispatch 前失败与 `started` 后的 uncertain 路径不得回退。
- [x] fallback 选择有直接测试覆盖，legacy test ledger evidence 不再指向无关 batch/unsupported 测试。
- [x] `PreparedDispatch::dispatch` 等名称准确表达 linger/lifecycle 行为。
- [x] 相关 deterministic、system 与 RM-SPACE-002 证据在最终代码上 PASS。

## Answer

采用无架构例外的边界收敛：新增 `publish = false` 的 internal crate `spool-window-space-worker-protocol`，集中拥有 v1 request/reply/event wire types、单帧编码与 typed `WorkerState`。`spool-platform` 只消费该协议并保留能力 adapter；`window_space_worker` 按变化原因拆成 orchestrator、`backend.rs`（bridge/legacy capability 选择与 ObjC/SLS dispatch）、`macho.rs`（symbol resolution）和 `supervisor.rs`（spawn/timeout/output/kill/reap）。`scripts/check-workspace` 现已机械锁定 Cargo 依赖方向、协议 façade、四个 worker 模块集合，并禁止平台 worker 子树重新定义 wire types 或解析 JSON framing。

TDD 按红→绿推进：

1. 先用 `started -> failed` 状态测试建立红态，证明旧式多布尔分类无法阻止 started 后的事件继续改变结果；实现 typed `WorkerState` 后，任何 started 后的非法事件、截断、非法 UTF-8 或 malformed frame 都保持 `Indeterminate`，started 前协议错误仍为 `Failed`。
2. 先用 bridge unavailable/ABI mismatch/preparation failure 的 backend planning 测试建立编译红态；实现 capability 选择后，只有 `BridgeProbe::Unavailable` 可进入 legacy，ABI mismatch 返回 `Unsupported`，bridge operation preparation failure 返回 `Failed`，二者都不读取或准备 legacy。
3. 用真实 scripted child 覆盖 `started -> failed`、signal、timeout、stdout truncation、非法 UTF-8 与 malformed protocol，确认 supervising process 保持存活且 started 后不 fallback；完整 batch 仍作为单个 request 发送。
4. `PreparedDispatch::dispatch` 改名为 `dispatch_and_linger`，明确 dispatcher 返回后仍保留 framework/operation/WindowServer connection 一段时间的生命周期语义。

验收命令与结果：

- `cargo test --workspace`：PASS；`spool-platform` worker 30 tests 与协议 crate 3 tests 全绿（含 backend fallback 4 tests）。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`：PASS，包含 Cargo DAG、worker protocol/module boundary、docs、deep feature preflight 与 ledger guards。
- `./scripts/test-fast`：PASS。
- `./scripts/test-contract`：PASS。
- `./scripts/test-e2e`：PASS。
- `./scripts/test-system`：PASS，`system_probe=passed`，cleanup 无残留。
- `./scripts/build`：PASS，产物位于 `.build/product/`。
- `RM-SPACE-002` clean-HEAD run `20261118T151141-55126`：PASS，commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`，`dirty=false`；两窗口 split Container move/restore duration `11.667s`，window IDs `150318,150319`，cleanup 无残留。
- core clean-HEAD run `20261118T151323-55528`：PASS，commit 同上且 `dirty=false`；16/16 cases PASS，core 内 `RM-SPACE-002` window IDs `150599,150600`、duration `11.138s`。

证据边界：legacy fallback、ABI mismatch 与 preparation failure 由可执行 capability planning 和 scripted process 测试确定性覆盖；当前 macOS 27 真机路径执行的是 bridged 成功路径，没有人为破坏系统 ABI 来触发真实 legacy fallback，因此真实 legacy dispatcher 的副作用仍以既有系统探针和代码路径为限。Ticket 06 的 runbook/profile/display probe/case granularity 未改动。

Closeout 修复：`macho_symbol` 现在区分 valid-but-missing、malformed 与 unsupported Mach-O。明确 missing symbol 保持 `Unavailable` 并允许 legacy planning；malformed/unsupported 计划为 `Failed` 且不探测 legacy，并有 backend capability planning 回归测试。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`macos-27` PASS；`accessibility` PASS；`active_multi_space` PASS；`window_space_write` PASS。
