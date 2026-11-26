# 04: 窗口规则 —— Space 与 Slot 动作、读回提交与有界重试

Status: resolved
Blocked by: 03（窗口规则 v1 —— 匹配、浮动/忽略与首条命中）
Requires: macos-27, accessibility, gui-session, multi-space
Evidence: .scratch/window-rules/evidence-04.json

**解除条件：** spec 的 Q3（Space 目标与 index 基准）、Q4（Slot 序数）、Q7（startup 收编）、Q8（follow）、Q9（失败重试）、Q16（不可写窗口）拍板后转 `ready-for-agent`。

**用户可见结果：** 一条规则可以让新窗口自动落到指定 Space 的指定槽位，或按「该显示器第 N 个 Space」落位；动作失败时窗口留在原地并留下可读诊断，不会消失、不会被 park。

**依据：** spec 的「动作」「时机与 Decision 生命周期」「失败、重试与降级」「与现有机制的交互」；ADR-0013、ADR-0016、ADR-0017、ADR-0032、ADR-0033。

**共享前置（不重复造票）：** 「窗口属于哪块屏」与「新窗口落在哪个 Space」由多屏 spec §1.3 / Q1 / Q6 与多屏票 01、02、05 定义；本票只消费 Owner Display 与窗口 live Space 归属，不新增 `window → display` 推导，也不重复定义跨屏落点。多屏 spec §2.4 的「显式规则」层就是本票的动作。

## 要做的

1. `action.space`：接受 `{ id }` 或 `{ index }`（1-based，互斥）。`index` **复用多屏的 Owner Display 推导**（多屏 spec §1.3 / Q1 / 多屏票 01）与窗口 live Space 归属（多屏票 02）；跨屏移动的目标/插入/读回语义复用多屏 Q6 / 票 05。按窗口所属显示器的 Space 顺序解析，显示器不可读时回退焦点显示器；越界明确失败并报「Space index out of range」，不夹取。规则层不新增第二套 window→display 推导。
2. `action.slot`：1-based，`insert_at` 到目标 Space 的 Window Chain，越界夹到链尾；Slot Profile 为新槽位补默认比例；只接受 tiling-eligible 窗口。
3. 跨 Space 移动复用现有「平台移动 → `spaces_of_window` 读回确认 → 再提交引擎 membership」；读回前不改引擎状态。目标 Space 未 Known 时只在读回确认后 `ensure_space`。
4. 浮动窗口按浮动迁移（可带 `space`，不可带 `slot`）；平铺窗口按平铺容器迁移。
5. `follow`：默认 `false`；为 `true` 且移动确认后走 ADR-0033 的系统过渡切到目标 Space。
6. 失败分类：目标不存在/越界 → 失败；窗口不可写 → Deferred 并在可写时重试；membership 未确认 → Pending/Deferred；非 tiling-eligible + `slot` → 整条动作失败。绝不 park、绝不隐藏。
7. 有界重试：按 Q9 的裁决设上限；每个 episode 至多一条诊断；终态 `Failed` 后本会话不再重试。
8. Pending 动作跨 Loop 提交前，确认窗口没有被用户移走/切换层；用户操作优先（ADR-0032）。
9. Stand-in：移动前销毁、目标可见 Space 重建（ADR-0024）。
10. `spool status --windows` 暴露 Space/Slot 应用状态与最后错误。

## 验收

- [x] `space = { id = "3987" }` 让新窗口落到该 Space；`space = { index = 2 }` 复用多屏票 01/02 的 Owner Display 与窗口归属，按窗口所属显示器的第 2 个 Space 落位；规则层没有第二套 window→display 推导。
- [x] `index` 越界时明确失败并诊断，不落到近似 Space；不切用户当前 Space（`follow = false`）。
- [x] `slot = 1` 插到链首；超出链长时夹到链尾；`slot` + `floating`/`ignore` 是配置错误。
- [x] 读回未确认时引擎 membership 不变；读回确认后才提交（用 fake 制造一次未确认）。
- [x] 窗口最小化/全屏时动作 Deferred；恢复可写后只重试一次并落地；不强制退出全屏。
- [x] `slot` 作用于非 tiling-eligible 窗口时整条动作失败并诊断，不塞进槽位。
- [x] 用户在一次 Pending 期间手动移走窗口 → 规则动作放弃，不把窗口拉回。
- [x] 有 Rule 移动的窗口若正有 Snapshot Proxy，替身在目标可见 Space 重建。
- [x] `cargo test -p spool-domain`、`-p spool-daemon`、`-p spool-config` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-domain`：`insert_at` 的 1-based 映射与夹取；目标 Space 解析（id/index、越界、回退显示器）。
- `spool-daemon`：scripted desktop + fake `move_windows_to_space`，覆盖移动成功、读回失败、未确认、不可写、用户覆盖、stand-in 重建。
- `spool-testkit`：增加可脚本化的 `spaces_of_window` 时序（先未确认、后确认）与 Space 列表。
- 时序断言：移动发出 → 未确认 → 用户操作 → 后续 tick；只断言终态不算覆盖。

## 真机项

- [x] `RM-RULES-001`（真实应用的新窗口按规则落到指定 Space/Slot）— `desktop-disruptive`，profile `macos-27, accessibility, gui-session, multi-space`；run `20261126T203905-20280` PASS（13.912s，窗口 `206796, 206803`）
- [x] 一个失败 case（目标 Space 不存在 / membership 未确认），证明窗口留在原地并留下诊断。run `20261126T203905-20280`：`index 99` 失败、`ruleDetail` 为 “Space index out of range”，窗口留在源 Space。

## Answer

**动作与类型。** `RuleAction` 现在只有可执行的形状：`Floating`、`Ignore`、
`Space { target, follow, floating }`、`SpaceAtSlot { target, slot, follow }`、
`Slot { index }`。`slot` 是 `NonZeroUsize`，`slot + floating` 与无 `space` 的 `follow`
在类型上不可表达；`spool-config` 负责报错，`KnownSpaces::insert_window_at_slot` 不再靠
`slot.max(1)` 掩盖 0。`space.index` 用 `owner_display_for_any` + `space_at_index`
（多屏票 01/02 的 seam），没有第二套 window→display 推导；跨屏目标明确 `Failed` 并带
`TODO(multi-display ticket 05)`。

**提交与重试。** 规则在分类前裁决；移动动作记 `Pending`，分类后由
`apply_pending_rule_actions` 处理。平台派发 → `spaces_of_window` 读回 → 确认后才
`ensure_space` + 提交 engine membership（ADR-0013，复用命令路径的
`commit_confirmed_container_move` / `switch_display_to_space`）。**每个没有进展的 tick
都花掉一次 attempt**：窗口事实不可读（已 dispatch 时）、没有容器身份、显示器不可读、
读回未确认、读回为空，达到 3 个 reconcile tick 即 `Failed` 并把原因写进 Decision
detail；未 dispatch 前的不可写与「目标 Space 清单不可读」按 ADR-0032 保持可重试的
`Deferred`，不冒充失败。目标 Space 在 dispatch 时固定进 attempt，之后 Space 重排不会
改变读回比对。

**用户优先与回滚。** 记录 Deferred/派发时的来源 Space 与容器层；窗口被用户移走或切层
（含 Deferred 阶段）→ `UserOverridden`，规则不拉回、不重派发。`space + floating` 在
取消/失败时清除 Floating class override，不留下部分应用。`follow` 失败会报告平台切换
失败；确认后的移动保持 `Applied`（移动本身已成立），不把用户切走。

**可观测性。** `DumpWindow` 增加 `rule_detail`，`spool status --windows` 渲染为
`ruleResult=<state> (<reason>)`；`spool rules list` 渲染 `space id=… |
space index=… slot=N follow=true | slot=N`。规则候选枚举改用
`WindowFilterOptions::anywhere_any_window()`，最小化窗口现在可匹配并在恢复可写后应用
（Q16）；完整 `dismiss` + 目标可见 Space 重建由既有 stand-in Space 对账承担（ADR-0024），
新增测试覆盖。

**确定性证据。** `cargo test -p spool-domain -p spool-config -p spool-daemon -p spool-cli`
（285 / 85 / 502 / 39 全绿）、`cargo check --workspace --all-targets`、`./scripts/check`、
`cargo fmt --all`。新增测试覆盖：`space.id` 成功路径、Owner Display index、显示器不可读回退
焦点显示器并保持 Deferred、可读但不存在才 `Failed`、读回前三分支各自 3 tick 到 `Failed`、
平台 `Failed`/`Unsupported`/`Indeterminate`、平台自行应用 membership、`space + floating`
失败回滚、Deferred 阶段用户移走、最小化延后、浮动容器迁移、Snapshot Proxy 在目标可见
Space 重建、follow 被拒不动用户 Space。

**真机证据。** `./scripts/real-machine-regression run --case RM-RULES-001 --json` 在 runtime
commit `ef2a420c67b3faca511e1ad5c14f90073839143d`（`dirty=false`）PASS，run
`20261126T203905-20280`，13.912s。显示器 `[1, 3987, 6162, 6283]`，当前 Space 是 `#6162`
（全屏），探针先切到 user Space `#1` 并在结束后恢复。成功窗口 `206796`：`ruleApplication=applied`、
`spaceId=3987`（index 2）、`slot=0`，live `spaces_of_window=[3987]`，活动 Space 保持 `#1`
（`follow=false`）。失败窗口 `206803`：`ruleApplication=failed`，`ruleDetail` 为
“Space index out of range: display … lists 4 Spaces”，live `spaces_of_window=[1]`，窗口没有移动。
证据文件 [`evidence-04.json`](../evidence-04.json)。
