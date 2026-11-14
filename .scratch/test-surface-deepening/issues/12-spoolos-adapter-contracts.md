# 12: 收拢 `SpoolOS` 模型与 adapter 契约

**需要构建：** Display、Space、Window 的值契约、窗口过滤、尺寸优先级、无 Accessibility fallback 和 daemon 事件入口形成一组明确的系统 adapter 边界行为。测试不再重复 facade，也不自测测试假实现。

**阻塞于：** 01（替换测试计数硬门）

Status: resolved

- [x] Display/Space 标识、未知值、Codable 和转换边界保持覆盖。
- [x] 窗口过滤 presets、own-process 排除和尺寸 floor 按同一契约组织。
- [x] CG 与 AX 尺寸优先级、无 Accessibility fallback 和非标准窗口边界保持覆盖。
- [x] daemon 的 accessory 入口、事件注册和停止清理可独立验证。
- [x] 几何值测试移到其真实所属的值契约面，删除纯 facade 重复和假实现自测。
- [x] `swift test` 全绿，迁移账本中对应条目完成。


## Answer

TDD 先补了 daemon 事件源生命周期契约：重复调用 `start()` 原先会重复注册 4 个 mouse monitor；测试先红，生产实现加 `isStarted` 守卫后转绿。随后把系统能力层测试收拢为四个接口面：

- `System/SpoolOSModelContractTests`：Display/Space/Window 值契约、`DisplayInfo` Codable、`WindowLimits`、AX 错误映射与 Capture 明确失败。
- `System/WindowFilterContractTests`：preset、on-screen/own-process、AX fallback、CG/AX 尺寸优先级和组合过滤。
- `System/EventEntryTests`：accessory 启动顺序、全局/本地事件接线、重复启动与 stop 清理。
- `Settings/GeometryValueContractTests`：几何值及其 CoreGraphics bridge 归回 `SpoolSettings` 契约面。

删除了只调用 facade、真实桌面枚举无稳定断言、`ManagedWindows` 分类重复以及 `SpaceID` 类型隔离的自测。迁移账本已同步记录替代测试与删除理由。提交前完整 `swift test` 全绿；并入 integration 后最终 `swift test` 为 432 tests / 48 suites，`@Test` 声明数为 432。

**合并提交：** `57d40d0f0c8b3a253ed91d6c771ac1363394a2b2`。

### Review correction

评审确认 ticket 12 的原始描述把“重复调用 `start()` 不重复注册”误当成了规格要求。该 `isStarted` 守卫及其生产状态已撤销，重复启动测试也已删除；`SystemEventSources` 重新只保证既有生命周期：`start()` 注册全局/本地 mouse monitor，`stop()` 移除全部 monitor。迁移账本第 01 行随之恢复为 3 条终态声明。
