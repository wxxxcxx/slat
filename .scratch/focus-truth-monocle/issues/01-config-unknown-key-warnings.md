# 01: 未知配置键全仓降级为警告，并新增 focusRing 配置段

**需要构建：** 用户升级后，配置文件里任何层级的多余键都不再让整份配置回退默认值——`spool config check` 打印带键路径的警告并以 `0` 退出，daemon 启动时把同样的警告打到 stderr，配置照常生效；已知键的值与类型仍然严格校验并在错误时报错。旧的 `backdrop.focus` 键自然落到「未知键 → 警告」，新的 `focusRing = { enabled, color, durationMs }` 段可开关焦点环、换颜色、改时长，默认 `true` / `"accent"` / `380`。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

**依据：** `.scratch/focus-truth-monocle/spec.md` §实现决策 A

- [x] 校验器在任何层级遇到未知键时不再返回错误，而是把「键路径 + 来源文件」收集成警告；配置照常加载
- [x] 已知键的值/类型错误仍返回错误并整份回退默认值（行为不变）
- [x] 警告有统一出口：`spool config check` 打印全部警告、退出码 `0`（仅当存在值/类型错误时非零）；daemon 启动路径把警告打到 stderr（stdout 仍归 daemon）
- [x] 只做解析与校验层：`backdrop.focus` 的字段与校验条目**留给票 02**（呈现规格还引用它，本票删会破编译）；本票只需保证「未知键 → 警告」这条通用路径成立
  - 落地说明：`backdrop.focus` 仍是已知键（值仍严格校验），其**内部**未知子键已走通用「未知键 → 警告」；票 02 删掉 `focus` 字段与校验条目后，`backdrop.focus` 本身自然落入同一条路径。
- [x] 新增 `focusRing` 段：`enabled`（默认 `true`）、`color`（默认 `"accent"`，支持语义色与 `#RRGGBB[AA]`）、`durationMs`（默认 `380`，非负整数）；`default.toml` 与注释同步
  - `focusRing.color` 拒绝 `"none"`（关闭请用 `enabled = false`）。
- [x] 三份同类测试覆盖：各层级未知键（顶层、`backdrop`、`keys[]`、`rules`）都只警告、`backdrop.focus` 只警告、`focusRing` 三种取值的解析与默认值、已知键值错误仍报错
  - 落地面：`crates/spool-config/src/parse/tests/unknown_keys.rs`、`crates/spool-config/src/files/tests.rs`（启动路径 + bundled default）、`crates/spool-config/src/parse/tests/formats_and_errors.rs`（三前端各一）、`crates/spool/tests/config_cli/commands.rs`（CLI 出口）。
- [x] `cargo test -p spool-config -p spool-cli -p spool` 全绿，`./scripts/check` 绿；未修改 `docs/`、`GLOSSARY.md`、`crates/spool-platform`、`crates/spool-daemon`、`crates/spool-domain` 的呈现与焦点逻辑
  - 实测：93 / 64 / 10+4+1 全绿，`./scripts/check` exit 0，`./scripts/test-contract` exit 0。`crates/spool-domain/src/config.rs` 仅新增纯数据 `FocusRingConfig` 字段（无呈现/焦点逻辑）。`scripts/check-workspace` 同步一行 `ConfigWarning` 导出门面快照，`test-ledger.toml` 记录一处测试改名。
