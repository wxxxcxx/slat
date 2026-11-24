# 阶段 1 Ticket 交付摘要

> 规格：`spec.md`；研究依据：`research.md`；本文件与 spec/tickets 属于同一个提交。
> 所有实现票都以 `.scratch/backdrop-states/issues/02–04` 合入集成分支为外部前置（EXT）。

## 依赖图

```
EXT = backdrop-states 02–04 合入集成分支

EXT ── 01 ── 02 ─┬─ 03 ─┐
                 └─ 04 ─┴─ 05 ── 06
                     ↑
                另需 Q1/Q2
```

## 票清单

| # | 状态 | 阻塞于 | 一句话 |
| --- | --- | --- | --- |
| 01 | ready-for-agent | EXT（可并行开发，合入在其后） | 在 `spool-platform` 内建立私有输入形状的能力探测与安全封装，并提供窗口局部坐标与矩形并集的纯函数。 |
| 02 | ready-for-agent | 01、EXT | 每个 Space 一个 Floating 全屏 overlay，先把 Slot Drag Handle 迁进去，用 input shape 做到把手可点、其余穿透。 |
| 03 | ready-for-agent | 02、EXT | 把所有 Split Handle 迁入 overlay，input shape 扩展为全部可交互把手的并集，布局变化只增删 layer。 |
| 04 | needs-info | 02、EXT、Q1/Q2 | 把拖动源/目标轮廓与最大化边框作为纯绘制 layer 迁入 overlay，且永不进入 input shape。 |
| 05 | ready-for-agent | 03、04、EXT | 锁定 overlay 的常驻生命周期、Space 切换/暂停/显示变化后的形状重算，以及诊断与 probe 契约。 |
| 06 | ready-for-human | 05、EXT | 在真机登记并执行 `RM-INPUT-003` / `RM-VISUAL-006`，验证 Space 切换、Mission Control、Stage Manager、原生全屏、多显示器与显存。 |

## 需要 owner 确认的开放问题

1. **Q1 拖动轮廓层归属**：本任务要求拖动源/目标轮廓在 T 层（Floating）；ADR-0029 把它们画在 B 层（BelowNormal）。阶段 1 是否确认迁到 T 层？若保留 B 层，04 票只迁移最大化边框。
2. **Q2 Floating 面如何进入 T 层**：推荐 (a) 组合根同时持有 B 呈现器与 T 呈现器，按 presentation spec 解析的 level 分派，domain/daemon 不变；备选是给 `BackdropSurface` 增加 level 字段，或只迁移把手、最大化继续用独立窗口。
3. **Q3 无把手/暂停时 resident 还是 orderOut**：研究推荐 resident（清空 layer + 空 shape），代价是空 shape 的全屏窗口仍占 surface。
4. **Q4 私有 API 不可用时的产品行为**：fail closed（没有 overlay）还是退回每窗口把手（保留第二套 presenter，启动时一次性选择）。研究推荐 fail closed + 诊断。
5. **Q5 拖动期间 shape 策略**：推荐保持拖动开始时的并集（窗口已持有手势）；置空是否会丢 drag/up 需真机验证，默认不采用。
6. **Q6 常驻全屏 surface 内存预算**：1470×956@2x 约 21 MiB/层/Space，6K 约 78 MiB/层/Space；是否接受？若不接受，T 层只能为可见 Space 保留并在离开时 `orderOut`。
7. **Q7 形状是否随指针位置动态开关**：任务措辞可读成「指针在把手上才启用并集」；研究结论与默认实现是**静态并集**（shape 始终等于当前 Space 的可交互把手并集，指针位置不改变 shape），动态整窗切换会引入竞态。请确认采用静态并集。

## 其他需要知道的点

- **backdrop-states 冲突**：阶段 1 必须排在其 02–04 之后；不得重新引入已退役的 `SlotDragFeedbackWindow`，也不得为同一状态保留两套窗口。
- **已知缺陷**：`InteractionPresentationSpec::default().collection_behavior.ignores_cycle` 当前为 false，与 spec/probe 不符（见 `.scratch/rm-verify-diagnosis-2026-11-24.md`）；02 票已要求在同一提交修正并补 domain 断言。
- **真机登记时机**：`RM-INPUT-003` / `RM-VISUAL-006` 必须在产生证据的 runtime commit 中登记，06 票已写明；本次只拆票，未改 runbook。
- **未做**：没有修改 `crates/`，没有运行全量或护栏；只运行了 `cargo fmt --all` 与 `git diff --check`。
