# 04: 真机证明三种模式各自的动画与瞬时行为

Status: ready-for-agent
Blocked by: 03（默认走系统过渡动画，三模式端到端可用并落地 ADR；01 与 02 经它传递阻塞）
Requires: macos-27, accessibility, gui-session, multi-space, skylight
Evidence: ../evidence.json

**用户可见结果：** 有一份可复现的真机证据，证明默认 `system` 有 macOS 系统过渡动画、`stretch` 按时长播放连续动画、`instant` 无刻意动画；每种模式读回都到达目标且落地后不出现两个 Space 的菜单栏。改键与自然滚动关闭等本轮未测场景被明确登记为待人工验收，不写成 PASS。

**依据：** [spec](../spec.md#验收策略)、[prototype.md](../prototype.md#判定方法中间帧)（判定方法与唯一权威数值）、[ADR-0033](../../../docs/adr/0033-space-switch-goes-through-a-system-transition.md)（两条判据）、`docs/agents/real-machine-regression.md`（`RM-SPACE-001` 与执行契约）。

## 要做的

1. 扩展现有 `RM-SPACE-001`（或新增专用 case）覆盖三种模式：每个模式在真实 Space 切换中记录菜单栏 layer=24 的 x 采样（~16 ms），算 `distinctX` / `frames` / 跨度；同时记录当前 Space id64、on-screen 菜单栏归属，`spool config effective` 输出，以及读回耗时。判据必须包含 ADR-0033 两条（current 到达目标 + 无双菜单栏），不能只看 current/active。
2. 场景矩阵：`system`（默认，不写配置）、`stretch` T=120/250/400、`instant`；`stretch` T=250/delta=2 重复三次验证「不叠加时长」的稳定性；`delta=±1` 都覆盖。expected 数值以 prototype.md 为基准：`system` distinctX 70–76 / 约 500 ms；`stretch` T=250 distinctX 33–39 / 约 200–270 ms；`instant` 仅 1 帧瞬态 / 读回 69–79 ms。数值是观测基线，不是新判据——判据是「有连续中间帧 vs 无」与两条 ADR 判据。
3. 读不到 Space 清单、只有一个普通 Space、Accessibility 缺失或桌面被外部 daemon 占用时按 runbook 记 `BLOCKED`，不记 PASS；起始 Space 只记录不切换，fixture case 自己在 case 级切到规范 user Space。桌面独占：同一时刻只有一个 agent 做真机，所有 desktop-disruptive 入口走共享测试锁。
4. 把 `system` 模式的**改键场景**（symbolic hotkey 改绑后合成 chord 是否仍切换）与自然滚动关闭机器的 stretch 方向分别列为 `待人工验收` 的独立人工项，未执行时保持未勾选，profile 保持非 PASS；原型只实测了「禁用 79/81 仍成功」与「自然滚动默认开启」。
5. 结构化证据落在 `.scratch/space-switch-animation/evidence.json`（`spool-feature-evidence-v1`），由票的 `Evidence:` 字段引用；保持 schema 合法、outcome 与 case 记录一致。本轮文档不写该文件。

## 验收

- [ ] 三种模式都有可复核的帧证据与读回结果：到达目标、无双菜单栏；`instant` 无连续中间帧。
- [ ] `stretch` 的 120/250/400 时长差异可见；T=250/delta=2 三次重复都落地且耗时不按 delta 翻倍。
- [ ] `spool config effective` 显示每种模式与时长，与观测到的行为一致。
- [ ] 改键场景、自然滚动关闭场景保持 `待人工验收` 且未勾选；`Requires:` 中未满足的 profile 保持 BLOCKED，不以确定性测试冒充真机 PASS。
- [ ] 证据 JSON 符合 `spool-feature-evidence-v1`，`./scripts/check` 通过。

## 测试范围

- 真机 case 的脚本/探针改动只在 runner/runbook 契约内有界扩展，不改读回判据；证据可被 `scripts/check-doc-contracts` 与 runbook 交叉核对。
- 确定性测试不是本票的通过依据；`cargo test` / `swift test` 已在票 01–03 验证。

## 真机项

- 全部真机项均 `待人工验收`，本轮文档不执行。用户显式要求时才运行 `./scripts/real-machine-regression run --case RM-SPACE-001`（或新 case）并附证据；`desktop-disruptive` case 默认允许执行，`human-required` 项走 prepare/verify。

## 执行说明

- 从干净 worktree 另起实现分支；先 `./scripts/real-machine-regression run --dry-run --changed <base>` 看选中 case；票内只跑相关 crate 测试；提交前运行 `./scripts/check`。
