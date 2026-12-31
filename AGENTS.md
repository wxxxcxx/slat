# Agent Instructions: Slat

本文档为参与 Slat 项目的 AI Agent 提供开发规范与指引。`CLAUDE.md` 被 `.gitignore` 忽略、不随仓库分发；本地需要时创建一行 `@AGENTS.md` 即可让 Claude Code 读到本文件。

## 代码检索与分析

**先看工具的自我描述再动手**：`ast-grep` 有配套的 skill（结构查询、规则语法），serena 有 MCP 工具描述（语义查询、编辑）。按它们的说明选工具，比套用固定流程更准；下文的示例只是起点，不是必须遵守的顺序。

**不要整读大文件。** 这个仓库没有剩下哪个单独的大文件值得警惕，但没有哪个目录可以整读：`crates/` 现在有 680 个 `.rs` 文件、共 143,982 行，最大的单文件是 `crates/slat-daemon/src/engine_host/standins/space.rs`（499 行）；而 `crates/slat-daemon/src/engine_host/tests/` 一个目录就有 95 个文件、34,598 行（`crates/slat-daemon/src/engine_host` 整棵子树 158 个文件、49,439 行）。整读任何一个目录都会把上下文窗口吃光。先看骨架，再只读相关的那几个文件。

### 优先顺序（指引非禁令）

- **结构 / 形态查询**（某种写法出现在哪、某模式有几处）→ `ast-grep`：全仓亚秒级，不建索引不编译，`--json=stream` 后只取 `file:line`。
- **谁定义 / 谁引用 / 谁实现 / 改名** → serena（MCP，背后是 `rust-analyzer`）。仓库自带 `.mcp.json`，任何 Claude 会话进入本仓即有 serena（首次调用会弹 trust 确认，批准一次即可）。典型场景：
  - 改函数签名 / 改名之前，用 `find_referencing_symbols` 列出该符号的全部引用方，确认影响面再动手；
  - 排查「这个字段被谁写入 / 这个方法被谁调用」——引用查询按符号解析，不会撞字符串、注释里的同名字样；
  - trait 有多个实现时，用 `find_implementations` 找某 trait / trait 方法的所有实现；
  - 改名用 `rename_symbol`（引用感知）——纯文本替换会误伤同名局部变量、别的结构体同名字段和字符串里的同名字样（这个仓库 14.5 万行 Rust，撞名很常见）。

  具体示例：改 `apply_settled_preview_with_transitions` 的签名前，先对它跑引用查询——生产侧唯一调用方是 `crates/slat-platform-api/src/legacy/layout/settled/pass.rs:32` 里 `apply_settled_layout_with_transitions` 的末尾调用（`crates/slat-platform-api/src/legacy/layout/` 目录），影响面确认后再改。
- **纯文本**（字符串字面量、配置键、日志、文档）→ `rg`。

### ast-grep 用法示例（2026-11-29 在本仓 `crates/` 实测命中）

写 pattern 前先调用 `ast-grep` 技能（Skill）看规则语法；pattern 未命中就换 pattern，不要退回 `rg` 硬扫。

```shell
# 找函数定义（≈3600 命中）；方法函数加 &self 收窄（≈500）
ast-grep -p 'fn $NAME($$$PARAMS) $$$RET { $$$BODY }' -l rust crates/
ast-grep -p 'fn $NAME(&self, $$$PARAMS) $$$RET { $$$BODY }' -l rust crates/

# 找某 struct 的构造点：字面量构造写具体名（WindowFacts 命中 7）；::new 构造（≈3000）
ast-grep -p 'WindowFacts { $$$FIELDS }' -l rust crates/
ast-grep -p '$NAME::new($$$ARGS)' -l rust crates/

# 找调用点：宽 pattern 命中上万，只用于统计；定位具体符号把函数名写死（reconcile 命中 1）
ast-grep -p '$RECV.$METHOD($$$ARGS)' -l rust crates/
ast-grep -p 'reconcile($$$ARGS)' -l rust crates/

# 找 test 模块（≈80）；trait impl（≈180）
ast-grep -p 'mod $NAME { $$$BODY }' -l rust crates/
ast-grep -p 'impl $TRAIT for $TYPE { $$$BODY }' -l rust crates/
```

只要 `file:line` 清单时给命令加 `--json=stream`。

sed / 裸 `grep` 作为检索命令的旧禁令已撤除；它们在管道下游做文本过滤（`… | grep -c`、`… | sed 's/a/b/'`）仍然合法。

`.serena/` 缓存可达 10MB，本项目未跟踪它，别提交。

### 兜底

文本检索**优先 `rg` 而不是 `grep`**：`rg` 尊重 `.gitignore`（不扫 `target/`、`.build/`）、默认递归、输出带文件名行号；macOS 自带的 `grep` 是 BSD 版，行为和 GNU 不同。

serena 语义查询出现反常结果（明明存在的符号找不到、引用数明显不对）时，先核对它启动的语言服务器版本：

```shell
$ rustup which rust-analyzer --version   # 必须是 1.95.0，和 Cargo.toml 的 rust-version 一致
```

serena 启动 `rust-analyzer` 时优先走 rustup，其次才看 `PATH`（`solidlsp/language_servers/rust_analyzer.py`）。仓库根的 `rust-toolchain.toml` 已经把 rustup 钉在 1.95.0，正常情况下两边一致；对不上说明有环境绕过了它（`rustup override`、`RUSTUP_TOOLCHAIN` 环境变量，或 devshell 外的旧 shell）。

## Lint 与文件长度

两档 clippy 规则定义在根 `Cargo.toml` 的 `[workspace.lints.clippy]`（各 crate 经 `[lints] workspace = true` 继承），阈值在根 `clippy.toml`。

- **deny（阻止合入）**：`unwrap_used`、`expect_used`、`panic`、`todo`、`unimplemented`、`dbg_macro`、`print_stdout`、`print_stderr`、`lossy_float_literal`、`rest_pat_in_fully_bound_structs`。测试目标由 crate 根 `#![cfg_attr(test, allow(...))]` 放宽；个别生产豁免必须是带理由注释的 targeted allow（如 `slat-platform-macos` 的 Apple 框架契约 expect、`slat-system-probe` 诊断工具、`slat-cli` 的 `String` 渲染 sink）。
- **warn（advisory，不阻塞门禁）**：`cognitive_complexity`、`too_many_lines`、`too_many_arguments`、`type_complexity`、`struct_excessive_bools`、`similar_names`、`shadow_unrelated`。`scripts/check` 对这一组用 `-A` 豁免以保持门禁确定性；裸 `cargo clippy --workspace --all-targets` 仍会全部显示。命中就评估，能顺手修就修。

文件形状护栏在 `scripts/check-file-policy`（由 `scripts/check` 第一步调用），分三层：

- **生产 `.rs` 文件硬上限 500 行**，推荐 300 行。
- **纯测试 `.rs` 文件硬上限 1000 行**。判定按路径：文件路径含 `tests/` 段、文件名为 `tests.rs`、或文件名以 `_tests.rs` 结尾。放宽是因为测试体本身难拆，不是鼓励把生产代码搬进测试目录。
- **单行硬上限 120 字符**，推荐 100 字符（rustfmt `max_width = 100` 已固定在根 `rustfmt.toml`）。

存量超标文件记在 `scripts/file-length-baseline.txt` 与 `scripts/line-width-baseline.txt`（按文件记录），语义都是**只许收缩**——超过基线 FAIL，低于基线请顺手下调对应条目。推荐值是软约束：接近 300 行就该考虑拆分；适合拆分的文件即使不到 500 行也应拆（判断性规则，靠 review 把关，不做机械检查）。

**禁止新增数字后缀模块。** `crates/` 下任何文件名以 `_<数字>.rs` 结尾的新文件都直接 FAIL；`scripts/numbered-module-baseline.txt` 只登记清理前的存量（基线已清零，条目为 0），语义同样是**只许减少**：清理掉一个就从基线删一行，基线里文件已不存在的条目会打印 NOTE 要求移除。新文件请按语义命名（`space/moves.rs`、`rules/explain.rs`），实在要拆测试就按被测行为分文件，不要用 `_2`、`_3` 续号。护栏自测在 `scripts/test-file-policy`。

违规处理：deny 档修代码或带理由 targeted allow；warn 档评估后再改；文件长度、行宽与数字后缀模块以基线为准、只许收缩。

## Verification

迭代中只运行与改动直接相关的 crate / 模块测试，目标是秒级到十几秒反馈。例如：

```shell
cargo test -p slat-platform-api
cargo test -p slat-platform-macos
swift test --package-path . --filter <相关测试>
```

跨模块改动同时运行受影响的 package 及其直接下游测试。提交前，在最终代码树上运行一次完整确定性套件（不含真机测试）：

```shell
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/build
```

`test-e2e` 覆盖 Rust-only 真实 UDS/CLI 与 staged Swift App 菜单、自动启停和 3 秒超时；`test-system` 覆盖 fake 无法证明的 AX/CG/SkyLight/AppKit/ScreenCaptureKit 真机行为。

## Engineering rules

1. 探针与测试的配置走临时目录或显式传入路径，不依赖 `~/.config/slat/profiles.json`、`config.toml`。配置永不自动创建，依赖真实用户目录的测试在干净机器上必红（`RM-INPUT-001`）。
2. 单窗断言读 WindowServer bounds 与 live facts，不等共享快照发布。读不到记 `UNVERIFIED`（exit 2），不假 FAIL 也不静默通过；共享快照会因通知风暴整代丢弃（`warming`），拿它当单窗事实来源必然抖动。
3. 提交前 `cargo fmt --all`；票内提交只跑相关 crate，可用 `--no-verify`。本条收窄 `## Verification` 的提交门禁：全量（workspace / swift / `./scripts/check`）只在 spec 收尾提交时跑一次——护栏在合并点跑一次就够，票内全量既慢又贵。
4. 合并前 agent 自己 `git rebase main` 并重跑相关 crate 测试，把 rebase 结果与测试计数写进汇报；合入 main 由编排者做——冲突由写代码的人解决最便宜。
5. 失败必须可见：任何 `return` 掉未完成工作的路径要么重试、要么计入失败计数、要么给明确诊断；不静默跳过，也不把“没做到”报成成功。反例：`graceful_restore` 枚举失败时 `return 0`，quit 于是打印干净退出。

## 门禁与证据

`./scripts/check` 只跑结构性护栏（workspace 边界、测试台账、IPC schema、文档契约、runner 契约），**不运行 cargo / swift 测试**；它绿灯不代表测试通过，测试门禁见 `## Verification`。

票的完成度以 `.scratch/<feature>/` 同目录的 `evidence-NN.json`（及 `evidence.json`）为准；`Status:` 是给人和分诊看的注记，可能与现实不同步。

## 真机

启动产品用 `.build/product/slat run`（后台运行，日志重定向到 `/tmp`），不要启动 `SlatApp`。

桌面是独占资源：同一时刻只有一个 agent 做真机，其余只跑确定性测试。`./scripts/real-machine-regression run` 起跑前会 preflight——外部 daemon 占用 socket 时整轮 `BLOCKED`（exit 3）并落盘证据；Space 切换只由探针 case 级完成，runner 只记录不切换。只改少数模块时先 `run --dry-run --changed <base>` 看会选中哪些 case。细节见 `docs/agents/real-machine-regression.md`。

真机测试（`./scripts/test-system`、`./scripts/real-machine-regression`）只在用户显式要求时运行。Ticket 中的真机项标记为 `待人工验收` 并保持未勾选，不得写成通过；未运行的真实系统行为不能由 deterministic tests 替代。

修改 `slat-platform-macos` / 实现包、display/Space、窗口写入、输入/焦点、capture/stand-in、restore/lifecycle 或呈现规格后，读取 `docs/agents/real-machine-regression.md` 确认受影响 case，并将必需的真机项登记为 `待人工验收`。用户显式要求执行时，`desktop-disruptive` case 默认允许执行，`human-required` case 必须走 prepare/verify 并附证据。

修改桌面测试入口或 evidence 契约后，读取 `docs/agents/desktop-testing.md`；所有 desktop-disruptive 入口必须通过共享测试锁串行执行。

性能回归、输入延迟或持续 Dirty Mark 问题，先读 `docs/agents/performance-profiling.md`；必须同时记录 Slat profile、daemon CPU 和停止 daemon 后的 WindowServer 基线。

覆盖变化由 `.scratch/rust-core-rewrite/test-ledger.toml` 记录。当前账本 `phase = "complete"`，49 个 suite 全部 terminal；删除、合并或改名测试时，必须在同一提交更新账本并写明可执行替代 evidence。Swift 与 Rust 测试数量只作诊断，不是质量 KPI。pre-commit 由 `./scripts/install-pre-commit.sh` 安装；不要使用 `--no-verify` 绕过。

已知偶发（重跑即过，不要追）：`RM-WRITE-001`（`AXWindows` 超时）、`RM-PERF-003`（合成拖动未生效）、`RM-RECON-001`（manual reconcile 不收敛）。缺第二台显示器时 `RM-FOCUS-002`、`RM-DISPLAY-001/003/004` 记为 `BLOCKED`，属预期。

## Build

`swift build`、`swift test`、`cargo build --workspace` 与 `cargo test --workspace` 都在仓库根目录执行。完整产品构建使用 `./scripts/build`，它只构建 Swift `SlatApp` 与 Rust `slat`，并把最终一对外置于 `.build/product/`。`./scripts/test` 聚合 `test-fast`、`test-contract` 与 `test-e2e`；完整提交前验证以 Verification 节列出的不带真机的命令为准，真机系统 probes 使用 `./scripts/test-system`。

不要用 `swift build -c release` 验证改动，它比 debug 慢一个数量级且不增加证据。当前最低支持版本是 macOS 27，记录在 `Package.swift` 的 `platforms` 里；改动它必须同时更新 `.scratch/architecture-reset/spec.md` 中记录的事实。

## Agent skills

### Issue tracker

本仓库的 issue 与 spec 以 Markdown 文件存放在 `.scratch/` 下（本地 Markdown tracker）。See `docs/agents/issue-tracker.md`.

### Triage labels

五个规范分诊角色与 `Status:` 字符串同名：`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`。See `docs/agents/triage-labels.md`.

### Domain docs

单上下文（single-context）布局：仓库根目录 `GLOSSARY.md` 加 `docs/adr/`。See `docs/agents/domain.md`.

### Command flow

修改快捷键、RPC 命令、swap/move 语义、pointer interaction 或 interactive layout 前，读 `docs/agents/command-flow.md`。

### Commit workflow

提交 runtime 代码或修改 real-machine evidence 前，读 `docs/agents/commit-workflow.md`。

### Feature slices

实现跨 crate 或多层能力的 feature 前，读 `docs/agents/feature-slices.md`。Ticket 必须是用户可见的纵向切片；`Requires:` 指定的 environment profile 不可用时保持 blocked，不得把 deterministic tests 写成真机通过。连续 review 发现新的跨模块问题类时，停止打补丁并重新切片。

## 开发环境

工具链由 `flake.nix` + `direnv` 提供，不要用手装的方式补工具——换机器后手装的会失效。

```shell
$ direnv allow          # 每个 worktree 一次
$ nix develop           # 或依赖 direnv 自动进入；两者等价
```

`.envrc` 只有一行 `use flake`。进入 shell 时会打印 rust / ast-grep / typeshare 版本，并导出 `SDKROOT`（Swift 编译用 Xcode 的 SDK）。Swift 编译器本身**不来自 Nix**：Nix 只提供 Rust 与命令行工具，`swift` / `swiftc` 仍要求本机装了 Xcode 命令行工具（shell 会检测并提示）。

shellHook 还做了一件容易被忽略的事：把 `/usr/bin` 提到 `PATH` 最前、清掉 `NIX_LDFLAGS` 等变量。不这么做，rustc 会用 Nix 的 clang 包装器和 `-L/nix/store/...`（libiconv 等）去链接，产物就会依赖 nix store 的哈希路径——换机器或 `nix-collect-garbage` 后直接跑不起来。验证方法是 `otool -L target/debug/slat | grep -c "/nix/store"`，**必须是 0**。

| 工具 | 来源 | 版本锚点 |
| --- | --- | --- |
| `rustc` / `cargo` / `rustfmt` / `clippy` / `rust-analyzer` | rust-overlay，读 `rust-toolchain.toml` | `rust-toolchain.toml` 与 `Cargo.toml` 的 `rust-version` 必须一致；改版本时两处同步 |
| `typeshare` | nixpkgs | 必须恰好 `1.13.4`，由 `scripts/check-typeshare-version` 校验 |
| `python3` | nixpkgs | `scripts/*.py` 只用标准库 |
| `ast-grep`、`ripgrep`、`jq` | nixpkgs | 仅用于检索与结构分析，不参与构建 |
| `swift` / `swiftc` / `xcrun` | 本机 Xcode | `Package.swift` 的 `platforms`（macOS 27） |

不要在 shell 里 `cargo install typeshare-cli`：README 的该步骤是给没有 Nix 的环境写的，在 devshell 里会让 `check-typeshare-version` 看到错版本。rust 工具链同理，`rustup override` 会盖掉 flake 的固定版本。

## Architecture（背景）

Rust 是唯一的非 App production 实现：`slat` 同时是 daemon 与 CLI 入口，窗口引擎、Local IPC server、纯数据配置（JSON/TOML/YAML）、Apple platform adapters、全局热键、对账和恢复全部位于 `crates/`。

目标分层（`slat-domain` 已删除；遗留模块暂存 `slat-platform-api::legacy`，09 继续归位）：`slat-core` 是纯协议与纯决策（`WorldFacts`/`Effect`/`Command`、chain/spine、known_spaces、rules、floating 分类、布局目标；尺寸约束以绑定性 `SizeConstraints` 进入 `WindowFacts`，`Effect::Place { id, frame, slot }` 的 `frame` 由 core 算达成位置）；`slat-platform-api` 只依赖 core，暴露 `Platform`（观察、单窗原语、Space、热键、输入、`advance(now)`/`next_deadline()`、能力与权限）与 `Presentation`（语义呈现意图）trait 及不透明 `PlatformWindow`；`slat-engine` 依赖 core + platform-api，持有每 tick 派生的 `DesiredState`、收敛台账、写入停稳确认器、动画时间线与插值数学，入口为同帧 `observe → core → converge`；`slat-platform-macos` 是实现包（原语实现 + 呈现策略：替身/三态载体、StandInHost、截图缓存、stand-in controls、backdrop/overlay/toast、视觉常量、键码表全部在实现包内部，`primitives/` 与 `presentation/` 单向依赖）；`slat-daemon` 只做编排、IPC、快捷键/restore 分发与私有 `WindowIdentityRegistry`（唯一 `LogicalWindowId <-> PlatformWindow` 翻译者），不依赖 macos 实现包；`crates/slat` 装配实现包。单 tick 是唯一调度器，所有子系统定时器都是其 deadline，不存在独立定时器或阻塞等待。诊断按 `com.slat` subsystem 的 `engine` / `desktop` / `capture` / `ipc` / `diagnostics` / `standin-space` category 分层。

Swift Package 只允许四个 target：`SlatApp`、`SlatAppCore`、`SlatIPCClient`、`SlatAppCoreTests`。App 只能通过 Local IPC 驱动 Rust daemon；`SlatIPCClient` 只保留 typeshare DTO、`RPCValue`、socket helper 与 client。不要恢复 Swift daemon、CLI、server、业务引擎、旧业务 DTO、Swift/Rust backend selector 或运行时 fallback。

App 退出时只能对本 App 拉起的 daemon 发送带 30 秒 timeout 的 `.quit` RPC；发现的外部 daemon 必须继续运行。禁止用 `Process.terminate()`/SIGTERM 代替 Local IPC 停止 App-owned daemon。

`scripts/check-workspace` 是这套边界的机械 guard：Cargo DAG、`publish = false`、Apple token/`unsafe` 隔离、Swift target/product/source-root 集合与已删除目录都会检查。改动边界时必须在同一提交同步 guard。

`slat-testkit` 提供共享 fake ports、scripted desktop 与 parity harness，只允许作为 dev-dependency。`slat-status` 同时暴露 `version` 与 `schema = slat-rpc-v1`，CLI `slat status` 合并显示显示器、Space、权限与窗口事实。
