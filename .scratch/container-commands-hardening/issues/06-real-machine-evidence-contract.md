# 06: 真机 case 与证据契约收口

**需要构建：** Space/Display 真机 case 的 profile、分类、粒度和文档证据与 runner 及实际验收一致，README 之外的状态与 run ID 在最终 HEAD 收口。

Blocked by: 04 — Uncertain dispatch 安全提交门禁

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: macos-27, accessibility, active_multi_space, multi_display, window_space_write, display_move_targets

Status: resolved

- [x] RM-SPACE-002 声明 `accessibility` profile，runner 与 runbook 一致。
- [x] core/conditional 分类由机械检查保证，不只检查 case 名称存在。
- [x] RM-SPACE-002、RM-DISPLAY-003 的 case 粒度符合维护规则；若按 capability 聚合多个 invariant，则明确修订规则并说明为何仍可独立判定。
- [x] 撤回未经 hardening spec 授权的全局 floating geometry 语义变化；真实 case 的 1pt 取整容忍留在 probe 的明确证据边界内。
- [x] 收敛 display probe 中重复的 move/verify 流程。
- [x] Tickets 01–06、Ticket 05/06 与 runbook 记录最终 HEAD run ID、状态和剩余证据边界。
- [x] `RM-SPACE-002`、`RM-DISPLAY-003`、test-system 与完整 core suite 在最终代码上 PASS。

## Answer

TDD 按红→绿推进：

1. 先让 `check-doc-contracts` 拒绝把 runner 中的 core case 放进 runbook `Conditional Cases`，再实现 suite/章节机械比对；随后逐项增加 `Class`、`Profile`、`Capability` 精确匹配。
2. 将维护规则改为“一个 case 只验证一个 user-visible capability，可有多个不可分割 invariant”，并为 `RM-SPACE-002`、`RM-DISPLAY-003` 在 runner/runbook 中记录同一份 `Granularity` rationale 与 spec 依据；检查器逐字比较 rationale。
3. 先以 strict 1pt domain 边界测试复现旧 `<=` 行为，再恢复 `FloatingGeometry::rects_equal` 的严格 `<` 语义；另以 probe 单测红→绿加入显式 Accessibility 1pt 等待 helper。
4. 先用请求参数单测锁定 direction 与 exact DisplayID 的 wire 形态，再将两段 target/follow/restore/verify 流程收敛到 `run_floating_display_move_cycle`，保留方向往返额外校验 original frame 的行为。
5. `RM-SPACE-001/002`、`RM-DISPLAY-001/003` 已由机械检查归入 Core Cases；`RM-SPACE-002` runner/runbook 均声明 `accessibility`。所有 case 的 suite、execution class、profile 与 capability 现由 `scripts/check-doc-contracts` 和 `real-machine-regression check` 共同验证。

确定性验证结果：

- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`：PASS。
- `./scripts/test-fast`：PASS。
- `./scripts/test-contract`：PASS。
- `./scripts/test-e2e`：PASS。
- `./scripts/build`：PASS，产物位于 `.build/product/`。
- `./scripts/check-ledger --worktree`：PASS；renamed domain test 已记录替代 evidence。

Closeout 修复：证据 descendant 检查改为内容级比较，只允许 Ticket `Status`、验收框状态、`## Answer` 与 runbook `## Current HEAD Evidence` 改变；spec、capability、Ticket 正文和 test/runtime files 均被拒绝。Ticket 可为 `claimed` 或最终复审后的 `resolved`，但 resolved 必须验收框全选且 Answer 必须包含 Space、Display、core 三个 run ID 及完整证据 token。manifest `run_id`、case duration 和 stdout 窗口 ID 均与文档交叉核对。

最终真机证据：`RM-SPACE-002` run `20261118T151141-55126` PASS，duration `11.667s`，window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` PASS，duration `15.312s`，window ID `150340`；`test-system` PASS 且 cleanup 无残留；完整 core suite run `20261118T151323-55528` 为 16/16 PASS。最终 runtime code commit 为 `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`，manifest 均为 `dirty=false`。

Runbook 与机械检查现把 runtime code commit 与其后的 evidence-only descendant 分开：只允许本 runbook 和 `.scratch/container-commands*/**/*.md` 在该 code commit 后变化；同时从实际 manifest、`cases.jsonl` 与 stdout 机械核验 commit、dirty 状态、duration 和窗口 ID。Ticket 01–06 已由 orchestrator 最终复审并全部关闭为 `resolved`。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`macos-27` PASS；`accessibility` PASS；`active_multi_space` PASS；`multi_display` PASS；`window_space_write` PASS；`display_move_targets` PASS。
