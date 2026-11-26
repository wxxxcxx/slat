# 04: CLI 文案、用户文档与 spec 收尾

Status: ready-for-agent
Blocked by: 02（删除 Lua 前端、随包默认改 TOML，并移除过渡命令 `migrate`）, 03（未迁移用户的 `init.lua` 诊断兜底）
Requires: none

**需要构建：** README、术语表、AGENTS、ADR、命令流与真机 runbook 的措辞与代码完全一致——配置只有 JSON/TOML/YAML 三种前端，默认 `config.toml`，旧 `init.lua` 不再被读取且过渡命令 `config migrate` 已移除；文档给出手动迁移出路，陌生 worker 照文档即可完成迁移与验证。本票同时是 spec 收尾票：在最终代码树跑一次完整确定性套件并提交证据。

- [ ] CLI 顶层 help 与 `config` usage 只列 `json|toml|yaml` 和 `config.toml`，不再出现 `lua`、`init.lua` 或 `config migrate` 作为受支持值；未迁移诊断中的出路指向文档。
- [ ] README 的配置说明、示例代码块、目录树、多前端 bullet 与历史 spec 链接全部改成新口径。
- [ ] `GLOSSARY.md` 改「init.lua（用户配置）」「候选文件」「前端」条目，删除「Lua Sandbox」；架构描述与测试规则（`AGENTS.md`）同步。
- [ ] ADR-0036 顶部追加指向 ADR-0037 的修订指针；ADR-0007、命令流文档、真机 runbook 的 fixture 写法同步；历史 ADR/`.scratch` 已 resolved 记录保持不动。
- [ ] 审核 `inventory.md` 的每一行：凡归为「删/改」的位置在代码树里已处理；归为「留」的位置有理由，尤其 `docs/reference/` 的 Hammerspoon Lua 与历史许可证。
- [ ] 在最终代码树跑一次 `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`，把结果写入本票的 `## Answer`；不跑真机、不新增 `待人工验收` 项。
- [ ] 只提交 `.scratch/drop-lua-config/`、`docs/adr/` 以及实现票自身涉及的 crate/script 文件；临时文件不进提交。
