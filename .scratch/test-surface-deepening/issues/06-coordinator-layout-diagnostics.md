# 06: 建立协调器布局场景与诊断路径

**需要构建：** 注入桌面世界和窗口集合后，一趟协调器布局产生可观察的写入、跳过与收敛结果；拒绝写入、不可读 frame、窗口消失和 Space 切换报告明确诊断。该 ticket 同时建立后续协调器场景共用的测试形状。

**阻塞于：** 01（替换测试计数硬门）

**状态：** resolved

- [x] 窗口适配容器、外部移动后拉回、拒绝写入和未变化跳过形成端到端场景。
- [x] 系统持续 clamp、frame 不可读和固定尺寸窗口的收敛结果有明确断言。
- [x] 多个候选窗口的层序选择仍由协调器可观察结果验证。
- [x] 诊断级别和私有字段保护按写入、消失、跳过场景覆盖。
- [x] 删除假实现自测和运行时架构结构断言，并在迁移账本中记录理由。
- [x] `swift test` 全绿，后续协调器 ticket 可以直接复用该场景形状。

## Answer

建立 `Tests/SpoolOSTests/Coordinator/CoordinatorLayoutTests.swift`，以一个模块级 suite 承载四个场景组：

- `Placement and convergence`：经 `TilingCoordinator.applyLayout()` 驱动注入的 `FakeDesktop`、`FakeWindowWriter` 与 `FakeDiagnostics`，覆盖落位、外力移动拉回、容差内 clamp、持续 clamp / frame 不可读停手、固定尺寸居中。
- `Skipped work`：覆盖普通窗口未变化、debug 关闭短路、应用自行改尺寸后拉回，以及 parked 窗口只比较停车原点。
- `Diagnostics`：覆盖写入拒绝的 `error`、公开原因与私有标题、树中已关闭窗口的 `fault`、Space 切换的 `notice`。
- `Layer selection`：保留非树顶层跳过、非成员过滤、多个树成员按层序选择三条用户可见结果；删除直接扫描源码的架构断言与 `FakeDesktop` 自测。

`Tests/SpoolOSTests/TestSupport/CoordinatorScenario.swift` 提供共享的假桌面世界、显示器、树、事件源与协调器装配；后续 Space、Manual Reconcile、Gesture ticket 可直接驱动同一形状，无需复制接线。

迁移账本：`DiagnosticsTests` 8、`LayoutConvergenceTests` 5、`LayoutSkipTests` 21、`WindowPortsLayoutTests` 4、`WindowLayerOrderTests` 6，共 44 条声明，替换为本 suite 的 15 条声明。删除的 effect 字段/记录存储细节由协调器可观察布局、收敛与 parked 场景覆盖；无可保留的 Fake 自测和运行时源码扫描断言已按账本删除。

验证：

- 开工前首次 `swift test` 运行时出现 1 条未捕获名称的偶发 issue；立即重跑为 **481 tests / 52 suites passed**。未据此删除或改写测试。
- TDD 红灯：新场景引用尚不存在的 `CoordinatorScenario`，测试 target 编译失败。
- 新场景 suite：**15 tests / 5 suites passed**。
- 合并 ticket 13 后的集成分支：`swift test` — **429 tests / 51 suites passed**。
- 本 ticket 相关五行目标声明数从 28 调整为 15；并入 ticket 12/13 后账本总目标为 275。
- 合并后的集成分支：`swift test` — **403 tests / 48 suites passed**。

**合并提交：** `e679f86f9bf8b06c4fbb51fc251cfad20844e180`。
