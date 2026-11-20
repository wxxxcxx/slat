# 07: 五个 human-required 用例的准备与验收记录

Status: ready-for-human

Blocked by: none

Requires: macos-27, multi-space, physical-input, visual-observation, multi-display, system-settings, chrome

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** `known-spaces-deepening` 的五个 `human-required` 用例全部由人类实际执行并留下可核验结论：`RM-VISUAL-001`、`RM-VISUAL-002`、`RM-DRAG-001`、`RM-DISPLAY-002`、`RM-FAIL-001`。agent 已完成 18 个 core 用例，这五个是 agent 不允许代为签收的部分。

**为什么：** 这些用例证明的是 agent 原理上无法证明的事情：替身在 Mission Control 里的可见范围、真实指针经过分割把手时的光标与材质观感、Chrome 原生标签合并是否被 Spool 干扰、物理拔插显示器后的归属与焦点、以及权限被拒后的能力边界。把它们记成 PASS 等于伪造证据；而长期停留在 `UNVERIFIED` 又会让 runbook 的"当前状态"失真。`RM-DRAG-001` 尤其重要：本 spec 把换位从 `Option` 修饰键改成无修饰拖动，只有人类在真实 Chrome 里拖标签才能确认没有打断原生合并。

流程：每个用例先 `prepare` 生成 run 目录与步骤，人类执行并保存截图/录像，再用 `verify --result pass|fail|blocked` 记录。`RM-FAIL-001` 会改动系统权限，操作前必须有明确的人工动作。

- [ ] 五个用例各自 `prepare` 并留下 run 目录
- [ ] 五个用例各自执行完毕并 `verify`，结果为 pass、fail 或 blocked 之一，不留空
- [ ] 每个 pass 都附有截图或录像等可核验证据
- [ ] `RM-DRAG-001` 明确记录：标签合并不受干扰、Drop Zone 内只交换一次、Zone 外不交换且回槽、前台应用未被隐藏、无 stuck Drag Gate
- [ ] runbook 中这五个用例的状态与 `verify` 结论一致，未执行或不可执行的项写明 `UNVERIFIED`/`BLOCKED` 而不是 PASS
