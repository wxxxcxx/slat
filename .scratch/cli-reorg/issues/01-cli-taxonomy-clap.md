# 01: clap 解析树、三层命令与统一退出码

**需要构建：** 用户运行 `spool --help` 时看到「原生指令 / daemon 动作 / daemon 控制」三组命令；所有窗口与布局动作在 `spool action <cmd>` 下可用，`spool daemon quit|toggle` 控制 daemon；任何需要 daemon 的命令在 daemon 未运行时退出 `1` 并打印同一句诊断；用法错误一律退出 `1`。`spool`、`spool run`、`spool status`、`spool rescue`、`spool config`、`spool rules list` 的行为与输出保持不变。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

**依据：** `.scratch/cli-reorg/spec.md`

- [ ] `crates/spool-cli` 新增唯一的 clap v4 derive 解析树（顶层 / `action` / `daemon`），`commands/` 各模块只消费已解析类型；`spool-cli` 对外仍只有 `pub fn run(args: &[String]) -> i32`，`crates/spool` 仍不暴露任何 `pub` 项
- [ ] 顶层保留：`run`（经 `crates/spool/src/main.rs`）、`help`/`--help`/`-h`、`version`/`--version`/`-v`、`status [--windows] [--json]`、`config <path|check|effective|reset|show>`、`rules list`、`rescue [--standalone]`
- [ ] `spool action` 包含：`focus`、`swap`、`tree`、`space`、`display`、`floating`、`move`、`resize`、`layout`、`reconcile`、`toggleFloating`、`rules explain|undo`、`rpc`，各动词的参数、别名与 `--json`/`--follow`/`--format` 等标志与现状逐项一致
- [ ] `spool daemon` 包含 `quit` 与 `toggle`，均为无参
- [ ] 旧顶层写法（`spool focus`、`spool quit`、`spool rpc` 等）不再被识别，按未知命令退出 `1`
- [ ] 所有 `spool action …` 与 `spool daemon …` 在连不上 daemon 时退出 `1`，并打印同一句诊断（含 socket 路径与启动 `spool run` 的提示）；`rescue` 的默认连 daemon / 仅 `is_daemon_unreachable()` 回退 / 其余错误退出 `1` 语义不变
- [ ] clap 的 `DisplayHelp`/`DisplayVersion` 打印到 stdout 并退出 `0`（含 `spool action space move next --follow --help` 这类深层写法）；其余 clap 错误打印到 stderr 并退出 `1`，进程不会以 `2` 退出
- [ ] `spool` 无参数仍启动 daemon；`spool-cli` 库在无参数时仍默认 `status`
- [ ] `scripts/check-workspace` 的 `EXPECTED_DEPS["spool-cli"]` 精确集合加入 `clap`，集合相等与 `publish = []` 语义不变；`clap` 只在根 `Cargo.toml` 的 `[workspace.dependencies]` 登记一次并启用 `derive` feature
- [ ] `cargo test -p spool-cli -p spool` 全绿，覆盖：三层帮助、深层 `--help` 退出 `0`、用法错误退出 `1`、未知旧写法退出 `1`、`status`/`rules list`/`config` 离线可用
- [ ] `./scripts/check` 全绿；未修改 `scripts/test-e2e.py`、`README.md`、`docs/`、`crates/spool-daemon`、`crates/spool-platform` 与 `.scratch/cli-reorg/spec.md`
