# 02: 拖拽跟随最小闭环——替身化、逐 tick 跟随、先写后撤

**需要构建：** 拖动 Split Handle 时，被拖 Split 两棵子树中受影响的叶窗口在 MouseDown 换成替身覆盖（真实窗口不写、保持原 frame），每个合并后指针 tick 替身随预览 frame 平滑移动/缩放（用户可见的实时跟随），MouseUp 按现有交互式落地先写真实窗口、成功后撤离替身，全程无二次跳动、无桌面裸露。Space 离开等取消路径撤离拖拽期替身、真实窗口零写入。手势期间对被覆盖窗口抑制 aspect-drift `ResizeRequest` 的真实窗口停车联动并记诊断，落地后恢复（不做抑制则本票自身不正确：替身逐 tick 变 rect 会触发既有联动中途停车）。

Blocked by: 01（预览遍历与交互式落地共享同一几何计算）

Requires: none（本票验收只含确定性测试；真机验收见 05）

Status: ready-for-human（待 spec 开放问题裁决后转 ready-for-agent；范围默认级联集合，owner 若裁全 Space 替身化则本票范围修订）

Type: task

## 验收标准（写死）

- [ ] 拖拽 tick 序列期间 writer 端口零调用（延续 `.scratch/split-handle-bounds/issues/03` 的既有断言），替身呈现端口每 tick 对每个受影响窗口恰一次 `present`，rect 与预览遍历一致。
- [ ] MouseUp 恰好一次交互式落地（RM-INPUT-002 的「一次落地」探针契约保持），先写后撤：替身撤离发生在落地写入成功之后（ADR-0021 次序）。
- [ ] Space 离开 / 显示器变更 / 应用终止取消手势：替身撤离、writer 零调用、比例预览不回滚（ADR-0022 语义）。
- [ ] 替身呈现失败走毛玻璃 + 徽标兜底且几何仍跟随（ADR-0025），不阻断手势。
- [ ] 手势期间被覆盖窗口的 `ResizeRequest` 停车联动被抑制并有诊断记录；落地后恢复常态。
- [ ] `cargo test -p spool-domain -p spool-daemon -p spool-platform` 及受影响下游全绿；不新增依赖。
- [ ] 真机项（登记 `待人工验收`，不在本票执行）：拖拽全程替身逐 tick 跟随把手、真实窗口 CGWindow frame 全程不变——见 05。

## Answer

（实现后填写）

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md` 交互时序与 ADR-0040。
