# 01: 被拒绝或未生效的写入不得种下 echo 抑制

Status: ready-for-agent

Blocked by: none

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/residual-runtime-risks/evidence.json

**需要构建：** 一个窗口的几何写入如果被应用拒绝或最终没有生效，它下一次真实移动仍然会产生脏标记并参与对账；只有确认生效的写入才进入布局几何回声抑制。

**为什么：** 布局趟次在调用写入之前就把窗口 ID 记进"已写入"列表，随后写入可能被拒绝或失败；守护层把这个列表整体转成 2 秒抑制表，而被抑制的事实会被丢掉一次。于是"没写成功"也会让该窗口在下一次真实移动时被当成自身回声吞掉。用户可见后果是：这 2 秒内该窗口的真实移动不会触发对账，窗口停在错误位置直到下一次别的原因让它对账。

修复方向是区分"尝试写入"与"确认生效"，抑制只吃后者。**不得**取消抑制本身——它是 ADR-0014 明确要求的，取消会重新引入自激式布局回声。

本票同时是契约文档对齐的载体：那两处措辞位于纯证据后继提交的冻结范围内，只能随 runtime commit 修改，因此搭本票这一趟，而不为两句文档单独缴一次真机税。

**为什么需要真机**：这条路径的最终证据是真实窗口写入被拒后能否恢复到正确位置，只有真机系统探针能证明；确定性测试只能证明抑制表内容正确。

- [ ] 写入被拒绝时，该窗口的下一个真实移动事实仍产生脏标记
- [ ] 写入确认生效时，回声抑制行为与现在一致，既有回声测试全部通过
- [ ] 新增确定性测试覆盖"写入被拒 → 之后一次真实移动 → 出现脏标记"
- [ ] 在冻结的 runtime commit 上跑 core 真机套件并保存证据，`RM-WRITE-001` 与 `RM-RECON-001` 通过
- [ ] 证据文件与 runbook 的当前证据小节记录本次运行
- [x] 在冻结的 runtime commit 或其祖先内对齐契约文档：把 `docs/agents/commit-workflow.md` 里"runtime commit 包含 tests"改为与纯测试豁免一致（`#[cfg(test)]` 代码改动不算 runtime commit），并把 `docs/agents/real-machine-regression.md` 的票据权限摘要改成指向 `docs/agents/issue-tracker.md` 的权威清单
- [ ] 上述对齐落地后，把 `evidence-contract-hardening` 的 01 与 02 各剩一项勾掉并置 `resolved`

## Comments

- 分诊（2026-11-21）：这一项要求的文档对齐已在 runbook 处于 pending（无任何已记录 runtime commit）时完成，因此下一份基线天然包含它，不需要与本票的生产代码改动挤在同一个提交里。`docs/agents/commit-workflow.md` 已把“runtime commit 包含 tests”改为与 `#[cfg(test)]` 纯测试豁免一致；`docs/agents/real-machine-regression.md` 的票据权限摘要已改为指向 `docs/agents/issue-tracker.md` 的权威清单。本票因此只剩生产代码改动与真机 core 证据。
