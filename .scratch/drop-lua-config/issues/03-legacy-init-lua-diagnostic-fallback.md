# 03: 未迁移用户的 `init.lua` 诊断兜底

Status: ready-for-agent
Blocked by: 02（删除 Lua 前端、随包默认改 TOML，并移除过渡命令 `migrate`）
Requires: none

**需要构建：** 没赶上过渡版本、仍保留 `~/.config/spool/init.lua` 的用户，在启动 daemon 或运行任意 `config` 子命令时，会看到一条明确诊断：该 Lua 文件不再被读取、Lua 支持已移除、并指向迁移出路/文档。Spool 不读取、不覆盖、不删除该旧文件，也不因它阻止其它纯数据候选配置加载。

- [x] 检测到用户配置目录里的 `init.lua` 时打印一次稳定诊断：说明 Lua 配置支持已移除、旧文件未被修改、并指向迁移文档或手动出路；命令移除后诊断文案不得再推荐已不存在的 `spool config migrate`。
- [x] 诊断出现在 daemon 启动路径（`discover_user` / 启动加载）与 CLI 的 `config path/check/effective/reset` 路径，不重复刷屏。
- [x] `init.lua` 不参与发现：它不阻止 `config.toml`/YAML/JSON 候选被选中；`config path` 第一行仍只打印选中的纯数据文件。
- [x] 集成测试覆盖「只有 init.lua」与「init.lua + config.toml」两种目录：前者打印诊断且按无候选处理，后者打印诊断但选 TOML。
- [x] 票内跑受影响 crate 测试与 `./scripts/check`；不跑真机。

## Answer

`discover()` 记录用户配置目录中的 `init.lua` 是否存在（`ConfigDiscovery::legacy_init_lua`），只做存在性检查、不读不写；它不进入候选列表。CLI 的 `config path/check/effective/reset` 在入口处统一调用一次 `report_discovery`；daemon 的 `SPOOL_CONFIG_PATH` 默认分支（`discover_user` / 启动加载）同样调用一次。`rules list` 也复用同一发现诊断。诊断文案说明 Lua 支持已移除、文件未被读取或修改，并指向 `spool config show --format toml` 作为手写迁移起点；不再推荐已删除的 `config migrate`。

验证（2026-11-27，deterministic，无真机）：`cargo test -p spool-config`（83 passed）、`cargo test -p spool-cli`（57 passed）、`cargo test -p spool-daemon`（527 passed）、`cargo test -p spool`（三个集成 test target 共 15 passed）、`./scripts/check`（exit 0）、`cargo fmt --all`、`git diff --check`。新增 unit test `files::tests::legacy_init_lua_is_detected_without_joining_discovery`、进程级 daemon 启动测试 `lifecycle_process.rs::daemon_start_reports_a_legacy_init_lua_once_without_reading_or_rewriting_it`，并扩展 `config_cli.rs::legacy_init_lua_is_ignored_by_every_config_command` 覆盖四条 CLI 路径与两种目录形态。`Status:` 保持 `ready-for-agent` 待 coordinator review；无 `Requires:` profile，不需要 evidence JSON。
