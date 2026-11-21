# 05: 证据在全新检出里可校验

Status: resolved

Blocked by: none

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 一个全新的检出（fresh checkout）在不手工拷贝任何本机产物的前提下，能对已记录的真机证据跑通文档契约检查，并且失败时能说清缺什么。

**为什么：** 真机运行的 manifest 落在 `.build/real-machine-regression/` 下，而该目录被 gitignore。结果"证据可校验"依赖产出它的那台机器上残留的目录：这次为了让检查在集成分支和 `main` 上通过，我从产出它的 worktree 手工复制了两次 manifest 目录。换一台机器或换一个人 clone，同样的提交会因为读不到 manifest 而变红。这是一个会让后来者误判"仓库坏了"的假失败。

实现前必须先在两个方向里选一个，并把选择写进票据 Answer：

1. 把 manifest 纳入版本控制（体积换可复现）；
2. 让判定以证据文件为准，不再依赖本机 manifest 交叉校验（放弃一部分防篡改能力）。

**禁止**用证据文件反向生成 manifest 来"补上"缺失的文件——那等于伪造证据，比假失败严重得多。

- [x] 全新 clone、不手工拷贝任何 `.build` 产物，文档契约检查给出正确结论
- [x] 缺少真机证据时的失败信息指出缺的是哪一次运行、该跑什么命令
- [x] 实现方向（提交 manifest 或改为以证据文件为准）在票据 Answer 中说明理由与代价
- [x] 不存在从证据文件反向生成 manifest 的代码路径

## Answer

**选方向 2：证据文档是 run 事实的权威来源，守卫不再读 `.build/real-machine-regression/`。**

理由：

- `docs/agents/desktop-testing.md` 早就写明 `spool-feature-evidence-v1` 文档是 profile、命令、run ID 与 case 事实的单一真相来源。方向 2 让实现与这条既有陈述对齐，而不是留下两套互相竞争的权威。
- 方向 1（提交 manifest）要求每次收尾把机器产物写进 git 历史。这些产物携带本机绝对路径（实测 run 的 `stdout.log` 里出现 `/Users/W/<worktree>/target/debug/spool-system-probe`）、hostname 与已经消失的 worktree 路径，而且每关一个 feature 就永久多一份约 136 KB 的机器输出。仓库的 `.gitignore` 明确把 `.build` 排除在外，方向 1 只能靠复制到别处再教守卫去读，等于同时增加体积与一处路径约定。
- 方向 1 的抗篡改优势是"提高伪造成本"，不是验证：manifest 与 stdout 同样是仓库里的文本，伪造一份完整记录同样可行。既然它挡不住有意的伪造，就只为意外漂移服务，而 04 号票刚给数据本身接上了两个独立读者（跨文档一致 + runbook 一致）。

代价（明确记录）：守卫不再证明某次运行确实发生在干净工作树上，也不再证明某个 run 属于它声明的 runtime commit（`manifest.git.commit` 的比较随 manifest 读取一起删除），也不再从 probe stdout 复核窗口 ID。`"dirty": false` 现在只是运行者自述，守卫校验取值而不复核出处。它改为校验提交记录之间的一致性：

- 每个记录的 run 必须声明 `"dirty": false`；
- 同一 run 出现在多份文档里时 `case`、`duration_seconds`、`window_ids` 必须一致；
- 声称当前 runtime commit 的文档要与 `## Current HEAD Evidence` 的 duration 与窗口 ID 逐项相符；
- 三个 run ID 必须互不相同且都出现在 `## Current HEAD Evidence` 里；
- 证据文档的 runtime commit 必须是记录提交或它的祖先。

`"dirty": false` 是这次一次性迁移写进数据的。8 份证据共 20 条记录，其中 13 条原本就带该字段，本次补上 7 条。补写前逐条核对了本机当时仍存在的 manifest：20 条的 `git.dirty` 全部是 `false`、`status` 全部 `PASS`、`git.commit` 与各文档的 `runtime_commit` 相同，所以写入的是核对过的事实，不是猜测。那次核对依赖 `.build/` 下的本机产物，它们被 gitignore 且可能已被清理，之后无法重读——这正是本票要消除的依赖，所以它只在这里留痕，不是可复算的检查。

**删掉的代码：** `read_json`、`validate_run_manifest_identity`、`validate_single_case_collection`、`validate_manifest_case_consistency`、`validate_core_case_evidence`、`validate_case_manifest`、`validate_core_manifest` 与 `RM_BUILD` 常量。守卫现在没有任何文件写入，`scripts/` 下只有 `real-machine-regression` 会写 manifest，且只在真正的运行过程中写——不存在从证据文件反向生成 manifest 的路径。

**失败信息指名缺什么、跑什么：** `validate_runbook_run_ids()` 现在输出形如 ``Current HEAD Evidence is missing RM-DISPLAY-003; record it with `./scripts/real-machine-regression run --case RM-DISPLAY-003 --json` ``，以及 ``…produce them with `./scripts/real-machine-regression run --suite core --json` plus the two `--case` runs named above``。`test_missing_runbook_run_names_the_command_that_produces_it` 与 `test_duplicate_runbook_run_ids_are_rejected_with_the_core_command` 固定这两条。

**全新 clone 实测**（`git clone --no-hardlinks` 到 `/tmp/spool-fresh`，把待提交改动覆盖进去并提交，`ls .build` 不存在）：

1. 带 pending runbook 运行时 `python3 scripts/check-doc-contracts` 退出码 0。这一条本身很弱：pending 标记只让 `check_real_machine_evidence_contract()` 提前返回（运行时提交祖先、三个 run ID、runbook 的 core 计数、证据文档内容与证据票据校验都不跑），跨文档一致性检查与改动票据检查仍然执行，所以它只证明 clone 里不缺文件。
2. `grep -c "\.build/real-machine-regression" scripts/check-doc-contracts` 输出 `0`——守卫源码里已经没有读取本机产物的路径。测试文件里唯一一处该字面量是 `test_guard_reads_no_local_run_artifacts` 自己的断言，用来在有人把 `.build` 读取加回来时失败。验收第 1 项主要靠这条结构事实成立。
3. 在同一份 clone 里把 `## Current HEAD Evidence` 换成一份完整记录（三个 run ID、两个 case 的 duration 与窗口 ID、core 小节）后重跑：结论只由 git 历史决定，列出 `cfb47f5a` 之后改过的 runtime 路径（`GLOSSARY.md`、`crates/spool-domain/src/ports.rs` 等），输出里对 `.build` 与 "evidence is unavailable" 的提及次数为 0。同一个提交在产出它的机器与在全新 clone 上因此得到同一个结论。
4. 同一份 clone 里删掉 `RM-DISPLAY-003` 那一行后重跑，失败信息指名 `RM-DISPLAY-003` 与产生它的命令。

另外补上一条会收窄判定的检查：`validate_core_run_record(parsed, suite_cases)` 要求记录里的 core 计数等于 runner 当前定义的 core 用例数（`core_suite_cases()`，从 `scripts/real-machine-regression` 读取，不需要任何本机产物），`core_passed == core_total`，并且列举两个受评 case。删掉 manifest 读取时曾把这些断言一并丢掉，于是 `0/18`、`3/3`、甚至 `0/0` 都能通过；现在由 `test_core_run_record_must_be_a_full_pass` 与 `test_core_run_record_must_match_the_runner_suite` 固定。

验证：`./scripts/check-doc-contracts`、`python3 scripts/test-real-machine-doc-contracts.py`（52 个测试，全部在 `main` 中被调用）、`./scripts/check` 通过；`./scripts/test` 通过。

顺带说明：本提交改了 `docs/agents/real-machine-regression.md` 的契约条款（在 `## Current HEAD Evidence` 之外）与 `docs/agents/issue-tracker.md`、`docs/agents/desktop-testing.md`。当前 runbook 是 pending，没有已记录的 runtime commit，所以不存在"改动冻结内容"的违规；下一次真机收尾会在包含这些文字的提交上建立新的基线。

