# 05: 窗口规则安全阀 —— 全局开关、explain 与 undo

Status: resolved
Blocked by: 04（窗口规则 —— Space 与 Slot 动作、读回提交与有界重试）
Requires: macos-27, accessibility, gui-session, active_multi_space, window_space_write
Evidence: .scratch/window-rules/evidence-05.json

**解除条件：** spec 的 Q12（kill switch 所在配置/重启语义）与 Q14（恢复入口）拍板后转 `ready-for-agent`。

**用户可见结果：** 用户可以一眼看到某窗口为什么被移动/为什么没动；可以用 `spool rules undo` 把被规则移到别的 Space 的窗口带回可见 Space；可以用 `windowRules.enabled = false` 整体关掉规则。

**依据：** spec 的「安全阀、可观测性与恢复」；ADR-0032（失败向前）、ADR-0033（切换走系统过渡）。

## 要做的

1. `windowRules.enabled`：`false` 时任何规则都不裁决、不应用；默认 `true`。配置仍只在启动时读，改开关需要重启（热重载独立票）。
2. `spool rules explain <window-id>`（daemon RPC）：输出该窗口的 RuleFacts、命中的规则序号/`name`、动作、Decision 与应用状态、最后错误；窗口不存在/未纳管时明确说明。
3. `spool rules undo <window-id>`（daemon RPC）：把窗口移回焦点/可见 Space（走 ADR-0033 的切换或现有移动路径），清除该窗口的 Decision 与 class override；即使 daemon 已重启、Decision 已丢失也能用。
4. 诊断：Applied/Deferred/Failed 各一条，subsystem `com.spool`、category `engine`，带规则序号/`name`、窗口 id、动作、结果/原因；标题不进日志正文。
5. `spool status --windows`：每个窗口条目增加 `rule`（命中的规则）与 `ruleApplication`（Pending/Applied/Deferred/Failed + 原因）。
6. `spool config effective` / `rules list`：显示生效的 `windowRules.enabled` 与规范化后的规则。
7. 文档：说明 `rescue` 与 `rules undo` 的分工——`rescue` 只召回离屏停放的窗口，不处理被规则移到另一个 Space 的窗口。

## 验收

- [x] `windowRules.enabled = false` 后新窗口完全不经过规则；重启后仍关闭；改回 `true` 后规则恢复。
- [x] `rules explain` 对 Matched/NoMatch/Deferred/Failed 四种状态都能给出可读输出；NoMatch 明确说「没有规则命中」。
- [x] `rules undo` 把被规则移到另一 Space 的窗口带回当前可见 Space，并清除 Decision；再执行一次是 no-op 或明确说明。
- [x] daemon 重启后 `rules undo` 仍能把窗口带回（不依赖会话内 Decision）。
- [x] 每条 Applied/Deferred/Failed 诊断恰好一条；重复 tick 不重复刷屏（每个 episode 一条）。
- [x] `spool status --windows` 的规则字段与 `explain` 一致。
- [x] 诊断正文不出现窗口标题；私有字段按既有诊断约束处理。
- [x] `cargo test -p spool-daemon`、`-p spool-cli`、`-p spool-ipc` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-daemon`：scripted desktop 驱动 Applied/Deferred/Failed 三种 episode，断言诊断条数与内容；`undo` 的移动与清理。
- `spool-cli`：`rules explain/undo` 的参数校验、缺失窗口、daemon 不可用的错误文本。
- `spool-ipc`：新 RPC 方法的 schema/typeshare（若仓库要求）。
- 不测诊断字符串的完整格式；只测可观察的字段与条数。

## 真机项

- [x] `RM-RULES-003`（非法规则整份回退）— `agent-safe`，profile `macos-27`
- [x] `RM-RULES-004`（`rules undo` 把窗口带回可见 Space）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`
- [x] `RM-RULES-006`（`windowRules.enabled = false` 端到端，重启前后各一次）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`

## Answer

**安全阀与裁决入口。** `windowRules.enabled = false` 在 `apply_window_rules`、appeared
fast path 与 `toggle_rule_ignored_window` 三处裁决入口都拦截；配置仍只在启动时读。
`spool config effective` 与 `rules list` 共用同一个 `render_rules`，`status --windows`
继续渲染 `rule=`/`ruleResult=`。

**explain 与 undo。** `rulesExplain` 输出当前 `RuleFacts`（未知与已知缺失分开）、命中的
规则序号/`name`/动作、Decision、应用状态与最后错误；未记录、未命中、未收编（基线）、
已撤销、窗口不存在、事实不可读六种情况可区分且文本明确，窗口不存在或事实不可读时
CLI 返回非零。`rulesUndo` 的目标是窗口所属显示器的可见 Space（Owner Display，见
ADR-0035），复用唯一的 `dispatch_space_move_and_readback`（平台派发 + 实时 membership
读回 + `commit_confirmed_container_move`），不新增第四份移动循环。平台移动成功但引擎
提交失败时返回 `partial` 并带上 detail，CLI 打印 ⚠️ 与非零退出码，不冒充干净成功。

**状态收敛。** 基线窗口与撤销窗口不再各自维护平行集合：Decision 变成
`NoMatch` / `NotAdopted` / `Undone` / `Matched`，`status --windows` 与 `rules explain`
读同一本账，分别显示 `notAdopted` 与 `undone`，不会再把「规则从未评估」或「用户已撤销」
误报成 `noMatch`。对本来可见且没有任何规则状态的窗口执行 undo 是纯 no-op，不会把它
悄悄移出今后的规则评估。

**撤销的作用范围（会话内）。** `Undone` 是会话内终态，daemon 重启后丢失。默认
`adoptExisting=false` 时，重启会把启动时已存在的窗口标成 `NotAdopted`，规则不会重新
移动它，所以 undo 的效果由 baseline 保住；若用户显式 `adoptExisting=true`，重启会重新
收编所有已有窗口，仍匹配的规则会再次移动它——这是该配置的显式语义，undo 仍定位为
「本会话」操作。两种情况都有确定性测试：`rules_undo_works_on_a_fresh_host_and_still_matching_rule`
覆盖新 host（无 Decision、无 engine 容器）undo 后规则不再移动。

**确定性证据。** `cargo test -p spool-domain -p spool-config -p spool-daemon -p spool-cli -p spool-ipc`
（286 / 86 / 510 / 54 / 17 全绿）、`./scripts/check`、`cargo fmt --all -- --check`。
新增/更新测试覆盖：三种 episode 诊断条数与正文无标题、explain 六态与 status 同源、
undo 移动/清理/重复 no-op、fresh-host 重启、daemon `partial` 分支与 CLI 渲染/非零退出码、daemon 不可用
退出码、IPC DTO 往返。

**真机证据（runtime commit `7e85551d`，dirty=false）。**
`RM-RULES-003`（非法规则整份回退，agent-safe）run `20261126T212951-51027`，PASS，0.873s：
临时 TOML 的 `loopHz=30` 未生效（status `targetHz=60`），启动输出为
`config.toml:12:31: windowRules.rules[2].match.typo: unknown field; using bundled defaults.`。
`RM-RULES-004`（undo 把规则移走的窗口带回可见 Space）run `20261126T212957-51178`，PASS，
11.858s，window `207342`：规则移到 Space `#3987`（index 2, slot 0），undo 返回
`outcome=moved`、目标 `#1`、`clearedDecision=true`，live membership 回到 `[1]`，dump
`ruleApplication=undone`，活动 Space `#6162` 未改变。
`RM-RULES-006`（enabled=false 端到端，重启前后各一次）run `20261126T213019-51410`，PASS，
13.299s，windows `207376`（首次启动）/`207385`（重启后）：都是受管 tiling 行，两份 daemon
日志的 `window rule decision` 条数都是 0。证据文件
[`evidence-05.json`](../evidence-05.json)。

**用例编号。** 按 ticket/spec 对齐：`RM-RULES-003` = 非法规则整份回退（agent-safe，
macos-27），`RM-RULES-004` = undo，`RM-RULES-006` = enabled=false；005 留给 ticket 06 的
`adoptExisting`。
