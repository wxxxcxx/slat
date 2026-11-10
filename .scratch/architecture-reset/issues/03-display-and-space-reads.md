# 03 — 显示器与 Space 只读层，收敛"哪块屏"

Status: resolved
Blocked by: 02

## 目标

消除两处互相矛盾的"哪块屏"判断。新增显示器领域模型与 Space 只读读数。切换 Space 只定型接口，不实现。

## 背景

引擎里有两处对屏幕的判断，用的是不同的屏：可用区域读"当前主屏"，点击命中翻转 Y 坐标时读"屏列表第一块"。多屏下二者可以不同，此时点击落到的容器是错的。

系统能力里没有显示器概念。显示器标识类型与 id↔UUID 的桥接已存在，但只是内部的，没有任何接口能列出屏幕、某屏有哪些 Space、某屏当前在哪个 Space。而术语表已经登记了显示器模型（标识、矩形、其 Space 列表、当前 Space），说明领域模型认这件事、代码里没有。

上游参考实现（已归档的 Rust 版本）里有完整做法可照抄：按显示器标识读该屏的 Space 列表与当前 Space、读菜单栏高度、列活动显示器。其中一条实测细节值得保留：主屏的标识字符串有时就是字面量 `"Main"`，不是 UUID。

## 范围

新增显示器领域模型：标识、矩形、可用区域、菜单栏高度、其 Space 列表、当前 Space、是否为活动屏。

读数 port 实现这些查询，签名在上一阶段已经定型。

引擎侧的可用区域查询从"静态枚举读当前主屏"改为"经读数 port 按目标显示器查询"。十三处调用点改为显式取目标显示器。

点击命中的坐标翻转使用与布局**同一个**显示器。

**接口定型但实现留空**：切换 Space。语义是"目标是 Space → 需要该屏 Space 顺序 → 需要该屏当前 Space → 算出索引差"，这四个事实全部属读数层。实现返回明确的"不支持"，不静默失败。

## 测试

假读数返回两块不同尺寸的假屏（例如 1920×1080 与 2560×1440），各自带 Space 列表与当前 Space。

断言：

1. 目标显示器是第一块时，布局按第一块的可用区域计算。
2. 目标显示器是第二块时，布局按第二块的可用区域计算，且窗口矩形不落在第一块的地盘上。
3. 点击命中与布局使用同一显示器：在两块假屏下点击第二个屏上的容器，命中结果与布局矩形一致。
4. 切换 Space 返回明确的"不支持"，不抛异常、不静默。

## 验收

- 引擎里不再有任何地方直接读屏列表或当前主屏。
- 十三处可用区域调用点全部改为经读数 port 并显式传目标显示器。
- 全部测试通过，测试数量不减少。

## 不在范围

- 切换 Space 的实现（事件注入，只能在真机验证）。
- 跨屏迁移。
- 窗口迁移到另一 Space。

## Answer

已完成，三个提交：

- `3b365d6` 读数层：`DisplayInfo` 生产实现、`SkyLightBridge.managedDisplaySpaces`、`pointerLocation()`、`SpaceSwitchOutcome`、`DesktopReading` 的 Space 方法、测试假实现。
- `f67fb1d` 引擎侧收敛：新增 `ScreenGeometry`、`ClickHitTest`，十三处可用区域调用点改走读数 port 并显式传目标显示器，覆盖层不再各自读屏列表（`ScreenBounds` 的读者清零，源文件已在读数层提交删除）。
- `c0129d6` 测试：`DisplaySpaceTests` 用两块尺寸不同的假屏驱动真实布局与点击路径；`WindowPortsLayoutTests` 跟随签名。

**做了什么**：
- 显示器领域模型 `DisplayInfo` 补齐标识、完整矩形、可用区域、菜单栏高度、Space 列表、当前 Space、名称、活动标记。生产实现里 `NSScreen` 只出现一次，把 AppKit 全局坐标一次翻成引擎坐标。
- 读数 port 新增 `displays()` / `spaces(on:)` / `currentSpace(on:)` / `menuBarHeight(on:)` / `pointerLocation()` / `switchSpace(to:on:)`。Space 顺序与当前 Space 来自 `SLSCopyManagedDisplaySpaces`，符号缺失时返回空列表而不是让整个读数失败；主屏标识可能是字面量 `"Main"`，先按 UUID 桥接匹配，主屏再退回按 `"Main"` 配对，但 `DisplayID` 保留系统报告的字符串。
- `ScreenGeometry` 是引擎"在哪块屏上工作"的唯一答案，布局、树插入/重排、安全恢复、焦点气泡、拖拽交换、分割把手全部从这里取同一块屏。
- `ClickHitTest` 让点击命中与布局共用同一个 `ScreenGeometry`：指针先必须落在布局那块屏上，再匹配叶容器。
- 切换 Space 定型但返回明确的 `.unsupported`，不抛异常、不静默。

**测试**：`swift test` 316 条、26 套件、0.238 秒全绿。测试声明计数 426 → 431（新增 5 条，无删减；`.git/hooks/pre-commit` 未拦截）。

**验收**：
- `grep -rn "NSScreen\|ScreenBounds" Sources/SpoolCore` 只命中 `TilingCoordinator.currentScreenBounds` 一行（那个对外计算属性的名字，值来自 `ScreenGeometry`）；`NSScreen` 零命中，只留在 `Sources/SpoolKit/OS/SystemDesktop.swift`。
- 十三处可用区域调用点全部改为经 `desktop.displays()`（`ScreenGeometry.target` / `geometry.visibleFrame`）：`LayoutApplier`、`WindowModel` 五处、`SafetyRestorer` 两处、`FocusBackdrop`、`FocusController`、`DragToSwap` 两处、`SplitHandles`、`TilingCoordinator`。

**偏差**：
1. **目标显示器的选择规则是"`displays()` 里 `isActive` 的那块，找不到退回第一块"**，不是"主屏"。ticket 只说"按目标显示器查询"，没说目标怎么选。选活动屏的理由是这正好与点击命中的落点一致（用户点的容器在活动屏上），而不是与 `NSScreen.main` 一致——`main` 是"有键盘焦点的窗口所在屏"，在多屏下会与用户正在看的那块不同。读数层则把"主屏"单独表达为"矩形原点为 (0, 0) 的那块"。
2. **`appKitFlipHeight` 取主屏底边，不取目标屏高度**。AppKit 的全局 Y 以主屏左下角为原点，用目标屏自己的高度翻转会让上下排列的多屏落点整体偏移。这条已有测试钉死（`appKitFlipHeight == 1080` 而非 1440）。
3. 读数层回落：`displays()` 为空时用 `ScreenGeometry.fallbackDisplay`（1920×1080），与旧 `ScreenBounds` 的保底一致，避免无读数时布局拿到零矩形。

**遗留**：
- `SplitHandleOverlay` 的拖拽增量从全局 `NSEvent.mouseLocation` 改为 `event.locationInWindow`。两者对**增量**等价（取差值，绝对原点抵消），且这消掉了 `SpoolCore` 最后一处全局坐标读取；轴向归一化、向左/向上拖拽的取整方向不变。仍未做真机验证，属于"只能在真机验证"那类改动，建议下次真机回归时顺带确认。
- `TilingCoordinator.currentScreenBounds` 保留为对外计算属性（值来自 `ScreenGeometry`），因为它是公开接口；它不再是"另一处屏幕判断"，只是一个读取同一答案的别名。若后续确认无外部调用方，可在 09 改名阶段一并删掉。
- 切换 Space 的实现、跨屏迁移、窗口迁移到另一 Space 仍按 ticket 的"不在范围"留给后续。
