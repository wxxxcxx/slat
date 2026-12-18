# Maximize 是 Known Space 的瞬时布局模式

> Status: Accepted. 2026-11-23.

`maximize` 不是原生 macOS 全屏，也不是第二份 Window Chain。它是一个 Known Space 上的瞬时布局模式：记录正在放大的 WindowID、该窗口原本的层级与 frame；其余仍留在 Window Chain/Floating Layer 中的窗口只是在这一模式下获得 offscreen park effect。Window Chain、Slot Profile、Focus Owner、Floating Layer 顺序与 `user_floating` 继续是唯一持久布局真值，退出时按当前链与 profile 重建原布局。

这样选择是因为 maximize 必须同时覆盖平铺与浮动窗口、必须在焦点切换后仍能可靠还原，并且不能让“放大时的窗口列表”成为链之外的第二种真值。把被放大窗口从链中移除会丢失槽位与 profile 的对应关系；把其余窗口移出链会改变插入/关闭语义。临时 park 与现有代理态共享同一 Layout Memory parked 投影，因此退出、rescue 与 daemon restore 都不需要新增第二套停放记录。

退出路径固定为再次按 Alt+Enter、被放大窗口关闭、daemon 重启与显示器拓扑变化。显示器变化取消模式后，下一次布局使用新 `visibleFrame`；不尝试把旧的最大化 frame 跨拓扑续命。新出现的标准窗口若非 sheet/dialog/保存面板，立即进入 offscreen park；这些拒绝写入的窗口由后续 dirty reconcile 幂等重试，不等待、不回读。

## 考虑过的方案

- **把被放大窗口移出 Window Chain，单独保存 frame**：否决。会丢失焦点、槽位、比例与关闭后的回退语义，并需要链之外的第二种窗口列表。
- **把其余窗口从 Managed Window 中移除**：否决。它们会失去对账、关闭跟踪与 Space 归属；临时停放在链内更接近现有代理窗口模型。
- **用原生 fullscreen / `AXFullScreen`**：否决。用户要求保留菜单栏与 Dock，语义是铺满当前显示器 `visibleFrame`。
- **为最大化新建第二个 layout tree**：否决。Window Chain 与 Slot Profile 已是唯一平铺真值；第二次重建的树只增加同步面。

## Amendment（2026-12-06：Maximize 升级为 Space 级显示模式 Monocle）

item #150（owner 三轮拍板，决策正文 `.scratch/focus-truth-monocle/spec.md`）把本文的「放大某一个窗口」升级为「**让这个 Space 始终只显示当前焦点窗口**」。本文的布局真值结论全部保留：不新建第二套布局树，不改 Window Chain、Slot Profile、Focus Owner 或 Floating Layer 顺序，其余窗口只用临时 offscreen park。改动只在模式语义、目标选择与退出路径。

裁决：

1. **模式语义**：每个 Known Space 有一个 `monocle` 标记，开 = 该 Space 进入 **Monocle**。它按 Space 独立（一个 Space 专注、另一个 Space 照常平铺）、**会话内有效、不持久化**（与 Maximize Return Frame 同口径，daemon 重启即消失）。活动放大状态仍是本文原有的那份记录（目标窗口、返回 frame、停放窗口集合、层级），不因为模式化而新增第二种状态。
2. **目标跟随焦点，不再由一次按键钉死**。目标规则只对**可见 Space** 求值，四支：
   - 焦点是**该 Space 的平铺窗口** → 目标 := 它（已经是目标则无操作）；
   - 焦点是**浮窗**或**非受管的标准窗口** → 目标 := 无：先把旧最大化窗口还原成普通布局，**不放大新焦点**；焦点回到平铺窗口时再放大；
   - 焦点是**非标准窗口**（sheet、对话框、保存面板、菜单、tooltip，沿用现有标准窗口分类）→ 目标不变，布局不抖；
   - 焦点是**别的 Space** 的窗口 → 本 Space 不求值，状态冻结。

   求值触发点是焦点变化、Space 变化、Monocle 开关、目标窗口消失与显示器拓扑变化。**目标永远只可能是平铺窗口**——浮窗与未受管窗口不会被放大。
3. **目标交接 A → B 是直接交接**，不是「整体退出再整体进入」：只有 A 与 B 产生可见写入（A 退回或离场、B 放大到目标矩形），其余窗口保持停放、**不闪现**。B 的 Maximize Return Frame 取「无放大布局下 B 的容器矩形」。目标矩形几何不变（ADR-0038 §6 的 ring 内缩矩形），本节不改几何。
4. **退出路径改写**：
   - 再次触发开关 → 退出活动放大、全部还原、清 `monocle` 标记；
   - **目标窗口关闭** → 按第 2 条重新求值：同 Space 还有平铺焦点就放大它，否则回到普通布局；**Monocle 保持开**；
   - **daemon 重启** → 随 restore 还原窗口，Monocle 不保留；
   - **显示器拓扑变化** → 取消活动放大（本文现行规则不变），Monocle 保持开，下次求值再放大；
   - **tiling 关闭** → 与 Clear Tiling Presentation 一致。
5. **快捷入口沿用现有 Maximize 动作名**（配置串 `maximize` 不改名），本次不新增 CLI/RPC 入口。用户记住的仍是那个组合键；变的是它按 Space 开关一个模式，而不是对当前窗口做一次性放大。
6. **边界**：`maximized` 的 backdrop 边框与层级不变（ADR-0029 同日 Amendment 只是把 `focus` 状态从底板集合里删掉）；Monocle 与焦点环互不依赖——环是纯事件驱动的过渡，Monocle 是布局模式，任一方关闭都不影响另一方。

后果：

- 「按一次放大一个窗口、再按一次还原」这个用户可见行为消失，替换为「按一次让整个 Space 跟随焦点」。这是行为升级，不是纯重构。
- 放大状态的生命周期与焦点绑定，因此它必须能承受快速连续切窗：交接过程只写 A 与 B，不重建停放集合，也不重排其余窗口。
- 真机观感项：交接不闪其他窗口、sheet 抢焦点时不退出、多个 Space 各自独立、目标关闭后自动换人。全部登记为 `待人工验收`。

一致性：GLOSSARY「Maximize」改写为指向本模式的入口名，新增「Monocle（单窗显示模式）」；「Maximize Return Frame」词条不变。ADR-0029 与 ADR-0038 同日 Amendment 分别记录 `focus` 状态退役与焦点环的层级。

## Amendment（2026-12-06：Monocle 的目标规则第 2、3 支修正——可平铺的浮窗也放大，非标准的先判后冻）

item #150 真机（owner：Obsidian 从菜单打开文件时弹出系统打开文件面板，布局被还原、Monocle 被临时退出）。根因是判定顺序：判定先看「焦点在 Floating Layer」再看「是不是非标准窗口」，于是**浮动的非标准窗口（系统 Open/Save 面板）落进了第 2 支**（还原），而不是第 3 支（冻结）。owner 同时改了第 2 支的取舍。

裁决：

1. **判定顺序改为「先分类，再分层」**：先按既有标准窗口分类判「非标准窗口（sheet / 对话框 / 保存面板 / 菜单 / tooltip）」→ 目标不变、布局冻结；只有标准窗口才进入「平铺 / 浮动」的分支。这样系统 Open/Save 面板无论被报成浮动还是未受管，都落在冻结支。
2. **第 2 支收窄为「浮动或未受管的**标准**窗口」并改为放大**：焦点落在**可平铺的标准窗口**（无论它在 Floating Layer 还是未被受管）时，**把它当作 Monocle 目标放大**（沿用本文原有的「maximize 同时覆盖平铺与浮动窗口」与 `MaximizeState.layer` 记录），而不是还原旧目标。理由：浮动的标准窗口同样是用户此刻要看的东西；先还原再等焦点回平铺会白抖一次。
3. **第 1 支不变**：焦点是本 Space 的平铺窗口 → 目标 := 它。
4. **第 3、4 支不变**：非标准窗口冻结；别的 Space 的窗口不求值，状态冻结。
5. **交接对称**：平铺目标 ↔ 浮动目标之间也是直接交接（只写 A 与 B），其余窗口保持停放；退出时按 `MaximizeState.layer` 把目标窗口放回它原来的层。

一致性：GLOSSARY「Monocle」词条的目标规则描述随之改为「目标可以是本 Space 的平铺窗口或可平铺的标准窗口；非标准窗口冻结布局」。

## Amendment（2026-12-07：受限目标居中，被替身覆盖的目标先还原再放大）

item #164 真机（owner）：① 有最大尺寸限制的窗口（如「系统设置」）进入 Monocle 时不能铺满 `visibleFrame`，会停在偏离中心的位置；② 焦点窗口当前由**替身呈现/park** 时，进入 Monocle 没有把真实窗口还原回来。

裁决：

1. **目标几何改为「限制感知 + 居中」**：进入时读一次目标窗口的 `size_limits`。
   - 允许铺满 `visibleFrame` → 仍按 ADR-0038 §6 的 ring 内缩矩形（现状不变）；
   - 不允许 → 目标尺寸按轴取 `min(visibleFrame, limits.max)`，位置在 `visibleFrame` 内**居中**；
   - limits 读不到 → 退回铺满矩形并出一次有界诊断（不静默改变行为）。
2. **被覆盖的目标先还原**：进入时若 `MaximizeState` 记录 `target_was_proxy` 或 `target_was_parked`，先按既有 cover/park 还原路径把真实窗口抬到可见位置、撤掉替身，**再**写放大目标；还原写入被拒 → 照常落位放大并出诊断（沿用三类降级）。
3. **既有「替身覆盖一帧后由引擎 loop 的实时事实检查撤下」的策略不变**（两条既有测试固定了它）；本修订不要求在进入趟内同步撤替身。
4. 退出路径不变：仍按 `MaximizeState` 记录的 layer 与 return frame 回位。

一致性：GLOSSARY「Monocle」补一句「目标受尺寸限制时按 limits 的最大值居中」。ADR-0038 §6 的 ring 几何仍适用于允许铺满的目标。

## Amendment（2026-12-19：Alt+Enter 从 Space 级 Monocle 改为单窗口最大化）

`.scratch/window-maximize/spec.md` 与 ticket 01 把 `Alt+Enter`（`EngineCommand::Maximize`）从「让整个 Space 跟随焦点」改回**针对当前活跃窗口的单窗口最大化**，并保留本文的布局真值结论：不新建第二套布局树，不改 Window Chain、Slot Profile、Focus Owner 或 Floating Layer 顺序，其余受管窗只用临时 offscreen park（无替身）。

裁决：

1. **进入与退出**：当前 Space 未处于最大化态时，按 `Alt+Enter` 通过实时焦点读取锁定当前窗口，支持受管平铺窗与标准浮窗（浮窗在替身态先还原真窗，受限窗在 `visibleFrame` 内居中）。当前 Space 内其余所有可停车的受管平铺窗与标准浮窗全部停车到屏外，不显示替身；sheets、dialogs、open/save panels 等非标准窗口保持可见。当前 Space 已最大化时再按一次退出，还原目标窗口（平铺窗回原槽位、浮窗回最大化前的 `target_return_frame`）并按原 `window_chain` 顺序恢复全部停车窗口。无合格焦点或目标不可写时返回 `NoFocusedWindow` / `Unsupported`，不产生副作用。
2. **焦点与事件响应**：焦点切到当前最大化目标、非标准窗口、其他 Space 的窗口或不可读事实时保持最大化；用户激活同 Space 另一个受管窗口（平铺或标准浮窗）时自动退出并恢复。最大化目标关闭/隐藏时立即退出并按原 `window_chain` 顺序恢复全部停车窗口，**不再**像旧 Monocle 那样保持模式并放大下一个焦点窗口。新窗口加入正在最大化的 Space 平铺树时自动退出并按原序铺开。
3. **导航与编辑**：最大化期间平铺方向聚焦、交换、插入、调整比例/尺寸等布局命令为无操作，不改变焦点、不触发重排、不破坏最大化态。
4. **状态与提示**：移除 `KnownSpaceState.monocle` 标志与 Monocle 直接交接（handoff）路径；`MaximizeState` 仍按 Space 记录目标、返回 frame、停放窗口返回信息与进入时的 Window Chain 快照。Toast 文案改为 `MAXIMIZE ON` / `MAXIMIZE OFF`；`hotkey_should_consume(Maximize)` 在存在受管焦点窗或当前 Space 处于最大化态时消费。
5. **边界**：原生全屏语义不变；`Toggle` 关闭平铺、显示拓扑变化与 Stage Manager 暂停仍退出全部最大化并恢复停车窗口。Underlay 最大化醒目边框由 Ticket 02 落地；本节只更新 maximized surface 的有无与行为。

后果：

- 「按一次最大化当前窗口、再按一次还原」的用户可见行为恢复；Space 级 Monocle 的焦点跟随与自动换目标行为退役。
- 退出恢复顺序由 Window Chain 自身决定，目标关闭/新窗加入后的布局仍只有一份持久真值。

一致性：GLOSSARY「Maximize」改写为单窗口最大化，「Monocle」标记为已退役旧称；`hotkey_should_consume` 与 Toast 文案随本修订同步。
