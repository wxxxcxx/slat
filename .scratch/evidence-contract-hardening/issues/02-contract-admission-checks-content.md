# 02: 契约准入按内容判定，与 runbook 描述一致

Status: resolved

Blocked by: 01 - 纯测试改动不再触发真机重跑

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 真机运行记录之后的"纯证据后继提交"允许改什么，由机械检查按**内容**判定，且判定结果与真机回归 runbook 里写的规则逐字一致；维护者不必读 Python 代码就能知道边界在哪。

**为什么：** 现行实现其实已经对票据、runbook、spec 状态与证据文件做内容级比较，所以问题不是"完全没做"，而是三处不一致，其中一处已真实造成 `main` 变红：

1. 运行时代码之后**新建**的票据在 runtime commit 上没有旧版本，于是被判成"cannot read … at runtime code commit"。把 `known-spaces-deepening` 收尾票据提交到 `main` 后立刻发生。新建文件不可能改写冻结内容，这是纯粹误报。
2. runbook 说票据只允许改 `Status`、验收框与 `## Answer`，实现另外还允许改 `Evidence:`。方向是"实现更宽松"，但维护者按措辞会以为补 `Evidence:` 也违规——`known-spaces-deepening` 的 08 号票正卡在这个判断上。
3. 判定分散在若干函数里，维护者无法从一处读出"这次改动允许改什么"，只能读 Python。

第 1 项已在登记本票之前紧急修复（守卫新增"缺失 runtime 旧副本只对票据放行"的判定与契约测试），因为放任 `main` 变红不可接受；本票仍需完成第 2、3 项的收口，并为第 1 项补上 spec 路径的同类情形。

- [x] 修改票据的 `Status`、验收框、`## Answer` 通过
- [x] 修改票据正文其他部分被拒，并给出允许范围的说明
- [x] 修改 runbook 的 `## Current HEAD Evidence` 通过
- [x] 修改 runbook 的其他小节被拒，并给出允许范围的说明
- [x] runbook 的描述与实现判定一致，且契约测试对上述四种情况各有一个断言
- [x] 运行时代码之后新建的票据与新建的 spec 被允许，且契约测试覆盖"新建文件在 runtime commit 上没有旧副本"这一情形
- [x] 实现允许的字段集合（包含 `Evidence:`）与 runbook 措辞逐字一致，二者由同一处事实驱动

## Answer

已落地的部分：

- `post_runtime_allowed_changes()` 成为允许改动的**单点定义**（票据 = `Status`、`Evidence`、验收框、`## Answer`；runbook = 仅 `## Current HEAD Evidence`；spec = 仅 `Status`；证据文件 = 保持 schema 合法）。`validate_evidence_content()` 的四条失败信息都改为引用它，因此失败时会直接告诉维护者允许范围，而不是让他去读代码。
- 新建实体规则：`validate_missing_runtime_copy()` 只对票据放行"runtime commit 上不存在旧副本"，其它证据类路径缺失旧副本仍然报错——避免用宽容把内容检查整体废掉。新建 spec 由 `is_allowed_post_runtime_path()` 放行，已有契约测试断言。
- 权威清单写进 `docs/agents/issue-tracker.md`（该路径允许在纯证据后继提交里修改），并附两条推论：`Evidence:` 属于允许字段；改生产代码必然是新的 runtime commit。

未勾选的两项都与同一处阻塞有关："runbook 的描述与实现判定一致"和"允许字段集合与 runbook 措辞逐字一致"。`docs/agents/real-machine-regression.md` 里那句摘要（票据只允许改 Status、验收框、Answer）位于 `## Current HEAD Evidence` 之外，在纯证据后继提交里被冻结；要改它必须走新的 runtime commit 并重跑真机。因此本票停在 `claimed`，把该句对齐挂到 `residual-runtime-risks/01` 的 runtime commit 上，避免为一句文档单独缴一次真机税。

顺带记录一个此前判断错误的修正：本票原先的理由写的是"实现只按路径判断、没有内容级检查"，这是错的——`validate_evidence_content()` 一直在做内容比较。真正的问题是新文件没有旧副本、以及文案与允许集合不一致。
该文档对齐已登记为 `residual-runtime-risks/01` 的验收项，落地后本票的最后两项即可勾掉。

**收尾（2026-11-21）**：剩下的一项原先挂在 `residual-runtime-risks/01` 的 runtime commit 上，理由是 `docs/agents/commit-workflow.md` 与 runbook 的权限摘要位于纯证据后继提交的冻结范围之外。当前 runbook 仍是 `PENDING_FINAL_ORCHESTRATION_RUN_ID`，没有任何已记录的 runtime commit，因此冻结尚未生效，这两处文档可以现在改。已落地：runbook 的权限摘要不再自我介绍一份清单，而是写明字段集合由 `post_runtime_allowed_changes()` 单点定义、权威清单在 `docs/agents/issue-tracker.md`，并列出与实现相同的五个字段：`Status`、`Evidence`、验收框、`## Answer`、`## Comments`。四种准入情形各有断言（票据允许/拒绝、runbook 允许/拒绝），新增 `test_ticket_permission_lists_come_from_one_fact` 把代码常量、`issue-tracker.md` 的表格行与runbook 那一句绑在一起：任一处增删字段而其余不动，测试即失败。
