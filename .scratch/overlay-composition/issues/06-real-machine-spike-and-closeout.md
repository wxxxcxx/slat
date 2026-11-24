# 06: 真机 spike、runbook 登记与阶段 1 收尾

Status: ready-for-human
Blocked by: 05 — overlay 生命周期、Space 切换与形状不变量；以及外部前置 EXT（`.scratch/backdrop-states/issues/02–04` 合入集成分支）
Requires: macos-27, accessibility, input-monitoring, screen-recording, multi-space, multi-display, stage_manager, system-settings, visual-observation, performance-tools

**需要构建：** 真机 runbook 中有可执行的 `RM-INPUT-003` 与 `RM-VISUAL-006`；阶段 1 的 overlay 在真实 macOS 上证明「把手可点、非把手穿透」，并在 Space 切换、Mission Control、Stage Manager、原生全屏、多显示器与不同 Retina scale 下表现符合规格。显存代价被实测并记录，阶段 1 以诚实的 PASS / BLOCKED / 待人工验收收尾。

- [ ] `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 登记 `RM-INPUT-003`（desktop-disruptive）与 `RM-VISUAL-006`（human-required），写清 Profiles、Method、Pass、Cleanup；登记发生在产生证据的 runtime commit 中，不在纯文档提交里事后补定义。
- [ ] 若 `RM-INPUT-003` 采用自动 probe，则加入 `spool-system-probe` 的 case 列表与实现；若保留人工步骤，则 `prepare` 提供的 fixture 能让人类完成同样的点击判断。两种形式都必须读取真实 WindowServer 命中结果，不能只靠返回值。
- [ ] `RM-INPUT-003`：点击把手时下面的 app 收不到该点击；点击非把手区域时下面的 app 正常收到（文本选择、窗口拖动、按钮点击至少各一）；从把手开始的拖动在指针移出把手后仍持续并正常结束；切到另一 Space 再切回后，把手仍可点、非把手仍穿透，且 overlay 没有 `orderOut`/重建；不出现整屏吞点击。
- [ ] `RM-VISUAL-006`：Mission Control 与 Stage Manager 暂停时不出现残留 overlay 或 stage strip 残影；原生全屏 Space 下按 `Transient` 规则隐藏；最大化边框在最大化窗口之上可见；多显示器与 1x/2x mixed scale 下位置、圆角、清晰度正确。
- [ ] Space 切换后的 shape 保留性 spike 有结论：若 macOS 重置 shape，确认实现已在 Space 重新可见后的第一趟重算，并在 case 中记录观察；若未重置，也记录证据，不能只写推理。
- [ ] 显存实测：用 `footprint` / `vmmap` / WindowServer 内存记录 K 个已访问 Space 的常驻代价，与理论值（1470×956@2x 约 21 MiB/层/Space，6K 约 78 MiB/层/Space）对照；确认常驻模型（D3）的实际占用并写入证据与诊断/日志，供后续观测。
- [ ] 最终代码树上运行完整确定性套件（`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`），结果写入 `## Answer`。
- [ ] 证据 JSON 位于 `.scratch/overlay-composition/` 并符合 `spool-feature-evidence-v1`，声明 `dirty: false`；真机项未执行时保持未勾选并写 `待人工验收` / `BLOCKED`，不得写成 PASS。
- [ ] 收尾：spec 与本 feature 各票状态、必要的 test ledger、阶段 2（B 层）交接说明更新完毕；不把阶段 2 的工作混进本票。

**测试范围：** 完整确定性套件（见上）；用户显式要求时运行 `./scripts/real-machine-regression run --case RM-INPUT-003 --json` 与 `./scripts/real-machine-regression prepare/verify RM-VISUAL-006`；单屏或缺少 `multi-display` / `stage_manager` / `visual-observation` 时对应项记 `BLOCKED`。

**不做什么：** 不做阶段 2、B 层合并或焦点底板改造；不新增功能、配置或 IPC；不做运行时双 presenter fallback；不修改 runbook 中与本 feature 无关的 case；不把未运行的真机行为写成通过。
