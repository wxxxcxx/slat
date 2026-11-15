# 04 — 确定 IPC schema 生成与兼容测试工具

Type: research
Status: resolved
Blocked by: —

## Question

在 Rust `serde` DTO 作为唯一真值源的前提下，采用什么工具生成 Swift `Codable` 客户端类型并验证 wire 兼容性？请比较至少 `typeshare`、由 JSON Schema/`schemars` 驱动的生成方案，以及可行的自定义生成器，按以下判据评估：

- 能表达当前 UDS 单请求 JSON-RPC 风格协议与嵌套 JSON 值；
- 生成的 Swift 类型能被当前 `SpoolApp`/`SpoolAppCore` 直接使用；
- 保留现有方法名、字段名、布尔/数字判别和错误形状；
- 有稳定、可审计的生成命令与 drift check；
- 可生成 Golden/round-trip/fixture 测试；
- 支持后续增加协议版本与 capability negotiation 而不要求首切改 wire。

给出推荐工具、目录布局、生成命令、drift check 和不能覆盖的边界。


## Answer

采用 **Rust `serde` DTO + `typeshare`** 作为唯一生成链：

- Rust 协议目录中的显式 DTO 是唯一真值源；
- 固定 `typeshare-cli 1.13.4` 与 `typeshare = 1.0.5`；
- 生成并提交单个 `Sources/SpoolIPC/Generated/SpoolProtocol.generated.swift`；
- 手写 `RPCValue` 只承载任意 JSON 值；
- 手写 compatibility extension 保留现有 `RPCRequest(method:)`、`RPCResponse.ok/failure`、`reconcileResult` 等 Swift API；
- Rust 与 Swift 共用 `fixtures/ipc/*.json` Golden fixtures；
- `scripts/check-ipc-schema` 生成到临时文件并 `cmp`，检测提交文件漂移。

当前 wire 必须逐字保持 JSON-RPC **风格**，不是 JSON-RPC 2.0：request envelope 只有 `id`、`method`、可选 `params: [String:String]`；response envelope 只有 `id`、`success`、可选 `data`、可选字符串 `error`。`method` 在请求 DTO 中继续是字符串，未知方法由 dispatcher 返回既有错误。成功/失败继续使用扁平 struct，不改 tagged enum。可选字段必须用 `serde(default)` + `skip_serializing_if = "Option::is_none")` 省略。

首切不新增 `jsonrpc`、`protocolVersion` 或 required capability 字段。未来只允许添加可选字段，或通过新的 RPC method 查询版本/capability；删除或重命名方法必须先经过 gate。

不采用 `schemars + quicktype`：它引入 Rust→Schema→Swift 两段生成和 Node 工具链，且任意 JSON 会生成额外的 Swift helper。不自研生成器；`serde-reflection` 的 Swift 生成面向 Bincode/BCS，不是当前 `JSONEncoder/JSONDecoder` 协议。

已知边界：`data` 仍无结构级类型安全；成功/失败不变量由构造器与 fixtures 保证；typeshare 基于源码扫描而非 rustc expansion；`RPCValue.number` 继续沿用现有 `Double` 精度限制；JSON object 顺序和字节格式不属于契约。

Primary sources: `Sources/SpoolIPC/RPCProtocol.swift`、`Sources/SpoolIPC/RPCValue.swift`、`Sources/SpoolIPC/IPCClient.swift`、`Sources/SpoolIPC/IPCServer.swift`、`Sources/spool/Server.swift`、`Tests/SpoolOSTests/IPCTests.swift`；typeshare 官方 README、Swift generator、annotations/configuration 文档与 `typeshare-cli 1.13.4` crates.io 页面。
