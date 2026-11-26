# Grill Round 1 — 替身窗口纳入对账（Space + 矩形）

> 技能：`w-grill-with-docs`（grilling + domain-modeling）
> 状态：第 1 轮，等待用户作答。未写实现代码，未建票。
> 依据：`.scratch/standin-space/diagnosis.md`（上一轮诊断，已通过）

## 设计树（本轮已定 / 本轮待定 / 下游未解锁）

```
目标：替身贴错 Space 时自己发现 → 销毁 → 在正确 Space 重建
│
├─ [待定 Q1] 对账范围：只查 Space，还是 Space + 矩形？
│   └─ 若含矩形 → [下游] 矩形容差取 ORIGIN_TOLERANCE/SIZE_TOLERANCE 还是更宽？
│   └─ 若含矩形 → [下游] 只查替身窗口自身 frame，还是同时查真实窗口 frame？
│
├─ [待定 Q2] “应属 Space”的真值来源：engine.window_space 是否唯一？
│   └─ [下游] 窗口同时出现在多个 Known Space 时取哪个？
│
├─ [待定 Q3] 检测频率与触发点：tick 每次都查、还是 Space 变化 + 低频？
│   └─ [下游] 查询失败（SLS 读不到）时是否算不一致？
│
├─ [待定 Q4] “待重建”标记的生命周期：谁拥有、何时清除、是否持久化？
│   └─ [下游] 窗口在等待期间被关闭/移走，标记怎么收敛？
│
├─ [待定 Q5] 重建的“目标 Space 前台”判定：Visible Space 还是 active display 的 current Space？
│   └─ [下游] 多显示器同 Space 时按哪块屏的 frame 重建？
│
├─ [待定 Q6] 防抖：单 tick 重建上限、连续失败阈值与“放弃本轮”语义
│   └─ [下游] 阈值计数何时重置（成功一次？Space 变化？daemon 重启？）
│
├─ [待定 Q7] 失败/放弃后的可见状态：真实窗口仍 parked，替身已销毁，用户看到什么？
│
├─ [待定 Q8] 观测与日志：事件级别、category、字段（是否含 window number / space id）
│
├─ [待定 Q9] 检测能力放在哪一层：ManagedStandIns / EngineStandIns 新方法，还是 EngineHost 直接读？
│   └─ [下游] fake 测试如何注入“替身被钉在错误 Space”？
│
├─ [待定 Q10] 重建与既有 Layout Memory / effect 记账的关系：重建后是否重放同一 effect？
│   └─ [下游] 重建时要不要先 park 真实窗口（它已经 parked）？
│
├─ [待定 Q11] Stage Manager / tiling off / shutdown 与“待重建”标记的交互
│
├─ [待定 Q12] 术语：是否把 “Stand-In Space Mismatch / Pending Re-create” 写进 GLOSSARY.md
│
└─ [待定 Q13] 是否需要新 ADR（不可逆 + 意外 + 有取舍）
```

## 本轮问题（frontier）

❓ **Q1** - **对账范围：只查 Space，还是 Space + 矩形？**：你的策略写的是「替身窗口纳入对账（Space + 矩形）」。但本轮诊断已证明替身 placement 的唯一根因是 Space 首帧归属；矩形是否会成为第二个独立不变量，需要明确。三种选择：
（a）只对账 Space：替身实际所在 Space ≠ engine 应属 Space 就销毁重建；
（b）Space + 矩形：另外要求替身 frame 与 `LayoutMemory.interaction_rect` 一致，不一致也销毁重建；
（c）Space 对账，矩形只记诊断不触发销毁。

➡️ 推荐 (c)。理由：`present()` 已经每趟写 rect（`system_standin.rs:240`），矩形偏差通常是写入被拒/夹紧，属于既有 Unconfirmed Retry 的收敛范围；把矩形也变成销毁条件会引入「AppKit 把 frame 夹到相邻屏 → 销毁 → 重建 → 再夹」的抖动环。矩形作为观测字段能帮你定位跨屏 owner 问题，但不驱动重建。

---

❓ **Q2** - **“应属 Space”的真值来源**：`engine.window_space(WindowId)`（`engine.rs:471`；`known_spaces.rs:786`）返回**第一个**包含该窗口的 Known Space。若窗口同时出现在两个 Known Space（诊断里提到 full-screen/镜像以及 `forget_windows_from_other_spaces` 的时序），这个“第一个”是否仍是你要的真值？

➡️ 推荐“是，但有约束”：以 `engine.window_space` 为唯一真值，并要求所属 Space 是 **Known Space**；同时显式接受“窗口同时属于多个 Known Space 时，第一个命中即真值”，因为 `forget_windows_from_other_spaces_and_dismiss` 已经在每次成员对账里把这种重复收敛掉。不要在检测路径里再实现一套“多个 Space 的优先级”。

---

❓ **Q3** - **检测频率与触发点**：你要求「在 reconcile tick 和 Space 变化后」都查。请确认具体形态：
（a）每个 tick 只要 Dirty Mark 被消费就查一次；
（b）只在 Layer 为 `SpaceChanged` 的 tick 和手动 reconcile 时查；
（c）每次 tick 都查，但最多每 N 毫秒一次（例如 250ms 节流）。

➡️ 推荐 (a)：挂在“tick 已消费 Dirty Mark 且 Gate 开放”的那一趟（与 `sync_windows` 同位置），不额外引入节流。理由：Space 错位的根因是 present 首帧，而 present 只发生在 layout 前后；把检测放在同一趟 reconcile 的末尾能保证“刚 present 完就核对”，漏检窗口最小，也不会在空闲 tick 制造 SkyLight 查询。`Engine Loop` 现在本来就能空闲不查询（ADR-0011-session-window-set-polling）。

---

❓ **Q4** - **“待重建”标记的生命周期**：检测到错位后销毁替身并置标记。这个标记的归属与清除条件是什么？
（a）`ManagedStandIns` 内部 `BTreeMap<WindowId, PendingRecreate>`，成功 present 或窗口从 `tiling_window_ids()` 消失时删除；
（b）`EngineHost` 里的独立表，跟着 Known Space 一起存；
（c）不持久化，daemon 重启自然清空。

➡️ 推荐 (a) + (c)：标记属于呈现层（它描述“这个 window 需要一个新替身窗口”），不进入 `LayoutMemory`，也不跨重启。清除条件固定为三者之一：成功 `present()`、窗口不再属于任何 `tiling_window_ids()`、`dismiss_all()`/`stop()`。理由：标记不是布局真值，放进 engine 会造出第二套“代理窗口状态”，违反 ADR-0016/ADR-0021 的单一真值。

---

❓ **Q5** - **重建的“目标 Space 成为前台”判定**：在多显示器上“前台”可能不止一个 Space。用哪个集合？
（a）`visible_spaces()`（当前所有 display 的 current Space，按 owner display 去重）；
（b）`desktop.active_space()`（`SLSGetActiveSpace`，单值）；
（c）engine 的 `current_space`。

➡️ 推荐 (a)：只有 `visible_spaces()` 直接对应“这批替身该在哪些屏幕上出现”，且它已经是 `sync_standin_visibility` 的输入。`active_space()` 是全局单值，多屏时会漏掉副屏的 Space；`engine.current_space` 只是上次 adopt 的结果，可能滞后于真实前台（诊断的假设 B）。

---

❓ **Q6** - **防抖：单 tick 上限与连续失败阈值**：你的要求是“同一次 tick 重建数量设上限，并对同一窗口连续失败计数，超过阈值就放弃本轮并记日志”。请确认数值与语义：
- 单 tick 重建上限：推荐 1 个（一次只重建最久等待的一个）；
- 连续失败阈值：推荐 3 次；
- “放弃本轮”是否意味着本轮不再尝试，但标记保留、下个 tick 再试？

➡️ 推荐：单 tick 1 个、阈值 3 次、放弃本轮 = 本轮停止尝试但保留标记并在下个 tick 重新计数（不是永久放弃）。理由：重建是“销毁 + 创建 + 首帧 order front”三步，批量重建会在一个 Loop 内放大卡顿和闪烁；逐 tick 一个能把最坏情况摊平，同时保证多个错位替身最终都能收敛。阈值 3 次能把“目标 Space 反复不是前台 / 首帧持续落错”与瞬时抖动区分开。

---

❓ **Q7** - **放弃后的可见状态**：替身已销毁、真实窗口仍 parked（离屏），用户会看到该容器空白。是否接受这个中间态，还是要在放弃后提供降级呈现？

➡️ 推荐“接受空白 + 诊断”，不做降级。理由：备选降级只有“在错误 Space 重新贴一个替身”（正是要修的问题）或“把真实窗口拉回屏上”（违反 ADR-0023 的 park 语义，且会露馅）。放弃时应打一条 Error，包含 window id、期望 Space、实际 Space、失败次数；用户可从日志定位。

---

❓ **Q8** - **观测与日志**：检测发生时要记什么级别、哪个 category、哪些字段？
（a）只在销毁时打 Error；重建成功打 Notice；
（b）每次检测（含一致）都打 Debug，不一致打 Error，重建打 Notice；
（c）只打 Error。

➡️ 推荐 (b)，category 用 `desktop`（Space 归属是系统事实）而不是 `engine`。字段：`window`、`expectedSpace`、`actualSpaces`（数组）、`standinWindow`（NSWindow number）、`attempt`。理由：ADR-0011 要求按层分类；`presented_count`/window number 目前完全不可见，这是唯一能把“销毁的是不是正确的 NSWindow”串起来的证据。

---

❓ **Q9** - **检测能力放在哪一层**：`spaces_of_window` 在 `DisplayAndSpaceReading`，`SystemStandInPresenter` 已有 `window_attributes()`（含 NSWindow number，`system_standin.rs:86`）但 `EngineStandIns` 没暴露它。三种接法：
（a）在 `ManagedStandIns` 新增 `presented_windows() -> Vec<(WindowId, WindowId)>`（engine id → NSWindow id），由 `StandInPresenter` 增加一个方法；
（b）在 `EngineStandIns` 增加 `presented_window_numbers()`；
（c）`EngineHost` 直接持有 presenter，绕过 trait。

➡️ 推荐 (b)：把“替身已呈现的 NSWindow number”变成 `EngineStandIns` 的一等事实，`ManagedStandIns` 从底层 presenter 取。理由：`SystemStandInPresenter` 的 `window_attributes` 已经暴露 window number（`system_standin.rs:86`），只差一条穿透路径；放在 trait 上能让 fake presenter 注入“钉在错误 Space”的场景，而 (c) 会让 `EngineHost` 直接依赖 AppKit 细节。

---

❓ **Q10** - **重建与 Layout Memory 的关系**：重建时是否重放 `LayoutMemory.has_standin_proxy(window)` 记录的 effect？
（a）重建只做 `present(window, memory.interaction_rect(window), 相同 content)`；
（b）重建走完整 `apply_layout`（会重新读取 live window / limits）；
（c）重建只 `present`，但不碰真实窗口。

➡️ 推荐 (c)：重建只重新 `present` 替身，不写真实窗口、不读 live frame。理由：真实窗口已经在离屏，geometry 由现有 layout 负责；重建的目标只是“换一个 NSWindow 到正确 Space”，不应触发第二轮几何写入（这也会违反“不引入回读几何”的约束）。content 取 `last_screenshots` 缓存，没有缓存时先用 `Snapshot(None)`，等 worker Ready 再替换。

---

❓ **Q11** - **与 Stage Manager / tiling off / shutdown 的交互**：Stage Manager 打开时当前代码会 `standins.dismiss_all()`（`reconcile.rs:94`），tiling off 也会 `dismiss_all()`（`engine_host.rs:412`）。这些路径要不要同时清掉“待重建”标记？

➡️ 推荐“是”：`dismiss_all()` 语义是“呈现层整体暂停”，必须同时清空待重建表；否则 Stage Manager 关闭后旧标记会让替身在没有 layout 依据时复活。shutdown 的 `stop()` 同样清空，不持久化。

---

❓ **Q12** - **术语**：是否在 `GLOSSARY.md` 增加两个条目？

➡️ 推荐“是，只加一条”：`**Stand-In Space Reconcile（替身 Space 对账）**`——在每次 reconcile 末尾把已呈现替身的实际 Space 与 `window_space` 比较，不一致就销毁并在目标 Space 变为 Visible Space 后重建。“Pending Re-create”作为它的内部状态不单独立词，避免把一个实现细节升成领域概念。

---

❓ **Q13** - **是否写 ADR**：这个决策是否满足三条（难以逆转、脱离上下文会意外、有真实取舍）？

➡️ 推荐“写一条短 ADR”，标题《替身 Space 错位靠销毁重建收敛，不做迁移》。理由：它否定了“移动窗口到正确 Space”这条看起来更优雅的方案，并明确“不使用 Managed collectionBehavior”；这两个决定都会让未来的读者反问为什么；同时它与 ADR-0021（先覆盖后撤离）和 ADR-0023（Maximize 瞬时状态）有明确互动，值得单点记录。内容应短：决策、为什么不迁移、重启时机、防抖上限。

---

## 作答方式

直接按编号回答即可（例如 `Q1: c`），或指出你不同意哪一题的推荐并给出替代。回答后我会重算 frontier、写第 2 轮，并把已定的术语/ADR 草稿落到 `.scratch/standin-space/`（不会提前改 `GLOSSARY.md`/`docs/adr/`，除非你明确要求）。
