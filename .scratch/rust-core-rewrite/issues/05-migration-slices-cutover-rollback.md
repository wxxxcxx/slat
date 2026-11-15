# 05 — 确定迁移切片、切换与回滚

Type: grilling
Status: resolved
Blocked by: 02, 03, 04, 10

## Question

基于平台与协议研究，确定 Rust 迁移的垂直切片顺序、Swift/Rust daemon 构建变体、socket 所有权切换步骤、单一 daemon 保护和失败回滚路径。必须覆盖：

- 首个生命周期壳完成后，下一批应迁哪些领域；
- 每个切片如何保持 App 与 CLI 可用；
- Swift 与 Rust 实现并存时如何避免双引擎、双 socket、双 hotkey；
- 如何决定某个切片可以由 Rust 默认承载；
- 触发回滚的具体失败条件；
- 何时删除某段 Swift 生产路径。


## Answer

采用“迁移期临时并存、完成后单一 Rust 实现”的切片与切换策略。Swift App 外壳继续保留；最终删除的是旧 Swift daemon/CLI 及其他 Swift 非 App production target，不删除 `SpoolApp`/`SpoolAppCore`。

### 迁移切片

1. **生命周期基础**：Rust workspace、协议 DTO/schema、CLI/daemon 壳、RPC `status`/`quit`、单实例、诊断、scripts/ledger/hook。完整人类可读 `spool status` 仍受后续只读平台能力门控。
2. **配置与设置**：Lua 5.4.7、`LayoutConfig`、`KeyChord`/`KeyBinding`、`config path/check/reset/show`。
3. **只读平台与纯领域**：Desktop Reading、Window Fact Change、Container Tree、焦点与浮动规则。
4. **写入与命令**：布局、focus、swap、move/resize、floating、toggle。
5. **状态恢复**：Reconcile、Layout Scheduler、Rescue、Graceful Restore。
6. **UI 与系统副作用**：Overlay、Stand-in、Capture、全局热键。
7. **最终 cutover**：完整 parity、Rust 成为默认、删除 Swift 非 App target、清理临时变体选择。

每一阶段仍必须通过 Coverage Ledger、可执行的 Rust/Swift/fixture/E2E 证据和相应 System Probe；阶段内部可继续拆 ticket。

### 迁移期构建变体

- `swift`：现有 Swift daemon/CLI 基线。
- `rust`：Cargo 构建的 Rust daemon/CLI。
- `scripts/build --daemon swift|rust` 临时负责把选定 artifact 以最终名称 `spool` 放到 App 旁边。
- 两个同名 `spool` 不进入同一最终构建目录；运行时不通过环境变量选择 backend。
- 这套 selector 只存在于迁移期，最终 cutover 后删除。

### 单实例与失败策略

- 第一次双变体验收前，Swift 与 Rust 都使用共享 `/tmp/spool.sock.lock` + `flock(LOCK_EX | LOCK_NB)`；live-socket 检查和 stale cleanup 保留为第二道保护。
- 第二实例必须明确失败，不替换现有 daemon。
- 全部 parity 前 Rust 只运行在隔离 socket 或显式测试变体。
- 全部 parity 后 Rust 才成为默认。Rust 启动/运行失败时 App 显示 not running，不自动启动 Swift。
- 回滚是集成级回退，不保留长期可运行的 Swift fallback。

### 最终切换与删除

Rust 完成全部 11 个 RPC、4 个 config 命令、App 启停/超时、真实窗口验收和账本审计后，在同一个集成分支中完成默认切换与 Swift 非 App target 删除。可以拆成多个评审友好的 commit，但不跨版本长期并存。最终删除至少覆盖 `SpoolOS`、`SpoolCore`、`SpoolSettings`、`SpoolLuaConfig` 的 Swift production target、Swift `spool` target 与 `CLua`；旧 `SpoolIPC` target 收窄并重命名为 App-only `SpoolIPCClient`，`SpoolApp`/`SpoolAppCore` 保留。

删除门：

- 任一 contract parity、App 生命周期或 System Probe 失败即阻止 cutover。
- 完整真机 smoke 至少覆盖 App 启动、窗口布局、方向焦点、浮动、拖动、Space 切换、Manual Reconcile、Rescue 与退出复原。
- 账本所有 suite 均为终态且无 `pending`；替代 evidence 可执行。
- 最终集成 diff 完成代码评审。
- `Package.swift` 提升到 `.macOS(.v27)` 并移除 Swift 非 App target；architecture-reset spec 同步记录 supersede。

回滚触发：契约 parity、App 启停/超时、单实例、窗口恢复、真实系统 probe 任一失败。回滚方式为撤销最终集成提交/合并，不重新引入长期双维护。


## Comments

### 09 号澄清

最终不会删除整个 Swift IPC target。旧 `SpoolIPC` 中只有 server 和手写协议被删除；App 所需的生成协议类型、`RPCValue`、`IPCClient` 与 socket helper 收窄为 `SpoolIPCClient` 后保留。
