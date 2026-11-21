# 05: Manual Reconcile 与暂停生命周期采用全局语义

Status: resolved

**需要构建：** 用户执行 `spool reconcile` 或 `⌥⌘R` 时，Spool 对所有 Known Space 完成成员对账、对所有 Visible Space 完成完整对账，并保留现有 `ran / queued / disabled` 契约。暂停平铺时停止轮询，恢复时先走既有内部建树路径再重启观察。

**阻塞于：** 04 — 多显示器 Visible Space 布局


- [x] Manual Reconcile 对所有 Known Space 执行成员对账，对所有 Visible Space 执行完整 Sync Tick 和真实窗口写入。
- [x] `ran` 仍表示 Gate 全开且完整对账已在返回前执行；`queued` 表示 Gate 关闭且幂等 Dirty Mark 已保留；`disabled` 表示暂停且没有读写或新欠账。
- [x] 闸门、暂停和重复请求合并的唯一判据仍由 Layout Scheduler 决定，协调器不复制判定。
- [x] 暂停平铺时停止 Session Window Set 观察器，不产生新 Dirty Mark；恢复时先调用既有 `retileAll()` 建树，再启动观察器。
- [x] 观察器、AX 事件、Space 切换和 Manual Reconcile 共用同一个幂等 Dirty Mark；执行期间到达的事实不会被当前对账吞掉。
- [x] 不可见 Space 的 Manual 对账只更新内存树，不写真实窗口；可见 Space 的 Manual 对账修正几何、成员和焦点。
- [x] 测试覆盖 Manual Reconcile 的全局成员与可见完整对账、三种返回状态、暂停/恢复、执行期间新事实保留和重复请求合并。
- [x] 更新术语表和用户文档，明确 Global Membership Reconcile 与 Visible Full Reconcile 的区别。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不得下降，且不使用 `--no-verify`。

## Answer

已实现并合入集成分支：合并提交 `d55e8db`（实现提交 `1102bb4`）。

- Manual Reconcile 对全部 Known Space 做内存成员对账，对全部 Visible Space 完成完整 Sync Tick、布局和真实写入；不可见 Space 零真实写入。
- `ran` / `queued` / `disabled` 仍由 `LayoutScheduler` 唯一判定，Gate、暂停判据和重复请求合并语义未复制到 coordinator。
- 暂停平铺会停止 Session Window Set observer，不再产生新的轮询 Dirty Mark；恢复时先执行既有 `retileAll()`，再重启 observer。daemon 已停止时切换平铺状态不会重启 observer。
- observer、AX、Space 切换与 Manual 继续共用幂等 Dirty Mark；执行期间到达的新事实会被保留到下一趟。
- GLOSSARY 与 README 已明确 Global Membership Reconcile 和 Visible Full Reconcile 的区别。
- 验证：`swift test` → 481 tests / 52 suites / 0 failures；测试声明数 600 → 602。
