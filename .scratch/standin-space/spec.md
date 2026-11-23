# 替身 Space 对账与错位重建规格

> **Status:** `ready-for-agent`

> 决策来源：`.scratch/standin-space/diagnosis.md`、`.scratch/standin-space/grill-round-1.md`、ADR-0021「替身切换采用先覆盖后撤离的即时次序」、ADR-0023「Maximize 是 Known Space 的瞬时布局模式」、ADR-0024「替身 Space 错位靠销毁重建收敛，不做迁移」。

## 问题陈述

替身窗口的 Space 归属由它第一次 `orderFrontRegardless()` 上屏时的前台 Space 决定，engine 既不传目标 Space，平台层也没有把窗口绑定到指定 Space 的接口。于是只要 `present()` 发生在「目标 Space 不是前台」的上下文里（后台 Space 的 maximize 退出、`SpaceChanged` 尚未被下一次 tick 采纳的窗口期、多显示器 owner screen 判定偏差），替身就会落在不该出现的 Space 上；复用已有替身窗口时它只会被抬到前台，不会被重新绑定。

用户看到的结果是：Chrome 的替身出现在第二个 Space 上，而原窗口其实还在第一个 Space。替身既不能靠移动修好（没有绑定接口），也不能靠 `CanJoinAllSpaces` 或 Managed 行为修好（前者让它出现在所有 Space，后者违反既有的非 managed 呈现契约）。用户还需要替身铺满容器的矩形不变量：一旦替身 frame 被 AppKit 夹紧或写入被拒，它不该靠下一张截图自愈。

## 解决方案

把替身纳入 reconcile 对账，发现不一致后**销毁并在正确的 Space 重建**：

- 每趟消费 Dirty Mark 的 reconcile 末尾，枚举「已呈现的替身窗口」，用平台层已有的 SkyLight 窗口 Space 查询读取它实际所在 Space；与 engine 的 `window_space` 真值比较。
- 实际 Space 不含应属 Space 时：先在待重建条目里捕获该替身当时的 content（上一张截图或无截图）与 snapshot target，再 `dismiss` 该替身（销毁窗口并清掉 present 缓存），**不尝试移动它**。
- 待重建只在目标 Space 成为 Visible Space 时兑现：用该 Space 的 owner display、缓存 rect 与捕获的 content 重新 `present`，并按捕获的 snapshot target 重新注册后台截图；后台期间保持标记，不提前重建。
- 同一窗口在矩形容差内不成立时先重写一次替身 frame；同一窗口再次被观测到矩形不一致才升级为销毁重建。
- 同一 tick 最多重建 2 个替身；同一窗口连续 3 次重建失败即放弃本轮，保留占位呈现并记日志；成功一次清零。
- 重建只重新呈现替身：不写真实窗口、不读真实窗口 live frame，content 用缓存截图，没有缓存就 `Snapshot(None)`。

这套动作只把「已呈现的替身事实」纳入对账，不改变窗口三态选择、不改变真实窗口的布局写入，也不引入 Managed collection behavior。

## 用户故事

1. 作为一个使用两个 Space 的 Chrome 用户，我想让替身只出现在原窗口所属的 Space，以便在第二个 Space 上看到的是第二个 Space 自己的内容。
2. 作为一个刚从 Space 1 切到 Space 2 的用户，我想让 Spool 自己发现替身贴错了 Space，以便不需要手动重启 daemon 或重开窗口。
3. 作为一个看到错位替身的用户，我想让 Spool 销毁那个贴错的替身，以便错误窗口立刻从场上消失。
4. 作为一个暂时离开目标 Space 的用户，我想让 Spool 记住「这个替身待重建」，以便目标 Space 再次前台时自动补上。
5. 作为一个停留在其他 Space 的用户，我不想看到 Spool 在后台提前重建替身，以便它不会在后台再贴错一次。
6. 作为一个切回原 Space 的用户，我想让待重建的替身在目标 Space 前台时重建一次且只重建一次，以便不闪烁、不重复创建窗口。
7. 作为一个替身被 AppKit 夹到相邻屏的用户，我想让 Spool 先重写一次 frame，以便小的夹紧偏差能当场收敛而不销毁窗口。
8. 作为一个替身尺寸反复被系统拒绝的用户，我想让 Spool 在第二次矩形不一致时才销毁重建，以便不会陷入「销毁—重建—再夹紧」的抖动环。
9. 作为一个使用多显示器的用户，我想让重建使用目标 Visible Space 的 owner display，以便替身不会被摆到另一块屏的 Space。
10. 作为一个在同一 Space 有多块屏的用户，我想让重建使用 owner display 的 frame，以便替身几何与现有 `visibleFrame` 规则一致。
11. 作为一个遇到连续重建失败的用户，我想让 Spool 在达到上限后停止尝试并记日志，以便不会让 daemon 在同一个窗口上空转。
12. 作为一个看到放弃重建的用户，我想让容器至少留下占位图标而不是完全空白，以便我知道那个窗口仍然存在。
13. 作为一个排查问题的维护者，我想在日志里看到 window id、期望 Space、实际 Space、重建次数与放弃标志，以便从日志直接定位是哪一个替身出错。
14. 作为一个使用 Stage Manager 或关闭平铺的用户，我想让所有待重建标记随 `dismiss_all` 一起清空，以便暂停后不会凭旧标记复活替身。
15. 作为一个停止 daemon 的用户，我想让待重建表在 `stop` 时清空且不持久化，以便下次启动从真实布局重新收敛。
16. 作为一个关注性能的用户，我想让检测复用 reconcile 已有的一趟，而不是额外引入高频定时器，以便空闲时不增加读取。
17. 作为一个关注窗口所有权的用户，我想让重建不写真实窗口、不读真实窗口 live frame，以便继续遵守无回读协议与「应用不持续管理窗口状态」原则。
18. 作为一个审查者，我想让这套行为有一条 ADR 记录「为什么销毁重建而不是迁移、为什么不用 Managed」，以便未来不会有人把它「修」回 Managed。

## 实现决策

### 检测时机与范围

- **触发点**：挂在一趟「已消费 Dirty Mark 且 Gate 开放」的 reconcile 末尾，与现有成员/布局收敛同一拍；`SpaceChanged` 已经 mark dirty，因此下一次 tick 自然覆盖「Space 变化后」。手动 reconcile 同样执行本次对账。不新增节流定时器，也不在事件回调里同步执行。
- **对账对象**：只对「当前已呈现」的替身窗口，不遍历全部受管窗口，也不对从未 present 过的窗口查询 Space。
- **读取内容**：每个已呈现替身需要三件事——engine 的 window id、它对应的 Spool 自有 NSWindow number、以及这个 NSWindow 实际所在的 Space 集合。Space 查询复用平台层既有的 SkyLight 能力；不读 AX。
- **读取失败**：SkyLight 读不到或返回空集合时**不算不一致**，不销毁、不重建，只记一条信息级诊断。瞬时读取失败不得触发破坏性动作。

### 「应属 Space」的唯一真值

- 以 `engine.window_space(window id)` 为唯一真值，不实现第二套优先级。
- 窗口同时出现在多个 Known Space 时取第一个命中；现有成员对账已经收敛这种重复，本路径不再复制一套裁决。
- 没有任何 Known Space 持有该窗口时（例如真实窗口刚消失但替身还在），不判为「贴错 Space」，交给既有 `retain_presented` / vanish 路径收敛。

### 不一致时的动作

- Space 不一致：`dismiss` 该替身，销毁窗口并清掉 present 缓存（矩形、截图缓存、snapshot 注册），**不做移动**，也不写真实窗口；随后把该 window id 标记为待重建。
- 矩形不一致分两级：第一次观测到替身 frame 与 `LayoutMemory.interaction_rect` 超出既有容差（原点 1pt、尺寸 2pt）时，只重写一次替身 frame；同一窗口在重写后再次被观测到矩形不一致，才按 Space 错位同样的路径销毁并标记待重建。矩形偏差触发的销毁复用 01 的连续失败计数，持续被夹紧的窗口同样在 3 次后放弃，避免无限重写—销毁—重建。
- 矩形比较的双方都是 Spool 自己的事实：期望值来自布局记忆，实际值来自 Spool 自有 NSWindow 的 frame。它不读真实应用窗口的 live frame，因此不违反无回读协议。
- 每次销毁都走同一条 `dismiss` 语义，保证 presented 缓存、截图缓存与 worker 注册一起清掉；不允许只 `orderOut` 而留下缓存。

### 待重建与重建

- 待重建标记属于呈现层，不持久化，不写入引擎状态；每条目只保存重建所需的 window id、目标 Space、rect、content 与 snapshot target。成功 `present`、窗口不再平铺、`dismiss_all` 三者之一清除标记。
- 重建条件：目标 Space 出现在当前 Visible Space 集合中。Visible Space 集合与 owner display 沿用既有 `visible_spaces` / `presentation_owner_display` 规则；同一 Space 出现在多块屏时用 owner display 的 `visibleFrame`。
- 反条件：目标 Space 不可见时保持待重建，不提前重建，也不在后台 rerun layout 来「顺便」修它。
- 重建内容：只重新 `present` 替身。不重放完整 `apply_layout`、不写真实窗口、不读 live frame、不重新计算三态。content 用销毁前捕获的上一张截图；没有截图时用 `Snapshot(None)`，等 snapshot worker 的 `Ready` 替换。`dismiss` 会清掉 `ManagedStandIns` 的截图缓存，因此捕获必须发生在销毁之前，不能指望 dismiss 之后再读缓存。
- snapshot target：销毁前存在注册的 target 时一并捕获；重建时重新 `register_snapshot`，否则替身会停在旧截图或空快照上不再刷新。三态模型下所有代理替身都注册 target（ADR-0025），因此重建时一律重新注册。
- 重建 rect 用 `LayoutMemory.interaction_rect` 的缓存值；没有缓存时放弃本次重建并按失败计数，而不是去读真实窗口几何。

### 防抖与放弃

- 单 tick 最多重建 2 个替身；超出上限的待重建条目留到下一个消费 Dirty Mark 的 reconcile，不排队到后台 continuation。已经存在待重建条目但本 tick 因上限未消耗时，必须 mark dirty 让下一趟 reconcile 兑现剩余条目，否则它们会永久停在后台。
- 重建成功后，若该窗口已不属于平铺（`tiling_window_ids` 不含它），同步删除待重建条目，不等下一次 `retain_presented`。
- 同一窗口连续失败 3 次：放弃本轮。计数在成功重建一次后清零；目标 Space 的可见性发生一次转换（可见→不可见或反向）时清除放弃标并允许新的一轮。
- 放弃后不再销毁/重建该窗口，但仍然画一个无截图的 Snapshot 占位（含徽标，一次），并记一条 Error，字段包含放弃原因。若这个占位替身本身也被读成错位，保持不动直到下一次可见性转换，不在同一轮内继续抖动。
- 连续失败计数只用于这条重建路径，不复用 ADR-0006 的 `retryStreak`，也不影响真实窗口的布局重试。

### 诊断

- 既有诊断级别固定为 `fault / error / notice / info / debug`，**不新增第六档**。用户口中的 `warn` 落为 `Notice`：错位发现、销毁、重建成功都记 Notice；放弃本轮记 `Error`。理由是 `DiagnosticLevel` 参与 `is_enabled` 阈值比较，新增档位会改变所有既有 sink 的语义，而 Notice 恰好表达「值得看一眼、系统仍在工作」。
- 新增诊断 category `standin-space`：它既不是「系统事实读取」（Desktop），也不是布局引擎自身的写入结果，而是「Spool 自有呈现事实与 engine 真值对账」的结论。ADR-0011 增加一条修订，把类别表从五类扩为六类；daemon 为这一层装配独立的 reporting 实例。
- 字段固定为：`window`（engine window id）、`expectedSpace`、`actualSpaces`（数组）、`standinWindow`（NSWindow number）、`rebuildCount`、`abandoned`。读取失败另记 `reason`。
- 一致且无动作的检测不打日志，避免每个 tick 刷屏；需要时由 Debug 级单独打开。

### 层与接缝

- 检测与决策放在 daemon 的呈现宿主（`EngineStandIns` / `ManagedStandIns` 这一层），因为它同时拥有「已呈现的 NSWindow 事实」和「present / dismiss 语义」。
- `EngineStandIns` 增加两个只读能力：枚举已呈现替身的 `(window id, NSWindow number)`，以及查询单个替身自有窗口的 frame。两者都从 presenter 已有的 `window_attributes` 与自有 NSWindow frame 读取，**不新开 SkyLight 直调**，也不让 `EngineHost` 直接持有 AppKit 细节。
- Space 读取通过既有 `DisplayAndSpaceReading::spaces_of_window`，传入的是替身的 NSWindow number；这正是现有 SkyLight 查询能接受的窗口身份。读取由 daemon 侧完成（呈现宿主从「已呈现替身」拿到 NSWindow number，再向 `DisplayAndSpaceReading` 查询），因此不需要让平台 presenter 自己依赖 desktop 端口，也不需要在域层新增端口方法。
- 唯一的确定性 seam 是既有的 `EngineHost` + scripted desktop/fake `EngineStandIns`：fake 可以注入「替身被钉在错误 Space」「目标 Space 转为前台」「读取失败」三种事实，并记录 present/dismiss 次序。domain 只补 `LayoutMemory` 的矩形期望读取，不新增第二套状态。
- `spool-platform` 只把 Spool 自有 NSWindow 的 number/frame 暴露给上层；产品视觉与 collection behavior 不变，**维持 `Transient | IgnoresCycle`、非 `CanJoinAllSpaces`、非 Managed**。

### 生命周期交互

- `dismiss_all`（Stage Manager 暂停、关闭平铺）与 `stop` 一律清空待重建表与失败计数，不持久化。
- 诊断实例：呈现宿主本身没有 `DiagnosticsReporting`，本次给它注入一个独立的 reporting 实例，生产装配用 `FileDiagnostics::new(log_path, DiagnosticCategory::StandinSpace)`；不让 `EngineHost` 的 engine 诊断 sink 冒充 stand-in 诊断。
- 真实窗口消失、被还原为 Normal/Centered、切到 Floating 或跨 Space 移走时，既有 `retain_presented` / `vanish` 路径继续负责 `dismiss`；待重建条目随之删除。
- Maximize 退出在后台 Space 触发时，本路径不改变既有 `exit_maximize_in_space` 行为，只负责在下一趟对账里发现并纠正被错放的替身。

### 长期原则

- 应用不持续管理窗口状态；凡是周期性同步都不写焦点、不做回读。
- 重建属于一次性动作，不进入循环路径：只在「刚发现错位」与「目标 Space 刚成为前台」两个边沿触发，不对每个 tick 重复执行。

## 测试决策

**什么算好测试。** 只测调用方可观察的事实：已呈现替身的实际 Space 归属被读到什么、`dismiss` 是否发生、待重建标记是否存在、目标 Space 前台后 `present` 的次数、单 tick 数量上限、失败计数与放弃日志。不要断言私有函数调用顺序，也不要为测试暴露 production 可变旁路。

**唯一确定性 seam。** 复用 `EngineHost` + scripted desktop + fake `EngineStandIns`。fake 需要能表达「已呈现的 (window, NSWindow number)」「每个 NSWindow 的 Space 集合」「每个替身自有 frame」，并记录 present/dismiss 事件。Space 读取失败用 scripted desktop 的 per-window 失败开关表达。

**必须覆盖的确定性行为：**

- 替身被钉在错误 Space：对账后该替身收到 `dismiss`，且其 window id 出现在待重建表。
- 目标 Space 尚不可见：不发生重建 `present`，待重建表保持该条目。
- 目标 Space 成为前台：发生且只发生一次重建 `present`，使用目标 Space 的 owner display frame 与缓存 content。
- 单 tick 有 3 个以上待重建条目时，只重建前 2 个；剩下 1 个在下一个消费 Dirty Mark 的 reconcile 重建。
- 同一窗口连续 3 次重建后仍被读成错位：记 Error（`abandoned=true`），不再尝试第 4 次；成功后计数清零、允许下一轮。
- 矩形第一次不一致：只重写一次替身 frame，不 dismiss；第二次仍不一致才 dismiss 并标记待重建。
- Space 读取失败或返回空：不 dismiss、不重建，只记信息级诊断。
- `dismiss_all` 与 `stop` 清空待重建表；清空后不会在后续 tick 出现重建 `present`。
- 所有重建路径都不产生真实窗口写事件；不产生 live frame 读取。

**真机测试决策：**

- 新增 `RM-CAPTURE-002`（desktop-disruptive，profile：`macos-27`、`multi-space`、`skylight`、`visual-observation`）：两个 Space、一个 Chrome 替身；在 Space 1 进入代理态后切到 Space 2 触发全局退出 maximize，确认 Space 2 不出现替身；再切回 Space 1，确认替身在 Space 1 重建一次且只一次。
- `RM-CAPTURE-001` 继续作为 collection behavior 契约：替身仍为 level 0、transient、非 managed、非 all-Spaces。
- 缺少 `multi-space`、`skylight` 或 `visual-observation` 时，真机票保持 BLOCKED，不以 deterministic 测试冒充 PASS。

## 不在范围内

- 把替身窗口移动到目标 Space；平台没有绑定接口，本规格明确不做迁移。
- 修改 `collectionBehavior` 为 Managed；这会破坏既有非 managed 呈现契约。
- 引入 `CanJoinAllSpaces`；那会让替身出现在所有 Space。
- 回读真实应用窗口的 live frame，或让重建走完整 `apply_layout`。
- 新增 IPC/RPC 命令、用户配置项或 CLI 观察命令。
- 把待重建表持久化到磁盘，或在 daemon 重启后恢复。
- 改写 `SpaceChanged` 事件路径本身的同步模型；本规格只在既有 reconcile 末尾追加对账。

## 补充说明

- 本规格只定义待实现契约，不声明任何 ticket 已通过 deterministic、E2E、system 或真实机器验收。
- `diagnosis.md` 中「Space 归属是首帧决定的」仍是本规格的事实基础；`grill-round-1.md` 的 13 条答案为已定决策，本规格不再重问。
- 修改替身、Space/display、呈现或布局记忆的实现票必须按仓库规则读取 `docs/agents/real-machine-regression.md`，并把真机项登记为 `待人工验收`。
- `docs/agents/command-flow.md` 描述的事件/命令次序不变；重建只是一次一次性 present，不新增命令路径。

## 实现 ticket

依赖顺序为 `01 -> 02 -> 03`：

1. [01: 发现替身贴错 Space 后销毁并在目标 Space 重建](issues/01-destroy-and-recreate-misplaced-standin.md)
2. [02: 替身矩形不一致的两级收敛](issues/02-standin-rect-mismatch-two-tier-convergence.md)
3. [03: 真机观察错位替身的销毁与重建](issues/03-observe-misplaced-standin-recovery.md)

01 打通「检测 → 销毁 → 待重建 → 前台重建」的最小闭环并带防抖与诊断；02 在同一对账骨架上补矩形不变量；03 用双 Space 真机场景验收平台事实。
