# 08: 双屏真机验收矩阵

Status: ready-for-human

Blocked by: 04（焦点显示器命令在多屏下的语义）、05（跨屏移动窗口落到目标屏当前 Space 并按目标屏钳位）、06（显示器拔插后，Spool 停在屏外的窗口必须回到可见屏内）、07（原生全屏只接管一块屏，其余屏继续平铺）

Requires: multi-display

**切片说明：** 本票是验收票，不是能力票。它不新增用户可见命令，只把 04–07 的能力放进同一次双屏真机运行里，产出可机读证据并替换 runbook 的 HEAD 证据。单独一台机器无法分两次证明“跨屏”与“拔插”共享同一拓扑，因此它们在同一票里收敛。

**需要构建：** 一台接两块屏的 macOS 27 主机上，多显示器语义的全部结论有可机读证据：跨屏焦点、跨屏移动、拔插、把手归属、恢复不跨屏，以及“单屏 BLOCKED 不得写成 PASS”的诚实记录。

- [ ] `./scripts/feature-preflight --deep --json` 报告 `multi_display` 与 `display_move_targets` 为可用；否则本票保持 `BLOCKED`。
- [ ] `./scripts/real-machine-regression run --suite core --json` 在干净 runtime commit 上返回 suite PASS（含 `RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-DISPLAY-004`）。
- [ ] 单独运行 `RM-DISPLAY-002`（拔插）与 `RM-DISPLAY-005`（多屏把手），两者 PASS 并有 evidence。
- [ ] 07 登记的新全屏双屏 case 可运行并 PASS；未登记则本票不完成。
- [ ] 证据 JSON 写在本 feature 目录（`.scratch/multi-display/evidence.json`），每个 run 声明 `"dirty": false`，run ID、duration、window IDs 与 runbook 交叉一致。
- [ ] 更新 `docs/agents/real-machine-regression.md` 的 `## Current HEAD Evidence`，写明显示器数量、两块屏的 `DisplayID` 与各自 Space 条形状（原始值，不只写结论）。
- [ ] 单屏主机上的 core run 若仍出现 `RM-FOCUS-002` / `RM-DISPLAY-00x` 的 `BLOCKED`，保持 `BLOCKED`，不得改写成 `SKIPPED` 或 `PASS`。
- [ ] `./scripts/check`、`./scripts/check-doc-contracts` 通过，且这是 runtime commit 之后的纯证据后继提交。

## Answer

（双屏真机运行后填写。）
