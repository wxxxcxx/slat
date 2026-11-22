# Native drag to slot replaces the drop zone

> Status: Superseded by ADR-0020. 2026-11-22.

ADR-0020 保留“目标是槽位、内容换槽、几何不变”，但否决本 ADR 以原生窗口拖动作为输入。当前设计改由 Spool 自有的 Slot Drag Handle 发起交互。

## 背景

ADR-0017 落地后，Window Chain 与 Slot Profile 成为平铺布局真值：swap 只交换槽位中的内容，不改变槽位几何。ADR-0015 的旧 drop zone 以“拖到另一个窗口上就交换两个窗口位置”为前提，因此在这个模型下语义已经失效。

## 目标形态

拖动受管窗口时，Spool 按指针位置计算目标槽位；松手后把源内容 insert 到该槽位。源槽位不会留下空洞，而是由后续内容前移填补。整个过程继续改变链中的内容顺序，不改变槽位几何。

## 未定项

- 落点判定的阈值，包括指针进入目标槽位的确认距离与取消拖动后的回退规则。
- 跨屏或跨 Space 拖动时的行为，包括目标槽位如何解析以及是否允许跨 Space 重排。
- 与 floating 的交互，包括拖动 floating 窗口进入链、拖动平铺窗口进入 floating，以及跨越平铺层与浮动层时的目标解析。
- 拖拽期间的视觉反馈，包括目标槽位提示、源槽位占位表现，以及与非拖拽状态下 presentation 的关系。

## 首期范围

首期不实现原生 drag-to-slot。等 CLI 的 `swap` / `insert` 语义稳定后，再基于已稳定的链操作重新设计并实现该交互。
