# 07: 五个 human-required 用例的准备与验收记录

Status: ready-for-human

Blocked by: none

Requires: macos-27, multi-space, physical-input, visual-observation, multi-display, system-settings, chrome

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** `known-spaces-deepening` 的五个 `human-required` 用例全部由人类实际执行并留下可核验结论：`RM-VISUAL-001`、`RM-VISUAL-002`、`RM-VISUAL-004`、`RM-DISPLAY-002`、`RM-FAIL-001`。agent 已完成 18 个 core 用例，这五个是 agent 不允许代为签收的部分。

**为什么：** 这些用例证明的是 agent 原理上无法证明的事情：替身在 Mission Control 里的可见范围、真实指针经过分割把手时的光标与材质观感、Chrome 原生标签合并是否被 Spool 干扰、物理拔插显示器后的归属与焦点、以及权限被拒后的能力边界。把它们记成 PASS 等于伪造证据；而长期停留在 `UNVERIFIED` 又会让 runbook 的"当前状态"失真。`RM-VISUAL-004` 尤其重要：只有人类在真实 Chrome 里拖标签才能确认 Spool 没有打断原生合并。

> **2026-11-23 引用修正：** 原文中的 `RM-DRAG-001` 已从 runner/runbook 删除（ADR-0017 之后 Drop Zone 契约被移除），Chrome 标签转移的人工验收集现在由 `RM-VISUAL-004` 承担；Slot Drag 的自动换位与隔离由 `RM-INPUT-002` 承担。`RM-DRAG-001` 不再作为本票的验收 case。

流程：每个用例先 `prepare` 生成 run 目录与步骤，人类执行并保存截图/录像，再用 `verify --result pass|fail|blocked` 记录。`RM-FAIL-001` 会改动系统权限，操作前必须有明确的人工动作。

- [ ] 五个用例各自 `prepare` 并留下 run 目录
- [ ] 五个用例各自执行完毕并 `verify`，结果为 pass、fail 或 blocked 之一，不留空
- [ ] 每个 pass 都附有截图或录像等可核验证据
- [ ] `RM-VISUAL-004` 明确记录：Chrome 标签原生命中不受干扰、全程无 Spool Slot Drag Handle/源 Slot 高亮/目标轮廓、前台应用未被隐藏、无 stuck Drag Gate；Slot Drag 只交换一次与隔离方向由 `RM-INPUT-002` 覆盖（当前被 AX 前置条件阻塞）
- [ ] runbook 中这五个用例的状态与 `verify` 结论一致，未执行或不可执行的项写明 `UNVERIFIED`/`BLOCKED` 而不是 PASS

## Answer

### 2026-11-23 真机执行（prepare 完成，人工验收未执行）

执行 commit：`4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64，单显示器（`display_count = 1`，1470×956），Accessibility 与 Screen Recording 均 granted。

| Case | prepare run | 状态 |
| --- | --- | --- |
| `RM-VISUAL-001` | `20261123T222543-81397` | PREPARED；`multi-space` 为 BLOCKED（活动 ordinary Space 只有 1 个），人工 Mission Control 观察未执行 |
| `RM-VISUAL-002` | `20261123T222420-79539` | PREPARED；等待人工指针/视觉观察 |
| `RM-VISUAL-003` | `20261123T222543-81391` | PREPARED；等待人工 Slot Drag 反馈观察 |
| `RM-VISUAL-004` | `20261123T222544-81403` | PREPARED；需要人工用真实 Chrome 拖标签 |
| `RM-DISPLAY-002` | `20261123T222544-81409` | PREPARED；但 `multi-display` BLOCKED（单屏），物理拔插无法执行 |
| `RM-FAIL-001` | — | **无法 prepare**：runner 的 `prepare`/`verify` 只接受 `runner == "human"`，而 registry 把 `RM-FAIL-001` 标为 `unverified`，尽管 runbook 把它列为 `human-required`。这是 runner 与 runbook 的一处不一致，需要实现该 case 的 human fixture 后才能 prepare。 |

结论：五张票的 prepare 目录已具备（`RM-FAIL-001` 例外），但没有任何一项被 `verify` 为 PASS；没有把人工结论写成 PASS。阻塞原因是 `multi-display` / `multi-space` 环境缺失与 `RM-FAIL-001` 的 runner 缺口，而不是代码结论。

### 给 owner 的逐步操作清单

1. **RM-VISUAL-001（Mission Control 替身可见性）**：先让活动显示器具备至少两个 ordinary Space；在 Space A 制造一个替身态容器；按 F3 进入 Mission Control；确认替身只在 Space A 缩略图可见、其他 Space 不可见；截图后执行 `./scripts/real-machine-regression verify RM-VISUAL-001 --result pass|fail|blocked --evidence <path> --json`。
2. **RM-VISUAL-002（指针/动画/材质）**：用真实鼠标经过 Split Handle，并触发 real→替身→real；观察 cursor 方向、无闪烁/无空帧、圆角/遮罩/阴影符合 presentation spec；截图或录像后 `verify`。
3. **RM-VISUAL-003（Slot Drag 反馈）**：准备至少两个同 Space 有效目标 Slot 与一个 Floating 窗口；从 Slot Drag Handle 拖过有效目标、hover、空白/Floating 区域后无效松手；确认源高亮、目标轮廓、hover active 清晰且不遮内容，无效松手清空反馈并恢复 Arrow；截图后 `verify`。
4. **RM-VISUAL-004（Chrome 标签转移）**：打开两个 Chrome 窗口与多个标签；无修饰拖动标签到另一 Chrome 窗口，确认原生合并；全程不应出现 Spool Slot Handle/高亮/轮廓；截图后 `verify`。
5. **RM-DISPLAY-002（物理拔插/跨屏焦点）**：接上第二块显示器后执行；当前单屏只能记 `BLOCKED (single display)`。
6. **RM-FAIL-001（权限拒绝边界）**：需要人工在 System Settings 中逐项撤销 Accessibility/Screen Recording；当前 runner 无 human fixture，先补 runner 或改走人工记录的等价流程。
