# 01: 配置与键位值类型/解析迁入 core（M03）

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 把 `slat-platform-api/src/legacy/config.rs` 与 `legacy/keybinding/` 的纯值类型、默认值、解析规则（`HotkeyCommand::from_parts*`、`KeyChord::parse`、`HotkeyAction`、`KeyBindingTable`、`LayoutConfig` 及各类默认常量/配置子结构）迁入 `slat-core`，并搬上它们依赖的纯值 `KeyModifiers`、`SpaceSwitchAnimation`、`BackdropColor`/`PresentationColor`。`slat-config` 改为直接使用 core 类型进行校验/解析；API `legacy` 删除 config/keybinding 模块及对应导出，更新 daemon、macOS、system probe、CLI（如涉及）与测试到 core 类型。更新 `scripts/check-workspace` 的依赖、公开面与允许文件列表。旧测试随迁入 core，路径变化在 `.scratch/rust-core-rewrite/test-ledger.toml` 登记旧→新身份。不得改变默认值、解析错误文案或 CLI/配置行为。

- [x] `rg -n 'mod config;|mod keybinding;' crates/slat-platform-api/src/legacy/mod.rs` 无输出；legacy 下不存在 config/keybinding 定义文件
- [x] `cargo test -p slat-core -p slat-config --lib` 全部 `test result: ok`
- [x] `cargo test --workspace` 退出 0
- [x] `./scripts/check` 退出 0
- [x] 旧测试身份（config/keybinding 迁入 core）已在 test-ledger 登记旧→新路径映射，未删除测试
- [x] 独立提交，提交信息标注 `S3-01`；不修改 S3 其他 family 的实现文件（仅做必要的消费者 import 更新）

## Answer

- 实现 commit：`9c7b85a1`（S3-01: move config and keybinding values to slat-core）；评审修复 commit：`39bf6958`（收窄 core 零时钟守卫 allowlist，并清理 legacy 残留导出与消费者直接引用）。
- 将 `config`/`keybinding` 的纯值类型、默认值、解析规则与 `KeyModifiers`/`SpaceSwitchAnimation`/颜色纯值迁入 `slat-core`；`slat-config` 直接消费 core 类型；删除 `legacy/config.rs` 与 `legacy/keybinding/` 及导出；daemon/macOS/system-probe/CLI 更新为直接引用 core；旧测试迁移身份登记在 `.scratch/rust-core-rewrite/test-ledger.toml`。
- 验收输出：
  - `rg -n 'mod config;|mod keybinding;' crates/slat-platform-api/src/legacy/mod.rs` → 无输出（rc=1）；`legacy/config.rs`、`legacy/keybinding/` 不存在。
  - `cargo test -p slat-core -p slat-config --lib` 在最终 workspace run 中通过（slat-core 230、slat-config 99，0 failed）。
  - `cargo test --workspace` 退出 0；`./scripts/check` 退出 0。
- 旧测试随迁移入 core，ledger 映射完整，无静默删除。

### 最终验收（runtime commit `39bf6958`，worktree clean）

- `cargo test -p slat-core -p slat-engine --lib`：`test result: ok. 230 passed; 0 failed`（slat-core），`test result: ok. 57 passed; 0 failed`（slat-engine）。
- `cargo test --workspace`：退出 0；所有 `test result: ok`，0 failed（slat-core 230、slat-platform-api 313、slat-daemon 936、slat-engine 57、slat-config 99、slat-platform-macos 487、slat-system-probe 96 等）。
- `./scripts/check`：退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。
- 真机 `./scripts/real-machine-regression run --suite core --json`：run `20270101T142007-27787`，commit `39bf69582ff5a839eca78c6014dc15e483e279bc`，`dirty: false`，`18 PASS / 0 FAIL / 9 BLOCKED`（suite 状态 `BLOCKED`、退出码 3，与 `2bad9479` 基线 `20270101T025248-72443` 的 18 PASS / 0 FAIL / 9 BLOCKED 一致）。9 个 BLOCKED 为单显示器/单 user Space 环境限制（RM-FOCUS-002、RM-SPACE-002、RM-SPACE-003、RM-RULES-001/004/005、RM-DISPLAY-001/003/004），不写成 PASS。
