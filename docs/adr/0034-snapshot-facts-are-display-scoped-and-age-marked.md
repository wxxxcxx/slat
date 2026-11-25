# 快照事实按显示中的 Space 取得，并以代次标注保留事实

> Status: Proposed. 2026-11-25.
> 规格：`.scratch/ax-space-snapshot/spec.md`。前置：`ca361e3f`（空 `AXWindows` 读作未枚举）、ADR-0032（新事实优先）。

`ca361e3f` 已经把「`AXWindows` 返回空」与「应用没有窗口」在单个应用这一层分开了：它记录了枚举缺口、给 `locate_window` 加了单窗回退、在 Space 变化后重注册 observer。但它没有回答快照自己的 Space 语义：一代快照里的 AX 事实覆盖哪个范围？一代没有枚举到的窗口，事实算旧的、坏的，还是不存在？谁可以把旧事实当现状用？没有这条答案，保留事实会以「当前值」的形态流到 `dump`、诊断和未来的消费者手里，而 ADR-0032 正好要求保留事实能说出**来源与取得时刻**。

## 决策

1. **inventory 是 session-wide 的，AX 事实是 display-scoped 的。** 快照仍然每代从 `CGWindowListCopyWindowInfo(OptionAll)` 取整个会话的窗口存在、bounds 与 on-screen；`AXWindows` 只能刷新**本代显示中的 Space 上 on-screen** 的窗口，事实的作用域就是这一批窗口。AX 永远不回答「窗口还在不在」。
2. **未枚举保留上次事实，并记录读取代次。** 枚举不到或读失败的窗口保留上一代 facts，附上 `WindowFactAge::{Current, Retained}`；不写入默认值，不把空读升级为「不存在」。只有 **CG inventory 读成功且证明窗口不存在**时才删除保留项；整代 capture 失败（权限缺失、inventory 读不到）时账本完全不修剪。
3. **字段按来源分开，年龄只覆盖 AX 事实。** `RecentWindowSnapshot` 的 pid、app_name、`is_on_screen`、`is_hidden` 每代从 inventory 与 AppKit 刷新；title、frame、`is_minimized` 是 AX 事实，可以 retained。`is_on_screen` 永不保留——它现在是 `dump` 把非显示 Space 的窗口报成 on-screen 的直接原因。`f2ae09a7` 把这个现象归因于「`kCGWindowIsOnscreen` 不是 Space 作用域的」，但同一份诊断 §3.2 已经指出那是保留投影的旧值；CG 的 on-screen 在受控回路里与活动 Space 一致。
4. **current facts 才进布局，retained 只进诊断。** `live_window` / `live_windows` / `windows` 继续只暴露本代 facts；retained 只通过 `recent_window_snapshot`、`latest_window_fact` 与诊断投影出现。替身不得用 retained frame 去 resize 真实窗口。
5. **不按 Space 切分快照，也不缓存 `window → Space`。** Space 维度属于 `KnownSpaces`（ADR-0016）与阅读时的 live `spaces_of_window`；把 Space 归因存进事实缓存，会引入第二个需要来源与代次的可失败事实。

附带的实现约束：预过滤只在一个 pid 在本代 inventory 里**没有任何 on-screen 窗口**时跳过 `AXWindows`（在 CG on-screen 可信的前提下结构上必空，且这些窗口本来就不是 layout-writable）；不对每个应用付注定为空的 AX 往返。CG 标志的可信度有一条相反记录（规格 §6），所以预过滤必须先过真机对照才能启用，并且要能独立回退为「照常调用」而不影响语义。可选的有界回退（C）只用于「有 on-screen 窗口但本代枚举为空」的转场类，每 pid 每代至多一个 focused/main 窗口，必须用 `_AXUIElementGetWindow` 校验身份。

## 考虑过的方案

- **A：快照按 Space 分组，只在某 Space 激活时枚举它的应用。** 否决。AX 本来就读不到非显示中 Space 的窗口，分组不会多出任何事实；反而要为每个读取方引入 Space 键，并把「窗口属于哪个 Space」这个可失败的 live fact 复制进缓存。读取方大多数只有 `WindowId`（`live_window`、`dump`、snapshot worker），Space 读失败时还要造一个「未知桶」。A 唯一有价值的部分是「不付注定为空的 AX 往返」，用本代 CG 的 `is_on_screen` 免费就能做到。
- **C 作为核心：只按需读布局真正需要的窗口。** 否决作为快照语义。布局需要的是显示中 Space 的全批 facts，把快照退化成逐窗口读取会把当前 22.7 ms 中位的批量生成拆成 N 次独立往返，并且失去「同一代」的一致性。C 只保留为转场类的有界补充。
- **D：保持现状。** 否决。`ca361e3f` 解决的是「看起来像没有窗口」，没解决「看起来像现状」：保留标题没有年龄、`is_on_screen` 是旧的、保留表不修剪、WindowID 复用会继承旧事实。
- **给所有事实加全局时间戳。** 已在 ADR-0032 否决：AX / CG / SkyLight / AppKit 没有统一时钟。代次是快照自己已经有的单调序号，用它就够。
- **在 `LiveWindow` 上直接挂 age。** 语义上更深（值与其年龄不可分离），但会改动约 19 处构造点与所有字段访问；当前没有任何布局消费者需要 retained。先按规格 §4.1 把 age 挂在 `RecentWindowSnapshot`，等第二个消费者出现再升级值类型。

## 后果

- `RecentWindowSnapshot` 增加 `facts_age`，并**必须**用当前 inventory 刷新 `is_on_screen` / `is_hidden`；`dump` 的 `onscreen` 与 `facts@N` 才可信。
- 保留表成为唯一的按 WindowId 账本：只在接受的代上更新，旧代 publish 被拒绝时不更新，窗口离开 session-wide inventory 时删除；同一 WindowId 在本代换了 pid 时按复用处理并删除，不再继承旧标题/frame。
- 布局行为不变：`live_window` 不返回 retained，分类仍走 ADR-0032 的「已有链成员不因缺 facts 掉出链、首次见到保守 Floating」。这是有意的——本 ADR 改的是**事实的表述**，不是布局策略。
- 枚举缺口诊断保留，但建议降噪（每代汇总，或只对拥有 Managed Window 的应用发 `Notice`）；缺口的价值是解释 retained 的来源，不是每代重复一次。
- 多显示器下 `AXWindows` 是否只覆盖焦点显示器的 Space 仍未验证。合同在这种情况下仍然安全（不猜 Space、不删事实），但会产生持续缺口，且非焦点屏的首见窗口可能延迟分类；规格 §6 要求一条双屏真机 case。
- 转场代的首见窗口仍可能延迟一代分类。可选 C 可以把它缩到一代，但不属于本 ADR 的必要条件。
