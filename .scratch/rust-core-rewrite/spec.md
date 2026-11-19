# Spool Rust daemon 迁移规格

> **Status:** `resolved`
> **Source:** `.scratch/rust-core-rewrite/map.md` 及其 12 张已关闭的决策、研究和原型 ticket。所有架构选择均由维护者逐轮确认。

## 问题陈述

Spool 的菜单栏 App 已经通过 Local IPC 驱动唯一 daemon，但 App 以外的生产代码仍主要是 Swift：系统桥、平台 adapter、容器树、布局、焦点、浮动、对账、Overlay、Stand-in、配置、CLI、IPC server 和 daemon 生命周期都住在同一个 Swift Package 中。领域代码与 AppKit/AX/CG/SCK 常在同一文件或同一模块里，运行时重构需要启动 macOS GUI，维护者难以把小步变更与大范围系统耦合分开验证。

维护者希望把 App 以外的模块用 Rust 重写，让 Swift 只剩菜单栏 App 与最小 IPC client。迁移不得改变现有用户可见行为、`init.lua` 格式、CLI 命令、Local IPC 方法或布局语义。迁移完成后，Rust 必须是唯一非 App production 实现，不长期维护 Swift/Rust 两套 daemon。

## 解决方案

建立 Rust workspace，以纯 Rust domain core、能力型平台 adapter、Lua 配置、IPC、daemon、CLI 和测试工具分层实现现有 daemon。菜单栏 App 保留 Swift，通过 typeshare 从 Rust 协议 DTO 生成的 Swift client 与 Rust daemon 通信。最低支持版本提升到 macOS 27。

迁移按七个阶段推进：生命周期基础、配置与设置、只读平台与领域、写入与命令、对账与恢复、UI/系统副作用、最终 cutover。迁移期允许通过构建脚本选择 Swift 或 Rust daemon 变体，但同一时刻只能运行一个 daemon；Rust 达到完整 parity 后，在同一集成分支切换为默认并删除 Swift 非 App production target。

## 用户故事

1. 作为一个 Spool 用户，我想继续使用同一个菜单栏 App，以便迁移不改变我打开和操作 Spool 的入口。
2. 作为一个 Spool 用户，我想让 App 只通过 Local IPC 驱动 daemon，以便 App 不会再次成为第二个引擎宿主。
3. 作为一个 Spool 用户，我想让 Rust daemon 成为唯一窗口管理引擎，以便系统上不会同时存在两个布局所有者。
4. 作为一个 Spool 用户，我想让 App 启动时继续探测并拉起 daemon，以便菜单栏入口保持原有行为。
5. 作为一个 Spool 用户，我想在 daemon 响应超时时看到 not running，而不是看到一个与真实状态相反的运行图标。
6. 作为一个 Spool 用户，我想通过菜单停止和重新启动 daemon，以便不离开图形界面就能恢复服务。
7. 作为一个 Spool 用户，我想在退出 App 时按现有语义处理 daemon，以便不会留下意料之外的进程。
8. 作为一个 CLI 用户，我想继续使用 `spool run`、`status`、`focus`、`move`、`resize`、`reconcile`、`toggle`、`toggleFloating`、`rescue`、`swap`、`layout`、`quit` 和 `rpc`，以便现有脚本和工作流不被打断。
9. 作为一个 CLI 用户，我想在 daemon 不在运行时得到可区分的错误和退出码，以便判断是传输失败还是命令失败。
10. 作为一个 CLI 用户，我想让 `quit` 等待窗口复原完成后再返回，以便退出结果不是提前汇报。
11. 作为一个 Lua 配置用户，我想继续使用 `~/.config/spool/init.lua`，以便迁移不需要改写个人配置。
12. 作为一个 Lua 配置用户，我想继续使用 Lua 5.4.7 语义，以便配置行为和错误定位保持一致。
13. 作为一个 Lua 配置用户，我想让任何配置错误整份回退到 bundled default，以便不会运行在部分有效、部分默认的混合配置上。
14. 作为一个 Lua 配置用户，我想继续拥有 instruction 与 wall-clock 预算，以便错误或恶意脚本不会无限运行。
15. 作为一个配置用户，我想继续使用 `spool config path/check/reset/show`，以便查看、验证和重置配置。
16. 作为一个配置用户，我想让 config 子命令不依赖 daemon，以便 daemon 不在运行时也能检查配置。
17. 作为一个布局用户，我想让容器树、比例、槽位身份和方向翻转保持现有语义，以便已有布局行为不变。
18. 作为一个布局用户，我想让方向聚焦继续使用 i3 风格树遍历而不是几何猜测，以便焦点结果可预测。
19. 作为一个布局用户，我想让浮动层继续与容器树并列，以便浮动窗口不会被误当成树成员。
20. 作为一个布局用户，我想让每个 Space 继续拥有自己的容器树，以便切换 Space 不会打乱另一个 Space 的布局。
21. 作为一个布局用户，我想让窗口约束只影响四态渲染、不扭曲容器几何，以便网格不会因某个应用的最小尺寸而断裂。
22. 作为一个布局用户，我想让 Normal、Centered、Snapshot Proxy 和 Icon-Only Proxy 四态保持现有判定，以便受限窗口的展示不变。
23. 作为一个布局用户，我想让截图代理、替身窗口、拖动换位和分割把手继续可用，以便迁移不是功能降级。
24. 作为一个布局用户，我想让 Manual Reconcile 保留现有树和比例，只修正成员、焦点与几何，以便手动修复不会重建布局。
25. 作为一个布局用户，我想让 `Gate`、`Dirty Mark` 和 `Layout Scheduler` 在拖动和结算期间保持现有行为，以便不会丢事件或并发写窗口。
26. 作为一个布局用户，我想让 Rescue 和 Graceful Restore 继续把离屏窗口拉回屏幕，以便异常或正常退出都不会留下不可见窗口。
27. 作为一个热键用户，我想继续使用 `init.lua` 中的键位绑定，以便迁移后不必重新学习快捷键。
28. 作为一个诊断用户，我想看到包含 lifecycle、RPC、窗口写入失败和恢复结果的统一日志，以便能从一次运行追溯发生了什么。
29. 作为一个诊断用户，我想让日志明确区分 daemon 启动、socket ready、请求接收、响应、停止和异常退出，以便问题不会只表现为“窗口没动”。
30. 作为一个 CLI 用户，我想让 `status` 的 version 和 schema 信息保持可观察，以便能判断正在运行的实现与协议版本。
31. 作为一个协议维护者，我想让 Rust serde DTO 成为唯一协议真值源，以便 Swift 和 Rust 不会各自手写一份 wire shape。
32. 作为一个协议维护者，我想让 typeshare 生成 Swift `Codable, Sendable` 类型，以便 App client 与 Rust daemon 在编译期和 fixture 测试中保持一致。
33. 作为一个协议维护者，我想让首切保留现有 JSON-RPC 风格 envelope、方法名、字段名和错误形状，以便旧 App 和新 daemon 可以互操作。
34. 作为一个协议维护者，我想用可选字段或新 RPC method 演进协议，以便不破坏旧客户端。
35. 作为一个维护者，我想让纯领域模块不依赖 Apple framework，以便布局、焦点、浮动和对账测试不需要启动 GUI。
36. 作为一个维护者，我想让 AX、CG、SkyLight、AppKit 和 ScreenCaptureKit 类型只出现在 platform adapter 中，以便 Apple 平台细节不会泄漏到 domain。
37. 作为一个维护者，我想让 AppKit 主线程独占 EngineState 和窗口对象，以便 Rust 不会用共享可变状态重造新的并发缺陷。
38. 作为一个维护者，我想让 IPC listener 和截图 worker 只通过值消息返回结果，以便跨线程边界可审计。
39. 作为一个维护者，我想让平台 port 按能力划分，而不是按 Apple API 家族划分，以便调用方不需要知道事实来自 AX、CG 还是 SkyLight。
40. 作为一个维护者，我想让 Rust crate 的依赖方向固定并有机械检查，以便 domain 不会反向依赖平台或 IPC。
41. 作为一个维护者，我想让所有 Rust crate 暂时不可发布，以便迁移期不承担外部 API 兼容性负担。
42. 作为一个迁移开发者，我想能用同一个 `spool` 入口构建 Swift 或 Rust daemon 变体，以便逐切片做 parity 验证。
43. 作为一个迁移开发者，我想让两个变体共享同一个 instance lock 和 socket，以便误启动第二个 daemon 时被机械拒绝。
44. 作为一个迁移开发者，我想在 SIGKILL 后自动清理 stale socket，以便异常退出不会阻止下一次启动。
45. 作为一个迁移开发者，我想用顺序 parity 比较两个 daemon 的退出码、CLI 文本、RPC payload、status 和 lifecycle 日志，以便不靠主观判断兼容性。
46. 作为一个迁移开发者，我想让测试账本逐 suite 记录 K/M/R/D/X 去向和替代证据，以便删除 Swift 测试前能证明覆盖去了哪里。
47. 作为一个迁移开发者，我想让 Swift/Rust 测试数量只作为诊断，不作为 KPI，以便测试可以随接口收深而正常减少。
48. 作为一个迁移开发者，我想让 Golden fixtures 同时被 Rust 与 Swift 解码，以便协议兼容不是两套单元测试各自猜测。
49. 作为一个迁移开发者，我想让真实 Apple 行为通过独立 system probe 验证，以便 fake 不能冒充 AX/AppKit/SkyLight/TCC 证据。
50. 作为一个维护者，我想让最终仓库只保留 Swift App、AppCore 和最小 IPC client，以便迁移结束后不再维护旧 Swift daemon/CLI。
51. 作为一个维护者，我想让最终 cutover 同时切换默认实现并删除 Swift 非 App target，以便不会出现“两套都还在，只是默认选了 Rust”的伪完成状态。
52. 作为一个维护者，我想让回滚通过撤销最终集成提交完成，以便不需要长期保留 Swift runtime fallback。
53. 作为一个 macOS 27 用户，我想让 Spool 只对当前支持的 macOS 27 验收，以便不把有限工程资源用于 macOS 14–26 兼容。
54. 作为一个发布维护者，我想让最终构建不再要求 Swift 业务库进入 daemon，以便 Rust 可执行文件的职责和依赖可审计。

## 实现决策

### 范围与平台

- 最低支持 macOS 27。SwiftPM 已确认 `.macOS(.v27)` 可解析为 `27.0`。
- macOS 14–26 不要求运行态兼容。
- 菜单栏 App 保留 Swift；App 以外的 daemon、CLI、domain、平台 adapter、配置、IPC server 和测试工具改为 Rust。
- 不改变用户可见行为。语言迁移不附带布局、快捷键、CLI 或配置语义重设计。

### Rust workspace

Rust workspace 包含：

- `spool-domain`：纯领域值、Container Tree、布局、焦点、浮动、对账、命令语义与 port trait。不得依赖 Apple API、Lua、IPC 或其它 Spool crate。
- `spool-config`：Lua 5.4.7 求值、配置值生成、文件路径、默认配置、备份与重置；依赖 domain 与 `mlua`。
- `spool-ipc`：serde DTO、方法名、Golden wire 类型、Unix domain socket client/server 传输；不得依赖 domain 或 platform。
- `spool-platform`：AX、CoreGraphics、SkyLight、AppKit、ScreenCaptureKit、Carbon 键码与 OSLog adapter；实现 domain ports。
- `spool-daemon`：AppKit 主线程编排、EngineState 所有权、RPC dispatcher、worker 接线与 lifecycle；库 crate。
- `spool-cli`：CLI 参数解析、用户输出、config 子命令、IPC client 和只读系统 status；不依赖 daemon。
- `spool-testkit`：fake ports、脚本化桌面世界、parity harness；只作为 dev-dependency，不进入生产接口。
- `spool`：极薄二进制，按 `run` 或 CLI 命令调度 daemon 与 cli 库。

依赖方向固定为：

```text
spool-domain
  ↑        ↑
config   platform
  ↑        ↑
    daemon
       ↑
     spool
spool-ipc ─────↑
spool-cli ─────┘
spool-testkit 只通过 dev-dependency 被测试使用
```

所有 crate `publish = false`。每个 crate 只暴露窄 façade；内部状态结构、Apple 类型、dispatcher、worker 与 helper 默认 `pub(crate)`。

### 状态、线程与端口

- AppKit 主线程独占 `EngineState` 和所有窗口/Overlay 对象。
- 不使用 `Arc<Mutex<EngineState>>` 作为全局业务状态。
- AX 事件在主 run loop 转成纯值。Window observer 排除 daemon 自身 PID，只注册可缩放的 `AXStandardWindow`；输入法候选窗与其它辅助窗口不得触发 AX fast-path Dirty Mark。
- PointerEvent 的 down/drag/move/up 必须携带事件时刻的 `CGEvent.location`；禁止等 daemon 消费队列时再读当前鼠标位置。
- split handle mouse-up 使用 interactive geometry write，不做逐窗口 readback/retry；最终一致性交给后续窗口事件或 Manual Reconcile。
- IPC listener、Capture 和截图 worker 只持有值、命令与通道。
- IPC 请求在主线程执行 engine command，完成后再写回 response。
- 平台能力端口为：`WindowReading`、`DisplayAndSpaceReading`、`PointerReading`、`SpaceSwitching`、`WindowWriting`、`WindowObservation`、`Capture`、`DiagnosticsReporting`、`StandInPresenter`。
- fake 与真实 platform adapter 分别满足同一组端口；调用方只使用能力接口。

### 配置

- 继续读取 `~/.config/spool/init.lua`。
- 使用 vendored Lua 5.4.7，不使用 LuaJIT。
- 保持现有 Lua sandbox、instruction budget、wall-clock budget、All-or-Nothing Fallback、键位解析和默认配置。
- 配置只在新 daemon 启动时读取一次；不增加热重载。
- config 子命令完全在 CLI 进程内运行，不需要 daemon。
- 配置值类型归 domain；文件与 Lua 机制归 config。

### Local IPC 与 schema

- 真实 Rust serde DTO 是协议唯一真值源。
- 固定 `typeshare-cli 1.13.4` 与 `typeshare` annotation 1.0.5；生成一个提交到仓库的 Swift 文件。
- 生成物包含 `RPCRequest`、`RPCResponse`、`RPCMethod`，全部 `Codable, Sendable`。
- Swift 手写代码只保留 `RPCValue`、`IPCClient`、socket helper 与兼容 extension。
- 首切保持当前 envelope：

```json
{"id":"fixture-id","method":"status"}
{"id":"fixture-id","success":true,"data":{"key":"value"},"error":null}
```

- `params` 保持 `[String:String]?`；`data` 是任意嵌套 JSON 值；错误是字符串。
- 首切不增加 `jsonrpc` 或 required protocol-version 字段。daemon version 与 schema 生成信息保持在 `status`/诊断中。
- 未来只新增可选字段、新 RPC method 或 capability query；删除/重命名方法必须先经过版本门。
- 保持 `/tmp/spool.sock` 和单请求 JSON 响应模型。

### Daemon 生命周期与单实例

- Rust daemon 先设置 AppKit `.accessory`，再进入 `NSApplication.run()`。
- 实现 `status` 与 `quit`；完整实现最终必须覆盖 11 个 RPC 方法。
- `status` 返回 `daemon`、`version`、`tilingEnabled`、`managedWindows`、`tiledWindows`、`floatingWindows`、`focusedWindowID`。
- `quit` 在回写响应前完成应有复原；响应为 `status = shutting_down`，必要时包含 `unrestored`。
- 退出清理顺序为：完成复原 → 写回 `quit` 响应 → 移除 socket → 记录 stopped → `exit(0)`。仅调用 `NSApplication.stop()` 不足以证明可退出。
- Swift 与 Rust 变体共享 `/tmp/spool.sock.lock` 的 `flock(LOCK_EX | LOCK_NB)`；live-socket probe 与 stale cleanup 是第二道保护。
- 第二个实例必须明确失败，不替换已有 daemon。
- 仅当无人监听时删除 stale socket。
- Rust 失败时 App 显示 not running；不自动启动 Swift。
- 迁移期双变体是构建/验收选择，不是生产运行时开关。

### 迁移阶段

1. 生命周期基础：workspace、IPC schema、CLI/daemon 壳、`status`/`quit`、单实例、scripts、ledger、hook。
2. 配置与设置：Lua 5.4.7、配置值、键位、config 子命令。
3. 只读平台与纯领域：窗口读数、窗口事实、Container Tree、焦点与浮动规则。
4. 写入与命令：布局、focus、swap、move/resize、floating、toggle。
5. 状态恢复：Reconcile、Layout Scheduler、Rescue、Graceful Restore。
6. UI/系统副作用：Overlay、Stand-in、Capture、全局热键。
7. 最终 cutover：完整 parity、唯一 Rust 实现、Swift 非 App target 删除。

每个阶段都必须有终态 Coverage Ledger 去向和可执行 evidence；阶段内部可继续拆 ticket。

### 构建与最终切换

- 迁移期 `scripts/build --daemon swift|rust` 把选定 artifact 以最终名称 `spool` 放到 App 旁边。
- 两个同名 `spool` 不进入同一最终构建目录。
- 最终 cutover 后移除 backend selector。
- 最终 Swift targets 只保留：`SpoolApp`、`SpoolAppCore`、`SpoolIPCClient`、`SpoolAppCoreTests`。
- 旧 Swift `SpoolIPC` 收窄并重命名为 `SpoolIPCClient`；删除 server 和手写协议 DTO，保留生成协议、`RPCValue`、`IPCClient`、socket helper 与兼容 extension。
- 最终删除 Swift `spool`、`SpoolOS`、`SpoolCore`、`SpoolSettings`、`SpoolLuaConfig`、`CLua` target。
- 删除旧 `OrcaLimitsExample`，不迁到 Rust。
- 最终 `Package.swift` 只配置 App/client targets，最低版本为 `.macOS(.v27)`。
- architecture-reset spec 必须记录旧 macOS 14 最低版本被本次迁移 supersede。

## 测试决策

### 已确认的 seam

1. **`spool` 进程 + Local IPC**：最高层用户面 seam。真实 CLI/App 通过 UDS 连接 daemon，验证 11 个 RPC、4 个 config 命令、退出码、文本、超时和 lifecycle。
2. **`Engine` 命令接口 + capability ports**：用 `spool-testkit` 的 fake platform ports 驱动领域行为，不启动 Apple GUI。
3. **`spool-config` 求值与文件接口**：输入 Lua 文本/临时路径，输出配置值或文件操作结果。
4. **Apple capability-port 真机 seam**：生产平台 adapter 由 `scripts/test-system` 和系统 probes 验证；fake 不能替代 AX/AppKit/SkyLight/TCC 证据。

### 测试面

- Domain unit/port tests：容器树、布局、焦点、浮动、拖拽、对账、Gate、Scheduler、Rescue、Restore。
- Config tests：Lua 5.4.7 语法、沙箱、预算、默认值、回退、键位、文件操作。
- IPC contract tests：Rust 与 Swift 共用 Golden fixtures，检查嵌套 JSON、布尔、数字、nil 字段省略、未知字段容错和未知 method。
- CLI process tests：参数错误、帮助、退出码、输出和 daemon-not-running 行为。
- App tests：菜单映射、状态栏、App 启动/探测/停止、生成 client 解码。
- Daemon E2E：临时 UDS、临时配置、顺序 parity、单实例、stale socket、quit/restore。
- System probes：AX 权限、窗口事实、通知、窗口写入、SkyLight Space/constraints、ScreenCaptureKit、AppKit overlays、CGEventTap 热键。

### Coverage Ledger

- 以当前 447 tests / 49 suites 为库存基线，逐 suite 记录 `K`、`M`、`R`、`D`、`X` 终态。
- 字段至少包括 contract ID、旧声明数、owner、替代项、evidence 和 `coverage_retained`。
- 删除/合并测试必须在同一提交更新账本。
- 迁移期间允许 `pending`；切换到 complete 状态后不得有 `pending`。
- Swift `@Test` 与 Rust `#[test]` 数量只作诊断，不相加，不设数量硬门。
- 历史 test-surface-deepening 分支只复用方法与账本思想，不把其 481→252 数字当当前基线。

### 命令层级

- `scripts/check`：格式化、lint、generated drift、账本校验、hook 自测、crate DAG 与 target 集合检查。
- `scripts/test-fast`：check + Rust tests + Swift App/client tests。
- `scripts/test-contract`：Swift/Rust 共用 Golden fixtures 与协议 round-trip。
- `scripts/test-e2e`：构建 daemon 变体，顺序 parity 和真实 UDS E2E。
- `scripts/test`：fast + contract + 确定性 E2E。
- `scripts/test-system`：真实 Apple probes；要求显式权限，不进入默认 test。
- `scripts/build`：构建 Swift App 与选定 daemon。

### 完成验收

- 全部 11 RPC 与 4 config 命令通过 parity 和真实 UDS E2E。
- App 启动、探测、status、超时、Stop、Start、Quit 通过。
- 真机 smoke 覆盖布局、焦点、浮动、拖动、Space、Reconcile、Rescue、退出复原。
- `scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test-system` 全绿。
- Coverage Ledger 49 suites 全部终态，无 `pending`。
- Cargo 依赖 DAG、`publish = false`、Swift target 集合和“无 Swift 业务 daemon”机械检查通过。
- 最终 `swift test` 只跑 App/client 测试；测试数下降由账本解释，不以旧 447 数量判失败。

## 不在范围内

- 重新设计布局、焦点、浮动、配置、CLI 或窗口管理产品行为。
- 支持或验证 macOS 14–26；最低支持版本固定为 macOS 27。
- `.app` 打包、签名、公证、自动更新、launchd 安装和 Universal Binary 发布。
- 向 crates.io 或其他外部消费者承诺 Rust crate API。
- 恢复旧 Rust 滑动列实现、Bevy/ECS、LuaJIT、postcard wire、旧 CLI 或旧 Bar/Tabs。
- 在最终状态长期维护 Swift/Rust 两套 daemon 或保留生产 backend selector。
- 让菜单栏 App 直接链接 Rust 库并绕过 Local IPC。
- 删除或重写 Swift 菜单栏 App；只删除 Swift 非 App production target。
- 迁移旧 `OrcaLimitsExample`。

## 补充说明

- 迁移开工基线为 447 tests / 49 suites 全绿。
- 当前 macOS 27 上的 Apple P0 真机探针已通过：AppKit local/global 事件、AX 读写与通知、无响应调用超时、SkyLight Space/constraints。详细证据由地图 ticket 链接的一次性 primary source 保存。
- 生命周期原型已证明 Rust AppKit 主循环、UDS `status`/`quit`、typeshare 生成、Swift App 拉起/停止和 3 秒超时可行。
- 关键原型发现：headless accessory daemon 不能依赖单纯 `NSApplication.stop()` 退出；必须响应后清理并 `exit(0)`。
- 已知残余风险是 SkyLight 私有 ABI，以及只能由系统 probe 证明的 TCC/AppKit 行为。
- 实现时必须保持 GLOSSARY 中的术语：App、Daemon、Lifecycle Shell、Migration Variant、Final Cutover、Coverage Ledger、Parity Oracle、System Probe、Local IPC、Container Tree、四态渲染等。
- 完成后，仓库应只有一个非 App daemon/CLI 实现：Rust。
