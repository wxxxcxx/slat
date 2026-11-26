# 03: 窗口规则 v1 —— 匹配、浮动/忽略与首条命中

Status: resolved
Blocked by: 01（配置归一为规范文档，并提供 JSON 前端）
Requires: macos-27, accessibility, gui-session
Evidence: .scratch/window-rules/evidence-03.json

**解除条件：** spec 的 Q1（一次裁决）、Q2（首条命中）、Q6（bundle id 事实）、Q10（ignore 语义）、Q15（首窗定义）、Q16（全屏/最小化）拍板后转 `ready-for-agent`。

**用户可见结果：** 用户写下 `windowRules` 后，新出现的匹配窗口会自动浮动或被 Spool 完全忽略；没有规则命中的窗口行为与今天完全一致；`spool rules list` 能看到生效顺序，`spool status --windows` 能看到某个窗口命中了哪条规则。

**依据：** spec 的「匹配键」「优先级与合并」「时机与 Decision 生命周期」「动作的应用路径」；ADR-0032、ADR-0034。

**共享事实依赖（不重复造读取路径）：** `bundleId` 是 per-pid 应用事实。多屏票 01/02 的窗口归属读取如果引入 per-pid 应用事实缓存（pid → 应用/显示器），两者必须共用同一套缓存与读取代次；本票不新建第二套 `NSRunningApplication` 读取路径。多屏先落地则本票依赖它，否则本票引入并让多屏复用。

## 要做的

1. 在 `spool-domain` 增加 `WindowRule`/`RuleMatch`/`RuleAction`/`RuleFacts`/`RuleDecision`/`RuleSet` 与纯匹配函数。首条命中即胜出，动作原子，不合并。
2. 在 `spool-config` 的规范校验器里校验 `windowRules`：`match`/`action` 非空、字段互斥、未知字段报错、`name` 唯一、`floating`/`ignore` 只接受 `true`。
3. 新增按 pid 读 `bundleIdentifier` 的只读能力（来自 `NSRunningApplication`），返回 `Result<Option<String>, ReadError>`；读失败与「应用确实没有 bundle id」必须可区分。该能力与多屏票 01/02 的 per-pid 事实读取共用同一缓存/代次，不各建一套。
4. 在 reconcile 管线里、分类之前求值尚未有 Decision 的窗口；`ignore`/`floating` 写成会话级 class override，用户 toggle 时清除。
5. Decision 账本：Matched/NoMatch/Deferred/Applied/Failed；窗口消失时丢弃；不持久化。
6. `match` v1 支持 `bundleId`、`appName`、`title`、`titleRegex`、`subrole`、`firstWindowOfApp`、`fullscreen`、`minimized`；正则加载时编译并缓存。
7. 诊断：Applied/Deferred/Failed 各一条，带规则序号/`name`、窗口 id、动作、结果；标题不进日志正文。
8. `spool rules list`（不需 daemon，读同一份配置）与 `spool status --windows` 的 `rule` 字段。

## 验收

- [x] 一个匹配 `bundleId` 的新窗口按 `floating: true` 进入 Floating Layer；用户随后 toggle 可把它切回 Tiled，规则不再拉回。
- [x] 一个匹配 `ignore: true` 的新窗口不进入链或浮动层；后续 reconcile 不会因分类器又把它拉回；用户 toggle 可覆盖。
- [x] 没有规则命中的窗口，最终 Space/Slot/层与今天逐字段一致。
- [x] 两条规则都命中时只有第一条生效；`rules list` 与该 Decision 报出的序号一致。
- [x] `bundleId` 读取失败 → 本趟不记录 Decision、按首见保守默认继续；下一趟可读后再裁决。`Ok(None)` 才是确定不匹配。
- [x] `title`/`titleRegex` 只基于 current facts；retained AX 事实不参与匹配。
- [x] 规则语法错误（未知字段、空 action、`ignore` 与 `space` 同用、重复 `name`、非法正则）整份回退，`config check` 带位置。
- [x] 函数/闭包出现在 `windowRules` 里被拒绝整份配置。
- [x] 诊断数量与内容正确；窗口标题不出现在诊断正文。
- [x] `cargo test -p spool-domain`、`-p spool-config`、`-p spool-daemon` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-domain`：表驱动的匹配测试（单键、多键 AND、首条命中、无命中、首窗、正则）；不读系统。
- `spool-config`：规则校验与整份回退；JSON/Lua 等价性。
- `spool-daemon`：scripted desktop 驱动「新窗口出现 → Decision → 分类/层」；覆盖事实不可读、用户覆盖、窗口消失。
- bundle id：fake `DesktopReading` 覆盖 `Err`/`Ok(None)`/`Ok(Some)`；真实读取进真机 case。
- 时序断言：先不可读、后可读；先裁决、后用户 toggle。只断言两个终态不算覆盖。

## 真机项

- [x] `RM-RULES-002`（`ignore` 让真实窗口保持不受管）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session`；run `20261126T203926-20623` PASS（12.67s）
- [x] bundle id 真机读取（作为 `RM-RULES-002` 的夹具或独立 system probe 断言）：该 case 的 ignore 规则以 `bundleId = "com.example.spool.system.probe"` + 标题匹配并成功 applied。

## Answer

**落地。** `spool-domain::rules` 提供 `WindowRule`/`RuleMatch`/`RuleAction`/`RuleFacts`/`RuleDecision`/
`RuleDecisionLedger`/`RuleSet` 与纯匹配函数（首条命中、动作原子）；`spool-config` 校验
`windowRules`（未知字段、互斥、唯一 `name`、非法正则整份回退）；`spool-platform` 按 pid 读
bundle id，`Err` 与 `Ok(None)` 分开；`spool-daemon` 在分类前裁决、写会话级 class override，
用户 toggle 时清除；`spool rules list` 与 `spool status --windows` 暴露规则与 Decision。

**证据。** `cargo test -p spool-domain -p spool-config` 全绿，`spool-daemon` 的
`a_floating_rule_applies_once_to_a_new_window_and_the_user_toggle_wins`、
`an_ignore_rule_leaves_the_window_completely_unmanaged_with_no_geometry_write`、
`the_first_matching_rule_wins_and_later_rules_do_not_apply`、
`an_unreadable_bundle_id_defers_the_decision_until_a_later_readable_pass`、
`a_fullscreen_window_matches_now_and_the_action_applies_when_it_becomes_writable` 等覆盖了
时序与用户覆盖。

**真机证据。** `./scripts/real-machine-regression run --case RM-RULES-002 --json` 在 runtime
commit `ef2a420c67b3faca511e1ad5c14f90073839143d`（`dirty=false`）PASS，run
`20261126T203926-20623`，12.67s。窗口 `206843` 由 `bundleId = "com.example.spool.system.probe"`
+ 标题命中 `ignore` 规则，daemon 记录 applied 裁决，窗口从未出现在 `dump` 的受管行里，
且 WindowServer inventory 仍列出该窗口（没有被隐藏或关闭）。这同时证明按 pid 的真实
bundle id 读取可用。证据文件 [`evidence-03.json`](../evidence-03.json)。
