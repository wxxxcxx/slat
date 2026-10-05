# 焦点激活「一次尝试」政策：问题分析与处置决定

## 范围与结论边界

本文件把三份并行分析的结论汇总为一份决定记录，三份输入分别是：

- 状态机与领域模型视角（`PolicyModel`）；
- 平台现实与证据可靠性视角（`NativeEvidence`）；
- 交互契约与用户心智视角（`InteractionContract`）。

边界如下：

- 三份输入独立取证，且**没有任何一份做过真机验证**。`InteractionContract` 明说全部是代码与文档核对、`无权在本机复现`；`NativeEvidence` 明说`未运行任何测试`。因此本文事实限定在「仓库可核实」范围内。
- 用户报告的症状（切走 Space 再切回时焦点不回到该 Space 记住的窗口）被三份输入一致采信为任务前提，但它的真机形态未经验证。
- 基线：`main` 加工作树上一批未提交改动（输入文件记为 4 项已验收修复）。
- 证据分级沿用输入文件的标记：【R】= 仓库可核实（代码/文档原文）；【I】= 推测（由仓库事实推出，但无直接实测）；【L】= 需真机实测，未做。正文未标记者为【R】。

## 结论

政策本身正确，缺陷不在次数而在两处：**终态的分类**与**抑制作用的域**。

- 门卫唯一放行的 `Confirmed` 被临时生命周期撤离（最小化/隐藏/停靠）写的 `Invalidated` 覆盖，于是该窗口的自动恢复被永久关闭。
- 同时 `Blocked`（从未发出尝试）与 `Unconfirmed`（已发出但读不回身份）两条请求永不终结，也不按 Space 过滤地抑制整个会话的恢复。
- 真正需要重发的场景只有表面/身份更替与 macOS 14 跳过 `make_key_window` 两类。
- 因此处方是修分类与作用域，不是放宽门卫、也不是加次数。

## 已核实的缺陷（每条给 文件:行号）

1. **门卫在「切回 Space」路径上只对两个终态生效。**

   - 到达门卫之前，`src/ecs/workspace.rs:1188` 已按 `requested_entity()` 早退，而它只返回 `pending()` 的请求（`src/ecs/focus.rs:156-160` 加 `src/ecs/focus.rs:122-129`，即 `Accepted|Blocked|Unconfirmed`）。
   - 因此 `Accepted/Blocked/Unconfirmed` 根本到不了 `src/ecs/focus.rs:913` 的门卫；能到达并被 `:917` 的 `!= Confirmed` 丢弃的只有 `Yielded` 与 `Invalidated`。
   - ⇒ 这条路径上的门卫等价于「拦 `Yielded` 和 `Invalidated`」，`focus.rs:917` 另外三个取值在此处是惰性的（它们在别的调用路径上仍有意义，例如 `src/ecs/triggers.rs:2075-2082` 的 `dont_focus`）。
   - 两条终态都可达：`src/ecs/workspace.rs:1171-1185` 的 `eligible` 闭包要求窗口可见且在本 strip 内。
   - 「症状被掩盖」的猜测不成立：`workspace.rs:1188` 第二半检查的 `confirmed_entity()` 在切走 Space 后落在别的 Space 的窗口上，不满足 `eligible`，早退不发生，恢复继续。
   - 来源：InteractionContract ⑥.8、⑥.9；NativeEvidence 2.1 一致。

2. **门卫丢弃时无日志，而调用方提前打了「已恢复」的日志。**

   - `src/ecs/workspace.rs:1224-1230` 先在 `:1225-1229` 打 `restoring the Space's previous focus`，再在 `:1230` 调 `restore_focus_entity`。
   - 丢包发生在下游 observer `src/ecs/focus.rs:920`，且没有任何日志。
   - 而 `docs/LOGGING.md:80-90` 恰恰把这条日志指定为「焦点回弹」的唯一诊断签名。
   - ⇒ 按文档排查会得到一条「已恢复」而实际什么都没发生的证据链。
   - 来源：InteractionContract 根因 C、⑥.6；NativeEvidence 2.3 一致。

3. **`Unconfirmed` 探针耗尽后永不终结。**

   - `src/ecs/focus/activation.rs:108-110`：`PROBES.get(request.probes)` 为 `None` 时直接 `return`，不写任何终态。
   - 探测预算见 `activation.rs:99-116` 与 `PROBES`（`activation.rs:9-13`）。
   - 于是该请求永为 `pending()`，持续抑制 Space 恢复（`src/ecs/workspace.rs:1187-1190`）与层抬升（`src/ecs/focus/stacking.rs:216-219`），并继续被当成「待完成焦点」参与几何与命令定向（`src/ecs/reconcile.rs:1239-1241`、`src/commands/admission.rs:637-640`）。
   - 复验计时按 `time.elapsed() - submitted`（`activation.rs:111`），所以 Spool 主线程停顿不会额外消耗预算；`reconcile_activation` 每帧在 `PostUpdate` 运行（`src/ecs/focus.rs:574-577`）。
   - 触发形态是「已发出效果但读不到身份」：忙应用（`-25204`）、inventory 不完整、Mission Control 常驻。
   - `InteractionContract` 未复核此项，标记为本轮`新发现`以外的独立结论：由 `NativeEvidence` 2.2 首次指出，并指其比终态那条更重，因为 pending 抑制的是整条 Space 恢复 + 层抬升 + 命令定向。
   - 来源：NativeEvidence 2.1、2.2。

4. **`uncertain_effects` 只增不减，且漏登记已终结请求的迟到效果。**

   - 全仓只有三个落点：声明 `src/ecs/focus.rs:255`、唯一插入 `src/ecs/focus.rs:441-445`、查询 `src/ecs/focus/activation.rs:36-41`；该集合**从不清理或修剪**。
   - 插入条件是 `previous.submitted.is_some() && previous.pending()`，于是前驱一旦已成终态（`Confirmed`/`Yielded`/`Invalidated`）就永不登记，而终结恰恰发生在效果仍在飞的窗口期；写点：`src/ecs/focus.rs:966-976`、`src/ecs/triggers.rs:953`、`src/ecs/tiled_visibility.rs:231`、`src/ecs/reconcile.rs:1206`。
   - `Confirmed` 前驱同样不登记，于是新请求 B 的前两次复验可能读到自己刚发出的迟到效果（实测尾部可达 1.3s），被误判成外部稳定竞争即 `Yielded`。
   - 方向相反的第二处缺陷：集合只增不减，一个曾经「不确定」的身份**永远**免疫让权；该身份后来真的成为外部竞争者时，请求永远读不到证据、探针耗尽后永不终结（与缺陷 3 同一条出口）。
   - 载体是 `(Pid, WinID, Incarnation)` 三元组，与 `Yielded` 判定同键（`activation.rs:42-52`），没有「同一效果的时序窗口」概念，只有身份相等。
   - 让权门槛本身很强（`activation.rs:141-174`：唯一 frontmost 应用 → `focused_window_id` 可读 → inventory 完整 → wid 的 incarnation 唯一 → inventory 后再复核前端两次 → `observe_visible_window_space` 成功），但它读的是「此刻谁在前」，不是「这个前是谁造成的」。
   - 来源：NativeEvidence 4.1、4.2；代价量化见 4.3。

5. **`Blocked` 永不超时，且抑制不按 Space 过滤。**

   - 三处写 `Blocked` 全部早于 `submitted` 且紧跟 `return`（`src/ecs/focus.rs:984` / `:1011` / `:1020`），而 `submitted` 唯一写入点是 `src/ecs/focus.rs:1027`。
   - 因此 `Blocked` 恒等于「尚未尝过一次」，没有任何定时器、期限或探测预算作用于它（`src/ecs/focus/activation.rs:99-106` 要求 `submitted.is_some()`）。
   - 离开 `Blocked` 只有三条路：资格恢复后提交（正常）、entity/实例失效转 `Invalidated`（`src/ecs/focus.rs:966-976`）、被新的 `Explicit` 请求替换（`admit`，`src/ecs/focus.rs:438-452`）。
   - 抑制范围：`src/ecs/workspace.rs:1187-1190` 的早退谓词是 `snapshot.requested_entity().is_some()`，**不带 Space 过滤**，而 `FocusRequest` 明明携带 `workspace`（`src/ecs/focus.rs:96`）——于是 Space 1 里一个永久 `Blocked`（如 `window_unavailable`，`:990`）的请求会抑制**所有** Space 的自动恢复。
   - 口径补充（`NativeEvidence` 对 `PolicyModel` 的修正）：`Blocked` 不是死状态，`reconcile_activation` 每帧重审（`focus.rs:574-577`），长期滞留要求目标长期不可用（隐藏 Space 上的窗口、Mission Control、进程消失）。
   - 而「最小化但 Space 可见」的窗口**不会**停在 `Blocked`：它匹配 `src/ecs/params.rs:345-348` 的 `windows.get()`（只排除 `WindowUnavailable`；最小化只加 `WindowVisibility::Minimized`，`src/ecs/triggers.rs:699`）并**花掉那一次尝试**，而 `focus_with_raise`（`src/manager/windows.rs:1492-1501`）没有任何去最小化写入 ⇒ 对最小化窗口的一次尝试是结构性浪费。
   - 这暴露另一处口径不一致：资格判定 `focus.rs:981` 用的查询（`params.rs:210-212`）不看可见性，而恢复路径用 `get_tracked` 加 `is_visible()`（`params.rs:303-335`、`params.rs:267-269`），`workspace.rs:1171-1185` 的 `eligible` 闭包也按后者过滤。
   - 来源：PolicyModel 2.2、⑥.1；NativeEvidence 2.2 补正。

6. **`invalidate` 会覆盖已 `Confirmed` 的 `outcome`。**

   - `src/ecs/focus.rs:398-411`：只要 `requested_matches` 成立（`:410` 要求 `requested.entity == entity`），就无条件写 `request.outcome = ActivationOutcome::Invalidated`（`:409-411`），**不检查既有 outcome 是否已是 `Confirmed`**。
   - 触发者之一是临时生命周期事件：`src/ecs/triggers.rs:944-960`（`On<Add, WindowVisibility>`，最小化/隐藏）在 `:953` 发 `Invalidated`；`src/ecs/tiled_visibility.rs:224-234`（`On<Add, ParkedTile>`，停靠）在 `:231` 发 `Invalidated`。
   - 而门卫只放行 `Confirmed`（`src/ecs/focus.rs:911-921`），且 `submitted`/`requested` 写入后从不清理（`focus.rs:440-452`；全仓无 `requested = None`，`forget`（`focus.rs:547-559`）只清记忆，不动 `requested`）。
   - ⇒ 一次临时事件把一次成功确认升级为会话级封禁；门卫今天不是「保护一次预算」，而是把一次性生命周期噪音升级为会话级封禁。
   - 最小复现：聚焦 W 成功（`Confirmed`）→ W 最小化（被 `triggers.rs:953` 抹成 `Invalidated`）→ 取消最小化 → 切走 Space 再切回 → `workspace.rs:1224-1230` 明明要恢复 W，被 `focus.rs:913-919` 静默拦下；不需要任何让权或竞争窗口。
   - 来源：PolicyModel 2.1、⑥.3（记为对 Contract 7 的补正）。
   - **输入之间的分歧点，照实并列：** InteractionContract ⑥.2 明确`对任务前提的更正`，称「最小化恢复场景与这道门卫**无关**」——同 Space 内的「最小化 → 还原」压根不产生任何聚焦请求（`triggers.rs:1233` 尾部只 `reshuffle_around`；`triggers.rs:972-982` 只触发 `RetileWindow`），症状只在「失效后**重新进入该 Space**」这条链上出现。PolicyModel 2.1 与 NativeEvidence 2.3 则都把「最小化 → 还原 → 切走 → 切回」当作门卫丢弃的最小复现。两者对同一条序列的归因不同，本文件不代为裁决。InteractionContract ⑥.9 另称该路径「在普通操作序列下同样复现」，并按 ⑥.3 指出受阻的是「最近一次激活的那个窗口」（`requested` 是单槽，`focus.rs:137`、`:451`），用户学到的规则是「切回 Space 会恢复焦点，**除了我刚聚焦的那个窗口**」。

## 文档与实现的冲突

- **`docs/ARCHITECTURE.md:347-349`、`:544-548`** 承诺「切回 Space 时恢复该 Space 记住的焦点，走自动恢复路径」，`src/tests/interaction.rs:2211`（`returning_to_a_space_focuses_its_previous_window`）把它钉成测试；实现却在 `focus.rs:913-919` 拒绝恢复最近一次激活的窗口。
  - 这与 `ARCHITECTURE.md:733-736`「后续资格或通知不再补充尝试预算」**不冲突**：那句只约束同一次请求，而恢复走的是新请求（`src/ecs.rs:786-796`，`kind: Automatic`）。
- **`docs/wayfinding/declarative-state/issues/21-focus-activation.md:46`** 要求「真正的新 Space 激活事件与旧请求的再次执行必须分开建模」（`:52`、`:55` 写进了实施表），但代码只有 `Explicit | Automatic`（`src/ecs/focus.rs:606-610`）：Space 回切恢复（`workspace.rs:1230`）、move-follow 收尾（`src/ecs/native_space.rs:1491`）、`dont_focus` 保旧焦点（`triggers.rs:2082`）共用同一个 kind。
  - 唯一现成的来源差异是 `native_space`（`focus.rs:603`）：move-follow 传 `Some`（`native_space.rs:1490-1494`），Space 激活恢复传 `None`（`ecs.rs:792-793`）——一个可用的来源字段被用在别处（Space 归属）上。
  - 这是 `InteractionContract` 本次核对到的最重的文档/代码不符（⑥.5）。
- 同族字面冲突：`docs/wayfinding/declarative-state/issues/15-focus-retry.md:27`「尚未发出首次尝试时的资格阻塞不等于已经消耗一次尝试」与门卫把 `Blocked` 一并拦下；`issues/13-focus-yield.md:19`、`:33` 只描述**被动**恢复（环境恢复、资格变化），实现把它放大成「用户主动重新进入该 Space 也不恢复」；而 `issues/21-focus-activation.md:25`、`:73` 的字面只约束「**重发**」，门卫实现的却是「不接纳」。
- **`docs/LOGGING.md:80-90`** 把 `restoring the Space's previous focus` 指定为焦点回弹的唯一诊断签名，而该日志在触发**之前**就打（`workspace.rs:1225-1229`），真正的丢包点（`focus.rs:920`）沉默——文档指定的线索会骗人。
- 上一轮验收留下同一处悬置项：`docs/reviews/refactor-acceptance-2026-09-25.md:43` 写着「`focus.rs:914` 的终态闸门是否应收紧，请裁决」。
- 行为不一致（同一用户心智两类结果）：停靠（park）恢复走 `Explicit`（`src/ecs/tiled_visibility.rs:214-219` 的 `finish_restore` 调 `commands.focus_entity`，`src/ecs.rs:774-784` 判为 `Explicit`），因此**不受门卫影响**；而「最小化 → 还原 → 切回 Space」不能自动回焦点。同一类「窗口被隐藏又回来」的用户心智，行为却不一致。

## 处置决定（A 计划）

> **修订（2026-10-06）**：本记录写于 `declined`、`preference` 与每 Space `selection` 仍存在之时，这些名字已从代码删除，下面的处置按当时实现理解：
> - `declined` 位与让权否决已删除：`restoration_entity` 现在只是 Space 历史的最新合格项，让权不再否决恢复（用户接受由此产生的回弹闪烁）。
> - `preference`、`set_space_preference` 与 `space prefer-focus`（`Action::SetSpaceFocusPreference`）已删除。
> - `navigation_entity` 与每 Space `selection` 已删除：导航从携带 Space 的在途请求或实际焦点出发；Bar 与窗口边框改读 `FocusCoordinator::snapshot`。

修根因而非放宽症状：政策一位不动、门卫的存在不动，只改终态分类与作用域；全部写入点仍在 `FocusCoordinator` 内部（`issues/21-focus-activation.md:31` 禁止第二套竞争 writer），不新增模块、不新增 Resource。

- **`Invalidated` 拆出非终态 `Withdrawn`，表示临时撤离。**
  - 在 `FocusSignal`（`focus.rs:203-227`）新增该变体。
  - `apply_signal` 新增分支只做现在 `invalidate`（`focus.rs:391-407`）的观测侧工作（`next_generation()`、`observed` 命中则置 `Unresolved`、清 `resolving`），**不触碰 `requested.outcome`**。
  - 改写两个调用点：`triggers.rs:953`（最小化/隐藏；同函数 `:956-960` 的 `strip.remove` 是布局效果，保留）、`tiled_visibility.rs:231`（停靠；窗口仍在屏上，显然是临时态）。
  - `Invalidated` 保留给真正的身份丧失：`focus.rs:966-976`（entity 消失 / id 或 incarnation 不匹配）、`reconcile.rs:1206`、`triggers.rs:1338`、`triggers.rs:2101`（都与 `forget` 配套）。
  - 副作用：`Confirmed` 不再被临时事件覆盖，缺陷 6 一并修掉。
- **资格谓词加可见性。** `focus.rs:981` 现为 `effects.windows.get(request.entity).is_some()`（`params.rs:210-212`，不看 `WindowVisibility`），改为与恢复路径同口径的 `get_tracked` 加 `is_visible()`（`params.rs:303-335`、`params.rs:267-269`）。
  - 理由只写「两条路径口径一致」，不写成「已证实 macOS 会 deminimize」——Spool 没有任何 deminimize 写入（`src/manager/windows.rs:1084-1106`、`:1492-1501`），是否会自动提为 key 属于【L】。
  - 效果：被临时撤离的目标落到 `Blocked`（`focus.rs:982-995`）而**不消耗那一次**，正是 `issues/15-focus-retry.md:27` 的语义。
- **让权的否决落到 per-Space 的 `declined` 位。**
  - `TierMemory`（`focus.rs:59-66`）新增一位，形如 `declined: Option<(Entity, u64)>`（带 activation version，避免顺序歧义）。
  - 写入 `activation.rs:50-58`（让权成立时）；由 `admit`（`focus.rs:438-452`）与 `set_space_preference`（`focus.rs:1138-1140`）的新授权选择废止旧 `declined`（否则用户单击解锁的现状会被改成永久锁死）。
  - 读取只在 `restoration_entity`（`focus.rs:534-545`）的**两个分支**上过滤，让权后 Space 激活落到次新合格历史，而不是什么都不恢复——今日是门卫把整次恢复吃掉（连 `:544` 的回退也一起吃掉），这才是「不稳定」的来源。
  - **不得**改 `navigation_entity`（`focus.rs:529-532`）、`bar/state.rs:100-103`、`systems.rs:1361`、`inspection/spool.rs:176`：否决只属于恢复，不属于导航与展示。
  - **不得**改写 `preference` 以反映现实，依据 ADR 0011:70「Focus memory has no display counterpart and never aligns」；`selection = memory.any.last()`（`activation.rs:56`）保留，供导航使用。
- **抑制谓词按 Space 收敛。**
  - `workspace.rs:1187-1190` 的 `requested_entity()` 换成携带 Space 的查询（`workspace` 已在 `focus.rs:96`），使 Space 1 的永久 `Blocked` 不再抑制 Space 2 的恢复。
  - 门卫 `focus.rs:913-919` **保留终态那一半**，但把谓词收敛为「同一 entity + incarnation + 同一 Space」并与 `declined` 一致。
  - 不给 `Blocked` 加新定时器：分类修正后，恢复资格由既有的逐帧 `reconcile_activation`（`focus.rs:572-585`）与拓扑代际重审（`focus.rs:1006-1016`）自然触发；若仍要有界语义，那应是诊断字段（`activation.rs:72-83`），不是新定时器。
- **探针耗尽落终态。** `activation.rs:106-116`：`PROBES.get` 为 `None` 时把仍为 `Unconfirmed` 的请求落成终态诊断记录，使抑制（`workspace.rs:1188`、`stacking.rs:217`、`reconcile.rs:1239`）在 5s 后有确定出口。
- **不确定效果在发出时登记，并随时间修剪。** 在提交点之后（`focus.rs:1025-1030`）插入 `uncertain_effects`，并在终结/身份变更时给出确定的修剪规则，替代现在「等下一次 `admit` 才登记」（`focus.rs:441-445`）。此项不产生新的原生调用。
- **门卫加日志，并把来源分开建模。**
  - `focus.rs:913-921` 的 `return` 前补 `debug!`（`entity`、`window_id`、`incarnation`、被拦的 `outcome`），让 `docs/LOGGING.md:80-90` 的诊断签名不再骗人。
  - 按 `issues/21-focus-activation.md:46` 给来源增加第三种语义（拆 `FocusRequestKind`，或保留 `Automatic` 并加 `origin` 字段），使门卫只拦同类重放，而非按 `entity` 一刀切。
- **不可拆散的一条：`focus.rs:978-980` 的 `submitted` 早退必须与分类改动同时存在。** 否则一个已提交的请求会在窗口可见性抖动时二次写平台，击穿 `issues/21-focus-activation.md:68`——这是本计划最严重的坏结果，必须有终态回归测试钉住。
- **需要承认的代价（`NativeEvidence` ⑥ 的坏结果清单）。**
  - 探针耗尽落终态会失去迟到确认（`accept_activation_readback` 要求 `pending()`，`activation.rs:27-30`），且 `memory.selection` 保持指向请求实体（`focus.rs:449-450`），Bar 高亮可能长期指着一个没被聚焦的窗口。
  - 恢复路径放宽后在事件风暴下原生调用次数会上升，需要一个尚未设计的频率上限。
  - `issues/21-focus-activation.md:64` 的「零激活」要求必须保持：`focus.rs:1138-1140` 今日无 trigger，实现时**不得**让它去「重新资格化」。
  - `issues/21-focus-activation.md:73` 的「A 不复活」保持；但本计划让 Space 激活落到次新合格历史（W′ ≠ A），该行未描述这一情形，验收时需补子情形，否则该行从「可验证」退化为「可解释」。

## 被否决的替代方案及理由

- **只放行 `Invalidated`（改 `focus.rs:917` 一个条件）。**
  - 这是 `InteractionContract`（⑤(ii)、③ 第 3 步）与 `NativeEvidence`（⑥.3）共同推荐的最小改动，理由为 `Invalidated` 的写点（最小化/隐藏/停靠/身份变更）不含任何「此刻谁拥有原生焦点」的信息，而 `Yielded` 是「原生选择了别人」的正向结论。
  - **本计划否决它：治症状，不治分类。** 它不处理 `Invalidated` 覆盖已 `Confirmed` outcome（缺陷 6）、不处理 `Blocked`/`Unconfirmed` 的永生与跨 Space 抑制（缺陷 3、5）、也不处理 `uncertain_effects` 的登记时机（缺陷 4）。
  - 且门卫要按 outcome 分叉，`native_move.rs:2196-2222`（follow 保护）必须逐个回归；`InteractionContract` 自己承认若两者都放行（⑤(iii)）还必须先补来源分离。
  - **此处是输入之间的分歧点，照实并列，本文件不代为裁决**：`PolicyModel` 明确反对把门卫终态臂放宽成「只拦在途」（依据 `issues/21-focus-activation.md:73` 后半句与 `:44`，并指出「放宽后 1300 测试全绿」只证明无人测试它，不证明它不需要）；`NativeEvidence` 与 `InteractionContract` 则认为放行 `Invalidated` 不违反用户的「至多一次」裁决，因为 `ARCHITECTURE.md:733-736` 只约束同一次请求，而恢复是**新请求**。
- **直接删门卫。**
  - 会破坏 `src/ecs.rs:725` 的 follow 保护语义：`restore_focus_entity` 的注释承诺「Restores focus without superseding a pending native follow」，实现这句承诺的正是这段代码；`focus.rs:922-924` 的 `cancel_pending_follows` 只在 `Explicit` 时执行；`native_move.rs:2196-2222` 断言自动恢复不得激活不可见的源 Space。
  - 放宽会让「最小化 → 还原 → 切走 → 切回」这条链多出一次原生写入；若 macOS 正在做 Space 动画，这次写入可能落空并变成一次 `Unconfirmed`，反而让状态更脏。
- **零行为变更（只补日志与测试）。** `NativeEvidence` 明说「不反对但不充分」：缺陷 4.2 的登记时机修正不产生新原生调用，若必须零行为变更，至少应做该修正加日志。本文不采纳，因为它不解决门卫的终态臂，而症状是行为缺口、不是可观测性缺口。

## 未覆盖

- **真机验证：三份输入一份都没做。** `InteractionContract` 明说全部是代码与文档核对、无权在本机复现；`NativeEvidence` 明说未运行任何测试。用户报告的症状被采信为事实前提，不是验证过的观测（`InteractionContract` ④.5）。
- **需实测【L】（`NativeEvidence` ③、⑥）：**
  - macOS 是否会自动把最小化窗口提为 key（决定「对最小化窗口的一次尝试」是否结构性浪费）。
  - macOS 14 跳过 `make_key_window`（`windows.rs:1088-1091`）的实际后果——本机是 macOS 26.6.2，14 上的行为必须真机验证。
  - 「原生 tab 重建后焦点能回来、最小化后不能」这个可从代码预测的行为差异。
  - 「应用还在启动中」的单次失败率（仓库内无数据）。
  - 「焦点窃取保护 / 别的应用抢焦点」这一原因，仓库无任何相关判据。
- **推测【I】（`NativeEvidence` ③）：**
  - Space 切换动画期间的回读落点（Spool 自己的事务有 veto，`activation.rs:119-122`、`native_space.rs:599-601`，但用户用键盘切 Space 不置位该标志）。
  - 用户拖拽造成的前台变化可成为稳定竞争（回读不查 `MouseHeldMarker`）。
  - 系统弹窗/保存面板会成为 frontmost、inventory 完整且稳定，从而被判 `Yielded`；`FOCUS_REFERENCE_RESEARCH.md` 的 Evidence boundary 自述为「architectural inference」，yabai/Rift 源码里也没有 sheet 专门规则。
  - `Blocked` 长期滞留的具体形态（目标长期不可用）。
- **应用启动期风险一条的原始引用无效。** `NativeEvidence` ⑤ 用一处 `postEvent:` 注释论证「应用完成启动前投递会被静默丢弃」，但那条注释讲的是 Spool 自己的 `NSApplication` 唤醒器，与目标应用无关，不能作为证据。该结论只能按【推测】看待：启动期风险主要落在显式命令与 Space 恢复上（Spool 对新窗口本就只合成观察，`triggers.rs:2085`），而不在新窗口接纳。
- **需用户裁决（三份文件各自提出，本文件不代为裁决）：**
  - 用户主动切回 Space 触发的恢复是否算「新的明确操作」（`PolicyModel` ⑤-1；建议不必重裁，但结论不应由 entity 键的门卫决定）。
  - 让权后该 Space 的自动恢复应落到「次新合格已确认历史」还是「完全不恢复」（`PolicyModel` ⑤-2，需给 `issues/21-focus-activation.md:73` 补子情形）。
  - 是否允许位让权时改写 `preference`（`PolicyModel` ⑤-3，涉及 ADR 0011 边界改写）。
  - Bar/边框高亮应跟 `selection` 还是跟恢复意图（`InteractionContract` Q3，牵动 `issues/22-space-focus-presentation.md` 已裁决的展示语义；其建议先不做，留作独立一片）。
  - `InteractionContract` 认为 Q1 与 Q2 实为同一个决定，最小必答集是 Q1。
- **未覆盖的核实项（`InteractionContract` ④.2）**：若选「放行 `Invalidated`」，必须回归 `src/tests/native_move.rs:2196-2222`（automatic restoration 不得激活不可见的源 Space）与 `src/ecs.rs:725` 的「without superseding a pending native follow」是否仍成立——那两条保护靠 `workspace.rs:1188` 的 pending 早退，与 `Invalidated` 不重叠，但必须逐个回归。

## 来源

- `/Users/W/.omp/agent/sessions/-Workspace-Personal-spool/2026-09-25T13-45-40-604Z_01a0d8d0-89fc-7122-ad49-f41d00ffdee3/local/focus-policy-PolicyModel.md`（状态机与领域模型视角）
- `/Users/W/.omp/agent/sessions/-Workspace-Personal-spool/2026-09-25T13-45-40-604Z_01a0d8d0-89fc-7122-ad49-f41d00ffdee3/local/focus-policy-NativeEvidence.md`（平台现实与证据可靠性视角）
- `/Users/W/.omp/agent/sessions/-Workspace-Personal-spool/2026-09-25T13-45-40-604Z_01a0d8d0-89fc-7122-ad49-f41d00ffdee3/local/focus-policy-InteractionContract.md`（交互契约与用户心智视角）
- 参考：`docs/reviews/refactor-acceptance-2026-09-25.md`（前一轮已验收的 4 项修复，主题相邻但不同）
