# 04: 真机回归与 Drag to Swap 契约收尾

**需要构建：** 普通窗口拖动换位完成真机与人工验收，仓库中所有旧 `Option`/`Cmd+Alt` 换位契约都替换为普通拖动与显式 Drop Zone。自动 system probe 证明真实标题栏拖动、内容拖动、固定 Drop Zone、成功换位和 Zone 外 reconcile；人类使用物理鼠标证明 Chrome 标签合并不受 Spool 干扰，并确认前台应用不会被 Spool 隐藏。

**Blocked by:** 03 - Native content drag and outside-Zone safety

**Requires:** macos-27, input-monitoring, multi-display, chrome, physical-input

Status: ready-for-human

- [x] `RM-INPUT-001` 使用无修饰键真实标题栏拖动完成双向换位，并验证完整目标外框、固定 Drop Zone、active 反馈和 Zone 外不换位。
- [x] `RM-INPUT-001` 验证内容拖动不移动窗口、不改变树、不显示换位 UI，也不产生多余 settled reconcile。
- [x] `RM-INPUT-001` 连续拖动同一 split handle 两次，第二次 handle 在 mouse-up 后 `500ms` 内可观察；双向 native drag-to-swap 在 mouse-up 后 `300ms` 内可观察。
- [x] `RM-PERF-002` 只测 split-handle latency：连续拖动同一 handle 两次，第二次在 mouse-up 后 `500ms` 内可观察，交互前连续三次 `status` RPC 均不超过 `75ms`。
- [ ] 物理 Chrome 验收集由 `RM-VISUAL-004` 承担：无修饰拖动 Chrome 标签可原生合并，全程无 Spool Slot Drag Handle/源高亮/目标轮廓；没有 stuck Drag Gate。Slot Drag 只在有效目标松手时换位一次、无效区域不换位的自动部分是 `RM-INPUT-002`（`RM-DRAG-001` 已从 runner/runbook 删除）。
- [ ] 人类确认真实操作中 drag-to-swap 不激活目标应用、daemon 不执行 unhide 补偿；stand-in 点击仍可沿用既有源窗口聚焦，普通操作不产生被 Spool 隐藏的前台应用或 stuck Drag Gate。
- [x] 所有仍把 `Option` 或 `Cmd+Alt` 描述为换位条件的 spec、command-flow、performance contract、GLOSSARY 引用和 real-machine case 已更新；新的术语与 ADR 保持一致。
- [ ] 相关 deterministic gates、核心 real-machine suite 与 `human-required` prepare/verify 均按仓库契约运行并保存证据；人工结论没有由 agent 自动记为 `PASS`。

## Answer

### 当前快照与证据边界

- Seed snapshot：`7ae09d5254f53457ace90245e84d3b001e2bec16`。
- 当前分支 HEAD：`3ec56f2096b3e43227548f0a19de63cb99a70f0f`；ticket 01–03 与本轮改动仍在 worktree 中，`git.dirty = true`。下列 run 均绑定该实际 dirty worktree，不冒充 clean runtime commit 的最终 evidence，也不复用其他 worktree 的结果。
- 当前机器：macOS `27.0.1` build `26A434`，arm64，单显示器。

### 契约收口

- 当前契约在 `GLOSSARY.md`、ADR 0014/0015、`docs/agents/command-flow.md`、`docs/agents/performance-profiling.md`、`docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 中统一为：普通无修饰原生拖动；真实窗口需同源窗口移动事实和严格超过 `8pt` 的 pointer threshold；固定名义 `320×200pt` 中央 Drop Zone，逐轴 clamp；只在 Zone 内松手换位；Zone 外由 reconcile 收回源槽位。
- `RM-INPUT-001` 覆盖双向 native drag-to-swap `300ms` 与 same-handle `500ms` latency；`RM-PERF-002` 只覆盖 same-handle `500ms` latency 与 pre-measurement RPC budget，不再重复 drag-to-swap。`RM-VISUAL-004` 保留 Chrome 标签转移与 no-unhide/Drag-Gate 人工验收；Slot Drag 的交换/隔离自动证据由 `RM-INPUT-002` 覆盖（`RM-DRAG-001` 已删除）。
- 旧 closed 文档保留历史 `Option` / `Cmd+Alt` 事实，但已明确标注 `superseded`：layout-core、manual-reconcile、standin-spaces spec/tickets 07/08/12、rust-core-rewrite ticket 21、test-surface-deepening、private-windowserver 历史诊断与 `docs/reference/windowserver-ab.md` 的历史真机记录。测试账本中的旧 press-time modifier 映射已替换为 native-drag arming / fixed Drop Zone 契约。

### 自动真机结果

- `RM-INPUT-001`：视觉收口后专项 run `20261119T160928-7647` **PASS**，duration `28.222s`；最终 full-core run `20261119T155518-3985` 也 **PASS**。交互指标取自同代码 run `20261119T154741-1237`。
  - `SessionEventTap` + 无修饰真实标题栏拖动：首次 swap latency `61.245ms`，反向 restore latency `62.065ms`（均 `<300ms`）。
  - live daemon 在目标完整 frame `783×665pt` 暴露透明、仅描边、不遮挡窗口内容的 overlay；AppKit 契约观察到名义 `320×200pt` Drop Zone（fixture 目标宽仅 `259.31pt`，故逐轴 clamp 为 `259×200pt`），inactive fill `0.12` → active fill `0.28`；目标外框背景 alpha 必须为 `0`。
  - 内容拖动：`tree_unchanged:true`、`window_unmoved:true`，拖动期间未出现 daemon target overlay；deterministic daemon 场景覆盖无 drag `Dirty Mark`。
  - 目标内、Zone 外松手：tree 未改变，源窗口被 reconcile 回原槽位。
  - 连续两次 same-handle drag 的第二次可观察 latency：horizontal `353.077ms`、vertical `459.468ms`（均 `<500ms`）；三次 pre-measurement `status` RPC 最大 `36.779ms`（均 `<75ms`），后续 quiescence 检查最大 `6.408ms` / `2.929ms` / `6.555ms`。
- `RM-PERF-002`：最终 full-core run `20261119T155518-3985` **PASS**，duration `17.446s`；前一轮同代码专项 run `20261119T154822-1391` 的指标如下。
  - 本 case 只测 split-handle latency，不包含 drag-to-swap。
  - 同 handle 连续拖动第二次可观察 latency：horizontal `351.915ms`、vertical `354.412ms`（均 `<500ms`）。
  - pre-measurement 三次 `status` RPC 最大 `42.243ms`（均 `<75ms`）。
- 最终 full core：`14 PASS / 3 BLOCKED / 0 FAIL`。只有依赖第二显示器的 `RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003` 为 BLOCKED；单显示器环境不能替代这些证据。

### 人工验收集（`RM-VISUAL-004`，取代已删除的 `RM-DRAG-001`）

- 历史 prepare run `20261119T155909-4931` 是针对当时仍存在的 `RM-DRAG-001`；该 case 已随 ADR-0017 删除，步骤中的固定 `320×200pt` Drop Zone 已 superseded，不能再照抄。
- 2026-11-23 在当前 commit `4f644ac2` 上用 `RM-VISUAL-004` 重新 prepare：run `20261123T222544-81403`，manifest 状态 `PREPARED`。
- Instructions：`.build/real-machine-regression/20261123T222544-81403/human-instructions.md`
- Evidence dir：`.build/real-machine-regression/20261123T222544-81403/evidence/`
- 待人类在 macOS 27 Chrome profile 中用物理 mouse 执行：
  1. 打开至少两个 Chrome 窗口和多个标签；
  2. 无修饰拖动标签到另一 Chrome 窗口，确认 Chrome 原生合并，且全程不出现 Spool Slot Drag Handle、源 Slot 高亮或目标轮廓；
  3. 确认拖动标签期间 Spool 未隐藏前台应用、没有 stuck Drag Gate；
  4. 保存截图或录像并运行：
     `./scripts/real-machine-regression verify RM-VISUAL-004 --result pass --evidence <path> --json`
- Slot Drag 的“有效目标松手交换一次、无效区域不交换”不再由人工 Chrome case 承担，自动证据是 `RM-INPUT-002`（当前被 AX 前置条件阻塞，见下）。
- 未运行 verify，不声称 Chrome 标签合并、前台应用不隐藏/unhide 或 no stuck Drag Gate 的人工结论已通过。

### 确定性门禁

- `cargo test -p spool-domain drag::tests`：**PASS**，10 tests。
- `cargo test -p spool-daemon engine_host::tests`：**PASS**，107 tests。
- `cargo test -p spool-platform`：**PASS**，39 unit tests + 10 probe tests。
- `cargo check -p spool-platform --all-targets`：**PASS**。
- `swift test --package-path .`：**PASS**，12 tests / 3 suites，0 failures。
- `./scripts/check-ledger --worktree`：**PASS**，`12 -> 12`。
- `./scripts/test-contract`：**PASS**。
- `./scripts/test-system`：**PASS**，`system_probe=passed`，cleanup 无残留。
- `./scripts/cleanup-system-probes --check`：**PASS**，无 daemon/helper/temp bundle 残留。
- `./scripts/check`：**BLOCKED**。workspace/clippy 与 generated Swift IPC contract 已通过；`check-doc-contracts` 按 `docs/agents/commit-workflow.md` 拒绝未提交的 runtime changes after `5b59760264533acf62d4df23fc4a17254127ed66`，并明确要求 amend 到该 runtime commit 或另建 runtime commit 后重跑真机证据。没有提交、没有 `--no-verify`、没有伪造 evidence。


### 尚未完成

- `RM-VISUAL-004` 人类物理验收与 evidence verify（prepare 已完成，人工未执行）。
- `RM-INPUT-002` 自动换位/隔离：当前 commit `4f644ac2` 上与其余 probe case 一起失败于共享前置 `AX window notification set mismatch: expected {appeared,minimized,moved,resized,restored,vanished}, got {}`（core run `20261123T222558-81531`），记为 BLOCKED 而非 PASS。
- 双显示器上的 `RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003`（单屏，`multi-display` BLOCKED）。
- `./scripts/check` / `test-fast` 仍被历史 Current HEAD Evidence/runtime SHA gate 阻塞；当前 ticket 为 `ready-for-human`，不 resolved。

最终确定性验证：`cargo test --workspace`、`swift test`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/test-system`、`./scripts/build` 均 PASS；full core 为 `14 PASS / 3 BLOCKED / 0 FAIL`。
