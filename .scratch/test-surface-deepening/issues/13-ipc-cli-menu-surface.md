# 13: 收拢 IPC、CLI 与菜单用户面

**需要构建：** CLI 或菜单动作进入 RPC 请求，经真实 socket 往返得到用户可见的成功或失败结果。reconcile 的 wire status、命令帮助、退出码和文档入口作为同一用户面契约验证。

**阻塞于：** 01（替换测试计数硬门）

Status: resolved

- [x] RPC payload 的嵌套、数字和布尔类型经真实临时 socket 往返仍是原类型。
- [x] `ran`、`queued`、`disabled` 三种 reconcile 状态都以成功语义退出。
- [x] daemon 不在运行时，IPC 客户端返回可区分的失败。
- [x] 菜单的当前命令映射只保留一个用户可观察测试。
- [x] CLI 帮助、README 入口和旧命令失败行为不再分散重复断言。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

IPC 用户面保留真实临时 Unix Domain Socket 往返，以及嵌套、数字、布尔载荷的原类型契约。`ReconcileWireStatus` 改为 `CaseIterable`；一条参数化测试遍历 `ran`、`queued`、`disabled`，统一断言成功分类与退出码 0。缺失 daemon 的测试现在同时断言探测结果和实际发送时的 `POSIXError.ENOENT`。

CLI 用户面收拢为 3 条：README 只呈现 Manual Reconcile 入口；真实 `spool --help` 成功退出并呈现 Manual Reconcile 与 `⌥⌘R`；已删除的 `retile` 命令由真实二进制非零退出并明确报 unknown command。默认键位断言由 Lua 配置契约覆盖，源码术语断言不再作为用户面契约。帮助文案同步写明 Manual Reconcile。

菜单仍由单一用户可观察测试覆盖：Reconcile 菜单项的标题、快捷键与动作发送 `reconcile` RPC。迁移账本第 15、26 行已记录替代、删除理由与最终声明数；第 27 行保持 1 条。

**合并提交：** `5751658e28a4e683c01c97802af19341d9a5a17e`。

### Review correction

新增真实 CLI 用户面往返：测试启动临时 Unix socket 上的 `IPCServer`，用真实 `.build/debug/spool reconcile` 子进程连接，并断言用户可见输出与退出码 0。daemon-response builder `RPCResponse.reconcile(id:status:)` 由生产 server 与测试共用，不再只靠测试手工构造 `RPCResponse.ok`；`SPOOL_SOCKET_PATH` 只用于让 CLI 与临时 socket 对齐。
