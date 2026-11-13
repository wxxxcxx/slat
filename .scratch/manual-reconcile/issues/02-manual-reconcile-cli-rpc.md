# 02: 打通 Manual Reconcile 的 CLI/RPC 闭环

**需要构建：** 用户可以执行 `spool reconcile`，通过 RPC 请求一趟完整的 `Reconcile / Sync Tick`，并得到 `ran`、`queued` 或 `disabled`。请求遵守 `Gate` 与暂停状态，保留现有 `Container Tree`、槽位和比例；暂时保留既有 `retile` 入口，供后续迁移与收缩。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

- [ ] `TilingCoordinator` 提供同步的 Manual Reconcile 请求面，返回 `ran`、`queued` 或 `disabled`；闸门判断只由 `Layout Scheduler` 决定。
- [ ] `ran` 表示两扇 `Gate` 全开，并且在返回前已执行一趟与定时对账相同的完整 `Reconcile / Sync Tick`；即使当前没有 `Dirty Mark` 也必须执行一次。
- [ ] `queued` 表示至少一扇 `Gate` 关闭，没有执行或写入；请求保留幂等的 `Dirty Mark`，闸门打开后的下一趟定时检查只执行一次。
- [ ] `disabled` 表示平铺已暂停，没有读写，也不新增 `Dirty Mark`；重新启用仍按既有 `retileAll()` 路径建立初始树。
- [ ] Manual Reconcile 修正成员、焦点和几何，但不按窗口栈重建树；已有根节点、叶节点身份、槽位、嵌套形状和比例保持不变。
- [ ] 对账执行期间到达的新窗口事实不会被吞掉，执行结束后仍留下下一趟待处理请求。
- [ ] 浮动几何结算或拖动导致闸门关闭时，服务端允许请求进入调度判断并返回成功的 `queued`，而不是 `busy` 或通用失败。
- [ ] RPC 新增 `reconcile`；CLI 新增 `spool reconcile`，将三种状态视为成功并正确显示，只把传输失败、unknown method 或协议损坏视为失败。
- [ ] 协调器层测试覆盖立即执行、树与比例保持、两扇闸门分别及同时关闭、重复排队合并、暂停、无脏标记仍执行、执行期间新事实、以及同事实不重复刷新。
- [ ] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。
