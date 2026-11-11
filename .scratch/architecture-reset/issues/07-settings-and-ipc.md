# 07 — 配置值与通信协议各自独立成模块

Status: resolved
Blocked by: 06

## 目标

配置的值类型离开基础库，通信协议与客户端/服务端骨架离开基础库与引擎，各自成为零依赖模块。

## 背景

两条错位：

1. **配置知识横跨两层。** 键位与 chord 在基础库的配置目录里，键位到动作的映射表却在引擎层。同一份配置知识被模块边界切成两半。另外布局配置这个纯策略类型今天在两个目录的职责之间摇摆——它在模型目录，但它不是系统返回值，是 Spool 的调参。
2. **通信层装错了地方。** 协议是 Spool 自己定的形状，套接字路径也是 Spool 的约定，只是恰好跑在 Unix domain socket 上。它今天一半在基础库（协议与客户端）、一半在引擎（服务端骨架），而术语表已经把它登记成一个独立领域概念。

## 范围

新建 `SpoolSettings`：布局配置、键位组合、键位绑定、动作名。纯值类型，零依赖。

新建 `SpoolIPC`：请求与响应类型、方法名、套接字路径、客户端、服务端骨架。零依赖。

引擎依赖 `SpoolSettings`，不依赖 `SpoolIPC`。命令行工具与菜单栏应用依赖 `SpoolIPC`。

**响应载荷改为可表达嵌套结构的 JSON 值类型**（空、布尔、数字、字符串、数组、对象）。理由：今天已经在传数字（受管窗口数）与布尔（是否启用），全靠字符串硬转，命令行那边用 `== "true"` 判断；且后续的内部状态检查通道需要表达容器树这种嵌套结构。

保留扁平形状仍可表示简单响应。约十二处响应构造点与四个取值点需要改。菜单栏应用不读载荷，不受影响。

## 测试

- 配置值类型的测试保持原样，只换所在地。
- 通信层测真实临时套接字往返（沿用既有做法），并新增一条断言载荷能往返嵌套结构（对象里嵌数组、数组里嵌对象）。
- 断言布尔与数字载荷不再退化为字符串。

## 验收

- 引擎不依赖通信模块，也不依赖 Lua。
- 命令行工具与菜单栏应用可独立依赖通信模块。
- 三个零依赖模块之间无循环。
- 全部测试通过，测试数量不减少。

## 不在范围

- 内部状态检查通道的实现（只定载荷类型）。
- 新增通信方法。
- 配置热重载。

## Answer

**提交**：`6b179ee` 模块拆分，`7d95d59` 载荷类型，`4fc5410` 三条新断言，其后一条（本条）关闭本张。分支 `ticket/07-settings-ipc`。

**做了什么**

- 新建两个零模块依赖 target。`SpoolSettings` 装 `LayoutConfig`（含 `LayoutPadding` /
  `OffscreenCorner` / `FocusWrapping`）、`KeyChord`、`KeyBinding`（含 `HotkeyAction`）与
  `Geometry`（`Point` / `Size` / `Rect`）；`SpoolIPC` 装 `RPCProtocol`、`IPCClient`、
  `IPCServer` 与新的 `RPCValue`。
- 依赖图：`SpoolSettings` ← `SpoolKit`、`SpoolCore` ← `SpoolKit` + `SpoolSettings`；
  `SpoolIPC` ← `SpoolKit`、`spool`、`SpoolApp`。`SpoolCore` 不依赖 `SpoolIPC`，
  `Sources/SpoolCore/IPCServer.swift` 整体搬走。
- 载荷从 `[String: String]?` 换成 `RPCValue?`（空、布尔、数字、字符串、数组、对象）。
  `.flat(...)` 保留一层字符串响应的写法，所以既有取值的语义与断言都不变。

**四个定稿决定的落地**

1. `KeyChord.swift` 继续 `import Carbon.HIToolbox.Events`，没有自带数字表：`KeyChordTests`
   的 27 条断言直接对着 Carbon 常量写，换表会把期望值来源变成"抄自实现"。理由写进了
   文件头注释。
2. `LayoutConfig.load(from:)` / `parseLua` / `userConfigPath` / `defaultConfigPath` 仍留在
   `SpoolLuaConfig/LuaConfigFile.swift`；搬走的 `LayoutConfig.swift` 只有值类型与 `Codable`。
3. `RPCValue` 按 JSON 原生形状编解码（`singleValueContainer` 依次试 nil → Bool → Double →
   String → 数组 → 对象，布尔排在数字前，否则 `true` 会被读成 1）。`RPCResponse.data` 与
   `ok(id:data:)` 跟着换类型。
4. `IPCServer` 整体搬进 `SpoolIPC`，`import SpoolKit` 直接删掉；`unlink(socketPath)` 未动。

**载荷点实际数量（不是"十二处构造点与四个取值点"）**

按基线 `4c2d8f4` 实测：

| 位置 | 基线 | 现在 |
| --- | --- | --- |
| 源码构造点（`RPCResponse.ok(id:`） | 15（全在 `Sources/spool/Server.swift`） | 15（13 个 `.flat`，2 个 `.object`） |
| 源码取值点（`data?["…"]` / `data["…"]`） | 15（`main.swift` 14，`AppDelegate` 1） | 15（只加 `.stringValue` / `.boolValue`，行数不变） |
| 测试构造点 | 2 | 5 |
| 测试取值点 | 2 | 6（含 3 条新断言里的 4 处） |

合计 20 个构造点、21 个取值点。**真行为改动只有三处**：`Server.swift` 的 `status`
`"tilingEnabled"` 与 `toggle` `"tiling"` 改成 `.bool(...)`；`main.swift` 的两处与
`AppDelegate.swift` 的一处改读 `.boolValue`（`toggle` 的词汇表从 `"enabled"/"paused"`
收敛成一个布尔）。其余全部保持字符串语义。

**偏差：决策稿没覆盖的缺口 —— 几何值类型**

`LayoutConfig` 的 `iconOnlyThreshold` / `minContainerSize` 是 `Size`，而 `Size` / `Point` /
`Rect` 原本在 `Sources/SpoolKit/Models/Geometry.swift`。`SpoolSettings` 不许依赖基础库，
所以六条 `git mv` 之后它编不过（实测 `cannot find type 'Size' in scope`）。

问过 orchestrator 后按 A 方案落地：`Geometry.swift` 整体搬进 `SpoolSettings`（不拆族），
`SpoolKit` 里新建 8 行的 `GeometryAliases.swift`，三行 `public typealias` 转发。
**用具名声明而不是 `@_exported import`**：别名是一行可见的耦合声明，重导出会让所有
`import SpoolKit` 的文件静默拿到几何类型，把依赖面又遮一层。`Geometry.swift` 文件头写明
两件事：几何类型为什么暂居配置模块，以及 `SpoolOS` 阶段随"系统能力返回值"迁走、三个
typealias 同步删除。`import CoreGraphics` 只用于 `CGPoint` / `CGSize` / `CGRect` 桥接——
零**模块**依赖不等于零框架依赖，与决定 1 保留 Carbon 同一条理由。

**测试**

`swift test`：330 条测试 / 29 个套件全绿。pre-commit 的声明计数 442 → 448：它同时数
`@Test` 标记与 `func test…(` 签名，所以新增 3 条测试记作 +6；期间没有任何一条减少。
新增三条断言：

- `RPC payload round-trips a nested structure through a real socket` —— 对象嵌数组、数组嵌
  对象，走真实临时套接字，往返后与源值相等。
- `a boolean payload arrives as a boolean, not as a string` —— `boolValue == true` 且
  `stringValue == nil`。
- `a numeric payload arrives as a number, not as a string` —— `doubleValue == 3` 且
  `stringValue == nil`。

三条都先红后绿：把 `bool` / `number` / `object` 的编码临时改成字符串，三条断言与既有往返
测试同时变红，改回 JSON 原生形状后全绿。

**验收**

- `grep -rn "SpoolKit" Sources/SpoolSettings Sources/SpoolIPC` 零命中。
- `grep -rn "SpoolIPC" Sources/SpoolCore` 零命中。
- `grep -rn "CLua" Sources/SpoolCore` 零命中。
- `grep -rn "@_exported" Sources` 零命中。
- `Package.swift` 里 `SpoolSettings` 与 `SpoolIPC` 的 `dependencies` 均省略（即空）。
- 既有断言一条未改，测试文件只换 import（`IPCTests` 只有两处构造写成 `.flat(...)`，
  断言文本一字未动）。

**遗留**

- `SpoolApp` 仍依赖 `SpoolCore` 与 `SpoolLuaConfig`（08 才去掉），只补了 `SpoolIPC` /
  `SpoolSettings`。
- 几何类型暂居 `SpoolSettings`，等 `SpoolOS` 阶段迁走；那时删掉 `GeometryAliases.swift`。
- 内部状态检查通道（用得上嵌套载荷的那条）不在本张范围。
