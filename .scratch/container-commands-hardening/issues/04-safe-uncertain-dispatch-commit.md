# 04: Uncertain dispatch 安全提交门禁

**需要构建：** 私有 bridge 进入 uncertain 状态时，daemon 不会跳过 membership 对账，也不会在窗口仍属于源 Space 时提前提交 Engine。

Blocked by: none

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: resolved

- [x] worker 发出 `started` 后，非法 UTF-8、截断或 malformed 输出都分类为 `Indeterminate`；`started` 前的同类错误分类为 `Failed`。
- [x] membership 完整迁移的判定同时要求每个窗口包含目标 Space 且不包含源 Space。
- [x] commit 与 partial 检测共用同一 membership predicate，避免 RPC 返回后才补查源 Space。
- [x] 增加 started 后非法字节、源/目标 transient membership 和完整迁移回归测试。
- [x] 当前代码的 `RM-SPACE-002` 与完整 core suite 在修复后重新 PASS。

## Answer

TDD 按四个红→绿切片推进：

1. 先让 split 中一个窗口处于源/目标 transient membership、另一个窗口只属于目标 Space；旧实现错误返回 `Moved`，测试转红。实现后 `observed` predicate 同时要求 `contains(target_space) && !contains(source_space)`，commit 与 partial 计数复用同一计数，测试以 `Partial` 转绿且源树保留 transient 窗口。
2. 增加源 Space 已移除、目标 Space 已包含的完整迁移回归；batch 全部命中 predicate 后返回 `Moved` 并提交目标树。
3. 通过真实 supervisor/子进程边界让 worker 在合法 `started` 后输出非法 UTF-8；旧实现因整体 UTF-8 预解码错误返回 `Failed`，测试转红。`classify_output` 改为按换行 frame 逐行调用 `serde_json::from_slice`，保留已观察到的 `started` 状态，测试以 `Indeterminate` 转绿。同步修正 test desktop 对 `Indeterminate` 的返回，使既有“uncertain 仍执行 membership 对账”与“indeterminate partial 不整体提交”测试真正覆盖该路径。
4. 增加 `started` 前非法 UTF-8 回归，保持分类为 `Failed`；既有 malformed-after-started 与 stdout truncation-after-started 测试继续覆盖另两条 uncertain 路径。

验收命令与结果：

- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`：PASS；包含 workspace、docs、real-machine metadata、deep feature preflight 与 ledger guards。
- `./scripts/test-fast`：PASS。
- `./scripts/test-contract`：PASS。
- `./scripts/test-e2e`：PASS。
- `./scripts/test-system`：PASS，`system_probe=passed`，cleanup 无残留。
- `./scripts/build`：PASS，产物位于 `.build/product/`。
- `./scripts/real-machine-regression run --case RM-SPACE-002 --json`：PASS，run ID `20261118T151141-55126`；two-window Container Space move and restore duration `11.667s`，window IDs `150318,150319`。
- `./scripts/real-machine-regression run --suite core --json`：PASS，run ID `20261118T151323-55528`；16/16 cases PASS，包含 `RM-SPACE-002`（windows `150599,150600`，duration `11.138s`）与 `RM-CLEANUP-001`。

证据边界：非法 UTF-8 与 membership transient 使用 scripted child 和 fake desktop 做确定性验证；真实 private bridge、两窗口 split、空间成员读回与恢复由当前工作树的 `RM-SPACE-002` 及 core suite 覆盖。未改变 Ticket 05/06 的 legacy/module-boundary/display case 范围。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`macos-27` PASS；`accessibility` PASS；`active_multi_space` PASS；`window_space_write` PASS。
