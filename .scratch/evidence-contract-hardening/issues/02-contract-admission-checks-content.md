# 02: 契约准入按内容判定，与 runbook 描述一致

Status: ready-for-agent

Blocked by: 01 - 纯测试改动不再触发真机重跑

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 真机运行记录之后的"纯证据后继提交"允许改什么，由机械检查按**内容**判定，且判定结果与真机回归 runbook 里写的规则逐字一致；维护者不必读 Python 代码就能知道边界在哪。

**为什么：** runbook 声称做内容级比较——"Ticket 只允许改变 `Status`、验收框状态和 `## Answer`；本 runbook 只允许改变 `## Current HEAD Evidence`"。但当前实现只按路径判断，而票据路径是整体放行的。结果有两面：改票据正文不会被拦（写下的规则形同虚设），同时维护者会误以为它会被拦，从而做出错误的成本判断。这一条与 01 同处一个判定函数，串行实施以免冲突。

- [ ] 修改票据的 `Status`、验收框、`## Answer` 通过
- [ ] 修改票据正文其他部分被拒，并给出允许范围的说明
- [ ] 修改 runbook 的 `## Current HEAD Evidence` 通过
- [ ] 修改 runbook 的其他小节被拒，并给出允许范围的说明
- [ ] runbook 的描述与实现判定一致，且契约测试对上述四种情况各有一个断言
