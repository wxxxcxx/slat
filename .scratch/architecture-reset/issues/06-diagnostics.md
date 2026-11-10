# 06 — 诊断 port，把九处静默失败变成有级别的证据

Status: resolved
Blocked by: 05

## 目标

新增一条极窄的诊断 port。九处静默吞掉的写入失败改为"失败即报告"，按五档分级。

## 背景

基础库与引擎里没有一处日志设施（`os_log`、`Logger`、`NSLog` 全仓库零使用）。与之配套的是九处 `try?` 把写入失败吞掉：布局应用三处、崩溃复原两处、浮动几何命令三处、离屏截图循环一处。窗口没被摆到该在的位置时，代码里一个字都不留——用户看到现象，开发者拿不到证据。

## 范围

新增诊断 port，接口只有"报告一个事件"这一个方法。事件带级别与字段。

生产实现转发到系统统一日志：子系统统一标识，类别按层划分，窗口标题与 bundle 标识标为私有，不进日志正文。

测试实现收进数组，供断言。

级别语义：

- **fault** —— 引擎自己的不变量破了（树里握着已不存在的窗口标识、记录与实时矩形连续两次不符）。
- **error** —— 系统拒绝了我们的写入。用户会看见，我们无能为力。
- **notice** —— 用户可感知的状态转移（切 Space、窗口进出浮动层、替身首次出现、停车后召回）。
- **info** —— 生命周期（配置加载、权限检查、对账节拍起停）。
- **debug** —— 每节拍的逐窗口决策（哪个窗口因跳过条件成立而未动、四态为何选这个）。默认关闭，且必须便宜：布局应用每秒每窗口都跑。

九处静默失败改为"失败即报告"。级别判断集中在报告处，不下放给九个调用点各自决定。

已存在的 94 处面向用户的命令行输出不改：它们属命令行界面，不是诊断。

## 测试

断言：

1. 写入 port 注入失败时，诊断假实现收到一条 error 级事件，字段里带窗口标识与失败原因。
2. 树里残留一个已关闭的窗口标识时，收到一条 fault 级事件。
3. 切 Space 时收到 notice 级事件。
4. 布局跳过某个窗口时，debug 级事件带着跳过原因（默认级别下不产生，开启后产生）。

## 验收

- 九处静默失败不再静默。
- 日志里对窗口标题与 bundle 标识使用私有标记。
- 全部测试通过，测试数量不减少。

## 不在范围

- 面向用户的命令行输出。
- 日志的落盘、轮转、上传。
- 完整内部状态检查通道（只定载荷类型，见下一阶段与规格的"不在范围"）。

## Answer

**提交**：`26aa213`（类型与生产实现）、`c4c91ea`（七处落点 + 五档语义）、`3ba429c`（测试）。
分支 `ticket/06-diagnostics`，基于 `bc0b223`。

**做了什么**：

- `Sources/SpoolKit/OS/DiagnosticsReporting.swift`：`DiagnosticEvent` 多一个 `privateFields: [String: String]`；
  协议多 `isEnabled(_:)`（默认实现 `level != .debug`）；四个语义方法 `writeRefused` / `invariantBroken` /
  `stateTransition` / `lifecycle` 统一给级别；`NoopDiagnostics` 对任何级别返回 `false`。
- `Sources/SpoolKit/OS/UnifiedLogDiagnostics.swift`（新文件，`import OSLog`）：`Logger(subsystem: "com.spool",
  category:)`，五档事件分别打 fault / error / notice / info / debug；公开字段与私有字段分两段插值
  （`privacy: .public` / `privacy: .private`），`isEnabled` 交给 `Logger.isEnabled(type:)`。
- `TilingCoordinator.convenience init` 的生产装配从 `NoopDiagnostics()` 换成
  `UnifiedLogDiagnostics(category: "engine")`，诊断从此有了宿主（05 遗留的那条缺权限 `error` 也一起落地）。
- 七个静默写入失败改成失败即报告，全部带语义与级别：
  `SafetyRestorer.swift` 孤儿召回与优雅复原两处、`FloatingGeometryCommands.swift` move 与 resize 两处、
  `FocusController.swift` `activate` 与 `raise` 两处、`OffscreenSnapshotWorker.swift` 截图前的调尺寸一处。
  两处 `try?` 的失败语义保留（复原失败、几何读回仍继续），只是不再静默。
- 五档语义落到已有的点上：`fault` → `WindowModel.reconcileMembership()` 的"树里握着已不在系统枚举里的
  窗口"分支（字段 `window`）；`notice` → 切 Space（`fields["space"]`）、进出浮动层（`toggleFloating` 成功
  后）、替身首次出现（`ManagedWindows.presentStandIn` 在 `presentedRects` 里没有该窗口时）、停车后召回
  （`orphanRescue` 每召回一个窗口）；`info` → `start()` / `stop()` 各一条对账节拍起停；`debug` →
  `LayoutApplier.apply` 的跳过点，字段带 `window`、`reason`（`"already in place"`）与四态 `state`。
  `OffscreenSnapshotWorker` 原有的逐拍 `debug` 也加了 `isEnabled` 短路。
- 标题与 bundle 标识只经 `privateFields`：`writeRefused(_:error:title:)` 把标题写进
  `privateFields["title"]`，七个落点各自在失败时才读标题（成功路径不多付可访问性往返）。

**"实际只剩 7 处而不是九处"这条事实**：ticket 背景按四组数了九处 `try?`（布局应用三处、崩溃复原两处、浮动
几何三处、离屏截图一处），但布局应用那三处在 ticket 02 已经收口到 `LayoutApplier.write(...)` 一处，
本 ticket 只需把那一处从内联 `DiagnosticEvent` 改成 `writeRefused`。所以真正要改的落点是 **7 处**，加上
`LayoutApplier.write` 这一处共 8 次改动、9 个原静默点全部消掉。

**三处设计岔口照定稿做的**：`privateFields`（新增第二套字段字典，不挤在 `fields` 里）、`isEnabled` 带默认
实现的短路（`NoopDiagnostics` 全 false、生产实现问 `Logger`）、语义方法集中定级（七个落点只说语义）。

**验证**：

- `swift test`：**327 条 / 29 套件，全绿**（05 之后的基线 323 / 28）。
- 测试声明计数（pre-commit hook 的算法）：**438 → 442**（新增 4 条，无删减；三次提交都过了 hook，
  没有用 `--no-verify`）。
- `grep -rn "try? writer" Sources/SpoolCore` → **0 命中**。
- `grep -rn "OSLog|Logger|os_log" Sources` → 8 处命中（生产实现落地）。
- `grep -c "print(" Sources/spool/main.swift` → **73**（CLI 输出一个没动）；
  `GlobalHotkeyManager.swift` 那两处 `print` 也未改。
- `git fetch . refactor/architecture-reset && git merge FETCH_HEAD`：集成分支无新提交，跳过合并。
- 新增 `Tests/SpoolKitTests/DiagnosticsTests.swift`，四条断言：
  1. `a refused write reports one error and keeps the window title private` — `FakeWindowWriter.reject(id)`
     + `LayoutApplier.apply`，断言 `.error` 一条、`fields["window"]` 与 `fields["reason"]` 存在、
     `privateFields["title"]` 是标题、`fields["title"]` 为 `nil`。
  2. `a window that closed while the tree still holds it reports one fault` — `FakeDesktop.close(id)` 后
     `reconcileMembership()`，断言 `.fault` 一条且带 `fields["window"]`。
  3. `switching Spaces reports one notice` — `FakeDesktop.setDisplays` 换 `currentSpace` 后调
     `handleSpaceChanged()`，断言 `.notice` 一条且 `fields["space"]` 是新 Space。
  4. `a skipped window reports one debug event only while debug is enabled` — 两趟 `apply`，断言第二趟一条
     `debug`、`fields["reason"]` 与 `fields["window"]`；从 `FakeDiagnostics.enabledLevels` 移除 `.debug`
     再跑一趟，`debug` 条数不变。
  不睡真实定时器：第 3 条直接调 `handleSpaceChanged()`，第 4 条直接调 `LayoutApplier.apply`。
  假替身侧同步扩展：`FakeDiagnostics` 多可拨动的 `enabledLevels`，`FakeDesktop` 多 `close(...)`。

**偏差**：

1. 定稿写"`WindowModel` 需要加 `diagnostics` 参数"，其实它早已有（05 时为 `ManagedWindows` 传下去），
   本 ticket 只是把它也存成自己的字段给 `reconcileMembership` 用。
2. `info` 档定位稿给的两个选项，取的是"`start()` / `stop()` 各报一条对账节拍起停"，没有碰配置加载
   （那在 `Sources/spool`，属 CLI 输出）。
3. `notice` 的"进出浮动层"报在 `TilingCoordinator.toggleFloating` 而不是 `FocusController`：
   `toggleFloating` 是唯一完成转移的地方，`FocusController` 只在之后记录归属。
4. `stateTransition` 的 `notice` 事件与 `debug` 的逐趟跳过都在热路径上：`notice` 每次转移只有一条，
   `debug` 则先问 `isEnabled` 再构造字段。
5. 生产实现的公开/私有字段分成两段插值（`publicPart` / `privatePart`），而不是把所有字段拼进一条字符串再
   加 `privacy:`——`os_log` 的修饰只认紧跟插值的那一个，整行拼好后修饰就无处可挂，等于把"私有"说了但
   没做到。

**遗留**：

- `UnifiedLogDiagnostics` 只有编译级验证：没有在本机跑 daemon 用 `log show` 实际看到一条私有字段被打码
  的记录。
- 定稿提到的 `"desktop"` / `"capture"` / `"ipc"` 三个类别还没有装配点：本 ticket 只换了引擎装配点，
  读数与写入层仍是 `NoopDiagnostics()`（它们没有自己的装配入口，留给后续 ticket）。
- `info` 档没有测试：ticket 原文四条断言不含它，节拍起停的两条也没有断言覆盖。
