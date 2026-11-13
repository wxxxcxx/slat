# 窗口事件漏报由手动 Reconcile 兜底，不做自动轮询

> Status: partially superseded by ADR-0011. The “no automatic polling” decision is replaced by the
> one-second Session Window Set observer; Manual Reconcile remains the explicit full recovery path.

07 曾把每 0.3 秒一次的定时器当成漏报兜底，但 `Layout Scheduler` 只在 `Dirty Mark` 已设置时执行 `Reconcile / Sync Tick`；事件漏报不会设置标记，因此定时器不会自行恢复。自动兜底只能重新引入周期性全量窗口读取与跨进程几何查询，这正是事件驱动要删掉的空转成本。

决定接受系统事件为 best effort：漏报后不做自动恢复，由用户通过 `spool reconcile` 或默认 `⌥⌘R` 请求一趟完整 `Manual Reconcile`。它保留现有 `Container Tree`，遵守 `Gate`，并取代面向用户的 `retile`；启动与重新启用仍在内部调用 `retileAll()`。

## 考虑过的方案

- **定时器定期无条件执行完整对账**：被否决。它恢复持续的窗口枚举、Accessibility 探针与空闲开销，只为了避免一个尚未证实常见的漏报。
- **让 `spool retile` 兼任手动对账**：被否决。`Retile` 重建 `Container Tree`，`Reconcile / Sync Tick` 保留树和布局形状；同一个命令承载两种语义会让用户无法预测窗口排列是否会被打散。
- **自动低频对账与手动命令并存**：被否决。当前没有证据证明需要自动恢复；保留两条恢复路径会增加何时执行、如何测试与如何解释日志的分支。

## 后果

- 事件漏报可以持续到用户显式执行 `spool reconcile`；文档和诊断不得再承诺“漏报只会延迟 0.3 秒”。
- 面向用户的 `retile` CLI、RPC 与 `KeyBinding` action 删除；内部 `retileAll()` 仍服务于启动和重新启用。
- `Manual Reconcile` 遇到关闭的 `Gate` 时必须保留 `Dirty Mark`；平铺暂停时返回 `disabled`，不执行。
