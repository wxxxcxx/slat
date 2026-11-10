# 05 — 截图迁到 ScreenCaptureKit，缺权限降级为纯图标

Status: resolved
Blocked by: 04

## 目标

把单窗口截图从已被废弃的公开 API 迁到 ScreenCaptureKit。缺屏幕录制权限时不再静默失败，而是降级为纯图标代理并报错。

## 背景

两条实测事实：

1. **当前用的截图 API 已在 macOS 15 封闭。** 头文件标注引入 10.5、弃用 14.0、废止 15.0，消息指向 ScreenCaptureKit。运行时符号仍可解析，把最低支持版本换成 15 后同一行代码编译失败。仓库今天能编译仅因最低版本是 13。
2. **缺屏幕录制权限时该 API 返回空图像。** 对本进程外应用窗口实测返回空；对 Window Server 自身窗口返回图像。当前代码把权限当"可选"，于是快照代理在未授权机器上静默失效——用户看到窗口变小后变成一块空白，代码里不留任何痕迹。

## 范围

- 截图实现改为 ScreenCaptureKit 的单帧取图接口。
- 最低支持版本从 13 提到 14。
- 背压与节流逻辑不变：仍是按容器宽高比反算最佳截图尺寸、按固定周期刷新、拖动时用当前截图直接拉伸。
- 截图 port 在缺权限时返回可区分的错误，而不是空值。
- 四态评估：缺屏幕录制权限时**不再产出模糊截图代理**，直接降级为纯图标代理。这是一条行为变更，不是纯技术迁移。

## 测试

截图假实现可返回预设图像，也可返回"无权限"错误。

断言：

1. 有四态判定为模糊截图代理且假截图成功时，替身呈现出截图内容。
2. 假截图返回"无权限"时，替身呈现为纯图标，且报告一条 error 级事件，事件里带"缺屏幕录制权限"。
3. 权限恢复后，同一窗口重新呈现为模糊截图代理。

## 验收

- 代码里不再有已废止的截图调用。
- 最低支持版本为 14，`Package.swift` 与文档一致。
- 缺权限的路径有测试覆盖，且报告 error 级事件。
- 全部测试通过，测试数量不减少。

## 不在范围

- 连续视频流（只用单帧取图）。
- 截图质量或画质参数调整。
- 屏幕录制权限的申请流程改动（仍用既有权限检查）。

## Answer

已完成，三个提交：`061639a`（Capture port + SystemCapture + 删旧 API + `Package.swift` 提到 14）、`6107cad`
（worker 与引擎接线、缺权限降级）、`5e085bb`（三条断言的测试）。

**接口形状**按 `/Users/W/Workspace/Personal/spool-notes/design/05-capture-decisions.md` 定稿执行：

- `Sources/SpoolKit/OS/Capture.swift`：`CaptureFailure`（`.permissionDenied` / `.unavailable(String)`）
  与 `Capture.capture(windowID:) throws -> WindowScreenshot`。属系统能力层，与 `DesktopReading` /
  `WindowWriting` 同级。**端口用 `throws` 而不是可选返回值**：旧的 `WindowCapture.capture` 把"拍到了"
  与"没有权限"折成同一个 `nil`，引擎无从区分，未授权机器上替身会静默停在空白底板上。
- `Sources/SpoolKit/OS/SystemCapture.swift`：唯一碰 ScreenCaptureKit 的地方。先
  `CGPreflightScreenCaptureAccess()` 判权限，再 `SCShareableContent` 找 `SCWindow`，再
  `SCContentFilter(desktopIndependentWindow:)` + `SCStreamConfiguration`
  （`ignoreShadowsSingleWindow = true` 对应旧的 `boundsIgnoreFraming`、`captureResolution = .best` 对应
  `bestResolution`、`width`/`height` 取窗口 `frame` × `pointPixelScale`），最后
  `SCScreenshotManager.captureImage(contentFilter:configuration:completionHandler:)`，`WindowScreenshot`
  的 `init?(cgImage:)` 编码 PNG。回调折同步用 `DispatchSemaphore` + **2 秒超时**，只在后台队列调用。
- 删除 `Sources/SpoolKit/WindowManager/WindowCapture.swift`（整个文件，含 `CaptureOptions`）与
  `SpoolKit.captureWindow(id:options:)` / `captureWindowPNG(id:options:)` 门面。

**SDK 事实怎么核实的**：直接读本机 SDK 头文件
（`xcrun --show-sdk-path` 下的 `ScreenCaptureKit.framework/Headers/*.h`），只在 14.0 目标上做
`swiftc -typecheck` 探针验证可用性，没有靠记忆：

- `SCScreenshotManager.h`：`captureImageWithFilter:configuration:completionHandler:` 所在接口
  `API_AVAILABLE(macos(14.0))`；`captureImageInRect:` 明确标注 `macos(15.2)`（不可用）；
  `captureScreenshotWithFilter:` 在 26.0（不可用）。
- `SCStream.h`：`ignoreShadowsSingleWindow` 与 `captureResolution` 都是 `macos(14.0)`，
  `SCContentFilter.pointPixelScale` 也是 `macos(14.0)`，所以 `.v14` 上全部可编译。
- **一处与设计稿字面不同**：`SCShareableContent.getShareableContent()` 在 Swift 里不存在（编译器提示
  `'getShareableContentWithCompletionHandler' has been renamed to 'getWithCompletionHandler(_:)'`，
  async 版是 `SCShareableContent.current`）。实现取用 `SCShareableContent.getWithCompletionHandler(_:)`，
  仍是 `macos(12.3)` 的同一个 C 接口，只是 Swift 名字不同。
- `Package.swift` 第 7 行现为 `.macOS(.v14)`；spec.md 记录的三条 availability 标注与实测一致，未改。

**引擎侧**：`OffscreenSnapshotWorker` 经注入的 `Capture` 拍图，三种结果各有去向——成功 →
`onSnapshotReady`（今天的路径）；`.permissionDenied` → 新入口 `onPermissionDenied`，由 `ManagedWindows`
按 `presentedRects` 记下的矩形再呈现一次 `.iconOnly`，并报一条 `error` 级诊断（消息
"缺屏幕录制权限，替身降级为纯图标"，`fields["window"]` 带窗口号）；`.unavailable` → `debug` 级诊断，
这一拍跳过、下一拍再试。`ManagedWindows.init` 多 `capture:` 与 `diagnostics:` 两个注入参数（默认
`SystemCapture()` / `NoopDiagnostics()`），`WindowModel` 与 `TilingCoordinator` 把已有的 `diagnostics`
一路传下去。目标不从 worker 的表里摘掉，所以权限恢复后下一拍成功就会重新呈现 `present(.snapshot(frame))`
——这条不需要额外状态。背压与节流参数一个未改（500ms、0.02 阈值、100ms 首帧、50ms leeway、拖动拉伸）。

**测试**：
- `swift test`：**323 条 / 28 套件，全绿**。
- 测试声明计数（pre-commit hook 的算法）：**435 → 438**（新增 3 条，改 1 条，无删减）。
- 新增 `Tests/SpoolKitTests/ScreenCaptureTests.swift`，三条断言对应 ticket 原文三条：
  1. `a successful capture presents the frame on the blur snapshot proxy`
  2. `a capture without screen recording permission degrades the proxy to icon-only`
  3. `a proxy degraded by a missing permission comes back as a snapshot once it is granted`
- 假截图 `FakeCapture` 放进 `PortTestDoubles.swift`，事件写进 `OrderedEventLog` 新增的
  `case capture(CaptureEvent)`（`Outcome` 为 `.ok` / `.failed(CaptureFailure)`）。三条测试都直接调
  `performSnapshotRefreshPass`（`private` → `internal`）推一拍，**不睡真实定时器**。
- `SpoolKitTests.swift` 里原测已删门面的 `testCaptureOptions` 改成
  `A capture of a missing window fails with a reason instead of a silent nil`，条数不变。

**验收证明**：
- `grep -rn "CGWindowListCreateImage" Sources` → 0 命中；`WindowCapture.swift` 整个文件已删除。
- `sed -n '7p' Package.swift` → `.macOS(.v14)`。
- 缺权限路径有测试覆盖且断言 `error` 级事件带"缺屏幕录制权限"。

**偏差与判断**：
1. 设计稿写的 `SCShareableContent.getShareableContent()` 在 Swift 里是 `getWithCompletionHandler(_:)`
   （见上），按编译器重命名提示取用；接口可用性与 availability 未变。
2. 设计稿说"若 `ManagedWindows` 拿不到诊断实现就跳过"那条 `debug`：实现选择把 `diagnostics` 注入进去
   （默认 `NoopDiagnostics()`），于是同一拍里"拍到帧"与"拍不到"都有记录，而不是其中一条静默。
3. `SpoolKit` 上旧的截图门面整体删除、没有换成一条新门面：`Capture` 端口是唯一入口，留一个转发会
   重新变成"第二套截图入口"。

**遗留**：
- 生产装配（`TilingCoordinator.convenience init`）仍用 `NoopDiagnostics()`，缺权限的 `error` 事件在
  daemon 里暂时没有宿主，等 ticket 06 的统一日志来落地；测试侧已断言它会被报出。
- 本机没有已授权的目标窗口，`SystemCapture` 的真实取图路径没有端到端跑过；验证止于"14.0 上编译通过 +
  缺权限/窗口不存在两条失败分支有测试"。

