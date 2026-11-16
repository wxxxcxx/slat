# Rust daemon 迁移探路图

> **Status:** spec-ready — no open decision tickets; synthesized into [spec.md](spec.md) with `ready-for-agent`.

## Destination

在不改变用户可见行为、现有 `init.lua`、CLI 与 Local IPC 契约的前提下，找出一条可执行路线：把当前 App 以外的 Swift 模块逐切片迁移为 Rust daemon，使菜单栏 App 只通过 Local IPC 驱动 Rust daemon。地图完成时，路线上的架构决策与证据要求均已明确，足以交给 `/w-to-spec`。

## Notes

- 作用域：单仓库、当前源码工作流、最低支持 macOS 27；不新增发行工程。macOS 14–26 不在验收范围。
- App 边界：只有负责菜单栏 UI、应用生命周期、拉起 daemon 的 Swift 进程属于 App。保留 `SpoolApp`、`SpoolAppCore` 与最小生成的 Swift IPC 客户端；其余生产路径最终不得依赖 Swift 业务库。
- Rust 边界：`SpoolOS`、`SpoolCore`、`SpoolSettings`、`SpoolLuaConfig`、CLI、daemon 与协议服务端最终全部由 Rust 实现。
- Apple 平台策略：使用 Rust bindings、薄 C/Objective-C FFI shim 或两者组合；shim 不含产品策略，非 App 生产路径最终不链接 Swift 业务库。
- 迁移策略：渐进式 strangler。迁移期使用临时 Swift/Rust 构建变体，同一时刻只运行一个 daemon；Rust 完整 parity 后在同一集成分支切换为唯一实现并删除 Swift 非 App target，不长期双维护。
- 兼容契约：CLI 命令、`init.lua`、RPC 方法/载荷、每 Space 容器树、四态代理、焦点/浮动行为、优雅退出均不得随语言迁移改变。
- 配置：继续使用 vendored Lua 5.4.7；保持沙箱与 All-or-Nothing Fallback。
- 并发：AppKit 主线程拥有引擎状态、UI 与事件循环；长任务走 worker；IPC listener 独立处理连接；暂不引入 Tokio 多线程业务模型。
- IPC：Rust `serde` DTO 为 schema 唯一真值源；生成并提交 Swift `Codable` 类型与契约样本；首切保留现有 wire 形状、方法名和载荷。
- 工具链：`swift build/test` 验证 App，`cargo build/test` 验证 Rust，仓库级 `scripts/build`、`scripts/test` 验证完整产品与跨语言契约。
- 首个 tracer bullet：单实例 socket、`status`/`quit`、schema drift 检查与 daemon 版本可观察性、诊断日志、App 启停与超时、Swift↔Rust 契约测试；首切不改变 wire envelope，也暂不迁移容器树。
- 初版基线（2026-11-15）：`swift test --package-path .` 通过，447 tests / 49 suites。
- 历史参考：旧 Rust 的最后一个完整快照位于提交 `74f361f`，`a55d5b5` 移入 archive，`ff164a4` 删除；其领域模型是旧滑动列，不可整体恢复，只复用经过审计的基础设施。
- 验证：采用 Coverage Ledger 记录每个现有 suite 的终态 owner 与替代证据；测试数量只作诊断快照。
- 命令分层：`scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test`、`test-system`、`build` 各自负责不同证据层。
- pre-commit：只检查账本完整性、同提交替代说明、IPC generated drift 与 hook 自测；完整 E2E/真机 probes 留给 `scripts/test`/CI。
- Rust crate 图：`spool-domain` 纯领域；`spool-config` Lua；`spool-ipc` 协议/传输；`spool-platform` Apple adapters；`spool-daemon`/`spool-cli` 为库；`spool-testkit` 仅测试；`spool` 为薄二进制。
- 模块纪律：每个 crate 一个窄 façade，依赖 DAG 固定，所有 crate `publish = false`；Apple framework 类型不得越过 `spool-platform`。
- Apple 平台生产化 Gate：当前 macOS 27 的 P0 AppKit/AX/SkyLight 真机探针已通过；最低支持版本固定为 macOS 27，不要求 macOS 14–26 兼容。
- 每次推进前先读本地图、`GLOSSARY.md` 与相关 ADR；ticket 名称是主要引用方式。
- Spec handoff：`ready-for-agent` 规格已发布到本 effort 目录的 `spec.md`。

## Decisions so far

- [锁定 Rust 迁移目的地与硬约束](issues/01-rust-migration-constraints.md): App 保持 Swift 外壳；其余模块最终 Rust 化；渐进切换、行为兼容、Lua 5.4.7、AppKit 主线程、Rust 侧 IPC schema、双工具链与生命周期首切片均已锁定。
- [盘点旧 Rust 实现中可复用的资产](issues/02-archived-rust-asset-inventory.md): 只复用 IPC 单实例/权限、主线程唤醒、AX/CG/SkyLight 薄桥、生命周期与探针经验；拒绝旧 Bevy/ECS、滑动列领域、postcard、LuaJIT 和旧 CLI。
- [确认无 Swift 业务库的 Apple 平台适配路径](issues/03-apple-platform-adapter-coverage.md): public Apple API 统一走 objc2 生态，Accessibility 用 objc2-application-services，SkyLight 用 Rust 动态 binding；平台生产化取决于 P0 真机探针。
- [确定 IPC schema 生成与兼容测试工具](issues/04-ipc-schema-codegen.md): Rust serde DTO 经固定版本 typeshare 生成单个 Swift Codable 文件，配手写兼容层、共享 Golden fixtures 与 drift check；首切不改 wire envelope。
- [真机执行 Apple 平台 P0 Go/No-Go 探针](issues/10-apple-platform-p0-probes.md): macOS 27 上 AppKit 事件、AX 读写/通知/超时与 SkyLight 符号/Space/constraints 均通过；完整证据见 [results](evidence/10-apple-p0/results.md)，macOS 14 运行态已被维护者移出范围。
- [定义跨语言覆盖账本与验收证据](issues/07-cross-language-acceptance-ledger.md): 447/49 基线进入契约账本；覆盖按 K/M/R/D/X 去向审计，数量仅作诊断；验证分为 fast/contract/e2e/system，并用顺序 parity 作为差分判据。
- [原型验证 Rust daemon 生命周期壳](issues/08-lifecycle-shell-prototype.md): Rust AppKit 主循环、UDS `status`/`quit`、单实例、stale socket 恢复、typeshare 契约与 Swift App 启停/超时均通过；可靠退出采用响应后 cleanup + `exit(0)`。
- [锁定最低 macOS 版本](issues/12-minimum-macos-version.md): 最低支持 macOS 27；后续实现将 `Package.swift` 从 `.v14` 提到 `.v27`，并同步更新 architecture-reset spec 中旧的最低版本事实。
- [确定迁移切片、切换与回滚](issues/05-migration-slices-cutover-rollback.md): 按生命周期 → 配置 → 只读平台/领域 → 写入命令 → 恢复 → UI/系统副作用 → 最终 cutover 推进；迁移期临时双变体共享 `flock`，完整 parity 后同集成批次切换并删除 Swift 非 App target，无运行时自动 fallback。
- [确定 Rust workspace 与平台接口边界](issues/06-rust-workspace-boundaries.md): domain/config/ipc/platform/daemon/cli/testkit/thin-spool 八 crate；主线程独占 EngineState；能力型 ports；Apple 类型限于 platform；全部 crate 不发布。
- [锁定最终切换与完成判据](issues/09-final-cutover-completion.md): 最终只保留 Swift App/AppCore/IPCClient；完整 parity、脚本、真机 smoke 与账本审计后，在同一集成分支切 Rust 并删除所有 Swift 非 App production target。

## Not yet specified

无未决架构决策。`/w-to-spec` 需要把七个迁移阶段展开为实现 ticket、填写 Coverage Ledger 的具体 suite 去向，并规定 scripts/workspace 的落地文件。

## Out of scope

- 重新设计用户可见行为或布局语义。
- 把 `init.lua` 改成 TOML/JSON，或切换到 LuaJIT。
- 恢复旧 Rust 实现的滑动列领域模型。
- 新增 `.app` 打包、公证、自动更新、launchd 安装或 Universal Binary 发布流程。
- 让菜单栏 App 直接链接 Rust 库并绕过 Local IPC。
- 支持或验证 macOS 14–26；最低支持版本固定为 macOS 27。相关 ticket 为 [在 macOS 14 复验 Apple P0 兼容门](issues/11-macos14-apple-p0-recheck.md)。
- 在最终 cutover 后长期维护 Swift/Rust 两套 daemon 或保留生产 backend selector。
- 向 crates.io 发布任何 Spool Rust crate；所有 crate 均 `publish = false`，本迁移不承担外部 API 兼容性。

- [Ticket 22 — Stand-in、截图与四态代理](issues/22-standins-capture-four-state.md): Rust 复用单一四态与 per-Space 生命周期，新增 AppKit stand-in、后台 ScreenCaptureKit worker、generation 失效保护与真实系统证据；实际 Space 切换与 F3 保留为明确证据边界。
- [Ticket 24 — 全局热键](issues/24-global-hotkeys.md): Rust 使用配置驱动的 session `CGEventTap`、精确 chord 匹配、消费与 local-monitor fallback；所有 action 复用 canonical RPC 命令入口，真机 probe 覆盖下游消费、恢复及无 App 的 daemon-only 操作。
