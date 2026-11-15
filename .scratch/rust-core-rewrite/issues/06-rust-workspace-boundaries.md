# 06 — 确定 Rust workspace 与平台接口边界

Type: grilling
Status: resolved
Blocked by: 02, 03, 10

## Question

确定 `spool-domain`、`spool-platform`、`spool-config`、`spool-ipc`、`spool-daemon`、`spool-cli` 的最终职责、依赖方向、公开接口与测试替身边界。至少回答：

- 纯领域 core 如何保持零 Apple 依赖；
- AppKit 主线程对象和事件循环如何与领域状态通信；
- 平台端口按能力拆分还是按 API 家族拆分；
- 配置、IPC、日志、版本信息分别归哪层；
- daemon 与 CLI 是否共享同一个库 crate；
- 哪些 crate 可以独立发布或被其它 target 复用；
- 哪些接口必须保持 crate-private，避免形成浅模块。


## Answer

采用纯领域 core + 能力 adapter + 薄入口的 Rust workspace。

### Crate 图

- `spool-domain`：纯 Rust 容器树、布局、焦点、浮动、对账状态、命令语义和 port trait；不依赖任何其它 Spool crate、Apple API、Lua 或 IPC。
- `spool-config`：Lua 5.4.7 → domain 配置值；依赖 `spool-domain` + `mlua`。
- `spool-ipc`：serde DTO、方法名、UDS client/server；不依赖 domain/platform。
- `spool-platform`：AX/CG/SkyLight/AppKit/SCK adapter 与 OSLog；依赖 `spool-domain`，Apple framework 类型不得越过该 crate。
- `spool-daemon`：主线程 EngineState、生命周期、RPC 映射和 worker 接线；依赖 domain/config/platform/ipc。库 crate，不直接产出最终二进制。
- `spool-cli`：clap 命令面、config 子命令、IPC client、只读 status；依赖 domain/config/ipc 和 platform 的只读能力，不依赖 daemon。
- `spool-testkit`：不发布的 Fake ports、脚本化桌面世界和跨语言 parity harness；生产 crate 只通过 `dev-dependency` 使用。
- `spool`：极薄二进制，只依赖 daemon + cli，按 `run` 或 CLI 命令调度。

### 状态与线程

AppKit 主线程独占 `EngineState` 和所有 NSWindow/Overlay 对象，不使用 `Arc<Mutex<EngineState>>`。AX 事件在主 run loop 转成值；IPC listener、Capture 与截图 worker 只持有值和通道。IPC 请求在主线程执行命令后再回写 response。

### Port 能力

外部 seam 按能力划分：`WindowReading`、`DisplayAndSpaceReading`、`PointerReading`、`SpaceSwitching`、`WindowWriting`、`WindowObservation`、`Capture`、`DiagnosticsReporting`、`StandInPresenter`。`spool-platform` 内部可继续按 AX/CG/SkyLight/SCK 组织，但调用方只看能力接口。

### 横切归属

- 配置值类型归 `spool-domain`；文件路径、Lua 求值、备份/重置归 `spool-config`。
- 版本号由 workspace/package build info 注入 daemon 与 CLI，不建立只有常量的 crate。
- lifecycle/诊断字段归 `spool-daemon`；OSLog adapter 归 `spool-platform`。
- IPC envelope 与服务端传输归 `spool-ipc`；RPC method → domain command 映射归 `spool-daemon`。
- Swift App 只依赖生成的 Swift IPC 类型。

### 可见性与依赖纪律

- `domain` 不依赖任何 Spool crate；`config`/`platform` 只依赖 `domain` 与各自外部库；`ipc` 不依赖 domain/platform；`daemon` 可依赖 domain/config/platform/ipc；`cli` 不依赖 daemon；`spool` 只依赖 daemon + cli。
- 每个 crate 只暴露一个窄 façade；状态结构、AX 类型、dispatcher、worker 和内部 helper 全部 `pub(crate)`。
- 所有 crate `publish = false`；`spool-domain` 可独立测试，但不承诺外部稳定 API。

### 布局

```text
Cargo.toml                  # workspace only
crates/
  spool-domain/
  spool-config/
  spool-ipc/
  spool-platform/
  spool-daemon/
  spool-cli/
  spool-testkit/
  spool/
Sources/                    # existing Swift App
scripts/
fixtures/ipc/
```

根目录不创建同名 Cargo package，避免与 SwiftPM 根并存时职责混杂。
