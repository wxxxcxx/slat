# 01: 预览遍历与交互式落地共享同一几何计算

**需要构建：** 一个准备性重构（显式 preparatory，紧随用户可见切片）：把交互式落地（MouseUp 一次三态判断 + 逐叶 frame 计算）的几何计算抽成可复用的「预览遍历」——同一棵树、同一份缓存约束（`LayoutMemory` 的 WindowLimits / live frame 缓存），产出逐窗口 LayoutEffect 列表，写入目标可参数化为真实窗口写入或呈现 sink（替身）。本票不改变任何用户可见行为。

Blocked by: none

Requires: none

Status: ready-for-human（待 spec 开放问题裁决后转 ready-for-agent）

Type: task

## 验收标准（写死）

- [ ] 交互式落地的外部行为不变：现有 recording-writer 测试与 daemon fake 测试全绿，零行为 diff。
- [ ] 新增确定性测试：对同一输入（树、比例、缓存约束），预览遍历产出的逐窗口 frame 与随后一次交互式落地写出的 frame 完全一致（这是「无二次跳动」的确定性表达）。
- [ ] 预览遍历不做任何真实窗口写入、不做 AX 读、不等待 readback（ADR-0014 §4 的既有约束原样适用于预览路径）。
- [ ] 真机项：无（本票纯确定性）。

## Answer

（实现后填写）

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md` 实现决策「新 seam 唯一」与 ADR-0040。
