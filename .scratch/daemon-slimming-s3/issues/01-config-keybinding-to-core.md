# 01: 配置与键位值类型/解析迁入 core（M03）

Status: ready-for-agent
Blocked by: none
Requires: none

**需要构建：** 把 `slat-platform-api/src/legacy/config.rs` 与 `legacy/keybinding/` 的纯值类型、默认值、解析规则（`HotkeyCommand::from_parts*`、`KeyChord::parse`、`HotkeyAction`、`KeyBindingTable`、`LayoutConfig` 及各类默认常量/配置子结构）迁入 `slat-core`，并搬上它们依赖的纯值 `KeyModifiers`、`SpaceSwitchAnimation`、`BackdropColor`/`PresentationColor`。`slat-config` 改为直接使用 core 类型进行校验/解析；API `legacy` 删除 config/keybinding 模块及对应导出，更新 daemon、macOS、system probe、CLI（如涉及）与测试到 core 类型。更新 `scripts/check-workspace` 的依赖、公开面与允许文件列表。旧测试随迁入 core，路径变化在 `.scratch/rust-core-rewrite/test-ledger.toml` 登记旧→新身份。不得改变默认值、解析错误文案或 CLI/配置行为。

- [ ] `rg -n 'mod config;|mod keybinding;' crates/slat-platform-api/src/legacy/mod.rs` 无输出；legacy 下不存在 config/keybinding 定义文件
- [ ] `cargo test -p slat-core -p slat-config --lib` 全部 `test result: ok`
- [ ] `cargo test --workspace` 退出 0
- [ ] `./scripts/check` 退出 0
- [ ] 旧测试身份（config/keybinding 迁入 core）已在 test-ledger 登记旧→新路径映射，未删除测试
- [ ] 独立提交，提交信息标注 `S3-01`；不修改 S3 其他 family 的实现文件（仅做必要的消费者 import 更新）
