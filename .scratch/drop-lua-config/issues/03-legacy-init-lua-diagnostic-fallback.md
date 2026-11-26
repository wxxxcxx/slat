# 03: 未迁移用户的 `init.lua` 诊断兜底

Status: ready-for-agent
Blocked by: 02（删除 Lua 前端、随包默认改 TOML，并移除过渡命令 `migrate`）
Requires: none

**需要构建：** 没赶上过渡版本、仍保留 `~/.config/spool/init.lua` 的用户，在启动 daemon 或运行任意 `config` 子命令时，会看到一条明确诊断：该 Lua 文件不再被读取、Lua 支持已移除、并指向迁移出路/文档。Spool 不读取、不覆盖、不删除该旧文件，也不因它阻止其它纯数据候选配置加载。

- [ ] 检测到用户配置目录里的 `init.lua` 时打印一次稳定诊断：说明 Lua 配置支持已移除、旧文件未被修改、并指向迁移文档或手动出路；命令移除后诊断文案不得再推荐已不存在的 `spool config migrate`。
- [ ] 诊断出现在 daemon 启动路径（`discover_user` / 启动加载）与 CLI 的 `config path/check/effective/reset` 路径，不重复刷屏。
- [ ] `init.lua` 不参与发现：它不阻止 `config.toml`/YAML/JSON 候选被选中；`config path` 第一行仍只打印选中的纯数据文件。
- [ ] 集成测试覆盖「只有 init.lua」与「init.lua + config.toml」两种目录：前者打印诊断且按无候选处理，后者打印诊断但选 TOML。
- [ ] 票内跑受影响 crate 测试与 `./scripts/check`；不跑真机。
