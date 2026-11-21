# 03: 每个 feature 自己的 evidence，取消共享滚动镜像

Status: claimed

Blocked by: none

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 一个 feature 收尾时只刷新自己的证据文件，完全不触碰其他 feature 的文件；每张需要真机证据的票据指向自己 feature 的证据，而不是全体共用的一份。

**为什么：** 本票原先阻塞于 02，但 02 的关键部分（`post_runtime_allowed_changes()` 单点定义与新建实体放行）已经落地，剩下的只是两处文档措辞对齐，不改变本票需要的准入规则。因此不再阻塞。

**为什么值得做：** 现在有 9 张已 resolved 票据（`container-commands-hardening` 的 01–06 与 `container-commands` 的 05–07）都把 `Evidence:` 指向同一个 `.scratch/container-commands-hardening/evidence.json`，而该文件的 `runtime_commit` 必须等于 runbook 记录的当前 runtime commit。于是任何人刷新自己的证据，都必须顺手改写这个与本次工作无关的旧文件；这不只是麻烦，而是让一次 Known Spaces 收尾必须去改另一个已关闭 feature 的证据。守卫里那份 9 条路径的硬编码元组是同一个问题的另一半。

- [x] 每张已 resolved 的旧票据指向自己 feature 的证据文件，不再是共享镜像
- [x] 守卫里 9 条路径的硬编码元组与共享镜像路径常量消失
- [x] 刷新一个 feature 的证据不会改动任何其他 feature 的文件，且文档契约检查仍能校验每条证据
- [ ] 一次收尾提交的 diff 只包含本 feature 的票据、本 feature 的证据与 runbook 的当前证据小节

## Answer

守卫不再持有任何票据路径清单。`scripts/check-doc-contracts` 用 `evidence_contract_tickets()` 扫描 `.scratch/*/issues/*.md`，把两类票据纳入证据契约：写了 `Evidence:` 字段的，以及 `Status: resolved` 且 `Requires:` 非 `none` 的。第二类是为了让"漏写字段"变成报错而不是静默跳过——它当场抓到 `container-commands` 的 03 与 04：两张票都是 `resolved`、都要求真机 profile、却从未声明 `Evidence:`。

`validate_evidence_ticket_text()` 现在按三层判定：

1. `Status:` 必须是 `TRIAGE_STATUSES`（`docs/agents/triage-labels.md` 右列那五个字符串）加 `claimed`／`resolved`。`TICKET_07_PATH` 这个只为 ticket 07 放行 `ready-for-agent` 的特例随之删除；`test_triage_label_document_lists_the_status_strings_the_guard_accepts` 把守卫常量与该文档右列绑在一起，改一处不改另一处会失败。
2. `Evidence:` 由 `validate_evidence_reference()` 判定：出现两条即报错；一条都没有时，只有 `resolved` 且 `Requires:` 非 `none` 才算错。声明了的路径必须落在票据自己的 feature 目录（`.scratch/<feature>/<name>.json`），否则给出 `Evidence must live in its own feature directory (...)`。这条对齐 `docs/agents/issue-tracker.md` 的措辞：证据在关闭时必需，不是开工时必需。
3. 只有 `Status: resolved` 才要求验收框全部勾选、`## Answer` 存在、证据文档通过校验。这条收敛成 `validate_closed_ticket()`，`check_changed_tickets()` 与全量扫描共用同一份定义，不再各写一遍。开放票据（`ready-for-agent`、`ready-for-human`、`claimed`）因此不再因为"还没有 Answer"被误报。
数据迁移只有一处：`container-commands` 的 03、04、05、06、07 五张票全部改指新建的 `.scratch/container-commands/evidence.json`。该文档承载的是 `cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29` 上同一批已记录的 run ID、duration 与窗口 ID，没有重跑、也没有新数据；`scope_note` 写明了这是重新归属而不是新证据。`container-commands-hardening` 的 01–06 原本就指向自己 feature 的 `evidence.json`，不动。

证据文档的运行时交叉校验随之改为按文档判定，而不是按票据集合：

- `runtime_commit` 等于 `## Current HEAD Evidence` 记录的提交的文档，仍然逐个 run 与那一小节交叉校验（防"把手写 run ID 冒充当前证据"）。
- 记录更早提交的文档按历史证据接受，但必须满足 `validate_evidence_runtime_commit()`：它是该提交本身或它的祖先（`git merge-base --is-ancestor`）。这样 4 个更早关闭的 feature 的证据不必在别人的收尾里被改写，同时伪造的 40 位 SHA 仍然过不去。
- 这条规则写进了 `docs/agents/issue-tracker.md`，与实现同处一份事实。

验收第 4 项**没有勾选**：它要求"一次收尾提交的 diff 只包含本 feature 的票据、本 feature 的证据与 runbook 的当前证据小节"，而本提交是那次一次性迁移，diff 里必然同时出现 `container-commands` 的票据与证据——旧共享文件不解除，新守卫不可能为绿。这一项只能由迁移之后一次真正的、只改本 feature 文件的收尾来证明；而 runbook 现在是 `PENDING_FINAL_ORCHESTRATION_RUN_ID`，任何收尾都被第二块显示器的硬件前提挡住。所以本票保持 `claimed`，不留一个勾不实的框。迁移之后为什么能做到：`validate_evidence_runtime_commit()` 只要求历史证据的提交是记录提交的祖先，`test_historical_evidence_is_valid_without_matching_the_current_run` 用 `engine-loop` 01 的真实证据固定了这一点。

顺带修掉两个让这次扩展无法落地的缺陷：

- `answer_section()` 原来按子串找 `## Answer`，票据正文里被反引号引用的 `## Answer`（例如 02 号票的正文）会被当成标题。现在 `answer_heading()` 按行匹配并要求恰好一个标题；`test_ticket_quoting_the_answer_heading_in_prose_still_closes` 覆盖。
- `scripts/test-real-machine-doc-contracts.py` 的 `main` 原来漏调 5 个已定义测试（`test_missing_runtime_copy_is_allowed_only_for_new_tickets`、`test_cfg_test_regions_cover_block_and_inline_modules`、`test_test_module_files_are_recognised_from_their_parent_declaration`、`test_post_runtime_allowed_changes_states_one_rule`、`test_evidence_content_allows_only_spec_status_closeout`）。它们写了却从不执行，现在全部纳入，测试总数 28 → 42，且 42 个全部在 `main` 中被调用。

验证：`./scripts/check` 通过（含 `./scripts/check-doc-contracts`、42 个 doc-contract 测试、`./scripts/real-machine-regression check`）。另外用一份非 pending 的 `parsed` 直接调用 `validate_evidence_tickets()`，在 `cfb47f5ace58d3d3009c9b797ce5a2e2a0799f29` 上得到 0 个错误，证明打开全量发现后不会在 pending 标记被替换时变成假失败。

未做与边界：

- runbook 仍带 `PENDING_FINAL_ORCHESTRATION_RUN_ID`，所以 `check_real_machine_evidence_contract()` 依旧短路全量证据扫描；全新检出可校验属于 05 号票，本票没有动它。
- `SPEC_STATUS_PATHS` 那 3 条 spec 路径仍是硬编码；它管的是 spec 的 `Status:` 收尾，不属于本票的证据归属问题。
- 历史证据文档里的 run ID 不再与 runbook 交叉校验（它对应的是更早的提交，那一轮的 manifest 也没有入库），所以 5 张 `container-commands` 票据背后的 run ID 现在只由"提交是祖先"这一条兜底。补上更强校验需要先把 manifest 纳入版本控制，那是 05 号票的取舍。
- 本 feature 不产生新的真机运行：改动全部落在守卫、契约测试与票据数据上，所以证据沿用 `.scratch/evidence-contract-hardening/evidence.json` 记录的 `./scripts/check` PASS。
