# 01: 显式 Slot Drag 与内容换位

**需要构建：** 用户从当前聚焦平铺 Slot 的 Spool 自有 Slot Drag Handle 开始拖动，松手在另一个平铺 Slot 时交换两个槽位的内容。其他链项、Slot Profile、槽位边界与布局几何保持不变；普通原生窗口拖动不参与该路径。

Blocked by: none

Requires: macos-27, accessibility, input-monitoring

Status: ready-for-agent

- [ ] `spool-domain::presentation` 定义 Slot Drag Handle 与目标提示所需的产品视觉/interaction 值；`spool-platform` 只映射 `PresentationSpec`，不新增硬编码视觉常量。
- [ ] 只有当前聚焦平铺 Slot 的 Slot Drag Handle 上的 `MouseDown` 开始手势；标题栏、应用内容、Floating Container、ignored 窗口和其他无关按下都不开始。
- [ ] 手势开始时快照源 WindowID/Slot、当前 Known Space、Slot Profile 与候选 Slot/Window Interaction Rect；拖动期间不读取 live AX frame 或 size limits。
- [ ] 目标只能是当前 Known Space 中除源 Slot 外的平铺 Slot；Floating、ignored 与其他 Known Space 的目标不可投放。
- [ ] pointer motion 使用事件自带坐标；`MouseDown` / `MouseUp` 保持控制边界，连续 motion 的合并不跨越它们。
- [ ] 有效 `MouseUp` 只交换源与目标 Slot 的窗口内容，其他链项顺序和链长不变；不得走 insert 或让后继内容顺移。
- [ ] 交换前后 Slot Profile 完整相等，槽位边界、切分方向和其他 Slot 几何不变；只有源/目标窗口 frame 按各自新 Slot 调整。
- [ ] Focus Owner 保持源 WindowID；提交不激活或提升目标应用，也不改变 Floating Layer 栈序/MRU。
- [ ] 成功路径只执行一次 interactive layout；匹配的 Layout Geometry Echo 被吸收，不触发 settled reconcile、readback 等待或重复布局。
- [ ] 松手在源 Slot、空白或无效目标时零修改、零窗口写入、零 Dirty Mark，并恢复光标与布局闸门。
- [ ] EngineHost scripted 测试覆盖 Handle 入口、目标解析、内容交换、profile/geometry 不变、Focus 跟随、写入次数与 Dirty/Reconcile 反证；presentation policy 使用独立测试。
- [ ] `docs/agents/command-flow.md`、相关 runbook 与覆盖账本在同一实现提交同步；删除或改名旧测试时记录可执行替代 evidence。

## Comments

- 本 ticket 只交付同 Space 的最小可用 Slot Drag；目标全览反馈、生命周期中断与旧 Drop Zone 清理分别在 02/03 完成。
