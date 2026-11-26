# 02: 接回第二块屏后完成 68312ab3 的真机收尾

Status: ready-for-human

Blocked by: none

Requires: macos-27, multi-display, accessibility, screen-recording

Evidence: .scratch/write-protocol-without-readback/evidence.json

**需要构建：** 在具备第二块显示器的机器上，为 runtime commit `68312ab3` 补齐真机证据并完成收尾：core 套件全部 PASS，`RM-SPACE-002` 与 `RM-DISPLAY-003` 单跑 PASS，`## Current HEAD Evidence` 从 pending 标记替换为真实运行，四个证据文件同步指针，票据 01 置 `resolved`。

**为什么：** 主机当前只有一块显示器（`display_count = 1`），`multi_display` 与 `display_move_targets` 两个环境档位为 BLOCKED，因此 `RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003` 无法通过。core 结果是 15 PASS + 3 BLOCKED（run `20261120T172502-48706`），契约要求全 PASS，所以收尾不可完成。

这不是代码问题：与写入协议相关的三个用例在该 commit 上全部通过（`RM-WRITE-001` 7.176s、`RM-RECON-001` 7.198s、`RM-PERF-003` 23.769s，real_drag 49.59 Hz，`lastFrameMilliseconds` 0.2335 ms）。

本票存在的第二个理由：`## Current HEAD Evidence` 里的 `PENDING_FINAL_ORCHESTRATION_RUN_ID` 会让 `scripts/check-doc-contracts` 提前返回，从而**跳过**不可变路径闸门与真机契约校验。也就是说在收尾完成前，该提交上的 `./scripts/check` 变绿不代表证据齐全。这个状态必须被跟踪，而不是只写在 runbook 的一段散文里。

- [ ] 环境具备第二块显示器，`./scripts/feature-preflight --deep --json` 的 `multi_display` 与 `display_move_targets` 为 PASS
- [ ] 在 `68312ab3` 上重跑 core 套件，18/18 PASS，`dirty = false`
- [ ] 在 `68312ab3` 上单跑 `RM-SPACE-002` 与 `RM-DISPLAY-003`，均 PASS 并记录窗口 ID
- [ ] `## Current HEAD Evidence` 替换为真实运行（runtime commit、三个 run ID、逐例时长与窗口 ID、环境事实、证据边界）
- [ ] `.scratch/write-protocol-without-readback/evidence.json` 新建，`runtime_commit` 为该提交，`runs` 为 runbook 记录的那三个 run ID
- [ ] `.scratch/container-commands-hardening/evidence.json`、`.scratch/known-spaces-deepening/evidence.json`、`.scratch/residual-runtime-risks/evidence.json` 同步指向该运行，并逐项转录新 manifest 的时长与窗口 ID
- [ ] `scripts/test-real-machine-doc-contracts.py` 的 `parsed_evidence()` 只更新数值，不改断言
- [ ] 标记消失后 `./scripts/check` exit 0，且此时它真正校验了真机契约（不再提前返回）
- [ ] 票据 01 置 `resolved`，`RM-WRITE-001` 重写分支若仍未在真机触发，继续如实记录为「确定性覆盖」

## Answer

### 2026-11-23 真机执行（BLOCKED，单屏）

- 执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree）。
- `preflight`：`display_count = 1`；`feature-preflight --deep --json` 的 `multi_display`、`display_move_targets` 仍为 **BLOCKED**（`window_space_write` 也因共享 AX 前置失败而 BLOCKED）。
- 本票的全部验收框都依赖第二块显示器，因此在当前主机上整体为 `BLOCKED (single display)`；没有重跑 core suite 冒充 `18/18 PASS`，也没有改 `## Current HEAD Evidence` 的 pending marker。
- 阻塞边仍成立：票据 01（`ready-for-human`）继续由本票阻塞，本票不解阻。
- 解除条件不变：接上第二块显示器 → `multi_display`/`display_move_targets` 变 PASS → 在干净 runtime commit 上重跑 core suite、`RM-SPACE-002`、`RM-DISPLAY-003` → 刷新四份 evidence 与 runbook，再让票据 01 转 `resolved`。
