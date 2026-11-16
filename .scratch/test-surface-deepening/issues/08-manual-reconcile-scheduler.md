# 08: 收拢 Manual Reconcile 与调度路径

**需要构建：** 一次 Manual Reconcile 请求经过闸门和调度器，形成完整 tick，并返回 `ran`、`queued` 或 `disabled`。重复请求、执行中事件和重试行为都通过协调器可观察结果验证。

**阻塞于：** 06（建立协调器布局场景与诊断路径）

Status: resolved

- [x] 闸门全开时请求在返回前完成一趟对账，并保留树、槽位、嵌套和比例。
- [x] settling 或 dragging 闸门关闭时请求返回 queued，开启后只补跑一次。
- [x] 平铺暂停时请求返回 disabled，不执行读写也不留下债务。
- [x] 执行期间到达的窗口事实在本次结束后留下下一趟工作，不被吞掉。
- [x] 删除“协调器如何委派给内部 tick”的实现结构断言，保留用户可观察的布局和焦点顺序。
- [x] `swift test` 全绿，迁移账本中对应条目完成。


## Answer

把 Manual Reconcile 与调度测试统一收拢到两个可观察面：

- `Coordinator manual reconcile`（9 条声明 / 10 个案例）：经 `CoordinatorScenario` 驱动 `requestReconcile()`，覆盖立即完整 tick、成员插入后同趟布局、树/槽位/嵌套/比例保持、停手后的显式重试、settling 与 dragging 闸门 queued、两个闸门重复请求合并、paused disabled、执行中窗口事实留债，以及请求前事件不重复刷新。
- `LayoutScheduler`（10 条声明）：保留脏标记、闸门组合、queued/disabled、执行中事件、定时器和启停生命周期契约；只合并重复的 gate 组合。
- `Coordinator sync tick`（4 条声明）：改为协调器可观察的布局、布局→焦点顺序、未变化跳过和成员变化同趟布局；删除 runner step-list 与读取 `TilingCoordinator.swift` 的委派结构断言。

`CoordinatorScenario` 增加了真实 observer port 的事实施放进口和“下一次 place 时执行动作”的测试钩子，让执行中事件无需另建一套协调器装配。Manual Reconcile 中隐藏、最小化、不可读 frame 等成员生命周期断言按账本移交给已有的 Visible Space / Global Membership 场景，不在 Manual 路径重复。

迁移账本已更新：`ManualReconcileTests` 16→9，`LayoutSchedulerTests` 12→10，`SyncTickTests` 7→4。

验证：

- 开工前：`swift test` — **403 tests / 48 suites passed**。
- TDD 红灯 1：场景测试先引用尚不存在的 `CoordinatorScenario.whenNextPlace` / `emitWindowFact`，测试 target 编译失败；补测试装配后该场景转绿。
- TDD 红灯 2：`Coordinator sync tick` 的成员变化场景错误地拿插入前矩形比较；修为按新树重新计算期望后转绿。
- 相关 suite：`Coordinator manual reconcile` 9 条声明 / 10 个参数化案例、`LayoutScheduler` 10 条、`Coordinator sync tick` 4 条，全部通过。
- 提交前：`swift test` — **391 tests / 48 suites passed**。
- 合入最新集成分支后：`swift test` — **328 tests / 48 suites passed**。
- 合并提交：`e799c367399fefba6b286c3654581ae7e13b5948`；合并后 `swift test` — **328 tests / 48 suites passed**。
