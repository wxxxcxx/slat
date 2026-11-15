# 07 — 定义跨语言覆盖账本与验收证据

Type: grilling
Status: resolved
Blocked by: 04

## Question

确定 Swift/Rust 测试账本、parity oracle 与每个迁移切片的验收证据。至少回答：

- 哪些行为用 Rust 单元/端口测试，哪些必须用 Swift App 测试或端到端 IPC 测试；
- 如何处理当前 447 条 Swift 测试的迁移、合并、替换与删除；
- `scripts/test` 如何同时运行 Swift、Rust、代码生成 drift 和跨语言契约测试；
- 是否以及如何保留“测试数量不得净下降”的门槛；
- Swift 实现尚在时，如何做同输入差分或双构建 Golden 对比；
- 哪些真实 AppKit/WindowServer/ScreenCaptureKit 行为只能靠探针或真机证据，不能由 fake 冒充。


## Answer

采用“行为契约账本 + 分层验证”的跨语言验收模型。开工基线为 **447 个 `@Test` / 49 suites**；这是库存基线，不是 KPI。

### 覆盖账本

在 `.scratch/rust-core-rewrite/test-ledger.toml` 建立机器可读账本，一行对应一个当前 suite/测试文件契约。必需字段：`id`、`legacy_paths`、`legacy_declaration_count`、`contracts`、`owner`、`disposition`、`replacement`、`evidence`、`coverage_retained`。

- `disposition`：`K` 保留、`M` 合并、`R` 由更深契约替代、`D` 删除且契约已由类型系统/静态检查保证、`X` 迁到 Rust/真机 probe。
- 迁移期间允许 `pending`；账本 `phase = "complete"` 时 hook 必须拒绝任何 `pending`。
- contract ID 全局唯一；Markdown spec 只保留摘要，不手工维护 447 条逐测试记录。
- Swift `@Test` 与 Rust `#[test]` 数量分别作为诊断快照，不相加、不设“只能上升”。
- 删除或合并测试的唯一授权是同一提交更新账本，写清替代契约、测试/fixture/probe 和覆盖是否保留；无终态替代说明的删除拒绝。

### Owner 边界

- Rust unit/port：非 App 领域、配置、平台 adapter 契约、CLI、IPC server、daemon 生命周期。
- Swift：菜单映射、状态栏、App 启动/探测/停止、生成客户端解码。
- 跨语言 fixture：同一 JSON 在 Swift/Rust 双端往返。
- 黑盒 E2E：Swift App/CLI → 选定 daemon。
- 真机 probe：AX/AppKit/SkyLight 等不能被 fake 代替的边界。

### Parity Oracle

不并行运行两个 daemon。每个迁移切片使用同一组临时 UDS/临时配置/fake platform ports，依次启动 Swift 与 Rust daemon 变体，规范化后比较退出码、CLI 文本、RPC payload、status 和生命周期日志。真实窗口行为另由 `scripts/test-system` 验证。

### 命令分层

- `scripts/check`：格式化、lint、schema drift、账本校验、hook 自测。
- `scripts/test-fast`：`check` + Rust tests + Swift App/客户端 tests。
- `scripts/test-contract`：Swift/Rust 共用 Golden fixtures 与协议 round-trip。
- `scripts/test-e2e`：构建 daemon 变体，跑顺序 parity 与真实 UDS E2E。
- `scripts/test`：`test-fast + test-contract + 确定性 test-e2e`。
- `scripts/test-system`：需要显式 Accessibility/Screen Capture 权限的 P0/P1 probes，不进入默认 `test`。
- `scripts/build`：构建 Swift App 与当前选定 daemon。

### pre-commit

Hook 只做快速确定检查：账本可解析、contract ID 唯一、最终阶段无 `pending`、测试删除/数量下降/suite 改名时同提交更新账本、generated Swift IPC 不漂移、hook 自测通过。完整测试、E2E 与系统 probes 留给 `scripts/test`/CI。

### 完成审计

当前 49 suites / 447 tests 每一条都必须进入终态去向；不允许 `pending`、空替代或只写“测试太多”。历史 `test-surface-deepening` 分支的 50-suite/481-to-252 方法可复用，但其数字不是当前基线，分支也未合入当前 HEAD。当前已安装 hook 指向缺失的 `.scratch/test-surface-deepening/spec.md`，后续实现必须由本 effort 的账本与 hook 替换。

本 ticket 只锁定验证模型；实际 ledger、scripts 与 hook 变更在后续 spec/ticket 中实施。
