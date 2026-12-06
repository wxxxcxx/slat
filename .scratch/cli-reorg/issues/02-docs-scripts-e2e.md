# 02: 文档、脚本与 E2E 同步到新命令结构

**需要构建：** 用户读 `README.md` 看到的帮助文本与 `spool --help` 逐字一致；读 `docs/agents/command-flow.md` 能看到 `action`/`daemon`/`status`/`config`/`rpc`/`toggle`/`rescue` 的命令流与统一的退出码约定；`./scripts/test-e2e` 在新结构下全绿并把「所有 daemon 命令连不上即退出 `1`」写成断言；真机脚本里的 `spool quit` 提示与 `spool run` 进程匹配改用新写法。

**阻塞于：** 01「clap 解析树、三层命令与统一退出码」

**状态：** ready-for-agent

**依据：** `.scratch/cli-reorg/spec.md`

- [ ] `README.md` 的帮助副本替换为 `spool --help`、`spool action --help` 与 `spool daemon --help` 的实际输出；正文里所有旧写法（`spool focus`、`spool swap`、`spool quit`、`spool rpc`、`spool toggle`、`spool layout`、`spool reconcile`、`spool toggleFloating` 等）改为新写法
- [ ] `docs/agents/command-flow.md`：现有小节的命令写法改为新结构；补齐 `config`、`status`、`rescue`、`spool daemon quit|toggle`、`spool action rpc`、`--help`/`--version` 的命令流小节；新增「CLI 参数解析与退出码」小节（帮助/版本 `0`、成功 `0`、用法错误 `1`、连不上 daemon `1`）；删除「`spool rescue` is unchanged」这类与现状相反的表述
- [ ] `scripts/test-e2e.py`：全部子命令调用改为新写法；`:884-886` 附近「CLI 子命令名 == RPC method 名」改为比较 `action` 之后的动词；`:1209` 附近「daemon 缺失」退出码矩阵改为所有 `action`/`daemon` 命令期望 `1`；已删除的旧顶层写法断言为退出 `1`
- [ ] `scripts/real-machine-regression` 与 `scripts/test-real-machine-preflight.py`：`spool quit` 提示文案改为 `spool daemon quit`，`spool run` 进程匹配与 `config effective` 记录保持有效
- [ ] `scripts/measure-appeared-fast-path.py` 与 `scripts/cleanup-system-probes` 里的 `spool quit` / `spool rpc quit` 改为新写法
- [ ] `crates/spool/tests/config_cli/support.rs` 的 `CONFIG_USAGE` 与实现逐字一致；`crates/spool/tests/lifecycle_process.rs` 的 RPC `status`/`quit` 调用保持有效
- [ ] `./scripts/test-e2e` 全绿；`cargo test -p spool` 全绿；`./scripts/check` 全绿
- [ ] 未修改 `crates/spool-cli` 的解析树与命令语义、`crates/spool-daemon`、`crates/spool-platform`、`Sources/`、`Tests/` 与 `.scratch/cli-reorg/spec.md`
