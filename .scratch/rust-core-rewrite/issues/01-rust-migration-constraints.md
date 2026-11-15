# 01 — 锁定 Rust 迁移目的地与硬约束

Type: grilling
Status: resolved
Blocked by: —

## Question

这次 Rust 迁移的终点、语言边界、兼容契约、运行时模型、IPC 真值源、构建入口、发行范围与首个 tracer bullet 分别是什么？

## Answer

维护者通过两轮拷问确认：

1. 地图终点是一张没有待决架构问题的迁移地图，随后交给 `/w-to-spec`，不在探路阶段直接实现。
2. App 只保留菜单栏 UI、应用生命周期、拉起 daemon 与最小 IPC 客户端；`SpoolApp`、`SpoolAppCore` 可以继续使用 Swift。
3. 当前 App 以外的模块最终全部改为 Rust，包括 daemon、CLI、IPC 服务端、系统能力层、配置、容器树与 UI/Overlay 基础设施。
4. Rust daemon 可以使用 Rust bindings 和薄的 C/Objective-C FFI shim；shim 不得承载业务策略，非 App 生产路径最终不链接 Swift 业务库。
5. 采用渐进式 strangler，使用构建变体切换 Swift/Rust daemon；同一时刻只能运行一个 daemon。
6. 现有用户可见行为是兼容契约；语言迁移不附带产品语义重设计。
7. 首切保留现有 UDS 和 JSON-RPC 风格 wire 形状；后续通过版本/能力协商演进。
8. Rust `serde` DTO 是协议 schema 唯一真值源，Swift 客户端类型由它生成。
9. 配置继续使用 vendored Lua 5.4.7，保持 `init.lua`、沙箱和 All-or-Nothing Fallback。
10. AppKit 主线程拥有引擎状态、UI 和事件循环；长任务走 worker；IPC listener 独立处理连接；暂不引入 Tokio 多线程业务模型。
11. 保留 `swift build/test` 与新增 `cargo build/test`，再用仓库级 `scripts/build`、`scripts/test` 验证完整产品与跨语言契约。
12. 测试采用跨语言覆盖账本；只有等价 Rust 测试或端到端差分覆盖落地后才能删除 Swift 测试。
13. 本次迁移不新增 `.app` 打包、公证、自动更新或 Universal Binary 发布流程。
14. 首个 tracer bullet 是 Rust daemon 的协议与生命周期壳：单实例 socket、`status`/`quit`、schema 生成 drift 检查与 daemon 版本可观察性、诊断日志、App 启停/超时和 Swift↔Rust 契约测试；首切不改变 wire envelope。
15. 旧 Rust 实现只作为基础设施参考，不恢复其滑动列领域模型。
