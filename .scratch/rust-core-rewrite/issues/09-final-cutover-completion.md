# 09 — 锁定最终切换与完成判据

Type: grilling
Status: resolved
Blocked by: 05, 06, 07, 08, 10

## Question

确定 Rust daemon 何时可以成为唯一生产路径，以及“迁移完成”的可机械验证判据。至少包括：

- 全部生产 RPC 方法、CLI 与配置行为由 Rust 承载；
- App 之外不再存在可执行的 Swift 业务 target；
- `Package.swift`、Cargo workspace、脚本、AGENTS、README、ADR 与术语表的最终状态；
- 旧 daemon/CLI/测试的删除顺序；
- 回滚窗口何时关闭；
- 真机验收矩阵与残留风险如何签字接受；
- 什么证据能证明不是“两套实现都还在，只是默认选了 Rust”。


## Answer

完成状态必须是“Rust 是唯一非 App production 实现”，不是“默认选了 Rust，但两套实现还在”。

### 最终 Swift target 与源码

保留：

- `SpoolApp`
- `SpoolAppCore`
- `SpoolIPCClient`：由旧 `SpoolIPC` 收窄并重命名，只含 typeshare 生成的协议、`RPCValue`、`IPCClient`、Unix socket address helper 与 App 兼容 extension
- `SpoolAppCoreTests`

删除 Swift `CLua`、`spool`、`SpoolOS`、`SpoolCore`、`SpoolSettings`、`SpoolLuaConfig` 与旧 `SpoolIPC` target；删除 `IPCServer` 与手写协议 DTO。删除 `Examples/OrcaLimitsExample`，不迁到 Rust。

最终源码布局以 Cargo workspace 的 `crates/*` 承载 daemon/CLI/domain/platform/config/testkit，Swift 只保留 App 三 target 与其测试。`fixtures/ipc/`、`scripts/`、文档和第三方许可证保留。

### Cutover 顺序

在同一个集成分支内按以下顺序提交：

1. 完成 Rust 全量能力与验收夹具，Swift 仍是默认。
2. 切换默认构建到 Rust，保持所有测试可运行。
3. 删除 Swift 非 App target、旧 `spool` target 与临时双变体 selector。
4. 收敛 `Package.swift`、`AGENTS.md`、README、architecture-reset spec、hook 和术语文档。
5. 合并前运行完整 `scripts/test`、`scripts/test-system` 与真机 smoke。

合并后不承诺运行时 Swift fallback；回滚是 Git 层撤销最终集成分支或合并。

### 完成验收

- 11 个 RPC、4 个 `config` 命令、CLI 帮助/退出码与 App 启停/超时全部通过。
- `scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test-system` 全绿。
- 真机 smoke 覆盖布局、方向焦点、浮动、拖动、Space 切换、Manual Reconcile、Rescue 与退出复原。
- Coverage Ledger 的 49 suites 全部终态，无 `pending`，替代 evidence 可执行。
- Cargo 依赖 DAG、Swift target 集合、`publish = false` 和“无 Swift 业务 daemon”由 `scripts/check` 机械验证。
- 最终 `swift test` 只运行 App/client 测试，测试数会显著低于 447；这是源码删除后的正常结果，以账本解释，不以旧数量回归判失败。
- `Package.swift` 最低版本为 `.macOS(.v27)`，architecture-reset spec 已记录 supersede。

### 接受的残余风险

- SkyLight 私有 ABI 只保证当前 macOS 27 验收环境；这是已接受的平台风险。
- TCC、AppKit monitor、真实文档窗口通知等只能由 `scripts/test-system` 证明。
- `.app` 打包、公证、自动更新、launchd 安装和 Universal Binary 发布仍不在范围。

本 ticket 只锁定完成判据；实际 cutover 与删除在后续 spec/ticket 中实施。
