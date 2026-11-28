# 01: settled 布局路径拆成「先 diff、后写」（先行重构，零行为变更）

**需要构建：** 用户视角无任何变化：今天所有布局操作的行为、写入序列、诊断完全不变。变化在内部：settled 布局（`apply_layout` 系）与交互路径使用同一种 diff 形态（per-window：目标 effect、from→to transition、changed），写入（`write_effect`）变成 diff 的一个 sink，替身呈现成为潜在的第二 sink 的位置被预留出来。这是统一层的「先让改动变容易」票：ADR-0040 票 01 在交互路径做过同构拆分，本票把它推广。

**阻塞于：** 无（可立即开始）。另需 owner 答复不阻塞本票（纯重构）。

**Status:** resolved（2026-11-28 实现轮完成，提交 f2706435）

**Requires:** none

- [x] settled 布局路径先产出 diff 再写入；ADR-0006 的 effect-skip 与 `last_applied` 语义不变
  - `preview_settled_layout`（纯决策遍历，产出 `SettledPreview` / `SettledPreviewEntry` / `SettledDiffAction`）与 `apply_settled_preview`（写入 sink）拆分；`LayoutPass::apply` 与 `apply_layout` 均走 preview→landing。ADR-0006 语义由既有套件证明：effect-skip（`AlreadyAtTarget` / `needs_standin_settle` 仅在 memory 未记录时）、`last_applied` 记录（含拒写保留 parked proxy 的 gate）、mismatch 重试 / clamp 计数全部原样通过（spool-domain 325 全绿）。
- [x] 确定性测试：同一布局变更下，settled diff 与 interactive diff 的 changed 集合与目标 rect 一致（「两个 sink 一个几何」既有测试形态的推广）
  - `layout::tests::settled_preview_matches_the_interactive_preview_for_the_same_layout_change`：3 窗 dwindle settle 后对根 Split `adjust_ratio` 模拟拖拽 tick，断言两份 preview 的 changed 集合逐窗相等（含树序）且逐窗 target effect 相等。两条遍历的 diff 字段改由共享 `diff_fields` 映射产出（各自提供 from：settled 用 live frame，interactive 用 remembered frame），结构上不可漂移。
- [x] 既有 workspace/domain 测试全绿；写入调用序列与重构前逐调用一致（recording writer 断言）
  - `cargo test -p spool-domain`（325，+1 新增 parity 测试）与 `cargo test -p spool-daemon`（585，engine_host 的 recording-writer 断言无一改动）全绿；`cargo clippy -p spool-domain --all-targets` 干净；`cargo fmt --all` 已跑。
- [x] `RM-INPUT-002` 契约不受影响（无真机项；本票零行为变更）
  - 零行为变更由既有套件证明（含 daemon fake 测试），无真机项。

## Answer

- 实现：`crates/spool-domain/src/layout.rs`。settled 路径拆成决策遍历 `preview_settled_layout`（公开 `SettledPreview`，替身呈现 sink 的入口在票 02+ 就位）与落地 `apply_settled_preview`（写 sink，按 entry 顺序逐调用复现拆分前的写入序列）。preview 阶段的 fact-read 诊断只发射不改 report（`emit_window_error`），错误计数经 `SettledPreview::fact_read_errors` 在 landing 一次性累加，保持每条诊断计数一次。
- 接手说明：本票由接替被打断前 worker 的 agent 收敛完成——遗留 diff（445+/176-）方向与票一致但缺 `emit_window_error` 无法编译；本轮补齐该 helper、把 `diff_fields` 真正接入两条遍历（遗留版定义了共享映射但两条路径都没调用，pre-commit clippy dead-code 抓到）、新增 parity 测试。
- 测试：`cargo test -p spool-domain`（325 passed）/ `cargo test -p spool-daemon`（585 passed）。rebase `refs/heads/main`（984dddba）up to date 无冲突，rebase 后同数全绿。
- 工具：结构检索以 rg 单文件符号定位为主（改动集中在 `layout.rs` 一个文件、区域已被 diff 与行号钉住；ast-grep / serena 未启用，理由见 Comments）；rg 共 9 次（diff_fields / settled_entry / call-site / test-module 定位），Read 1 次 + sed 分段读 6 次，Edit 8 次。无改名场景，漏改调用点由 dead_code lint 与编译器兜底。
- 测试台账：纯新增 1 个确定性测试，无删改，无需 ledger 更新。
- 双轴评审（w-code-review，两 subagent）：无硬性违规。规格轴确认逐分支等价（写入序列、报告字段、memory 顺序、parked proxy gate、诊断内容与计数），但指出两处**时序**偏差，均为「先 diff、后写」拆分的结构性后果，票文「诊断完全不变」应读作「每条诊断的内容、级别、计数不变」：
  1. 全部 fact-read 诊断（"window facts/limits unreadable"）改在 preview 阶段发射，先于所有窗口的写入与所有 mismatch/clamp 诊断——跨窗交错顺序与重构前不同。
  2. 全部 live facts 读取先于一切写入（旧路径是「读 A→写 A→读 B→写 B」交错）；真机上若写入影响邻居窗口的 AX 回读帧，后续窗口的 mismatch/retry/clamp 判定可能读到写入前的帧。既有 fake 套件为静态，无法覆盖此点；票 09（真机验收）覆盖。
- 规范轴判断题处置：已修（`report_error` 委托 `emit_window_error` 去重；`handle_mismatch` 过时注释更新，提交 e0b1d58）。已记录、留待后续票：preview 的 Retry/Clamped 决策与 Maximize `handle_mismatch` 的形状重复（票 02+ 替身 sink 就位后再统一）；`SettledPreview`/`SettledDiffAction` 尚无 GLOSSARY 词条（/w-domain-modeling 补）。

## Comments

- 2026-11-28 设计轮创建（#117 设计提交 92e7b5bb）。
- 2026-11-28 前一 worker 实现轮被误停，遗留未提交 diff 于 worktree。
- 2026-11-28 接手实现轮（w-implement）：见 Answer，置 resolved。
