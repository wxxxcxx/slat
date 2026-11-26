# 配置文件可选：缺失时使用内置默认且永不自动创建

> **Status:** `resolved`

## 问题陈述

`load_startup` 在 `~/.config/spool/init.lua` 不存在时会写出一份默认配置
（`crates/spool-config/src/files.rs` 的 `write_bundled_default`）。用户没有要求创建文件，
却在自己的 home 目录里得到一个新文件；如果不小心删掉配置，下次启动又会悄悄长回来。

owner 决定：

> 我希望文件不存在，永远不生成。

## 决定

1. 配置路径不存在时，`load_startup` 直接使用内置 bundled default 运行，**不写盘**，
   只向 stderr 打一次信息级提示。
2. `spool config reset` 仍然写出默认文件：那是用户显式要求。
3. `spool config path` 与 `spool config check` 语义不变；`check` 在文件缺失时仍报
   `no config file at …`。
4. README 明确写出「配置文件可选、缺失时用内置默认、不会被自动创建」。

## 验收

- 缺失文件：配置加载成功、key bindings 为内置默认 41 条、路径与父目录都不存在。
- 已有合法文件：读取且不重写。
- 非法文件：整份回退到 bundled default，文件字节不变。
- `config reset`：备份旧文件并写出 bundled default；无旧文件时只创建目标文件。
- `config check` 缺失文件仍返回错误。

## 证据

确定性测试在 `crates/spool-config/src/files.rs`：
`startup_uses_bundled_defaults_without_creating_a_missing_file`、
`check_is_read_only_and_distinguishes_missing_and_invalid_files`、
`reset_backs_up_existing_bytes_and_writes_the_single_bundled_default`、
`reset_without_existing_config_creates_only_the_file`。
