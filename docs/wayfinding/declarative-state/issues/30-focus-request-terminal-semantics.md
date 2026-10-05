# 焦点请求的终态语义：临时撤离、per-Space 否决与请求终结

Id: 30
Type: task
Label: wayfinder:task
Status: claimed
Assignee: codex
Parent: [Spool 声明式状态模型与迁移边界](../map.md)
Blocked by: none

## Question

焦点激活政策是「每次明确请求至多一次原生尝试，之后只读复验（250ms/1s/5s）」。该政策本身正确（[聚焦不自动重试](15-focus-retry.md)、[来源不明的焦点竞争是否终止旧激活意图](13-focus-yield.md)、[焦点偏好、激活请求与实际焦点的完整迁移切片](21-focus-activation.md)）。但请求的**终态语义**被误用，产生两类可感后果：

- 切回 Space 时焦点不回到该 Space 记住的窗口；
- 请求永不终结。

问：在不推翻 13/15/21 号票已裁决政策的前提下，如何修正终态语义？

## 四个已核实的缺陷

以下四条都已由代码核对或变异检验确证。

1. **`Invalidated` 被过载。** [`invalidate`](../../../../src/ecs/focus.rs#L409-L411) 无条件把命中请求写成 `Invalidated`（终态），哪怕它已是 `Confirmed`。而其中两个触发者是**临时**事件：[最小化/隐藏](../../../../src/ecs/triggers.rs#L953)、[边缘停车](../../../../src/ecs/tiled_visibility.rs#L231)。后果：门卫 [`focus.rs:913-919`](../../../../src/ecs/focus.rs#L913-L919)（条件 `outcome != Confirmed`）把该窗口的自动恢复在整个会话内永久关闭。最小复现**不需要任何让权**：聚焦 W 成功 → 最小化 → 还原 → 切走切回 → 恢复意图被静默丢弃。
2. **抑制谓词不按 Space 收敛。** [`workspace.rs:1188`](../../../../src/ecs/workspace.rs#L1188) 用 `requested_entity().is_some()`，不带 Space 过滤，尽管 `FocusRequest` 带着 `workspace`（[`focus.rs:96`](../../../../src/ecs/focus.rs#L96)）。Space 1 的长期 `Blocked` 会抑制所有 Space 的恢复。
3. **`Unconfirmed` 探针耗尽后永不终结。** [`activation.rs:108-110`](../../../../src/ecs/focus/activation.rs#L108-L110) 预算用尽即 `return`，outcome 不变；而 `pending()`（[`focus.rs:122-129`](../../../../src/ecs/focus.rs#L122-L129)）包含 `Unconfirmed` → 永久算在途，永久压制 6 个消费者：[`workspace.rs:1188`](../../../../src/ecs/workspace.rs#L1188)、[`stacking.rs:217`](../../../../src/ecs/focus/stacking.rs#L217)、[`reconcile.rs:1240`](../../../../src/ecs/reconcile.rs#L1240)、[`admission.rs:638`](../../../../src/commands/admission.rs#L638)、[`triggers.rs:462`](../../../../src/ecs/triggers.rs#L462)、[`triggers.rs:2073`](../../../../src/ecs/triggers.rs#L2073)。（这 6 处都读 `FocusSnapshot::requested_entity()`，即 [`focus.rs:156-160`](../../../../src/ecs/focus.rs#L156-L160) 上过 `pending()` 过滤器的那条路径。）
4. **门卫丢弃无日志，而调用方提前打了「已恢复」。** [`workspace.rs:1224-1230`](../../../../src/ecs/workspace.rs#L1224-L1230) 在发起前就 `debug!("restoring the Space's previous focus")`，丢弃在下游 [`focus.rs:920`](../../../../src/ecs/focus.rs#L920) 且无日志；而 [`docs/LOGGING.md:87`](../../../LOGGING.md) 把该日志指定为该症状的唯一诊断线索 → 排查会得到假证据链。

## 裁决

用户 2026-09-26 明确选择**修根因**（而非放宽门卫条件）。

- **政策一位不动**：不增加尝试次数、不重发、复验不写原生。
- **门卫的终态那一半承重，不得删除**——它承载 [`ecs.rs:725`](../../../../src/ecs.rs#L725) 「without superseding a pending native follow」的承诺，[`src/tests/native_move.rs:2196-2222`](../../../../src/tests/native_move.rs#L2196-L2222) 钉住了它。
- **修法方向**：把 `Invalidated` 拆出非终态的 `Withdrawn` 给临时撤离；资格谓词与恢复路径统一口径（`get_tracked` + `is_visible()`）；让权的否决落到 per-Space 的 `TierMemory` 位而**不改写 `preference`**（依据 [ADR 0011](../../../adr/0011-realization-outcomes-and-alignment.md#L70)）；抑制谓词按 Space 收敛；探针耗尽落终态；门卫加日志。
- **实施前置依赖（不改 `Blocked by`）**：本票的实施假定 [2026-09-25 缺陷修复验收](../../../reviews/refactor-acceptance-2026-09-25.md) 那批改动已在地树上。其中 F2（层叠闸门改用 `requested_entity()`）就是 [`stacking.rs:217`](../../../../src/ecs/focus/stacking.rs#L217) 现在的写法，也正是本票第 3 条缺陷列举这 6 个消费者时的引用基准；基线在此改动之前时，第 3 条的行号与写法都不成立。
- **注意**：「一次」约束由**两处**共同实现——[`focus.rs:978`](../../../../src/ecs/focus.rs#L978)（`submitted` 闸门，只管 `reconcile_activation` 内部）与 [`focus.rs:913-919`](../../../../src/ecs/focus.rs#L913-L919)（门卫）。Space 恢复经 `admit` 走新请求，只受门卫约束。任何只改一处的改动都会漏掉一半。

## 实施期裁决修正（2026-09-27，用户）

实施过程中新增过一个「`Blocked` 超时 5 秒后放弃」的定时器。用户 2026-09-27 明确裁决**改回：只留诊断字段**——即本票原有的「不给 `Blocked` 加新定时器」保持不变。当前实现据此修正：

- `blocked_since` 保留，但只作诊断，且**没有任何东西按它过期**。读法：`spool session inspect --show focus` 的 `activation.blocker` / `blocked_since_ms` / `attempted`（该选择见下节「可观测性缺口」；它最初读不到，2026-09-27 已修）。
- `verify_activation` 对 `Blocked` 直接返回，不再有「abandoning a focus request…」记录与 `requested = None`。
- 一条 block 的终结方式只有三种：条件结束（窗口恢复可见、Space 变为显示中、应用回到跟踪）、目标身份丧失（`Invalidated`）、被新的明确请求替换。
- 代价照实记录：目标长期存在但不可达时，该请求会一直占住 `pending()`，因此持续抑制该 Space 的恢复、层叠抬升与定向命令回落。这是用户已知并选择的语义（`issues/13` 的「static blocked」按字面成立），不是遗漏。
- 顺带：用户同日确认 `SpaceClaim::Refused` 只拆诊断名（`NotVisible`/`NotMember`）、**处置统一保留记录**是接受的收窄。两臂的替代处置都已实测有害：清记录或落终态都会击穿 `command_batch_does_not_redirect_hidden_pending_focus_to_old_window`。

## 可观测性缺口（2026-09-27 已修）

本票与用户裁决都依赖「`Blocked` 的诊断字段可读」，但最初它**读不到**：

- `src/inspection/spool.rs` 的 session 行（`:346`）与 space 行（`:176`）**都构造了 `focus` 组**，`ARCHITECTURE.md:749` 与 `implementation.md:95` 也承诺它暴露；但 `focus` 不在任何选择列表里（`crates/shared_types/src/inspection.rs` 的 session/space 默认选择与 `valid_path` 都没放行）。
- 结果是 `session inspect --show focus` / `space inspect <id> --show focus` 一律 `unsupported selection`，`focus.actual` / `focus.activation` 从任何 CLI 路径都不可达。此前我为了读 `blocked_since` / `outcome` / `submitted` 只能去扒守护进程的 `overlay_targets` 调试记录，原因就是这条。

**修法**（用户 2026-09-27 批准）：只补投影放行，数据与构造代码不动。

- session 与 space 的 **Spool 源**默认选择加入 `focus`；`valid_path` 放行 `focus.actual` / `focus.activation`（session）与 `focus.preference_window_id` / `focus.selection_window_id`（space）。
- **刻意只对 Spool 源放行**：native 源没有对应物，接受该选择会返回空对象而不是指名「不支持」，比拒绝更糟。native 仍拒绝 `focus` 与 `focus.*`。
- 回归测试 `focus_diagnostics_are_selectable_only_from_the_source_that_builds_them`（`crates/shared_types/tests/inspection.rs`），钉住「Spool 可选、native 拒绝、默认含 `focus`」。**变异检验：回退投影后该测试失败**。
- 真机验证：`session inspect --show focus` 返回 `{"actual":{...},"activation":{...}}`；`space inspect 1 --show focus` 返回 `preference_window_id` / `selection_window_id`；`--source native` 两者都仍报 `unsupported selection`。
  （2026-10-06 修订：Space 行的 `focus` 组与 `focus.preference_window_id` / `focus.selection_window_id` 已删除，`valid_path` 不再放行 Space 的 `focus` 选择；session 的 `focus.actual` / `focus.activation` 仍在。上面这条真机输出现属历史记录。）

## 真机证据（2026-09-27，本机）

在本机跑通了两项 mock 证明不了的行为，仪器是**守护进程自己的 `focus_observation` / `overlay_targets` 调试记录**（`spool::focus_diagnostics`），因为 `FocusSnapshot` 没有任何 CLI 选择项可读（`session inspect` 会构造 `activation`，但 `focus` 不在选择列表里）。

守护进程以 `RUST_LOG=info,spool::focus_diagnostics=debug,spool::ecs::workspace=debug` 前台运行，日志落在 hub 进程缓冲。桌面：Space 1（显示中，2 窗口）、Space 3（隐藏 user，空）、Space 16（全屏，空）。

1. **`Withdrawn` 不再抹掉已 `Confirmed`（缺陷 6 / 30 号票第 1 条）。**
   真实最小化（`AXMinimized = true`）触发：
   `signal=Withdrawn { entity: 238v0 } … before=… outcome: Confirmed } after=… resolving: None, requested: … outcome: Confirmed }`。
   请求的 `outcome` **保持 `Confirmed`**，只把 `observed` 置 `Unresolved`。这正是拆分的目标：最小化不是身份丧失。

2. **block 不被时间终结（用户 2026-09-27 裁决的直接验证）。**
   对一个已 `Confirmed` 的窗口发起 `window focus`，然后最小化它，请求进入
   `blocker: Some("window_withdrawn"), blocked_since: Some(612.66s), submitted: None, outcome: Blocked`。
   持续观察至 `blocked_since` 远超旧的 5 秒，仍为 `Blocked`，**没有任何 `abandoning a focus request…` 记录**（该记录已被删除），且 `submitted: None` 证明那一次尝试没被花掉。

3. **被动观测仍可确认一个长时间被阻塞的请求（`confirmable()` 放宽）。**
   取消最小化后，同一请求变为 `outcome: Confirmed`，而 `submitted` **始终是 `None`** —— 没有任何原生写入就完成确认。这正是票面「读回预算耗尽后被动目标确认」那一行。

**未能在本机验证的：**

- **checks 1/2**（隐藏 Space 上的定向几何写入）：本机唯一的隐藏 user Space（id 3）不持有任何被跟踪窗口；Space 16 是全屏，准入层在考虑可见性之前就拒绝。构造性不可跑。
- **check 3 的 Spool 侧因果**：见下。macOS 自己会为每个 Space 记住并恢复焦点图层，掩盖了我们的恢复路径。
- **check 5**：需要驱动出「门卫丢弃」的时序，未构造成功。

### 一个必须如实记下的测量陷阱

`check_3` 在本机**观测上 PASS**（离开 Space 1 再返回后，原生焦点确实回到 91243），但**不能归因于本改动**。日志显示返回时 `restore_focus_on_space_activation` 走的是
`native focus already names this Space's window; not restoring remembered focus`（`workspace.rs:1211`）——macOS 自己已经把焦点恢复了，Spool 主动放弃动作。

也就是说：**check 3 在本机测不出 `requested_in_space` 的收窄**，因为它的前提（焦点真的落在别处、需要 Spool 去恢复）被 macOS 的自身记忆满足了。要真测这一条，需要一个「Spool 的记忆与 macOS 的记忆不一致」的场景（例如让被记住的窗口在离开期间消失，或让别的窗口成为 macOS 的恢复目标）。本机没做到，如实记录为未覆盖。

## 验收矩阵

| 情境 | 必须证明 |
|---|---|
| 已确认窗口被最小化/隐藏/停车后还原，再次切回其 Space | 恰好一次提交，恢复成功 |
| 让权后再次进入该 Space | 不为旧目标重发原生写；若历史中有次新合格窗口，恢复落到它 |
| 已提交（`Unconfirmed`）的请求在最小化/取消最小化抖动中 | 平台写入次数恒为 1（守护「一次」） |
| 某 Space 的 `Blocked` 请求 | 不抑制其他 Space 的恢复 |
| 一条 block 是否被时间终结 | **否**：越过读回预算仍为 `blocked`，直到条件结束才落那一次尝试 |
| 探针预算用尽的请求 | 不再算在途，不再压制层叠抬升与 Space 恢复 |
| 门卫丢弃时 | 产生可诊断日志 |

### 被改写的既有验收行

- [`21:73`](21-focus-activation.md#L73)「让权后 Space 或 AX 恢复 → A 不复活；自动恢复不能替旧 A 重发」，其语义从「什么都不恢复」精确化为「**不复活旧目标，但可恢复次新合格历史**」。这需要补一行子情形，否则该行从「可验证」退化为「可解释」。对 `21:73` 的正面钉，而非今天的空洞满足。

## 边界

- 不改政策；不新增第二套焦点 writer（[`21:31`](21-focus-activation.md#L31)）；不改 `preference` 为现实值（[ADR 0011](../../../adr/0011-realization-outcomes-and-alignment.md)）。
- `navigation_entity` / Bar 高亮 / overlay 的读取路径不受否决影响。
- 原生侧真机验收不在本票（mock 证明不了）。

### 已核实但未纳入本票的遗留项

`uncertain_effects`（[`focus.rs:443`](../../../../src/ecs/focus.rs#L443)）只在 `admit` 写入、只增不减，条件要求前驱「已提交且仍 pending」，因此已终结请求的迟到效果不在排除集里，可能被误判为「稳定竞争」而写下 `Yielded`（即把自身迟到谎报成用户抢占）。
