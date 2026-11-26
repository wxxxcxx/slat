# 02: 删除 Lua 前端、随包默认改 TOML，并移除过渡命令 `migrate`

Status: ready-for-agent
Blocked by: 01（`spool config migrate` —— 用求值 + 渲染把旧 `init.lua` 搬到 `config.toml`）
Requires: none

**需要构建：** 迁移路径已交付后，配置管线里不再有任何 Lua 求值器、Lua 依赖或 Lua 过渡命令；默认文件是 `config.toml`，`spool config path/show/check/effective/reset` 与 daemon 启动都按 TOML/JSON/YAML 三种纯数据格式工作。跨 crate 的一次机械删除按本票单独完成，保证票末 workspace 测试与 `./scripts/check` 可绿。

- [ ] 删除 Lua 运行时模块（`lua.rs`）与 `mlua` workspace/crate 依赖；构建产物不再含 Lua 解释器。
- [ ] **同时移除票 01 的过渡命令 `spool config migrate`** 及其测试/usage/README 说明，不留「Lua 已删但命令还在」的死代码。
- [ ] `ConfigFormat` 只剩 `Json`/`Toml`/`Yaml`；`.lua` 文件不再被识别，`from_name("lua")` 返回 `None`；`show --format lua` 报 unknown format 且退出 1。
- [ ] 随包默认改为唯一一份 TOML，50 条默认快捷键逐条等价保留，`ratioPresets` 写十进制字面量（`0.3333333333333333`、`0.6666666666666666`）；校验器仍要求严格递增且 `0.1..=0.9`。
- [ ] 文件发现候选改为 `config.toml` > `config.yaml` > `config.yml` > `config.json`；无候选时 `config path` 打印 `config.toml` / `format: toml`，且仍不自动创建配置。
- [ ] `config show` 默认 TOML；`--format json|toml|yaml` 渲染同一棵默认树。
- [ ] `config check`/`effective` 对三种格式给出带行列与字段路径的错误；整份回退语义不变。
- [ ] `config reset` 备份旧文件后写出 TOML 默认并提示重启；`keys`/windowRules 语义不变。
- [ ] 删除 Lua 专属测试与四格式 parity 的 Lua 腿，保留 JSON/TOML/YAML 三腿逐字段相等；`test-ledger.toml` 在同一提交写明替代 evidence。
- [ ] `scripts/check-workspace` 的 mlua 期望、`scripts/check-doc-contracts` 的默认文件/快捷键断言、`scripts/test-e2e.py` 的 `config surface` fixture 与断言同步；探针与集成测试的临时配置改为 `config.toml`。
- [ ] 票内跑受影响 crate 测试（`spool-config`、`spool-cli`、`spool`、`spool-daemon`）与 `./scripts/check`，把结果计数写进汇报；不跑真机。
