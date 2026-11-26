# 08: 关闭 known-spaces-deepening 的 01–05

Status: resolved

Blocked by: .scratch/evidence-contract-hardening/issues/02-contract-admission-checks-content.md

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** `known-spaces-deepening` 的六张 ticket 全部处于 `resolved`，每张都声明自己的 `Evidence:`，并且文档契约检查仍然通过。

**为什么：** 这五张 ticket 的代码已经完成并合入 `main`，测试与真机证据覆盖了它们，但它们缺少 `Evidence:` 行，而"resolved 必须有恰好一个 `Evidence:` 路径"是机械要求，于是它们只能停在 `claimed`。根因是票据撰写时漏了字段，不是契约本身禁止——同一仓库里 `engine-loop` 的 01 号票同样 `Requires: none` 却带 `Evidence:`，因此可以 resolved。

准入规则的关键部分（允许字段单点定义，且 `Evidence:` 属于允许字段）已经落地，所以本票在实质上已解除阻塞；`Blocked by` 写全路径是因为裸编号 `02` 在本 feature 内指向另一张票。原句保留如下作为背景：本票**必须**等 02 的规则定案后再做：允许改动的范围由 02 的判定定案，否则会出现"实现按路径放行、文档说不行"的自相矛盾。选择哪条合法路径（把 `Evidence:` 补进票据、还是另做一次 runtime 提交把它们纳入）由实施者按 02 定案后的规则决定，并在 Answer 中说明依据的是哪一条规则。

- [x] 01–05 各自的 `Evidence:` 指向 `.scratch/known-spaces-deepening/evidence.json`，`Status:` 为 `resolved`
- [x] 六张 ticket 的验收框全部勾选，且各自有 `## Answer`
- [x] 文档契约检查通过，未出现"resolved 缺 Evidence"或"resolved 有未勾选项"的报错
- [x] 提交信息或 Answer 写明依据的是哪一条准入规则
- [x] 未修改任何产品代码、未重跑真机（若某条路径确实要求重跑，则本票改为说明该结论并另开票，不擅自重跑）

## Answer

01–05 各自补上了 `Evidence: .scratch/known-spaces-deepening/evidence.json` 并置为 `resolved`。这个动作依据的是 `docs/agents/issue-tracker.md` 里那条权威说明：`Evidence:` 属于纯证据后继提交的**允许字段**——判定它的是 `scripts/check-doc-contracts` 的 `normalize_evidence_ticket()`，该函数在校验前会剥掉 `Evidence:` 行，因此补字段不会被判成改写冻结内容。这正是本票当初被阻塞的原因被证伪：契约禁止的从来不是补 `Evidence:`，而是改写验收文本或正文。

实施前的状态核对结果：五张票的验收框全部已勾选（分别 9、6、8、7、6 项），各自都有 `## Answer`，`Requires: none`，缺的只有 `Evidence:` 行与 `Status`。因此本票没有改写任何验收文本，只补字段与状态。

验证：`./scripts/check` exit 0。因为这几张票同时出现在 runtime commit 之后的 diff 里且已是 `resolved`，`check_changed_tickets()` 会对它们逐个执行 `validate_resolved_evidence_answer()`——即"恰好一个 `Evidence:`、证据可加载、schema 与 `outcome` 合法、`runtime_commit` 与 Current HEAD Evidence 一致、`commands` 非空、`runs` 被当前证据引用"全部检查，通过即说明这不是绕过而是满足。

未修改任何产品代码，未重跑真机。`known-spaces-deepening` 现在是 6/6 `resolved`；仍开放的是 07（五个 `human-required` 用例，需人工执行）。
