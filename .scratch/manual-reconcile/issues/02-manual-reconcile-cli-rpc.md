# 02: 打通 Manual Reconcile 的 CLI/RPC 闭环

Status: resolved

**需要构建：** 用户可以执行 `spool reconcile`，通过 RPC 请求一趟完整的 `Reconcile / Sync Tick`，并得到 `ran`、`queued` 或 `disabled`。请求遵守 `Gate` 与暂停状态，保留现有 `Container Tree`、槽位和比例；暂时保留既有 `retile` 入口，供后续迁移与收缩。

**阻塞于：** 无（可立即开始）


- [x] `TilingCoordinator` 提供同步的 Manual Reconcile 请求面，返回 `ran`、`queued` 或 `disabled`；闸门判断只由 `Layout Scheduler` 决定。
- [x] `ran` 表示两扇 `Gate` 全开，并且在返回前已执行一趟与定时对账相同的完整 `Reconcile / Sync Tick`；即使当前没有 `Dirty Mark` 也必须执行一次。
- [x] `queued` 表示至少一扇 `Gate` 关闭，没有执行或写入；请求保留幂等的 `Dirty Mark`，闸门打开后的下一趟定时检查只执行一次。
- [x] `disabled` 表示平铺已暂停，没有读写，也不新增 `Dirty Mark`；重新启用仍按既有 `retileAll()` 路径建立初始树。
- [x] Manual Reconcile 修正成员、焦点和几何，但不按窗口栈重建树；已有根节点、叶节点身份、槽位、嵌套形状和比例保持不变。
- [x] 对账执行期间到达的新窗口事实不会被吞掉，执行结束后仍留下下一趟待处理请求。
- [x] 浮动几何结算或拖动导致闸门关闭时，服务端允许请求进入调度判断并返回成功的 `queued`，而不是 `busy` 或通用失败。
- [x] RPC 新增 `reconcile`；CLI 新增 `spool reconcile`，将三种状态视为成功并正确显示，只把传输失败、unknown method 或协议损坏视为失败。
- [x] 协调器层测试覆盖立即执行、树与比例保持、两扇闸门分别及同时关闭、重复排队合并、暂停、无脏标记仍执行、执行期间新事实、以及同事实不重复刷新。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。


## Answer

已打通 Manual Reconcile 的协调器、RPC 与 CLI 闭环：

- `LayoutScheduler.requestReconcile(isTilingEnabled:)` 现在唯一判定 `ran` / `queued` / `disabled`。两扇 `Gate` 全开时先清 `Dirty Mark` 再同步执行，因此无脏标记也会跑一趟，且执行期间到达的新事实会重新置脏；任一闸门关闭时只保留幂等脏标记；暂停时返回 `disabled` 且不新增欠账。
- `TilingCoordinator.requestReconcile()` 直接走现有 `syncWindows()` / `SyncTick`，完成成员对账、浮动焦点修复、布局应用与焦点复查，不调用 `retileAll()`。协调器测试用固定节点身份、嵌套形状和 `[0.3, 0.7]` / `[0.4, 0.6]` 比例证明树未被重建。
- 新增 RPC `reconcile`，成功载荷为 `status = ran | queued | disabled`。服务端浮动几何结算预检查明确放行 `reconcile`，让它走到调度器并成功返回 `queued`，不再误报 `busy` 或通用失败。
- 新增 `spool reconcile`：三种状态都以成功退出码显示；传输失败、unknown method、缺失或非法状态退出 1。
- 按 02 号票范围暂时保留既有 `retile` RPC/CLI；热键、Lua 默认配置与菜单留给 03/04，没有提前修改。

验证：`swift test` 通过，`405 tests / 44 suites / 0 failures`（开工基线为 `394 tests / 43 suites / 0 failures`）。新增协调器测试覆盖立即执行、树与比例保持、两扇闸门分别及同时关闭、重复排队合并、暂停、无脏标记仍执行、执行期间新事实保留，以及既有事实不重复刷新。

## Comments

### 评审修复

规范轴 HARD 1 与判断 5、规格轴缺失测试 2：

- `syncWindows()` 遇到待处理的 Space 切换时不再提前返回。它在同一趟里先 adopt Space，再完成
  `reconcileMembership()` 与 `SyncTick`；返回 `ran` 时成员对账和布局都已实际完成，也不会因为
  `handleSpaceChanged()` 额外留下下一拍欠账。直接调用 `handleSpaceChanged()` 的旧两阶段入口保持不变。
- `LayoutScheduler` 的 Manual 与定时路径共用私有 `executeFlush()`，两处不再复制“清标记 → flush”形状。
- `SpoolIPC` 新增可复用的 `RPCResponse.reconcileResult` 分类 seam；CLI 通过它读取 `ran` / `queued` /
  `disabled` 及对应退出码。新增三条测试分别锁定三态均为成功退出码 0。

## Comments

### 2026-11-19 语义更新

`Unconfirmed Give-Up` 与对应的 retry streak 已移除。Manual Reconcile 不再需要清空未确认连击；普通 settled reconcile 会在每一次后续 pass 重新尝试未确认的同一 effect。上面的历史验收记录保留，但不再描述当前实现。

### 真机回归：Manual Reconcile 必须突破 Unconfirmed Give-Up

现场窗口被外力移动后，连续两趟定时对账对同一个 effect 未确认，进入 `Unconfirmed Give-Up`；随后执行
`spool reconcile` 返回 `ran`，但布局循环直接跳过该窗口，frame 不变。根因是手动请求沿用了自动路径的
停手连击，没有给用户显式恢复留下重新尝试的机会。

修复：`LayoutScheduler` 在暂停与 Gate 检查确认请求会立即执行后，先调用一次
`prepareForManualRun`；协调器用它在 `ManagedWindows` 中清空未确认连击，但保留
`lastAppliedEffects`。因此已回到位的窗口仍会跳过，未回到位的窗口会重写一次。`queued` 与
`disabled` 不会提前重置。新增协调器层回归测试复现“两次定时未确认后手动请求仍不写”，修复后转为
手动请求恰好补一次 place 并回到目标 frame。

### 2026-11-24 状态扩展：`retrying`

RM-RECON-001 发现成员读取在 750ms 快照等待之后仍可能 `AX window snapshot was invalidated`，
旧实现只记 `reconcile read failed` 就返回 `ran`。手动请求现在会在同一请求内有界重读；仍不可读时
返回第四个有效状态 `retrying`（退出码 0），并由 `ReconcileFactsUnreadable` 脏标记让下一趟 engine
loop 重试。`ran` / `queued` / `disabled` 的语义与退出码不变。实现与回归测试见
`.scratch/layout-core/issues/02-manual-reconcile-retries-unreadable-membership.md`。
