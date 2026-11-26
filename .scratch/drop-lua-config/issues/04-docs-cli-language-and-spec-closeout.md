# 04: CLI 文案、用户文档与 spec 收尾

Status: ready-for-agent
Blocked by: 02（删除 Lua 前端、随包默认改 TOML，并移除过渡命令 `migrate`）, 03（未迁移用户的 `init.lua` 诊断兜底）
Requires: none

**需要构建：** README、术语表、AGENTS、ADR、命令流与真机 runbook 的措辞与代码完全一致——配置只有 JSON/TOML/YAML 三种前端，默认 `config.toml`，旧 `init.lua` 不再被读取且过渡命令 `config migrate` 已移除；文档给出手动迁移出路，陌生 worker 照文档即可完成迁移与验证。本票同时是 spec 收尾票：在最终代码树跑一次完整确定性套件并提交证据。

- [x] CLI 顶层 help 与 `config` usage 只列 `json|toml|yaml` 和 `config.toml`，不再出现 `lua`、`init.lua` 或 `config migrate` 作为受支持值；未迁移诊断中的出路指向文档。
- [x] README 的配置说明、示例代码块、目录树、多前端 bullet 与历史 spec 链接全部改成新口径。
- [x] `GLOSSARY.md` 改「init.lua（用户配置）」「候选文件」「前端」条目，删除「Lua Sandbox」；架构描述与测试规则（`AGENTS.md`）同步。
- [x] ADR-0036 顶部追加指向 ADR-0037 的修订指针；ADR-0007、命令流文档、真机 runbook 的 fixture 写法同步；历史 ADR/`.scratch` 已 resolved 记录保持不动。
- [x] 审核 `inventory.md` 的每一行：凡归为「删/改」的位置在代码树里已处理；归为「留」的位置有理由，尤其 `docs/reference/` 的 Hammerspoon Lua 与历史许可证。
- [x] 在最终代码树跑一次 `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`，把结果写入本票的 `## Answer`；不跑真机、不新增 `待人工验收` 项。
- [x] 只提交 `.scratch/drop-lua-config/`、`docs/adr/` 以及实现票自身涉及的 crate/script 文件；临时文件不进提交。

## Answer

验收逐条（2026-11-27，最终代码树 `f1a98454`）：

- CLI 顶层 help（`crates/spool-cli/src/lib.rs` 的 `Config Commands`）与 `config` usage（`CONFIG_USAGE`）只列 `config.toml`/`config.yaml`/`config.yml`/`config.json` 和 `--format json|toml|yaml`；无 `lua`、`init.lua` 或 `config migrate` 作为受支持值。本项代码已在票 02/03 落地，本票复核无需改动；legacy `init.lua` 诊断的「start from `spool config show --format toml`」与 README 手动迁移第 1 步一致。
- `README.md`：多前端 bullet 改为「纯数据配置」；命令表去掉 `config migrate` 与 `--format lua`；配置段落改为四候选发现顺序 + 旧 `init.lua` 诊断；删除过渡迁移命令说明，改为四步手动迁移（含字面量 `0.3333333333333333` / `0.6666666666666666`、`config check` / `config effective` 验证）；示例代码块改为 TOML 并与 `default.toml` 的 50 条 chord 逐项一致；历史 spec 链接指向 `.scratch/drop-lua-config/spec.md` 并标注旧 spec 为历史；目录树改为 `JSON/TOML/YAML 前端 … bundled default.toml`。
- `GLOSSARY.md`：改「config.toml（用户配置）」、发现顺序、`Bundled Default`、`KeyBinding`、`Canonical Config Document`、`Config Front-end` 条目；删除「Lua Sandbox」；系统能力层条目中「不含 Lua」改为「不含配置解析」。`AGENTS.md` 架构描述与测试规则同步为纯数据配置/`config.toml`。
- ADR-0036 顶部的修订指针补成直链 ADR-0037 与 spec（正文作为历史记录保留）；ADR-0007 的 `focusWrapping` 路径、`docs/agents/command-flow.md` 的 `default.toml`、`docs/agents/real-machine-regression.md` 的 6 条 `init.lua` 写法（5 条 fixture Method + 保护条款）同步为临时 `config.toml`；历史 ADR/`.scratch` resolved 记录未回填。
- `inventory.md` 逐行审核：标「删/用→删/删+替换」的 4 行与「改/用→改/改（同一提交）」的 25 行均在 01–03 落地并用 grep/文件存在性核对：`mlua`、`lua.rs`、`default.lua`、`migrate` 均不存在，`ConfigFormat` 仅 Json/Toml/Yaml，候选顺序与 `default.toml` 一致，guard/ledger 已同步。标「留/留（历史）/留（非配置语义）」的 4 行有理由：`scripts/real-machine-regression:176` 是 “Evaluate” 子串误报；`docs/adr/0009` 与 `.scratch/` 268 行为已 resolved 的历史记录；`docs/reference/window-move-without-animation.md` 3 行是 Hammerspoon 自己的 Lua；`docs/third-party/LUA-LICENSE.txt` 是 vendored 依赖的历史许可证（依赖已删，文件保留不报名义清理）。
- 最终树完整确定性套件（无真机、无 `待人工验收` 新增）：
  - `cargo test --workspace`：**PASS**，23 个 test result 汇总 1270 passed / 0 failed。
  - `swift test --package-path .`：**PASS**，Swift Testing 15 tests in 3 suites passed（XCTest 兼容 runner 报 0 tests in 0.002s，Swift Testing 为实际入口）。
  - `./scripts/check`：**PASS**（workspace 边界、台账、IPC schema、文档/runner 契约 + 14 hook tests）。
  - `./scripts/test-fast`：**PASS**（内含 check、ledger guard、cargo 1270、Swift 15 + band smoke test）。
  - `./scripts/test-contract`：**PASS**（IPC schema、spool-ipc 8 tests、Swift IPC contract）。
  - `./scripts/test-e2e`：**PASS**（21 项 Rust-only UDS/CLI + staged App 检查；真实 HOME 下运行）。首次运行失败：`cli_surface` 继承操作者真实 `~/.config/spool/init.lua`，票 03 的诊断使「stderr 为空」断言失败。coordinator 授权后做最小 harness 修复（`isolated_home_env()` 用于 `command_surface`/`cli_surface`/`rust_focus_uds_round_trip`，断言未改），独立提交 `f1a98454`，红→绿在本机复现并全绿。
  - `./scripts/build`：**PASS**，`.build/product/spool` 与 `.build/product/SpoolApp` 均已 staged。
- 提交范围：仅 `README.md`、`GLOSSARY.md`、`AGENTS.md`、`docs/adr/0007-*`、`docs/adr/0036-*`、`docs/agents/command-flow.md`、`docs/agents/real-machine-regression.md`（`1c6ee2dc`）与 `scripts/test-e2e.py`（`f1a98454`）；票面 `## Answer`（本提交）；临时日志在 `/tmp`，未入提交。未合入 main。

结论：配置口径现已做到文档、CLI usage 与代码一致；陌生 worker 可按 README 的四步把旧 `init.lua` 手动迁到 `config.toml` 并用 `config check` / `config effective` 验证。按 `w-writing-for-agents` 将上下文指针收敛到 README/ADR-0037/spec 三处单一真相源；按 `w-implement` 在最终树跑完七套确定性套件并分别提交文档与 harness 修复。
## Answer

四张票全部合入 main。最终代码树（`bb5ddbbc`）七个确定性套件全 PASS：`cargo test --workspace` 1270 测试 0 失败、`swift test` 15、`./scripts/check`、`test-fast`、`test-contract`、`test-e2e`（21 checkpoints）、`./scripts/build`。

e2e 首次红是票 03 的诊断把真实 HOME 的 `init.lua` 泄漏进 `cli_surface`；协调者授权最小 harness 隔离（`isolated_home_env`，统一覆盖 HOME/CFFIXED_USER_HOME），断言未改，红→绿已证明（提交 `f1a98454`）。

inventory：4 行「删」+ 25 行「改」已确认落地；4 行「留」有理由（`docs/reference/` 的 Hammerspoon Lua、第三方许可证、历史 ADR/.scratch 记录）。未跑真机，未新增 `待人工验收`。
