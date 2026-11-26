# 02: 旧 `init.lua` 的明确不兼容诊断与迁移出路

Status: ready-for-agent
Blocked by: 01（删除 Lua 前端，随包默认与文件发现改用 TOML）
Requires: none

**需要构建：** 一个仍保留 `~/.config/spool/init.lua` 的升级用户，在启动 daemon 或运行任意 `config` 子命令时，会看到一条明确、可执行的提示：Lua 配置已移除，请改用 `config.toml`；Spool 不读取该旧文件、不覆盖它、也不因它停止加载其它候选配置。用户照提示可以在不写转换器的情况下完成迁移。

- [ ] 检测到用户配置目录里的 `init.lua` 时打印一次稳定诊断：`spool: Lua config support removed; migrate to ~/.config/spool/config.toml (see 'spool config show > ~/.config/spool/config.toml')`。
- [ ] 诊断出现在 daemon 启动路径（`discover_user` / 启动加载）与 CLI 的 `config path/check/effective/reset` 路径，不重复刷屏。
- [ ] `init.lua` 不参与发现：它不阻止 `config.toml`/YAML/JSON 候选被选中；`config path` 第一行仍只打印选中的纯数据文件。
- [ ] 不实现自动迁移工具、不解析旧 Lua 内容、不删除/改写用户的 `init.lua`；`config reset` 仍只写 `config.toml` 并备份已有默认文件。
- [ ] 集成测试覆盖「只有 init.lua」与「init.lua + config.toml」两种目录：前者打印诊断且按无候选处理，后者打印诊断但选 TOML。
- [ ] 票内跑受影响 crate 测试与 `./scripts/check`；不跑真机。
