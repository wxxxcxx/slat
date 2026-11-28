# 04: 失败路径与失败可见

**需要构建：** 跟随机制在各失败面下行为确定且可见：落地写入被拒 / 未确认时替身保留于预览 rect 不撤离（ADR-0021：写入未确认前替身是唯一覆盖），后续 reconcile 或 Manual Reconcile 收敛；替身 Space 意外错位走既有销毁重建兜底；所有失败路径记诊断（失败不静默、不报成成功）。用户视角：即使某窗口拒绝 resize，桌面也不会出现裸露或错位，且诊断里能查到原因。

Blocked by: 02（拖拽跟随最小闭环）

Requires: none

Status: ready-for-human（待 spec 开放问题裁决后转 ready-for-agent）

Type: task

## 验收标准（写死）

- [ ] 落地写入被拒 / 未确认的窗口：替身保留于预览 rect，确定性测试断言无撤离调用、有诊断记录。
- [ ] 失败窗口由后续 reconcile 收敛：确定性测试断言收敟能力存在（不影响既有 reconcile 语义）。
- [ ] 手势中替身 Space 错位（异常路径）：走既有销毁重建路径，本特性不新增第二套机制。
- [ ] 所有失败路径产生诊断（engine / standin-space category），无静默 return（工程规则 5）。
- [ ] 真机项（登记 `待人工验收`，不在本票执行）：落地失败时桌面无裸露、替身停留在预览位置——见 05。

## Answer

（实现后填写）

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md` 失败路径节与 ADR-0040 后果节。
