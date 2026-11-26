# 06: 窗口规则 —— 启动收编与不可写窗口的边界

Status: resolved
Blocked by: 04（窗口规则 —— Space 与 Slot 动作、读回提交与有界重试）, 05（窗口规则安全阀 —— 全局开关、explain 与 undo）
Requires: macos-27, accessibility, gui-session, active_multi_space, window_space_write
Evidence: .scratch/window-rules/evidence-06.json

**解除条件：** spec 的 Q7（startup 收编默认）与 Q16（全屏/最小化）拍板后转 `ready-for-agent`。

**用户可见结果：** 默认升级/重启不会重排已有窗口；用户显式打开 `windowRules.adoptExisting` 后，启动时可见的已有窗口会被规则收编一次；全屏/最小化窗口只在变为可写后才被处理，规则不会退出全屏或唤醒窗口。

**依据：** spec 的「时机与 Decision 生命周期」「失败、重试与降级」；ADR-0032、ADR-0034（非显示 Space 没有 current AX 事实）。

**共享前置（不重复造票）：** 已有窗口/新窗口的 live Space 归属与「窗口属于哪块屏」由多屏 spec §2.1–§2.2 与多屏票 02 定义；本票只决定「是否对启动时已存在的窗口求值规则」，不重写归属推导，也不搬非显示 Space 的窗口。

## 要做的

1. `windowRules.adoptExisting`：默认 `false`。为 `true` 时，daemon 启动并完成首轮快照后，对**当前可见**的已纳管窗口求值一次规则；已经存在的 Decision 不重放。
2. 明确边界：非显示 Space 的窗口没有 current AX 事实（ADR-0034），因此不会被启动收编；在诊断/文档里说明，不猜 Space、不用 retained 事实匹配。
3. 不可写窗口（全屏、最小化、隐藏）：匹配可以发生（用于 `ignore`/`floating` 判断），但 `space`/`slot` 动作 Deferred；窗口恢复可写后只重试一次。
4. 永不强制退出全屏、永不唤醒最小化窗口、永不改变隐藏状态来「凑」规则。
5. 收编窗口的规则移动同样走读回提交、有界重试与用户覆盖保护；不得在启动阶段 park/hide 窗口。
6. `spool status --windows`/`explain` 标出「启动收编」与「不可写延迟」的来源，便于区分新窗口与已有窗口。

## 验收

- [x] 默认 `adoptExisting = false`：启动前已存在的窗口不被规则移动/忽略；只有启动后新出现的窗口被裁决。
- [x] `adoptExisting = true`：启动时可见的匹配窗口被收编一次；结果与「该窗口是新窗口」时一致。
- [x] 非显示 Space 的窗口不被收编，且诊断/文档说明原因。
- [x] 全屏窗口匹配到 `space` 规则时 Deferred，不退出全屏；退出全屏变为可写后重试一次并落地。
- [x] 最小化窗口匹配到 `space` 规则时 Deferred，不被唤醒；恢复后重试一次。
- [x] 用户在全屏/最小化期间手动操作窗口 → 规则放弃，不覆盖用户结果。
- [x] `spool status --windows`/`explain` 能区分「启动收编」与「新窗口」。
- [x] `cargo test -p spool-daemon`、`-p spool-domain` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-daemon`：scripted desktop 覆盖启动时已有可见窗口、非显示 Space 窗口、全屏/最小化窗口、恢复后重试、用户覆盖。
- `spool-testkit`：可按 Space 可见性过滤窗口事实；可脚本化「启动快照 → 收编 → 后续 tick」。
- 时序断言：启动 → 收编 → 用户操作；不可写 → 可写 → 重试。只断言终态不算覆盖。

## 真机项

- [x] `RM-RULES-005`（`adoptExisting` 与不可写窗口的延迟/恢复）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, active_multi_space, window_space_write`；run `20261126T223627-92108` PASS（16.558s，窗口 `207797, 207798, 207799`）

## Answer

**启动基线。** `set_rule_set` 不再把 `adoptExisting=true` 当成「基线已就绪」，而是统一等到首轮可读 inventory：`ensure_rule_baseline` 记录 `rule_startup_windows`，并在一趟里做完三件事。`adoptExisting=false` 时把全部启动窗口标成 `NotAdopted`（原行为）；`true` 时只把 live `spaces_of_window` 与**各屏当前 Space** 有交集的 normal-layer 窗口放进 `rule_startup_adoptable` 并留给规则求值；读到非可见 membership 的窗口标成 `NotAdopted`，非 normal 层的窗口直接跳过（它们永远不会成为规则候选，因此不写 Decision）。基线记一条 `window rule startup adoption` Notice 诊断（`adoptExisting/evaluated/notAdopted/membershipUnreadable/outsideLayerScope`）。

**membership 读失败不会漏过边界。** 基线读失败时不记录 Decision（ADR-0032：读失败不是「没有 Space」），但也不会就此放行：`startup_window_may_be_evaluated` 会在窗口第一次进入候选时重新读一次 membership，只有证明它落在**当前可见** Space 上才允许求值；读到非可见 membership 立即补记 `NotAdopted`，仍读不到则继续等待。因此一个启动时在隐藏 Space 上、又被最小化的窗口不会因为「最小化窗口可以是候选」而绕过收编边界。

**非显示 Space 的边界。** ADR-0034 说这些窗口只有 retained 事实，没有 current AX 事实；基线因此**不猜 Space、不用 retained 事实匹配**，直接给 `NotAdopted`。之后即使切到那个 Space、窗口第一次变成可见，Decision 仍是 `NotAdopted`，规则不会补收编；`rules explain` 会给出 ADR-0034 原因。`rule_startup_windows` / `rule_startup_adoptable` 与会话账本一起按 open inventory 修剪，避免 WindowID 复用把新窗口误标成 `startup`。

**不可写窗口。** 修正了 `evaluate_rule_for_window` 的一处过度延迟：此前所有命中动作在窗口不可写时都 Deferred，连 `ignore`/`floating` 也被推迟。现在只有 `space`/`slot`（`RuleAction::is_move()`）等待可写；`ignore`/`floating` 是会话 class override，全屏/最小化/隐藏时立即裁决，Spool 从不退出全屏、唤醒最小化或改隐藏状态。移动在恢复可写后只派发一次，随后是既有的读回有界重试（3 tick）与用户覆盖检查；Deferred 阶段用户把窗口移到别的 Space 会 `UserOverridden`，规则不拉回。启动阶段对不可写窗口零写入（不 park/hide）。

**全屏恢复的 origin。** 真实全屏窗口住在自己的 fullscreen Space；退出全屏时 live membership 会回到一个 user Space。这属于规则等待的 transition，不是用户移窗，因此 `RuleMoveAttempt.deferred_fullscreen` 会记住「因全屏而延迟」；恢复可写后若 membership 落在当前可见 Space，就把 origin 重定到落点并清掉旧容器（引擎若还停在 fullscreen Space，会走既有的「engine Space 与 live membership 不一致」延迟一 tick 再派发）。若落点不在可见 Space（用户把窗口移走），仍然 `UserOverridden`。

**来源可观测。** `DumpWindow.rule_source` 与 `RuleExplainReport.source` 输出 `startup`/`new`；`status --windows` 的新行尾是 `ruleSource=startup|new|-`，`rules explain` 有 `source:` 行，并在收编窗口上补 `adopted at startup` note。规则关闭时两者都是 `None`，不假装有来源。渲染仍在票 05 的同一处投影里，`ruleResult`/`ruleDetail` 的文案不变。

**确定性证据。** 新增 daemon 测试：`adopt_existing_true_adopts_a_visible_startup_window_once`、`adopt_existing_false_leaves_startup_windows_to_the_classifier`、`adopt_existing_true_does_not_adopt_a_window_outside_the_visible_space`、`adopt_existing_true_defers_a_minimized_startup_window_without_waking_it`、`adopt_existing_true_defers_a_fullscreen_startup_window_without_exiting_it`、`a_fullscreen_startup_window_retries_after_leaving_its_fullscreen_space`、`adopt_existing_true_defers_a_hidden_startup_window_until_it_is_unhidden`、`a_startup_window_with_unreadable_membership_resolves_against_the_visible_space`、`a_user_move_during_a_deferred_startup_adoption_wins`；改写 `a_fullscreen_window_matches_now_and_a_class_action_applies_without_exiting_full_screen` 覆盖新的 class-override 语义。CLI 新增 `rule_source_renders_startup_adoption_and_new_windows` 与 explain `source:` 断言。`cargo test -p spool-domain -p spool-config -p spool-daemon -p spool-cli -p spool-ipc` 全绿（286 / 86 / 519 / 55 / 17），`swift test --package-path .`（15 tests），`./scripts/check` 通过。

**真机证据（runtime commit `1e883dda`，dirty=false）。** `RM-RULES-005` run `20261126T223627-92108` PASS，16.558s，窗口 `207797`（可见）、`207798`（启动前最小化）、`207799`（启动前移到 Space 3987）：
可见窗口被收编并移到 Space `#3987`（index 2, slot 0），`ruleSource=startup`，live membership 只含目标 Space；启动诊断 `adoptExisting=true evaluated=4 notAdopted=5 membershipUnreadable=0`。
非显示 Space 的窗口 `207799` 保持 `notAdopted`、`source=startup`、带 ADR-0034 note，500ms 后复查仍是 `notAdopted`，live membership 仍是 `[3987]`。
最小化窗口 `207798` 先 `deferred`（detail `window is not writable yet`，且恢复前一直保持最小化），fixture 恢复后规则只应用一次并落到 Space `#3987`。probe 结束后恢复原全屏 Space `#6627`，cleanup 无残留。证据文件 [`evidence-06.json`](../evidence-06.json)。

**全量闸门。** 协调者指出票 05 合入后遗留的测试期望漂移也属于本轮功能：本票已把 `crates/spool/tests/config_cli.rs` 的 `windowRules` 汇总期望集中到 `NO_RULES_SUMMARY` 并更新，把 `fixtures/ipc/ContractCheck.swift` 的 `RPCMethod.allCases.count == 19` 改成对 `rulesExplain`/`rulesUndo` 的存在断言（不再每加一个方法就手改数字）。`cargo test --workspace`、`./scripts/test-fast`、`./scripts/test-contract` 现在全绿。

**恢复可写时已落在目标 Space（`cf316f8d` 补丁）。** 上面「Deferred 阶段用户把窗口移到别的 Space 会 `UserOverridden`」的判定原先只看「live membership 完全不包含 origin，且不包含 `RuleMoveAttempt.target_space`」；而 Deferred 阶段 `target_space` 仍是 `None`。当 app/WindowServer 在恢复最小化窗口时直接把窗口落到规则自己的目标 Space，这条路径会把「动作其实已经满足」误判成用户移动：`UserOverridden` 是终态，不派发、不读回，窗口留在源 Space，真实的 `RM-RULES-005` 偶发就是这样报 `application:overridden space:Some(source)`。修正只在 origin 比对里补上「目标 Space 也算合法落点」：用 `owner_display(displays, origin)`（既有的 Owner Display 推导，锚定在规则裁决时的 origin Space 所属 display，而不是窗口当前所在 display）解析 `space` / `space.index`，live membership 含该目标就不再走用户移动分支，交给正常的读回路径提交为 `Applied`。取舍：目标显示必须锚定裁决时的 display，否则用户把窗口拖到另一块屏后，该屏的同序号 Space 会被误当成规则目标；origin display 不可读时保持原行为（判用户移动）。这条路径**不读也不依赖** `engine.window_container_id`：引擎尚未分类（`None`）时不新造 per-space membership，也不新造 window→display 推导，仍走既有的分类等待与有界重试；已有容器时按 ADR-0013 读回后提交。确定性测试 `a_deferred_window_that_becomes_writable_in_the_rule_target_space_is_applied` 在补丁前得到 `UserOverridden`、补丁后得到 `Applied`（不派发 platform move）。真机在 `cf316f8d` 上 `RM-RULES-005` standalone 3/3 PASS（`232409-23333`、`232424-23440`、`232440-23557`），core `232459-23693`（Space 3987）与 `233015-25823`（Space 1）均 PASS。
