# 02: 契约准入按内容判定，与 runbook 描述一致

Status: ready-for-agent

Blocked by: 01 - 纯测试改动不再触发真机重跑

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 真机运行记录之后的"纯证据后继提交"允许改什么，由机械检查按**内容**判定，且判定结果与真机回归 runbook 里写的规则逐字一致；维护者不必读 Python 代码就能知道边界在哪。

**为什么：** 现行实现其实已经对票据、runbook、spec 状态与证据文件做内容级比较，所以问题不是"完全没做"，而是三处不一致，其中一处已真实造成 `main` 变红：

1. 运行时代码之后**新建**的票据在 runtime commit 上没有旧版本，于是被判成"cannot read … at runtime code commit"。把 `known-spaces-deepening` 收尾票据提交到 `main` 后立刻发生。新建文件不可能改写冻结内容，这是纯粹误报。
2. runbook 说票据只允许改 `Status`、验收框与 `## Answer`，实现另外还允许改 `Evidence:`。方向是"实现更宽松"，但维护者按措辞会以为补 `Evidence:` 也违规——`known-spaces-deepening` 的 08 号票正卡在这个判断上。
3. 判定分散在若干函数里，维护者无法从一处读出"这次改动允许改什么"，只能读 Python。

第 1 项已在登记本票之前紧急修复（守卫新增"缺失 runtime 旧副本只对票据放行"的判定与契约测试），因为放任 `main` 变红不可接受；本票仍需完成第 2、3 项的收口，并为第 1 项补上 spec 路径的同类情形。

- [ ] 修改票据的 `Status`、验收框、`## Answer` 通过
- [ ] 修改票据正文其他部分被拒，并给出允许范围的说明
- [ ] 修改 runbook 的 `## Current HEAD Evidence` 通过
- [ ] 修改 runbook 的其他小节被拒，并给出允许范围的说明
- [ ] runbook 的描述与实现判定一致，且契约测试对上述四种情况各有一个断言
- [ ] 运行时代码之后新建的票据与新建的 spec 被允许，且契约测试覆盖"新建文件在 runtime commit 上没有旧副本"这一情形
- [ ] 实现允许的字段集合（包含 `Evidence:`）与 runbook 措辞逐字一致，二者由同一处事实驱动
