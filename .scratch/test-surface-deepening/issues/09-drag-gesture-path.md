# 09: 收拢拖动与命中路径

**需要构建：** 鼠标事实和修饰键进入协调器后，经容器命中形成不换位、换位、置脏或保持闸门的明确结果。真实窗口拖动与 stand-in 拖动共享同一组行为场景。

**阻塞于：** 06（建立协调器布局场景与诊断路径）

**状态：** resolved

- [x] 光标在容器、padding、自身窗口和无关窗口上时得到正确命中结果。
- [x] 只有正确的修饰键与容器命中组合才触发换位。
- [x] 拖动成功、落空、源窗口消失和事件噪声分别得到正确的置脏与闸门结果。
- [x] 真实窗口与 stand-in 拖动不会提前打开对方的闸门。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

建立 `Tests/SpoolOSTests/Coordinator/CoordinatorDragGestureTests.swift`，以 `Coordinator drag gestures` 为一个模块级 suite，分成三个场景组：

- `Hit testing`：验证容器命中返回叶标识、窗口与矩形；源窗口自身槽位和 padding 不命中；层序中的无关窗口不能作为换位来源。
- `Modifier and drop results`：同一组参数化场景同时驱动真实窗口与 stand-in 拖动，覆盖按下时刻的 `cmd+alt`、缺失或只按一个修饰键、成功换位、落空，以及武装状态不会跨拖动来源泄漏。
- `Gate and dirty state`：覆盖鼠标边缘本身不置脏、真实移动/尺寸事实在闸门关闭期间保留、成功换位在没有窗口事实时仍请求布局、源窗口消失释放闸门、两种拖动来源共享同一闸门且不提前打开，以及应用激活/Space 事件保留各自的置脏理由。

`CoordinatorScenario` 现在提供共享的 `ScenarioWindowObserver`、`ScenarioProxyEventSource`、`scheduler` 与 `geometry`，后续手势场景无需重建协调器接线。原三个浅层 suite 的 20 条声明替换为新 suite 的 13 条声明；落空场景合并进跨真实窗口/stand-in 的参数化修饰键契约，覆盖未丢失。迁移账本中第 04、08、28 行已按实际目标和去向更新。并入最新集成分支后，本 ticket 的 14 条原目标变为 13 条，账本总目标数相应从 270 调整为 269。

验证：

- 开工前 `swift test`：**403 tests / 48 suites passed**。
- TDD 红灯：新场景首次编译缺少 `CoordinatorScenario` 的手势观察端口、代理事件端口、`scheduler` 与 `geometry`。
- 新 suite：**13 tests / 4 suites passed**。
- ticket 提交前完整 `swift test`：**396 tests / 49 suites passed**。
- 合并最新集成 HEAD `a6602f6` 并整合 ticket 08 的 `ScenarioWriter` / 闸门钩子后完整 `swift test`：**321 tests / 49 suites passed**。

- 合并后的集成分支：`swift test` — **272 tests / 47 suites passed**；`Coordinator drag gestures` 定向运行 — **13 tests / 4 suites passed**；`scripts/test-pre-commit.sh` — **4/4 passed**。

**合并提交：** `0bd3bfe7d7fd2420c4ca98f9720123f3a0223500`。
