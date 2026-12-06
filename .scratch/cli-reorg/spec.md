# CLI 命令分层（`action` / `daemon` / 原生顶层）与 clap v4 引入

> **Status:** ready-for-agent
> **来源：** Item #149（owner 第 1、2 轮共 8 项拍板，见文末「拍板记录」）
> **前置阅读：** `docs/agents/command-flow.md`、`GLOSSARY.md`、`AGENTS.md`（`## Verification` 与 `scripts/check-workspace` 的边界条款）、`docs/agents/real-machine-regression.md`

## 问题陈述

`spool` CLI 是唯一的人机入口，当前结构有三个用户可见问题：

1. **两类命令混在顶层**：21 个顶层拼写里，17 个必须连 daemon（`focus`/`swap`/`tree`/`space`/`display`/`floating`/`move`/`resize`/`toggle`/`toggleFloating`/`layout`/`reconcile`/`rescue`/`quit`/`rpc` + `rules explain`/`rules undo`），4 组本地可独立完成（`run`/`help`/`version`/`config`/`rules list`）。`--help` 无法按「是否需要 daemon」分组，用户无从判断哪条命令离线可用。
2. **连不上 daemon 时退出码自相矛盾**：11 条命令返回 `0`、7 条返回 `1`，E2E 已把这个差异写成断言（`scripts/test-e2e.py:1209`）。同一类失败对脚本给出两种信号，违反 AGENTS.md「失败必须可见」。
3. **解析是零依赖手写 `match`**：每个子命令各自 `args.first()`/`args.len()`/`matches!`，用法串内联为常量，帮助文本与校验逻辑分散在 35 个文件里；`--help` 全文被 `README.md:59-100` 逐字复制，任何改动都要两处同步。

## 解决方案

把 CLI 分成三层，并换成 clap v4（derive）做唯一解析入口：

1. **顶层原生指令**（不依赖 daemon 的默认路径）：
   `spool run`、`spool --help|-h|help`、`spool --version|-v|version`、`spool status [--windows] [--json]`、`spool config <path|check|effective|reset|show>`、`spool rules list`、`spool rescue [--standalone]`。
2. **`spool action <cmd>`：daemon 交互动作**（窗口/布局/规则操作）：
   `focus`、`swap`、`tree`、`space`、`display`、`floating`、`move`、`resize`、`layout`、`reconcile`、`toggleFloating`、`rules explain|undo`、`rpc`。
3. **`spool daemon <quit|toggle>`：daemon 生命周期与控制开关**。
   （`status` 因默认路径可离线完成而留在顶层；`rpc` 本质是动作透传，进 `action`。两者不重复出现。）

统一约定：

- **双模式按默认行为归类**：`status`、`rescue`、`rules list` 留顶层；`rules explain|undo` 进 `action`。`rescue` 保持已合入的双模式语义（默认连 daemon，仅 `is_daemon_unreachable()` 时自动回退本地；`Timeout`/`Protocol`/`PermissionDenied` 不回退并退出 `1`）。
- **退出码**：需要 daemon 的命令（全部 `spool action` + `spool daemon`）在连不上时一律退出 `1` 并打印同一句诊断（含 socket 路径与「启动 `spool run`」提示）；用法错误一律 `1`；帮助/版本 `0`；成功 `0`。clap 原生的用法错误退出码 `2` 必须映射为 `1`。
- **不留历史别名**：旧写法（`spool focus`、`spool quit`、`spool rpc`…）直接消失，不同时保留两层拼写。
- **引导不变**：`spool` 无参数仍等于 `spool run`；`spool-cli` 的 façade 仍是唯一的 `pub fn run(args: &[String]) -> i32`，`main` 仍做 `as u8` 截断。
- **不变量**：RPC 方法名与 wire 载荷不变；`run` 的启动语义不变；Swift App 只用 `["run"]` + RPC，因此不受影响。

## 用户故事

1. 作为一个脚本作者，我想让所有 daemon 动作共享 `spool action` 前缀，以便一眼区分哪些命令需要运行中的 daemon。
2. 作为一个脚本作者，我想让任何连不上 daemon 的命令都退出 `1` 并给出同一句诊断，以便 `set -e` 下的行为可预测。
3. 作为一个用户，我想让 `spool --help` 按「原生指令 / daemon 动作 / daemon 控制」分组展示，以便第一次使用就知道从哪条开始。
4. 作为一个用户，我想让 `spool action --help` 列出全部窗口与布局动作，而不必记住 13 个动词。
5. 作为一个用户，我想让 `spool action space move next --follow --help` 这类深层子命令也返回 `0` 并打印该层帮助。
6. 作为一个用户，我想让用法错误（缺参数、多余参数、非法值）退出 `1` 并打印出错的那一层用法，以便复制修正。
7. 作为一个用户，我想让 `spool daemon quit` / `spool daemon toggle` 收拢控制类命令，以便窗口动作列表保持纯粹。
8. 作为一个用户，我想让 `spool status`、`spool rescue`、`spool config` 继续顶层可用，以便 daemon 没起来时也能排查与救援。
9. 作为一个用户，我想让 `spool rules list` 保持离线可用、`spool action rules explain|undo` 走 daemon，以便规则排查不依赖 daemon 就能开始。
10. 作为一个维护者，我想让全部参数定义集中在一处 clap derive 结构里，以便新增命令只改一个文件。
11. 作为一个维护者，我想让 `README.md` 的帮助副本与 `spool --help` 输出逐字一致，以便不再有两份漂移的真相。
12. 作为一个维护者，我想让 `command-flow.md` 补齐 `action`/`daemon`/`status`/`config`/`rpc`/`toggle`/`rescue` 的命令流与退出码约定，以便后来的 agent 不必再读源码推断。
13. 作为一个维护者，我想让 `scripts/check-workspace` 的依赖白名单在同一次提交里放行 clap，以便护栏继续是唯一的事实来源。

## 实现决策

- **新模块 `spool-cli/src/cli.rs`**：全部 clap derive 定义（`Cli` 顶层、`ActionCommand`、`DaemonCommand` 与各动词的强类型参数结构）。所有类型保持 `pub(crate)` 或无可见性限定，满足 `scripts/check-workspace` 的 `PUBLIC_DECLARATION`（façade 之外不得出现 `pub` 项）。`commands/` 各模块只消费已解析的类型，不再读 `&[String]`。
- **错误映射**：`Cli::try_parse_from`；`ErrorKind::DisplayHelp | DisplayVersion` → 打印到 stdout、退出 `0`；其余 `clap::ErrorKind` → 打印到 stderr、退出 `1`。禁止让 clap 直接 `exit(2)`。
- **帮助分组**：顶层与 `action`/`daemon` 各自给出 `about`/`long_about`；不依赖外部文档生成帮助文本。
- **统一诊断**：单一常量（含 `SPOOL_SOCKET_PATH` 或默认 `/tmp/spool.sock` 与 `spool run` 提示），由 `action`/`daemon` 的公共调用壳统一打印。
- **守护脚本同提交更新**：`scripts/check-workspace` 的 `EXPECTED_DEPS["spool-cli"]` 精确集合加入 `clap`（`normal`），并保持「集合相等 + `publish = []`」语义；`EXPECTED_PUBLIC_FACADE["spool-cli"]` 与 `EXPECTED_PUBLIC_FACADE["spool"]` 不变。
- **E2E 断言改写**：`scripts/test-e2e.py:884-886` 的「CLI 子命令名 == RPC method 名」在 `action` 前缀下改为比较 `action` 之后的动词；`:1209` 的退出码矩阵改为「所有 `action`/`daemon` 命令期望 `1`」。
- **依赖面**：只引入 `clap`（v4，`derive` feature），不引入其他 CLI 库；`clap` 在 workspace 依赖中登记一次，`spool-cli` 引用 workspace 版本。

## 测试决策

- **只测外部行为**：`crates/spool-cli/src/tests.rs` 保持既有风格（调用 `run(&args)`，断言退出码与关键输出），新增/重写覆盖：顶层分组帮助、`action`/`daemon` 的层级帮助、深层 `--help` 返回 `0`、用法错误返回 `1`、未知命令返回 `1`、`status`/`rules list`/`config` 仍离线可用。
- **退出码断言集中在 E2E**：`scripts/test-e2e.py` 的退出码矩阵与「连不上 daemon」矩阵是唯一外部行为断言，不在 CLI 单测里重复真实 socket。
- **用法串常量同步**：`crates/spool/tests/config_cli/support.rs` 的 `CONFIG_USAGE` 与实现逐字对应，改 usage 文本必须同步该常量。
- **先例**：沿用 `crates/spool/tests/lifecycle_process.rs`（真实二进制 + 临时 socket）与 `config_cli/*`（真实二进制 + 临时 home）的集成方式，不新增 testkit seam。
- **无真机项**：CLI 解析与退出码不进入 `docs/agents/real-machine-regression.md` 的 case 清单。

## 不在范围内

- 不改任何 RPC 方法名、参数或 wire 载荷；不改 daemon 侧命令语义。
- 不改 `spool run` 的启动路径、`main.rs` 的 `run`/无参数分支。
- 不改 `rescue` 已定稿的双模式、回退与退出码语义（只改它所在的层级）。
- 不改 Swift `Sources/`、`Tests/`（它们不调用 CLI 子命令）。
- 不保留旧写法别名，不做弃用期。
- 不在本 spec 的自动实现票中执行真机操作。

## 拍板记录（owner，Item #149）

- 第 1 轮：显式 `spool action <cmd>` 分层；直接切新结构、不留历史别名；引入 clap v4（derive）；实现等 Item #146 合入 `main` 后动工（已完成：`fc356381`）。
- 第 2 轮：双模式按默认行为归类（`status`/`rescue` 顶层，`rules explain|undo` 进 `action`，`rules list` 顶层）；连不上 daemon 一律退出 `1` + 统一诊断；`quit`/`toggle` 收进 `spool daemon`，`rpc` 进 `spool action`，`status` 留顶层（以第 1 项为准）；`README`/`command-flow.md`/真机脚本同步更新并作为验收项。

## 票拆分

1. `issues/01-cli-taxonomy-clap.md` — clap v4 解析树 + 三层命令 + 统一退出码 + 护栏与 CLI 测试。无阻塞。
2. `issues/02-docs-scripts-e2e.md` — README / `command-flow.md` / 真机脚本 / E2E / 集成测试用法串同步。阻塞于票 01。
