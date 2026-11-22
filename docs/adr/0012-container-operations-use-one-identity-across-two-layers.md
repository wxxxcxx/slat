# Container 操作使用统一身份，但平铺与浮动仍分属两层

> Status: Accepted. 跨显示器迁移结论由 ADR-0019 部分取代（2026-11-22）。

跨 Space/显示器移动、子树交换和浮动窗口迁移需要一个统一的可操作对象。若继续用 WindowID 表达所有命令，split 子树无法整体移动；若把 Floating Container 塞回 Container Tree，又会重新引入 ADR-0004 已否决的“树里存在不参与布局节点”问题。

决定把 `Container` 定义为 `Tiling Container | Floating Container`。Tiling Container 是 Container Tree 的 Leaf/Split 节点，操作时携带整棵子树；Floating Container 是 Floating Layer 中恰好包含一个窗口的容器，不是树节点，也不是额外 AppKit 窗口。两者共享 session-scoped `ContainerID` 与移动/焦点命令，但只有 Tiling Container 能参与 swap。

## 考虑过的方案

- **继续以 WindowID 为操作单位**：否决。它会丢失 split 子树边界，移动后只能重建成窗口集合。
- **把浮动窗口包装成树节点**：否决。布局过程必须重新学习跳过浮动节点，并破坏 ADR-0004 的免费不变量。
- **Floating↔Floating 或 Tiling↔Floating swap**：否决。前者没有槽位；后者无法把任意多窗口子树放进单窗口浮动容器，除非隐式改变 Window Class。

## 后果

- CLI/RPC 的 `tree` 需要同时暴露两类 ContainerID。
- Tiling Container 跨 Space 迁移后 ContainerID 不变，因此 ID 不能只由当前树的局部序号表达。
- Focused Container 可能是一个 split；后续命令必须显式处理子树，而不是再次下沉到窗口。
