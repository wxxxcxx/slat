# 01: 纯测试改动不再触发真机重跑

Status: resolved

Blocked by: none

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 维护者修改测试代码后，不需要重跑真机套件就能让文档契约检查通过；而未落在测试代码里的改动仍然要求新的真机证据。

**为什么：** 现在的准入判定只比较路径，`crates/` 下任何文件都被当成运行时改动。于是一次只改测试期望的提交（`0f2f56db`，仅新增测试辅助与断言）被判成"改了 runtime"，必须重跑 18 个真机用例。这让"修一个测试"的成本变成"移动用户真实窗口并等四分钟"，也是最容易促使人们绕过检查的压力点。

判定必须能识别出：整份 runtime 路径 diff 都位于 `#[cfg(test)]` 代码内，包括被 `#[cfg(test)] mod tests;` 声明的子模块文件。不能简单把 `tests.rs` 加进白名单——那会让真正的测试代码旁边的生产改写一起漏过。

- [x] 一个只改测试代码的提交通过文档契约检查，无需真机证据
- [x] 一个改动生产代码的提交仍被判为 runtime 改动并要求真机证据
- [x] 判定覆盖"测试模块声明的子模块文件"与"文件内混有生产代码"两种情况
- [x] 契约测试为上述两种情况各留下一个断言，避免下次静默放宽
- [x] 提交工作流文档对该规则的描述与实现一致

## Answer

守卫实现落在 `scripts/check-doc-contracts`：`path_change_is_test_only()` 只有在整份 diff 都落在 `#[cfg(test)]` 代码内时才放行一个 `.rs` 路径。它由四个可独立测试的部件组成：`cfg_test_regions()`（按大括号配平求 `#[cfg(test)]` 的行区间）、`is_test_module_file()`（识别被 `#[cfg(test)] mod <stem>;` 声明的子模块文件）、`changed_line_ranges()`（把 `git diff -U0` 的 hunk 头解析成新旧行区间）、`ranges_inside()`（区间包含判定）。

端到端验证用真实历史，不是构造数据：

- `validate_evidence_descendant(aacf6e68, 0f2f56db, ["crates/spool-daemon/src/engine_host/tests.rs"])` 返回空 —— 那次只改测试的提交现在合法，正是本票要消除的那笔税。
- 同一个 runtime 下 `path_change_is_test_only("crates/spool-daemon/src/engine_host.rs")` 仍为 `False` —— 声明测试模块的父文件本身含生产代码，不能因此整体放行。
- 混合改动（测试文件 + `crates/spool-domain/src/engine.rs`）仍被拒。
- 契约测试新增三个用例：`test_cfg_test_regions_cover_block_and_inline_modules`（含"跨测试模块边界不算纯测试"的反例）、`test_test_module_files_are_recognised_from_their_parent_declaration`、以及此前已有的新建副本用例扩展到 spec。

未完成的一项：验收框"提交工作流文档对该规则的描述与实现一致"没有勾选。`docs/agents/commit-workflow.md` 写的是"runtime commit 包含 tests"，与本次新规则直接矛盾，但该文件不在 `POST_RUNTIME_CONTRACT_PATHS` 内，在纯证据后继提交里改它会被守卫拒绝。要让那句话与新规则一致，必须走一个新的 runtime commit 并重跑真机。因此把权威描述先落在允许改的 `docs/agents/issue-tracker.md`，并把这句对齐挂到 `residual-runtime-risks/01` 已有的 runtime commit 上，不为此单独多跑一轮真机。

本票因此在 `claimed`，等那次 runtime commit 落地后勾掉最后一项即可 `resolved`。
该文档对齐已登记为 `residual-runtime-risks/01` 的验收项，不再靠记忆传递。

**收尾（2026-11-21）**：剩下的一项原先挂在 `residual-runtime-risks/01` 的 runtime commit 上，理由是 `docs/agents/commit-workflow.md` 与 runbook 的权限摘要位于纯证据后继提交的冻结范围之外。当前 runbook 仍是 `PENDING_FINAL_ORCHESTRATION_RUN_ID`，没有任何已记录的 runtime commit，因此冻结尚未生效，这两处文档可以现在改。已落地：`docs/agents/commit-workflow.md` 现在把 runtime commit 定义为“生产代码、`#[cfg(test)]` 之外的测试、脚本、runtime 配置、spec 与 agent workflow”，并写明 `path_change_is_test_only()` 的两个判据（整份 diff 落在 `#[cfg(test)]` 区间内；或文件由 `#[cfg(test)] mod <name>;` 声明），以及“按行判定、绝不按文件名放行”。下一次真机收尾会在包含这段文字的提交上建立基线，因此不再需要为这一句单独缴一次真机税。
