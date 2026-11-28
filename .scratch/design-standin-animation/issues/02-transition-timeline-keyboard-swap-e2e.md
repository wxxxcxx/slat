# 02: 过渡时间线 + 键盘交换端到端平滑（tracer bullet）

**需要构建：** 用户按 `alt+shift+h/j/k/l` 交换窗口时不再跳变：changed 窗口的替身先呈现并一次 park 离屏停放（ADR-0021 进入次序 + 票 07 语义），替身按配置时长缓动补间到新 frame（引擎 loop tick 推进），结束时两段式落位（屏外改尺寸 → 单次 instant place，票 08 原语）后撤离替身。整条 diff → timeline → presenter → 落位链路第一次端到端贯通。落位被拒时替身保留到 reconcile 收敛（票 04 语义）。含 domain 层插值纯值（`frame_at`、ease-out）与 daemon 层 per-window timeline 调度器（本票只建「新建与播完」，retarget 在 03）。

**阻塞于：** 01（settled diff）；owner 裁决 Q1/Q2/Q3（`window_frame_animation` 处置、默认开关与时长、停放接受度）——答复并入 spec 前不得开工。

**Status:** needs-info

**Requires:** none

- [ ] domain：timeline 插值纯值（`frame_at(0)==from`、`frame_at(duration)==to`、ease-out 单调）确定性测试
- [ ] daemon：键盘交换触发 transition——每 changed 窗口先 present 后恰好一次 park；动画期每 tick present 单调趋向目标；结束恰好一次两段式落位、先写后撤
- [ ] 落位写被拒：替身保留于目标 rect + 既有 `window write refused` / 保留 Notice 诊断，reconcile 收敛后撤离（票 04 测试形态）
- [ ] 动画窗口的 aspect-drift `ResizeRequest` 停车联动被抑制、动画结束恢复，抑制记诊断（ADR-0040 抑制的推广）
- [ ] 配置键 `layoutTransitionAnimation` / `layoutTransitionDurationMs` 走 ADR-0036 纯数据管线（默认值按 Q2 裁决）；关闭时键盘交换回到 instant 写
- [ ] 真机验收（keyboard swap 平滑、一步到位、无裸露）按 `docs/agents/real-machine-regression.md` 登记为待人工验收（真机项在 09 统一执行）
