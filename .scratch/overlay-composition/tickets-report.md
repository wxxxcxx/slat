# 阶段 1 Ticket 交付摘要

> 规格：`spec.md`；研究依据：`research.md`；本文件随最新一次 spec/tickets 修订一起提交。
> 所有实现票都以 `.scratch/backdrop-states/issues/02–04` 合入集成分支为外部前置（EXT）。
> owner 第二轮决定已关闭全部开放问题，见下文「已定决定」。

## 依赖图

```
EXT = backdrop-states 02–04 合入集成分支

EXT ── 01 ── 02 ─┬─ 03 ─┐
                 └─ 04 ─┴─ 05 ── 06
```

## 票清单

| # | 状态 | 阻塞于 | 一句话 |
| --- | --- | --- | --- |
| 01 | ready-for-agent | EXT（可并行开发，合入在其后） | 在 `spool-platform` 内建立私有输入形状的能力探测与安全封装，并提供窗口局部坐标与矩形并集的纯函数。 |
| 02 | ready-for-agent | 01、EXT | 每个 Space 一个 Floating 全屏 overlay，先把 Slot Drag Handle 迁进去，用 input shape 做到把手可点、其余穿透。 |
| 03 | ready-for-agent | 02、EXT | 把所有 Split Handle 迁入 overlay，input shape 扩展为全部可交互把手的并集，布局变化只增删 layer。 |
| 04 | ready-for-agent | 02、EXT | 把拖动源/目标轮廓与最大化边框作为纯绘制 layer 迁入 T 层，且永不进入 input shape。 |
| 05 | ready-for-agent | 03、04、EXT | 锁定 overlay 的常驻生命周期、Space 切换/暂停/显示变化后的形状重算，以及诊断与 probe 契约。 |
| 06 | ready-for-human | 05、EXT | 在真机登记并执行 `RM-INPUT-003` / `RM-VISUAL-006`，验证 Space 切换、Mission Control、Stage Manager、原生全屏、多显示器与显存。 |

## 已定决定（owner 第二轮，2026-11-24）

1. **D1 拖动轮廓迁到 T 层**：`dragSource` / `dragTarget` / `dragTargetActive` 的边框由 T overlay 绘制；B 层只保留 padding 带背景色，不画边框，避免两条轮廓。该分工需同步给 backdrop worker。
2. **D2 Floating 面路由采用组合根分派**：组合根同时持有 B 与 T 呈现器，按 presentation spec 解析出的 level 分派；domain/daemon 调用点不变。
3. **D3 全部常驻并接受内存**：每个 Space 的 T overlay 在切 Space、无把手、暂停时都不 `orderOut`；估算 1470×956@2x 约 21 MiB/层/Space，6K 约 78 MiB/层/Space，K 个已访问 Space 约为 K 倍；实际占用暴露到诊断/日志。
4. **D4 私有 API 不可用时 fail closed**：不加第二套 presenter；能力缺失时没有 T overlay，daemon 不崩，诊断记录 `Unsupported`。
5. **D5 拖动期间保持 shape**：shape 保持拖动开始时的把手并集，不因指针离开把手而缩小或清空。
6. **D6 静态并集**：shape 始终等于当前 Space 的可交互把手并集，指针位置不改变 shape；不做动态整窗开关。

## 其他需要知道的点

- **backdrop-states 分工**：阶段 1 必须排在其 02–04 之后；不得重新引入已退役的 `SlotDragFeedbackWindow`。阶段 1 落地后，B 层的拖动状态只保留背景色，边框由 T 层画；这条需要 backdrop worker 同步调整，避免双轮廓。
- **已知缺陷**：`InteractionPresentationSpec::default().collection_behavior.ignores_cycle` 当前为 false，与 spec/probe 不符（见 `.scratch/rm-verify-diagnosis-2026-11-24.md`）；02 票已要求在同一提交修正并补 domain 断言。
- **真机登记时机**：`RM-INPUT-003` / `RM-VISUAL-006` 必须在产生证据的 runtime commit 中登记，06 票已写明；本次只拆票，未改 runbook。
- **未做**：没有修改 `crates/`，没有运行全量或护栏；只运行了 `cargo fmt --all` 与 `git diff --check`。
