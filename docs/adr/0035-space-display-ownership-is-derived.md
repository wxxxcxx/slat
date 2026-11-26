# Space 的显示器归属是推导事实，不是第二份状态

> Status: Proposed. 2026-11-26.
> 规格：`.scratch/multi-display/spec.md` §1。相关：ADR-0016（Known Spaces 是 per-Space 状态的唯一 owner）、ADR-0034（快照事实按显示中的 Space 取得，不缓存 window → Space）、ADR-0019（显示器迁移只作用于平铺容器）。

Spool 要支持多显示器，但引擎状态只按 `SpaceId` 组织：`KnownSpaces` 是 `current_space + Map<SpaceId, KnownSpaceState>`，没有 display 键。设计多屏语义时最自然的一步是给 `KnownSpaceState` 加 `DisplayId`，或再加一张 `Map<DisplayId, ...>`，让“这个 Space 属于哪块屏”变成存储事实。本 ADR 决定**不**这么做：显示器归属是读取时推导出来的，规则只有一个——正在显示该 Space 的屏；多块屏都显示时取活动屏；都不显示时取显示器清单里第一块列出它的屏。窗口的显示器归属通过它的 Space 推导；窗口的 Space 归属继续只由 live `spaces_of_window` 与 Known Spaces 成员回答。

判据是热插拔。macOS 会改变 Space 与显示器的对应关系：拔掉一块屏时它的 Space 可能被系统迁到剩余屏，重新接上时也可能以不同顺序回来。把显示器写进 per-Space 状态，等于在每个这样的时刻制造一份需要迁移、可能迁移错的第二状态；而这份状态没有任何独立来源，全部来自同一份 `SLSCopyManagedDisplaySpaces` 清单。当前代码已经在三处各自推导归属（呈现用“活动屏优先”，`dump` 分组用“清单里第一块列出它的屏”，恢复目标用“拥有该 Space 的屏，回退活动屏”），三者在双屏下可能给出不同答案——这正说明规则需要统一，而不是说明需要第三份存储。

## 考虑过的方案

- **给 `KnownSpaceState` 加 `DisplayId`。** 否决。它必须与显示器清单保持同步，而同步点分散在热插拔、Space 增删、显示器重排三处；任何一处漏更新，`dump`、布局和恢复就会各说各话。
- **新增 `Map<DisplayId, Vec<SpaceId>>` 作为 canonical。** 否决。它与系统的 `Spaces[]` 是同一份数据的副本，且同一 Space 可以出现在两块屏的数据里，副本无法表达“谁拥有呈现”。
- **在窗口快照里缓存 `window → display`。** 否决。ADR-0034 已经拒绝缓存 `window → Space`，理由相同：会引入第二份需要来源与代次的可失败事实，且读取方在事实不可读时只能造一个“未知桶”。
- **保持三处各自推导。** 否决。双屏下同一份 `dump` 可能把一个 Space 的窗口挂在 A 屏、却按 B 屏的 `visibleFrame` 计算布局。

## 后果

- 归属规则（是否活动屏优先、如何打破平局）成为一个纯函数的契约，所有读取点共用；新增显示器相关命令时不再需要第四套规则。
- 热插拔与显示器重排不需要迁移引擎状态：Space 换了归属屏，下一趟读取自然得到新答案；Known Space 的窗口链、比例、焦点原样保留。
- 一个 Space 在某块屏上不被接管（例如原生全屏 Space）时，状态仍然属于那个 Space，与它此刻挂在哪块屏无关。
- `dump` 的分组必须改用活动屏优先的规则，否则会与呈现几何不一致；这是本 ADR 带来的唯一可见变化。
- 窗口的**纳管**归属必须来自 live Space 归属，不能沿用平台按 CG bounds 相交的按屏枚举。几何只能用于“Space 归属不可读时”的显示器提示，且必须标明是回退；否则跨屏边界窗口会在两个 Visible Space 之间反复搬。这是推导模型的直接后果：既然窗口没有独立的显示器事实，几何就不能冒充 Space 归属。
- 如果将来出现真正需要持久化的 display→Space 记忆（例如“接回显示器时恢复原 Space”），它必须作为独立的新事实记录来源与代次，而不是塞进 `KnownSpaceState`。
