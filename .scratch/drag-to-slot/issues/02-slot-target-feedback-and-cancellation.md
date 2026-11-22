# 02: 槽位目标反馈与安全取消

**需要构建：** Slot Drag 进行中，用户能清楚看到源 Slot、所有有效目标 Slot 和当前 hover 目标；无效区域、取消和系统状态变化不会留下错误反馈、布局写入、串桌状态或卡住的输入闸门。

Blocked by: 01 — 显式 Slot Drag 与内容换位

Requires: macos-27, accessibility, input-monitoring, screen-recording, visual-observation
Evidence: .scratch/drag-to-slot/evidence.json

Status: claimed

- [ ] 源 Slot 在拖动开始时突出显示；所有有效目标 Slot 显示非遮挡轮廓，当前 hover 目标使用更强的 distinct active 状态。
- [ ] 目标反馈只围绕 Slot，不使用 ADR-0015 的窗口中心 Drop Zone；Floating、ignored 和跨 Space 区域不显示可投放状态。
- [ ] 反馈 overlay 不接收鼠标事件、不改变应用层级/焦点，不使用全窗口材质或模糊，不遮住槽位内容。
- [ ] 在有效目标松手时才提交交换；拖回源 Slot、空白、Floating/ignored、目标列表为空或过期目标时取消。
- [ ] 提交前只更新 presentation 与 gesture state，不修改 Window Chain、Slot Profile、Focus Owner、窗口 frame 或持久化状态。
- [ ] Space/Visible Space、显示器、Slot Profile 或候选 Slot 在拖动期间变化时取消手势；不得用旧快照提交。
- [ ] 源窗口消失、最小化、隐藏、离开当前 Window Chain，或 Stage Manager/daemon/应用生命周期中断时取消手势。
- [ ] 取消和完成都会清除目标反馈、恢复普通光标并释放布局闸门；重复取消或结束事件保持幂等。
- [ ] 原生标题栏、内容与文本选择拖动不显示 Slot 目标，不关闭布局闸门，不修改链，也不产生 drag Dirty Mark。
- [ ] 确定性测试覆盖反馈状态转移、有效/无效松手、目标失效、源消失、生命周期中断与零副作用；presentation 值由 `PresentationSpec` 单一来源提供。
- [ ] `RM-VISUAL-003` 的人类观察验收覆盖 Handle、源 Slot、有效/hover/无效目标与取消反馈；缺少 `visual-observation` 时为 `BLOCKED`，不得写成 PASS。
- [ ] 同步 command-flow、真实机器 runbook、presentation 文档与覆盖账本（若测试集合变化）。

## Comments

- 依赖 01 的内容交换与手势状态；本 ticket 不改变“两个 Slot 内容互换、槽位几何不变”的提交语义。
