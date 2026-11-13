# 07: 收拢 Space 生命周期

**需要构建：** 显示器与 Visible Space 变化进入协调器后，形成 Known Space 成员迁移、焦点所有权、窗口事实置脏和 stand-in 清理的完整生命周期结果。

**阻塞于：** 06（建立协调器布局场景与诊断路径）

Status: resolved

- [x] 多显示器上的可见 Space 归属、重复 Space 和显示拓扑变化得到可观察布局结果。
- [x] 窗口在 Known Space 之间迁移、关闭、隐藏或离开时保持正确的树、比例和成员记录。
- [x] 不可见 Space 只更新内存事实，不对真实窗口执行读写。
- [x] Session 窗口集合变化、观察器启动停止和协调器脏标记按同一组场景验证。
- [x] Space 变化清理旧 stand-in，并防止非活跃显示抢占焦点。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

建立 `Tests/SpoolOSTests/Coordinator/CoordinatorSpaceLifecycleTests.swift`，以一个模块级 suite 承载五个场景组：

- `Display targeting`：active display 的布局目标参数化覆盖第一/第二块屏；点击命中与布局共用目标屏；保留 AppKit Y 翻转和 `SystemDesktop.switchSpace` 的明确 unsupported 契约。
- `Visible Space membership`：覆盖多屏 owner、重复 Space 单次写入、新 Visible/Known Space、成员插入与树形保持、不可管理状态、不可见 Space 零 live I/O、拓扑变化、Known Space 恢复、retile 隔离与焦点所有权。
- `Known Space membership`：覆盖双树迁移、分类缓存、源树节点/槽位/比例保持、invisible offscreen 成员、关闭清理和 Space ownership 离开。
- `Observation and dirty marks`：六种窗口事实只置脏、重复事实合并、观察失败留证据并重试；Session 快照差异/失败保留/轮询生命周期/协调器 pause-resume/脏标记合并走同一组场景。
- `Space switch stand-ins`：保留旧 Space 替身先 dismiss、新布局后 present，以及窗口消失后不留下替身。

`CoordinatorScenario` 只扩展了后续场景所需的三个注入点：显式 displays、`WindowObserving` 和 `SessionWindowSetObserving`；其余专用 fake 与装配 helper 均留在本 ticket 的测试文件内。

迁移账本：`DisplaySpaceTests` 5、`GlobalMembershipReconcileTests` 6、`SessionWindowSetObserverTests` 7、`SpaceSwitchStandInTests` 2、`VisibleSpaceReconcileTests` 18、`WindowObservationTests` 4，共 42 条声明，替换为本 suite 的 30 条声明。合并的是同一契约的重复装配与断言；Manual Reconcile 的跨路径断言交由 ticket 08，枚举 case 文本形状删除。

验证：

- 开工前 `swift test`：**403 tests / 48 suites passed**（基线 `5b5e866`）。
- TDD 红灯：新场景引用尚不存在的 `CoordinatorScenario(displays:)`，测试 target 编译失败。
- 新 suite 红绿过程中，unknown Visible Space 场景先暴露出 fake window 未标 Space ownership；修正场景输入后 **30 tests / 6 suites passed**。
- 删除旧文件前新旧同跑：**433 tests / 54 suites passed**。期间新增 cleanup 场景的一条 no-write 重复断言曾与异步 stand-in 准备竞争，已删除该重复断言；不可见 Space 零 I/O 仍由两条独立场景覆盖。

- 合并后的集成分支：`swift test` — **316 tests / 48 suites passed**。

**合并提交：** `dbda864760630afbd14f21a471d9445d21790127`。

### Review correction

将原 1090 行单文件按职责拆为 `CoordinatorDisplayTargetingTests.swift`、`CoordinatorSpaceMembershipTests.swift`（Visible/Known 两个 suite）、`CoordinatorObservationTests.swift` 与 `CoordinatorStandInTests.swift`；共享装配移到 `TestSupport/SpaceLifecycleTestSupport.swift`。测试声明数仍为 30；外层合并 suite 消失后，全仓 suite 数由 45 变为 44。
