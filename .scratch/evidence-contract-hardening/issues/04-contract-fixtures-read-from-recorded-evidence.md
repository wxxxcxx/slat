# 04: 契约夹具从录制证据读取，不再硬编码上一轮数值

Status: claimed

Blocked by: 03 - 每个 feature 自己的 evidence，取消共享滚动镜像

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 一次真机收尾提交只改动数据文件，不再修改契约测试的源码；契约测试仍然能对篡改过的数值报错。

**为什么：** 校验真机契约的测试把上一轮的 runtime commit、run ID、时长与窗口 ID 写死在测试函数里，并用它们校验真实的证据文件。于是每次收尾都要改测试源码里的数字——`02845e1f`、`6c648ce4`、`fff5e42a` 三次提交都做了这件事。危险之处不在于麻烦，而在于"为了让测试通过而编辑测试"变成了每次收尾的常规动作；一旦有人把断言也一起改松，就没有第二道防线。

- [x] 收尾提交不再修改契约测试源码，只更新数据文件
- [x] 夹具从录制证据读取 runtime commit、run ID、时长与窗口 ID
- [ ] 故意篡改数据文件里的一个窗口 ID 或时长时，契约测试失败
- [x] 缺失录制证据时测试明确失败并说明缺什么，不静默跳过

## Answer

夹具不再含任何上一轮数值。`scripts/test-real-machine-doc-contracts.py` 里新增 `recorded_evidence()`：它读 `FIXTURE_TICKET`（`container-commands-hardening` 01 号票）的 `Evidence:` 字段，再按该路径加载那份 `spool-feature-evidence-v1` 文档；两者都可传 `root`，所以缺失场景能在临时目录里构造，不再把测试绑在仓库当前票据状态上。`parsed_evidence()` 与 `valid_structured_evidence()` 都由它派生，runtime commit、run ID、时长、窗口 ID 只存在于数据文件里。

派生规则写在 `parsed_evidence(evidence)`：每条非 core run 变成 `cases[case] = {run_id, duration_seconds, windows}`，core run 变成 `core_run_id` 加 `core_cases[case] = {duration_seconds, windows}`，与 `parse_current_evidence()` 的返回形状一致。

**实测"只改数据"：** 把 `container-commands-hardening/evidence.json` 里 `RM-SPACE-002` 的 `duration_seconds` 临时改成 `99.125`，`parsed_evidence()` 立刻返回 `99.125`，测试源码一字未改；随后还原，`git status` 干净。测试文件里剩下的 40 位哈希与 run ID 只出现在伪造票据/伪造 runbook 字符串里，那些是解析器测试的输入，收尾不需要动它们。

**第二读者分三层落地：**

1. `recorded_evidence_documents()` 不再按文件名扫描：它遍历 `evidence_contract_tickets()`，用每张票的 `Evidence:` 字段定位文档。所以叫 `runs.json` 也逃不掉，空集合直接抛 `no ticket declares a recorded evidence document` 而不是"零个文档互相一致"。
2. `validate_recorded_evidence_agreement()` 比较同一个 run ID 在不同文档里的 `case`、`duration_seconds`、`window_ids`（含 core run 内嵌的 case）。缺字段不算冲突；`window_ids` 按字符串比较，`[1,2]` 与 `["1","2"]` 不算冲突。
3. `validate_claimed_run_facts()` 在文档声称的提交等于 `## Current HEAD Evidence` 记录的提交时，把 run 的 duration 与窗口 ID 与该小节逐个比对。

实测：把 `container-commands/evidence.json` 的 `RM-DISPLAY-003` 窗口 ID 改成 `999999`，`./scripts/check-doc-contracts` 立刻失败并指出是哪两份文档、哪个 run、哪个字段；把 `.scratch/engine-loop/evidence.json` 写成非法 JSON，报 `cannot read recorded evidence: <path>: ...` 而不是 traceback；`test_tampered_shared_run_facts_are_rejected` 与 `test_claimed_run_facts_are_read_against_the_runbook` 分别覆盖跨文档与 runbook 两条线。

**缺录制证据时明确失败：** 票据没有 `Evidence:` 字段时抛 `declares no single Evidence path`，声明的文档不存在时抛 `recorded evidence <path> is required: ...`，两者都由 `test_missing_recorded_evidence_fails_loudly` 在临时目录里固定。

规则同步写进 `docs/agents/issue-tracker.md`。

验证：`./scripts/check-doc-contracts`、`python3 scripts/test-real-machine-doc-contracts.py`（48 个测试，全部在 `main` 中被调用）、`./scripts/check`、`./scripts/test` 全部通过。

**第 3 项验收没有勾选。** 篡改检测现在对"有第二读者"的 run 成立：跨文档共享的 run（今天就是三个 cfb47f5a run）、以及声称当前记录提交的 run（runbook 小节）。但历史上只被一份文档记录的 run——例如 `split-handle-bounds` 的 `20261118T183624-21319`——没有任何独立记录可以对照：它的 manifest 在 gitignored 的 `.build/` 下。要让这一项成立必须先把 manifest 变成全新检出里可读的事实，那正是 05 号票要做的取舍，所以本票保持 `claimed`。

边界：`parsed_evidence()` 与 `valid_structured_evidence()` 现在读同一份文档，所以单测里 `allowed_runs` 自洽；真正的独立性由守卫的 runbook 路径与跨文档规则承担，两者都有反例测试。
